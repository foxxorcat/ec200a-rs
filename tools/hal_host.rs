//! Native tests of the drivers via tools/test_hal.py. Only OS and ABI calls
//! are simulated. The async bus actually crosses the production worker slot.
#![allow(dead_code)]
extern crate self as ec200a_sys;
extern crate self as embassy_time;

use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::task::{Context, Poll, Wake, Waker};
use std::{future::Future, pin::pin, sync::Arc, thread};

#[path = "../crates/ec200a-hal/src/compat02.rs"]
mod compat02;
#[path = "../crates/ec200a-hal/src/delay.rs"]
mod delay;
#[path = "../crates/ec200a-hal/src/gpio.rs"]
mod gpio;
#[path = "../crates/ec200a-hal/src/i2c.rs"]
mod i2c;
#[path = "../crates/ec200a-hal/src/io06.rs"]
mod io06;
#[path = "../crates/ec200a-hal/src/periph.rs"]
mod periph;
#[path = "../crates/ec200a-hal/src/peripherals.rs"]
mod peripherals;
#[path = "../crates/ec200a-hal/src/port3.rs"]
mod port3;
#[path = "../crates/ec200a-hal/src/spi.rs"]
mod spi;
#[path = "../crates/ec200a-hal/src/uart.rs"]
mod uart;
#[path = "../crates/ec200a-hal/src/worker.rs"]
mod worker;
use periph::Error;
use peripherals::{Gpio35, Peri};

