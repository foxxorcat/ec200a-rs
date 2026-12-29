//! `periph_demo` — typed, zero-alloc peripheral / FS / PM smoke test.
//!
//! `Peripherals::take()` is called once during startup.  No external pin is
//! initialized at boot: each command consumes short-lived `reborrow()` tokens
//! and releases them afterwards.  GPIO/EXTI, UART, SPI and I2C use their async
//! drivers with timeouts; the 3-second heartbeat is independent.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use ec200a_hal::adc::{Adc, Channel};
use ec200a_hal::console::{self, Console};
use ec200a_hal::fs::{Fs, OpenMode};
use ec200a_hal::gpio::{ExtiInput, Output, Pull};
use ec200a_hal::i2c::{I2c0, I2cMode};
use ec200a_hal::peripherals::{self as pins, Peri, Peripherals};
use ec200a_hal::pm::{Pm, PmSnapshot};
use ec200a_hal::port3::Port3;
use ec200a_hal::rtc::{self, DateTime, Rtc};
use ec200a_hal::spi::Spi;
use ec200a_hal::uart::Uart;
use ec200a_hal::wdt::{StartError, Wdt};
use ec200a_hal::{os, sys};
use ec200a_rt::{crash, embassy};
use ec200a_sys::ffi;
use embassy_time::{Duration, Timer, with_timeout};
use embedded_hal_async::i2c::I2c as AsyncI2c;
use embedded_hal_async::spi::SpiBus as AsyncSpiBus;
use embedded_io_async::Write as AsyncWrite;

const FS_TEST: &str = "periph_test.bin";
const FS_TMP: &str = "periph_test.tmp";
const FS_KEEP: &str = "periph_keep.bin";
const FS_DATA: &[u8] = b"EC200A periph_demo file payload 0123456789\r\n";
mod active;
mod commands;
mod loops;
mod vote;
use commands::{Action, Gate, Input, parse_u8, split_command};

// ---------------------------------------------------------------------------
// Tiny no-alloc output formatter
// ---------------------------------------------------------------------------

struct Line {
    buf: [u8; 256],
    n: usize,
}

impl Line {
    fn new() -> Self {
        Self {
            buf: [0; 256],
            n: 0,
        }
    }
    fn s(&mut self, s: &[u8]) -> &mut Self {
        let n = s.len().min(self.buf.len() - self.n);
        self.buf[self.n..self.n + n].copy_from_slice(&s[..n]);
        self.n += n;
        self
    }
    fn u(&mut self, mut v: u32) -> &mut Self {
        let mut t = [0u8; 10];
        let mut i = t.len();
        loop {
            i -= 1;
            t[i] = b'0' + (v % 10) as u8;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        self.s(&t[i..])
    }
    fn two_digits(&mut self, v: u8) -> &mut Self {
        self.s(&[b'0' + v / 10, b'0' + v % 10])
    }
    fn i(&mut self, v: i32) -> &mut Self {
        if v < 0 {
            self.s(b"-").u(v.unsigned_abs())
        } else {
            self.u(v as u32)
        }
    }
    fn x(&mut self, v: u32, digits: u32) -> &mut Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = [0u8; 10];
        out[0] = b'0';
        out[1] = b'x';
        let mut i = digits as usize;
        while i > 0 {
            i -= 1;
            out[2 + (digits as usize - 1 - i)] = HEX[((v >> (i * 4)) & 0xf) as usize];
        }
        self.s(&out[..digits as usize + 2])
    }

    fn send(&self) {
        let _ = console::write_all(&self.buf[..self.n]);
    }
}

fn put_line(tag: &[u8], detail: &[u8]) {
    Line::new().s(tag).s(b": ").s(detail).s(b"\r\n").send();
}
fn put_err(tag: &[u8], rc: i32) {
    Line::new()
        .s(b"ERR ")
        .s(tag)
        .s(b" rc=")
        .i(rc)
        .s(b"\r\n")
        .send();
}

#[inline(never)]
fn print_crash_record() {
    match crash::record() {
        Some(r) => print_snapshot(&r),
        None => put_line(b"CRASH", b"no record"),
    }
}

