//! Blocking SMS operations for the current CPMS storage. Use a worker task.
//! Arrival notifications are delivered by super::events, never read or deleted here.
use super::{Error, at_transaction};
use ec200a_sys::ffi;
mod pdu;
pub use pdu::{DecodeError, Pdu};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Encoding {
    Gsm7 = 0,
    Ucs2 = 1,
}

impl Encoding {
    /// Choose the firmware's printable ASCII subset or UCS2. `send_text`
    /// still validates controls, scalar range and single-segment limits.
    pub fn for_text(text: &str) -> Self {
        if text.is_ascii() && !text.as_bytes().contains(&96) {
            Self::Gsm7
        } else {
            Self::Ucs2
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Store {
    /// OSLO returns 1 for ME, 3 for SM. Do not equate capacity with the last index.
    pub storage: u8,
    pub used: u32,
    pub capacity: u32,
}
impl Store {
    /// The two CPMS values verified on BETA0905. Preserve unknown codes in
    /// `storage`. An MT arrival notification does not imply CPMS supports MT.
    pub fn name(self) -> Option<&'static str> {
        match self.storage {
            1 => Some("ME"),
            3 => Some("SM"),
            _ => None,
        }
    }
}

impl From<[u32; 3]> for Store {
    fn from(v: [u32; 3]) -> Self {
        Self {
            storage: v[0] as u8,
            used: v[1],
            capacity: v[2],
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Usage {
    pub read: Store,
    pub write: Store,
    pub receive: Store,
}

fn ok(rc: i32) -> Result<(), Error> {
    if rc == 0 { Ok(()) } else { Err(Error::Os(rc)) }
}

/// Raw #235. Only zero indicates local SMS readiness.
pub fn status() -> i32 {
    unsafe { ffi::ql_sms_get_msg_status() }
}
pub fn is_ready() -> bool {
    status() == 0
}

/// #220 writes strlen+2 bytes and can prepend a plus sign.
pub fn center_address(out: &mut [u8; 258]) -> Result<&str, Error> {
    out.fill(0);
    at_transaction(|| ok(unsafe { ffi::ql_get_sms_center_address(out) }))?;
    let n = out.iter().position(|&b| b == 0).ok_or(Error::InvalidArg)?;
    let address = core::str::from_utf8(&out[..n]).map_err(|_| Error::InvalidArg)?;
    if !valid_number(address) {
        return Err(Error::InvalidArg);
    }
    Ok(address)
}

pub fn usage() -> Result<Usage, Error> {
    let (mut rd, mut wr, mut rx) = ([0; 3], [0; 3], [0; 3]);
    // SAFETY: #234 needs three distinct word-aligned, 12-byte outputs.
    at_transaction(|| {
        ok(unsafe { ffi::ql_get_sms_save_location_and_nums(&mut rd, &mut wr, &mut rx) })
    })?;
    Ok(Usage {
        read: rd.into(),
        write: wr.into(),
        receive: rx.into(),
    })
}

// #225 leaves CMGF at zero. Enter PDU mode before #218 so its restore
// branch cannot mask a send failure. Keep the entire sequence serialized.
fn pdu_transaction(send: bool, op: impl FnOnce() -> i32) -> Result<(), Error> {
    at_transaction(|| {
        let mut original = u32::MAX;
        ok(unsafe { ffi::ql_get_sms_msg_mode(&mut original) })?;
        if original > 1 {
            return Err(Error::InvalidArg);
        }
        let result = if send && original == 1 {
            ok(unsafe { ffi::ql_set_sms_msg_mode(0) }).and_then(|_| ok(op()))
        } else {
            ok(op())
        };
        if original == 1 {
            // Even on error, restore once. A failed restore after submission
            // also leaves delivery unknown; callers must never retry blindly.
            let restore = ok(unsafe { ffi::ql_set_sms_msg_mode(original) });
            result.and(restore)
        } else {
            result
        }
    })
}

/// Read in the current CPMS read store. May mark a message read. The caller
/// must match the storage and index convention to the actual SIM/ME record.
// Keep the 513-byte OSLO buffer out of the caller's decoding/formatting frame.
#[inline(never)]
pub fn read(index: u16) -> Result<Pdu, Error> {
    if index == u16::MAX {
        return Err(Error::InvalidArg);
    }
    let mut hex = [0; 513];
    // SAFETY: #225 uses a 512 B scratch string and copies without the NUL.
    pdu_transaction(false, || unsafe {
        ffi::ql_search_sms_pdu_message(index.into(), &mut hex)
    })?;
    let n = hex.iter().position(|&b| b == 0).ok_or(Error::InvalidArg)?;
    Pdu::from_hex(&hex[..n]).map_err(|_| Error::InvalidArg)
}

fn valid_number(number: &str) -> bool {
    let digits = number.strip_prefix('+').unwrap_or(number);
    !digits.is_empty() && number.len() <= 20 && digits.bytes().all(|b| b.is_ascii_digit())
}

/// One text segment. #218 accepts a byte string for GSM and UTF-8 for UCS2.
/// Keep GSM to printable ASCII mapped by the firmware, including extensions.
/// A successful submission is not a delivery receipt. May incur charges.
pub fn send_text(number: &str, text: &str, encoding: Encoding) -> Result<(), Error> {
    if !valid_number(number)
        || text.is_empty()
        || text.len() > 210
        || text
            .chars()
            .any(|c| c.is_control() || u32::from(c) > 0xffff)
    {
        return Err(Error::InvalidArg);
    }
    match encoding {
        Encoding::Gsm7 => {
            let mut septets = 0;
            for b in text.bytes() {
                if !b.is_ascii() || b == 96 {
                    return Err(Error::InvalidArg);
                }
                septets += if b"^{}\\[~]|".contains(&b) { 2 } else { 1 };
            }
            if septets > 160 {
                return Err(Error::InvalidArg);
            }
        }
        Encoding::Ucs2 if text.chars().count() > 70 => return Err(Error::InvalidArg),
        Encoding::Ucs2 => {}
    }
    let mut dest = [0; 21];
    dest[..number.len()].copy_from_slice(number.as_bytes());
    let mut body = [0; 211];
    body[..text.len()].copy_from_slice(text.as_bytes());
    // SAFETY: both C strings live through the synchronous #218 call.
    pdu_transaction(true, || unsafe {
        ffi::ql_sms_send_pdu_msg(dest.as_ptr(), body.as_ptr(), encoding as u32)
    })
}

/// Explicit single deletion only. Verify the current store and message first.
pub fn delete(index: u16) -> Result<(), Error> {
    if index == u16::MAX {
        return Err(Error::InvalidArg);
    }
    at_transaction(|| ok(unsafe { ffi::ql_sms_delete_msg(index.into()) }))
}
