//! Coarse blocking delays for task-context drivers. No timer allocation.
use crate::os::{self, Task};

/// ThreadX sleep, rounded **up** to 5 ms ticks with one extra tick for phase.
/// Use only from a running task with interrupts enabled. Positive delays can
/// take at least 5 ms even for a nanosecond request. Unsuitable for bit banging.
/// The infallible trait panics on an OS error. Use [`Self::try_delay_ms`] if
/// the calling context is uncertain.
#[derive(Default)]
pub struct Delay;

const TICK_MS: u32 = 5;

impl Delay {
    pub fn try_delay_ms(&mut self, ms: u32) -> Result<(), os::Error> {
        if ms == 0 {
            return Ok(());
        }
        // Bound each OS argument below the forever sentinel, even for u32::MAX ms.
        let goal = ms.div_ceil(TICK_MS) + 1;
        let mut ticks = goal;
        let start = os::systicks();
        while ticks != 0 {
            Task::sleep_ms(ticks.min(u32::MAX / TICK_MS - 1) * TICK_MS)?;
            ticks = goal.saturating_sub(os::systicks().wrapping_sub(start));
        }
        Ok(())
    }
}

impl embedded_hal::delay::DelayNs for Delay {
    fn delay_ns(&mut self, ns: u32) {
        self.delay_ms(ns.div_ceil(1_000_000));
    }
    fn delay_us(&mut self, us: u32) {
        self.delay_ms(us.div_ceil(1_000));
    }
    fn delay_ms(&mut self, ms: u32) {
        self.try_delay_ms(ms)
            .expect("Delay requires a running OSLO task");
    }
}

/// Cooperative delay for asynchronous transactions. Round positive requests
/// up to whole 5 ms ticks, allowing one additional tick for phase.
#[cfg(feature = "embassy")]
impl embedded_hal_async::delay::DelayNs for Delay {
    async fn delay_ns(&mut self, ns: u32) {
        if ns != 0 {
            let ticks = ns.div_ceil(5_000_000) + 1;
            embassy_time::Timer::after_millis(u64::from(ticks) * 5).await;
        }
    }
}
