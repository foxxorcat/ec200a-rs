//! Bounded TS 23.040 TPDU parser. Keep raw octets even for unsupported DCS/MTI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Invalid,
    Unsupported,
    NoSpace,
}
use DecodeError::*;

pub struct Pdu {
    bytes: [u8; 256],
    n: usize,
}
impl Pdu {
    // Keep conversion temporaries separate from the OSLO hex scratch buffer.
    #[inline(never)]
    pub fn from_hex(hex: &[u8]) -> Result<Self, DecodeError> {
        if hex.is_empty() || hex.len() > 512 || hex.len() & 1 != 0 {
            return Err(Invalid);
        }
        let mut pdu = Self {
            bytes: [0; 256],
            n: hex.len() / 2,
        };
        for (byte, &[high, low]) in pdu.bytes.iter_mut().zip(hex.as_chunks::<2>().0) {
            let nibble = |b: u8| char::from(b).to_digit(16).map(|d| d as u8).ok_or(Invalid);
            *byte = (nibble(high)? << 4) | nibble(low)?;
        }
        Ok(pdu)
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.n]
    }

    /// Decode one SMS-DELIVER or SMS-SUBMIT segment. No implicit reassembly.
    pub fn text<'a>(&self, out: &'a mut [u8]) -> Result<&'a str, DecodeError> {
        let pdu = self.as_bytes();
        let tp = pdu.get(1 + usize::from(pdu[0])..).ok_or(Invalid)?;
        let flags = *tp.first().ok_or(Invalid)?;
        // Skip MR for submit, and either SCTS or the selected validity period.
        let (addr, stamp) = match flags & 3 {
            0 => (1, 7),
            1 => (
                2,
                match (flags >> 3) & 3 {
                    0 => 0,
                    2 => 1,
                    _ => 7,
                },
            ),
            _ => return Err(Unsupported),
        };
        let digits = usize::from(*tp.get(addr).ok_or(Invalid)?);
        if digits > 20 {
            return Err(Invalid);
        }
        let pid = addr + 2 + digits.div_ceil(2);
        let dcs = *tp.get(pid + 1).ok_or(Invalid)?;
        let gsm = match dcs {
            0..=0x1f | 0x40..=0x5f => match (dcs >> 2) & 3 {
                0 => true,
                2 => false,
                _ => return Err(Unsupported),
            },
            0xc0..=0xdf | 0xf0..=0xf3 => true,
            0xe0..=0xef => false,
            _ => return Err(Unsupported),
        };
        let (&len, ud) = tp
            .get(pid + 2 + stamp..)
            .and_then(|b| b.split_first())
            .ok_or(Invalid)?;
        let n = usize::from(len);
        let octets = if gsm { (n * 7).div_ceil(8) } else { n };
        if octets > 140 || ud.len() != octets {
            return Err(Invalid);
        }
        let mut header = 0;
        if flags & 0x40 != 0 {
            header = 1 + usize::from(*ud.first().ok_or(Invalid)?);
            let mut ies = ud.get(1..header).ok_or(Invalid)?;
            while !ies.is_empty() {
                let size = usize::from(*ies.get(1).ok_or(Invalid)?);
                if matches!(ies[0], 0x24 | 0x25) {
                    return Err(Unsupported);
                }
                ies = ies.get(2 + size..).ok_or(Invalid)?;
            }
        }
        let mut used = 0;
        let mut emit = |c: char| -> Result<(), DecodeError> {
            let end = used + c.len_utf8();
            c.encode_utf8(out.get_mut(used..end).ok_or(NoSpace)?);
            used = end;
            Ok(())
        };
        if gsm {
            let first = (header * 8).div_ceil(7);
            if first > n {
                return Err(Invalid);
            }
            let mut escape = false;
            for i in first..n {
                let bit = i * 7;
                let pos = bit / 8;
                let pair = u16::from_le_bytes([ud[pos], ud.get(pos + 1).copied().unwrap_or(0)]);
                let code = ((pair >> (bit % 8)) & 127) as u8;
                if escape {
                    emit(extension(code)?)?;
                    escape = false;
                } else if code == 27 {
                    escape = true;
                } else {
                    emit(default_alphabet(code))?;
                }
            }
            if escape {
                return Err(Invalid);
            }
        } else {
            if !(n - header).is_multiple_of(2) {
                return Err(Invalid);
            }
            for &pair in ud[header..].as_chunks::<2>().0 {
                let scalar = u16::from_be_bytes(pair);
                emit(char::from_u32(u32::from(scalar)).ok_or(Invalid)?)?;
            }
        }
        core::str::from_utf8(&out[..used]).map_err(|_| Invalid)
    }
}

fn default_alphabet(code: u8) -> char {
    const LOW: [char; 32] = [
        '@', '£', '$', '¥', 'è', 'é', 'ù', 'ì', 'ò', 'Ç', '\n', 'Ø', 'ø', '\r', 'Å', 'å', 'Δ', '_',
        'Φ', 'Γ', 'Λ', 'Ω', 'Π', 'Ψ', 'Σ', 'Θ', 'Ξ', '\x1b', 'Æ', 'æ', 'ß', 'É',
    ];
    match code {
        0..=31 => LOW[usize::from(code)],
        36 => '¤',
        64 => '¡',
        91 => 'Ä',
        92 => 'Ö',
        93 => 'Ñ',
        94 => 'Ü',
        95 => '§',
        96 => '¿',
        123 => 'ä',
        124 => 'ö',
        125 => 'ñ',
        126 => 'ü',
        127 => 'à',
        _ => char::from(code),
    }
}
fn extension(code: u8) -> Result<char, DecodeError> {
    Ok(match code {
        10 => '\x0c',
        20 => '^',
        40 => '{',
        41 => '}',
        47 => '\\',
        60 => '[',
        61 => '~',
        62 => ']',
        64 => '|',
        101 => '€',
        _ => return Err(Unsupported),
    })
}
