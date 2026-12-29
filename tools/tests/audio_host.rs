//! Offline BETA0905 PCM tests. Foreign addresses are numeric keys only.
//! Each test simulates a fresh boot. Run serially via test_hal.py.
#![forbid(unsafe_code)]
extern crate self as ec200a_sys;
extern crate self as embassy_sync;
#[path = "../../crates/ec200a-sys/src/addr.rs"]
pub mod addr;
#[path = "../../crates/ec200a-hal/src/audio.rs"]
pub mod audio;
#[path = "../../crates/ec200a-hal/src/waker.rs"]
mod waker;

use addr::audio as abi;
use audio::{Audio, Error, Rate::*};
use std::{
    collections::HashMap,
    sync::{
        Arc, Barrier, LazyLock, Mutex,
        atomic::{AtomicU32, Ordering::SeqCst},
    },
    task::{Context, Poll, Wake, Waker},
    thread,
};

// Keep the real WakerSlot. Replace only the board critical section.
pub mod blocking_mutex {
    pub mod raw {
        pub enum CriticalSectionRawMutex {}
    }
    pub struct Mutex<R, T>(std::sync::Mutex<T>, std::marker::PhantomData<R>);
    impl<R, T> Mutex<R, T> {
        pub const fn new(value: T) -> Self {
            Self(std::sync::Mutex::new(value), std::marker::PhantomData)
        }
        pub fn lock<O>(&self, f: impl FnOnce(&T) -> O) -> O {
            f(&self.0.lock().unwrap())
        }
    }
}

pub mod peripherals {
    pub struct Gpio35;
    pub struct I2c0;
    pub struct Peri<'a, T>(pub std::marker::PhantomData<&'a mut T>);
    pub struct PcmPins<'a>(pub std::marker::PhantomData<&'a mut ()>);
}

const HANDLE: usize = 0x0700_0000;
const INNER: usize = HANDLE + 0x100;
type Callback = extern "C" fn(usize, u32);

#[derive(Default)]
struct Mock {
    memory: HashMap<usize, u32>,
    cb: Option<Callback>,
    irq: bool,
    context_checks: usize,
    fail_open: bool,
    fail_register: bool,
    fail_close: bool,
    corrupt: Option<usize>,
    reads: usize,
    writes: usize,
    closes: usize,
}

static MOCK: LazyLock<Mutex<Mock>> = LazyLock::new(Default::default);
fn mock() -> std::sync::MutexGuard<'static, Mock> {
    MOCK.lock().unwrap()
}
fn callback() -> Callback {
    mock().cb.unwrap()
}
fn reset() {
    audio::reset_for_test();
    let mut m = mock();
    *m = Mock::default();
    m.memory.extend(abi::PROBES.iter().copied());
    m.memory.extend([
        (abi::ROUTE, 2),
        (abi::CODEC, 0),
        (abi::MODE, 1),
        (abi::DEVICE, 2),
        (abi::PROFILE, 2),
    ]);
}

mod raw {
    use super::*;
    pub fn task_context() -> bool {
        let mut m = mock();
        m.context_checks += 1;
        !m.irq
    }
    pub fn word(a: usize) -> u32 {
        assert_ne!(a, HANDLE + 28);
        mock().memory[&a]
    }
    pub fn byte(a: usize) -> u8 {
        mock().memory[&a] as u8
    }
    pub fn volume() -> u32 {
        9
    }
    pub fn open(cfg: &'static [u32; 3], flags: u32) -> usize {
        let mut m = mock();
        if m.fail_open {
            return 0;
        }
        assert!(matches!(cfg, [1, 8000 | 16000, 0]));
        assert!(matches!(flags, 0 | 4 | 8));
        m.cb = None;
        let inner = m.corrupt.unwrap_or(INNER) as u32;
        let table = if flags == 4 {
            abi::RECORDERS
        } else {
            abi::PLAYBACKS
        };
        for i in 0..6 {
            m.memory.insert(table + i * 4, 0);
        }
        m.memory.insert(table + 20, inner);
        m.memory.extend([
            (HANDLE + 24, flags),
            (HANDLE + 28, 1),
            (HANDLE, inner),
            (HANDLE + 4, inner),
            (INNER + 0x10, 1),
            (INNER + 0x14, cfg[1]),
            (INNER + 0x74, i32::MAX as u32),
            (INNER + 0x48, 1),
            (INNER + 0xa0, (INNER + 0x100) as u32),
            (INNER + 0xa4, 0),
            (INNER + 0xac, cfg[1] / 25),
        ]);
        HANDLE
    }
    pub fn register(h: usize, cb: Callback) -> i32 {
        assert_eq!(h, HANDLE);
        let mut m = mock();
        assert_eq!(m.memory[&(HANDLE + 24)], 8);
        m.cb = Some(cb);
        if m.fail_register { -1 } else { 0 }
    }
    pub fn write(h: usize, block: &[u8]) -> i32 {
        assert_eq!(h, HANDLE);
        mock().writes += 1;
        block.len() as i32
    }
    pub fn read(h: usize, block: &mut [u8]) -> i32 {
        assert_eq!(h, HANDLE);
        mock().reads += 1;
        block.fill(0x55);
        block.len() as i32
    }
    pub fn close(h: usize) -> i32 {
        assert_eq!(h, HANDLE);
        let cb = mock().cb;
        if let Some(cb) = cb {
            cb(INNER, 99);
        } // callback racing #314
        let mut m = mock();
        m.closes += 1;
        m.memory.remove(&(HANDLE + 28));
        if m.fail_close { -1 } else { 0 }
    }
}