struct Notify(thread::Thread);
impl Wake for Notify {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}
fn run<T>(f: impl Future<Output = T>) -> T {
    let waker = Waker::from(Arc::new(Notify(thread::current())));
    let mut f = pin!(f);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut Context::from_waker(&waker)) {
            return v;
        }
        thread::park();
    }
}
struct Timer;
impl Timer {
    async fn after_millis(_: u64) {
        // Yield once so a test can observe timer-based waits without sleeping.
        let mut yielded = false;
        std::future::poll_fn(|cx| {
            if yielded {
                return Poll::Ready(());
            }
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        })
        .await
    }
}
mod waker {
    use std::{sync::Mutex, task::Waker};
    pub struct WakerSlot(Mutex<Option<Waker>>);
    impl WakerSlot {
        pub const fn new() -> Self {
            Self(Mutex::new(None))
        }
        pub fn register(&self, w: &Waker) {
            *self.0.lock().unwrap() = Some(w.clone());
        }
        pub fn clear(&self) {
            self.0.lock().unwrap().take();
        }
        pub fn wake(&self) {
            let item = self.0.lock().unwrap().take();
            if let Some(w) = item {
                w.wake();
            }
        }
    }
}
mod os {
    use super::*;
    use std::sync::mpsc;
    pub type MutexGuard<'a, T> = std::sync::MutexGuard<'a, T>;
    pub const WAIT_FOREVER_MS: u32 = u32::MAX;
    pub struct Mutex<T>(std::sync::Mutex<T>);
    impl<T> Mutex<T> {
        pub fn new(v: T) -> Result<Self, Error> {
            Ok(Self(std::sync::Mutex::new(v)))
        }
        pub fn lock_timeout(&self, ms: u32) -> Result<MutexGuard<'_, T>, Error> {
            assert_eq!(ms, WAIT_FOREVER_MS);
            Ok(self.0.lock().unwrap())
        }
    }
    pub type Error = periph::Error;
    pub struct Semaphore(mpsc::Sender<()>, std::sync::Mutex<mpsc::Receiver<()>>);
    impl Semaphore {
        pub fn new(count: u32) -> Result<Self, Error> {
            assert_eq!(count, 0);
            let (tx, rx) = mpsc::channel();
            Ok(Self(tx, std::sync::Mutex::new(rx)))
        }
        pub fn wait_forever(&self) -> Result<(), Error> {
            self.1.lock().unwrap().recv().unwrap();
            Ok(())
        }
        pub fn release(&self) -> Result<(), Error> {
            self.0.send(()).unwrap();
            Ok(())
        }
    }
    pub static TICKS: AtomicU32 = AtomicU32::new(0);
    pub fn systicks() -> u32 {
        TICKS.load(SeqCst)
    }
    pub struct Task;
    impl Task {
        pub fn sleep_ms(ms: u32) -> Result<(), Error> {
            assert!(ms != 0 && ms != u32::MAX);
            TICKS.fetch_add(ms.max(5) / 5, SeqCst);
            Ok(())
        }
        pub fn spawn(
            cb: unsafe extern "C" fn(usize),
            arg: usize,
            _: u32,
            _: u32,
            _: &[u8],
        ) -> Result<thread::JoinHandle<()>, Error> {
            Ok(thread::spawn(move || unsafe { cb(arg) }))
        }
    }
}
mod addr {
    pub const UART_BAUD: u32 = 115200;
    pub const UART_PORT_REPL: u32 = 3;
    pub const USB_TX_GATE: usize = 0; // never accessed on the host
}
mod ffi {
    use super::*;
    use std::sync::atomic::AtomicI32;
    pub static GPIO_RESULT: AtomicI32 = AtomicI32::new(0);
    pub static I2C_CALLS: AtomicU32 = AtomicU32::new(0);
    pub static CLOSE: AtomicU32 = AtomicU32::new(0);
    pub static READS: AtomicU32 = AtomicU32::new(0);
    pub static WRITES: AtomicU32 = AtomicU32::new(0);
    pub static CALLBACKS: AtomicU32 = AtomicU32::new(0);
    pub unsafe fn ql_gpio_init(_: u32, _: u32, _: u32, _: u32) -> i32 {
        0
    }
    pub unsafe fn ql_gpio_deinit(_: u32) -> i32 {
        0
    }
    pub unsafe fn ql_gpio_set_level(_: u32, _: u32) -> i32 {
        GPIO_RESULT.load(SeqCst)
    }
    pub unsafe fn ql_gpio_set_direction(_: u32, _: u32) -> i32 {
        0
    }
    pub unsafe fn ql_gpio_set_pull(_: u32, _: u32) -> i32 {
        0
    }
    pub unsafe fn ql_check_pin_net_mode(_: u32, _: u32) {}
    pub unsafe fn ql_i2c_init(_: u32, _: u32) -> i32 {
        0
    }
    pub unsafe fn ql_i2c_write_ext(
        port: u32,
        addr: u32,
        _: *const u8,
        cmd: u32,
        buf: *const u8,
        n: u32,
    ) -> i32 {
        assert_eq!((port, addr, cmd), (0, 0x7f, 0));
        assert_eq!(
            unsafe { std::slice::from_raw_parts(buf, n as usize) },
            &[3, 4]
        );
        I2C_CALLS.fetch_add(1, SeqCst);
        0
    }
    pub unsafe fn ql_i2c_read_ext_delay(
        port: u32,
        addr: u32,
        cmd: *const u8,
        size: u32,
        buf: *mut u8,
        n: u32,
        delay: u32,
    ) -> i32 {
        assert_eq!((port, delay), (0, 0));
        assert!(n > 0);
        I2C_CALLS.fetch_add(1, SeqCst);
        if addr == 0x20 {
            return -308;
        }
        assert_eq!(addr, 0x51);
        if size != 0 {
            assert_eq!(
                unsafe { std::slice::from_raw_parts(cmd, size as usize) },
                &[1, 2]
            );
        }
        for i in 0..n {
            unsafe { buf.add(i as usize).write(i as u8) }
        }
        0
    }
    pub unsafe fn ql_spi_init(port: u32, mode: u32, clk: u32) -> i32 {
        assert_eq!((port, mode, clk), (0, 0, 7));
        0
    }
    pub static SPI_GATE: std::sync::LazyLock<std::sync::Barrier> =
        std::sync::LazyLock::new(|| std::sync::Barrier::new(2));
    pub static HOLD_SPI: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    pub unsafe fn ql_spi_write(_: u32, _: *const u8, n: u32) -> i32 {
        assert!(n > 0);
        if HOLD_SPI.swap(false, SeqCst) {
            SPI_GATE.wait();
            SPI_GATE.wait();
        }
        0
    }
    pub unsafe fn ql_spi_read(_: u32, rx: *mut u8, n: u32) -> i32 {
        assert!(n > 0);
        unsafe { rx.write_bytes(0xaa, n as usize) };
        0
    }
    pub unsafe fn ql_spi_write_read(_: u32, rx: *mut u8, tx: *const u8, n: u32) -> i32 {
        assert_ne!(rx.cast_const(), tx);
        unsafe { tx.copy_to_nonoverlapping(rx, n as usize) };
        0
    }
    pub unsafe fn ql_uart_open(_: u32, _: u32, _: u32) -> i32 {
        0
    }
    pub unsafe fn ql_uart_close(_: u32) -> i32 {
        CLOSE.fetch_add(1, SeqCst);
        0
    }
    pub unsafe fn ql_uart_set_dcbconfig(_: u32, _: *const u8) -> i32 {
        0
    }
    pub unsafe fn ql_uart_register_cb(_: u32, _: *const ()) -> i32 {
        CALLBACKS.fetch_add(1, SeqCst);
        0
    }
    pub unsafe fn ql_uart_read(_: u32, b: *mut u8, n: u32) -> i32 {
        assert!(n > 0);
        if READS.fetch_add(1, SeqCst) % 2 == 0 {
            return 0;
        }
        unsafe { b.write(42) };
        1
    }
    pub unsafe fn ql_uart_write(_: u32, _: *const u8, n: u32) -> i32 {
        assert!(n > 0);
        if WRITES.fetch_add(1, SeqCst) == 0 {
            return 0;
        }
        n.min(2) as i32
    }
    pub static LEVEL: AtomicU32 = AtomicU32::new(0);
    pub static UNREGISTER: AtomicU32 = AtomicU32::new(0);
    pub unsafe fn ql_gpio_get_level(_: u32, b: *mut u8) -> i32 {
        unsafe { b.write(LEVEL.load(SeqCst) as u8) };
        0
    }
    pub unsafe fn ql_eint_register(_: u32, _: u32, _: u32, _: *const (), _: *const ()) -> i32 {
        0
    }
    pub unsafe fn ql_eint_enable(_: u32, _: u32) -> i32 {
        unreachable!()
    }
    pub unsafe fn ql_eint_enable_wakeup(_: u32, _: u32) -> i32 {
        LEVEL.store(1, SeqCst); // level changed just before the interrupt was enabled
        GPIO_RESULT.load(SeqCst)
    }
    pub unsafe fn ql_eint_disable(_: u32) -> i32 {
        unreachable!()
    }
    pub unsafe fn ql_eint_disable_wakeup(_: u32) -> i32 {
        0
    }
    pub unsafe fn ql_eint_unregister(_: u32) -> i32 {
        UNREGISTER.fetch_add(1, SeqCst);
        0
    }
    pub unsafe fn ql_uart_get_rx_data_len(_: u32) -> i32 {
        unreachable!()
    }
}