#[inline(never)]
fn print_snapshot(r: &crash::CrashRecord) {
    Line::new()
        .s(b"CRASH generation=")
        .u(r.generation)
        .s(b" text_len=")
        .u(r.text_len)
        .s(b"\r\n")
        .send();
    Line::new()
        .s(b"PC=")
        .x(r.frame[15], 8)
        .s(b" LR=")
        .x(r.frame[14], 8)
        .s(b" SP=")
        .x(r.frame[13], 8)
        .s(b"\r\n")
        .send();
    if !r.is_assert() {
        Line::new()
            .s(b"SPSR=")
            .x(r.frame[16], 8)
            .s(b" DFSR=")
            .x(r.frame[17], 8)
            .s(b" DFAR=")
            .x(r.frame[18], 8)
            .s(b"\r\n")
            .send();
    }
    for (i, row) in r.frame[..12].as_chunks::<4>().0.iter().enumerate() {
        let mut line = Line::new();
        for (j, &word) in row.iter().enumerate() {
            let label: &[u8] = if j == 0 { b"R" } else { b" R" };
            line.s(label).u((4 * i + j) as u32).s(b"=").x(word, 8);
        }
        line.s(b"\r\n").send();
    }
    if r.stack_valid == 1 {
        for (i, row) in r.stack.as_chunks::<4>().0.iter().enumerate() {
            let mut line = Line::new();
            line.s(b"[SP+").x((i * 16) as u32, 2).s(b"]");
            for &word in row {
                line.s(b" ").x(word, 8);
            }
            line.s(b"\r\n").send();
        }
    } else if r.is_assert() {
        put_line(b"STACK", b"unavailable (invalid SP or 64-byte range)");
    }
    if crash::has_text(r) {
        // A full 256-byte record plus label and CRLF exceeds Line.
        for part in [b"FATAL text: " as &[u8], crash::text(r), b"\r\n"] {
            Line::new().s(part).send();
        }
    } else {
        put_line(b"CRASH", b"no fatal text");
    }
}

async fn log_ffi(tag: &[u8], function: usize) {
    let sp = ec200a_rt::stack_pointer();
    Line::new()
        .s(tag)
        .s(b" fn=")
        .x(function as u32, 8)
        .s(b" sp=")
        .x(sp as u32, 8)
        .s(b"\r\n")
        .send();
    Timer::after_millis(20).await;
}

async fn log_spi_args(rc: i32, rx: &[u8], tx: &[u8]) {
    Line::new()
        .s(b"[spi] rc=")
        .i(rc)
        .s(b" port=0 rx=")
        .x(rx.as_ptr() as u32, 8)
        .s(b" tx=")
        .x(tx.as_ptr() as u32, 8)
        .s(b" len=")
        .u(tx.len() as u32)
        .s(b"\r\n")
        .send();
    Timer::after_millis(20).await;
}

async fn log_i2c_args(rc: i32, addr: u8, rbuf: &[u8]) {
    Line::new()
        .s(b"[i2c] rc=")
        .i(rc)
        .s(b" slave=")
        .x(addr as u32, 2)
        .s(b" cmd=00000000 cmdlen=0 rbuf=")
        .x(rbuf.as_ptr() as u32, 8)
        .s(b" rdlen=")
        .u(rbuf.len() as u32)
        .s(b" delay=0\r\n")
        .send();
    Timer::after_millis(20).await;
}

// ---------------------------------------------------------------------------
// Only the command task owns these pins. The console stays open independently.
// ---------------------------------------------------------------------------

struct Board {
    gpio10: Peri<'static, pins::Gpio10>,
    gpio11: Peri<'static, pins::Gpio11>,
    gpio12: Peri<'static, pins::Gpio12>,
    gpio13: Peri<'static, pins::Gpio13>,
    gpio28: Peri<'static, pins::Gpio28>,
    gpio29: Peri<'static, pins::Gpio29>,
    gpio35: Peri<'static, pins::Gpio35>,
    gpio44: Peri<'static, pins::Gpio44>,
    gpio45: Peri<'static, pins::Gpio45>,
    uart1: Peri<'static, pins::Uart1>,
    spi0: Peri<'static, pins::Spi0>,
    i2c0: Peri<'static, pins::I2c0>,
    fs: Peri<'static, pins::Fs>,
    pm: Peri<'static, pins::Pm>,
    adc: Peri<'static, pins::Adc>,
    rtc: Peri<'static, pins::Rtc>,
    wdt: Peri<'static, pins::Wdt>,
}

// ---------------------------------------------------------------------------
// GPIO + asynchronous EXTI
// ---------------------------------------------------------------------------

