//! One REPL line per request. A confirmation is valid exactly once, within
//! 30 seconds, and only in a separate read after a successful prompt.
#![forbid(unsafe_code)]

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Recover,
    Watchdog,
}

#[derive(PartialEq, Debug)]
pub enum Input<'a> {
    Ask(Action),
    Confirmed(Action),
    Line(&'a [u8]),
    Invalid,
}

#[derive(Default)]
pub struct Parser {
    buf: [u8; 32],
    used: usize,
    pending: Option<(Action, u32)>,
}

impl Parser {
    pub fn arm(&mut self, action: Action, now: u32) {
        self.pending = Some((action, now));
    }

    pub fn expire(&mut self, now: u32, connected: impl FnOnce() -> bool) {
        // A partial command from one USB session must not be completed by
        // another. Discard through the next line ending after a disconnect.
        if (self.pending.is_some() || self.used > 0) && !connected() {
            self.damaged();
        }
        if self
            .pending
            .is_some_and(|(_, at)| now.wrapping_sub(at) >= 6000)
        {
            self.pending = None;
        }
    }

    // Discard through the next line terminator so no suffix becomes a command.
    pub fn damaged(&mut self) {
        self.pending = None;
        self.used = self.buf.len() + 1;
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Option<Input<'_>> {
        for (i, &b) in bytes.iter().enumerate() {
            if !matches!(b, b'\r' | b'\n') {
                if let Some(slot) = self.buf.get_mut(self.used) {
                    *slot = b;
                    self.used += 1;
                } else {
                    self.damaged();
                }
                continue;
            }
            if self.used == 0 {
                continue;
            }
            // Refuse multi-command pastes. Drop any trailing partial line, too.
            if !bytes[i + 1..].iter().all(|b| matches!(b, b'\r' | b'\n')) {
                self.pending = None;
                self.used = if matches!(bytes.last(), Some(b'\r' | b'\n')) {
                    0
                } else {
                    self.buf.len() + 1
                };
                return Some(Input::Invalid);
            }
            let pending = self.pending.take().map(|(action, _)| action);
            let n = core::mem::take(&mut self.used);
            let Some(cmd) = self.buf.get(..n) else {
                return Some(Input::Invalid);
            };
            return Some(match (pending, cmd) {
                (Some(Action::Recover), b"RECOVER CONFIRM") => Input::Confirmed(Action::Recover),
                (Some(Action::Watchdog), b"WDT START CONFIRM") => {
                    Input::Confirmed(Action::Watchdog)
                }
                (_, b"RECOVER CONFIRM" | b"WDT START CONFIRM") => Input::Invalid,
                (_, b"RECOVER DEFAULT") => Input::Ask(Action::Recover),
                (_, b"WDT START") => Input::Ask(Action::Watchdog),
                _ => Input::Line(cmd),
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{Action::*, Input::*, Parser};

    #[test]
    fn separate_confirmations_expire_with_tick_wrap() {
        let mut p = Parser::default();
        assert_eq!(p.feed(b"WDT START\r\n"), Some(Ask(Watchdog)));
        p.arm(Watchdog, u32::MAX - 1000);
        p.expire(4998, || true);
        assert_eq!(p.feed(b"WDT START CON"), None);
        assert_eq!(p.feed(b"FIRM\n"), Some(Confirmed(Watchdog)));
        assert_eq!(p.feed(b"WDT START CONFIRM\n"), Some(Invalid));
        p.arm(Recover, u32::MAX - 1000);
        p.expire(4999, || true);
        assert_eq!(p.feed(b"RECOVER CONFIRM\r"), Some(Invalid));
        p.arm(Recover, 10);
        p.expire(11, || false);
        assert_eq!(p.feed(b"RECOVER CONFIRM\r"), Some(Invalid));
    }

    #[test]
    fn observed_disconnect_discards_a_partial_command() {
        let mut p = Parser::default();
        assert_eq!(p.feed(b"CONFIG SET "), None);
        p.expire(0, || false);
        assert_eq!(p.feed(b"60\r"), Some(Invalid));
        assert_eq!(p.feed(b"PING\n"), Some(Line(b"PING")));
    }

    #[test]
    fn damaged_partial_or_mixed_lines_cannot_authorize_changes() {
        let mut p = Parser::default();
        assert_eq!(p.feed(b"RECOVER DEFAULT\rRECOVER CONFIRM\n"), Some(Invalid));
        p.arm(Watchdog, 0);
        assert_eq!(p.feed(b"RECOVER CONFIRM\r"), Some(Invalid));
        assert_eq!(p.feed(b"WDT START CONFIRM\r"), Some(Invalid));
        p.arm(Recover, 0);
        p.damaged();
        assert_eq!(p.feed(b"BOOT\r"), Some(Invalid));
        assert_eq!(p.feed(b"RECOVER CONFIRM\r"), Some(Invalid));
        assert_eq!(p.feed(b"PING\nBO"), Some(Invalid));
        assert_eq!(p.feed(b"OT\n"), Some(Invalid));
        assert_eq!(p.feed(&[b'x'; 50]), None);
        assert_eq!(p.feed(b"BOOT\r"), Some(Invalid));
        assert_eq!(p.feed(b"PING\r\n"), Some(Line(b"PING")));
    }
}
