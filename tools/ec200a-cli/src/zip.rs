//! Narrow ZIP32 reader for the two BETA0905 archives. Never extracts arbitrary
//! paths. Only regular, bounded store/deflate entries with matching local headers.
use crate::{Result, half, safe_name, word};
use std::collections::HashSet;

pub struct Entry<'a> {
    pub name: &'a str,
    method: u16,
    crc: u32,
    size: usize,
    bytes: &'a [u8],
}
impl Entry<'_> {
    pub fn decode(&self) -> Result<Vec<u8>> {
        let data = match self.method {
            0 => self.bytes.to_vec(),
            8 => inflate(self.bytes, self.size)?,
            _ => return Err("unsupported ZIP method".into()),
        };
        ensure!(
            data.len() == self.size && crc32(&data) == self.crc,
            "bad size or CRC32: {}",
            self.name
        );
        Ok(data)
    }
}
fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut t = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut v = i as u32;
            let mut j = 0;
            while j < 8 {
                v = (v >> 1) ^ if v & 1 != 0 { 0xedb88320 } else { 0 };
                j += 1
            }
            t[i] = v;
            i += 1
        }
        t
    };
    !bytes
        .iter()
        .fold(!0u32, |v, &b| TABLE[(v as u8 ^ b) as usize] ^ (v >> 8))
}
pub fn entries(z: &[u8]) -> Result<Vec<Entry<'_>>> {
    ensure!((22..=64 << 20).contains(&z.len()), "unexpected ZIP size");
    let end = &z[z.len() - 22..];
    let count = half(end, 10);
    let mut pos = word(end, 16) as usize;
    let mut local = 0usize;
    ensure!(
        &end[..4] == b"PK\x05\x06"
            && word(end, 4) == 0
            && half(end, 8) == count
            && count <= 64
            && half(end, 20) == 0
            && pos + word(end, 12) as usize == z.len() - 22,
        "unexpected ZIP directory"
    );
    let mut names = HashSet::new();
    let mut result = Vec::new();
    let mut total = 0;
    for _ in 0..count {
        let c = z.get(pos..pos + 46).ok_or("truncated ZIP directory")?;
        let n = half(c, 28) as usize;
        let size = word(c, 24) as usize;
        total += size;
        ensure!(
            &c[..4] == b"PK\x01\x02"
                && half(c, 8) == 0
                && half(c, 34) == 0
                && matches!(half(c, 10), 0 | 8)
                && size <= 16 << 20
                && total <= 48 << 20
                && local == word(c, 42) as usize,
            "unsupported ZIP entry"
        );
        let name = std::str::from_utf8(z.get(pos + 46..pos + 46 + n).ok_or("bad filename")?)?;
        ensure!(
            name.strip_suffix('/')
                .unwrap_or(name)
                .split('/')
                .all(safe_name)
                && names.insert(name.to_ascii_lowercase()),
            "unsafe or duplicate ZIP path"
        );
        let l = z.get(local..local + 30 + n).ok_or("bad local ZIP header")?;
        ensure!(
            &l[..4] == b"PK\x03\x04"
                && l[6..10] == c[8..12]
                && l[14..28] == c[16..30]
                && &l[30..] == name.as_bytes(),
            "inconsistent ZIP entry: {name}"
        );
        let start = local + 30 + n + half(l, 28) as usize;
        local = start + word(c, 20) as usize;
        let bytes = z.get(start..local).ok_or("truncated ZIP entry")?;
        result.push(Entry {
            name,
            method: half(c, 10),
            crc: word(c, 16),
            size,
            bytes,
        });
        pos += 46 + n + half(c, 30) as usize + half(c, 32) as usize;
    }
    ensure!(
        pos == z.len() - 22 && local == word(end, 16) as usize,
        "ZIP gap or overlap"
    );
    Ok(result)
}

