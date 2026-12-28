//! One quiet window on independent VBAT. Stop networking before the test.
//! No USB polling or writes during measurement. Only a meter can verify current.
use super::Pm;

// Keep this summary for the next PM query after reconnecting the USB cable.
pub type Report = Result<u32, &'static str>;

pub fn measure(
    pm: &Pm<'_>,
    notice: impl FnOnce() -> bool,
    mut wait_ms: impl FnMut(u32) -> bool,
) -> Report {
    let base = pm.snapshot().map_err(|_| "unsupported firmware")?;
    if !base.pm_enable_sleep
        || base.autosleep
        || base.sleep_lock_count != 0
        || !base.usb_busy
        || base.blockers & 0x48 != 0x48
        || pm.usb_connect_state() != 1
    {
        return Err("need USB, autosleep=0, QSCLK blocked, zero votes");
    }
    let vote = pm
        .sleep_lock(u32::from_le_bytes(*b"D2EV"))
        .map_err(|_| "lock failed")?;
    let locked = || {
        pm.snapshot()
            .is_ok_and(|s| s.sleep_lock_count == 1 && s.blockers & 8 != 0 && !s.autosleep)
    };
    if !locked() || !notice() || !wait_ms(10_000) || pm.usb_connect_state() != 0 || !locked() {
        vote.release().map_err(|_| "release failed")?;
        return Err("cancelled: check votes and unplug USB within 10 s");
    }
    // #96 can update the policy even when it reports failure. Always restore
    // it after the attempt. Never delete a lock owned by another task.
    let enabled = pm.autosleep_enable(true).is_ok()
        && pm
            .snapshot()
            .is_ok_and(|s| s.autosleep && s.sleep_lock_count == 1 && !s.usb_busy)
        && pm.usb_connect_state() == 0;
    if !enabled {
        let restored = pm.autosleep_enable(false);
        vote.release().map_err(|_| "release failed")?;
        restored.map_err(|_| "restore failed")?;
        return Err("enable failed or USB busy");
    }
    let released = vote.release();
    let window = released.is_ok()
        && pm.snapshot().is_ok_and(|s| {
            s.autosleep && s.sleep_lock_count == 0 && !s.usb_busy && s.blockers & 8 == 0
        })
        && wait_ms(60_000);
    pm.autosleep_enable(false).map_err(|_| "restore failed")?;
    released.map_err(|_| "release failed")?;
    let end = pm.snapshot().map_err(|_| "restore unverified")?;
    if end.autosleep || end.sleep_lock_count != 0 || end.blockers & 8 == 0 {
        return Err("unexpected final policy");
    }
    if !window {
        return Err("quiet window interrupted");
    }
    Ok(end.d2_returns.wrapping_sub(base.d2_returns))
}
