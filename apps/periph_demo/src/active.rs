//! Confirmed software watchdog test. No direct reset call.
use super::{Peripherals, Wdt, embassy, put_err, put_line};
use core::sync::atomic::{AtomicU8, Ordering};
use ec200a_hal::wdt::{Heartbeat, Progress, StartError, SupervisionError};
use embassy_time::Timer;

static PROGRESS: Progress = Progress::new();
static WINDOW: AtomicU8 = AtomicU8::new(0);

#[embassy_executor::task]
async fn peer_task(mut peer: Heartbeat<'static>) {
    let mut last = 0;
    loop {
        Timer::after_millis(50).await;
        let n = WINDOW.load(Ordering::Acquire);
        if n == 0 {
            return;
        }
        if n != last && n <= 2 {
            peer.beat();
            last = n;
        }
        // No more beats after window two. Keep the executor responsive.
    }
}

pub(super) async fn stall(p: &mut Peripherals) {
    let wdt = match Wdt::start(p.wdt.reborrow(), 10) {
        Ok(v) => v,
        Err(StartError::AlreadyAttempted) => return put_line(b"WDT", b"once per boot"),
        Err(StartError::InvalidTimeout) => return put_line(b"WDT", b"invalid timeout"),
        Err(StartError::Oslo(rc)) => return put_err(b"wdt init", rc),
    };
    let (Some(mut main), Some(peer)) = (PROGRESS.register(), PROGRESS.register()) else {
        drop(wdt);
        return put_line(b"WDT STALL", b"no slots");
    };
    let second = peer.mask();
    let Ok(task) = peer_task(peer) else {
        drop(wdt);
        return put_line(b"WDT STALL", b"spawn failed");
    };
    let mut supervisor = wdt.supervise(&PROGRESS);
    embassy::spawner().spawn(task);
    for n in 1..=3 {
        WINDOW.store(n, Ordering::Release);
        Timer::after_secs(1).await;
        main.beat();
        match supervisor.finish_window() {
            Ok(()) if n < 3 => put_line(
                b"WDT STALL",
                if n == 1 {
                    b"window 1 fed"
                } else {
                    b"window 2 fed"
                },
            ),
            Err(SupervisionError::Missing(mask)) if n == 3 && mask == second => {
                put_line(
                    b"WDT STALL",
                    b"window 3 missing=2; no feed; awaiting OSLO reset",
                );
                // No reset API, no second start, no other commands while armed.
                core::future::pending::<()>().await;
            }
            _ => {
                WINDOW.store(0, Ordering::Release);
                if let Err(e) = supervisor.stop() {
                    return put_err(b"WDT stop", e.code());
                }
                return put_line(b"WDT STALL", b"unexpected window; stop requested");
            }
        }
    }
}
