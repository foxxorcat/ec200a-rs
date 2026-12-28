//! Strict line framing and one-shot confirmations. This module has no I/O.
use core::net::Ipv4Addr;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Change {
    BootEnabled(bool),
    Register([u8; 6], [Ipv4Addr; 3]),
    Default(Ipv4Addr),
    Sleep,
}

impl Change {
    pub fn confirmation(self) -> &'static str {
        match self {
            Self::BootEnabled(true) => "ETH ENABLE CONFIRM",
            Self::BootEnabled(false) => "ETH DISABLE CONFIRM",
            Self::Register(..) => "ETH REGISTER CONFIRM",
            Self::Default(_) => "ETH DEFAULT CONFIRM",
            Self::Sleep => "PM SLEEP_PREP CONFIRM",
        }
    }
}

#[derive(PartialEq, Debug)]
pub enum Command {
    Ping,
    Boot,
    Sys,
    Pm,
    Adc,
    Snap,
    Cfg,
    Probe,
    Status,
    Dhcp,
    Static([Ipv4Addr; 3]),
    Ask(Change),
    Confirmed(Change),
    Invalid,
}

fn address(args: &str) -> Option<[Ipv4Addr; 3]> {
    let mut fields = args.split(' ');
    let mut ip = || fields.next()?.parse().ok();
    let values = [ip()?, ip()?, ip()?];
    fields.next().is_none().then_some(values)
}

fn registration(args: &str) -> Option<Change> {
    let (mac, args) = args.split_once(' ')?;
    let mut parts = mac.split(':');
    let mut bytes = [0; 6];
    for b in &mut bytes {
        let part = parts.next()?;
        if part.len() != 2 || !part.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        *b = u8::from_str_radix(part, 16).ok()?;
    }
    if parts.next().is_some() || bytes[0] & 1 != 0 || bytes == [0; 6] {
        return None;
    }
    Some(Change::Register(bytes, address(args)?))
}

fn parse(line: &str) -> Option<Command> {
    use Command::*;
    Some(match line {
        "PING" => Ping,
        "BOOT" => Boot,
        "SYS" => Sys,
        "PM" => Pm,
        "ADC" => Adc,
        "ETH SNAP" => Snap,
        "ETH CFG" => Cfg,
        "ETH PROBE" => Probe,
        "ETH STATUS" => Status,
        "ETH DHCP" => Dhcp,
        "ETH ENABLE" => Ask(Change::BootEnabled(true)),
        "ETH DISABLE" => Ask(Change::BootEnabled(false)),
        "PM SLEEP_PREP" => Ask(Change::Sleep),
        _ => {
            if let Some(args) = line.strip_prefix("ETH REGISTER ") {
                Ask(registration(args)?)
            } else if let Some(args) = line.strip_prefix("ETH STATIC ") {
                Static(address(args)?)
            } else {
                Ask(Change::Default(
                    line.strip_prefix("ETH DEFAULT ")?.parse().ok()?,
                ))
            }
        }
    })
}

pub struct Input {
    buf: [u8; 96],
    len: usize,
    pending: Option<(Change, u32)>,
}

impl Input {
    pub fn new() -> Self {
        Self {
            buf: [0; 96],
            len: 0,
            pending: None,
        }
    }

    pub fn arm(&mut self, change: Change, now: u32) {
        self.pending = Some((change, now));
    }

    pub fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    // Called even while idle. One ThreadX tick is 5 ms.
    pub fn expire(&mut self, now: u32) {
        if self
            .pending
            .is_some_and(|(_, start)| now.wrapping_sub(start) >= 6000)
        {
            self.pending = None;
        }
    }

    // Discard the whole damaged line through CR or LF, including any suffix.
    pub fn corrupt(&mut self) {
        self.pending = None;
        self.len = self.buf.len() + 1;
    }

    pub fn feed(&mut self, b: u8, now: u32) -> Option<Command> {
        if !matches!(b, b'\r' | b'\n') {
            if let Some(slot) = self.buf.get_mut(self.len) {
                *slot = b;
                self.len += 1;
            } else {
                self.corrupt();
            }
            return None;
        }
        let len = core::mem::take(&mut self.len);
        if len == 0 {
            return None;
        }
        self.expire(now);
        let authorization = self.pending.take();
        let Some(line) = self
            .buf
            .get(..len)
            .and_then(|b| core::str::from_utf8(b).ok())
        else {
            return Some(Command::Invalid);
        };
        if let Some((change, _)) = authorization
            && line == change.confirmation()
        {
            return Some(Command::Confirmed(change));
        }
        Some(parse(line).unwrap_or(Command::Invalid))
    }
}
