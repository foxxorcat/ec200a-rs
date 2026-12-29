//! Native tests of the drivers via tools/tests/test_hal.py. Only OS and ABI calls
//! are simulated. The async bus actually crosses the production worker slot.
#![allow(dead_code)]
extern crate self as ec200a_sys;
extern crate self as embassy_sync;
mod modem_host;
use modem_host::blocking_mutex;
extern crate self as embassy_time;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::task::{Context, Poll, Wake, Waker};
use std::{future::Future, pin::pin, sync::Arc, thread};

#[path = "../../crates/ec200a-hal/src/compat02.rs"]
mod compat02;
#[path = "../../crates/ec200a-hal/src/delay.rs"]
mod delay;
#[path = "../../crates/ec200a-hal/src/gpio.rs"]
mod gpio;
#[path = "../../crates/ec200a-hal/src/i2c.rs"]
mod i2c;
#[path = "../../crates/ec200a-hal/src/io06.rs"]
mod io06;
#[path = "../../crates/ec200a-hal/src/periph.rs"]
mod periph;
#[path = "../../crates/ec200a-hal/src/peripherals.rs"]
mod peripherals;
#[path = "../../crates/ec200a-hal/src/port3.rs"]
mod port3;
#[path = "../../crates/ec200a-hal/src/spi.rs"]
mod spi;
mod spi_device_host;
#[path = "../../crates/ec200a-hal/src/static_cell.rs"]
mod static_cell;

#[test]
fn static_cell_rejects_reuse_and_reentry() {
    static SLOT: static_cell::StaticCell<String> = static_cell::StaticCell::new();
    let value = SLOT
        .try_init_with(|| {
            assert!(SLOT.try_init("nested".into()).is_none());
            String::from("first")
        })
        .unwrap();
    value.push('!');
    assert!(SLOT.try_init_with(|| panic!("lost claim")).is_none());
    assert!(SLOT.try_init(String::new()).is_none());
    assert_eq!(value, "first!");
    static OTHER: static_cell::StaticCell<u32> = static_cell::StaticCell::new();
    assert_eq!(*OTHER.init(7), 7);
    assert!(std::panic::catch_unwind(|| OTHER.init(8)).is_err());
}

#[test]
fn static_cell_has_one_winner_across_threads() {
    static SLOT: static_cell::StaticCell<std::cell::Cell<usize>> = static_cell::StaticCell::new();
    let barrier = std::sync::Barrier::new(16);
    thread::scope(|scope| {
        let threads: Vec<_> = (0..16)
            .map(|id| {
                let start = &barrier;
                scope.spawn(move || {
                    start.wait();
                    SLOT.try_init(std::cell::Cell::new(id)).map(|cell| {
                        cell.set(id + 1);
                        assert_eq!(cell.get(), id + 1);
                    })
                })
            })
            .collect();
        let winners = threads
            .into_iter()
            .filter_map(|t| t.join().unwrap())
            .count();
        assert_eq!(winners, 1);
    });
}

#[path = "../../crates/ec200a-hal/src/fs"]
mod fs {
    pub struct Fs<'a>(pub &'a mut ());
    pub mod nv;
}
mod nv_host;
mod panic_host;
#[path = "../../crates/ec200a-hal/src/uart.rs"]
mod uart;
#[path = "../../crates/ec200a-hal/src/worker.rs"]
mod worker;
use periph::Error;
use peripherals::{Gpio35, Peri};

#[path = "../../examples/periph_demo/src/commands.rs"]
mod commands;

#[test]
fn explicit_commands_require_an_exact_line_even_when_usb_splits_it() {
    use commands::{Action::*, Gate, Input};
    let mut gate = Gate::default();
    let mut input = Input::new();
    for (line, expected) in [
        (b"PM VOTE" as &[u8], Vote),
        (b"LOOP GPIO", Gpio),
        (b"LOOP PWM", Pwm),
        (b"LOOP UART", Uart),
        (b"LOOP SPI", Spi),
        (b"WDT", Smoke),
        (b"WDT STALL", Prompt),
        (b"WDT STALL CONFIRM", Stall),
        (b"PM VOTE ", Legacy),
        (b" LOOP PWM", Legacy),
        (b"WDT STALL CONFIRM!", Legacy),
        (b"RTC SET", Legacy),
    ] {
        for &b in line {
            assert!(input.push(b).unwrap().is_none());
            for _ in 0..10 {
                assert!(input.idle_poll().is_none());
            }
        }
        for _ in 0..32 {
            assert!(input.idle_poll().is_none());
        }
        let (bytes, full) = input.push(b'\r').unwrap().unwrap();
        assert_eq!(gate.select(bytes, full, 1), expected);
        assert!(input.push(b'\n').unwrap().is_none());
    }
    for b in [b'x'; 64] {
        assert!(input.push(b).unwrap().is_none());
    }
    assert!(input.push(b'!').is_err());
    for &b in b"PM VOTE\r" {
        assert!(input.push(b).unwrap().is_none());
    }
    for &b in b"PINGLOOP PWM\n" {
        if let Some((line, complete)) = input.push(b).unwrap() {
            assert_eq!(gate.select(line, complete, 1), Legacy);
        }
    }
    for &b in b"PM" {
        assert!(input.push(b).unwrap().is_none());
    }
    for _ in 0..29 {
        assert!(input.idle_poll().is_none());
    }
    assert_eq!(input.idle_poll(), Some(b"PM" as &[u8]));
}

#[test]
fn stall_confirm_is_single_use_expires_and_cannot_skip_a_command() {
    use commands::{Action::*, Gate};
    let mut gate = Gate::default();
    let prompt = b"WDT STALL";
    let confirm = b"WDT STALL CONFIRM";
    assert_eq!(gate.select(confirm, true, 0), Legacy);
    assert_eq!(gate.select(prompt, true, 1), Prompt);
    assert_eq!(gate.select(confirm, true, 6001), Legacy);
    assert_eq!(gate.select(prompt, true, 2), Prompt);
    assert_eq!(gate.select(b"PING", false, 3), Legacy);
    assert_eq!(gate.select(confirm, true, 4), Legacy);
    assert_eq!(gate.select(prompt, true, u32::MAX), Prompt);
    assert_eq!(gate.select(confirm, true, 0), Stall);
    assert_eq!(gate.select(confirm, true, 1), Legacy);
}

mod vote_test {
    use super::{Error, pm::PmSnapshot};
    use std::cell::{Cell, RefCell};

    mod command {
        include!("../../examples/periph_demo/src/vote.rs");
    }
    fn put_line(_: &[u8], _: &[u8]) {}
    fn put_err(_: &[u8], _: i32) {}
    fn print_pm(_: PmSnapshot) {}