async fn cmd_gpio(p: &mut Board) {
    put_line(
        b"GPIO",
        b"out=GPIO28(pin1) in=GPIO29(pin2); 1k wire pin1<->pin2",
    );
    let mut out = match Output::new_with(p.gpio28.reborrow(), false) {
        Ok(v) => v,
        Err(e) => {
            put_err(b"gpio output", e.code());
            return;
        }
    };
    let mut ext = match ExtiInput::new(p.gpio29.reborrow(), Pull::Down) {
        Ok(v) => v,
        Err(e) => {
            put_err(b"gpio exti", e.code());
            return;
        }
    };
    for high in [true, false] {
        if let Err(e) = out.set_level(high) {
            put_err(b"gpio set_level", e.code());
            return;
        }
        Timer::after_millis(5).await;
        let level = ext.is_high().unwrap_or(false);
        Line::new()
            .s(b"drive=")
            .u(high as u32)
            .s(b" read=")
            .u(level as u32)
            .s(b" ")
            .s(if high == level { b"OK" } else { b"MISMATCH" })
            .s(b"\r\n")
            .send();
    }
    let _ = out.set_low();
    let rising = ext.wait_for_rising_edge();
    let _ = out.set_high();
    match with_timeout(Duration::from_millis(300), rising).await {
        Ok(Ok(())) => put_line(b"GPIO rising", b"OK"),
        Ok(Err(e)) => put_err(b"gpio rising", e.code()),
        Err(_) => put_line(b"GPIO rising", b"TIMEOUT (check wire)"),
    }
    let falling = ext.wait_for_falling_edge();
    let _ = out.set_low();
    match with_timeout(Duration::from_millis(300), falling).await {
        Ok(Ok(())) => put_line(b"GPIO falling", b"OK"),
        Ok(Err(e)) => put_err(b"gpio falling", e.code()),
        Err(_) => put_line(b"GPIO falling", b"TIMEOUT (check wire)"),
    }
    Line::new()
        .s(b"exti_count=")
        .u(ext.count())
        .s(b"\r\n")
        .send();
    let _ = ext.release();
    let _ = out.release();
}

// ---------------------------------------------------------------------------
// UART1 async loopback
// ---------------------------------------------------------------------------

async fn cmd_uart1(p: &mut Board) {
    put_line(b"UART1", b"115200 8N1; 1k wire pin63(TX)<->pin66(RX)");
    let uart = match Uart::new_async(
        p.uart1.reborrow(),
        p.gpio44.reborrow(),
        p.gpio45.reborrow(),
        115200,
    ) {
        Ok(v) => v,
        Err(e) => {
            put_err(b"uart1 open", e.code());
            return;
        }
    };
    let (mut tx, mut rx) = uart.split();
    let frame = b"UART1-LOOPBACK-0123";
    let op = async {
        tx.write_all(frame).await?;
        let mut buf = [0u8; 32];
        let n = rx.read(&mut buf).await?;
        Ok::<(usize, [u8; 32]), ec200a_hal::periph::Error>((n, buf))
    };
    match with_timeout(Duration::from_millis(800), op).await {
        Ok(Ok((n, buf))) => {
            let same = n == frame.len() && buf[..n] == frame[..];
            Line::new()
                .s(b"tx=")
                .u(frame.len() as u32)
                .s(b" rx=")
                .u(n as u32)
                .s(b" data=")
                .s(&buf[..n])
                .s(b" ")
                .s(if same { b"OK" } else { b"CHECK" })
                .s(b"\r\n")
                .send();
        }
        Ok(Err(e)) => put_err(b"uart1 io", e.code()),
        Err(_) => put_line(b"UART1", b"TIMEOUT (check 1k wire)"),
    }
}

// ---------------------------------------------------------------------------
// SPI0 async loopback + blocking bisection
// ---------------------------------------------------------------------------

async fn spi_stage(step: u32, text: &[u8]) {
    Line::new()
        .s(b"[spi] ")
        .u(step)
        .s(b":")
        .s(text)
        .s(b"\r\n")
        .send();
    Timer::after_millis(20).await;
}

async fn i2c_stage(step: u32, text: &[u8]) {
    Line::new()
        .s(b"[i2c] ")
        .u(step)
        .s(b":")
        .s(text)
        .s(b"\r\n")
        .send();
    Timer::after_millis(20).await;
}

async fn cmd_spi0(p: &mut Board) {
    log_ffi(b"[spi] init", ffi::ql_spi_init as *const () as usize).await;
    spi_stage(1, b"init").await;
    put_line(
        b"SPI0",
        b"mode0 812.5kHz; 1k wire pin38(MOSI)<->pin39(MISO)",
    );
    let mut spi = match Spi::new_async(
        p.spi0.reborrow(),
        p.gpio10.reborrow(),
        p.gpio12.reborrow(),
        p.gpio13.reborrow(),
        p.gpio11.reborrow(),
        0,
        0,
    ) {
        Ok(v) => v,
        Err(e) => {
            put_err(b"spi0 init", e.code());
            return;
        }
    };
    let mut tx = [0u8; 16];
    let mut i = 0;
    while i < tx.len() {
        tx[i] = 0xa0u8.wrapping_add(i as u8);
        i += 1;
    }
    let mut rx = [0u8; 16];
    log_spi_args(spi.init_rc(), &rx, &tx).await;
    log_ffi(b"[spi] xfer", ffi::ql_spi_write_read as *const () as usize).await;
    spi_stage(2, b"xfer").await;
    match with_timeout(Duration::from_millis(800), spi.transfer(&mut rx, &tx)).await {
        Ok(Ok(())) => {
            Line::new()
                .s(b"tx=")
                .s(&tx)
                .s(b" rx=")
                .s(&rx)
                .s(b" ")
                .s(if rx == tx { b"OK" } else { b"CHECK" })
                .s(b"\r\n")
                .send();
        }
        Ok(Err(e)) => put_err(b"spi0 transfer", e.code()),
        Err(_) => {
            put_line(b"SPI0", b"TIMEOUT, draining worker");
            if let Err(e) = spi.flush().await {
                return put_err(b"spi0 flush", e.code());
            }
        }
    }
    spi_stage(3, b"done").await;
}