#[test]
fn delay_rounds_up_adds_phase_and_handles_wrap() {
    use embedded_hal::delay::DelayNs;
    use os::{TICKS, systicks};
    let mut d = delay::Delay;
    TICKS.store(u32::MAX, SeqCst);
    d.delay_ns(0);
    assert_eq!(systicks(), u32::MAX);
    d.delay_ns(1);
    assert_eq!(systicks(), 1);
    d.delay_us(5_001);
    assert_eq!(systicks(), 4);
    d.delay_ms(u32::MAX);
    assert_eq!(systicks(), 5 + u32::MAX / 5);
    use embedded_hal_02::blocking::delay as legacy;
    let start = systicks();
    legacy::DelayUs::delay_us(&mut d, 0u8);
    legacy::DelayUs::delay_us(&mut d, 5_001u16);
    legacy::DelayMs::delay_ms(&mut d, 5u32);
    assert_eq!(systicks() - start, 5);
}

#[test]
fn output_remembers_only_successful_drive_levels() {
    use embedded_hal::digital::StatefulOutputPin;
    let mut pin = Peri::new(peripherals::Gpio28);
    let mut out = gpio::Output::new_with(pin.reborrow(), true).unwrap();
    assert!(out.is_set_high().unwrap());
    out.toggle().unwrap();
    ffi::GPIO_RESULT.store(-1, SeqCst);
    assert_eq!(out.set_high(), Err(Error(-1)));
    assert!(out.is_set_low().unwrap());
    ffi::GPIO_RESULT.store(0, SeqCst);
    drop(out);
    let mut flex = gpio::Flex::new(pin).unwrap();
    assert!(flex.toggle().is_err());
    flex.set_output(false).unwrap();
    flex.toggle().unwrap();
    assert!(flex.is_set_high().unwrap());
    flex.set_input(gpio::Pull::Up).unwrap();
    assert!(flex.is_set_low().is_err());
    assert!(flex.set_low().is_err());
    use embedded_hal_02::digital::v2 as legacy;
    assert_eq!(
        legacy::ToggleableOutputPin::toggle(&mut flex),
        Err(Error::INVALID_ARG)
    );
    ffi::LEVEL.store(1, SeqCst);
    assert!(legacy::InputPin::is_high(&flex).unwrap());
    flex.set_output(false).unwrap();
    legacy::ToggleableOutputPin::toggle(&mut flex).unwrap();
    assert!(flex.is_set_high().unwrap());
    flex.toggle().unwrap();
    assert!(legacy::StatefulOutputPin::is_set_low(&flex).unwrap());
    ffi::LEVEL.store(0, SeqCst);
}

