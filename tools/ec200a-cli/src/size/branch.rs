//! Direct branches in linked ARMv7 code. Addresses never include the Thumb bit.
use crate::{half, word};
use std::collections::BTreeMap;
#[derive(Debug, PartialEq)]
pub(super) enum Branch {
    Call(u32),
    Tail(u32),
    Indirect,
}
use Branch::*;

fn relative(pc: u32, offset: u32, bits: u32) -> u32 {
    let shift = 32 - bits;
    pc.wrapping_add_signed(((offset << shift) as i32) >> shift)
}

fn arm(at: u32, op: u32) -> Option<Branch> {
    if op & 0x0e00_0000 == 0x0a00_0000 {
        let mut imm = (op & 0xffffff) << 2;
        let blx = op >> 28 == 15;
        if blx {
            imm |= (op >> 23) & 2;
        }
        let target = relative(at.wrapping_add(8), imm, 26);
        return Some(if blx || op & 0x01000000 != 0 {
            Call(target)
        } else {
            Tail(target)
        });
    }
    match op & 0x0ffffff0 {
        0x012fff30 => Some(Indirect),                               // BLX Rm
        0x012fff10 | 0x01a0f000 if op & 15 != 14 => Some(Indirect), // BX/MOV PC except LR
        // LDR pc, [Rn, ...] through a table. Exclude stack returns.
        _ if op & 0x0c50_f000 == 0x0410_f000 && (op >> 16) & 15 != 13 => Some(Indirect),
        _ => None,
    }
}

fn thumb(at: u32, a: u32, b: u32) -> Option<Branch> {
    let pc = at.wrapping_add(4);
    match a {
        0x4700..=0x47ff if a & 7 == 0 && a != 0x4770 => return Some(Indirect),
        0x4687..=0x46ff if a & 7 == 7 && a != 0x46f7 => return Some(Indirect), // MOV PC, Rm
        0xf850..=0xf85f | 0xf8d0..=0xf8df if b >> 12 == 15 && a & 15 != 13 => {
            return Some(Indirect);
        }
        0xd000..=0xddff => return Some(Tail(relative(pc, (a & 255) << 1, 9))),
        0xe000..=0xe7ff => return Some(Tail(relative(pc, (a & 2047) << 1, 12))),
        0xf000..=0xf7ff if b & 0x8000 != 0 => {}
        _ => return None,
    }
    let s = (a >> 10) & 1;
    let j1 = (b >> 13) & 1;
    let j2 = (b >> 11) & 1;
    let low = (b & 2047) << 1;
    if b & 0xd000 == 0x8000 {
        // conditional B.W T3: J bits are not inverted
        if (a >> 6) & 15 >= 14 {
            return None;
        }
        let off = s << 20 | j2 << 19 | j1 << 18 | (a & 63) << 12 | low;
        return Some(Tail(relative(pc, off, 21)));
    }
    let off = s << 24 | (1 ^ j1 ^ s) << 23 | (1 ^ j2 ^ s) << 22 | (a & 1023) << 12 | low;
    match b & 0xd000 {
        0x9000 => Some(Tail(relative(pc, off, 25))),
        0xd000 => Some(Call(relative(pc, off, 25))),
        0xc000 if b & 1 == 0 => Some(Call(relative(pc & !3, off, 25))), // BLX label
        _ => None,
    }
}

// OSLO stubs and LLD interworking thunks terminate in BX IP. The ARM
// cache maintenance veneer uses LDR IP,[PC] with the target at stub+8.
pub(super) fn veneer(code: &[u8], thumb: bool) -> Option<u32> {
    let wide = |i| u32::from(half(code, i)) << 16 | u32::from(half(code, i + 2));
    let (lo, hi) = if thumb {
        if code.len() < 10 || half(code, 8) != 0x4760 {
            return None;
        }
        let (a, b) = (wide(0), wide(4));
        if a & 0xfbf0_8f00 != 0xf240_0c00 || b & 0xfbf0_8f00 != 0xf2c0_0c00 {
            return None;
        }
        let imm = |op: u32| (op >> 4) & 0xf000 | (op >> 15) & 0x800 | (op >> 4) & 0x700 | op & 255;
        (imm(a), imm(b))
    } else {
        if code.len() < 12 {
            return None;
        }
        let (a, b) = (word(code, 0), word(code, 4));
        if a == 0xe59f_c000 && b == 0xe12f_ff1c {
            return Some(word(code, 8) & !1);
        }
        if word(code, 8) != 0xe12f_ff1c
            || a & 0xfff0_f000 != 0xe300_c000
            || b & 0xfff0_f000 != 0xe340_c000
        {
            return None;
        }
        let imm = |op: u32| (op >> 4) & 0xf000 | op & 4095;
        (imm(a), imm(b))
    };
    Some((lo | hi << 16) & !1)
}

