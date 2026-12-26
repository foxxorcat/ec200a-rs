//! OSLO software task watchdog. All calls require task context and IRQs on.
//! The OSLO worker needs a functioning scheduler. It cannot catch a complete
//! scheduler stall. The modem retains control of the hardware watchdog.

use core::sync::atomic::{AtomicBool, Ordering};
use ec200a_sys::ffi;

use crate::periph::Error;
use crate::peripherals::{self, Peri};

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum StartError {
    InvalidTimeout,
    AlreadyAttempted,
    Oslo(i32),
}

// A Peri can be reborrowed after a guard drops. Stop only clears a flag and
// the old task marks itself restartable *before* deleting its mutex and task.
// A second init could race those deletes. Failed task creation can also leave
// OSLO's creation flag cleared. No exported API joins the task.
static ATTEMPTED: AtomicBool = AtomicBool::new(false);

/// The sole armed watchdog. Dropping this guard requests a stop.
#[must_use = "keep the guard alive to keep the watchdog armed"]
pub struct Wdt<'d> {
    _token: Peri<'d, peripherals::Wdt>,
    armed: bool,
}

impl<'d> Wdt<'d> {
    /// Attempt to arm once per boot, using the same positive second count for
    /// the first period and each reload. A task checks the counter once per
    /// second. Leave ample scheduling margin for feed and stop operations.
    pub fn start(token: Peri<'d, peripherals::Wdt>, seconds: u32) -> Result<Self, StartError> {
        if seconds == 0 || seconds > i32::MAX as u32 {
            return Err(StartError::InvalidTimeout);
        }
        if ATTEMPTED.swap(true, Ordering::Relaxed) {
            return Err(StartError::AlreadyAttempted);
        }
        // BETA0905 reads both words during init and stores only their values.
        let config = [0, seconds as i32, seconds as i32];
        let rc = unsafe { ffi::ql_machine_wdt_init(&config) };
        if rc != 0 {
            // Init sets the run flag even if mutex/task creation then fails.
            let _ = unsafe { ffi::ql_machine_wdt_stop() };
            return Err(StartError::Oslo(rc));
        }
        Ok(Self {
            _token: token,
            armed: true,
        })
    }

    /// Reload the counter. This can wait on OSLO's internal mutex.
    pub fn feed(&mut self) -> Result<(), Error> {
        Error::check(unsafe { ffi::ql_machine_wdt_feed() })
    }

    /// Request asynchronous shutdown. The worker exits on its next check.
    pub fn stop(mut self) -> Result<(), Error> {
        let rc = unsafe { ffi::ql_machine_wdt_stop() };
        self.armed = false;
        Error::check(rc)
    }
}

impl Drop for Wdt<'_> {
    fn drop(&mut self) {
        if self.armed {
            let _ = unsafe { ffi::ql_machine_wdt_stop() };
        }
    }
}
