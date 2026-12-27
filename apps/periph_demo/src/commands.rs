//! Only exact, terminated lines can enter an active test. A prefix already
//! consumed by the legacy idle/bare parser invalidates the rest of that line.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Action {
    Gpio,
    Pwm,
    Uart,
    Spi,
    Vote,
    Smoke,
    Prompt,
    Stall,
    Legacy,
}

#[derive(Default)]
pub(super) struct Gate {
    armed: Option<u32>,
}

impl Gate {
    #[inline(never)]
    pub(super) fn select(&mut self, line: &[u8], complete: bool, now: u32) -> Action {
        let armed = self.armed.take();
        if !complete {
            return Action::Legacy;
        }
        match line {
            b"LOOP GPIO" => Action::Gpio,
            b"LOOP PWM" => Action::Pwm,
            b"LOOP UART" => Action::Uart,
            b"LOOP SPI" => Action::Spi,
            b"PM VOTE" => Action::Vote,
            b"WDT" => Action::Smoke,
            b"WDT STALL" => {
                self.armed = Some(now);
                Action::Prompt
            }
            b"WDT STALL CONFIRM" if armed.is_some_and(|t| now.wrapping_sub(t) < 30 * 200) => {
                Action::Stall
            }
            _ => Action::Legacy,
        }
    }
}

pub(super) fn parse_u8(s: &[u8]) -> Option<u8> {
    if s.is_empty() {
        return None;
    }
    let (d, radix) = if s.len() > 2 && s[0] == b'0' && (s[1] == b'x' || s[1] == b'X') {
        (&s[2..], 16u32)
    } else {
        (s, 10u32)
    };
    let mut v = 0u32;
    for c in d {
        let x = match *c {
            b'0'..=b'9' => (c - b'0') as u32,
            b'a'..=b'f' => (c - b'a') as u32 + 10,
            b'A'..=b'F' => (c - b'A') as u32 + 10,
            _ => return None,
        };
        if x >= radix {
            return None;
        }
        v = v * radix + x;
        if v > 255 {
            return None;
        }
    }
    Some(v as u8)
}

pub(super) fn split_command(line: &[u8]) -> (&[u8], &[u8]) {
    let line = line.trim_ascii();
    let pos = line
        .iter()
        .position(u8::is_ascii_whitespace)
        .unwrap_or(line.len());
    (&line[..pos], line[pos..].trim_ascii_start())
}

// Only fixed commands with no longer form are safe to dispatch byte-by-byte.
fn is_bare_token(line: &[u8]) -> bool {
    matches!(
        line,
        b"PING"
            | b"GPIO"
            | b"UART1"
            | b"SPI0_BLK"
            | b"FS_KEEP"
            | b"FS_READ"
            | b"STATUS"
            | b"RNG"
            | b"BOOT"
            | b"DBG_MAIN"
    )
}

// Some USB clients omit CR/LF. An idle gap can end an ambiguous command,
// but a USB packet boundary alone must not split CRASH from CLR or TEST.
fn complete_after_idle(line: &[u8]) -> bool {
    let (cmd, arg) = split_command(line);
    // A separator after a command that accepts arguments can also mean
    // the sender is still typing. Wait for the suffix or a line ending.
    if arg.is_empty()
        && matches!(
            cmd,
            b"CRASH" | b"I2C" | b"I2C_BLK" | b"ADC" | b"RTC" | b"PM"
        )
        && line.last().is_some_and(u8::is_ascii_whitespace)
    {
        return false;
    }
    match cmd {
        b"CRASH" => matches!(arg, b"" | b"CLR" | b"TEST"),
        b"I2C" | b"I2C_BLK" => arg.is_empty() || parse_u8(arg).is_some(),
        b"ADC" => matches!(arg, b"" | b"0" | b"1"),
        b"RTC" | b"PM" | b"SPI0" | b"FS" => arg.is_empty(),
        _ => false,
    }
}

pub(super) struct Input {
    // Two 32-byte USB reads. Reject an overlong line through its terminator.
    buf: [u8; 64],
    n: usize,
    split: bool,
    discard: bool,
    idle: u8,
}

impl Input {
    pub(super) fn new() -> Self {
        Self {
            buf: [0; 64],
            n: 0,
            split: false,
            discard: false,
            idle: 0,
        }
    }

    pub(super) fn reject_line(&mut self) {
        self.n = 0;
        self.discard = true;
    }

    pub(super) fn push(&mut self, byte: u8) -> Result<Option<(&[u8], bool)>, ()> {
        self.idle = 0;
        if matches!(byte, b'\r' | b'\n') {
            let complete = !self.split;
            self.split = false;
            self.discard = false;
            let n = core::mem::take(&mut self.n);
            return Ok((n != 0).then_some((&self.buf[..n], complete)));
        }
        if self.discard {
            return Ok(None);
        }
        if self.n == self.buf.len() {
            self.reject_line();
            return Err(());
        }
        let buf = &mut self.buf;
        buf[self.n] = byte;
        self.n += 1;
        let line = &buf[..self.n];
        if is_bare_token(line) {
            self.split = true;
            self.n = 0;
            return Ok(Some((line, false)));
        }
        Ok(None)
    }

    pub(super) fn idle_poll(&mut self) -> Option<&[u8]> {
        if self.n == 0 || self.idle >= 30 {
            return None;
        }
        self.idle += 1;
        let line = &self.buf[..self.n];
        if self.idle == 30 && complete_after_idle(line) {
            self.n = 0;
            self.split = true;
            return Some(line);
        }
        None
    }
}
