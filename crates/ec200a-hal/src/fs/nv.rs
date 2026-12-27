//! Small, fixed-size A/B records on top of OSLO NV FAT. Task context only.
//! Each operation borrows the unique Fs token. The active file is never edited.
//! This protects against a torn slot, not loss of the underlying filesystem.
use super::Fs;
use ec200a_sys::ffi;

pub const CAPACITY: usize = 128;
const CRC: usize = 16 + CAPACITY;
const SIZE: usize = CRC + 8;
const MAGIC: &[u8; 4] = b"RAB1";
const TRAILER: &[u8; 4] = b"DONE";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    InvalidKey,
    TooLong,
    Oslo(i32),
    Corrupt,
    Conflict,
    Exhausted,
    Verify,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    A,
    B,
}
impl Slot {
    fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Record {
    slot: Slot,
    bytes: [u8; SIZE],
}
impl Record {
    pub fn slot(&self) -> Slot {
        self.slot
    }
    pub fn sequence(&self) -> u64 {
        u64::from_le_bytes(self.bytes[8..16].try_into().unwrap())
    }
    pub fn crc(&self) -> u32 {
        u32::from_le_bytes(self.bytes[CRC..CRC + 4].try_into().unwrap())
    }
    pub fn data(&self) -> &[u8] {
        &self.bytes[16..16 + usize::from(self.bytes[6])]
    }

    fn valid(&self) -> bool {
        let b = &self.bytes;
        &b[..4] == MAGIC
            && b[4..6] == [1, 0]
            && b[7] == 0
            && usize::from(b[6]) <= CAPACITY
            && self.sequence() != 0
            && b[16 + usize::from(b[6])..CRC].iter().all(|&x| x == 0)
            && &b[CRC + 4..] == TRAILER
            && self.crc() == crc32(&b[..CRC])
    }
}

// CRC-32/ISO-HDLC over version, length, sequence and all payload bytes including padding.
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

/// Constructed only through Fs::nv. The lease serializes scan, write and verification.
pub struct NvStore<'a> {
    _lease: core::marker::PhantomData<&'a mut ()>,
    a: [u8; 24],
    b: [u8; 24],
}
impl Fs<'_> {
    /// A key of 1..=16 lowercase ASCII letters, digits or underscores yields
    /// exactly `rust_<key>_a` and `rust_<key>_b`. No system names, extensions or paths.
    pub fn nv(&mut self, key: &str) -> Result<NvStore<'_>, Error> {
        if key.is_empty()
            || key.len() > 16
            || !key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return Err(Error::InvalidKey);
        }
        let mut a = [0; 24];
        a[..5].copy_from_slice(b"rust_");
        a[5..5 + key.len()].copy_from_slice(key.as_bytes());
        a[5 + key.len()..7 + key.len()].copy_from_slice(b"_a");
        let mut b = a;
        b[6 + key.len()] = b'b';
        Ok(NvStore {
            _lease: core::marker::PhantomData,
            a,
            b,
        })
    }
}

