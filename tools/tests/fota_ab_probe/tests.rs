use super::*;

// Feed each poll independently. Empty reads advance the clock too. A missing
// poll represents an RX error, so an incomplete exchange never hangs a test.
struct Mock<'a> {
    polls: &'a [&'a [u8]],
    now: u32,
    delay: u32,
    prompts: usize,
    queued: bool,
    failed_tx: bool,
    disconnected: bool,
    offline: bool,
}

impl<'a> Mock<'a> {
    fn new(polls: &'a [&'a [u8]]) -> Self {
        Self {
            polls,
            now: u32::MAX - 3,
            delay: 2,
            prompts: 0,
            queued: false,
            failed_tx: false,
            disconnected: false,
            offline: false,
        }
    }
}

impl Port for Mock<'_> {
    fn ticks(&self) -> u32 {
        self.now
    }
    fn connected(&self) -> bool {
        !(self.offline || (self.disconnected && self.prompts > 0))
    }
    fn empty(&self) -> bool {
        !(self.queued && self.prompts > 0)
    }
    fn poll(&mut self, buf: &mut [u8]) -> Result<usize, ()> {
        self.now = self.now.wrapping_add(self.delay);
        let (&first, rest) = self.polls.split_first().ok_or(())?;
        self.polls = rest;
        buf[..first.len()].copy_from_slice(first);
        Ok(first.len())
    }
    fn send(&mut self, prompt: &[u8]) -> Result<(), ()> {
        assert!(prompt.ends_with(b"30s\r\n"));
        self.prompts += 1;
        if self.failed_tx { Err(()) } else { Ok(()) }
    }
}

fn command(polls: &[&[u8]]) -> Result<Command, ()> {
    Input::new().command(&mut Mock::new(polls), false)
}

const PROPOSE: &[u8] =
    b"FOTA RECV 2056 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\r\n";
const APPROVE: &[u8] =
    b"FOTA RECV CONFIRM 2056 0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef\r\n";

#[test]
fn operator_must_supply_matching_release_identity() {
    let Command::Receive(m) = command(&[PROPOSE, APPROVE]).unwrap() else {
        panic!()
    };
    assert_eq!(m.len, 2056);
    assert_eq!(&m.sha256[..8], &[1, 35, 69, 103, 137, 171, 205, 239]);
    for wrong in [
        PROPOSE,
        b"FOTA RECV CONFIRM\n",
        b"FOTA COMMIT CONFIRM\n",
        b"HEX 00\n",
    ] {
        assert!(command(&[PROPOSE, wrong]).is_err());
    }
    assert!(command(&[PROPOSE]).is_err());
    assert!(command(&[APPROVE]).is_err());
    for (offset, b) in [(19, b'6'), (22, b'7'), (24, b'f'), (63, b'Z')] {
        let mut bad = [0; 96];
        bad[..APPROVE.len()].copy_from_slice(APPROVE);
        bad[offset] = b;
        assert!(command(&[PROPOSE, &bad[..APPROVE.len()]]).is_err());
    }
}

#[test]
fn reject_ambiguous_length_and_inexact_digest() {
    let valid = &PROPOSE[b"FOTA RECV ".len()..PROPOSE.len() - 2];
    assert!(identity(valid).is_ok());
    assert!(identity(&valid[..valid.len() - 2]).is_err());
    for len in [
        "",
        "02056",
        "+2056",
        "2056 ",
        "0",
        "2048",
        "2057",
        "3801096",
        "4294969352",
    ] {
        let mut buf = [0; 80];
        buf[..len.len()].copy_from_slice(len.as_bytes());
        buf[len.len()..len.len() + 65].copy_from_slice(&valid[4..]);
        assert!(identity(&buf[..len.len() + 65]).is_err());
    }
}

#[test]
fn sentinel_and_read_only_mode() {
    let Command::Write(t) =
        command(&[b"NV WRITE A-2_test\r", b"\nNV WRITE ", b"CONFIRM\n"]).unwrap()
    else {
        panic!()
    };
    assert_eq!(t.bytes(), b"A-2_test");
    assert!(Token::parse(&[b'X'; 32]).is_ok());
    assert!(Token::parse(&[b'X'; 33]).is_err());
    for bad in [b"".as_slice(), b"a b", b".a", b"\x00", b"../x"] {
        assert!(Token::parse(bad).is_err());
    }
    for denied in [
        b"NV WRITE a\n".as_slice(),
        PROPOSE,
        b"BOOT\n",
        b"NV WRITE CONFIRM\n",
        b"FOTA REBOOT CONFIRM\n",
    ] {
        let line = [denied];
        let mut io = Mock::new(&line);
        assert!(Input::new().command(&mut io, true).is_err());
        assert_eq!(io.prompts, 0);
    }
    for (query, expected) in [
        (b"PING\n".as_slice(), Command::Ping),
        (b"VER\n", Command::Version),
        (b"NV CHECK\n", Command::Check),
    ] {
        assert_eq!(
            Input::new().command(&mut Mock::new(&[query]), true),
            Ok(expected)
        );
    }
}

