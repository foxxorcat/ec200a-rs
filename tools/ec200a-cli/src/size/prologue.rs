//! Decode only the unconditional, contiguous stack setup at function entry.
//! Stop at the first other instruction, including branches, IT and calls.
use crate::{half, word};

// A32 and T32 share these encodings after putting the first Thumb halfword
// in the high bits. VFP's imm8 is a count of 32-bit words even for D registers.
fn push(op: u32) -> Option<u32> {
    match op {
        _ if op >> 16 == 0xe92d => Some(4 * (op & 0xffff).count_ones()), // STMDB SP!
        _ if op & 0xffbf_0e00 == 0xed2d_0a00 => Some(4 * (op & 0xff)),   // VPUSH
        _ => None,
    }
}

fn arm(op: u32) -> Option<u32> {
    match op & 0xffff_f000 {
        0xe24d_d000 => Some((op & 0xff).rotate_right(2 * ((op >> 8) & 15))), // SUB sp,sp,#imm
        0xe28d_b000 | 0xe28d_7000 => Some(0),                                // ADD fp,sp,#imm
        _ if matches!(op, 0xe1a0_b00d | 0xe1a0_700d | 0xe1a0_c00d | 0xe320_f000) => Some(0),
        _ if op & 0xffff_0000 == 0xe52d_0000 => Some(op & 0xfff), // STR Rt,[sp,#-imm]!
        _ => push(op),
    }
}

// ARM ARM ThumbExpandImm. Only the rotated and direct forms are common in
// stack setup, but SUB.W also permits byte replication.
fn expand(imm: u32) -> u32 {
    let byte = imm & 255;
    match imm >> 8 {
        0 => byte,
        1 => byte * 0x0001_0001,
        2 => byte * 0x0100_0100,
        3 => byte * 0x0101_0101,
        _ => (0x80 | (byte & 127)).rotate_right(imm >> 7),
    }
}

fn thumb32(op: u32) -> Option<u32> {
    let imm = ((op >> 15) & 0x800) | ((op >> 4) & 0x700) | (op & 0xff);
    match op & 0xfbff_8f00 {
        0xf1ad_0d00 => Some(expand(imm)), // SUB.W sp,sp,#imm
        0xf2ad_0d00 => Some(imm),         // SUBW sp,sp,#imm12
        0xf10d_0b00 | 0xf10d_0700 | 0xf20d_0b00 | 0xf20d_0700 => Some(0),
        _ if op & 0xffff_0f00 == 0xf84d_0d00 => Some(op & 255), // STR.W Rt,[sp,#-imm]!
        _ => push(op),
    }
}

pub(super) fn bytes(mut code: &[u8], thumb: bool) -> u64 {
    let mut total = 0;
    while code.len() >= 2 {
        let first = u32::from(half(code, 0));
        let (width, delta) = if thumb && first < 0xe800 {
            (
                2,
                match first {
                    0xb400..=0xb5ff => Some(4 * (first & 0x1ff).count_ones()), // PUSH + LR bit
                    0xb080..=0xb0ff => Some(4 * (first & 127)),                // SUB sp,#imm
                    0x466f | 0x46eb | 0xaf00..=0xafff | 0xbf00 => Some(0),     // fp setup, NOP
                    _ => None,
                },
            )
        } else if code.len() < 4 {
            break;
        } else if thumb {
            (4, thumb32(first << 16 | u32::from(half(code, 2))))
        } else {
            (4, arm(word(code, 0)))
        };
        let Some(n) = delta else { break };
        total += u64::from(n);
        code = &code[width..];
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a32(words: &[u32]) -> u64 {
        bytes(
            &words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>(),
            false,
        )
    }
    fn thumb(words: &[u16]) -> u64 {
        bytes(
            &words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>(),
            true,
        )
    }

    #[test]
    fn arm_prologues() {
        // Recreate the register counts and allocations in docs/hal/hal_api.md.
        assert_eq!(a32(&[0xe92d4ff0, 0xe28db01c, 0xe24dd0c4]), 232); // NV2: 9*4+196
        assert_eq!(a32(&[0xe92d4fe0, 0xe24dd088]), 168); // UDP: 8*4+136
        assert_eq!(a32(&[0xe52de004, 0xed2d8b10]), 68); // LR and D8..D15
        assert_eq!(a32(&[0xe92d4830, 0xe28db008, 0xe24ddff2, 0xe24ddb02]), 3032); // net_bg_worker
        assert_eq!(a32(&[0xeb000001, 0xe24dd088]), 0); // don't scan past BL
        assert_eq!(a32(&[0x192d4010]), 0); // conditional push
    }

    #[test]
    fn thumb2_prologues() {
        assert_eq!(
            thumb(&[0xb530, 0xaf02, 0xe92d, 0x0f00, 0xb0a2]),
            12 + 16 + 136
        );
        assert_eq!(thumb(&[0xf5ad, 0x6d00, 0xf2ad, 0x4d04]), 2048 + 1028);
        assert_eq!(thumb(&[0xf84d, 0xed04, 0x46eb, 0xed2d, 0x8b10]), 68);
        assert_eq!(thumb(&[0xe92d]), 0); // truncated
        assert_eq!(thumb(&[0xb530, 0xbd30, 0xb0a2]), 12); // stop at return
    }
}
