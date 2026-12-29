//! Experimental BETA0905 mono signed 16-bit little-endian PCM. Board routing
//! and event semantics still need hardware tests. See docs/abi/audio_pcm_abi.md.
//!
//! Use an IRQ-enabled task after OSLO startup. Keep AT/QPY control, calls and
//! power transitions out of the session. The firmware allocates audio objects
//! and writes can wait indefinitely. Only playback event waiting is async.
//! No HAL call here probes a codec, selects a route or saves configuration.

use crate::peripherals::{Gpio35, I2c0, PcmPins, Peri};
use core::marker::PhantomData;
use core::sync::atomic::{AtomicU32, Ordering::*};
use ec200a_sys::addr::{OSLO_STACK_RAM, audio as abi};

#[cfg(not(test))]
mod raw;
#[cfg(test)]
use crate::raw;
use raw::word;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Error {
    FirmwareMismatch,
    WrongContext,
    WrongRoute,
    Busy,
    /// A callback identity cannot be recycled safely on this firmware.
    Exhausted,
    OpenFailed,
    InvalidTrack,
    InvalidBlock,
    Os(i32),
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Rate {
    Hz8000,
    Hz16000,
}

impl Rate {
    fn config(self) -> &'static [u32; 3] {
        match self {
            Self::Hz8000 => &[1, 8000, 0],
            Self::Hz16000 => &[1, 16000, 0],
        }
    }

    /// Bytes in one 20 ms mono block.
    pub const fn block_bytes(self) -> usize {
        match self {
            Self::Hz8000 => 320,
            Self::Hz16000 => 640,
        }
    }
}

/// Live RAM only. These bytes need not match saved settings or pin levels.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Route {
    /// 2 internal, 0 external.
    pub selector: u8,
    /// External detection cache. Ignore on the internal path.
    pub codec_id: u8,
    /// QAUDMOD cache, normally 0..=2. Physical output mapping is unverified.
    pub mode: u8,
    /// Device selected by the firmware, independent of the QAUDMOD cache.
    pub device: u32,
    /// Active calibration profile ID (0 handset, 1 hands-free, 2 headset).
    pub profile_id: u32,
}

fn guard() -> Result<(), Error> {
    if !raw::task_context() {
        return Err(Error::WrongContext);
    }
    if abi::PROBES.iter().any(|&(a, v)| word(a) != v) {
        return Err(Error::FirmwareMismatch);
    }
    Ok(())
}

/// Read #316. No gain, PA or calibration changes.
pub fn volume() -> Result<u32, Error> {
    guard()?;
    Ok(raw::volume())
}

/// Read the live routing bytes without running codec initialization (which can write NV).
pub fn route() -> Result<Route, Error> {
    guard()?;
    Ok(Route {
        selector: raw::byte(abi::ROUTE),
        codec_id: raw::byte(abi::CODEC),
        mode: raw::byte(abi::MODE),
        device: word(abi::DEVICE),
        profile_id: word(abi::PROFILE),
    })
}

/// Permission to open a stream on an already configured route. One live HAL
/// stream globally. The slot also remains reserved if a handle is forgotten.
pub struct Audio(Route);

impl Audio {
    /// Refuses an external route, even if a codec is already detected.
    pub fn internal() -> Result<Self, Error> {
        let current = route()?;
        if current.selector != 2 {
            return Err(Error::WrongRoute);
        }
        Ok(Self(current))
    }

    /// Use an existing external codec (RT5616, NAU8810, ALC5616E or ES8311).
    /// This permanently consumes module pins 24..27 and I²C0 (41/42), even
    /// on error. #314 cannot guarantee hardware quiescence. No pinmux or
    /// clock setup here. Confirm codec, clocks and wiring before streaming.
    pub fn external(
        _pins: PcmPins<'static>,
        _bus: Peri<'static, I2c0>,
        _sda: Peri<'static, Gpio35>,
    ) -> Result<Self, Error> {
        let current = route()?;
        if current.selector != 0 || !matches!(current.codec_id, 1..=4) {
            return Err(Error::WrongRoute);
        }
        Ok(Self(current))
    }

