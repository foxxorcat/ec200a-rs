//! Active modem snapshots, independent of the PDP profile. Layout evidence
//! in docs/abi/qpy_onchip_abi.md §4. No string field can escape its own slot.
use super::{Error, Modem};
use crate::net::at_transaction;
use ec200a_sys::ffi;

fn prefix(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len())]
}

/// The network can supply non-UTF8 operator names and leading zeros in PLMN.
#[repr(transparent)]
pub struct OperatorName([u8; 74]);

impl OperatorName {
    /// Prefer the long name. The short name can also be empty or non-UTF8.
    pub fn name(&self) -> &[u8] {
        match self.long_name() {
            [] => self.short_name(),
            long => long,
        }
    }

    pub fn long_name(&self) -> &[u8] {
        prefix(&self.0[..33])
    }
    pub fn short_name(&self) -> &[u8] {
        prefix(&self.0[33..66])
    }
    pub fn mcc(&self) -> &[u8] {
        prefix(&self.0[66..70])
    }
    pub fn mnc(&self) -> &[u8] {
        prefix(&self.0[70..])
    }
}

/// OSLO's raw time snapshot. Neither the displayed zone nor the integer
/// alone establishes UTC. Reading the cache does not set the calendar.
#[repr(C)]
#[derive(Default)]
pub struct NitzTime {
    text: [u8; 32],
    pub raw_time: u32,
    pub leap: u8,
    reserved: [u8; 3],
}

impl NitzTime {
    pub fn text(&self) -> &[u8] {
        prefix(&self.text)
    }

    /// Distinguish an empty cache from an invalid UTF-8 or control-bearing
    /// response. This checks text only, not the date, zone or freshness.
    pub fn checked_text(&self) -> Result<Option<&str>, Error> {
        match core::str::from_utf8(self.text()) {
            Ok("") => Ok(None),
            Ok(s) if !s.chars().any(char::is_control) => Ok(Some(s)),
            _ => Err(Error::InvalidArg),
        }
    }
}

/// Values from QCELL, including sentinels. Flag 0 denotes the serving cell.
/// The eighth word is the only signal measurement. No derived RSRQ.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct LteCell {
    pub flag: u32,
    pub eci: u32,
    pub mcc: u32,
    pub mnc: u32,
    pub tac: u32,
    pub pci: u32,
    pub earfcn: u32,
    pub strength: i32,
}

impl LteCell {
    // Strength and classification can vary between records of one cell.
    fn identity(&self) -> [u32; 6] {
        [
            self.eci,
            self.mcc,
            self.mnc,
            self.tac,
            self.pci,
            self.earfcn,
        ]
    }
}

#[repr(C)]
#[derive(Default)]
struct Cells<T> {
    present: u32,
    count: u32,
    entries: [T; 10],
}

impl<T> Cells<T> {
    fn used(&self) -> &[T] {
        if self.present == 0 {
            &[]
        } else {
            &self.entries[..self.count as usize]
        }
    }
}

/// Full 1024-byte OSLO object. The smaller Python adapter truncates each
/// section to seven records and must not be used as the OSLO destination.
#[repr(C)]
#[derive(Default)]
pub struct CellInfo {
    gsm: Cells<[u32; 8]>,
    umts: Cells<[u32; 9]>,
    lte: Cells<LteCell>,
}

impl CellInfo {
    /// A reusable zeroed destination for [`Modem::cell_info_into`].
    pub const fn empty() -> Self {
        // SAFETY: repr(C) records of integers only. Zero denotes absent sections.
        unsafe { core::mem::zeroed() }
    }

    pub fn gsm_raw(&self) -> &[[u32; 8]] {
        self.gsm.used()
    }
    pub fn umts_raw(&self) -> &[[u32; 9]] {
        self.umts.used()
    }
    /// Raw LTE section, including duplicates, sentinels and unknown flags.
    pub fn lte(&self) -> &[LteCell] {
        self.lte.used()
    }

    /// First serving record in modem order, if any.
    pub fn serving_lte(&self) -> Option<&LteCell> {
        self.lte().iter().find(|c| c.flag == 0)
    }

