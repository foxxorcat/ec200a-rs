//! Low-power / autosleep helpers over OSLO's internal wakelock table.
//!
//! * [`autosleep_enable`] — the supported `ql_autosleep_enable_safty` master
//!   switch (writes the "safty" byte, then re-evaluates the wakelock table).
//! * [`SleepLock`] — RAII vote: creates a node, sets its block flag
//!   (`flags |= 1`), and on `Drop` clears the flag (`flags &= 0`) and deletes
//!   the node.
//! * [`usb_connected`] — `ql_usb_get_connect_state` (`0` detached / `1`
//!   attached / `-1` mutex failure).
//!
//! The vendor APP's `pm.create_wakelock` 32-slot table is a separate app-side
//! mechanism and is not reproduced here (`docs/eth_pm_abi.md` §6.2).

use core::ptr::null_mut;

use ec200a_sys::ffi;

pub use crate::periph::Error;

/// Enable (`true`) or disable (`false`) the OSLO autosleep master switch.
/// `0` = success, `1` = failure.
pub fn autosleep_enable(enable: bool) -> Result<(), Error> {
    Error::check(unsafe { ffi::ql_autosleep_enable_safty(enable as u32) })
}

/// A wakelock vote that blocks autosleep while it is held.
///
/// `SleepLock::acquire(key)` creates a node and sets its flags (`flags |= 1`);
/// dropping it clears the flags (`flags &= 0`) and deletes the node.  The
/// evaluator blocks sleep while any node has non-zero flags.
pub struct SleepLock {
    node: *mut u8,
}

impl SleepLock {
    /// Take a sleep-blocking vote tagged with `key`.
    pub fn acquire(key: u32) -> Result<Self, Error> {
        let mut node: *mut u8 = null_mut();
        Error::check(unsafe { ffi::ql_sleep_flags_create(&mut node, key) })?;
        if node.is_null() {
            return Err(Error(-1));
        }
        let rc = unsafe { ffi::ql_sleep_flags_set(node, 1, 0) };
        if rc != 0 {
            let _ = unsafe { ffi::ql_sleep_flags_group_delete(node) };
            return Err(Error(rc));
        }
        Ok(Self { node })
    }
}

impl Drop for SleepLock {
    fn drop(&mut self) {
        unsafe {
            // mode 2: `flags &= mask` — mask 0 clears the vote; then free.
            let _ = ffi::ql_sleep_flags_set(self.node, 0, 2);
            let _ = ffi::ql_sleep_flags_group_delete(self.node);
        }
    }
}

/// `true` while USB is attached (`ql_usb_get_connect_state() == 1`).
pub fn usb_connected() -> bool {
    unsafe { ffi::ql_usb_get_connect_state() == 1 }
}

/// Raw `ql_usb_get_connect_state()` value: `0` detached, `1` attached,
/// `-1` mutex failure.
pub fn usb_connect_state() -> i32 {
    unsafe { ffi::ql_usb_get_connect_state() }
}

/// Owned power-management service token.  Sleep locks are independent RAII
/// votes and can coexist with other PM operations.
pub struct Pm<'d> {
    token: crate::peripherals::Peri<'d, crate::peripherals::Pm>,
}

impl<'d> Pm<'d> {
    pub fn new(token: crate::peripherals::Peri<'d, crate::peripherals::Pm>) -> Self {
        Self { token }
    }

    pub fn release(self) -> crate::peripherals::Peri<'d, crate::peripherals::Pm> {
        self.token
    }

    pub fn autosleep_enable(&self, enable: bool) -> Result<(), Error> {
        autosleep_enable(enable)
    }

    pub fn sleep_lock(&self, key: u32) -> Result<SleepLock, Error> {
        SleepLock::acquire(key)
    }

    pub fn usb_connected(&self) -> bool {
        usb_connected()
    }

    pub fn usb_connect_state(&self) -> i32 {
        usb_connect_state()
    }

    /// Battery sample in millivolts, not a state-of-charge percentage.
    /// May wait for the converter. Call in task context with IRQ enabled.
    pub fn get_vbatt(&self) -> u32 {
        unsafe { ffi::ql_get_battery_vol() }
    }

    /// OSLO reason code for this boot (0 unknown, 1 key, 2 reset, 3 VBAT,
    /// 4 RTC, 5 watchdog/exception, 6 VBUS). Preserve unrecognized values.
    pub fn power_on_reason(&self) -> i32 {
        unsafe { ffi::ql_get_powerup_reason() }
    }

    /// Previous shutdown (0 unknown, 1 normal, 2 overvoltage, 3 undervoltage,
    /// 4 overtemperature, 5 watchdog, 6 low VRTC).
    pub fn power_down_reason(&self) -> i32 {
        unsafe { ffi::ql_get_powerdown_reason() }
    }
}
