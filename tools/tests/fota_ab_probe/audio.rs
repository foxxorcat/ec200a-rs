//! Standalone host reference. One block is 20 ms of 8 kHz mono S16LE, matching
//! playback_blocking(Rate::Hz8000).write_block(&pcm). No hardware calls.
//! Raw IMA stream, low nibble first, initial predictor and index both zero.
//! Keep separate encoder and decoder states between consecutive blocks. No WAV
//! header, per-block predictor sample or implicit padding.
#![no_std]
#![forbid(unsafe_code)]

pub type Pcm = [u8; 320];
pub type Codes = [u8; 80];

/// One quiet 1 kHz diagnostic pulse, peak 1024 (about -30 dBFS), with a
/// 2 ms fade at each end. The device's analog gain and route are unknown.
pub fn pulse(pcm: &mut Pcm) {
    const CYCLE: [i16; 8] = [0, 724, 1024, 724, 0, -724, -1024, -724];
    for i in 0..160 {
        let envelope = i.min(159 - i).min(16) as i16;
        let sample = CYCLE[i % 8] * envelope / 16;
        pcm[2 * i..2 * i + 2].copy_from_slice(&sample.to_le_bytes());
    }
}

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

#[derive(Default)]
pub struct Ima {
    predictor: i16,
    index: usize,
}

impl Ima {
    fn advance(&mut self, code: u8) -> i16 {
        let step = STEPS[self.index];
        let mut delta = step >> 3;
        for bit in 0..3 {
            if code & (4 >> bit) != 0 {
                delta += step >> bit;
            }
        }
        if code & 8 != 0 {
            delta = -delta;
        }
        self.predictor = (i32::from(self.predictor) + delta).clamp(-32768, 32767) as i16;
        self.index = (self.index as i32 + INDEX[usize::from(code & 7)]).clamp(0, 88) as usize;
        self.predictor
    }

    fn quantize(&mut self, sample: i16) -> u8 {
        let step = STEPS[self.index];
        let diff = i32::from(sample) - i32::from(self.predictor);
        let mut code = if diff < 0 { 8 } else { 0 };
        let mut left = diff.abs();
        for bit in 0..3 {
            let part = step >> bit;
            if left >= part {
                code |= 4 >> bit;
                left -= part;
            }
        }
        self.advance(code);
        code
    }

    pub fn encode(&mut self, pcm: &Pcm, out: &mut Codes) {
        for (i, byte) in out.iter_mut().enumerate() {
            let offset = i * 4;
            let low = self.quantize(i16::from_le_bytes([pcm[offset], pcm[offset + 1]]));
            let high = self.quantize(i16::from_le_bytes([pcm[offset + 2], pcm[offset + 3]]));
            *byte = low | (high << 4);
        }
    }

    pub fn decode(&mut self, codes: &Codes, out: &mut Pcm) {
        for (i, &byte) in codes.iter().enumerate() {
            let offset = i * 4;
            let low = self.advance(byte & 15);
            let high = self.advance(byte >> 4);
            out[offset..offset + 2].copy_from_slice(&low.to_le_bytes());
            out[offset + 2..offset + 4].copy_from_slice(&high.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(pcm: &Pcm, i: usize) -> i16 {
        i16::from_le_bytes([pcm[i * 2], pcm[i * 2 + 1]])
    }

    #[test]
    fn quiet_pulse_matches_20ms_mono_s16le() {
        let mut pcm = [0; 320];
        pulse(&mut pcm);
        assert_eq!((sample(&pcm, 0), sample(&pcm, 159)), (0, 0));
        assert_eq!(&pcm[36..38], &[0, 4]);
        assert_eq!(&pcm[44..46], &[0, 252]);
        assert!((0..160).all(|i| sample(&pcm, i).unsigned_abs() <= 1024));
        assert!((16..136).all(|i| sample(&pcm, i) == sample(&pcm, i + 8)));
    }

    #[test]
    fn ima_nibble_order_and_sign() {
        // Independent IMA vector, codes 1..15,0. CPython 3.12 audioop uses
        // the opposite packing order. Expected samples are signed integers.
        let expected = [
            1, 4, 8, 15, 27, 47, 88, 82, 66, 41, 10, -28, -84, -181, -380, -352,
        ];
        let mut input = [0; 80];
        input[..8].copy_from_slice(&[0x21, 0x43, 0x65, 0x87, 0xa9, 0xcb, 0xed, 0x0f]);
        let mut pcm = [0; 320];
        Ima::default().decode(&input, &mut pcm);
        for (i, value) in expected.iter().enumerate() {
            assert_eq!(sample(&pcm, i), *value);
        }
        let mut encoded = [0; 80];
        Ima::default().encode(&pcm, &mut encoded);
        assert_eq!(&encoded[..8], &input[..8]);
    }

    #[test]
    fn ima_clipping_and_stream_continuity() {
        let mut pcm = [0; 320];
        let mut decoder = Ima::default();
        decoder.decode(&[0x77; 80], &mut pcm);
        assert_eq!((sample(&pcm, 159), decoder.index), (i16::MAX, 88));
        decoder.decode(&[0xff; 80], &mut pcm);
        assert_eq!((sample(&pcm, 159), decoder.index), (i16::MIN, 88));
        decoder.decode(&[0; 80], &mut pcm);
        assert_eq!(decoder.index, 0);
        let mut encoder = Ima::default();
        let mut decoder = Ima::default();
        let mut encoded = [0; 80];
        let mut decoded = [0; 320];
        pulse(&mut pcm);
        for _ in 0..2 {
            encoder.encode(&pcm, &mut encoded);
            decoder.decode(&encoded, &mut decoded);
            assert_eq!(encoder.predictor, decoder.predictor);
            assert_eq!(encoder.index, decoder.index);
            let error: u32 = (0..160)
                .map(|i| u32::from(sample(&pcm, i).abs_diff(sample(&decoded, i))))
                .sum();
            assert!(error < 160 * 64);
        }
    }
}
