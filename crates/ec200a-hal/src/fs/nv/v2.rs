//! Versioned A/B files. Synchronous, task context only. Rust uses no heap.
//! OSLO #445 can still allocate according to the on-disk length field.
use super::{Error, Fs, NvStore, Slot, TRAILER, crc32, ffi};

/// The two supported wire sizes, including one overlength probe byte.
/// Implemented only for arrays of length 512 and 1024.
pub trait Capacity {
    type Buffer: AsRef<[u8]> + AsMut<[u8]>;
    const ZERO: Self::Buffer;
    const PREFIX: &'static [u8; 5];
}
impl Capacity for [u8; 512] {
    type Buffer = [u8; 537];
    const ZERO: Self::Buffer = [0; 537];
    const PREFIX: &'static [u8; 5] = b"rv2s_";
}
impl Capacity for [u8; 1024] {
    type Buffer = [u8; 1049];
    const ZERO: Self::Buffer = [0; 1049];
    const PREFIX: &'static [u8; 5] = b"rv2k_";
}

/// Exclusively borrowed scratch. Prefer static const initialization outside
/// small task stacks. No record payload is copied into the return value.
pub struct NvWorkspace<const CAP: usize>
where
    [u8; CAP]: Capacity,
{
    body: <[u8; CAP] as Capacity>::Buffer,
    probe: <[u8; CAP] as Capacity>::Buffer,
}
impl<const CAP: usize> NvWorkspace<CAP>
where
    [u8; CAP]: Capacity,
{
    pub const fn new() -> Self {
        Self {
            body: <[u8; CAP]>::ZERO,
            probe: <[u8; CAP]>::ZERO,
        }
    }
    fn bytes(&self) -> &[u8] {
        &self.body.as_ref()[..CAP + 24]
    }
}
impl<const CAP: usize> Default for NvWorkspace<CAP>
where
    [u8; CAP]: Capacity,
{
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordV2<'a> {
    pub slot: Slot,
    pub sequence: u64,
    pub data: &'a [u8],
}
fn decode(slot: Slot, b: &[u8]) -> Result<RecordV2<'_>, Error> {
    let end = b.len() - 8;
    let len = usize::from(u16::from_le_bytes([b[6], b[7]]));
    let sequence = u64::from_le_bytes(b[8..16].try_into().unwrap());
    if &b[..6] != b"RAB2\x02\0"
        || len > end - 16
        || sequence == 0
        || b[16 + len..end].iter().any(|&v| v != 0)
        || &b[end + 4..] != TRAILER
        || b[end..end + 4] != crc32(&b[..end]).to_le_bytes()
    {
        return Err(Error::Corrupt);
    }
    Ok(RecordV2 {
        slot,
        sequence,
        data: &b[16..16 + len],
    })
}

/// Unique Fs lease. v1 and both v2 capacities use separate filenames.
pub struct NvStoreV2<'a, const CAP: usize>(NvStore<'a>)
where
    [u8; CAP]: Capacity;
impl Fs<'_> {
    /// Same key grammar as v1. A capacity change never migrates or deletes data.
    pub fn nv_v2<const CAP: usize>(&mut self, key: &str) -> Result<NvStoreV2<'_, CAP>, Error>
    where
        [u8; CAP]: Capacity,
    {
        let mut names = self.nv(key)?;
        names.a[..5].copy_from_slice(<[u8; CAP]>::PREFIX);
        names.b[..5].copy_from_slice(<[u8; CAP]>::PREFIX);
        Ok(NvStoreV2(names))
    }

    /// Dedicated 512-byte journal. Its filename prefix cannot be selected by a user key.
    pub fn panic_journal(&mut self) -> NvStoreV2<'_, 512> {
        let mut names = self.nv("panic").unwrap();
        names.a[..5].copy_from_slice(b"rflt_");
        names.b[..5].copy_from_slice(b"rflt_");
        NvStoreV2(names)
    }
}