#[test]
fn i2c_preserves_bus_phases_and_rejects_before_dispatch() {
    use embedded_hal::i2c::{
        Error as _, ErrorKind, I2c,
        Operation::{Read, Write},
    };
    use embedded_hal_async::i2c::I2c as AsyncI2c;
    use i2c::{I2c0, I2cMode};
    ffi::I2C_CALLS.store(0, SeqCst);
    let mut token = Peri::new(peripherals::I2c0);
    let mut sda = Peri::new(Gpio35);
    let mut b = I2c0::new_blocking(token.reborrow(), sda.reborrow(), I2cMode::Standard).unwrap();
    let mut x = [9; 2];
    let mut y = [9; 1];
    assert_eq!(b.write(1, &[]), Err(Error::INVALID_ARG));
    assert_eq!(b.read(0x80, &mut x), Err(Error::INVALID_ARG));
    assert!(b.write_read(1, &[], &mut x).is_err());
    assert!(b.read(1, &mut []).is_err());
    assert!(b.write_read(1, &[1], &mut []).is_err());
    assert_eq!(
        b.transaction(1, &mut [Read(&mut x), Write(&[1])]),
        Err(Error::UNSUPPORTED)
    );
    assert!(
        b.transaction(1, &mut [Write(&[0; 256]), Write(&[1])])
            .is_err()
    );
    assert!(b.transaction(0xff, &mut []).is_err());
    b.transaction(0, &mut []).unwrap();
    assert_eq!(ffi::I2C_CALLS.load(SeqCst), 0);
    b.transaction(0x7f, &mut [Write(&[3]), Write(&[4])])
        .unwrap();
    b.transaction(
        0x51,
        &mut [Write(&[1]), Write(&[2]), Read(&mut x), Read(&mut y)],
    )
    .unwrap();
    assert_eq!((x, y), ([0, 1], [2]));
    assert_eq!(ffi::I2C_CALLS.load(SeqCst), 2);
    let mut b = I2c0::new_async(token, sda, I2cMode::Standard).unwrap();
    assert!(run(b.write(1, &[])).is_err());
    assert!(run(b.read(128, &mut x)).is_err());
    assert!(run(b.read(1, &mut [0; 257])).is_err());
    assert!(run(b.write_read(1, &[2], &mut [])).is_err());
    assert!(run(b.transaction(1, &mut [Read(&mut x), Write(&[1])])).is_err());
    assert_eq!(ffi::I2C_CALLS.load(SeqCst), 2);
    run(b.transaction(0x51, &mut [Write(&[1, 2]), Read(&mut y), Read(&mut x)])).unwrap();
    assert_eq!((y, x), ([0], [1, 2]));
    let err = run(b.read(0x20, &mut x)).unwrap_err();
    assert_eq!(x, [1, 2]); // failed job must not copy stale static RX
    assert_eq!(err.code(), -308);
    assert_eq!(err.kind(), ErrorKind::Bus);
    assert_eq!(Error::INVALID_ARG.kind(), ErrorKind::Other);
    assert_eq!(ffi::I2C_CALLS.load(SeqCst), 4);
}

