//! BETA0905 sleep policy. All mutations, including destructor cleanup, require
//! a regular task with IRQ enabled. Policy changes share one task mutex,
//! held only for a complete policy change, never for the life of a vote.
//! Outside OSLO callers do not participate. Acquire before starting I/O.

pub use crate::periph::Error;
use crate::periph::ServiceMutex;
use core::ptr::null_mut;
use ec200a_sys::{addr::pm as abi, ffi};

// Separate guard type from the lwIP mutex. Sharing MutexGuard<()> also
// changes its LTO placement in network-only images with no PM mutations.
#[derive(Default)]
struct Policy;
static POLICY: ServiceMutex<Policy> = ServiceMutex::new();

/// Change the master switch. Disable sleep before taking the first vote
/// if the create-to-set gap matters. Success is not proof of entering D2.
pub fn autosleep_enable(enable: bool) -> Result<(), Error> {
    let _policy = POLICY.lock()?;
    Error::check(unsafe { ffi::ql_autosleep_enable_safty(enable as u32) })
}

/// One non-transferable OSLO vote. Drop releases it, or use
/// [`release`](Self::release) to check cleanup. OSLO allocates the vote.
#[must_use = "keep the guard for the entire operation that requires wakefulness"]
pub struct SleepLockGuard {
    node: *mut u8,
}

/// Compatibility name for [`SleepLockGuard`].
pub type SleepLock = SleepLockGuard;