#[test]
fn thumb_entries_match_oslo_exports_and_have_fingerprints() {
    let exports = include_str!("../../docs/abi/oslo_exports.csv");
    for (index, name, entry) in [
        ("311", "ql_pcm_open", abi::OPEN),
        ("312", "ql_pcm_read", abi::READ),
        ("313", "ql_pcm_write", abi::WRITE),
        ("314", "ql_pcm_close", abi::CLOSE),
        ("316", "ql_get_volume", abi::VOLUME),
        ("317", "ql_pcm_play_cb", abi::PLAY_CB),
    ] {
        let row = exports
            .lines()
            .find(|line| line.split(',').next() == Some(index))
            .unwrap();
        let fields: Vec<_> = row.split(',').collect();
        assert_eq!(fields[5], name);
        assert_eq!(fields[2], format!("0x{entry:08X}"));
        assert_eq!(entry & 1, 1);
        assert!(abi::PROBES.iter().any(|&(addr, _)| addr == entry & !3));
    }
}

#[test]
fn guarded_route_and_codec() {
    use peripherals::*;
    use std::marker::PhantomData;
    let external = || Audio::external(PcmPins(PhantomData), Peri(PhantomData), Peri(PhantomData));
    reset();
    assert_eq!(audio::volume(), Ok(9));
    assert!(matches!(external(), Err(Error::WrongRoute)));
    let mut device = Audio::internal().unwrap();
    mock().memory.insert(abi::ROUTE, 0);
    assert!(matches!(device.playback(Hz8000), Err(Error::WrongRoute)));
    assert!(matches!(Audio::internal(), Err(Error::WrongRoute)));
    assert!(matches!(external(), Err(Error::WrongRoute)));
    mock().memory.insert(abi::CODEC, 4);
    external().unwrap().recorder(Hz8000).unwrap();
    mock().irq = true;
    assert_eq!(audio::volume(), Err(Error::WrongContext));
    mock().irq = false;
    for &(address, value) in abi::PROBES {
        mock().memory.insert(address, value ^ 1);
        assert_eq!(audio::route(), Err(Error::FirmwareMismatch));
        mock().memory.insert(address, value);
    }
}

#[test]
fn whole_blocks_only_and_copy_mode_required() {
    reset();
    let mut device = Audio::internal().unwrap();
    for rate in [Hz8000, Hz16000] {
        let n = rate.block_bytes();
        let mut buffer = [0; 641];
        let mut play = device.playback(rate).unwrap();
        for len in [0, 1, n - 2, n - 1, n + 1] {
            assert_eq!(play.write_block(&buffer[..len]), Err(Error::InvalidBlock));
        }
        play.write_block(&buffer[..n]).unwrap();
        for (off, bad) in [(0x48, 2), (0xa0, 0), (0xa4, 2), (0xac, 0)] {
            let good = mock().memory.insert(INNER + off, bad).unwrap();
            assert_eq!(play.write_block(&buffer[..n]), Err(Error::InvalidTrack));
            mock().memory.insert(INNER + off, good);
        }
        drop(play);
        let mut rec = device.recorder(rate).unwrap();
        assert!(mock().cb.is_none());
        assert_eq!(
            rec.read_block(&mut buffer[..n - 1]),
            Err(Error::InvalidBlock)
        );
        assert_eq!(rec.read_block(&mut buffer), Ok(n));
        assert!(buffer[..n].iter().all(|&b| b == 0x55));
        assert_eq!(buffer[n], 0);
        mock().memory.insert(INNER + 0x74, 20);
        assert_eq!(rec.read_block(&mut buffer), Err(Error::InvalidTrack));
        mock().memory.insert(INNER + 0x74, i32::MAX as u32);
        mock().memory.insert(abi::RECORDERS + 20, 0);
        assert_eq!(rec.read_block(&mut buffer), Err(Error::InvalidTrack));
        mock().memory.insert(abi::RECORDERS + 20, INNER as u32);
    }
    assert_eq!(mock().reads, 2);
    assert_eq!(mock().writes, 2);
}