#[test]
fn legacy_i2c_checks_before_ffi_and_shares_the_bus() {
    use embedded_hal::i2c::I2c;
    use embedded_hal_02::blocking::i2c::{Read, Write, WriteRead};
    let mut bus = i2c::I2c0::new_blocking(
        Peri::new(peripherals::I2c0),
        Peri::new(Gpio35),
        i2c::I2cMode::Standard,
    )
    .unwrap();
    let mut buf = [9; 2];
    ffi::I2C_CALLS.store(0, SeqCst);
    for result in [
        Read::read(&mut bus, 128, &mut buf),
        Read::read(&mut bus, 1, &mut []),
        Write::write(&mut bus, 0x7f, &[]),
        Write::write(&mut bus, 0x80, &[1]),
        WriteRead::write_read(&mut bus, 0xff, &[1], &mut buf),
        WriteRead::write_read(&mut bus, 1, &[], &mut buf),
        WriteRead::write_read(&mut bus, 1, &[1], &mut []),
    ] {
        assert_eq!(result, Err(Error::INVALID_ARG));
    }
    assert_eq!(ffi::I2C_CALLS.load(SeqCst), 0);
    Write::write(&mut bus, 0x7f, &[3, 4]).unwrap();
    WriteRead::write_read(&mut bus, 0x51, &[1, 2], &mut buf).unwrap();
    assert_eq!(buf, [0, 1]);
    assert_eq!(Read::read(&mut bus, 0x20, &mut buf), Err(Error(-308)));
    I2c::read(&mut bus, 0x51, &mut buf).unwrap();
    assert_eq!(ffi::I2C_CALLS.load(SeqCst), 4);
}

#[test]
fn spi_empty_unequal_and_in_place() {
    use embedded_hal::spi::SpiBus;
    use peripherals::*;
    let mut bus = spi::Spi::new_blocking(
        Peri::new(Spi0),
        Peri::new(Gpio10),
        Peri::new(Gpio12),
        Peri::new(Gpio13),
        Peri::new(Gpio11),
        0,
        0,
    )
    .unwrap();
    bus.write(&[]).unwrap();
    bus.read(&mut []).unwrap();
    let mut rx = [0; 65];
    bus.transfer(&mut rx, &[3; 64]).unwrap();
    assert_eq!(rx[63..], [3, 0xaa]);
    let expected = rx;
    bus.transfer_in_place(&mut rx).unwrap();
    assert_eq!(rx, expected);
    bus.transfer(&mut rx, &[7; 66]).unwrap();
    assert_eq!(rx, [7; 65]);
    use embedded_hal_02::blocking::spi as legacy;
    legacy::Write::write(&mut bus, &[]).unwrap();
    legacy::Write::write(&mut bus, &[1, 2]).unwrap();
    let ptr = rx.as_ptr();
    let data = legacy::Transfer::transfer(&mut bus, &mut rx).unwrap();
    assert_eq!(data.as_ptr(), ptr);
    assert_eq!(data, [7; 65]);
    bus.flush().unwrap();
}