impl<const CAP: usize> NvStoreV2<'_, CAP>
where
    [u8; CAP]: Capacity,
{
    // No byte count from #445. Require both the full trailer and an untouched
    // extra byte on two opposite fills, even if the extra file byte is 0xff.
    fn fetch(&self, slot: Slot, buf: &mut [u8], fill: u8) -> Result<bool, Error> {
        let path = self.0.path(slot);
        buf.fill(fill);
        // SAFETY: NUL terminated private slot name, full buffer live for synchronous #445.
        match unsafe { ffi::quectel_nv_fat_read_file(path, buf.as_mut_ptr(), buf.len() as u32) } {
            0 if buf[CAP + 24] == fill => Ok(true),
            2 if fill == 0 && unsafe { ffi::quectel_nv_fat_file_is_exist(path) } == 0 => Ok(false),
            0 | 4 | 7 | 8 => Err(Error::Corrupt),
            rc => Err(Error::Oslo(rc)),
        }
    }
    fn read(&self, slot: Slot, w: &mut NvWorkspace<CAP>) -> Result<Option<u64>, Error> {
        if !self.fetch(slot, w.body.as_mut(), 0)? {
            return Ok(None);
        }
        self.fetch(slot, w.probe.as_mut(), 0xff)?;
        if w.probe.as_ref()[..CAP + 24] != *w.bytes() {
            return Err(Error::Corrupt);
        }
        Ok(Some(decode(slot, w.bytes())?.sequence))
    }
    // Only keep A's sequence while examining B. Reload A if it wins. On
    // equal generations compare all bytes, never just the CRCs.
    fn scan(&self, w: &mut NvWorkspace<CAP>, writing: bool) -> Result<Option<Slot>, Error> {
        use Error::Corrupt;
        use Slot::{A, B};
        let a = self.read(A, w);
        let b = self.read(B, w);
        let expected = match (a, b) {
            (Ok(Some(x)), Ok(Some(y))) if x == y => {
                if !self.fetch(A, w.probe.as_mut(), 0)?
                    || w.probe.as_ref()[..CAP + 24] != *w.bytes()
                {
                    return Err(Error::Conflict);
                }
                return Ok(Some(B));
            }
            (Ok(Some(x)), Ok(Some(y))) if x > y => x,
            (Ok(_), Ok(Some(_))) => return Ok(Some(B)),
            (Err(e), Ok(Some(_))) if !writing || e == Corrupt => return Ok(Some(B)),
            (Ok(Some(x)), Err(e)) if !writing || e == Corrupt => x,
            (Ok(Some(x)), Ok(None)) => x,
            (Ok(None), Ok(None)) => return Ok(None),
            (Err(Corrupt), Ok(None)) | (Ok(None), Err(Corrupt)) if writing => return Ok(None),
            (Err(e), _) | (_, Err(e)) => return Err(e),
        };
        if self.read(A, w)? != Some(expected) {
            return Err(Error::Conflict);
        }
        Ok(Some(A))
    }
    pub fn load<'w>(&self, w: &'w mut NvWorkspace<CAP>) -> Result<Option<RecordV2<'w>>, Error> {
        self.scan(w, false)?
            .map(|s| decode(s, w.bytes()))
            .transpose()
    }
    /// Always advance the generation. Re-scan on any error, including readback failure.
    pub fn save<'w>(
        &mut self,
        w: &'w mut NvWorkspace<CAP>,
        data: &[u8],
    ) -> Result<RecordV2<'w>, Error> {
        self.store(w, data, false)
    }
    /// Like save, but accept an already verified latest copy without a write.
    /// Useful after a reset between verified NV commit and retained RAM acknowledgment.
    pub fn save_if_changed<'w>(
        &mut self,
        w: &'w mut NvWorkspace<CAP>,
        data: &[u8],
    ) -> Result<RecordV2<'w>, Error> {
        self.store(w, data, true)
    }
    fn store<'w>(
        &mut self,
        w: &'w mut NvWorkspace<CAP>,
        data: &[u8],
        dedup: bool,
    ) -> Result<RecordV2<'w>, Error> {
        if data.len() > CAP {
            return Err(Error::TooLong);
        }
        let (slot, seq) = if let Some(current) = self.scan(w, true)? {
            let r = decode(current, w.bytes())?;
            if dedup && r.data == data {
                return decode(current, w.bytes());
            }
            (
                current.other(),
                r.sequence.checked_add(1).ok_or(Error::Exhausted)?,
            )
        } else {
            (Slot::A, 1)
        };
        let end = CAP + 16;
        let b = &mut w.body.as_mut()[..end + 8];
        b.fill(0);
        b[..6].copy_from_slice(b"RAB2\x02\0");
        b[6..8].copy_from_slice(&(data.len() as u16).to_le_bytes());
        b[8..16].copy_from_slice(&seq.to_le_bytes());
        b[16..16 + data.len()].copy_from_slice(data);
        let crc = crc32(&b[..end]);
        b[end..end + 4].copy_from_slice(&crc.to_le_bytes());
        b[end + 4..].copy_from_slice(TRAILER);
        // SAFETY: inactive private slot, initialized fixed length input to synchronous #446.
        let rc = unsafe {
            ffi::quectel_nv_fat_write_file(self.0.path(slot), b.as_ptr(), b.len() as u32)
        };
        if rc != 0 {
            return Err(Error::Oslo(rc));
        }
        for fill in [0, 0xff] {
            if !self.fetch(slot, w.probe.as_mut(), fill)? || w.probe.as_ref()[..end + 8] != *b {
                return Err(Error::Verify);
            }
        }
        decode(slot, b)
    }
}