#[test]
fn spsc_full_empty_wrap_and_bad_callback() {
    reset();
    let mut device = Audio::internal().unwrap();
    let mut play = device.playback(Hz8000).unwrap();
    let send = callback();
    for invalid in [0, INNER + 1, INNER + 4, usize::MAX] {
        send(invalid, 42);
    }
    mock().irq = true;
    send(INNER, 42);
    mock().irq = false;
    let (a, v) = abi::PROBES[0];
    mock().memory.insert(a, v ^ 1);
    send(INNER, 42);
    mock().memory.insert(a, v);
    assert_eq!(play.try_event(), None);
    for _ in 0..3 {
        for i in 0..18 {
            send(INNER, i);
        }
        for i in 0..16 {
            assert_eq!(play.try_event(), Some(i));
        }
        assert_eq!(play.try_event(), None);
    }
}

#[test]
fn late_callbacks_cannot_follow_reused_addresses() {
    reset();
    let mut device = Audio::internal().unwrap();
    let play = device.playback(Hz8000).unwrap();
    let old = callback();
    old(INNER, 123);
    assert!(matches!(
        Audio::internal().unwrap().recorder(Hz8000),
        Err(Error::Busy)
    ));
    drop(play);
    let go = Arc::new(Barrier::new(5));
    thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                old(INNER, 42);
                go.wait();
                for _ in 0..500 {
                    old(INNER, 42);
                }
                go.wait();
            });
        }
        let mut next = device.playback(Hz16000).unwrap();
        go.wait();
        callback()(INNER, 13);
        go.wait();
        assert_eq!(next.try_event(), Some(13));
        assert_eq!(next.try_event(), None);
    });
    assert_eq!(mock().closes, 2);
}

#[derive(Default)]
struct Counter(AtomicU32);
impl Wake for Counter {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, SeqCst);
    }
}

#[test]
fn static_waiter_cancellation_and_wakeup() {
    reset();
    let mut device = Audio::internal().unwrap();
    let mut play = device.playback(Hz8000).unwrap();
    let counter = Arc::new(Counter::default());
    let waker = Waker::from(counter.clone());
    let mut cx = Context::from_waker(&waker);
    {
        let mut future = std::pin::pin!(play.next_event());
        assert!(future.as_mut().poll(&mut cx).is_pending());
    }
    callback()(INNER, 1);
    assert_eq!(counter.0.load(SeqCst), 0);
    assert_eq!(play.try_event(), Some(1));
    {
        let mut future = std::pin::pin!(play.next_event());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        callback()(INNER, 2);
        assert_eq!(counter.0.load(SeqCst), 1);
        assert_eq!(future.as_mut().poll(&mut cx), Poll::Ready(2));
    }
    let old = callback();
    {
        let mut future = Box::pin(play.next_event());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        std::mem::forget(future); // even a leaked waiter must be cleared on close
    }
    drop(play);
    old(INNER, 2);
    assert_eq!(counter.0.load(SeqCst), 1);
}

struct Wait(Barrier);
impl Wake for Wait {
    fn wake(self: Arc<Self>) {
        self.0.wait();
        self.0.wait();
    }
}

#[test]
fn in_flight_callback_defers_reopen_without_blocking_close() {
    reset();
    let mut device = Audio::internal().unwrap();
    let mut play = device.playback(Hz8000).unwrap();
    let send = callback();
    let wait = Arc::new(Wait(Barrier::new(2)));
    let waker = Waker::from(wait.clone());
    let mut cx = Context::from_waker(&waker);
    let callback_thread;
    {
        let mut future = std::pin::pin!(play.next_event());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        callback_thread = thread::spawn(move || send(INNER, 5));
        wait.0.wait(); // Waker has been taken, callback suspended inside wake.
    }
    send(INNER, 6);
    assert_eq!(play.try_event(), Some(5));
    assert_eq!(play.try_event(), None);
    drop(play);
    assert_eq!(mock().closes, 1);
    assert!(matches!(device.playback(Hz8000), Err(Error::Busy)));
    assert!(matches!(device.playback_blocking(Hz8000), Err(Error::Busy)));
    wait.0.wait();
    callback_thread.join().unwrap();
    let mut next = device.playback(Hz8000).unwrap();
    assert_eq!(next.try_event(), None);
}

