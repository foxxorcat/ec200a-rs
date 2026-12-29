//! Optional Rust panic summary in the existing 420-byte CRSH record.
//! No new retained address. The text prefix is printable, the final 28 bytes
//! carry the PAN1 header, source coordinates, acknowledgment and CRC-32.
//! Generation is monotonic within a valid retained history only. Power loss,
//! explicit clearing or a broken outer checksum can start a new history.
#[cfg(test)]
use super::critical_section;
use super::{ACTIVE, CrashRecord, RECORD, begin_record, finish_record, valid};
use core::{
    panic::Location,
    sync::atomic::{AtomicBool, Ordering},
};

const HEADER: usize = 228;
const ACK: usize = 248;
const CRC: usize = 252;
const VERSION: &[u8; 6] = b"PAN1\x01\x00";
static RECORD_BUSY: AtomicBool = AtomicBool::new(false);
static COPYING: AtomicBool = AtomicBool::new(false);

pub(super) struct Lease(&'static AtomicBool);
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
fn claim(flag: &'static AtomicBool) -> Option<Lease> {
    flag.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .ok()
        .map(|_| Lease(flag))
}
pub(super) fn access() -> Option<Lease> {
    claim(&RECORD_BUSY)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
fn pending(r: &CrashRecord) -> bool {
    let b = &r.text;
    valid(r)
        && r.generation != 0
        && r.text_len as usize <= HEADER
        && b.starts_with(b"PANIC ")
        && r.text_len >= 6
        && &b[HEADER..234] == VERSION
        && b[234..236] == (r.text_len as u16).to_le_bytes()
        && b[236..240] == r.generation.to_le_bytes()
        && b[ACK..CRC] == [0; 4]
        && b[CRC..] == crc32(&b[..CRC]).to_le_bytes()
}
// All mutating legacy hooks participate. In particular a BKPT-induced
// exception must never erase the initiating pending Rust panic.
pub(super) fn writer() -> Option<Lease> {
    let lease = access()?;
    // SAFETY: single retained slot, protected by this lease.
    let old = unsafe { &*RECORD };
    if pending(old) || (old.generation == u32::MAX && valid(old)) {
        return None;
    }
    Some(lease)
}
fn seal(r: &mut CrashRecord) {
    let crc = crc32(&r.text[..CRC]);
    r.text[CRC..].copy_from_slice(&crc.to_le_bytes());
    finish_record(r);
}

/// First fault only. No formatting, logging, allocation, OS calls or waiting.
#[inline(never)]
pub(crate) fn capture(location: Option<&Location<'_>>) {
    critical_section::with(|_| {
        let Some(_lease) = writer() else { return };
        // SAFETY: writer excludes all record users, including fatal hooks.
        let r = unsafe {
            ACTIVE = false;
            begin_record()
        };
        let (file, line, column) =
            location.map_or(("?", 0, 0), |l| (l.file(), l.line(), l.column()));
        r.append(b"PANIC ");
        // Bound both the work and the source path disclosure. No panic arguments.
        let mut start = file.len();
        while start > 0 && file.len() - start < 128 {
            let b = file.as_bytes()[start - 1];
            if matches!(b, b'/' | b'\\') {
                break;
            }
            start -= 1;
        }
        for &b in &file.as_bytes()[start..] {
            r.push(if b.is_ascii_graphic() { b } else { b'?' });
        }
        // Avoid __aeabi_uidiv's computed branch in the IRQ-masked path.
        for value in [line, column] {
            r.append(b":0x");
            for i in (0..8).rev() {
                r.push(b"0123456789abcdef"[((value >> (4 * i)) & 15) as usize]);
            }
        }
        if let Some(tag) = option_env!("EC200A_BUILD_ID") {
            r.append(b" @");
            for b in tag.bytes().take(40) {
                r.push(if b.is_ascii_graphic() { b } else { b'?' });
            }
        }
        r.text[HEADER..234].copy_from_slice(VERSION);
        r.text[234..236].copy_from_slice(&(r.text_len as u16).to_le_bytes());
        r.text[236..240].copy_from_slice(&r.generation.to_le_bytes());
        r.text[240..244].copy_from_slice(&line.to_le_bytes());
        r.text[244..ACK].copy_from_slice(&column.to_le_bytes());
        seal(r);
    });
}

/// Only validated pending summaries are exposed. A failed transfer leaves the
/// first fault intact, including across another retained reset.
#[derive(Debug, PartialEq, Eq)]
pub enum PersistError<E> {
    Busy,
    Storage(E),
    Verify,
    Changed,
}

/// Read the validated pending bit without copying the summary, writing NV or
/// acknowledging the generation. `None` means another user holds the RAM slot.
pub fn has_pending() -> Option<bool> {
    critical_section::with(|_| {
        let _lease = access()?;
        // SAFETY: the lease excludes other users throughout validation.
        Some(pending(unsafe { &*RECORD }))
    })
}

/// Task context, IRQ enabled. Return the fully verified journal readback from
/// `save`. No retained-RAM lease or interrupt mask spans this callback.
/// E.g. `persist_pending(|b| journal.save_if_changed(work, b).map(|r| r.data))`.
/// Returns the acknowledged generation, or None if no valid pending record.
pub fn persist_pending<'w, E>(
    save: impl FnOnce(&[u8; 256]) -> Result<&'w [u8], E>,
) -> Result<Option<u32>, PersistError<E>> {
    let _transfer = claim(&COPYING).ok_or(PersistError::Busy)?;
    let snapshot = critical_section::with(|_| {
        let _lease = access().ok_or(PersistError::Busy)?;
        // SAFETY: access excludes both fault capture and other readers.
        let r = unsafe { &*RECORD };
        Ok(pending(r).then_some(r.text))
    })?;
    let Some(bytes) = snapshot else {
        return Ok(None);
    };
    let verified = save(&bytes).map_err(PersistError::Storage)?;
    if verified != bytes {
        return Err(PersistError::Verify);
    }
    critical_section::with(|_| {
        let _lease = access().ok_or(PersistError::Busy)?;
        // SAFETY: sole owner, same valid bytes including generation and CRC.
        let r = unsafe { &mut *RECORD };
        if !pending(r) || r.text != bytes {
            return Err(PersistError::Changed);
        }
        r.text[ACK] = 1;
        seal(r);
        Ok(Some(r.generation))
    })
}
