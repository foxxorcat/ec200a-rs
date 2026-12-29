//! OSLO software task watchdog. All calls require task context and IRQs on.
//! The OSLO worker needs a functioning scheduler. It cannot catch a complete
//! scheduler stall. The modem retains control of the hardware watchdog.

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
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
    stop_on_drop: bool,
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
            stop_on_drop: true,
        })
    }

    /// Transfer the only feed capability to a supervisor. Clears pre-start
    /// beats. Unlike a bare Wdt, dropping this supervisor leaves the software
    /// watchdog running. Only explicit stop can disarm it.
    pub fn supervise<'a>(mut self, progress: &'a Progress) -> Supervisor<'a, 'd> {
        progress.close_window();
        self.stop_on_drop = false;
        Supervisor {
            watchdog: self,
            progress,
            failure: None,
        }
    }

    /// Reload the counter. This can wait on OSLO's internal mutex.
    pub fn feed(&mut self) -> Result<(), Error> {
        Error::check(unsafe { ffi::ql_machine_wdt_feed() })
    }

    /// Request asynchronous shutdown. The worker exits on its next check.
    pub fn stop(mut self) -> Result<(), Error> {
        let rc = unsafe { ffi::ql_machine_wdt_stop() };
        self.stop_on_drop = false;
        Error::check(rc)
    }
}

impl Drop for Wdt<'_> {
    fn drop(&mut self) {
        if self.stop_on_drop {
            let _ = unsafe { ffi::ql_machine_wdt_stop() };
        }
    }
}

/// Up to 16 permanent task slots in one lock-free word. High half = required,
/// low half = completed. Registration and window closure are linearizable even
/// when racing a beat. Prefer registering all tasks before supervision starts.
#[derive(Default)]
pub struct Progress(AtomicU32);

impl Progress {
    pub const fn new() -> Self {
        Self(AtomicU32::new(0))
    }

    /// Returns None at capacity. Dropping a task never removes its obligation.
    pub fn register(&self) -> Option<Heartbeat<'_>> {
        let mut state = self.0.load(Ordering::Acquire);
        loop {
            let index = (state >> 16).trailing_ones();
            if index >= 16 {
                return None;
            }
            let bit = 1 << index;
            // Retry from the entire observed word so a racing beat or window close is preserved.
            match self.0.compare_exchange_weak(
                state,
                state | (bit << 16),
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(Heartbeat {
                        progress: self,
                        bit,
                    });
                }
                Err(actual) => state = actual,
            }
        }
    }

    fn close_window(&self) -> (u16, u16) {
        let old = self.0.fetch_and(0xffff_0000, Ordering::AcqRel);
        ((old >> 16) as u16, old as u16)
    }
}

/// Move one token to each task. Report only completed work or a verified
/// idle cycle. Duplicate beats cannot count for another task or window.
#[must_use]
pub struct Heartbeat<'a> {
    progress: &'a Progress,
    bit: u32,
}

impl Heartbeat<'_> {
    pub fn mask(&self) -> u16 {
        self.bit as u16
    }

    pub fn beat(&mut self) {
        self.progress.0.fetch_or(self.bit, Ordering::Release);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupervisionError {
    NoTasks,
    Missing(u16),
    Feed(Error),
}

/// Sole feeder. A failed window latches the failure until reset or explicit
/// shutdown. Requires a running OSLO scheduler for the software reset path.
#[must_use = "dropping a supervisor leaves the watchdog running without a feeder"]
pub struct Supervisor<'a, 'd> {
    watchdog: Wdt<'d>,
    progress: &'a Progress,
    failure: Option<SupervisionError>,
}

impl Supervisor<'_, '_> {
    /// Call once per application-defined window, well within the WDT timeout.
    /// The bitmap operation is lock-free. The actual OSLO feed may block and
    /// must run in a normal task with IRQ enabled.
    pub fn finish_window(&mut self) -> Result<(), SupervisionError> {
        if let Some(e) = self.failure {
            return Err(e);
        }
        let (required, seen) = self.progress.close_window();
        let missing = required & !seen;
        let result = if required == 0 {
            Err(SupervisionError::NoTasks)
        } else if missing != 0 {
            Err(SupervisionError::Missing(missing))
        } else {
            self.watchdog.feed().map_err(SupervisionError::Feed)
        };
        self.failure = result.err();
        result
    }

    /// Explicit shutdown, for controlled maintenance only.
    pub fn stop(self) -> Result<(), Error> {
        self.watchdog.stop()
    }
}