pub(super) fn scan(
    start: u32,
    code: &[u8],
    mut mode: char,
    mapping: &BTreeMap<u32, char>,
    mut edge: impl FnMut(u32, Branch),
) {
    let end = start + code.len() as u32;
    let mut at = start;
    for (&next, &new_mode) in mapping.range(start..end).chain([(&end, &'d')]) {
        // ARM ELF mapping symbols delimit literal pools, jump tables and ISA switches.
        while at < next && mode != 'd' {
            let bytes = &code[(at - start) as usize..(next - start) as usize];
            if bytes.len() < 2 {
                break;
            }
            let a = u32::from(half(bytes, 0));
            let width = if mode == 't' && a < 0xe800 { 2 } else { 4 };
            if bytes.len() < width {
                break;
            }
            let op = if mode == 't' {
                thumb(at, a, if width == 4 { half(bytes, 2).into() } else { 0 })
            } else {
                arm(at, word(bytes, 0))
            };
            if let Some(op) = op {
                edge(at, op);
            }
            at += width as u32;
        }
        at = next;
        mode = new_mode;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_and_register_branches() {
        assert_eq!(arm(0x100, 0xebfffffe), Some(Call(0x100)));
        assert_eq!(arm(0x100, 0xfb000000), Some(Call(0x10a)));
        assert_eq!(arm(0x100, 0x1a000000), Some(Tail(0x108)));
        assert_eq!(arm(0, 0xe12fff3e), Some(Indirect));
        assert_eq!(arm(0, 0xe12fff1e), None);
        assert_eq!(arm(0, 0xe12fff1c), Some(Indirect));
        assert_eq!(arm(0, 0xe591f00c), Some(Indirect));
        assert_eq!(arm(0, 0xe49df004), None);
        assert_eq!(thumb(0, 0xf8d1, 0xf008), Some(Indirect));
        assert_eq!(thumb(0x100, 0xf7ff, 0xfffe), Some(Call(0x100)));
        assert_eq!(thumb(0x102, 0xf000, 0xe802), Some(Call(0x108)));
        assert_eq!(thumb(0x100, 0xf000, 0xb802), Some(Tail(0x108)));
        assert_eq!(thumb(0x100, 0xf040, 0x8001), Some(Tail(0x106)));
        assert_eq!(thumb(0x100, 0xe7fd, 0), Some(Tail(0xfe)));
        assert_eq!(thumb(0, 0x4780, 0), Some(Indirect));
        assert_eq!(thumb(0, 0x4770, 0), None);
    }
    #[test]
    fn mapping_symbols_and_veneers() {
        let cache = [
            0x00, 0xc0, 0x9f, 0xe5, 0x1c, 0xff, 0x2f, 0xe1, 0x3c, 0x76, 0x94, 0x06,
        ];
        assert_eq!(veneer(&cache, false), Some(0x0694763c));
        assert_eq!(veneer(&cache[..8], false), None);
        let mut found = vec![];
        scan(
            0,
            &[0, 0, 0, 0xeb, 0, 0, 0, 0xeb, 0, 0x47, 0, 0xf0],
            'a',
            &BTreeMap::from([(4, 'd'), (8, 't')]),
            |at, op| found.push((at, op)),
        );
        assert_eq!(found, [(0, Call(8)), (8, Indirect)]);
        assert_eq!(
            veneer(
                &[0x45, 0xf6, 0xa5, 0x1c, 0xc0, 0xf2, 0xab, 0x6c, 0x60, 0x47],
                true
            ),
            Some(0x06ab59a4)
        );
        assert_eq!(
            veneer(
                &[
                    0x6f, 0xc2, 0, 0xe3, 0x33, 0xc7, 0x40, 0xe3, 0x1c, 0xff, 0x2f, 0xe1
                ],
                false
            ),
            Some(0x733026e)
        );
    }
}
