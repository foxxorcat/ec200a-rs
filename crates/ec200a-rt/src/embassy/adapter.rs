//! Standard Embassy main adapter. No storage or code in manual-entry images.

use super::{PEND_SEM, Spawner};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, Ordering};
use ec200a_sys::ffi::{ql_rtos_task_get_current_ref, ql_rtos_task_sleep_ms};

// Only the automatic entry publishes an owner. Manual init retains its existing
// unsafe single-thread contract. No OS calls are made with interrupts masked.
static OWNER: AtomicPtr<u8> = AtomicPtr::new(null_mut());

fn current() -> *mut u8 {
    let mut handle = null_mut();
    // SAFETY: this is an output pointer to one live task handle.
    if unsafe { ql_rtos_task_get_current_ref(&mut handle) } == 0 {
        handle
    } else {
        null_mut()
    }
}

pub(super) fn check_owner() {
    let owner = OWNER.load(Ordering::Acquire);
    if !owner.is_null() {
        assert!(owner == current(), "not the executor thread");
    }
}

/// Adapter for `#[embassy_executor::main]`. A single ThreadX task owns the
/// global raw executor and its semaphore. Construction alone has no OS effects.
#[derive(Default)]
pub struct Executor {
    _private: (),
}

impl Executor {
    pub const fn new() -> Self {
        Self { _private: () }
    }

    /// Run once in the application task with IRQ enabled. A failed initialization
    /// parks this caller without polling uninitialized storage or resetting OSLO.
    pub fn run(&'static mut self, start: impl FnOnce(Spawner)) -> ! {
        // Claim before calling OSLO. A legacy manual init must not race us
        // (its unsafe contract), nor may a second safe caller poll this cell.
        let owner = current();
        if owner.is_null()
            || PEND_SEM.load(Ordering::Acquire) != 0
            || OWNER.compare_exchange(null_mut(), owner, Ordering::AcqRel, Ordering::Acquire).is_err()
            // SAFETY: the single winner initializes the static storage once.
            || {
                let rc = unsafe { super::init() };
                if rc != 0 { crate::record_task_error(rc as u32); }
                rc != 0
            }
        {
            loop {
                // SAFETY: the application task can sleep with IRQ enabled.
                unsafe { ql_rtos_task_sleep_ms(1000) };
            }
        }
        start(super::spawner());
        // SAFETY: successful init above, on this same thread, no other poller.
        unsafe { super::run() }
    }
}
