//! BETA0905 USB network control via the internal AT channel. All operations
//! can block. Use a worker with IRQ enabled and no other locks. Constructing
//! the handle does not open a connection, configure a mode, or access NV.
//! Read-only queries require `net`. Only `cellular-control` exposes changes
//! to persistent USB mode or CID sharing and auto-dial settings.
//! See docs/abi/qpy_onchip_abi.md for the recovery prerequisites.
use super::{Error, at_transaction};
use core::{ffi::CStr, ptr};
use ec200a_sys::ffi;

/// Modes writable by the original QuecPython API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum WorkType {
    Ecm = 1,
    Rndis = 3,
}

/// Independent results of two consecutive queries. One AT error does not
/// suppress the other reading. The pair is not an atomic link-state sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub worktype: Result<u8, Error>,
    pub status: Result<bool, Error>,
}

/// A passive handle. Commands on separate handles share one transaction gate.
pub struct UsbNet;

impl UsbNet {
    /// Query the running mode and CID binding. These reads never change
    /// auto-dial or boot settings. Neither result proves USB connectivity.
    #[inline(always)]
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            worktype: self.get_worktype(),
            status: self.get_status(),
        }
    }

    /// Running mode, not necessarily the boot setting when usbauto is active.
    /// Preserve other reported digits (e.g. 2) without making them writable.
    pub fn get_worktype(&self) -> Result<u8, Error> {
        query(c"AT+QCFG=\"usbnet\"\r\n", 1)
    }

    /// **NV write.** Persist the requested mode. No reset here. Verify an independent
    /// recovery channel and save the original boot setting before changing it.
    #[cfg(feature = "cellular-control")]
    pub fn set_worktype(&mut self, mode: WorkType) -> Result<(), Error> {
        set(match mode {
            WorkType::Ecm => c"AT+QCFG=\"usbnet\",1\r\n",
            WorkType::Rndis => c"AT+QCFG=\"usbnet\",3\r\n",
        })
    }

    /// Request sharing CID 1. Can overwrite saved auto-dial settings.
    #[cfg(feature = "cellular-control")]
    pub fn open(&mut self) -> Result<(), Error> {
        set(c"AT+QNETDEVCTL=1,1,1\r\n")
    }

    /// Stop sharing CID 1. This can also clear saved auto-dial settings.
    #[cfg(feature = "cellular-control")]
    pub fn close(&mut self) -> Result<(), Error> {
        set(c"AT+QNETDEVCTL=0,1,1\r\n")
    }

    /// QNETDEVCTL? row 0, field 3 after attr,cid,urc. OSLO tests the bound
    /// CID/PDP state. A local RNDIS client can reach the module with status 0.
    pub fn get_status(&self) -> Result<bool, Error> {
        match query(c"AT+QNETDEVCTL?\r\n", 3)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::InvalidArg),
        }
    }
}

fn send(cmd: &CStr, reply: Option<&mut [u8; 64]>) -> Result<(), Error> {
    let (out, capacity) = match reply {
        Some(buf) => (buf.as_mut_ptr(), buf.len() as u32),
        None => (ptr::null_mut(), 0),
    };
    // SAFETY: private callers supply fixed NUL-terminated commands and
    // either a live synchronous output buffer or NULL/0, as in app.dec.
    let rc = unsafe { ffi::ql_atcmd_send_sync(cmd.as_ptr().cast(), out, capacity, ptr::null(), 5) };
    if rc == 0 { Ok(()) } else { Err(Error::Os(rc)) }
}

#[cfg(feature = "cellular-control")]
fn set(cmd: &CStr) -> Result<(), Error> {
    at_transaction(|| send(cmd, None))
}

fn query(cmd: &CStr, column: i32) -> Result<u8, Error> {
    at_transaction(|| {
        // Reject a full/truncated reply. #122 scans a C string and strips
        // spaces, quotes and CR from the requested comma-delimited field.
        let mut reply = [0u8; 64];
        send(cmd, Some(&mut reply))?;
        let end = reply
            .iter()
            .position(|b| *b == 0)
            .ok_or(Error::InvalidArg)?;
        if end == 0 || end >= reply.len() - 1 {
            return Err(Error::InvalidArg);
        }
        // #122 expects a line terminator. Without LF it can include the
        // source NUL in the length of the last column (0x06AB12D0).
        if !reply[..end].contains(&b'\n') {
            reply[end] = b'\n';
        }
        let mut field = [0u8; 30];
        // SAFETY: reply is terminated, both buffers live through #122 and
        // capacity includes space for its terminating NUL.
        let n = unsafe {
            ffi::ql_atcmd_get_para_value_str(
                reply.as_mut_ptr(),
                0,
                column,
                field.as_mut_ptr(),
                field.len() as i32,
            )
        };
        if n < 0 {
            return Err(Error::Os(n));
        }
        if n != 1 || field[1] != 0 || !field[0].is_ascii_digit() {
            return Err(Error::InvalidArg);
        }
        Ok(field[0] - b'0')
    })
}