async fn cmd_spi0_blk(p: &mut Board) {
    log_ffi(b"[spi] init_blk", ffi::ql_spi_init as *const () as usize).await;
    spi_stage(1, b"init_blk").await;
    let mut spi = match Spi::new_blocking(
        p.spi0.reborrow(),
        p.gpio10.reborrow(),
        p.gpio12.reborrow(),
        p.gpio13.reborrow(),
        p.gpio11.reborrow(),
        0,
        0,
    ) {
        Ok(v) => v,
        Err(e) => {
            put_err(b"spi0 blk init", e.code());
            return;
        }
    };
    let mut tx = [0u8; 16];
    let mut i = 0;
    while i < tx.len() {
        tx[i] = 0xa0u8.wrapping_add(i as u8);
        i += 1;
    }
    let mut rx = [0u8; 16];
    log_spi_args(spi.init_rc(), &rx, &tx).await;
    log_ffi(
        b"[spi] xfer_blk",
        ffi::ql_spi_write_read as *const () as usize,
    )
    .await;
    spi_stage(2, b"xfer_blk").await;
    match spi.transfer_bytes(&mut rx, &tx) {
        Ok(()) => {
            Line::new()
                .s(b"blk tx=")
                .s(&tx)
                .s(b" rx=")
                .s(&rx)
                .s(b" ")
                .s(if rx == tx { b"OK" } else { b"CHECK" })
                .s(b"\r\n")
                .send();
        }
        Err(e) => put_err(b"spi0 blk transfer", e.code()),
    }
    spi_stage(3, b"done_blk").await;
}

// ---------------------------------------------------------------------------
// I2C0 async scan/read + blocking bisection
// ---------------------------------------------------------------------------

async fn cmd_i2c(p: &mut Board, arg: &[u8]) {
    log_ffi(b"[i2c] init", ffi::ql_i2c_init as *const () as usize).await;
    i2c_stage(1, b"init").await;
    put_line(b"I2C", b"I2C0 SCL=41 SDA=42; external 1.8V pull-ups");
    let mut i2c = match I2c0::new_async(p.i2c0.reborrow(), p.gpio35.reborrow(), I2cMode::Standard) {
        Ok(v) => v,
        Err(e) => {
            put_err(b"i2c init", e.code());
            return;
        }
    };
    log_ffi(
        b"[i2c] read",
        ffi::ql_i2c_read_ext_delay as *const () as usize,
    )
    .await;
    i2c_stage(2, b"read").await;
    if !arg.is_empty() {
        let addr = match parse_u8(arg) {
            Some(a) => a,
            None => {
                put_line(b"I2C", b"bad address");
                return;
            }
        };
        let mut b = [0u8; 1];
        log_i2c_args(i2c.init_rc(), addr, &b).await;
        match with_timeout(Duration::from_millis(100), i2c.read(addr, &mut b)).await {
            Ok(Ok(())) => Line::new()
                .s(b"read addr=")
                .x(addr as u32, 2)
                .s(b" ACK value=")
                .x(b[0] as u32, 2)
                .s(b"\r\n")
                .send(),
            Ok(Err(e)) => put_err(b"i2c read", e.code()),
            Err(_) => put_line(b"I2C", b"TIMEOUT"),
        }
        return;
    }
    let mut found = 0u32;
    let mut addr = 0x08u8;
    let probe = [0u8; 1];
    log_i2c_args(i2c.init_rc(), addr, &probe).await;
    while addr <= 0x77 {
        let mut b = [0u8; 1];
        if let Ok(Ok(())) = with_timeout(Duration::from_millis(20), i2c.read(addr, &mut b)).await {
            found += 1;
            Line::new()
                .s(b"ACK addr=")
                .x(addr as u32, 2)
                .s(b"\r\n")
                .send();
        }
        addr += 1;
        if addr & 0x0f == 0 {
            Line::new()
                .s(b"I2C scan addr=")
                .x(addr as u32, 2)
                .s(b" found=")
                .u(found)
                .s(b"\r\n")
                .send();
            Timer::after_millis(20).await;
        }
    }
    i2c_stage(3, b"done").await;
    Line::new()
        .s(b"I2C scan done found=")
        .u(found)
        .s(b"\r\n")
        .send();
}