    /// Open for blocking writes without registering a #317 event callback.
    /// Reopening does not consume any of the 64 callback slots. Writes can
    /// block indefinitely. Drop requests stop and can discard queued audio.
    /// Neither operation guarantees that the codec is ready for sleep.
    pub fn playback_blocking(&mut self, rate: Rate) -> Result<BlockingPlayback<'_>, Error> {
        self.open(rate, PLAY).map(BlockingPlayback)
    }

    /// Open with event delivery. At most 64 callback registrations per boot,
    /// including failed registration attempts. See [`Error::Exhausted`].
    pub fn playback(&mut self, rate: Rate) -> Result<Playback<'_>, Error> {
        self.open(rate, PLAY_EVENTS).map(Playback)
    }

    /// Open for synchronous capture. #311 installs its own fixed log callback.
    pub fn recorder(&mut self, rate: Rate) -> Result<Recorder<'_>, Error> {
        self.open(rate, RECORD).map(Recorder)
    }

    fn open(&mut self, rate: Rate, flags: u32) -> Result<Stream<'_>, Error> {
        if route()? != self.0 {
            return Err(Error::WrongRoute);
        }
        let idle = SLOT.claim()?;
        let id = SLOT.issued.load(Relaxed);
        if flags == PLAY_EVENTS && id as usize == CALLBACKS.len() {
            SLOT.state.store(idle, Release);
            return Err(Error::Exhausted);
        }
        let h = raw::open(rate.config(), flags);
        if h == 0 {
            SLOT.state.store(idle, Release);
            return Err(Error::OpenFailed);
        }
        // A corrupt handle cannot even be passed to #314. Fail closed and
        // quarantine the slot rather than guessing ownership of foreign RAM.
        let inner = validate(h, flags)?;
        let stream = Stream {
            h,
            rate,
            flags,
            owner: PhantomData,
        };
        // Keep non-event streams RESERVED for their full lifetime. A late
        // callback can carry both the last issued ID and a reused address.
        SLOT.track.store(inner as u32, Relaxed);
        if flags == PLAY_EVENTS {
            SLOT.head.store(0, Relaxed);
            SLOT.tail.store(0, Relaxed);
            SLOT.issued.store(id + 1, Relaxed);
            SLOT.state.store(idle | ACTIVE, Release);
            let rc = raw::register(h, CALLBACKS[id as usize]);
            if rc != 0 {
                return Err(Error::Os(rc)); // Stream::drop invalidates the callback first
            }
        }
        Ok(stream)
    }
}

const PLAY: u32 = 0;
const RECORD: u32 = 4;
const PLAY_EVENTS: u32 = 8;

fn object(address: usize, len: usize) -> bool {
    address.is_multiple_of(4)
        && OSLO_STACK_RAM
            .iter()
            .any(|&(lo, hi)| address >= lo && address <= hi - len)
}

struct Stream<'a> {
    h: usize,
    rate: Rate,
    flags: u32,
    owner: PhantomData<(&'a mut Audio, *mut ())>, // task-local, !Send + !Sync
}

fn validate(h: usize, flags: u32) -> Result<usize, Error> {
    guard()?;
    if !object(h, 32) || word(h + 24) != flags || raw::byte(h + 28) != 1 {
        return Err(Error::InvalidTrack);
    }
    let (offset, bytes, table) = if flags == RECORD {
        (4, 128, abi::RECORDERS)
    } else {
        (0, 216, abi::PLAYBACKS)
    };
    let inner = word(h + offset) as usize;
    if !object(inner, bytes) || !(0..6).any(|i| word(table + 4 * i) as usize == inner) {
        return Err(Error::InvalidTrack);
    }
    Ok(inner)
}