    /// All distinct flag-0 identities. Retains the first measurement per cell.
    pub fn serving_cells_lte(&self) -> impl Iterator<Item = &LteCell> + Clone {
        self.distinct_lte(false)
    }

    /// Distinct neighbors (flags 1..=3). Serving identities take precedence
    /// even if they occur later. Other flags remain available via [`Self::lte`].
    pub fn neighbors_lte(&self) -> impl Iterator<Item = &LteCell> + Clone {
        self.distinct_lte(true)
    }

    fn distinct_lte(&self, neighbors: bool) -> impl Iterator<Item = &LteCell> + Clone {
        let cells = self.lte();
        // At most ten entries. Scan in place instead of copying a key table.
        cells.iter().enumerate().filter_map(move |(i, cell)| {
            let selected = |c: &LteCell| {
                if neighbors {
                    (1..=3).contains(&c.flag)
                } else {
                    c.flag == 0
                }
            };
            if !selected(cell) {
                return None;
            }
            let same = |c: &LteCell| c.identity() == cell.identity();
            if (neighbors && cells.iter().any(|c| c.flag == 0 && same(c)))
                || cells[..i].iter().any(|c| selected(c) && same(c))
            {
                return None;
            }
            Some(cell)
        })
    }
}

const _: () = {
    use core::mem::{align_of, offset_of, size_of};
    assert!(size_of::<OperatorName>() == 74);
    assert!(size_of::<NitzTime>() == 40 && align_of::<NitzTime>() == 4);
    assert!(offset_of!(NitzTime, raw_time) == 32 && offset_of!(NitzTime, leap) == 36);
    assert!(size_of::<CellInfo>() == 1024 && align_of::<CellInfo>() == 4);
    assert!(offset_of!(CellInfo, umts) == 0x148 && offset_of!(CellInfo, lte) == 0x2b8);
    assert!(size_of::<LteCell>() == 32 && offset_of!(LteCell, strength) == 28);
};

impl Modem {
    /// Cached names can be unavailable just after registration.
    pub fn operator_name(&self) -> Result<OperatorName, Error> {
        let mut out = OperatorName([0; 74]);
        let rc = unsafe { ffi::ql_nw_get_operator_name(&mut out.0) };
        if rc != 0 {
            return Err(Error::Os(rc));
        }
        Ok(out)
    }

    /// Blocking QCELL query. Run on a worker with IRQs enabled, outside
    /// critical sections. Reject inconsistent counts before publishing.
    pub fn cell_info(&self) -> Result<CellInfo, Error> {
        let mut out = CellInfo::empty();
        self.cell_info_into(&mut out)?;
        Ok(out)
    }

    /// Like [`Self::cell_info`], writing directly into caller storage. Clears
    /// stale results and rejects malformed counts, even when OSLO reports failure.
    pub fn cell_info_into(&self, out: &mut CellInfo) -> Result<(), Error> {
        *out = CellInfo::empty();
        at_transaction(|| {
            // SAFETY: all fields allow arbitrary bits. #189 writes exactly
            // 256 aligned words synchronously. See the layout assertions.
            let rc = unsafe { ffi::ql_nw_get_cell_info((&raw mut *out).cast()) };
            if rc != 0 || out.gsm.count > 10 || out.umts.count > 10 || out.lte.count > 10 {
                *out = CellInfo::empty();
                return Err(if rc != 0 {
                    Error::Os(rc)
                } else {
                    Error::InvalidArg
                });
            }
            Ok(())
        })
    }

    /// Blocking AT*CTZR? and cached NITZ sample. Empty text can mean no fix.
    pub fn nitz_time(&self) -> Result<NitzTime, Error> {
        at_transaction(|| {
            let mut out = NitzTime::default();
            // SAFETY: #183 copies ten aligned words before returning.
            let rc = unsafe { ffi::ql_nw_get_nitz_time_info((&raw mut out).cast()) };
            if rc != 0 {
                return Err(Error::Os(rc));
            }
            Ok(out)
        })
    }
}
