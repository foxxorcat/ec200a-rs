//! Single consumer. The length is consumed *before* yielding a line to the
//! async dispatcher. Neither the backing bytes nor an empty CR/LF re-arm it.
// 255 payload bytes fit a complete single-segment UTF-8 SMS command.
pub(crate) const CMD_MAX: usize = 256;

pub(crate) struct Framer {
    bytes: [u8; CMD_MAX],
    used: usize,
    discard: bool,
}

impl Framer {
    pub(crate) fn new() -> Self {
        Self {
            bytes: [0; CMD_MAX],
            used: 0,
            discard: false,
        }
    }

    pub(crate) fn reject(&mut self) {
        self.used = 0;
        self.discard = true;
    }

    fn take(&mut self) -> Option<&[u8]> {
        let len = core::mem::take(&mut self.used);
        (len != 0).then_some(&self.bytes[..len])
    }

    // Only the three legacy commands can complete at a drained RX boundary.
    pub(crate) fn bare(&mut self) -> Option<&[u8]> {
        if matches!(&self.bytes[..self.used], b"PING" | b"STATUS" | b"BOOT") {
            self.take()
        } else {
            None
        }
    }

    pub(crate) fn feed(&mut self, b: u8) -> Result<Option<&[u8]>, ()> {
        if matches!(b, b'\r' | b'\n') {
            self.discard = false;
            return Ok(self.take());
        }
        if self.discard {
            return Ok(None);
        }
        if (b < 0x20 && b != b'\t') || b == 0x7f || self.used == CMD_MAX - 1 {
            // Never execute the suffix of a malformed or truncated command.
            self.reject();
            return Err(());
        }
        self.bytes[self.used] = b;
        self.used += 1;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_split_consumes_each_line_once() {
        let input = b"EVENTS\r\n\n\rSMS\rSMS\nNETSTAT\r\nFW DUMP\n";
        for split in 0..=input.len() {
            let mut f = Framer::new();
            let mut expected =
                [b"EVENTS".as_slice(), b"SMS", b"SMS", b"NETSTAT", b"FW DUMP"].into_iter();
            for part in [&input[..split], &input[split..]] {
                for &b in part {
                    if let Some(line) = f.feed(b).unwrap() {
                        assert_eq!(Some(line), expected.next());
                    }
                }
                assert_eq!(f.bare(), None);
            }
            assert_eq!(expected.next(), None);
        }
    }

    #[test]
    fn reject_suffix_and_keep_legacy_commands() {
        let mut f = Framer::new();
        for &b in b"PING" {
            assert_eq!(f.feed(b), Ok(None));
        }
        assert_eq!(f.bare(), Some(b"PING".as_slice()));
        assert_eq!(f.bare(), None);
        for &b in b"\r\nBOOTx" {
            assert_eq!(f.feed(b), Ok(None));
        }
        assert_eq!(f.bare(), None);
        assert!(f.feed(0).is_err());
        for &b in b"NV\r" {
            assert_eq!(f.feed(b), Ok(None));
        }
        for _ in 1..CMD_MAX {
            assert_eq!(f.feed(b'X'), Ok(None));
        }
        assert!(f.feed(b'X').is_err());
        for &b in b"SMS SEND 123 x\nSMS" {
            assert_eq!(f.feed(b), Ok(None));
        }
        assert_eq!(f.feed(b'\r'), Ok(Some(b"SMS".as_slice())));
    }
}