impl Drop for Stream<'_> {
    fn drop(&mut self) {
        if self.flags == PLAY_EVENTS {
            // Invalidate this generation before #314. Preserve the producer
            // bit until an admitted callback exits, even across close.
            SLOT.state.fetch_add(GENERATION + CLOSING - ACTIVE, AcqRel);
            #[cfg(feature = "embassy")]
            SLOT.waker.clear();
        }
        if validate(self.h, self.flags).is_ok() && raw::close(self.h) == 0 {
            SLOT.state.fetch_and(!PHASE, Release);
        }
    }
}

impl Stream<'_> {
    fn write_block(&mut self, block: &[u8]) -> Result<(), Error> {
        if block.len() != self.rate.block_bytes() {
            return Err(Error::InvalidBlock);
        }
        let track = validate(self.h, self.flags)?;
        // Mode 2 retains the caller's pointer. Require mode 1, no residual
        // and exactly one firmware block even on a descriptor allocation failure.
        if track != SLOT.track.load(Relaxed) as usize
            || word(track + 0x48) != 1
            || word(track + 0xac) != block.len() as u32
            || word(track + 0xa4) != 0
            || !object(word(track + 0xa0) as usize, block.len())
        {
            return Err(Error::InvalidTrack);
        }
        let n = raw::write(self.h, block);
        if n != block.len() as i32 {
            return Err(Error::Os(n));
        }
        Ok(())
    }
}

/// Playback without user callbacks. Drop requests stop without waiting for
/// the firmware to drain its queue or reclaim the track.
pub struct BlockingPlayback<'a>(Stream<'a>);

impl BlockingPlayback<'_> {
    /// Submit one 20 ms block (320 or 640 bytes). The firmware copies the
    /// input during this call but can wait indefinitely for queue space.
    /// Success does not mean the samples have reached the speaker.
    pub fn write_block(&mut self, block: &[u8]) -> Result<(), Error> {
        self.0.write_block(block)
    }
}

/// Exclusive playback stream. Drop requests stop, without a drain guarantee.
pub struct Playback<'a>(Stream<'a>);

impl Playback<'_> {
    /// Submit exactly 320 or 640 bytes. Reject odd or partial samples rather
    /// than silently truncating. May wait indefinitely on a full OSLO queue.
    pub fn write_block(&mut self, block: &[u8]) -> Result<(), Error> {
        self.0.write_block(block)
    }

    /// Dequeue a raw event. Full queue or concurrent producer drops the new
    /// event. These are advisory notifications, never completion fences.
    pub fn try_event(&mut self) -> Option<u32> {
        SLOT.pop()
    }

    /// Wait for a raw playback event. Cancellation removes the static waiter.
    /// Use Embassy or [`crate::os::block_on::block_on_static`] with a dedicated
    /// persistent semaphore. Never use stack-backed `os::block_on`. A waker
    /// taken by the audio task can fire after cancellation or completion.
    #[cfg(feature = "embassy")]
    pub async fn next_event(&mut self) -> u32 {
        struct Waiter;
        impl Drop for Waiter {
            fn drop(&mut self) {
                SLOT.waker.clear();
            }
        }
        let _waiter = Waiter;
        core::future::poll_fn(|cx| {
            if let Some(event) = self.try_event() {
                return core::task::Poll::Ready(event);
            }
            SLOT.waker.register(cx.waker());
            self.try_event()
                .map_or(core::task::Poll::Pending, core::task::Poll::Ready)
        })
        .await
    }
}

/// Exclusive capture stream. There is no exported capture callback setter.
pub struct Recorder<'a>(Stream<'a>);

impl Recorder<'_> {
    /// Receive one whole block. A short buffer is rejected before dequeue.
    /// #312 returns -1 for an empty queue as well as other errors.
    pub fn read_block(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        let bytes = self.0.rate.block_bytes();
        let block = out.get_mut(..bytes).ok_or(Error::InvalidBlock)?;
        let record = validate(self.0.h, self.0.flags)?;
        // #312 can initiate an asynchronous auto-close when the remaining
        // duration reaches zero. Stop one block early. Drop closes normally.
        if word(record + 0x10) != 1
            || word(record + 0x14) != self.0.rate.config()[1]
            || word(record + 0x74) <= 20
        {
            return Err(Error::InvalidTrack);
        }
        let n = raw::read(self.0.h, block);
        if n != bytes as i32 {
            return Err(Error::Os(n));
        }
        Ok(bytes)
    }
}