async fn cmd_i2c_blk(p: &mut Board, arg: &[u8]) {
    log_ffi(b"[i2c] init_blk", ffi::ql_i2c_init as *const () as usize).await;
    i2c_stage(1, b"init_blk").await;
    let mut i2c =
        match I2c0::new_blocking(p.i2c0.reborrow(), p.gpio35.reborrow(), I2cMode::Standard) {
            Ok(v) => v,
            Err(e) => {
                put_err(b"i2c blk init", e.code());
                return;
            }
        };
    log_ffi(
        b"[i2c] read_blk",
        ffi::ql_i2c_read_ext_delay as *const () as usize,
    )
    .await;
    i2c_stage(2, b"read_blk").await;
    if !arg.is_empty() {
        let addr = match parse_u8(arg) {
            Some(a) => a,
            None => {
                put_line(b"I2C_BLK", b"bad address");
                return;
            }
        };
        let mut b = [0u8; 1];
        log_i2c_args(i2c.init_rc(), addr, &b).await;
        match i2c.read(addr, &mut b) {
            Ok(()) => Line::new()
                .s(b"blk read addr=")
                .x(addr as u32, 2)
                .s(b" ACK value=")
                .x(b[0] as u32, 2)
                .s(b"\r\n")
                .send(),
            Err(e) => put_err(b"i2c blk read", e.code()),
        }
    } else {
        // A blocking full-bus scan would monopolize the sole executor and
        // cannot be preempted by with_timeout.  Keep the bisection probe to
        // one address; the asynchronous I2C command retains the full scan.
        let addr = 0x08u8;
        let mut b = [0u8; 1];
        put_line(b"I2C_BLK", b"single address 0x08 (full scan: I2C)");
        match i2c.read(addr, &mut b) {
            Ok(()) => Line::new()
                .s(b"blk read addr=")
                .x(addr as u32, 2)
                .s(b" ACK value=")
                .x(b[0] as u32, 2)
                .s(b"\r\n")
                .send(),
            Err(e) => put_err(b"i2c blk read", e.code()),
        }
    }
    i2c_stage(3, b"done_blk").await;
}

// ---------------------------------------------------------------------------
// FS and PM services (short synchronous calls, no external pins)
// ---------------------------------------------------------------------------

fn cmd_fs(p: &mut Board) {
    let fs = Fs::new(p.fs.reborrow());
    {
        let mut f = match fs.open(FS_TEST, OpenMode::Write) {
            Ok(f) => f,
            Err(e) => {
                put_err(b"fs open(wb)", e.code());
                return;
            }
        };
        if let Err(e) = f.write_all(FS_DATA) {
            put_err(b"fs write", e.code());
            return;
        }
    }
    let mut rx = [0u8; 64];
    let got = match fs.open(FS_TEST, OpenMode::Read) {
        Ok(mut f) => match f.read(&mut rx) {
            Ok(n) => n,
            Err(e) => {
                put_err(b"fs read", e.code());
                return;
            }
        },
        Err(e) => {
            put_err(b"fs open(rb)", e.code());
            return;
        }
    };
    Line::new()
        .s(b"write+read bytes=")
        .u(got as u32)
        .s(b" ")
        .s(if got == FS_DATA.len() && rx[..got] == FS_DATA[..] {
            b"OK"
        } else {
            b"MISMATCH"
        })
        .s(b"\r\n")
        .send();
    match fs.stat(FS_TEST) {
        Ok(st) => Line::new().s(b"stat size=").u(st.size()).s(b"\r\n").send(),
        Err(e) => put_err(b"fs stat", e.code()),
    }
    if let Err(e) = fs.write_atomic(FS_TEST, FS_TMP, b"atomic-v2") {
        put_err(b"fs write_atomic", e.code());
        return;
    }
    let mut rx2 = [0u8; 16];
    let got2 = match fs.open(FS_TEST, OpenMode::Read) {
        Ok(mut f) => f.read(&mut rx2).unwrap_or(0),
        Err(e) => {
            put_err(b"fs reopen", e.code());
            return;
        }
    };
    Line::new()
        .s(b"atomic bytes=")
        .u(got2 as u32)
        .s(b" data=")
        .s(&rx2[..got2])
        .s(b"\r\n")
        .send();
    let _ = fs.remove(FS_TMP);
    let _ = fs.remove(FS_TEST);
}

fn cmd_fs_keep(p: &mut Board) {
    let fs = Fs::new(p.fs.reborrow());
    match fs.write_atomic(FS_KEEP, "periph_keep.tmp", FS_DATA) {
        Ok(()) => put_line(b"FS_KEEP", b"written; reboot then FS_READ"),
        Err(e) => put_err(b"fs_keep", e.code()),
    }
}

fn cmd_fs_read(p: &mut Board) {
    let fs = Fs::new(p.fs.reborrow());
    let mut rx = [0u8; 64];
    match fs.open(FS_KEEP, OpenMode::Read) {
        Ok(mut f) => match f.read(&mut rx) {
            Ok(n) => Line::new()
                .s(b"bytes=")
                .u(n as u32)
                .s(b" data=")
                .s(&rx[..n])
                .s(b"\r\n")
                .send(),
            Err(e) => put_err(b"fs_read", e.code()),
        },
        Err(e) => put_err(b"fs_read open", e.code()),
    }
}