#[test]
fn fresh_confirmation_per_action_only() {
    let mut p = Input::new();
    let mut io = Mock::new(&[
        b"FOTA COMMIT\n",
        b"FOTA COMMIT CONFIRM\n",
        b"FOTA COMMIT CONFIRM\n",
        b"FOTA REBOOT\n",
        b"FOTA REBOOT CONFIRM\n",
    ]);
    assert!(p.permit(&mut io, Step::Commit).is_ok());
    assert!(p.permit(&mut io, Step::Commit).is_err());
    assert!(p.permit(&mut io, Step::Reboot).is_ok());
    assert_eq!(io.prompts, 2);
    assert_eq!(
        command(&[b"BOOT\n", b"BOOT CONFIRM\n"]),
        Ok(Command::Download)
    );
    assert!(command(&[b"BOOT CONFIRM\n"]).is_err());
    assert!(command(&[b"NV WRITE CONFIRM\n", b"NV WRITE CONFIRM\n"]).is_err());
    for unexpected in [
        b"FOTA REBOOT CONFIRM\n".as_slice(),
        b"BOOT\n",
        b"VER\n",
        b"\n",
    ] {
        let polls: &[&[u8]] = &[b"FOTA COMMIT\n", unexpected, b"FOTA COMMIT CONFIRM\n"];
        let mut io = Mock::new(polls);
        assert!(p.permit(&mut io, Step::Commit).is_err());
        assert!(p.permit(&mut io, Step::Commit).is_err());
    }
}

#[test]
fn expiry_at_the_tick_boundary_and_during_a_split_line() {
    for (delay, ok) in [(LIMIT - 1, true), (LIMIT, false)] {
        let mut io = Mock::new(&[b"FOTA REBOOT\n", b"FOTA REBOOT CONFIRM\n"]);
        io.now = u32::MAX - LIMIT - 5;
        io.delay = delay;
        assert_eq!(Input::new().permit(&mut io, Step::Reboot).is_ok(), ok);
    }
    let mut io = Mock::new(&[b"FOTA COMMIT\n", b"FOTA COMMIT ", b"CONFIRM\n"]);
    io.delay = LIMIT / 2;
    assert!(Input::new().permit(&mut io, Step::Commit).is_err());
}

#[test]
fn loss_of_contact_also_invalidates_the_wait_for_a_request() {
    let mut io = Mock::new(&[b"", b"FOTA COMMIT\n", b"FOTA COMMIT CONFIRM\n"]);
    io.offline = true;
    assert!(Input::new().permit(&mut io, Step::Commit).is_err());
    assert_eq!(io.prompts, 0);
    let mut io = Mock::new(&[b"", b"FOTA REBOOT\n", b"FOTA REBOOT CONFIRM\n"]);
    io.delay = LIMIT / 2;
    assert!(Input::new().permit(&mut io, Step::Reboot).is_err());
    assert_eq!(io.prompts, 0);
    let mut io = Mock::new(&[b"FOTA REBOOT\n", b"", b"FOTA REBOOT CONFIRM\n"]);
    io.disconnected = true;
    assert!(Input::new().permit(&mut io, Step::Reboot).is_err());
    assert_eq!(io.prompts, 1);
    let mut io = Mock::new(&[b"", b"HEX 10\n"]);
    io.offline = true;
    assert!(Input::new().chunk(&mut io, &mut [0; CHUNK], 1).is_err());
}

#[test]
fn paste_errors_disconnect_and_overflow_cancel_approval() {
    for fault in 0..3 {
        let mut io = Mock::new(&[PROPOSE, APPROVE]);
        io.failed_tx = fault == 0;
        io.disconnected = fault == 1;
        io.queued = fault == 2;
        assert!(Input::new().command(&mut io, false).is_err());
    }
    assert!(command(&[b"BOOT\r\nBOOT CONFIRM\r\n"]).is_err());
    assert!(command(&[b"BOOT\r", b"BOOT CONFIRM\r\nPING\r\n"]).is_err());
    assert!(command(&[PROPOSE, &[b'x'; LINE + 1], APPROVE]).is_err());
    let mut p = Input::new();
    assert!(
        p.command(&mut Mock::new(&[b"BOOT\n", b"BO"]), false)
            .is_err()
    );
    assert!(
        p.command(&mut Mock::new(&[b"BOOT\n", b"BOOT CONFIRM\n"]), false)
            .is_err()
    );
    assert_eq!(p.used, 0);
    assert_eq!(
        p.command(&mut Mock::new(&[b"VER\r\n"]), false),
        Ok(Command::Version)
    );
}

#[test]
fn hex_chunks_are_bounded_by_line_and_remaining_bytes() {
    let mut p = Input::new();
    let mut out = [0; CHUNK];
    let mut io = Mock::new(&[
        b"HEX a",
        b"B0c\r\n",
        b"HEX ",
        &[b'f'; 256],
        b"\n",
        b"FOTA VERIFY\n",
    ]);
    assert_eq!(p.chunk(&mut io, &mut out, 130), Ok(2));
    assert_eq!(&out[..2], &[0xab, 12]);
    assert_eq!(p.chunk(&mut io, &mut out, 128), Ok(128));
    assert_eq!(out, [255; CHUNK]);
    assert!(p.verify(&mut io).is_ok());
    for bad in [
        b"HEX 00ff\n".as_slice(),
        b"HEX \n",
        b"HEX 0\n",
        b"HEX 0g\n",
        b"HEX 0 00\n",
        b"FOTA VERIFY\n",
        b"BOOT\n",
    ] {
        assert!(p.chunk(&mut Mock::new(&[bad]), &mut out, 1).is_err());
    }
    assert!(p.verify(&mut Mock::new(&[b"FOTA COMMIT\n"])).is_err());
}