    // Model #96 changing the flag even if the notification fails.
    struct Pm<'a> {
        fail: &'a str,
        log: RefCell<Vec<&'static str>>,
        enabled: Cell<bool>,
        locked: Cell<bool>,
    }
    impl Pm<'_> {
        fn snapshot(&self) -> Result<PmSnapshot, ()> {
            if self.fail == "fingerprint" {
                return Err(());
            }
            let enabled = self.enabled.get();
            let locked = self.locked.get();
            let busy = self.fail != "idle";
            Ok(PmSnapshot {
                pm_enable_sleep: true,
                autosleep: enabled,
                sleep_lock_count: u32::from(locked),
                usb_busy: busy,
                blockers: u8::from(busy) << 6 | u8::from(!enabled || locked) << 3,
                system_sleep: false,
                shallow_returns: 0,
                d2_returns: 0,
            })
        }
        fn usb_connected(&self) -> bool {
            self.fail != "disconnect" || !self.enabled.get()
        }
        fn sleep_lock(&self, _: u32) -> Result<&Self, Error> {
            self.log.borrow_mut().push("lock");
            self.locked.set(true);
            Ok(self)
        }
        fn release(&self) -> Result<(), Error> {
            self.log.borrow_mut().push("release");
            self.locked.set(false);
            if self.fail == "release" {
                return Err(Error(-1));
            }
            Ok(())
        }
        fn autosleep_enable(&self, enabled: bool) -> Result<(), Error> {
            self.log
                .borrow_mut()
                .push(if enabled { "on" } else { "off" });
            self.enabled.set(enabled);
            if enabled && self.fail == "enable" {
                return Err(Error(-1));
            }
            Ok(())
        }
    }
    #[test]
    fn usb_gates_writes_and_failures_still_restore_policy() {
        for fail in [
            "fingerprint",
            "idle",
            "disconnect",
            "enable",
            "release",
            "none",
        ] {
            let pm = Pm {
                fail,
                log: RefCell::default(),
                enabled: Cell::new(false),
                locked: Cell::new(false),
            };
            command::vote(&pm);
            let expected: &[&str] = match fail {
                "fingerprint" | "idle" => &[],
                "disconnect" | "enable" => &["lock", "on", "off", "release"],
                _ => &["lock", "on", "release", "off"],
            };
            assert_eq!(pm.log.into_inner(), expected);
            assert!(!pm.enabled.get() && !pm.locked.get());
        }
    }
}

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
// EXTI tests drive the deadline manually so only an edge can wake the task.
static HOLD_TIMER: AtomicBool = AtomicBool::new(false);
impl Timer {
    async fn after_millis(_: u64) {
        // Yield once so a test can observe timer-based waits without sleeping.
        let mut yielded = false;
        std::future::poll_fn(|cx| {
            if HOLD_TIMER.load(SeqCst) {
                yielded = true;
                return Poll::Pending;
            }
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
#[path = "../../crates/ec200a-hal/src/adc.rs"]
mod adc;
#[path = "../../crates/ec200a-sys/src/addr.rs"]
mod addr;
#[path = "../../crates/ec200a-hal/src/pm.rs"]
mod pm;
#[path = "../../crates/ec200a-hal/src/pwm.rs"]
mod pwm;
#[path = "../../crates/ec200a-hal/src/rtc.rs"]
mod rtc;
#[path = "../../crates/ec200a-hal/src/wdt.rs"]
mod wdt;
mod pwm_io {
    use super::*;
    use addr::pwm as abi;
    pub static CLOCKS: [AtomicU32; 2] = [AtomicU32::new(0x10), AtomicU32::new(0x10)];
    pub static MISMATCH: AtomicU32 = AtomicU32::new(0);
    pub unsafe fn read(a: usize) -> u32 {
        if let Some((_, w)) = abi::PROBES.iter().find(|p| p.0 == a) {
            return w ^ MISMATCH.load(SeqCst);
        }
        CLOCKS[abi::CLOCKS.iter().position(|&x| x == a).unwrap()].load(SeqCst)
    }
    pub unsafe fn write(a: usize, v: u32) {
        CLOCKS[abi::CLOCKS.iter().position(|&x| x == a).unwrap()].store(v, SeqCst);
    }
}
#[path = "../../crates/ec200a-hal/src/sys.rs"]
mod sys;
mod udp_mock;

#[test]
fn read_only_system_diagnostics_preserve_unknowns_and_bound_text() {
    use sys::{PowerDownReason as Down, PowerOnReason as On};
    let boots = [
        On::Unknown(0),
        On::PowerKey,
        On::Reset,
        On::Vbat,
        On::Rtc,
        On::WatchdogOrException,
        On::Vbus,
    ];
    let stops = [
        Down::Unknown(0),
        Down::Normal,
        Down::OverVoltage,
        Down::UnderVoltage,
        Down::OverTemperature,
        Down::Watchdog,
        Down::LowVrtc,
    ];
    for (i, (on, down)) in boots.into_iter().zip(stops).enumerate() {
        let raw = i as i32;
        assert_eq!((On::from(raw), Down::from(raw)), (on, down));
        assert_eq!((on.raw(), down.raw()), (raw, raw));
    }
    for n in [-1, 7, i32::MAX] {
        assert_eq!(On::from(n), On::Unknown(n));
        assert_eq!(Down::from(n), Down::Unknown(n));
        assert_eq!((On::from(n).raw(), Down::from(n).raw()), (n, n));
    }
    assert_eq!(sys::power_on_reason(), On::Reset);
    assert_eq!(sys::power_down_reason(), Down::Watchdog);
    assert_eq!(sys::heap_free(), 1_575_392);
    assert_eq!(sys::firmware_version().unwrap().as_bytes(), b"BETA0905");
    assert_eq!(sys::model().unwrap().as_bytes(), b"EC200A");
    assert_eq!(sys::serial_number().unwrap().as_bytes(), b"mock-sn");
    for (mode, err) in [
        (1, sys::Error::Os(1)),
        (2, sys::Error::InvalidResponse),
        (3, sys::Error::InvalidResponse),
    ] {
        ffi::SN_CASE.store(mode, SeqCst);
        assert_eq!(sys::serial_number().err(), Some(err));
    }
    ffi::SN_CASE.store(4, SeqCst);
    assert_eq!(sys::serial_number().unwrap().as_bytes(), &[b'x'; 63]);
    ffi::SN_CASE.store(0, SeqCst);
}

#[test]
fn lte_views_deduplicate_identities_without_losing_unknown_flags() {
    use net::{
        cellular::{CellInfo, Modem},
        error::Error,
    };
    assert_eq!((size_of::<CellInfo>(), align_of::<CellInfo>()), (1024, 4));
    let modem = Modem::new(1).unwrap();
    let mut raw = [0u32; 256];
    const LTE: usize = 0x2b8 / 4;
    let snapshot = |words| {
        *ffi::CELLS.lock().unwrap() = words;
        modem.cell_info()
    };
    assert!(snapshot(raw).unwrap().serving_lte().is_none());
    raw[LTE] = 1;
    raw[LTE + 1] = 11;
    assert!(matches!(snapshot(raw), Err(Error::InvalidArg)));
    let mut buffer = CellInfo::empty();
    assert_eq!(modem.cell_info_into(&mut buffer), Err(Error::InvalidArg));
    assert!(buffer.lte().is_empty());
    for count in [3, 6] {
        raw[LTE + 1] = count;
        let cells = snapshot(raw).unwrap();
        modem.cell_info_into(&mut buffer).unwrap();
        assert_eq!(buffer.lte().len(), count as usize);
        assert_eq!(cells.lte().len(), count as usize);
        assert_eq!(cells.serving_cells_lte().count(), 1);
        assert_eq!(cells.neighbors_lte().count(), 0);
    }
    raw[LTE + 1] = 10;
    let entries = &mut raw[LTE + 2..];
    for (i, record) in entries.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        record.copy_from_slice(&[0, 123, 460, 1, 7, 10, 1800, (-80 - i as i32) as u32]);
    }
    entries[0] = 2; // Also appears later as serving. Serving wins.
    entries[3 * 8 + 1] = 987;
    entries[3 * 8] = 77; // Diagnostic only, still visible via lte().
    for i in 4..10 {
        entries[i * 8] = 1 + (i as u32 % 3);
        entries[i * 8 + i - 3] += 1; // Each of the six identity fields is significant.
    }
    let cells = snapshot(raw).unwrap();
    assert_eq!(cells.lte()[3].flag, 77);
    assert_eq!(cells.serving_cells_lte().count(), 1);
    assert_eq!(cells.serving_lte().unwrap().strength, -81);
    assert_eq!(cells.neighbors_lte().count(), 6);
    // A genuinely different serving identity must not disappear.
    raw[LTE + 2 + 16 + 1] += 2;
    assert_eq!(snapshot(raw).unwrap().serving_cells_lte().count(), 2);
    raw[LTE + 2 + 16 + 1] -= 2;
    raw[LTE + 1] = 4;
    raw[LTE + 2 + 8] = 1;
    raw[LTE + 2 + 16] = 3;
    let cells = snapshot(raw).unwrap();
    assert!(cells.serving_lte().is_none());
    assert_eq!(cells.neighbors_lte().count(), 1);
    assert_eq!(cells.neighbors_lte().next().unwrap().strength, -80);
    raw[LTE] = 0;
    assert!(snapshot(raw).unwrap().lte().is_empty());
}

#[path = "../../crates/ec200a-hal/src/net"]
mod net {
    #[allow(unused_imports)]
    pub mod cellular;
    mod datagram;
    pub mod error;
    pub mod events;
    pub mod sms;
    pub mod usbnet;
    use error::Error;
    mod lwip {
        pub fn guard() -> Result<(), super::Error> {
            Ok(())
        }
        pub fn errno() -> i32 {
            11
        }
    }
    fn at_transaction<T>(f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        f()
    }

    #[test]
    fn udp_boundaries_and_partial_discard() {
        use super::udp_mock::{FAIL_AFTER_CHUNK, enqueue};
        use datagram::{Receiver, SockAddr, send};
        assert_eq!((size_of::<SockAddr>(), align_of::<SockAddr>()), (16, 4));
        let a = "192.0.2.1:4660".parse().unwrap();
        let b = "198.51.100.2:53".parse().unwrap();
        let mut addr = SockAddr::new(a);
        assert_eq!(addr.decode(16), Some(a));
        assert_eq!(addr.decode(8), None);
        addr.0[1] = 10;
        assert_eq!(addr.decode(16), None);
        assert_eq!(send(1, &[], a), Ok(0));
        assert_eq!(send(1, &[0; 65507], a), Ok(65507));
        assert_eq!(send(1, &[0; 65508], a), Err(Error::DatagramTooLarge(65508)));
        let mut rx = Receiver::default();
        let mut buf = [0; 3];
        assert_eq!(rx.receive(1, &mut buf), Err(Error::Socket(11)));
        enqueue(a, b"abc");
        enqueue(b, b"d");
        enqueue(b, b"");
        enqueue(a, &[42; 1201]);
        enqueue(b, b"xyz");
        assert_eq!(rx.receive(1, &mut buf), Ok((3, a)));
        assert_eq!(&buf, b"abc");
        assert_eq!(rx.receive(1, &mut buf), Ok((1, b)));
        assert_eq!(buf[0], b'd');
        assert_eq!(rx.receive(1, &mut []), Ok((0, b)));
        assert_eq!(rx.receive(1, &mut buf), Err(Error::DatagramTooLarge(1201)));
        assert_eq!(&buf, b"dbc");
        assert_eq!(rx.receive(1, &mut buf), Ok((3, b)));
        assert_eq!(&buf, b"xyz");
        enqueue(a, b"x");
        assert_eq!(rx.receive(1, &mut []), Err(Error::DatagramTooLarge(1)));
        enqueue(b, &[0; 256]);
        *FAIL_AFTER_CHUNK.lock().unwrap() = true;
        assert_eq!(rx.receive(1, &mut buf), Err(Error::DatagramDesync));
        *FAIL_AFTER_CHUNK.lock().unwrap() = false;
        assert_eq!(rx.receive(1, &mut buf), Err(Error::DatagramDesync));
    }
}

#[test]
fn apn_without_terminator_never_touches_short_or_failed_destinations() {
    use net::{
        cellular::{APN_CAPACITY, Modem},
        error::Error,
    };
    let modem = Modem::new(1).unwrap();
    let mut dst = [0xaa; 102];
    assert_eq!(modem.read_apn(2, &mut dst), Err(Error::InvalidArg));
    ffi::APN_LEN.store(99, SeqCst);
    assert_eq!(
        modem.read_apn(1, &mut dst[1..99]),
        Err(Error::BufferTooSmall)
    );
    assert_eq!(modem.read_default_apn(&mut []), Err(Error::BufferTooSmall));
    assert_eq!(dst, [0xaa; 102]);
    assert_eq!(modem.read_default_apn(&mut dst[1..100]), Ok(APN_CAPACITY));
    assert_eq!(&dst[1..100], &[b'a'; 99]);
    ffi::APN_LEN.store(3, SeqCst);
    assert_eq!(modem.read_default_apn(&mut dst[1..101]), Ok(3));
    assert_eq!(&dst[1..4], b"aaa");
    assert_eq!(&dst[4..101], &[0; 97]);
    assert_eq!((dst[0], dst[101]), (0xaa, 0xaa));
    let before = dst;
    ffi::APN_LEN.store(100, SeqCst);
    assert_eq!(modem.read_default_apn(&mut dst), Err(Error::InvalidArg));
    ffi::APN_LEN.store(101, SeqCst);
    assert_eq!(modem.read_default_apn(&mut dst), Err(Error::Os(1)));
    assert_eq!(dst, before);
    ffi::APN_LEN.store(5, SeqCst);
    assert_eq!(modem.read_default_apn(&mut dst), Ok(2));
    assert_eq!(&dst[..2], b"aa");
    assert_eq!(&dst[2..], &[0; 100]);
    ffi::APN_LEN.store(0, SeqCst);
    assert_eq!(modem.read_default_apn(&mut dst), Ok(0));
    assert_eq!(dst, [0; 102]);
}

mod ffi {
    pub use crate::modem_host::mocks::*;
    pub use crate::nv_host::quectel::*;
    pub use crate::udp_mock::{lwip_ioctl, lwip_recvfrom, lwip_sendto};
    pub static APN_LEN: AtomicU32 = AtomicU32::new(0);
    pub unsafe fn ql_nw_get_apn(out: *mut u8, idx: u32) -> i32 {
        assert!(idx <= 1);
        let bytes = unsafe { &mut *out.cast::<[u8; 100]>() };
        assert_eq!(bytes, &[0; 100]);
        let n = APN_LEN.load(SeqCst) as usize;
        if n > 100 {
            return 1;
        }
        bytes[..n].fill(b'a');
        if n == 5 {
            bytes[2] = 0;
        } // Simulate garbage after a NUL.
        0
    }
    // Deliberately omit the reset and power-down FFI in the cellular-only harness.
    pub static FUN: AtomicU32 = AtomicU32::new(1);
    pub unsafe fn ql_dev_get_modem_fun(out: *mut u32) -> i32 {
        unsafe { *out = FUN.load(SeqCst) };
        0
    }
    pub unsafe fn ql_dev_set_modem_fun(mode: u32, rst: u32) -> i32 {
        assert_eq!(rst, 0);
        assert!(matches!(mode, 1 | 4));
        FUN.store(mode, SeqCst);
        0
    }
    pub static STOPS_PDP: AtomicU32 = AtomicU32::new(0);
    pub static DIALS: AtomicU32 = AtomicU32::new(0);
    pub static PDP: AtomicU32 = AtomicU32::new(0);
    pub unsafe fn ql_stop_data_call(id: u8, v: u8) -> i32 {
        assert_eq!(id, 1);
        assert!(v <= 2);
        STOPS_PDP.fetch_add(1, SeqCst);
        0
    }
    pub unsafe fn ql_get_data_call_info(id: u8, v: u8, out: *mut u8) -> i32 {
        assert_eq!(out as usize % 4, 0);
        assert_eq!(id, 1);
        assert!(v <= 2);
        let state = PDP.load(SeqCst);
        let bytes = unsafe { &mut *out.cast::<[u8; 84]>() };
        bytes.fill(0);
        bytes[0] = id;
        if state == 1 || state == 3 {
            bytes[8] = 1;
            bytes[16] = 10;
        }
        if state == 4 {
            bytes[28] = 1;
        }
        0
    }
    pub unsafe fn ql_start_data_call(
        id: u8,
        v: u8,
        apn: *const u8,
        _: *const u8,
        _: *const u8,
        auth: u8,
    ) -> i32 {
        assert_eq!((id, v, auth), (1, 0, 0));
        assert_eq!(
            unsafe { std::ffi::CStr::from_ptr(apn.cast()) }.to_bytes(),
            b"approved"
        );
        DIALS.fetch_add(1, SeqCst);
        if PDP.load(SeqCst) == 2 {
            return -1;
        }
        PDP.store(3, SeqCst);
        0
    }
    pub static SIGNAL: std::sync::Mutex<[i32; 9]> = std::sync::Mutex::new([0; 9]);
    pub unsafe fn ql_nw_get_signal_strength(out: *mut i32) -> i32 {
        assert!(out.is_aligned());
        unsafe { out.cast::<[i32; 9]>().write(*SIGNAL.lock().unwrap()) };
        0
    }
    // Unused cellular ABI, discarded by the host linker.
    unsafe extern "C" {
        pub fn ql_nw_get_csq(out: *mut u32) -> i32;
        pub fn ql_sim_get_card_status(out: *mut i32) -> i32;
        pub fn ql_nw_get_reg_status(out: *mut u8) -> i32;
        pub fn ql_nw_wait_register(t: u32, d: u32) -> i32;
        pub fn ql_set_auto_connect(id: u8, e: u8) -> i32;
        pub fn ql_get_lwip_dns(id: u32, out: *mut u8) -> i32;
    }
    use super::*;
    use std::sync::atomic::AtomicI32;
    pub static GPIO_RESULT: AtomicI32 = AtomicI32::new(0);
    pub static I2C_CALLS: AtomicU32 = AtomicU32::new(0);
    pub static CLOSE: AtomicU32 = AtomicU32::new(0);
    pub static READS: AtomicU32 = AtomicU32::new(0);
    pub static WRITES: AtomicU32 = AtomicU32::new(0);
    pub static CALLBACKS: AtomicU32 = AtomicU32::new(0);
    pub static VOTES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    pub static FAIL_VOTE: AtomicI32 = AtomicI32::new(0);
    pub static FAIL_DELETE: AtomicI32 = AtomicI32::new(0);
    fn trace(event: &'static str) {
        VOTES.lock().unwrap().push(event);
        thread::yield_now();
    }
    pub unsafe fn ql_autosleep_enable_safty(_: u32) -> i32 {
        trace("master");
        0
    }
    pub unsafe fn ql_sleep_flags_create(node: *mut *mut u8, _: u32) -> i32 {
        trace("create");
        unsafe {
            node.write(std::ptr::NonNull::<u8>::dangling().as_ptr());
        }
        0
    }
    pub unsafe fn ql_sleep_flags_set(_: *mut u8, v: u32, mode: u32) -> i32 {
        match (v, mode) {
            (1, 0) => trace("set"),
            (0, 2) => trace("clear"),
            _ => unreachable!(),
        }
        FAIL_VOTE.swap(0, SeqCst)
    }
    pub unsafe fn ql_sleep_flags_group_delete(_: *mut u8) -> i32 {
        trace("delete");
        FAIL_DELETE.swap(0, SeqCst)
    }
    pub unsafe fn ql_usb_get_connect_state() -> i32 {
        unreachable!()
    }
    pub unsafe fn ql_get_battery_vol() -> u32 {
        unreachable!()
    }
    pub static KEY_READS: AtomicU32 = AtomicU32::new(0);
    pub static KEY: AtomicU32 = AtomicU32::new(0);
    pub unsafe fn ql_get_pwrkey_status() -> u32 {
        KEY_READS.fetch_add(1, SeqCst);
        KEY.load(SeqCst)
    }
    pub unsafe fn ql_power_reset() {
        panic!("unexpected reset");
    }
    pub unsafe fn ql_power_down(_: u32) {
        panic!("unexpected power down");
    }
    pub unsafe fn ql_get_powerup_reason() -> i32 {
        2
    }
    pub unsafe fn ql_get_powerdown_reason() -> i32 {
        5
    }
    pub unsafe fn ql_rtos_get_free_heap_size() -> u32 {
        1_575_392
    }
    pub static CELLS: std::sync::Mutex<[u32; 256]> = std::sync::Mutex::new([0; 256]);
    pub unsafe fn ql_nw_get_cell_info(out: *mut [u32; 256]) -> i32 {
        unsafe { out.write(*CELLS.lock().unwrap()) };
        0
    }
    pub static SN_CASE: AtomicU32 = AtomicU32::new(0);
    unsafe fn device_text(out: *mut u8, cap: u32, data: &[u8]) -> i32 {
        assert_eq!(cap, 64);
        let bytes = unsafe { &mut *out.cast::<[u8; 64]>() };
        assert_eq!(bytes, &[0; 64]);
        bytes[..data.len()].copy_from_slice(data);
        0
    }
    pub unsafe extern "C" fn ql_dev_get_firmware_version(out: *mut u8, cap: u32) -> i32 {
        unsafe { device_text(out, cap, b"BETA0905") }
    }
    pub unsafe extern "C" fn ql_dev_get_model(out: *mut u8, cap: u32) -> i32 {
        unsafe { device_text(out, cap, b"EC200A\0ignored") }
    }
    pub unsafe extern "C" fn ql_dev_get_sn(out: *mut u8, cap: u32) -> i32 {
        let data: &[u8] = match SN_CASE.load(SeqCst) {
            1 => return 1,
            2 => b"",
            3 => &[b'x'; 64],
            4 => &[b'x'; 63],
            _ => b"mock-sn",
        };
        unsafe { device_text(out, cap, data) }
    }

    pub static FEEDS: AtomicU32 = AtomicU32::new(0);
    pub static STOPS: AtomicU32 = AtomicU32::new(0);
    pub unsafe fn ql_machine_wdt_init(config: *const [i32; 3]) -> i32 {
        assert_eq!(unsafe { *config }, [0, 60, 60]);
        0
    }
    pub unsafe fn ql_machine_wdt_feed() -> i32 {
        FEEDS.fetch_add(1, SeqCst);
        0
    }
    pub unsafe fn ql_machine_wdt_stop() -> i32 {
        STOPS.fetch_add(1, SeqCst);
        0
    }

    pub static RAW_TICKS: AtomicU32 = AtomicU32::new(u32::MAX);
    pub static RTC_WRITES: AtomicU32 = AtomicU32::new(0);
    pub unsafe fn ql_adc_init() -> i32 {
        0
    }
    pub unsafe fn ql_adc_deinit() -> i32 {
        0
    }
    pub unsafe fn ql_adc_read(ch: u32, out: *mut u16) -> i32 {
        assert!(ch < 2);
        RAW_TICKS.fetch_add(32, SeqCst);
        os::TICKS.fetch_add(ch, SeqCst);
        unsafe {
            out.write(1234 + ch as u16);
        }
        1
    }
    pub unsafe fn ql_rtc_get_ticks() -> u32 {
        RAW_TICKS.load(SeqCst)
    }
    pub unsafe fn ql_rtc_get_time(time: *mut [i32; 7]) -> i32 {
        unsafe {
            time.write([3, 2, 1, 29, 2, 2024, 4]);
        }
        0
    }
    pub unsafe fn ql_rtc_set_time(time: *const [i32; 7]) -> i32 {
        assert_eq!(unsafe { *time }, [3, 2, 1, 29, 2, 2024, 0]);
        RTC_WRITES.fetch_add(1, SeqCst);
        0
    }
    pub static PAD: std::sync::Mutex<Vec<(u32, u32, u32, u32)>> = std::sync::Mutex::new(Vec::new());
    pub static PWM_ARGS: std::sync::Mutex<Vec<(u32, [u32; 3])>> = std::sync::Mutex::new(Vec::new());
    pub static PWM_FAIL: AtomicI32 = AtomicI32::new(0);
    pub static GROUP_OFF: AtomicU32 = AtomicU32::new(0);
    pub unsafe fn ql_pwm_config_plus_ex(chip: u32, config: *const [u32; 3]) -> i32 {
        PWM_ARGS.lock().unwrap().push((chip, unsafe { *config }));
        pwm_io::CLOCKS[0].fetch_or(1, SeqCst);
        0
    }
    pub unsafe fn ql_pwm_enable(chip: u32) -> i32 {
        pwm_io::CLOCKS[(chip - 117) as usize].fetch_or(2, SeqCst);
        PWM_FAIL.swap(0, SeqCst)
    }
    pub unsafe fn ql_pwm_disable(chip: u32) -> i32 {
        pwm_io::CLOCKS[(chip - 117) as usize].fetch_and(!2, SeqCst);
        pwm_io::CLOCKS[0].fetch_and(!1, SeqCst);
        GROUP_OFF.fetch_add(1, SeqCst);
        0
    }
    pub unsafe fn ql_gpio_init(n: u32, dir: u32, pull: u32, level: u32) -> i32 {
        PAD.lock().unwrap().push((n, dir, pull, level));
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
    pub static FLOW_OPEN: AtomicI32 = AtomicI32::new(0);
    pub static FLOW_DCB: AtomicU32 = AtomicU32::new(0);
    pub unsafe fn ql_uart_open(port: u32, baud: u32, flow: u32) -> i32 {
        if port == 2 {
            assert_eq!((baud, flow), (115200, 1));
            return FLOW_OPEN.load(SeqCst);
        }
        assert_eq!(flow, 0);
        0
    }
    pub unsafe fn ql_uart_close(_: u32) -> i32 {
        CLOSE.fetch_add(1, SeqCst);
        0
    }
    pub unsafe fn ql_uart_set_dcbconfig(port: u32, buf: *const u8) -> i32 {
        if port == 2 {
            assert_eq!(
                unsafe { *buf.cast::<[u8; 8]>() },
                [0, 194, 1, 0, 3, 0, 0, 1]
            );
            FLOW_DCB.fetch_add(1, SeqCst);
        }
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
    struct Edge {
        chip: u32,
        trigger: u32,
        cb: extern "C" fn(),
        enabled: bool,
    }
    static EDGE: std::sync::Mutex<Option<Edge>> = std::sync::Mutex::new(None);
    pub static DURING_ENABLE: AtomicBool = AtomicBool::new(false);
    pub static ENABLES: AtomicU32 = AtomicU32::new(0);
    pub fn emit_edge() -> bool {
        let cb = {
            let mut slot = EDGE.lock().unwrap();
            let Some(edge) = slot.as_mut() else {
                return false;
            };
            if !std::mem::take(&mut edge.enabled) {
                return false;
            }
            edge.cb
        };
        cb();
        true
    }
    pub unsafe fn ql_gpio_get_level(_: u32, b: *mut u8) -> i32 {
        unsafe { b.write(LEVEL.load(SeqCst) as u8) };
        0
    }
    pub unsafe fn ql_eint_register(
        chip: u32,
        trigger: u32,
        _: u32,
        irq: *const (),
        wake: *const (),
    ) -> i32 {
        let entry = match chip {
            37 if wake.is_null() => irq,
            120 if irq.is_null() => wake,
            _ => panic!("wrong EXTI callback slot"),
        };
        assert!(!entry.is_null());
        // SAFETY: ExtiInput::arm passes a static extern "C" fn() in this slot.
        let cb = unsafe { std::mem::transmute::<*const (), extern "C" fn()>(entry) };
        let edge = Edge {
            chip,
            trigger,
            cb,
            enabled: false,
        };
        assert!(EDGE.lock().unwrap().replace(edge).is_none());
        0
    }
    fn enable(chip: u32, trigger: u32) -> i32 {
        let result = GPIO_RESULT.load(SeqCst);
        {
            let mut slot = EDGE.lock().unwrap();
            let edge = slot.as_mut().unwrap();
            assert_eq!((chip, trigger), (edge.chip, edge.trigger));
            assert!(!edge.enabled, "spurious rearm without an edge");
            edge.enabled = result == 0;
        }
        ENABLES.fetch_add(1, SeqCst);
        if DURING_ENABLE.swap(false, SeqCst) {
            assert!(emit_edge());
        }
        result
    }
    pub unsafe fn ql_eint_enable(chip: u32, trigger: u32) -> i32 {
        assert_eq!(chip, 37);
        enable(chip, trigger)
    }
    pub unsafe fn ql_eint_enable_wakeup(chip: u32, trigger: u32) -> i32 {
        assert_eq!(chip, 120);
        LEVEL.store(1, SeqCst); // level changed just before the interrupt was enabled
        enable(chip, trigger)
    }
    pub unsafe fn ql_eint_disable(chip: u32) -> i32 {
        assert_eq!(chip, 37);
        EDGE.lock().unwrap().as_mut().unwrap().enabled = false;
        0
    }
    pub unsafe fn ql_eint_disable_wakeup(chip: u32) -> i32 {
        assert_eq!(chip, 120);
        EDGE.lock().unwrap().as_mut().unwrap().enabled = false;
        0
    }
    pub unsafe fn ql_eint_unregister(chip: u32) -> i32 {
        let edge = EDGE.lock().unwrap().take().unwrap();
        assert_eq!(chip, edge.chip);
        assert!(!edge.enabled);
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
fn uart2_flow_requires_first_open_and_both_halves_hold_the_pins() {
    use peripherals::*;
    assert_eq!((Gpio18.physical_pin(), Gpio19.physical_pin()), (65, 64));
    let blocking = || {
        uart::Uart::new_with_rts_cts(
            Peri::new(Uart2),
            Peri::new(Gpio14),
            Peri::new(Gpio8),
            Peri::new(Gpio18),
            Peri::new(Gpio19),
            115200,
        )
    };
    ffi::CLOSE.store(0, SeqCst);
    ffi::FLOW_OPEN.store(-2, SeqCst);
    assert!(matches!(blocking(), Err(Error(-2))));
    assert_eq!(ffi::FLOW_DCB.load(SeqCst), 0);
    assert_eq!(ffi::CLOSE.load(SeqCst), 0);
    ffi::FLOW_OPEN.store(0, SeqCst);
    let (tx, rx) = blocking().unwrap().split();
    drop(tx);
    assert!(matches!(blocking(), Err(Error(-16))));
    assert_eq!(ffi::CLOSE.load(SeqCst), 0);
    drop(rx);
    ffi::CALLBACKS.store(0, SeqCst);
    let uart = uart::Uart::new_async_with_rts_cts(
        Peri::new(Uart2),
        Peri::new(Gpio14),
        Peri::new(Gpio8),
        Peri::new(Gpio18),
        Peri::new(Gpio19),
        115200,
    )
    .unwrap();
    assert_eq!(uart.port(), 2);
    assert_eq!(ffi::CALLBACKS.load(SeqCst), 1);
    assert_eq!(ffi::FLOW_DCB.load(SeqCst), 2);
    drop(uart);
    assert_eq!(ffi::CLOSE.load(SeqCst), 2);
}

#[test]
fn pcm_reserves_spi1_pads_without_initializing_audio() {
    use peripherals::*;
    let pads = [
        Gpio3.physical_pin(),
        Gpio4.physical_pin(),
        Gpio2.physical_pin(),
        Gpio1.physical_pin(),
    ];
    assert_eq!(pads, [24, 25, 26, 27]);
    assert_eq!(Spi1::PORT, 2);
    let pcm = PcmPins::reserve(
        Peri::new(Gpio3),
        Peri::new(Gpio4),
        Peri::new(Gpio2),
        Peri::new(Gpio1),
    );
    assert_eq!(size_of_val(&pcm), 0);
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
    ffi::LEVEL.store(0, SeqCst);
    ffi::UNREGISTER.store(0, SeqCst);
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
    {
        let mut window = pin!(input.count_edges_for(gpio::Trigger::Both, 1000));
        assert!(
            window
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
    }
    assert_eq!(ffi::UNREGISTER.load(SeqCst), 4);
    assert!(!ffi::emit_edge());
    assert_eq!(run(input.count_edges_for(gpio::Trigger::Both, 20)), Ok(0));
}

#[derive(Default)]
struct EdgeWake(AtomicU32);
impl Wake for EdgeWake {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, SeqCst);
    }
}

#[test]
fn exti_rearms_each_masked_edge_from_the_task() {
    for mut input in [
        gpio::ExtiInput::new(Peri::new(peripherals::Gpio29), gpio::Pull::Down).unwrap(),
        gpio::ExtiInput::new(Peri::new(peripherals::Gpio27), gpio::Pull::Down).unwrap(),
    ] {
        let before = input.count();
        ffi::ENABLES.store(0, SeqCst);
        ffi::UNREGISTER.store(0, SeqCst);
        HOLD_TIMER.store(true, SeqCst);
        {
            let mut window = pin!(input.count_edges_for(gpio::Trigger::Both, 1000));
            let wakes = Arc::new(EdgeWake::default());
            let waker = Waker::from(wakes.clone());
            let mut cx = Context::from_waker(&waker);
            assert!(window.as_mut().poll(&mut cx).is_pending());
            for n in 1..=32 {
                assert!(ffi::emit_edge());
                assert!(!ffi::emit_edge(), "line must stay masked until task poll");
                assert_eq!(wakes.0.load(SeqCst), n);
                assert_eq!(ffi::ENABLES.load(SeqCst), n);
                assert!(window.as_mut().poll(&mut cx).is_pending());
                assert_eq!(ffi::ENABLES.load(SeqCst), n + 1);
                assert_eq!(ffi::UNREGISTER.load(SeqCst), 0);
            }
            HOLD_TIMER.store(false, SeqCst);
            assert_eq!(window.as_mut().poll(&mut cx), Poll::Ready(Ok(32)));
        }
        assert_eq!(input.count().wrapping_sub(before), 32);
        assert_eq!(ffi::UNREGISTER.load(SeqCst), 1);
        assert!(!ffi::emit_edge());
    }
}

#[test]
fn exti_catches_setup_and_rearm_races_and_releases_on_error() {
    let mut input = gpio::ExtiInput::new(Peri::new(peripherals::Gpio29), gpio::Pull::Down).unwrap();
    let wakes = Arc::new(EdgeWake::default());
    let waker = Waker::from(wakes.clone());
    let mut cx = Context::from_waker(&waker);
    HOLD_TIMER.store(true, SeqCst);
    ffi::DURING_ENABLE.store(true, SeqCst);
    {
        let mut window = pin!(input.count_edges_with_stats(gpio::Trigger::Both, 1000));
        assert!(window.as_mut().poll(&mut cx).is_pending());
        assert!(ffi::emit_edge());
        ffi::DURING_ENABLE.store(true, SeqCst);
        assert!(window.as_mut().poll(&mut cx).is_pending());
        assert_eq!(wakes.0.load(SeqCst), 2, "rearm race must reschedule poll");
        assert!(window.as_mut().poll(&mut cx).is_pending());
        assert!(ffi::emit_edge()); // the last callback races the deadline
        HOLD_TIMER.store(false, SeqCst);
        assert_eq!(
            window.as_mut().poll(&mut cx),
            Poll::Ready(Ok(gpio::EdgeStats {
                edges: 4,
                rearms: 3
            }))
        );
    }
    HOLD_TIMER.store(true, SeqCst);
    {
        let mut window = pin!(input.count_edges_for(gpio::Trigger::Rising, 1000));
        assert!(window.as_mut().poll(&mut cx).is_pending());
        assert!(ffi::emit_edge());
        ffi::GPIO_RESULT.store(-7, SeqCst);
        assert_eq!(window.as_mut().poll(&mut cx), Poll::Ready(Err(Error(-7))));
        ffi::GPIO_RESULT.store(0, SeqCst);
    }
    HOLD_TIMER.store(false, SeqCst);
    assert!(!ffi::emit_edge());
    assert_eq!(run(input.count_edges_for(gpio::Trigger::Both, 20)), Ok(0));
}

#[test]
fn exti_repeated_waits_enable_even_with_the_same_trigger() {
    use gpio::Trigger::*;
    let mut input = gpio::ExtiInput::new(Peri::new(peripherals::Gpio29), gpio::Pull::Down).unwrap();
    let before = input.count();
    for trigger in [Rising, Falling, Both] {
        for _ in 0..3 {
            let wait = match trigger {
                Rising => input.wait_for_rising_edge(),
                Falling => input.wait_for_falling_edge(),
                Both => input.wait_for_any_edge(),
            };
            let mut wait = pin!(wait);
            let mut cx = Context::from_waker(Waker::noop());
            assert!(wait.as_mut().poll(&mut cx).is_pending());
            assert!(ffi::emit_edge());
            assert!(!ffi::emit_edge());
            assert_eq!(wait.as_mut().poll(&mut cx), Poll::Ready(Ok(())));
            assert!(!ffi::emit_edge());
        }
    }
    assert_eq!(input.count().wrapping_sub(before), 9);
}

#[test]
fn bounded_uart_shares_deadline_across_versions_and_wrap() {
    use peripherals::*;
    let mut uart = uart::Uart::new_blocking(
        Peri::new(Uart1),
        Peri::new(Gpio44),
        Peri::new(Gpio45),
        115200,
    )
    .unwrap();
    os::TICKS.store(u32::MAX, SeqCst);
    let mut io = uart.with_timeout_ms(10);
    ffi::READS.store(0, SeqCst);
    let mut buf = [0; 2];
    assert_eq!(embedded_io::Read::read(&mut io, &mut buf), Ok(1));
    assert_eq!(
        embedded_io_06::Read::read(&mut io, &mut buf),
        Err(Error::TIMED_OUT)
    );
    assert_eq!(
        embedded_io::Write::write(&mut io, &buf),
        Err(Error::TIMED_OUT)
    );
    assert_eq!(embedded_io_06::Write::write(&mut io, &[]), Ok(0));
    assert_eq!(
        embedded_io_06::Error::kind(&Error::TIMED_OUT),
        embedded_io_06::ErrorKind::TimedOut
    );
}

#[test]
fn timer1_wrap_fraction_and_full_delta() {
    use rtc::Instant;
    let sample = |ticks| {
        ffi::RAW_TICKS.store(ticks, SeqCst);
        Instant::now()
    };
    let t = sample(u32::MAX);
    assert_eq!(t.ticks(), u32::MAX);
    assert_eq!(sample(0).ticks_since(t), 1);
    assert_eq!(sample(0).micros_since(t), 30);
    assert_eq!(sample(32767).micros_since(t), 1_000_000);
    assert_eq!(sample(u32::MAX - 1).micros_since(t), 131_071_999_969);
}

#[path = "../../crates/ec200a-hal/src/rng.rs"]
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

#[test]
fn boot_reason_checks_each_word_before_querying_oslo() {
    use addr::BOOT_REASON_PROBES;
    use pm::{BootReason, SnapshotError, read_boot_reason};
    use std::cell::Cell;

    let rows = include_str!("../../docs/abi/oslo_exports.csv");
    let row = rows.lines().find(|line| line.starts_with("93,")).unwrap();
    let mut fields = row.split(',');
    let entry = format!("0x{:08X}", addr::QL_GET_POWERUP_REASON);
    assert_eq!(fields.nth(2), Some(entry.as_str()));
    assert_eq!(fields.nth(2), Some("ql_get_powerup_reason"));
    assert_eq!(BOOT_REASON_PROBES[0].0, addr::QL_GET_POWERUP_REASON & !3);
    assert_eq!(
        BOOT_REASON_PROBES.last().unwrap().0,
        addr::RESOLVER_SLOT_ADDR
    );
    let image = |address| {
        assert_eq!(address & 3, 0);
        BOOT_REASON_PROBES
            .iter()
            .find(|p| p.0 == address)
            .unwrap()
            .1
    };
    let calls = Cell::new(0);
    let query = || {
        calls.set(calls.get() + 1);
        sys::power_on_reason()
    };
    for (bad, _) in BOOT_REASON_PROBES {
        assert_eq!(
            read_boot_reason(|a| image(a) ^ u32::from(a == bad), query),
            Err(SnapshotError::Unsupported)
        );
    }
    assert_eq!(calls.get(), 0);
    assert_eq!(read_boot_reason(image, query), Ok(BootReason::Reset));
    assert_eq!(calls.get(), 1);
}

#[test]
fn boot_reason_retains_the_original_unknown_word() {
    use pm::BootReason::*;
    for (code, expected) in [
        (0, Unknown(0)),
        (1, PowerKey),
        (2, Reset),
        (3, Vbat),
        (4, Rtc),
        (5, WatchdogOrException),
        (6, Vbus),
        (7, Unknown(7)),
        (-1, Unknown(u32::MAX)),
        (i32::MIN, Unknown(0x8000_0000)),
    ] {
        assert_eq!(
            pm::BootReason::from(sys::PowerOnReason::from(code)),
            expected
        );
    }
}

#[test]
fn power_key_checks_each_word_before_one_cached_read() {
    use addr::PWRKEY_PROBES;
    use pm::{SnapshotError::Unsupported, read_power_key};
    let rows = include_str!("../../docs/abi/oslo_exports.csv");
    let row = rows.lines().find(|line| line.starts_with("98,")).unwrap();
    let mut fields = row.split(',');
    let entry = format!("0x{:08X}", addr::QL_GET_PWRKEY_STATUS);
    assert_eq!(fields.nth(2), Some(entry.as_str()));
    assert_eq!(fields.nth(2), Some("ql_get_pwrkey_status"));
    assert_eq!(PWRKEY_PROBES[0].0, addr::QL_GET_PWRKEY_STATUS & !3);
    assert_eq!(PWRKEY_PROBES.last().unwrap().0, addr::RESOLVER_SLOT_ADDR);
    let image = |a| PWRKEY_PROBES.iter().find(|p| p.0 == a).unwrap().1;
    ffi::KEY_READS.store(0, SeqCst);
    for (bad, _) in PWRKEY_PROBES {
        assert_eq!(
            read_power_key(|a| image(a) ^ u32::from(a == bad)),
            Err(Unsupported)
        );
    }
    assert_eq!(ffi::KEY_READS.load(SeqCst), 0);
    for (value, expected) in [(0, Ok(false)), (1, Ok(true)), (2, Err(Unsupported))] {
        ffi::KEY.store(value, SeqCst);
        assert_eq!(read_power_key(image), expected);
        assert_eq!(ffi::KEY_READS.swap(0, SeqCst), 1);
    }
}

#[test]
fn lte_rssi_uses_word_four_and_requires_valid_lte_measurements() {
    let modem = net::cellular::Modem::new(1).unwrap();
    let sample = |words| {
        *ffi::SIGNAL.lock().unwrap() = words;
        let signal = modem.signal_strength().unwrap();
        assert_eq!(signal.raw(), &words);
        signal.lte_rssi_dbm()
    };
    assert_eq!(sample([0; 9]), None);
    let lte = |rssi, rsrp, rsrq| sample([99, 99, 255, 255, rssi, rsrp, rsrq, 255, 0]);
    for v in [-111, -80, -15] {
        assert_eq!(lte(v, -141, -20), Some(v));
        assert_eq!(lte(v, -44, -3), Some(v));
    }
    for v in [-112, -14, 0, 97, 99, 255] {
        assert_eq!(lte(v, -94, -9), None);
    }
    assert_eq!(lte(-80, 255, -9), None);
    assert_eq!(lte(-80, -94, 255), None);
}

#[test]
fn pm_fingerprint_rejects_each_mismatch_before_pm_data() {
    use addr::pm as abi;
    use pm::{SnapshotError, Width::*, read_snapshot};
    use std::cell::Cell;
    let count = Cell::new(0);
    for (index, &(bad, _)) in abi::PROBES.iter().enumerate() {
        count.set(0);
        assert_eq!(
            read_snapshot(|a, width| {
                assert!(matches!(width, Word));
                let (expected, w) = abi::PROBES[count.get()];
                count.set(count.get() + 1);
                assert_eq!(a, expected);
                w ^ u32::from(a == bad)
            }),
            Err(SnapshotError::Unsupported)
        );
        assert_eq!(count.get(), index + 1);
    }
    let s = read_snapshot(|a, width| match (a, width) {
        (abi::ENABLE, Word) => 1,
        (abi::AUTOSLEEP, Byte) => 0,
        (abi::NODES, Word) => 2,
        (abi::USB_BUSY, Word) => 256,
        (abi::BLOCKERS, Half) => 0xffca,
        (abi::SYSTEM_SLEEP, Byte) => 0,
        (abi::SHALLOW, Word) => 123,
        (abi::D2, Word) => 4,
        (_, Word) => abi::PROBES.iter().find(|p| p.0 == a).unwrap().1,
        _ => unreachable!(),
    })
    .unwrap();
    assert!(s.pm_enable_sleep && s.usb_busy && !s.autosleep && !s.system_sleep);
    assert_eq!(
        (
            s.sleep_lock_count,
            s.blockers,
            s.shallow_returns,
            s.d2_returns
        ),
        (2, 0x4a, 123, 4)
    );
}

#[test]
fn pm_master_and_vote_transactions_are_serial_and_delete_once() {
    use ffi::VOTES;
    let pm = pm::Pm::new(Peri::new(peripherals::Pm));
    let start = std::sync::Barrier::new(4);
    thread::scope(|scope| {
        for id in 0..4 {
            let (pm, start) = (&pm, &start);
            scope.spawn(move || {
                start.wait();
                for _ in 0..100 {
                    if id == 0 {
                        pm.autosleep_enable(true).unwrap();
                    } else if id == 1 {
                        pm::autosleep_enable(false).unwrap();
                    } else if id == 2 {
                        drop(pm.sleep_lock(id).unwrap());
                    } else {
                        pm::SleepLock::acquire(id).unwrap().release().unwrap();
                    }
                }
            });
        }
    });
    let mut trace = std::mem::take(&mut *VOTES.lock().unwrap());
    assert_eq!(trace.len(), 1000);
    while let Some(last) = trace.pop() {
        match last {
            "master" => (),
            "set" => assert_eq!(trace.pop(), Some("create")),
            "delete" => assert_eq!(trace.pop(), Some("clear")),
            _ => panic!("interleaved: {last}"),
        }
    }
    ffi::FAIL_VOTE.store(1, SeqCst);
    assert!(matches!(pm.sleep_lock(1), Err(Error(1))));
    let guard = pm.sleep_lock(2).unwrap();
    ffi::FAIL_DELETE.store(2, SeqCst);
    assert_eq!(guard.release(), Err(Error(2)));
    let guard = pm.sleep_lock(3).unwrap();
    ffi::FAIL_VOTE.store(3, SeqCst);
    assert_eq!(guard.release(), Err(Error(3)));
    assert_eq!(
        *VOTES.lock().unwrap(),
        [
            "create", "set", "delete", "create", "set", "clear", "delete", "create", "set",
            "clear", "delete"
        ]
    );
}

#[test]
fn pwm_limits_endpoints_and_shared_gate_in_both_stop_orders() {
    use ffi::{GROUP_OFF, PAD, PWM_ARGS};
    use pwm::{Clock::*, Config, Pwm0, Pwm1};
    let mut a = Peri::new(peripherals::Gpio28);
    let mut b = Peri::new(peripherals::Gpio30);
    let clocks = || {
        [
            pwm_io::CLOCKS[0].load(SeqCst),
            pwm_io::CLOCKS[1].load(SeqCst),
        ]
    };
    PAD.lock().unwrap().clear();
    for (d, p, h) in [
        (0, 2, 1),
        (65, 2, 1),
        (1, 0, 0),
        (1, 1025, 1),
        (1, 1025, 1025),
        (1, 3, 4),
    ] {
        assert_eq!(Config::new(Fast, d, p, h), Err(Error::INVALID_ARG));
    }
    let wave = Config::new(Slow, 64, 1024, 1023).unwrap();
    pwm_io::MISMATCH.store(1, SeqCst);
    assert!(matches!(
        Pwm0::new(a.reborrow(), wave),
        Err(Error::UNSUPPORTED)
    ));
    pwm_io::MISMATCH.store(0, SeqCst);
    assert!(PAD.lock().unwrap().is_empty() && PWM_ARGS.lock().unwrap().is_empty());
    let low = Config::new(Fast, 1, 1, 0).unwrap();
    let high = Config::new(Fast, 1, 1024, 1024).unwrap();
    let mut x = Pwm0::new(a.reborrow(), low).unwrap();
    x.configure(high).unwrap();
    assert_eq!(*PAD.lock().unwrap(), [(117, 1, 2, 0), (117, 1, 1, 1)]);
    assert!(PWM_ARGS.lock().unwrap().is_empty());
    x.configure(wave).unwrap();
    assert_eq!(
        PWM_ARGS.lock().unwrap()[0],
        (117, [64, 1024 << 16 | 1023, 1])
    );
    let y = Pwm1::new(b.reborrow(), wave).unwrap();
    assert_eq!(clocks(), [0x13, 0x12]);
    x.configure(low).unwrap();
    assert_eq!(clocks(), [0x11, 0x12]);
    drop(x);
    assert_eq!(GROUP_OFF.load(SeqCst), 0);
    y.stop().unwrap();
    assert_eq!(clocks(), [0x10, 0x10]);
    let x = Pwm0::new(a, wave).unwrap();
    ffi::PWM_FAIL.store(-2, SeqCst);
    assert!(matches!(Pwm1::new(b.reborrow(), wave), Err(Error(-2))));
    assert_eq!(clocks(), [0x13, 0x10]);
    let y = Pwm1::new(b, wave).unwrap();
    drop(y);
    assert_eq!(clocks(), [0x13, 0x10]);
    assert_eq!(GROUP_OFF.load(SeqCst), 1);
    drop(x);
    assert_eq!(GROUP_OFF.load(SeqCst), 2);
    assert_eq!(clocks(), [0x10, 0x10]);
}

#[test]
fn progress_registration_is_bounded_and_slots_are_never_recycled() {
    let progress = wdt::Progress::new();
    for n in 0..16 {
        assert_eq!(progress.register().unwrap().mask(), 1 << n);
    }
    assert!(progress.register().is_none());
}

#[test]
fn progress_registration_claims_each_bit_once_under_contention() {
    let progress = wdt::Progress::new();
    let start = std::sync::Barrier::new(17);
    thread::scope(|scope| {
        let workers: Vec<_> = (0..17)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    let mut heartbeat = progress.register()?;
                    heartbeat.beat();
                    Some(heartbeat.mask())
                })
            })
            .collect();
        let mut masks: Vec<_> = workers
            .into_iter()
            .filter_map(|t| t.join().unwrap())
            .collect();
        masks.sort_unstable();
        assert_eq!(masks, (0..16).map(|i| 1u16 << i).collect::<Vec<_>>());
    });
    assert!(progress.register().is_none());
}

#[test]
fn watchdog_rejects_stale_or_duplicate_heartbeats_and_latches_miss() {
    use wdt::{Progress, SupervisionError::Missing, Wdt};
    let progress = Progress::new();
    let mut worker = progress.register().unwrap();
    let mut reactor = progress.register().unwrap();
    reactor.beat(); // Pre-start progress cannot carry into supervision.
    let mut supervisor = Wdt::start(Peri::new(peripherals::Wdt), 60)
        .unwrap()
        .supervise(&progress);
    worker.beat();
    let mut late = progress.register().unwrap(); // Preserve the worker's completed beat.
    late.beat();
    reactor.beat();
    assert_eq!(supervisor.finish_window(), Ok(()));
    worker.beat();
    late.beat();
    reactor.beat();
    reactor.beat();
    assert_eq!(supervisor.finish_window(), Ok(()));
    late.beat();
    worker.beat();
    worker.beat();
    assert_eq!(reactor.mask(), 2);
    assert_eq!(supervisor.finish_window(), Err(Missing(reactor.mask())));
    worker.beat();
    late.beat();
    reactor.beat();
    assert_eq!(supervisor.finish_window(), Err(Missing(reactor.mask())));
    drop(supervisor);
    assert_eq!(ffi::FEEDS.load(SeqCst), 2);
    assert_eq!(ffi::STOPS.load(SeqCst), 0);
}

#[test]
fn adc_wrap_and_rtc_validation_keep_read_path_separate() {
    use adc::{Adc, Channel::*, Sample};
    os::TICKS.store(u32::MAX, SeqCst);
    ffi::RAW_TICKS.store(u32::MAX, SeqCst);
    let mut adc = Adc::new(Peri::new(peripherals::Adc)).unwrap();
    assert_eq!(
        adc.read_timed(Adc0),
        Ok(Sample {
            millivolts: 1234,
            os_ticks: 0,
            rtc_ticks: 32
        })
    );
    assert_eq!(
        adc.read_timed(Adc1),
        Ok(Sample {
            millivolts: 1235,
            os_ticks: 1,
            rtc_ticks: 32
        })
    );
    let mut rtc = rtc::Rtc::new(Peri::new(peripherals::Rtc));
    let (time, weekday) = rtc.read().unwrap();
    assert_eq!(weekday, 4);
    assert_eq!(
        rtc.set_with_nvm_write(rtc::DateTime { year: 2025, ..time }),
        Err(rtc::Error::InvalidCalendar)
    );
    assert_eq!(ffi::RTC_WRITES.load(SeqCst), 0);
    rtc.set_with_nvm_write(time).unwrap();
    assert_eq!(ffi::RTC_WRITES.load(SeqCst), 1);
}

#[test]
fn confirmed_stop_backoff_and_exhaustion() {
    use ffi::{DIALS, PDP, STOPS_PDP};
    use net::{
        cellular::{Modem, RadioMode, RecoveryError, RecoveryPolicy},
        error::Error,
    };
    let m = Modem::new(1).unwrap();
    let p = RecoveryPolicy {
        attempts: 3,
        stop_timeout_ms: 60,
        initial_backoff_ms: 10,
        max_backoff_ms: 15,
    };
    for apn in ["", "ims", "a,b", "one..two", "x\0bad"] {
        assert_eq!(
            m.recover_ipv4(apn, p).unwrap_err(),
            RecoveryError::Control(Error::InvalidArg)
        );
    }
    assert_eq!(STOPS_PDP.load(SeqCst), 0);
    os::TICKS.store(u32::MAX - 4, SeqCst);
    PDP.store(1, SeqCst);
    assert_eq!(
        m.recover_ipv4("approved", p).unwrap_err(),
        RecoveryError::Control(Error::Timeout)
    );
    assert_eq!(DIALS.load(SeqCst), 0);
    assert_eq!(STOPS_PDP.load(SeqCst), 1);
    PDP.store(4, SeqCst);
    assert_eq!(m.stop_data_call_confirmed(2, 10), Err(Error::Timeout));
    assert_eq!(m.stop_data_call_confirmed(1, 10), Err(Error::Timeout));
    PDP.store(0, SeqCst);
    assert!(m.recover_ipv4("approved", p).unwrap().is_active());
    PDP.store(2, SeqCst);
    let start = os::systicks();
    assert_eq!(
        m.recover_ipv4("approved", p).unwrap_err(),
        RecoveryError::Exhausted {
            attempts: 3,
            last: Error::Os(-1)
        }
    );
    assert_eq!(os::systicks().wrapping_sub(start), 8);
    assert_eq!(DIALS.load(SeqCst), 4);
    assert_eq!(STOPS_PDP.load(SeqCst), 7);
    for mode in [RadioMode::Flight, RadioMode::Full] {
        m.set_cfun(mode).unwrap();
        assert_eq!(m.radio_state(), Ok(mode as u32));
    }
}