#[test]
fn spi_flush_waits_for_cancelled_worker_ffi() {
    use embedded_hal_async::spi::SpiBus;
    use peripherals::*;
    let mut bus = spi::Spi::new_async(
        Peri::new(Spi0),
        Peri::new(Gpio10),
        Peri::new(Gpio12),
        Peri::new(Gpio13),
        Peri::new(Gpio11),
        0,
        0,
    )
    .unwrap();
    let mut cx = Context::from_waker(Waker::noop());
    ffi::HOLD_SPI.store(true, SeqCst);
    {
        let mut transfer = pin!(bus.write(&[7]));
        assert!(transfer.as_mut().poll(&mut cx).is_pending());
        ffi::SPI_GATE.wait(); // The worker is inside ql_spi_write.
    }
    {
        let mut flush = pin!(bus.flush());
        let waiting = flush.as_mut().poll(&mut cx);
        ffi::SPI_GATE.wait();
        assert!(waiting.is_pending());
        run(flush).unwrap();
    }
    let mut data = [42; 257];
    run(bus.transfer_in_place(&mut data)).unwrap();
    assert_eq!(data, [42; 257]);
    assert_eq!(
        pin!(bus.flush()).as_mut().poll(&mut cx),
        Poll::Ready(Ok(()))
    );
}

#[test]
fn port3_reports_short_io_and_registers_only_for_async_rx() {
    use embedded_io::{Read, Write};
    use embedded_io_async::{Read as ARead, Write as AWrite};
    ffi::CALLBACKS.store(0, SeqCst);
    let mut p = port3::Port3::new(Peri::new(peripherals::Port3));
    let mut buf = [0; 4];
    assert_eq!(run(ARead::read(&mut p, &mut [])), Ok(0));
    assert_eq!(ffi::CALLBACKS.load(SeqCst), 0);
    assert_eq!(Read::read(&mut p, &mut buf), Ok(1));
    assert_eq!(buf[0], 42);
    ffi::WRITES.store(0, SeqCst);
    assert_eq!(Write::write(&mut p, &buf), Ok(2));
    assert_eq!(ffi::WRITES.load(SeqCst), 2);
    assert_eq!(Write::write(&mut p, &[]), Ok(0));
    Write::write_all(&mut p, &buf).unwrap();
    Write::flush(&mut p).unwrap();
    assert_eq!(ffi::WRITES.load(SeqCst), 4);
    for _ in 0..2 {
        assert_eq!(run(ARead::read(&mut p, &mut buf)), Ok(1));
    }
    assert_eq!(ffi::CALLBACKS.load(SeqCst), 1);
    assert_eq!(run(AWrite::write(&mut p, &buf)), Ok(2));
    run(AWrite::flush(&mut p)).unwrap();
    assert_eq!(embedded_io_06::Read::read(&mut p, &mut buf), Ok(1));
    assert_eq!(embedded_io_06::Write::write(&mut p, &buf), Ok(2));
    embedded_io_06::Write::flush(&mut p).unwrap();
    assert_eq!(
        run(embedded_io_async_06::Read::read(&mut p, &mut buf)),
        Ok(1)
    );
    assert_eq!(run(embedded_io_async_06::Write::write(&mut p, &buf)), Ok(2));
    run(embedded_io_async_06::Write::flush(&mut p)).unwrap();
    assert_eq!(ffi::CALLBACKS.load(SeqCst), 1);
}

#[test]
fn uart_split_last_half_closes_once() {
    use peripherals::*;
    ffi::CLOSE.store(0, SeqCst);
    let u = uart::Uart::new_async(
        Peri::new(Uart1),
        Peri::new(Gpio44),
        Peri::new(Gpio45),
        115200,
    )
    .unwrap();
    let (mut tx, mut rx) = u.split();
    assert_eq!(
        run(embedded_io_async_06::Write::write(&mut tx, &[1, 2, 3])),
        Ok(2)
    );
    run(embedded_io_async::Write::flush(&mut tx)).unwrap();
    drop(tx);
    assert_eq!(ffi::CLOSE.load(SeqCst), 0);
    assert_eq!(run(rx.read(&mut [0; 4])), Ok(1));
    assert_eq!(
        run(embedded_io_async_06::Read::read(&mut rx, &mut [0; 4])),
        Ok(1)
    );
    drop(rx);
    assert_eq!(ffi::CLOSE.load(SeqCst), 1);
}