// RFC 1951. Limit lookahead to 15 bits. A decoded symbol still has to fit in
// the actual input, even when the last lookup used zero-padded high bits.
struct Bits<'a> {
    src: &'a [u8],
    bit: usize,
}
impl Bits<'_> {
    fn peek(&self, n: usize) -> usize {
        let p = self.bit / 8;
        let mut v = 0;
        for i in 0..3 {
            v |= usize::from(*self.src.get(p + i).unwrap_or(&0)) << (8 * i)
        }
        (v >> (self.bit % 8)) & ((1 << n) - 1)
    }
    fn get(&mut self, n: usize) -> Result<usize> {
        ensure!(self.bit + n <= self.src.len() * 8, "truncated DEFLATE");
        let v = self.peek(n);
        self.bit += n;
        Ok(v)
    }
}
struct Tree {
    table: Vec<(u16, u8)>,
    width: usize,
}
impl Tree {
    fn new(lens: &[usize]) -> Result<Self> {
        let width = lens.iter().copied().max().unwrap_or(0);
        ensure!(width <= 15, "invalid Huffman width");
        let mut table = vec![(0, 0); 1 << width];
        let mut code = 0u16;
        for len in 1..=width {
            code <<= 1;
            for (sym, &bits) in lens.iter().enumerate() {
                if bits == len {
                    ensure!((code as usize) < 1 << len, "oversubscribed DEFLATE tree");
                    let start = (code.reverse_bits() >> (16 - len)) as usize;
                    for i in (start..table.len()).step_by(1 << len) {
                        table[i] = (sym as u16, len as u8)
                    }
                    code += 1;
                }
            }
        }
        Ok(Tree { width, table })
    }
    fn symbol(&self, b: &mut Bits) -> Result<usize> {
        let (sym, n) = self.table[b.peek(self.width)];
        ensure!(n != 0, "invalid DEFLATE symbol");
        b.get(n as usize)?;
        Ok(sym as usize)
    }
}
fn trees(b: &mut Bits, kind: usize) -> Result<(Tree, Tree)> {
    if kind == 1 {
        let mut sizes = [8; 288];
        sizes[144..256].fill(9);
        sizes[256..280].fill(7);
        return Ok((Tree::new(&sizes)?, Tree::new(&[5; 32])?));
    }
    ensure!(kind == 2, "reserved DEFLATE block");
    let nl = b.get(5)? + 257;
    let nd = b.get(5)? + 1;
    let nc = b.get(4)? + 4;
    ensure!(nl <= 286, "too many literals");
    let mut cl = [0; 19];
    for &idx in &[
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ][..nc]
    {
        cl[idx] = b.get(3)?
    }
    let tree = Tree::new(&cl)?;
    let mut lens = Vec::new();
    while lens.len() < nl + nd {
        let (v, count) = match tree.symbol(b)? {
            16 => (*lens.last().ok_or("missing previous code")?, b.get(2)? + 3),
            17 => (0, b.get(3)? + 3),
            18 => (0, b.get(7)? + 11),
            v => (v, 1),
        };
        lens.resize(lens.len() + count, v);
    }
    ensure!(
        lens.len() == nl + nd && lens[256] != 0,
        "bad DEFLATE lengths"
    );
    Ok((Tree::new(&lens[..nl])?, Tree::new(&lens[nl..])?))
}
fn inflate(src: &[u8], size: usize) -> Result<Vec<u8>> {
    let mut b = Bits { src, bit: 0 };
    let mut out = Vec::with_capacity(size);
    loop {
        let last = b.get(1)? != 0;
        let kind = b.get(2)?;
        if kind == 0 {
            b.bit = b.bit.next_multiple_of(8);
            let n = b.get(16)?;
            ensure!(
                n ^ b.get(16)? == 65535 && out.len() + n <= size,
                "bad stored block"
            );
            let start = b.bit / 8;
            out.extend_from_slice(src.get(start..start + n).ok_or("short stored block")?);
            b.bit += n * 8;
        } else {
            let (lit, dist) = trees(&mut b, kind)?;
            loop {
                let code = lit.symbol(&mut b)?;
                if code == 256 {
                    break;
                }
                ensure!(out.len() < size, "excess DEFLATE output");
                if code < 256 {
                    out.push(code as u8);
                    continue;
                }
                let idx = code - 257;
                let base = [
                    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67,
                    83, 99, 115, 131, 163, 195, 227, 258,
                ];
                let len = base.get(idx).ok_or("bad length code")?
                    + b.get(if idx == 28 {
                        0
                    } else {
                        (idx / 4).saturating_sub(1)
                    })?;
                let d = dist.symbol(&mut b)?;
                ensure!(d < 30, "bad distance code");
                let extra = (d / 2).saturating_sub(1);
                let distance = if d < 4 {
                    d + 1
                } else {
                    ((2 + d % 2) << extra) + 1 + b.get(extra)?
                };
                ensure!(
                    distance <= out.len() && out.len() + len <= size,
                    "invalid DEFLATE back-reference"
                );
                for _ in 0..len {
                    out.push(out[out.len() - distance])
                }
            }
        }
        if last {
            break;
        }
    }
    ensure!(
        b.bit.div_ceil(8) == src.len() && out.len() == size,
        "DEFLATE length mismatch"
    );
    Ok(out)
}
#[test]
fn boundaries() {
    assert_eq!(crc32(b"123456789"), 0xcbf43926);
    assert_eq!(inflate(&[0x4b, 0x04, 0], 1).unwrap(), b"a");
    assert!(inflate(&[0x4b, 0x04], 1).is_err());
    assert!(inflate(&[7], 0).is_err());
    assert!(entries(&[0; 22]).is_err());
}

#[test]
fn reject_untrusted_entries() {
    let path = crate::common::repo()
        .join("dist/net_demo/EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_net_demo.zip");
    let mut z = std::fs::read(path).unwrap();
    let cd = word(&z, z.len() - 6) as usize;
    let local = z[30];
    z[30] = b'!';
    assert!(entries(&z).is_err());
    z[30] = local;
    let old = z[cd + 8];
    z[cd + 8] = 1;
    assert!(entries(&z).is_err());
    z[cd + 8] = old;
    let file = entries(&z)
        .unwrap()
        .into_iter()
        .find(|e| e.name.ends_with("/app.bin"))
        .unwrap();
    let off = file.bytes.as_ptr() as usize - z.as_ptr() as usize;
    z[off] ^= 1;
    assert!(
        entries(&z)
            .unwrap()
            .into_iter()
            .find(|e| e.name.ends_with("/app.bin"))
            .unwrap()
            .decode()
            .is_err()
    );
    z[30..33].copy_from_slice(b"../");
    z[cd + 46..cd + 49].copy_from_slice(b"../");
    assert!(entries(&z).is_err());
}