impl NvStore<'_> {
    fn path(&self, slot: Slot) -> *const u8 {
        match slot {
            Slot::A => self.a.as_ptr(),
            Slot::B => self.b.as_ptr(),
        }
    }

    fn read(&self, slot: Slot) -> Result<Option<Record>, Error> {
        let path = self.path(slot);
        let mut buf = [0u8; SIZE + 1];
        // #445 returns no byte count. Two different fill bytes disambiguate
        // BOTH short and long successful reads even on sentinel collisions.
        let mut record = Record {
            slot,
            bytes: [0; SIZE],
        };
        for fill in [0, 0xff] {
            buf.fill(fill);
            // SAFETY: private NUL-terminated name and full capacity throughout #445.
            let rc =
                unsafe { ffi::quectel_nv_fat_read_file(path, buf.as_mut_ptr(), buf.len() as u32) };
            match rc {
                0 => {}
                2 if fill == 0 && unsafe { ffi::quectel_nv_fat_file_is_exist(path) } == 0 => {
                    return Ok(None);
                }
                4 | 7 | 8 => return Err(Error::Corrupt),
                _ => return Err(Error::Oslo(rc)),
            }
            if buf[SIZE] != fill {
                return Err(Error::Corrupt);
            }
            if fill == 0 {
                record.bytes.copy_from_slice(&buf[..SIZE]);
            } else if buf[..SIZE] != record.bytes {
                return Err(Error::Corrupt);
            }
        }
        if record.valid() {
            Ok(Some(record))
        } else {
            Err(Error::Corrupt)
        }
    }

    // Readers can still use a good copy during transient failures. Writers
    // must know which slot they are replacing and refuse unknown I/O errors.
    fn scan(&self, writing: bool) -> Result<Option<Record>, Error> {
        use Error::Corrupt;
        match (self.read(Slot::A), self.read(Slot::B)) {
            (Ok(Some(a)), Ok(Some(b))) => {
                if a.sequence() == b.sequence() && a.bytes != b.bytes {
                    return Err(Error::Conflict);
                }
                Ok(Some(if a.sequence() >= b.sequence() { a } else { b }))
            }
            (Ok(Some(v)), Err(e)) | (Err(e), Ok(Some(v))) if !writing || e == Corrupt => {
                Ok(Some(v))
            }
            (Ok(None), Ok(v)) | (Ok(v), Ok(None)) => Ok(v),
            (Err(Corrupt), Ok(None)) | (Ok(None), Err(Corrupt)) if writing => Ok(None),
            (Err(e), _) | (_, Err(e)) => Err(e),
        }
    }
    /// Rescan both slots on each load, including the first load after reboot.
    pub fn load(&self) -> Result<Option<Record>, Error> {
        self.scan(false)
    }

    /// On any error rescan before deciding to retry. A failed verification can
    /// mean that the new record is durable but the readback failed.
    pub fn save(&mut self, data: &[u8]) -> Result<Record, Error> {
        if data.len() > CAPACITY {
            return Err(Error::TooLong);
        }
        let (slot, seq) = match self.scan(true)? {
            Some(r) => (
                r.slot.other(),
                r.sequence().checked_add(1).ok_or(Error::Exhausted)?,
            ),
            None => (Slot::A, 1),
        };
        let mut bytes = [0; SIZE];
        bytes[..4].copy_from_slice(MAGIC);
        bytes[4] = 1;
        bytes[6] = data.len() as u8;
        bytes[8..16].copy_from_slice(&seq.to_le_bytes());
        bytes[16..16 + data.len()].copy_from_slice(data);
        let crc = crc32(&bytes[..CRC]);
        bytes[CRC..CRC + 4].copy_from_slice(&crc.to_le_bytes());
        bytes[CRC + 4..].copy_from_slice(TRAILER);
        // SAFETY: private inactive name and fixed initialized body, synchronous copy.
        let rc =
            unsafe { ffi::quectel_nv_fat_write_file(self.path(slot), bytes.as_ptr(), SIZE as u32) };
        if rc != 0 {
            return Err(Error::Oslo(rc));
        }
        match self.read(slot)? {
            Some(r) if r.bytes == bytes => Ok(r),
            _ => Err(Error::Verify),
        }
    }

    /// Explicit maintenance only, e.g. if #446 skipped an identical body with
    /// a damaged OSLO header. Never remove a valid backup or the last copy.
    pub fn remove_corrupt_backup(&mut self) -> Result<(), Error> {
        let active = self.scan(true)?.ok_or(Error::Corrupt)?;
        let slot = active.slot.other();
        if self.read(slot) != Err(Error::Corrupt) {
            return Err(Error::Conflict);
        }
        let path = self.path(slot);
        // SAFETY: the name is scoped to the damaged inactive APP file.
        let rc = unsafe { ffi::quectel_nv_fat_delete_file(path) };
        if rc != 0 {
            return Err(Error::Oslo(rc));
        }
        if unsafe { ffi::quectel_nv_fat_file_is_exist(path) } != 0 || self.read(slot)?.is_some() {
            return Err(Error::Verify);
        }
        Ok(())
    }
}

#[path = "nv/v2.rs"]
mod v2;
pub use v2::{Capacity, NvStoreV2, NvWorkspace, RecordV2};
