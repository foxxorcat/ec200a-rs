//! BETA0905 diagnostics and opt-in power control. Call in task context with IRQs enabled.
//! #140 (hardware version) returns success without writing any output. There
//! is intentionally no getter for it. No query resets the device or writes NV.

use ec200a_sys::ffi;

// Keep both directions of each ABI mapping in one table. Code 0 is OSLO's
// own unknown value. Preserve it and any future or negative code verbatim.
macro_rules! reasons {
    ($(#[$doc:meta])* $name:ident { $($code:literal => $variant:ident),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum $name {
            $($variant,)+
            Unknown(i32),
        }

        impl From<i32> for $name {
            fn from(code: i32) -> Self {
                match code {
                    $($code => Self::$variant,)+
                    other => Self::Unknown(other),
                }
            }
        }

        impl $name {
            /// Original signed OSLO code for telemetry or wire compatibility.
            pub const fn raw(self) -> i32 {
                match self {
                    $(Self::$variant => $code,)+
                    Self::Unknown(other) => other,
                }
            }
        }
    };
}

reasons! {
    /// Cause of this boot (#93). Code 5 alone cannot distinguish a watchdog from an exception.
    PowerOnReason {
        1 => PowerKey, 2 => Reset, 3 => Vbat, 4 => Rtc, 5 => WatchdogOrException, 6 => Vbus,
    }
}
reasons! {
    /// Cause of the previous shutdown (#94).
    PowerDownReason {
        1 => Normal, 2 => OverVoltage, 3 => UnderVoltage, 4 => OverTemperature,
        5 => Watchdog, 6 => LowVrtc,
    }
}

/// Query this boot's reason, preserving code zero as `Unknown(0)`.
pub fn power_on_reason() -> PowerOnReason {
    unsafe { ffi::ql_get_powerup_reason() }.into()
}

/// Query the previous shutdown, preserving code zero as `Unknown(0)`.
pub fn power_down_reason() -> PowerDownReason {
    unsafe { ffi::ql_get_powerdown_reason() }.into()
}

/// Estimated free bytes in OSLO's shared pool (#23). Zero may also mean
/// unavailable. This measures neither the largest contiguous block nor APP stack space.
pub fn heap_free() -> u32 {
    unsafe { ffi::ql_rtos_get_free_heap_size() }
}

/// Failed device text query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// OSLO rejected the request.
    Os(i32),
    /// Empty or unterminated result despite a successful return code.
    InvalidResponse,
}

/// Owned device text. No implicit Debug or Display to avoid leaking serial numbers.
pub struct DeviceText {
    bytes: [u8; 64],
    len: u8,
}

impl DeviceText {
    /// Content only. No NUL or stale bytes, no assumed encoding.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }

    fn read(get: unsafe extern "C" fn(*mut u8, u32) -> i32) -> Result<Self, Error> {
        let mut bytes = [0; 64];
        // SAFETY: #135..137 synchronously require cap > strlen and copy
        // only strlen bytes. Zero initialization supplies the terminator.
        let rc = unsafe { get(bytes.as_mut_ptr(), bytes.len() as u32) };
        if rc != 0 {
            return Err(Error::Os(rc));
        }
        let len = bytes
            .iter()
            .position(|&b| b == 0)
            .filter(|&n| n != 0)
            .ok_or(Error::InvalidResponse)?;
        Ok(Self {
            bytes,
            len: len as u8,
        })
    }
}

/// Modem firmware version (#135).
pub fn firmware_version() -> Result<DeviceText, Error> {
    DeviceText::read(ffi::ql_dev_get_firmware_version)
}

/// Module model (#136).
pub fn model() -> Result<DeviceText, Error> {
    DeviceText::read(ffi::ql_dev_get_model)
}

/// Sensitive module serial number (#137). Only request when needed and
/// redact before logging. This is not a silicon UID.
pub fn serial_number() -> Result<DeviceText, Error> {
    DeviceText::read(ffi::ql_dev_get_sn)
}

/// Explicit acknowledgement supplied by the application after stopping new
/// work, closing files, verifying any NV writes and draining shared links.
/// This is a declaration of intent, not proof of hardware state.
#[cfg(feature = "power-control")]
pub enum ShutdownReady {
    Drained,
}

/// Reset the entire module (#92), including USB/RNDIS and PDP. Only call
/// from the designated control task with IRQs enabled, after draining I/O.
/// Does not save APP state, close RNDIS or set a download marker. No retry.
#[cfg(feature = "power-control")]
#[inline(never)]
#[unsafe(export_name = "ec200a_sys_reboot")]
pub fn reboot(_: ShutdownReady) -> ! {
    unsafe { ffi::ql_power_reset() };
    park()
}

/// Power off the whole module (#91, normal mode 1). Requires a physical
/// power-on path. Task context, IRQs enabled. May disconnect radio and USB.
/// The application must first save NV, close files and quiesce RNDIS itself.
#[cfg(feature = "power-control")]
pub fn power_down(_: ShutdownReady) -> ! {
    unsafe { ffi::ql_power_down(1) };
    park()
}

#[cfg(feature = "power-control")]
fn park() -> ! {
    loop {
        let _ = crate::os::Task::sleep_ms(1000);
    }
}
