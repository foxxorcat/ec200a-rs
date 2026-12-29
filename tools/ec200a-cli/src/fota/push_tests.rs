use super::*;
use crate::sha256;
use std::io::Read;

#[derive(Clone, Debug, PartialEq)]
enum Event {
    Send(String),
    Receive(String),
    Approve(String),
    Usb,
}
use Event::*;

// A script independent of transfer(): every I/O call must be the next event.
// Faults are injected at each individual event and must terminate immediately.
struct Script {
    events: Vec<Event>,
    at: usize,
    fault: Option<usize>,
}
impl Script {
    fn next(&mut self) -> (Event, bool) {
        let event = self.events[self.at].clone();
        let fail = Some(self.at) == self.fault;
        self.at += 1;
        (event, fail)
    }
}
impl Port for Script {
    fn send(&mut self, line: &str) -> Result<()> {
        let (event, fail) = self.next();
        assert_eq!(event, Send(line.into()));
        ensure!(!fail, "short write");
        Ok(())
    }
    fn reply(&mut self, _: &str, _: Instant) -> Result<Option<String>> {
        let (Receive(reply), fail) = self.next() else {
            panic!("unexpected read")
        };
        if fail {
            return Ok(Some("ERR FOTA Verification".into()));
        }
        Ok((!reply.is_empty()).then_some(reply))
    }
    fn approve(&mut self, _: &str, _: Instant) -> Result<String> {
        let (Approve(answer), fail) = self.next() else {
            panic!("unexpected approval")
        };
        Ok(if fail { "NO".into() } else { answer })
    }
    fn reconnect(&mut self, _: Instant) -> Result<()> {
        let (event, fail) = self.next();
        assert_eq!(event, Usb);
        ensure!(!fail, "USB timeout");
        Ok(())
    }
}

fn fixture() -> (Package, Script) {
    let data: Vec<_> = (0..2056).map(|i| i as u8).collect();
    let hash = sha256(&data);
    let recv = format!("FOTA RECV CONFIRM 2056 {hash}");
    let mut events = vec![
        Send("PING".into()),
        Receive("PONG".into()),
        Send("VER".into()),
        Receive(format!("FOTA-TEST-A BETA0002/BETA0905 fw={PREFIX}")),
        Send(format!("FOTA RECV 2056 {hash}")),
        Receive(RECEIVE.into()),
        Approve(recv.clone()),
        Send(recv),
    ];
    for chunk in data.chunks(128) {
        events.extend([
            Receive("READY HEX".into()),
            Send(format!("HEX {}", hex(chunk))),
        ]);
    }
    events.extend([
        Receive("STAGED FOTA VERIFY".into()),
        Send("FOTA VERIFY".into()),
        Receive("VERIFIED #104=0, FOTA COMMIT within 30s".into()),
        Send("FOTA COMMIT".into()),
        Receive(COMMIT.into()),
        Approve("FOTA COMMIT CONFIRM".into()),
        Send("FOTA COMMIT CONFIRM".into()),
        Receive("#105=0 installation unknown, FOTA REBOOT within 30s".into()),
        Send("FOTA REBOOT".into()),
        Receive(REBOOT.into()),
        Approve("FOTA REBOOT CONFIRM".into()),
        Send("FOTA REBOOT CONFIRM".into()),
        Usb,
        Send("PING".into()),
        Receive(String::new()),
        Send("PING".into()),
        Receive("PONG".into()),
        Send("VER".into()),
        Receive(format!("FOTA-TEST-B BETA0002/BETA0905 fw={PREFIX}")),
    ]);
    (
        Package {
            bytes: data,
            hash,
            manifest: None,
        },
        Script {
            events,
            at: 0,
            fault: None,
        },
    )
}

#[test]
fn local_code_is_per_prompt_and_never_sent_to_the_device() {
    let line = "037296 FOTA COMMIT CONFIRM\r\n";
    assert_eq!(
        local_answer(line, "037296 ").unwrap(),
        "FOTA COMMIT CONFIRM"
    );
    assert!(local_answer(line, "462915 ").is_err());
    assert!(local_answer("FOTA COMMIT CONFIRM", "037296 ").is_err());
}

#[test]
fn full_exchange_and_every_failure_boundary() {
    let (pkg, mut script) = fixture();
    transfer(&mut script, &pkg, LIMIT).unwrap();
    assert_eq!(script.at, script.events.len());
    for pos in 0..script.events.len() {
        script.at = 0;
        script.fault = Some(pos);
        assert!(transfer(&mut script, &pkg, LIMIT).is_err());
        assert_eq!(
            script.at,
            pos + 1,
            "continued after {:?}",
            script.events[pos]
        );
    }
}

#[test]
fn malformed_ack_timeout_stale_version_and_bad_confirmation() {
    for (match_text, replacement) in [
        ("READY HEX", ""),
        ("READY HEX", "READY HEX STAGED"),
        (STAGED, "READY HEX"),
        (VERIFIED, "VERIFIED #104=1, FOTA COMMIT within 30s"),
        (
            COMMITTED,
            "#105=1 installation unknown, FOTA REBOOT within 30s",
        ),
        (
            "FOTA-TEST-B",
            &format!("FOTA-TEST-A BETA0002/BETA0905 fw={PREFIX}"),
        ),
        (
            "FOTA-TEST-A",
            "FOTA-TEST-A BETA0002/BETA0905 fw=unavailable",
        ),
        ("FOTA RECV CONFIRM", "FOTA RECV CONFIRM 2056 invalid"),
        (
            "FOTA COMMIT CONFIRM",
            "FOTA COMMIT CONFIRM\nFOTA REBOOT CONFIRM",
        ),
    ] {
        let (pkg, mut script) = fixture();
        let (pos, event) = script
            .events
            .iter_mut()
            .enumerate()
            .find(|(_, e)| matches!(e, Receive(t) | Approve(t) if t.starts_with(match_text)))
            .unwrap();
        match event {
            Receive(text) | Approve(text) => *text = replacement.into(),
            _ => unreachable!(),
        }
        assert!(transfer(&mut script, &pkg, LIMIT).is_err());
        assert_eq!(script.at, pos + 1);
    }
}

#[test]
fn usb_cycle_requires_disappearance_then_return() {
    let mut events = [Some("original".into()), None, None, Some("returned".into())].into_iter();
    assert_eq!(
        cycle(Instant::now() + LIMIT, || events.next().context("missing")).unwrap(),
        "returned"
    );
    assert!(cycle(Instant::now(), || panic!("expired")).is_err());
    assert!(cycle(Instant::now() + LIMIT, || bail!("wrong device")).is_err());
}

#[test]
fn bounded_port3_frames_short_write_and_split_startup() {
    let mut out = Vec::new();
    write_line(&mut out, "PING").unwrap();
    assert_eq!(out, b"PING\n");
    assert!(write_line(&mut &mut [0u8; 3][..], "PING").is_err());
    let mut stream = b"Ready. VE"
        .as_slice()
        .chain(b"R\r\nPON".as_slice())
        .chain(b"G\r\n".as_slice());
    assert_eq!(
        read_line(&mut stream, true, Instant::now() + LIMIT)
            .unwrap()
            .as_deref(),
        Some("PONG")
    );
    for bad in [
        b"PONG\n".as_slice(),
        b"PONG\r\nPONG\r\n",
        b"PONG\0\r\n",
        &[b'x'; 513],
    ] {
        assert!(read_line(&mut &bad[..], true, Instant::now() + LIMIT).is_err());
    }
    assert!(
        read_line(&mut io::empty(), false, Instant::now())
            .unwrap()
            .is_none()
    );
}
