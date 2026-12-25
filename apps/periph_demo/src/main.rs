//! `periph_demo` — on-chip peripheral / FS / PM smoke test (BETA0002 / BETA0905).
//!
//! **Zero-alloc** (`no_std`, no `#[global_allocator]`, no `alloc` crate).
//! Nothing is driven at boot: the port-3 shell only opens the USB REPL port and
//! waits.  Every test runs **only** when the user types the command, so no
//! external pin is touched on power-up.
//!
//! Commands (`\r`, `\n` or the bare token all work):
//!
//! * `PING`      — `PONG`.
//! * `GPIO`      — GPIO28 (pin 1) output ↔ GPIO29 (pin 2) input: drive high /
//!                 low and read back, then count 5 rising edges with `ExtiPin`.
//!                 **Needs a 1 kΩ wire from pin 1 to pin 2.**
//! * `UART1`     — `Uart1` @115200 8N1: send a frame and read the echo.
//!                 **Needs a 1 kΩ wire from pin 63 (TX) to pin 66 (RX).**
//! * `SPI0`      — `Spi0` mode 0, slowest clock (812.5 kHz): 16-byte full-duplex
//!                 transfer compared against the TX pattern.  **Needs a 1 kΩ
//!                 wire from pin 38 (MOSI) to pin 39 (MISO).**
//! * `I2C`       — scan 7-bit addresses `0x08..=0x77`; `I2C <addr>` reads one
//!                 byte from `<addr>` (decimal or `0x` hex).  **Needs external
//!                 1.8 V pull-ups (2.2–4.7 kΩ) on pins 41/42.**
//! * `FS`        — write a test file, read it back, atomically replace it with
//!                 `write_atomic`, verify, then clean up.
//! * `FS_KEEP`   — write `periph_keep.bin` and leave it for a reboot.
//! * `FS_READ`   — read `periph_keep.bin` back (cross-reboot check).
//! * `PM`        — `autosleep_enable(true)`, take/release a `SleepLock` and print
//!                 `ql_usb_get_connect_state()`.
//! * `BOOT`      — soft download mode (`ec200a_hal::download::enter_download`).
//!
//! All of this is glue code: the real work lives in `ec200a_hal::{gpio,uart,
//! spi,i2c,fs,pm}` (feature `periph`).

#![no_std]
#![no_main]

use ec200a_hal::download;
use ec200a_hal::fs::{self, File, OpenMode};
use ec200a_hal::gpio::{ExtiPin, Input, Output, PinId, Pull, Trigger};
use ec200a_hal::i2c::{I2c0, I2cMode};
use ec200a_hal::os::Task;
use ec200a_hal::pm;
use ec200a_hal::port3;
use ec200a_hal::spi::{Spi, SpiId};
use ec200a_hal::uart::{Uart, UartId};
use ec200a_rt::embassy;
use ec200a_sys::diag;

use embassy_time::Timer;

/// File used by `FS` (removed again before the command returns).
const FS_TEST: &str = "periph_test.bin";
/// Temporary name used by the atomic replace (`write_atomic`).
const FS_TMP: &str = "periph_test.tmp";
/// File kept across reboots by `FS_KEEP` / `FS_READ`.
const FS_KEEP: &str = "periph_keep.bin";

/// Payload written by `FS`, `FS_KEEP`.
const FS_DATA: &[u8] = b"EC200A periph_demo file payload 0123456789\r\n";

/// Line buffer for the REPL.
const LINE_MAX: usize = 64;

// ===========================================================================
// Tiny no-alloc formatting helpers (decimal / hex / ASCII)
// ===========================================================================

fn push_str(buf: &mut [u8], n: &mut usize, s: &[u8]) {
    let take = core::cmp::min(s.len(), buf.len() - *n);
    buf[*n..*n + take].copy_from_slice(&s[..take]);
    *n += take;
}

