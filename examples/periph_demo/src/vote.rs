// USB-backed one-vote test, also run with a fault-injected PM service on host.
use super::{Pm, PmSnapshot, print_pm, put_err, put_line};

fn matches_vote(s: PmSnapshot, enabled: bool, locked: bool) -> bool {
    s.usb_busy
        && s.blockers & (1 << 6) != 0
        && s.autosleep == enabled
        && s.sleep_lock_count == u32::from(locked)
        && (s.blockers & (1 << 3) != 0) == (!enabled || locked)
}

// Collect the complete sequence before logging. In particular, never wait on
// Port3 with autosleep enabled and the last vote released.
#[inline(never)]
pub(super) fn vote(pm: &Pm<'_>) {
    let Ok(base) = pm.snapshot() else {
        return put_line(b"PM VOTE", b"Unsupported (BETA0905 fingerprint)");
    };
    if !matches_vote(base, false, false) || !pm.usb_connected() {
        print_pm(base);
        return put_line(
            b"PM VOTE",
            b"refused: require USB_BUSY, QSCLK, autosleep=0 nodes=0",
        );
    }
    let lock = match pm.sleep_lock(u32::from_le_bytes(*b"DEMO")) {
        Ok(lock) => lock,
        Err(e) => return put_err(b"PM VOTE acquire", e.code()),
    };
    let locked = pm.snapshot();
    if !locked.is_ok_and(|s| matches_vote(s, false, true)) || !pm.usb_connected() {
        let release = lock.release();
        if let Err(e) = release {
            put_err(b"PM VOTE release", e.code());
        }
        return put_line(b"PM VOTE", b"refused: lost USB or unexpected vote");
    }
    // #96 can change the permission bit before returning an error. Always
    // restore false, even on failure. Keep the vote until then if USB is lost.
    let enable = pm.autosleep_enable(true);
    let enabled = pm.snapshot();
    let can_release =
        enable.is_ok() && enabled.is_ok_and(|s| matches_vote(s, true, true)) && pm.usb_connected();
    let (release, released, disable) = if can_release {
        let release = lock.release();
        let released = pm.snapshot();
        (release, Some(released), pm.autosleep_enable(false))
    } else {
        let disable = pm.autosleep_enable(false);
        (lock.release(), None, disable)
    };
    let restored = pm.snapshot();
    for (stage, sample) in [
        (b"baseline" as &[u8], Some(Ok(base))),
        (b"locked", Some(locked)),
        (b"enabled", Some(enabled)),
        (b"released", released),
        (b"restored", Some(restored)),
    ] {
        if let Some(Ok(s)) = sample {
            put_line(b"PM VOTE", stage);
            print_pm(s);
        }
    }
    if let Err(e) = disable {
        return put_err(b"PM VOTE restore", e.code());
    }
    if let Err(e) = enable {
        return put_err(b"PM VOTE enable", e.code());
    }
    if let Err(e) = release {
        return put_err(b"PM VOTE release", e.code());
    }
    if released.is_some_and(|r| r.is_ok_and(|s| matches_vote(s, true, false)))
        && restored.is_ok_and(|s| matches_vote(s, false, false))
        && pm.usb_connected()
    {
        put_line(b"PM VOTE", b"PASS");
    } else {
        put_line(b"PM VOTE", b"FAIL: check USB, nodes and QSCLK");
    }
}
