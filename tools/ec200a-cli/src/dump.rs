//! Immutable BETA0905 memory and ThreadX contexts. See dev_debug_toolchain §3.5.
use crate::{Path, Result, fs, half, word};
use anyhow::{Context, ensure};
use std::{
    collections::{BTreeMap, HashSet},
    io::Read,
};
pub const DDR: u32 = 0x06000000;
const DTCM: u32 = 0xb0020000;
const EE: u32 = 0x079a6020;
const CURRENT: u32 = 0x06b47a8c;
pub const CORE: [(&str, usize); 3] = [
    ("com_DDR_RW.bin", 0x1fffffc),
    ("COM_DTCM.BIN", 0x8000),
    ("com_EE_Hbuf.bin", 780),
];
const SIGNATURES: [(u32, [u8; 16]); 2] = [
    (
        0x0676cbae,
        [
            0x30, 0xb4, 1, 0x46, 0x7d, 0x48, 0x89, 0xb1, 2, 0x1d, 0, 0xf5, 0x40, 0x73, 0, 0x21,
        ],
    ),
    (
        0x06941874,
        [
            0xff, 0x5f, 0x2d, 0xe9, 0x3c, 0xa0, 0x8d, 0xe2, 0, 0x40, 0xa0, 0xe1, 0x38, 0x70, 0x9d,
            0xe5,
        ],
    ),
];
// Logical indices 0..15 plus CPSR at index 16 (RSP register 25).
pub type Regs = [Option<u32>; 17];
#[derive(Clone)]
pub struct Task {
    pub label: String,
    pub regs: Regs,
}
/// BETA0905 ThreadX creation ring. The end address is inclusive. Use the EE
/// SP for the current thread, never the stale value from a previous switch.
#[derive(serde::Serialize)]
pub struct Thread {
    pub name: String,
    pub tcb: u32,
    pub priority: u32,
    pub state: u32,
    pub entry: u32,
    pub runs: u32,
    pub current: bool,
    pub sp: u32,
    pub stack_start: u32,
    pub stack_end: u32,
    pub stack_size: u32,
}
impl Thread {
    pub fn stack<'a>(&self, img: &'a Image) -> Option<&'a [u8]> {
        if self.stack_size == 0
            || !self.stack_start.is_multiple_of(4)
            || !self.stack_size.is_multiple_of(4)
            || self.stack_start.checked_add(self.stack_size)? != self.stack_end.checked_add(1)?
        {
            return None;
        }
        img.read(self.stack_start, self.stack_size as usize)
    }
}
#[derive(Default)]
pub struct Image {
    pub ddr: Vec<u8>,
    pub dtcm: Vec<u8>,
    pub sparse: BTreeMap<u32, u8>,
    pub tasks: Vec<Task>,
    pub kind: u16,
    pub checksum: u16,
    pub fatal: String,
    pub warnings: Vec<String>,
}
fn region(dir: &Path, index: usize) -> Result<Vec<u8>> {
    let (name, size) = CORE[index];
    let mut path = None;
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        if e.file_name().eq_ignore_ascii_case(name) {
            ensure!(
                path.is_none() && e.file_type()?.is_file(),
                "invalid or ambiguous {name}"
            );
            path = Some(e.path())
        }
    }
    if index == 1 && path.is_none() {
        return Ok(vec![]);
    }
    let f = fs::File::open(path.with_context(|| format!("missing {name}"))?)?;
    let mut data = Vec::with_capacity(size + 1);
    f.take(size as u64 + 1).read_to_end(&mut data)?;
    ensure!(data.len() == size, "{name}: expected {size} bytes");
    Ok(data)
}
fn cstr(s: &[u8]) -> &[u8] {
    s.split(|&v| v == 0).next().unwrap()
}
fn words<const N: usize>(data: &[u8]) -> [u32; N] {
    std::array::from_fn(|i| word(data, i * 4))
}
impl Image {
    pub fn read(&self, addr: u32, n: usize) -> Option<&[u8]> {
        let (base, data) = if addr >= DTCM {
            (DTCM, &self.dtcm)
        } else {
            (DDR, &self.ddr)
        };
        let off = addr.checked_sub(base)? as usize;
        if off >= data.len() {
            return None;
        }
        data.get(off..off.checked_add(n)?)
    }
    fn words<const N: usize>(&self, addr: u32) -> Result<[u32; N]> {
        ensure!(addr.is_multiple_of(4), "unaligned {addr:#x}");
        Ok(words(
            self.read(addr, N * 4)
                .with_context(|| format!("unmapped {addr:#x}"))?,
        ))
    }
    pub fn snapshot(dir: &Path) -> Result<(Self, u32)> {
        let mut img = Self {
            ddr: region(dir, 0)?,
            dtcm: region(dir, 1)?,
            ..Self::default()
        };
        if img.dtcm.is_empty() {
            img.warnings
                .push("no DTCM file, DTCM addresses unavailable".into())
        }
        for (addr, expected) in SIGNATURES {
            ensure!(
                img.read(addr, 16) == Some(&expected[..]),
                "BETA0905 mismatch at {addr:#x}"
            );
        }
        let hbuf = region(dir, 2)?;
        let body = &hbuf[..764];
        let [header] = img.words(EE)?;
        ensure!(header as u16 == 0x57e2, "invalid DDR EE magic");
        img.checksum = (header >> 16) as u16;
        let sum = body
            .as_chunks::<2>()
            .0
            .iter()
            .fold(0u16, |v, &p| v.wrapping_add(u16::from_le_bytes(p)));
        ensure!(!sum == img.checksum, "EE_Hbuf checksum mismatch");
        ensure!(
            img.read(EE + 4, 764) == Some(body),
            "DDR and EE_Hbuf records differ"
        );
        if img.read(EE + 768, 16) != Some(&hbuf[764..]) {
            img.warnings
                .push("EE trailing 16 bytes differ outside the checksummed record".into())
        }
        img.kind = half(body, 2);
        let label = match img.kind {
            350 => "EE ASSERT handler",
            450 => "EE exception",
            _ => anyhow::bail!("unsupported EE type {}", img.kind),
        };
        img.fatal = String::from_utf8_lossy(cstr(&body[12..112])).into_owned();
        let regs = words::<17>(&body[112..]);
        if body[192] == 2 {
            match img.read(regs[13], 512) {
                None => img
                    .warnings
                    .push("EE stack copy has no matching RAM range".into()),
                Some(b) if b != &body[193..705] => img
                    .warnings
                    .push("EE stack copy differs from RAM, GDB uses the RAM image".into()),
                _ => {}
            }
        }
        img.tasks.push(Task {
            label: label.into(),
            regs: regs.map(Some),
        });
        Ok((img, regs[13]))
    }
    pub fn load(dir: &Path) -> Result<Self> {
        let (mut img, ee_sp) = Self::snapshot(dir)?;
        if let Err(e) = img.threads(ee_sp) {
            img.warnings.push(format!("ThreadX list rejected: {e}"))
        }
        Ok(img)
    }
    fn name(&self, addr: u32) -> String {
        let b = cstr(self.read(addr, 32).unwrap_or_default());
        if b.is_empty() {
            return "?".into();
        }
        b.iter()
            .map(|&v| {
                if (32..127).contains(&v) {
                    v as char
                } else {
                    '?'
                }
            })
            .collect()
    }
    pub fn thread_ring(&mut self, ee_sp: u32) -> Result<Vec<Thread>> {
        let [current, _, head, count] = self.words(CURRENT)?;
        ensure!(
            (head == 0) == (count == 0) && count <= 1024,
            "invalid head/count"
        );
        let mut seen = HashSet::new();
        let mut ring = Vec::new();
        let mut addr = head;
        // Validate the entire ring first. Never return a plausible-looking prefix.
        for _ in 0..count {
            ensure!(seen.insert(addr), "premature cycle");
            let w = self.words::<47>(addr)?;
            ensure!(w[0] == 0x54485244, "bad THRD at {addr:#x}");
            ring.push((addr, w));
            addr = w[34];
        }
        ensure!(addr == head, "ring did not close");
        for (i, (a, _)) in ring.iter().enumerate() {
            ensure!(ring[(i + 1) % ring.len()].1[35] == *a, "bad prev link");
        }
        if current != 0 && !seen.contains(&current) {
            self.warnings
                .push("current TCB absent from creation ring".into())
        }
        Ok(ring
            .into_iter()
            .map(|(tcb, w)| Thread {
                name: self.name(w[10]),
                tcb,
                priority: w[11],
                state: w[12],
                entry: w[17],
                runs: w[1],
                current: tcb == current,
                sp: if tcb == current { ee_sp } else { w[2] },
                stack_start: w[3],
                stack_end: w[4],
                stack_size: w[5],
            })
            .collect())
    }
    fn threads(&mut self, ee_sp: u32) -> Result<()> {
        for thread in self.thread_ring(ee_sp)? {
            let label = format!(
                "{} tcb={:#010x} prio={} state={}",
                thread.name, thread.tcb, thread.priority, thread.state
            );
            let valid = thread.stack(self).is_some();
            let frame = if thread.current {
                if valid && (thread.stack_start..=thread.stack_end + 1).contains(&ee_sp) {
                    self.tasks[0].label = format!("{label} {}", self.tasks[0].label);
                    continue;
                }
                Err("current, no saved context")
            } else if !valid {
                Err("bad stack bounds")
            } else {
                self.saved(thread.sp, thread.stack_start, thread.stack_end, thread.runs)
            };
            let (source, regs) = frame.unwrap_or_else(|why| {
                self.warnings.push(format!("{label}: {why}"));
                (why, [None; 17])
            });
            self.tasks.push(Task {
                label: format!("{label} {source}"),
                regs,
            });
        }
        Ok(())
    }
    fn saved(
        &self,
        sp: u32,
        low: u32,
        high: u32,
        runs: u32,
    ) -> std::result::Result<(&'static str, Regs), &'static str> {
        if !sp.is_multiple_of(4) || sp < low || sp > high - 3 {
            return Err("bad SP");
        }
        let [kind] = self.words(sp).map_err(|_| "bad SP")?;
        let mut regs = [None; 17];
        match kind {
            0 if high - sp >= 43 => {
                let w = self.words::<11>(sp).map_err(|_| "invalid frame")?;
                let lr = w[10];
                for i in 4..12 {
                    regs[i] = Some(w[i - 2])
                }
                // BX LR consumes the Thumb bit, saved PSR belongs to switch code.
                regs[13..].copy_from_slice(
                    &[sp + 44, lr, lr & !1, (w[1] & !32) | ((lr & 1) << 5)].map(Some),
                );
                Ok(("switch/BX", regs))
            }
            1 if high - sp >= 71 => {
                let w = self.words::<18>(sp).map_err(|_| "invalid frame")?;
                for i in 0..13 {
                    regs[i] = Some(w[i + 2])
                }
                regs[13..].copy_from_slice(&[sp + 72, w[15], w[17], w[1]].map(Some));
                Ok((
                    if runs == 0 && w[17] == 0x3420 {
                        "new"
                    } else {
                        "IRQ"
                    },
                    regs,
                ))
            }
            _ => Err("invalid frame"),
        }
    }
}
