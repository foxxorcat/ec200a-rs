//! One-shot registration for a single peripheral waiter. On ThreadX even a
//! semaphore release can switch tasks immediately, so the slot protects only
//! moving the waker. All waker vtable calls run outside the slot's lock.

use core::cell::Cell;
use core::task::Waker;

use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};

pub(crate) struct WakerSlot(Mutex<CriticalSectionRawMutex, Cell<Option<Waker>>>);

impl WakerSlot {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(Cell::new(None)))
    }

    /// Pollers must recheck readiness after registering to cover a concurrent event.
    pub(crate) fn register(&self, waker: &Waker) {
        let next = waker.clone();
        let old = self.0.lock(|slot| slot.replace(Some(next)));
        drop(old);
    }

    pub(crate) fn clear(&self) {
        let old = self.0.lock(Cell::take);
        drop(old);
    }

    #[inline(never)]
    pub(crate) fn wake(&self) {
        let pending = self.0.lock(Cell::take);
        if let Some(waker) = pending {
            waker.wake();
        }
    }
}
