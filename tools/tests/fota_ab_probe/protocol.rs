//! One operator on a physically controlled Port3. No remote bridge. A release
//! operator must independently authenticate the official manifest, match SKU,
//! source/target builds and partitions, and exclude any pending update. The
//! transport may supply bytes, but must never control this confirmation channel.
#![forbid(unsafe_code)]

pub(crate) const CHUNK: usize = 128;
const LINE: usize = 4 + 2 * CHUNK;
const LIMIT: u32 = 30 * 200; // 5 ms ThreadX ticks

pub(crate) trait Port {
    fn ticks(&self) -> u32;
    fn connected(&self) -> bool;
    fn empty(&self) -> bool;
    fn poll(&mut self, buf: &mut [u8]) -> Result<usize, ()>;
    fn send(&mut self, bytes: &[u8]) -> Result<(), ()>;
}

#[derive(Debug, PartialEq)]
pub(crate) enum Command {
    Ping,
    Version,
    Check,
    Write(Token),
    Receive(Manifest),
    Download,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Token([u8; 32], usize);

impl Token {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, ()> {
        if !(1..=32).contains(&bytes.len())
            || !bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(b))
        {
            return Err(());
        }
        let mut token = [0; 32];
        token[..bytes.len()].copy_from_slice(bytes);
        Ok(Self(token, bytes.len()))
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0[..self.1]
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct Manifest {
    pub(crate) len: u32,
    pub(crate) sha256: [u8; 32],
}

fn decode(hex: &[u8], out: &mut [u8]) -> Result<usize, ()> {
    if hex.is_empty() || hex.len() & 1 != 0 || hex.len() / 2 > out.len() {
        return Err(());
    }
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8).ok_or(());
    for (i, slot) in out[..hex.len() / 2].iter_mut().enumerate() {
        *slot = digit(hex[2 * i])? << 4 | digit(hex[2 * i + 1])?;
    }
    Ok(hex.len() / 2)
}

fn identity(bytes: &[u8]) -> Result<Manifest, ()> {
    let pos = bytes.iter().position(|&b| b == b' ').ok_or(())?;
    if bytes.starts_with(b"0") || !bytes[..pos].iter().all(u8::is_ascii_digit) {
        return Err(());
    }
    let len = core::str::from_utf8(&bytes[..pos])
        .map_err(|_| ())?
        .parse::<u32>()
        .map_err(|_| ())?;
    let mut sha256 = [0; 32];
    if !(0x808..=0x3a0000).contains(&len)
        || len & 7 != 0
        || decode(&bytes[pos + 1..], &mut sha256)? != 32
    {
        return Err(());
    }
    Ok(Manifest { len, sha256 })
}

pub(crate) enum Step {
    Commit,
    Reboot,
}

pub(crate) struct Input {
    line: [u8; LINE],
    used: usize,
    skip_lf: bool,
}

impl Input {
    pub(crate) const fn new() -> Self {
        Self {
            line: [0; LINE],
            used: 0,
            skip_lf: false,
        }
    }

    // Discard the rest of a damaged line, including any command-shaped suffix.
    fn damage(&mut self) {
        self.used = LINE + 1;
        self.skip_lf = false;
    }

    fn read(&mut self, io: &mut impl Port, timed: bool) -> Result<&[u8], ()> {
        let start = io.ticks();
        let mut buf = [0; LINE + 2];
        loop {
            let Ok(n) = io.poll(&mut buf) else {
                self.damage();
                return Err(());
            };
            if ((timed || n != 0 || (1..=LINE).contains(&self.used)) && !io.connected())
                || (timed && io.ticks().wrapping_sub(start) >= LIMIT)
            {
                if self.used != 0 || n != 0 {
                    self.damage();
                }
                return Err(());
            }
            for (i, &b) in buf[..n].iter().enumerate() {
                if core::mem::take(&mut self.skip_lf) && b == b'\n' {
                    continue;
                }
                if matches!(b, b'\r' | b'\n') {
                    let tail = &buf[i + 1..n];
                    // Reject pasted commands even across the end of this read.
                    if !(tail.is_empty() || (b == b'\r' && tail == b"\n"))
                        || !io.empty()
                        || !io.connected()
                        || (timed && io.ticks().wrapping_sub(start) >= LIMIT)
                    {
                        self.damage();
                        return Err(());
                    }
                    self.skip_lf = b == b'\r' && tail.is_empty();
                    let len = core::mem::take(&mut self.used);
                    return self.line.get(..len).ok_or(());
                }
                if let Some(slot) = self.line.get_mut(self.used) {
                    *slot = b;
                    self.used += 1;
                } else {
                    self.damage();
                }
            }
        }
    }