fn cmd_pm(p: &mut Board) {
    let Ok(s) = Pm::new(p.pm.reborrow()).snapshot() else {
        return put_line(b"PM", b"Unsupported (BETA0905 fingerprint)");
    };
    print_pm(s);
}

fn print_pm(s: PmSnapshot) {
    Line::new()
        .s(b"PM PMEnableSleep=")
        .u(s.pm_enable_sleep.into())
        .s(b" autosleep=")
        .u(s.autosleep.into())
        .s(b" nodes=")
        .u(s.sleep_lock_count)
        .s(b" usb_busy=")
        .u(s.usb_busy.into())
        .s(b" blockers=")
        .x(s.blockers.into(), 2)
        .s(b" system_sleep=")
        .u(s.system_sleep.into())
        .s(b" shallow=")
        .u(s.shallow_returns)
        .s(b" D2=")
        .u(s.d2_returns)
        .s(b"\r\n")
        .send();
    let mut line = Line::new();
    line.s(b"PM blocked_by");
    if s.blockers == 0 {
        line.s(b" none");
    }
    for (bit, name) in PmSnapshot::BLOCKER_NAMES.iter().enumerate() {
        if s.blockers & (1 << bit) != 0 {
            line.s(b" ").s(name.as_bytes());
        }
    }
    line.s(b"\r\n").send();
}

// One independent sample, then ten reads without logging in the timed loop.
fn adc_stats(adc: &mut Adc<'_>, channel: Channel) -> Result<Line, ec200a_hal::periph::Error> {
    let first = adc.read_timed(channel)?;
    let (mut sum_mv, mut sum_ms, mut sum_raw) = (0u32, 0u32, 0u64);
    let (mut max_ms, mut max_raw) = (0, 0);
    let (mut min_ms, mut min_raw) = (u32::MAX, u32::MAX);
    for _ in 0..10 {
        let s = adc.read_timed(channel)?;
        let ms = s.os_ticks.saturating_mul(5);
        sum_mv += u32::from(s.millivolts);
        sum_ms = sum_ms.saturating_add(ms);
        min_ms = min_ms.min(ms);
        min_raw = min_raw.min(s.rtc_ticks);
        max_ms = max_ms.max(ms);
        sum_raw += u64::from(s.rtc_ticks);
        max_raw = max_raw.max(s.rtc_ticks);
    }
    let mut line = Line::new();
    line.s(b"ADC")
        .u(channel as u32)
        .s(b"=")
        .u(first.millivolts.into())
        .s(b" mV avg10_mV=")
        .u(sum_mv / 10)
        .s(b".")
        .u(sum_mv % 10)
        .s(b" ms(single/avg10/max10)=")
        .u(first.os_ticks.saturating_mul(5))
        .s(b"/")
        .u(sum_ms / 10)
        .s(b".")
        .u(sum_ms % 10)
        .s(b"/")
        .u(max_ms)
        .s(b" (5ms tick) rtc_ticks=")
        .u(first.rtc_ticks)
        .s(b"/")
        .u((sum_raw / 10) as u32)
        .s(b"/")
        .u(max_raw)
        .s(b" min10_ms/ticks=")
        .u(min_ms)
        .s(b"/")
        .u(min_raw)
        .s(b"\r\n");
    Ok(line)
}

fn cmd_adc(p: &mut Board, arg: &[u8]) {
    let channels: &[Channel] = match arg {
        b"" => &[Channel::Adc0, Channel::Adc1],
        b"0" => &[Channel::Adc0],
        b"1" => &[Channel::Adc1],
        _ => return put_line(b"ADC", b"usage ADC [0|1]"),
    };
    let mut adc = match Adc::new(p.adc.reborrow()) {
        Ok(v) => v,
        Err(e) => return put_err(b"adc init", e.code()),
    };
    for &channel in channels {
        match adc_stats(&mut adc, channel) {
            Ok(line) => line.send(),
            Err(e) => return put_err(b"adc read", e.code()),
        }
    }
}

impl Line {
    fn calendar(&mut self, time: DateTime) -> &mut Self {
        self.u(time.year.into())
            .s(b"-")
            .two_digits(time.month)
            .s(b"-")
            .two_digits(time.day)
            .s(b" ")
            .two_digits(time.hour)
            .s(b":")
            .two_digits(time.minute)
            .s(b":")
            .two_digits(time.second)
    }
}