// Bits 0..1: idle/reserved/active/closing. Bit 2: one admitted callback.
// High bits: generation, advanced only when closing an event stream.
// At most 64 tickets can ever be issued, so the generation cannot wrap.
const RESERVED: u32 = 1;
const ACTIVE: u32 = 2;
const CLOSING: u32 = 3;
const PHASE: u32 = 3;
const PRODUCER: u32 = 4;
const GENERATION: u32 = 8;
const CAPACITY: u32 = 16;

struct Slot {
    state: AtomicU32,
    issued: AtomicU32,
    track: AtomicU32,
    head: AtomicU32,
    tail: AtomicU32,
    ring: [AtomicU32; CAPACITY as usize],
    #[cfg(feature = "embassy")]
    waker: crate::waker::WakerSlot,
}

static SLOT: Slot = Slot {
    state: AtomicU32::new(0),
    issued: AtomicU32::new(0),
    track: AtomicU32::new(0),
    head: AtomicU32::new(0),
    tail: AtomicU32::new(0),
    ring: [const { AtomicU32::new(0) }; CAPACITY as usize],
    #[cfg(feature = "embassy")]
    waker: crate::waker::WakerSlot::new(),
};

impl Slot {
    fn claim(&self) -> Result<u32, Error> {
        let idle = self.state.load(Acquire);
        if idle & (PHASE | PRODUCER) != 0 {
            return Err(Error::Busy);
        }
        self.state
            .compare_exchange(idle, idle | RESERVED, AcqRel, Acquire)
            .map_err(|_| Error::Busy)
    }

    fn pop(&self) -> Option<u32> {
        let tail = self.tail.load(Relaxed);
        if tail == self.head.load(Acquire) {
            return None;
        }
        let event = self.ring[(tail % CAPACITY) as usize].load(Relaxed);
        self.tail.store(tail.wrapping_add(1), Release);
        Some(event)
    }

    #[inline(never)]
    fn deliver(&self, id: u32, track: usize, event: u32) {
        let active = self.state.load(Acquire);
        // Never follow track. Even a matching DDR address can be recycled.
        // CAS the exact generation to close the validation/admission race.
        if active & (PHASE | PRODUCER) != ACTIVE
            || id != self.issued.load(Relaxed)
            || track != self.track.load(Relaxed) as usize
            || !object(track, 216)
            || guard().is_err()
            || self
                .state
                .compare_exchange(active, active | PRODUCER, AcqRel, Acquire)
                .is_err()
        {
            return;
        }
        let head = self.head.load(Relaxed);
        if head.wrapping_sub(self.tail.load(Acquire)) < CAPACITY {
            self.ring[(head % CAPACITY) as usize].store(event, Relaxed);
            self.head.store(head.wrapping_add(1), Release);
            #[cfg(feature = "embassy")]
            self.waker.wake();
        }
        self.state.fetch_and(!PRODUCER, Release);
    }
}

/// Simulate a fresh boot between single-threaded host tests, after joining
/// all callback threads. No production path can revoke or reset a ticket.
#[cfg(test)]
pub(crate) fn reset_for_test() {
    SLOT.state.store(0, Relaxed);
    SLOT.issued.store(0, Relaxed);
}

// #317 supplies neither a cookie nor an unregister fence. Bake each ticket
// into a different callback, never reusing one during this boot. Thus an
// old callback after address reuse cannot impersonate a new generation.
type Callback = extern "C" fn(usize, u32);
extern "C" fn notify<const ID: u32>(track: usize, event: u32) {
    SLOT.deliver(ID, track, event);
}

macro_rules! callbacks {
    ($($id:literal),*) => { [$(notify::<$id>),*] };
}
const CALLBACKS: [Callback; 64] = callbacks!(
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26,
    27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50,
    51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64
);