#[test]
fn blocking_playback_never_uses_or_recycles_tickets() {
    reset();
    let mut device = Audio::internal().unwrap();
    for _ in 0..128 {
        let mut play = device.playback_blocking(Hz8000).unwrap();
        assert_eq!(mock().memory[&(HANDLE + 24)], 0);
        assert!(mock().cb.is_none());
        play.write_block(&[0; 320]).unwrap();
    }
    for _ in 0..64 {
        let mut play = device.playback(Hz8000).unwrap();
        callback()(INNER, 9);
        assert_eq!(play.try_event(), Some(9));
    }
    let late = callback();
    assert!(matches!(device.playback(Hz8000), Err(Error::Exhausted)));
    for _ in 0..128 {
        let mut play = device.playback_blocking(Hz16000).unwrap();
        assert!(mock().cb.is_none());
        let before = mock().context_checks;
        late(INNER, 13); // Same address and ticket as the last event stream.
        assert_eq!(mock().context_checks, before); // Rejected before calling the OS.
        play.write_block(&[0; 640]).unwrap();
    }
    assert_eq!(mock().writes, 256);
    assert_eq!(mock().closes, 320);
    assert!(matches!(device.playback(Hz8000), Err(Error::Exhausted)));
}

#[test]
fn blocking_playback_guards_the_stream_and_copy_mode() {
    reset();
    let mut device = Audio::internal().unwrap();
    let mut other = Audio::internal().unwrap();
    mock().fail_open = true;
    assert!(matches!(
        device.playback_blocking(Hz8000),
        Err(Error::OpenFailed)
    ));
    mock().fail_open = false;
    let mut play = device.playback_blocking(Hz8000).unwrap();
    assert!(matches!(other.recorder(Hz8000), Err(Error::Busy)));
    assert!(matches!(other.playback(Hz8000), Err(Error::Busy)));
    assert_eq!(play.write_block(&[0; 319]), Err(Error::InvalidBlock));
    assert_eq!(play.write_block(&[0; 640]), Err(Error::InvalidBlock));
    mock().memory.insert(INNER + 0x48, 2);
    assert_eq!(play.write_block(&[0; 320]), Err(Error::InvalidTrack));
    mock().memory.insert(INNER + 0x48, 1);
    assert_eq!(mock().writes, 0);
    mock().fail_close = true;
    drop(play);
    assert_eq!(mock().closes, 1);
    assert!(matches!(other.playback_blocking(Hz8000), Err(Error::Busy)));
}

#[test]
fn tickets_never_recycle_even_on_registration_failure() {
    reset();
    let mut device = Audio::internal().unwrap();
    mock().fail_open = true;
    assert!(matches!(device.playback(Hz8000), Err(Error::OpenFailed)));
    mock().fail_open = false;
    mock().fail_register = true;
    assert!(matches!(device.playback(Hz8000), Err(Error::Os(-1))));
    mock().fail_register = false;
    let mut old = vec![callback()];
    for _ in 1..64 {
        let mut play = device.playback(Hz8000).unwrap();
        for send in &old {
            send(INNER, 13);
        }
        callback()(INNER, 11);
        assert_eq!(play.try_event(), Some(11));
        assert_eq!(play.try_event(), None);
        old.push(callback());
    }
    assert!(matches!(device.playback(Hz8000), Err(Error::Exhausted)));
    assert_eq!(mock().closes, 64);
    device.recorder(Hz8000).unwrap();
}

#[test]
fn bad_objects_and_failed_close_quarantine_the_slot() {
    for bad in [
        0,
        INNER + 1,
        addr::LOAD_BASE - 4,
        addr::LOAD_BASE,
        u32::MAX as usize,
    ] {
        reset();
        let mut device = Audio::internal().unwrap();
        mock().corrupt = Some(bad);
        assert!(matches!(device.playback(Hz8000), Err(Error::InvalidTrack)));
        assert!(matches!(device.recorder(Hz8000), Err(Error::Busy)));
        assert_eq!(mock().closes, 0);
    }
    reset();
    let mut device = Audio::internal().unwrap();
    mock().fail_close = true;
    drop(device.playback(Hz8000).unwrap());
    assert!(matches!(device.recorder(Hz8000), Err(Error::Busy)));
}