// Compare successive commands rather than holding the REPL across a delay.
fn cmd_rtc(p: &mut Board, previous: &mut Option<(DateTime, u32, rtc::Instant)>) {
    match Rtc::new(p.rtc.reborrow()).read() {
        Ok((time, weekday)) => {
            let now = os::systicks();
            let raw = rtc::Instant::now();
            let mut line = Line::new();
            line.s(b"RTC ")
                .calendar(time)
                .s(b" weekday=")
                .u(weekday.into());
            if let Some((last, tick, start)) = previous.replace((time, now, raw)) {
                line.s(b" previous=")
                    .calendar(last)
                    .s(b" elapsed_5ms_ticks=")
                    .u(now.wrapping_sub(tick))
                    .s(b" raw_start=")
                    .u(start.ticks())
                    .s(b" raw_end=")
                    .u(raw.ticks())
                    .s(b" elapsed_rtc_ticks=")
                    .u(raw.ticks_since(start));
            } else {
                line.s(b" baseline raw_now=").u(raw.ticks());
            }
            line.s(b"\r\n").send();
        }
        Err(rtc::Error::InvalidCalendar) => put_line(b"RTC", b"invalid readback"),
        Err(rtc::Error::Oslo(rc)) => put_err(b"rtc read", rc),
    }
}

fn cmd_rng() {
    let mut rng = ec200a_hal::rng::Rng::seed_from_u64(42);
    let mut line = Line::new();
    line.s(b"RNG PCG32 non-crypto seed=42");
    for _ in 0..4 {
        line.s(b" ").x(rng.next_u32(), 8);
    }
    line.s(b"\r\n").send();
}

#[inline(never)]
fn cmd_wdt(p: &mut Board) {
    // Keep a wide reset margin. Never log, delay or await while armed.
    let mut wdt = match Wdt::start(p.wdt.reborrow(), 60) {
        Ok(v) => v,
        Err(StartError::AlreadyAttempted) => return put_line(b"WDT", b"once per boot"),
        Err(StartError::InvalidTimeout) => return put_line(b"WDT", b"invalid timeout"),
        Err(StartError::Oslo(rc)) => return put_err(b"wdt init", rc),
    };
    let feed = wdt.feed();
    let stop = wdt.stop();
    if let Err(e) = feed {
        put_err(b"wdt feed", e.code());
    }
    if let Err(e) = stop {
        put_err(b"wdt stop", e.code());
    }
    if feed.is_ok() && stop.is_ok() {
        put_line(b"WDT", b"init and feed OK, stop requested");
    }
}

// ---------------------------------------------------------------------------
// Shell
// ---------------------------------------------------------------------------

// Keep the poll bodies of the two state-changing futures distinct in the
// release call graph. inline(never) on an async fn only isolates construction.
async fn run_active<F: Future>(test: F) -> F::Output {
    #[inline(never)]
    fn poll_active<F: Future>(
        test: core::pin::Pin<&mut F>,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<F::Output> {
        test.poll(cx)
    }
    let mut test = core::pin::pin!(test);
    core::future::poll_fn(|cx| poll_active(test.as_mut(), cx)).await
}

#[inline(never)]
async fn dispatch(
    action: Action,
    repl: Console<'static>,
    p: &mut Board,
    previous: &mut Option<(DateTime, u32, rtc::Instant)>,
    line: &[u8],
) -> Console<'static> {
    match action {
        Action::Gpio => loops::report(b"LOOP GPIO", loops::gpio(p).await),
        Action::Pwm => loops::report(b"LOOP PWM", run_active(loops::pwm(p)).await),
        Action::Uart => loops::report(b"LOOP UART", loops::uart(p).await),
        Action::Spi => loops::report(b"LOOP SPI", loops::spi(p).await),
        Action::Vote => vote::vote(&Pm::new(p.pm.reborrow())),
        Action::Smoke => cmd_wdt(p),
        Action::Prompt => {
            put_line(
                b"WDT STALL",
                b"will RESET; next line WDT STALL CONFIRM within 30s",
            );
        }
        Action::Stall => run_active(active::stall(p)).await,
        Action::Legacy => {
            let (cmd, arg) = split_command(line);
            match cmd {
                b"" => {}
                b"PING" => put_line(b"PING", b"PONG"),
                b"GPIO" => cmd_gpio(p).await,
                b"UART1" => cmd_uart1(p).await,
                b"SPI0" => cmd_spi0(p).await,
                b"SPI0_BLK" => cmd_spi0_blk(p).await,
                b"I2C" => cmd_i2c(p, arg).await,
                b"I2C_BLK" => cmd_i2c_blk(p, arg).await,
                b"FS" => cmd_fs(p),
                b"FS_KEEP" => cmd_fs_keep(p),
                b"FS_READ" => cmd_fs_read(p),
                b"STATUS" => {
                    Line::new().s(b"STATUS periph_demo ticks_5ms=").u(os::systicks())
                        .s(b" power_on_reason=").i(sys::power_on_reason().raw())
                        .s(b" power_down_reason=").i(sys::power_down_reason().raw()).s(b"\r\n").send();
                }
                b"RNG" => cmd_rng(),
                b"PM" if arg.is_empty() => cmd_pm(p),
                b"ADC" => cmd_adc(p, arg),
                b"RTC" if arg.is_empty() => cmd_rtc(p, previous),
                b"RTC" => put_line(b"RTC", b"read only"),
                b"WDT" => put_line(b"WDT", b"refused; send WDT STALL first"),
                b"BOOT" => repl.enter_download(),
                b"CRASH" => match arg {
                    b"" => print_crash_record(),
                    b"CLR" => {
                        if crash::clear() && crash::record().is_none() {
                            put_line(b"CRASH", b"cleared");
                        } else {
                            put_line(b"CRASH", b"clear failed (readback)");
                        }
                    }
                    b"TEST" => {
                        crash::write_test();
                        put_line(
                            b"CRASH",
                            b"TEST written and cache-cleaned; reset then CRASH",
                        );
                    }
                    _ => put_line(b"CRASH", b"usage: CRASH [CLR|TEST]"),
                },
                b"DBG_MAIN" => {
                    crash::debug_main();
                    put_line(
                        b"DBG_MAIN",
                        b"0xDEAFBEED set; fatal output now uses main UART/AT",
                    );
                }
                _ => put_line(
                    b"periph",
                    b"commands: PING STATUS RNG GPIO UART1 SPI0 SPI0_BLK I2C I2C_BLK FS FS_KEEP FS_READ PM ADC [0|1] RTC LOOP GPIO|PWM|UART|SPI PM VOTE WDT [STALL] BOOT CRASH [CLR|TEST] DBG_MAIN",
                ),
            }
        }
    }
    repl
}