#[test]
fn uart_dual_io_short_transfers_and_error_kinds() {
    use embedded_io_06::{Error as _, ErrorKind, Read, Write};
    use peripherals::*;
    let mut u = uart::Uart::new_blocking(
        Peri::new(Uart1),
        Peri::new(Gpio44),
        Peri::new(Gpio45),
        115200,
    )
    .unwrap();
    let mut buf = [0; 3];
    assert_eq!(Read::read(&mut u, &mut []), Ok(0));
    assert_eq!(Read::read(&mut u, &mut buf), Ok(1));
    assert_eq!(embedded_io::Write::write(&mut u, &buf), Ok(2));
    let (mut tx, mut rx) = u.split();
    assert_eq!(Read::read(&mut rx, &mut buf), Ok(1));
    assert_eq!(Write::write(&mut tx, &buf), Ok(2));
    Write::flush(&mut tx).unwrap();
    assert_eq!(Error::INVALID_ARG.kind(), ErrorKind::InvalidInput);
    assert_eq!(Error::UNSUPPORTED.kind(), ErrorKind::Unsupported);
    assert_eq!(Error(-9).kind(), ErrorKind::NotConnected);
    assert_eq!(Error(-8).kind(), ErrorKind::Other);
}

#[test]
fn exti_rechecks_level_and_releases_cancelled_or_failed_registration() {
    let mut input =
        gpio::ExtiInput::new(Peri::new(peripherals::Gpio29), gpio::Pull::Disable).unwrap();
    run(input.wait_for_high()).unwrap();
    assert_eq!(ffi::UNREGISTER.load(SeqCst), 1);
    drop(input.wait_for_any_edge());
    assert_eq!(ffi::UNREGISTER.load(SeqCst), 2);
    ffi::GPIO_RESULT.store(-1, SeqCst);
    assert_eq!(run(input.wait_for_falling_edge()), Err(Error(-1)));
    assert_eq!(ffi::UNREGISTER.load(SeqCst), 3);
    ffi::GPIO_RESULT.store(0, SeqCst);
}

#[path = "../crates/ec200a-hal/src/rng.rs"]
mod rng;

#[test]
fn rng_three_versions_share_one_stream() {
    use rng::Rng;
    assert_eq!(std::mem::size_of::<Rng>(), 16);
    let mut r = Rng::seed_from_u64(42);
    let mut reference = <Rng as rand_core_06::SeedableRng>::seed_from_u64(42);
    assert_eq!(
        rand_core_06::RngCore::next_u32(&mut r),
        reference.next_u32()
    );
    assert_eq!(
        rand_core_09::RngCore::next_u64(&mut r),
        reference.next_u64()
    );
    assert_eq!(
        rand_core::TryRng::try_next_u32(&mut r),
        Ok(reference.next_u32())
    );
    assert_eq!(rand_core::Rng::next_u64(&mut r), reference.next_u64());
    let mut bytes = [0xff; 19];
    let mut expected = [0xff; 19];
    for len in 0..=17 {
        let dst = &mut bytes[1..1 + len];
        match len % 4 {
            0 => rand_core_06::RngCore::try_fill_bytes(&mut r, dst).unwrap(),
            1 => rand_core_09::RngCore::fill_bytes(&mut r, dst),
            2 => rand_core::TryRng::try_fill_bytes(&mut r, dst).unwrap(),
            _ => r.try_fill_bytes(dst).unwrap(),
        }
        reference.fill_bytes(&mut expected[1..1 + len]);
        assert_eq!(bytes, expected);
    }
    assert_ne!(bytes, [0xff; 19]);
    assert_eq!(r.next_u32(), reference.next_u32());
}

#[test]
fn rng_explicit_seed_and_clock_are_reproducible() {
    use rng::Rng;
    let mut seed = [0u8; 16];
    seed[0] = 42;
    seed[8] = 109; // PCG reference state 42, stream 54, increment 109.
    let mut r = Rng::from_seed(seed);
    r.fill_bytes(&mut []);
    assert_eq!(r.next_u32(), 0xa15c_02b7);
    assert_eq!(r.next_u32(), 0x7b47_f409);
    os::TICKS.store(42, SeqCst);
    let mut timed = Rng::from_ticks(54);
    os::TICKS.store(43, SeqCst);
    assert_eq!(timed.next_u32(), 0xa15c_02b7);
    assert_ne!(timed.next_u32(), Rng::from_ticks(54).next_u32());
}