    // No persistent armed flag. Only the next fresh line after a successful
    // prompt can be a confirmation. Every return consumes this opportunity.
    fn confirm(&mut self, io: &mut impl Port, prompt: &[u8]) -> Result<&[u8], ()> {
        if !io.connected() || !io.empty() || io.send(prompt).is_err() || !io.empty() {
            self.damage();
            return Err(());
        }
        self.read(io, true)
    }

    pub(crate) fn command(&mut self, io: &mut impl Port, locked: bool) -> Result<Command, ()> {
        match self.read(io, false)? {
            b"PING" => Ok(Command::Ping),
            b"VER" => Ok(Command::Version),
            b"NV CHECK" => Ok(Command::Check),
            _ if locked => Err(()),
            b"BOOT" => {
                let reply = self.confirm(io, b"Download reset? BOOT CONFIRM within 30s\r\n")?;
                (reply == b"BOOT CONFIRM")
                    .then_some(Command::Download)
                    .ok_or(())
            }
            line if line.starts_with(b"NV WRITE ") => {
                let token = Token::parse(&line[b"NV WRITE ".len()..])?;
                if token.bytes() == b"CONFIRM" {
                    return Err(());
                }
                let reply =
                    self.confirm(io, b"Persist sentinel? NV WRITE CONFIRM within 30s\r\n")?;
                (reply == b"NV WRITE CONFIRM")
                    .then_some(Command::Write(token))
                    .ok_or(())
            }
            line => {
                let proposal = identity(line.strip_prefix(b"FOTA RECV ").ok_or(())?)?;
                let reply = self.confirm(
                    io,
                    b"Replace staging file? Local operator must rule out any pending update \
                      and use an independently authenticated official manifest for this SKU, \
                      source, target and partitions. FOTA RECV CONFIRM <len> <sha256> within 30s\r\n",
                )?;
                let approved = identity(reply.strip_prefix(b"FOTA RECV CONFIRM ").ok_or(())?)?;
                (proposal == approved)
                    .then_some(Command::Receive(approved))
                    .ok_or(())
            }
        }
    }

    pub(crate) fn chunk(
        &mut self,
        io: &mut impl Port,
        out: &mut [u8; CHUNK],
        left: u32,
    ) -> Result<usize, ()> {
        let hex = self.read(io, true)?.strip_prefix(b"HEX ").ok_or(())?;
        let n = decode(hex, out)?;
        (n as u32 <= left).then_some(n).ok_or(())
    }

    pub(crate) fn verify(&mut self, io: &mut impl Port) -> Result<(), ()> {
        (self.read(io, true)? == b"FOTA VERIFY")
            .then_some(())
            .ok_or(())
    }

    pub(crate) fn permit(&mut self, io: &mut impl Port, step: Step) -> Result<(), ()> {
        let (request, prompt, reply): (&[u8], &[u8], &[u8]) = match step {
            Step::Commit => (
                b"FOTA COMMIT",
                b"Persistent write! Authenticated release, exclusive access, stable power, \
                  backups and recovery ready? FOTA COMMIT CONFIRM within 30s\r\n",
                b"FOTA COMMIT CONFIRM",
            ),
            Step::Reboot => (
                b"FOTA REBOOT",
                b"Reset! All I/O drained, stable power and recovery ready? \
                  FOTA REBOOT CONFIRM within 30s\r\n",
                b"FOTA REBOOT CONFIRM",
            ),
        };
        // The outstanding HAL proof is live even before the next request.
        // Bound both reads, including time spent waiting for that request.
        if self.read(io, true)? != request {
            return Err(());
        }
        (self.confirm(io, prompt)? == reply).then_some(()).ok_or(())
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