#[embassy_executor::task]
async fn heartbeat_task() {
    let mut n = 0u32;
    loop {
        Timer::after_secs(3).await;
        n = n.wrapping_add(1);
        Line::new().s(b"periph alive #").u(n).s(b"\r\n").send();
    }
}

#[embassy_executor::task]
async fn command_task(mut p: Board, mut repl: Console<'static>) {
    let mut previous = None;
    let mut input = Input::new();
    let mut gate = Gate::default();
    let mut tmp = [0u8; 32];
    loop {
        if let Err(e) = repl.enable_async() {
            put_err(b"port3 callback (polling fallback)", e.code());
        }
        let incoming = with_timeout(Duration::from_millis(10), repl.read_async(&mut tmp)).await;
        match incoming {
            Ok(Ok(got)) => {
                for &byte in &tmp[..got] {
                    match input.push(byte) {
                        Ok(Some((line, complete))) => {
                            let action = gate.select(line, complete, os::systicks());
                            repl = dispatch(action, repl, &mut p, &mut previous, line).await;
                        }
                        Ok(None) => {}
                        Err(()) => {
                            gate = Gate::default();
                            put_line(b"periph", b"line too long");
                        }
                    }
                }
            }
            Err(_) => {
                if let Some(line) = input.idle_poll() {
                    let action = gate.select(line, false, os::systicks());
                    repl = dispatch(action, repl, &mut p, &mut previous, line).await;
                }
            }
            Ok(Err(_)) => {
                gate = Gate::default();
                input.reject_line();
            }
        }
    }
}

fn idle() -> ! {
    loop {
        let _ = ec200a_hal::os::Task::sleep_ms(1000);
    }
}

#[embassy_executor::main(entry = "ec200a_rt::entry", executor = "ec200a_rt::embassy::Executor")]
async fn main(spawner: embassy_executor::Spawner) {
    let Some(p) = Peripherals::take() else { idle() };
    let Ok(repl) = Port3::open(p.port3) else {
        idle()
    };
    let board = Board {
        gpio10: p.gpio10,
        gpio11: p.gpio11,
        gpio12: p.gpio12,
        gpio13: p.gpio13,
        gpio28: p.gpio28,
        gpio29: p.gpio29,
        gpio35: p.gpio35,
        gpio44: p.gpio44,
        gpio45: p.gpio45,
        uart1: p.uart1,
        spi0: p.spi0,
        i2c0: p.i2c0,
        fs: p.fs,
        pm: p.pm,
        adc: p.adc,
        rtc: p.rtc,
        wdt: p.wdt,
    };
    match heartbeat_task() {
        Ok(t) => spawner.spawn(t),
        Err(_) => idle(),
    }
    match command_task(board, repl) {
        Ok(t) => spawner.spawn(t),
        Err(_) => idle(),
    }
    put_line(
        b"periph_demo",
        b"ready; PING STATUS RNG GPIO UART1 SPI0 I2C[ addr] FS FS_KEEP FS_READ PM ADC RTC LOOP GPIO|PWM|UART|SPI PM VOTE WDT [STALL] BOOT CRASH DBG_MAIN",
    );
    let hook_rc = crash::install_crash_hook();
    if hook_rc != 0 {
        put_err(b"crash hook", hook_rc);
    }
    print_crash_record();
}