impl SleepLockGuard {
    pub fn acquire(key: u32) -> Result<Self, Error> {
        let _policy = POLICY.lock()?;
        let mut node = null_mut();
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

    /// Attempt both clear and delete, returning the first error. Even a failed
    /// delete may have freed the node, so Drop must never retry it.
    pub fn release(mut self) -> Result<(), Error> {
        self.clear()
    }

    fn clear(&mut self) -> Result<(), Error> {
        if self.node.is_null() {
            return Ok(());
        }
        let _policy = POLICY.lock()?;
        let node = core::mem::take(&mut self.node);
        let clear = unsafe { ffi::ql_sleep_flags_set(node, 0, 2) };
        let delete = unsafe { ffi::ql_sleep_flags_group_delete(node) };
        Error::check(clear).and(Error::check(delete))
    }
}

impl Drop for SleepLockGuard {
    fn drop(&mut self) {
        let _ = self.clear();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotError {
    Unsupported,
}

/// Sequential volatile observations. The OS may update them between loads.
/// Neither a blocker mask of zero nor a sleep grant proves D2 residency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PmSnapshot {
    pub pm_enable_sleep: bool,
    pub autosleep: bool,
    /// Number of nodes, not a count of nonzero flags. Never chase ring pointers.
    pub sleep_lock_count: u32,
    pub usb_busy: bool,
    /// Bits 0..6 set when blocking. Bit 1 includes USB and EMAC as well.
    pub blockers: u8,
    pub system_sleep: bool,
    pub shallow_returns: u32,
    pub d2_returns: u32,
}

impl PmSnapshot {
    /// Names in bit order, matching the OSLO condition table.
    pub const BLOCKER_NAMES: [&'static str; 7] = [
        "PM_ENABLE",
        "WIFI_SD_UART",
        "DTR",
        "QSCLK",
        "UART_RX",
        "UART_TX",
        "USB_BUSY",
    ];
}

#[derive(Clone, Copy)]
pub(crate) enum Width {
    Byte,
    Half,
    Word,
}

#[inline(never)]
fn check_firmware(read: &impl Fn(usize, Width) -> u32) -> Result<(), SnapshotError> {
    for (address, expected) in abi::PROBES.iter().copied() {
        if read(address, Width::Word) != expected {
            return Err(SnapshotError::Unsupported);
        }
    }
    Ok(())
}

#[inline(never)]
pub(crate) fn read_snapshot(
    read: impl Fn(usize, Width) -> u32,
) -> Result<PmSnapshot, SnapshotError> {
    check_firmware(&read)?;
    Ok(PmSnapshot {
        pm_enable_sleep: read(abi::ENABLE, Width::Word) != 0,
        autosleep: read(abi::AUTOSLEEP, Width::Byte) != 0,
        sleep_lock_count: read(abi::NODES, Width::Word),
        usb_busy: read(abi::USB_BUSY, Width::Word) != 0,
        blockers: (read(abi::BLOCKERS, Width::Half) & 0x7f) as u8,
        system_sleep: read(abi::SYSTEM_SLEEP, Width::Byte) != 0,
        shallow_returns: read(abi::SHALLOW, Width::Word),
        d2_returns: read(abi::D2, Width::Word),
    })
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

    /// Read only the fixed BETA0905 scalars after an exact code/literal match.
    /// No lock creation, policy reevaluation or OS calls.
    pub fn snapshot(&self) -> Result<PmSnapshot, SnapshotError> {
        // SAFETY: boot establishes the firmware mapping. read_snapshot uses
        // only aligned constants, validating code before any PM data access.
        read_snapshot(|address, width| unsafe {
            match width {
                Width::Byte => (address as *const u8).read_volatile().into(),
                Width::Half => (address as *const u16).read_volatile().into(),
                Width::Word => (address as *const u32).read_volatile(),
            }
        })
    }

    pub fn sleep_lock(&self, key: u32) -> Result<SleepLockGuard, Error> {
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
        crate::sys::power_on_reason().raw()
    }

    /// Previous shutdown (0 unknown, 1 normal, 2 overvoltage, 3 undervoltage,
    /// 4 overtemperature, 5 watchdog, 6 low VRTC).
    pub fn power_down_reason(&self) -> i32 {
        crate::sys::power_down_reason().raw()
    }

    /// Read the cached PowerKey state once. Short presses may be missed.
    /// Keeps OSLO's default long-press action and callback slot untouched.
    /// A firmware mismatch or unknown state returns [`SnapshotError::Unsupported`].
    pub fn power_key_pressed(&self) -> Result<bool, SnapshotError> {
        // SAFETY: the boot handoff establishes the BETA0905 code mapping.
        // The probe list contains only aligned, readable instruction/literal words.
        read_power_key(|addr| unsafe { (addr as *const u32).read_volatile() })
    }
}

pub(crate) fn read_power_key(read: impl Fn(usize) -> u32) -> Result<bool, SnapshotError> {
    for (address, expected) in ec200a_sys::addr::PWRKEY_PROBES {
        if read(address) != expected {
            return Err(SnapshotError::Unsupported);
        }
    }
    // SAFETY: the verified #98 takes no arguments and returns a byte in r0.
    match unsafe { ffi::ql_get_pwrkey_status() } {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(SnapshotError::Unsupported),
    }
}

/// Module power-up or reset cause reported by BETA0905, not a D2 wake source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BootReason {
    PowerKey,
    Reset,
    Vbat,
    Rtc,
    /// OSLO returns one code for both causes.
    WatchdogOrException,
    Vbus,
    /// Zero or an unrecognized code. Preserves all 32 bits of the OSLO result.
    Unknown(u32),
}

impl From<crate::sys::PowerOnReason> for BootReason {
    fn from(reason: crate::sys::PowerOnReason) -> Self {
        use crate::sys::PowerOnReason as On;
        match reason {
            On::PowerKey => Self::PowerKey,
            On::Reset => Self::Reset,
            On::Vbat => Self::Vbat,
            On::Rtc => Self::Rtc,
            On::WatchdogOrException => Self::WatchdogOrException,
            On::Vbus => Self::Vbus,
            On::Unknown(raw) => Self::Unknown(raw as u32),
        }
    }
}

/// Read this boot's reason once through [OSLO #93](crate::sys::power_on_reason).
/// This reads cached boot flags without locking, masking IRQs or clearing flags.
/// It does not report wakeups from D2 or the previous shutdown cause.
/// A firmware mismatch returns [`SnapshotError::Unsupported`] before calling OSLO.
pub fn boot_reason() -> Result<BootReason, SnapshotError> {
    read_boot_reason(
        // SAFETY: boot establishes the code mapping. The probe list uses only
        // fixed, aligned instruction words, literals and the resolver slot.
        |address| unsafe { (address as *const u32).read_volatile() },
        crate::sys::power_on_reason,
    )
}

pub(crate) fn read_boot_reason(
    read: impl Fn(usize) -> u32,
    query: impl FnOnce() -> crate::sys::PowerOnReason,
) -> Result<BootReason, SnapshotError> {
    for &(address, expected) in &ec200a_sys::addr::BOOT_REASON_PROBES {
        if read(address) != expected {
            return Err(SnapshotError::Unsupported);
        }
    }
    Ok(query().into())
}