fn push_u32(buf: &mut [u8], n: &mut usize, mut v: u32) {
    let mut tmp = [0u8; 10];
    let mut i = tmp.len();
    loop {
        i -= 1;
        tmp[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    push_str(buf, n, &tmp[i..]);
}

fn push_i32(buf: &mut [u8], n: &mut usize, v: i32) {
    if v < 0 {
        push_str(buf, n, b"-");
        push_u32(buf, n, v.unsigned_abs());
    } else {
        push_u32(buf, n, v as u32);
    }
}

fn push_hex(buf: &mut [u8], n: &mut usize, v: u32, digits: u32) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    push_str(buf, n, b"0x");
    let mut i = digits;
    while i > 0 {
        i -= 1;
        let nib = ((v >> (i * 4)) & 0xF) as usize;
        push_str(buf, n, &[HEX[nib]]);
    }
}

fn push_hex_bytes(buf: &mut [u8], n: &mut usize, data: &[u8]) {
    for b in data {
        push_hex(buf, n, *b as u32, 2);
    }
}

/// Send whatever was assembled in `buf`.
fn flush(buf: &[u8], n: usize) {
    unsafe {
        let _ = port3::write_all(&buf[..n]);
    }
}

/// `"<tag>: <detail>"` line.
fn put_line(tag: &[u8], detail: &[u8]) {
    let mut buf = [0u8; 224];
    let mut n = 0usize;
    push_str(&mut buf, &mut n, tag);
    push_str(&mut buf, &mut n, b": ");
    push_str(&mut buf, &mut n, detail);
    push_str(&mut buf, &mut n, b"\r\n");
    flush(&buf, n);
}

/// `"ERR <tag> rc=<rc>"` line.
fn put_err(tag: &[u8], rc: i32) {
    let mut buf = [0u8; 96];
    let mut n = 0usize;
    push_str(&mut buf, &mut n, b"ERR ");
    push_str(&mut buf, &mut n, tag);
    push_str(&mut buf, &mut n, b" rc=");
    push_i32(&mut buf, &mut n, rc);
    push_str(&mut buf, &mut n, b"\r\n");
    flush(&buf, n);
}

// ===========================================================================
// GPIO: output ↔ input loopback + ExtInt edge counting
// ===========================================================================

fn cmd_gpio() {
    put_line(
        b"GPIO",
        b"out=GPIO28(pin1,chip117) in=GPIO29(pin2,chip120); 1k wire pin1<->pin2",
    );

    let mut out = match Output::new_with(PinId::Gpio28, false) {
        Ok(o) => o,
        Err(e) => {
            put_err(b"gpio output init", e.code());
            return;
        }
    };
    let mut inp = match Input::with_pull(PinId::Gpio29, Pull::Disable) {
        Ok(i) => i,
        Err(e) => {
            put_err(b"gpio input init", e.code());
            return;
        }
    };

    for high in [true, false] {
        if let Err(e) = out.set_level(high) {
            put_err(b"gpio set_level", e.code());
            return;
        }
        let _ = Task::sleep_ms(5);
        let level = inp.is_high().unwrap_or(false);
        let mut buf = [0u8; 96];
        let mut n = 0usize;
        push_str(&mut buf, &mut n, b"drive=");
        push_u32(&mut buf, &mut n, high as u32);
        push_str(&mut buf, &mut n, b" read=");
        push_u32(&mut buf, &mut n, level as u32);
        push_str(&mut buf, &mut n, b" ");
        push_str(
            &mut buf,
            &mut n,
            if high == level { b"OK" } else { b"MISMATCH" },
        );
        if high != level {
            push_str(&mut buf, &mut n, b" (check the pin1<->pin2 wire)");
        }
        push_str(&mut buf, &mut n, b"\r\n");
        flush(&buf, n);
    }

    let _ = out.set_level(false);
    drop(inp);

    let ext = match ExtiPin::new(PinId::Gpio29, Trigger::Rising, Pull::Down) {
        Ok(x) => x,
        Err(e) => {
            put_err(b"gpio extint init", e.code());
            return;
        }
    };
    ext.reset();
    let mut edges = 0u32;
    for _ in 0..5 {
        let _ = out.set_level(true);
        let _ = Task::sleep_ms(20);
        let _ = out.set_level(false);
        let _ = Task::sleep_ms(20);
        edges += 1;
    }
    let seen = ext.count();
    let mut buf = [0u8; 128];
    let mut n = 0usize;
    push_str(&mut buf, &mut n, b"extint rising edges expected=");
    push_u32(&mut buf, &mut n, edges);
    push_str(&mut buf, &mut n, b" seen=");
    push_u32(&mut buf, &mut n, seen);
    push_str(&mut buf, &mut n, b" ");
    push_str(
        &mut buf,
        &mut n,
        if seen == edges { b"OK" } else { b"MISMATCH" },
    );
    push_str(&mut buf, &mut n, b"\r\n");
    flush(&buf, n);

    drop(ext);
    drop(out);
}

// ===========================================================================
// UART1 loopback
// ===========================================================================

fn cmd_uart1() {
    put_line(
        b"UART1",
        b"115200 8N1 TX=pin63 RX=pin66; 1k wire pin63<->pin66",
    );
    let mut uart = match Uart::new(UartId::Uart1, 115200) {
        Ok(u) => u,
        Err(e) => {
            put_err(b"uart1 open", e.code());
            return;
        }
    };

    let frame = b"UART1-LOOPBACK-0123";
    if let Err(e) = uart.write_all(frame) {
        put_err(b"uart1 write", e.code());
        return;
    }

    let mut rx = [0u8; 32];
    let got = match uart.read_timeout(&mut rx, 500) {
        Ok(g) => g,
        Err(e) => {
            put_err(b"uart1 read", e.code());
            return;
        }
    };

    let mut buf = [0u8; 224];
    let mut n = 0usize;
    push_str(&mut buf, &mut n, b"tx=");
    push_u32(&mut buf, &mut n, frame.len() as u32);
    push_str(&mut buf, &mut n, b" rx=");
    push_u32(&mut buf, &mut n, got as u32);
    push_str(&mut buf, &mut n, b" data=");
    push_hex_bytes(&mut buf, &mut n, &rx[..got]);
    push_str(&mut buf, &mut n, b" ");
    let same = got == frame.len() && &rx[..got] == frame;
    push_str(&mut buf, &mut n, if same { b"OK" } else { b"CHECK" });
    push_str(&mut buf, &mut n, b"\r\n");
    flush(&buf, n);
}

// ===========================================================================
// SPI0 loopback
// ===========================================================================

fn cmd_spi0() {
    put_line(
        b"SPI0",
        b"mode0 clk=812.5kHz MOSI=pin38 MISO=pin39; 1k wire pin38<->pin39",
    );
    let mut spi = match Spi::new(SpiId::Spi0, 0, 0) {
        Ok(s) => s,
        Err(e) => {
            put_err(b"spi0 init", e.code());
            return;
        }
    };

    let mut tx = [0u8; 16];
    let mut i = 0usize;
    while i < tx.len() {
        tx[i] = 0xA0u8.wrapping_add(i as u8);
        i += 1;
    }
    let mut rx = [0u8; 16];
    if let Err(e) = spi.transfer_bytes(&mut rx, &tx) {
        put_err(b"spi0 transfer", e.code());
        return;
    }

    let mut buf = [0u8; 224];
    let mut n = 0usize;
    push_str(&mut buf, &mut n, b"tx=");
    push_hex_bytes(&mut buf, &mut n, &tx);
    push_str(&mut buf, &mut n, b" rx=");
    push_hex_bytes(&mut buf, &mut n, &rx);
    push_str(&mut buf, &mut n, b" ");
    push_str(&mut buf, &mut n, if rx == tx { b"OK" } else { b"CHECK" });
    push_str(&mut buf, &mut n, b"\r\n");
    flush(&buf, n);
}

// ===========================================================================
// I2C0 scan / single read
// ===========================================================================

/// Parse a decimal or `0x`-prefixed hex byte.
fn parse_u8(s: &[u8]) -> Option<u8> {
    if s.is_empty() {
        return None;
    }
    let (digits, radix) = if s.len() > 2 && s[0] == b'0' && (s[1] == b'x' || s[1] == b'X') {
        (&s[2..], 16u32)
    } else {
        (s, 10u32)
    };
    let mut v: u32 = 0;
    for c in digits {
        let d = match *c {
            b'0'..=b'9' => (c - b'0') as u32,
            b'a'..=b'f' => (c - b'a') as u32 + 10,
            b'A'..=b'F' => (c - b'A') as u32 + 10,
            _ => return None,
        };
        if d >= radix {
            return None;
        }
        v = v * radix + d;
        if v > 0xFF {
            return None;
        }
    }
    Some(v as u8)
}

fn cmd_i2c(arg: Option<&[u8]>) {
    put_line(
        b"I2C",
        b"I2C0 SCL=pin41 SDA=pin42; external 1.8V pull-ups required",
    );
    let mut i2c = match I2c0::new(I2cMode::Standard) {
        Ok(i) => i,
        Err(e) => {
            put_err(b"i2c0 init", e.code());
            return;
        }
    };

    if let Some(tok) = arg {
        let addr = match parse_u8(tok) {
            Some(a) => a,
            None => {
                put_line(b"I2C", b"bad address (use decimal or 0x..)");
                return;
            }
        };
        let mut b = [0u8; 1];
        let mut buf = [0u8; 96];
        let mut n = 0usize;
        push_str(&mut buf, &mut n, b"read addr=");
        push_hex(&mut buf, &mut n, addr as u32, 2);
        match i2c.read(addr, &mut b) {
            Ok(()) => {
                push_str(&mut buf, &mut n, b" ACK value=");
                push_hex(&mut buf, &mut n, b[0] as u32, 2);
            }
            Err(e) => {
                push_str(&mut buf, &mut n, b" NAK/err rc=");
                push_i32(&mut buf, &mut n, e.code());
            }
        }
        push_str(&mut buf, &mut n, b"\r\n");
        flush(&buf, n);
        return;
    }

    // Scan 0x08..=0x77, printing ACKed addresses.
    put_line(b"I2C", b"scanning 0x08..0x77 ...");
    let mut found = 0u32;
    let mut buf = [0u8; 256];
    let mut n = 0usize;
    push_str(&mut buf, &mut n, b"ACK:");
    let mut addr = 0x08u8;
    while addr <= 0x77 {
        if i2c.probe(addr) {
            push_str(&mut buf, &mut n, b" ");
            push_hex(&mut buf, &mut n, addr as u32, 2);
            found += 1;
            if n > 200 {
                push_str(&mut buf, &mut n, b"\r\n");
                flush(&buf, n);
                n = 0;
                push_str(&mut buf, &mut n, b"ACK:");
            }
        }
        addr += 1;
    }
    push_str(&mut buf, &mut n, b" total=");
    push_u32(&mut buf, &mut n, found);
    push_str(&mut buf, &mut n, b"\r\n");
    flush(&buf, n);
}

// ===========================================================================
// File API
// ===========================================================================

fn cmd_fs() {
    put_line(b"FS", b"write / read-back / atomic replace / cleanup");

    // 1) plain write
    {
        let mut f = match File::open(FS_TEST, OpenMode::Write) {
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

    // 2) read-back + verify
    let mut rx = [0u8; 64];
    let got = {
        let mut f = match File::open(FS_TEST, OpenMode::Read) {
            Ok(f) => f,
            Err(e) => {
                put_err(b"fs open(rb)", e.code());
                return;
            }
        };
        match f.read(&mut rx) {
            Ok(g) => g,
            Err(e) => {
                put_err(b"fs read", e.code());
                return;
            }
        }
    };
    let ok_read = got == FS_DATA.len() && &rx[..got] == FS_DATA;

    let mut buf = [0u8; 128];
    let mut n = 0usize;
    push_str(&mut buf, &mut n, b"write+read bytes=");
    push_u32(&mut buf, &mut n, got as u32);
    push_str(&mut buf, &mut n, b" ");
    push_str(&mut buf, &mut n, if ok_read { b"OK" } else { b"MISMATCH" });
    push_str(&mut buf, &mut n, b"\r\n");
    flush(&buf, n);

    // 3) size via ql_stat
    match fs::stat(FS_TEST) {
        Ok(st) => {
            let mut buf = [0u8; 96];
            let mut n = 0usize;
            push_str(&mut buf, &mut n, b"stat size=");
            push_u32(&mut buf, &mut n, st.size());
            push_str(&mut buf, &mut n, b" attrib=");
            push_hex(&mut buf, &mut n, st.attrib(), 8);
            push_str(&mut buf, &mut n, b"\r\n");
            flush(&buf, n);
        }
        Err(e) => put_err(b"fs stat", e.code()),
    }

    // 4) atomic replace through the temp file
    if let Err(e) = fs::write_atomic(FS_TEST, FS_TMP, b"atomic-v2") {
        put_err(b"fs write_atomic", e.code());
        return;
    }
    let mut rx2 = [0u8; 16];
    let got2 = match File::open(FS_TEST, OpenMode::Read) {
        Ok(mut f) => f.read(&mut rx2).unwrap_or(0),
        Err(e) => {
            put_err(b"fs open(rb) after replace", e.code());
            return;
        }
    };
    let ok_atomic = got2 == 9 && &rx2[..got2] == b"atomic-v2";
    let mut buf = [0u8; 128];
    let mut n = 0usize;
    push_str(&mut buf, &mut n, b"atomic replace bytes=");
    push_u32(&mut buf, &mut n, got2 as u32);
    push_str(&mut buf, &mut n, b" data=");
    push_str(&mut buf, &mut n, &rx2[..got2]);
    push_str(&mut buf, &mut n, b" ");
    push_str(
        &mut buf,
        &mut n,
        if ok_atomic { b"OK" } else { b"MISMATCH" },
    );
    push_str(&mut buf, &mut n, b"\r\n");
    flush(&buf, n);

    // 5) cleanup
    let rm_tmp = fs::remove(FS_TMP).is_ok();
    let rm_test = fs::remove(FS_TEST).is_ok();
    let mut buf = [0u8; 96];
    let mut n = 0usize;
    push_str(&mut buf, &mut n, b"cleanup tmp=");
    push_u32(&mut buf, &mut n, rm_tmp as u32);
    push_str(&mut buf, &mut n, b" test=");
    push_u32(&mut buf, &mut n, rm_test as u32);
    push_str(&mut buf, &mut n, b" exists=");
    push_u32(&mut buf, &mut n, fs::exists(FS_TEST) as u32);
    push_str(&mut buf, &mut n, b"\r\n");
    flush(&buf, n);
}

fn cmd_fs_keep() {
    match fs::write_atomic(FS_KEEP, "periph_keep.tmp", FS_DATA) {
        Ok(()) => put_line(b"FS_KEEP", b"written; reboot then FS_READ"),
        Err(e) => put_err(b"fs_keep write_atomic", e.code()),
    }
}

fn cmd_fs_read() {
    let mut rx = [0u8; 64];
    let got = match File::open(FS_KEEP, OpenMode::Read) {
        Ok(mut f) => f.read(&mut rx).unwrap_or(0),
        Err(e) => {
            put_err(b"fs_read open", e.code());
            return;
        }
    };
    let mut buf = [0u8; 160];
    let mut n = 0usize;
    push_str(&mut buf, &mut n, b"bytes=");
    push_u32(&mut buf, &mut n, got as u32);
    push_str(&mut buf, &mut n, b" data=");
    push_str(&mut buf, &mut n, &rx[..got]);
    push_str(&mut buf, &mut n, b"\r\n");
    flush(&buf, n);
}

// ===========================================================================
// Low power
// ===========================================================================

fn cmd_pm() {
    let mut buf = [0u8; 160];
    let mut n = 0usize;
    let rc = pm::autosleep_enable(true).map_or_else(|e| e.code(), |_| 0);
    push_str(&mut buf, &mut n, b"autosleep_enable(1) rc=");
    push_i32(&mut buf, &mut n, rc);
    push_str(&mut buf, &mut n, b" usb=");
    push_i32(&mut buf, &mut n, pm::usb_connect_state());
    push_str(&mut buf, &mut n, b"\r\n");
    flush(&buf, n);

    match pm::SleepLock::acquire(0x504D_5F31) {
        Ok(lock) => {
            let mut buf = [0u8; 128];
            let mut n = 0usize;
            push_str(&mut buf, &mut n, b"SleepLock held usb=");
            push_i32(&mut buf, &mut n, pm::usb_connect_state());
            push_str(&mut buf, &mut n, b"\r\n");
            flush(&buf, n);
            drop(lock);
            let mut buf = [0u8; 128];
            let mut n = 0usize;
            push_str(&mut buf, &mut n, b"SleepLock released usb=");
            push_i32(&mut buf, &mut n, pm::usb_connect_state());
            push_str(&mut buf, &mut n, b" PM OK\r\n");
            flush(&buf, n);
        }
        Err(e) => put_err(b"sleep_lock acquire", e.code()),
    }
}

// ===========================================================================
// Shell
// ===========================================================================

fn is_token(c: &[u8]) -> bool {
    matches!(
        c,
        b"PING"
            | b"GPIO"
            | b"UART1"
            | b"SPI0"
            | b"I2C"
            | b"FS"
            | b"FS_KEEP"
            | b"FS_READ"
            | b"PM"
            | b"BOOT"
    )
}

/// Handle one REPL line (CR/LF already stripped).
fn dispatch(line: &[u8]) {
    let mut cmd = line;
    while let Some((&last, rest)) = cmd.split_last() {
        if last == b' ' || last == b'\t' || last == b'\r' {
            cmd = rest;
        } else {
            break;
        }
    }
    let (head, arg) = match cmd.iter().position(|b| *b == b' ' || *b == b'\t') {
        Some(p) => {
            let mut a = &cmd[p + 1..];
            while let Some((&f, rest)) = a.split_first() {
                if f == b' ' || f == b'\t' {
                    a = rest;
                } else {
                    break;
                }
            }
            (&cmd[..p], Some(a))
        }
        None => (cmd, None),
    };

    match head {
        b"PING" => put_line(b"PING", b"PONG"),
        b"GPIO" => cmd_gpio(),
        b"UART1" => cmd_uart1(),
        b"SPI0" => cmd_spi0(),
        b"I2C" => cmd_i2c(arg),
        b"FS" => cmd_fs(),
        b"FS_KEEP" => cmd_fs_keep(),
        b"FS_READ" => cmd_fs_read(),
        b"PM" => cmd_pm(),
        b"BOOT" => unsafe { download::enter_download() },
        _ => put_line(
            b"periph",
            b"commands: PING GPIO UART1 SPI0 I2C[ addr] FS FS_KEEP FS_READ PM BOOT",
        ),
    }
}

#[embassy_executor::task]
async fn heartbeat_task() {
    let mut n: u32 = 0;
    loop {
        Timer::after_millis(3000).await;
        n = n.wrapping_add(1);
        let mut buf = [0u8; 64];
        let mut i = 0usize;
        push_str(&mut buf, &mut i, b"periph alive #");
        push_u32(&mut buf, &mut i, n);
        push_str(&mut buf, &mut i, b"\r\n");
        flush(&buf, i);
    }
}

#[embassy_executor::task]
async fn command_task() {
    let mut line = [0u8; LINE_MAX];
    let mut n = 0usize;
    let mut tmp = [0u8; 32];

    loop {
        Timer::after_millis(10).await;

        let mut rounds = 0u32;
        while rounds < 8 {
            let avail = unsafe { port3::rx_len() };
            if avail <= 0 {
                break;
            }
            let want = if avail > 32 { 32usize } else { avail as usize };
            let got = unsafe { port3::read(&mut tmp[..want]) };
            if got <= 0 {
                break;
            }
            let mut i = 0usize;
            while i < got as usize {
                let b = tmp[i];
                i += 1;
                if b == b'\r' || b == b'\n' {
                    if n > 0 {
                        dispatch(&line[..n]);
                        n = 0;
                    }
                    continue;
                }
                if n < line.len() {
                    line[n] = b;
                    n += 1;
                }
                if is_token(&line[..n]) {
                    dispatch(&line[..n]);
                    n = 0;
                } else if n == line.len() {
                    n = 0;
                    put_line(b"periph", b"line too long");
                }
            }
            rounds += 1;
        }
    }
}

// ===========================================================================
// Application entry
// ===========================================================================

/// Never-reset idle loop for init failures (records the error in diag first).
fn idle() -> ! {
    loop {
        let _ = Task::sleep_ms(1000);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rust_main(_arg: usize) {
    unsafe {
        // 1) USB REPL port 3: force TX gate, open.  Nothing else is touched, so
        //    power-up never drives an external pin.
        let gate_before = port3::enable_tx();
        let open_rc = port3::open();
        diag::write(diag::OFF_GATE_BEFORE, gate_before as u32);
        diag::write(diag::OFF_OPEN_RC, open_rc as u32);

        // 2) ThreadX-backed embassy runtime for the main-thread executor.
        let rc = embassy::init();
        if rc != 0 {
            diag::write(diag::OFF_TASK_RC, rc as u32);
            idle();
        }

        let spawner = embassy::spawner();
        match heartbeat_task() {
            Ok(token) => spawner.spawn(token),
            Err(_) => {
                diag::write(diag::OFF_TASK_RC, 0xE001);
            }
        }
        match command_task() {
            Ok(token) => spawner.spawn(token),
            Err(_) => {
                diag::write(diag::OFF_TASK_RC, 0xE002);
            }
        }

        put_line(
            b"periph_demo",
            b"ready; commands: PING GPIO UART1 SPI0 I2C[ addr] FS FS_KEEP FS_READ PM BOOT",
        );

        // 3) Executor main loop (never returns).
        embassy::run();
    }
}
