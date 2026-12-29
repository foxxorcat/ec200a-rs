//! Fixed-address, symbol-only ELF32. No PT_LOAD. Rules are local to the seven
//! verified wait / ASSERT sites documented in dev_debug_toolchain §3.5.2.
use crate::{Result, dump::Image, half, sha256, word};
use anyhow::{Context, ensure};
struct Site {
    name: &'static str,
    entry: u32,
    pc: u32,
    thumb: bool,
    pushed: &'static [u8],
    digest: &'static str,
}
const SITES: [Site; 7] = [
    Site {
        name: "tx_wait",
        entry: 0x7398,
        pc: 0x7460,
        thumb: false,
        pushed: &[4, 14],
        digest: "3dc6ab531288525ce16bf46677a223a47ac37c37f7db7602288c2608eeb14866",
    },
    Site {
        name: "ee_entry",
        entry: 0x0676E1E6,
        pc: 0x0676E216,
        thumb: true,
        pushed: &[2, 3, 4, 5, 6, 14],
        digest: "aed1153ef81e68886c5e90d1332c8ca4fba839861cc84300e3d0ec533c46440e",
    },
    Site {
        name: "assert_entry",
        entry: 0x0680958C,
        pc: 0x068095DC,
        thumb: true,
        pushed: &[4, 5, 6, 7, 8, 14],
        digest: "62335cb2cd167da9ab0dbb41c95ba4b476250bb35600fcac8f5cf45a81a9721d",
    },
    Site {
        name: "osa_wait",
        entry: 0x0680AE54,
        pc: 0x0680AE84,
        thumb: true,
        pushed: &[1, 2, 3, 4, 5, 14],
        digest: "cff33e744534fd68cdda02e4e9f67f6e09f047744ff3374532ff61307dd38b79",
    },
    Site {
        name: "tx_sleep",
        entry: 0x0693D348,
        pc: 0x0693D3D4,
        thumb: false,
        pushed: &[4, 14],
        digest: "5d4e1370ac4d9dff0db899cb732bb1667183f0be4678a0c2ed6a4cf39ffc79fe",
    },
    Site {
        name: "ee_save",
        entry: 0x06949820,
        pc: 0x06949828,
        thumb: false,
        pushed: &[],
        digest: "0ace48ab578bc669db60e118884a136926ea5bf152e28ea7f3944a13238d1fac",
    },
    Site {
        name: "ql_wait",
        entry: 0x06A86096,
        pc: 0x06A860B4,
        thumb: true,
        pushed: &[4, 14],
        digest: "7646c61de46a3630aef5f67c32efb47a4336973d3c470872122864e275ef8f32",
    },
];
/// Return the executable ranges only after matching every read-only load segment.
pub fn check_app(img: &Image, b: &[u8]) -> Result<Vec<std::ops::Range<u32>>> {
    ensure!(
        b.len() >= 52 && &b[..7] == b"\x7fELF\x01\x01\x01" && half(b, 16) == 2 && half(b, 18) == 40,
        "expected ARM ELF32 executable"
    );
    let off = word(b, 28) as usize;
    let count = half(b, 44) as usize;
    ensure!(
        half(b, 42) == 32 && off <= b.len() && count * 32 <= b.len() - off,
        "invalid program headers"
    );
    let mut executable = Vec::new();
    for ph in b[off..off + count * 32].as_chunks::<32>().0 {
        let size = word(ph, 16) as usize;
        let flags = word(ph, 24);
        if word(ph, 0) != 1 || size == 0 || flags & 2 != 0 {
            continue;
        }
        let start = word(ph, 4) as usize;
        let addr = word(ph, 8);
        ensure!(
            (0x07330000..0x07470000).contains(&addr)
                && size <= (0x07470000 - addr) as usize
                && start <= b.len()
                && size <= b.len() - start,
            "invalid APP load range"
        );
        ensure!(
            img.read(addr, size) == Some(&b[start..start + size]),
            "APP ELF mismatch at {addr:#x}"
        );
        if flags & 1 != 0 {
            executable.push(addr..addr + size as u32);
        }
    }
    ensure!(!executable.is_empty(), "no read-only APP code");
    Ok(executable)
}
fn words(out: &mut Vec<u8>, v: &[u32]) {
    for n in v {
        out.extend(n.to_le_bytes())
    }
}
fn align(b: &mut Vec<u8>) {
    b.resize(b.len().next_multiple_of(4), 0)
}
fn record(out: &mut Vec<u8>, mut body: Vec<u8>) {
    align(&mut body);
    words(out, &[body.len() as u32]);
    out.extend(body)
}
struct Elf {
    data: Vec<u8>,
    names: Vec<u8>,
    headers: Vec<u8>,
    symbols: Vec<u8>,
}
impl Elf {
    fn name(&mut self, s: &str) -> u32 {
        let i = self.names.len();
        self.names.extend(s.as_bytes());
        self.names.push(0);
        i as u32
    }
    fn section(&mut self, name: &str, bytes: &[u8], kind: u32, addr: u32) {
        align(&mut self.data);
        let label = self.name(name);
        let (link, info, ent) = if kind == 2 {
            (self.headers.len() / 40 + 1, self.symbols.len() / 16, 16)
        } else {
            (0, 0, 0)
        };
        let flags = if addr != 0 { 6 } else { 0 };
        words(
            &mut self.headers,
            &[
                label,
                kind,
                flags,
                addr,
                self.data.len() as u32,
                bytes.len() as u32,
                link as u32,
                info as u32,
                4,
                ent,
            ],
        );
        self.data.extend(bytes)
    }
    fn symbol(&mut self, name: &str, addr: u32, func: bool, idx: u32) {
        let label = self.name(name);
        words(
            &mut self.symbols,
            &[
                label,
                addr,
                if func { 8 } else { 0 },
                (idx << 16) | if func { 2 } else { 0 },
            ],
        );
    }
    fn finish(mut self, frames: &[u8]) -> Vec<u8> {
        self.section(".debug_frame", frames, 1, 0);
        self.section(".symtab", &self.symbols.clone(), 2, 0);
        let name = self.name(".strtab");
        align(&mut self.data);
        words(
            &mut self.headers,
            &[
                name,
                3,
                0,
                0,
                self.data.len() as u32,
                self.names.len() as u32,
                0,
                0,
                4,
                0,
            ],
        );
        self.data.extend(self.names);
        align(&mut self.data);
        let mut h = b"\x7fELF\x01\x01\x01".to_vec();
        h.resize(16, 0);
        words(
            &mut h,
            &[40 << 16 | 2, 1, 0, 0, self.data.len() as u32, 0x05000000],
        );
        let count = (self.headers.len() / 40) as u16;
        for v in [52, 0, 0, 40, count, count - 1] {
            h.extend(v.to_le_bytes())
        }
        self.data[..52].copy_from_slice(&h);
        self.data.extend(self.headers);
        self.data
    }
}
pub fn build(img: &Image) -> Result<Option<Vec<u8>>> {
    let mut elf = Elf {
        data: vec![0; 52],
        headers: vec![0; 40],
        symbols: vec![0; 16],
        names: vec![0],
    };
    let mut n = 0;
    let mut frames = vec![];
    // v1 CIE, data alignment -4, return register LR (14), initial CFA = SP.
    record(
        &mut frames,
        vec![255, 255, 255, 255, 1, 0, 2, 0x7c, 14, 0x0c, 13, 0],
    );
    for s in &SITES {
        // p5 is copied to zero during boot. The batch contains only its DDR source.
        let src = if s.entry < 0xd6bc {
            0x06b02f58 + s.entry
        } else {
            s.entry
        };
        let data = img
            .read(src, (s.pc + 4 - s.entry) as usize)
            .context("CFI range")?;
        if sha256(data) != s.digest {
            eprintln!(
                "WARNING: skipping {} CFI: BETA0905 mismatch at {src:#x}",
                s.name
            );
            continue;
        }
        n += 1;
        let addr = s.pc - 4;
        let section = if n == 1 {
            ".text".into()
        } else {
            format!(".text.{}", s.name)
        };
        elf.section(&section, &data[data.len() - 8..], 1, addr);
        elf.symbol(if s.thumb { "$t" } else { "$a" }, addr, false, n);
        elf.symbol(s.name, addr | u32::from(s.thumb), true, n);
        let mut fde = Vec::new();
        words(&mut fde, &[0, addr, 8]);
        let depth = s.pushed.len() as u8;
        fde.extend([0x0c, 13, depth * 4]);
        // Volatile registers occupy slots, but their caller values are unknown.
        for (i, &r) in s.pushed.iter().enumerate() {
            if r >= 4 {
                fde.extend([0x80 | r, depth - i as u8])
            }
        }
        record(&mut frames, fde);
    }
    eprintln!("OSLO CFI: {n}/7 sites verified");
    Ok((n > 0).then(|| elf.finish(&frames)))
}
