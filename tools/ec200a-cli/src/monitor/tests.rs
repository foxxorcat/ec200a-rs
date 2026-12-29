use super::*;
use crate::common::test_dir;
use clap::Parser;

#[test]
fn options_and_offline_guard() {
    let crate::Cli::Monitor(a) = crate::Args::try_parse_from(["cli", "monitor"])
        .unwrap()
        .command
    else {
        panic!()
    };
    assert_eq!(a.baud, 115200);
    assert!(a.port.is_none() && !a.reconnect);
    for args in [
        "monitor --baud 0",
        "monitor --port COM0",
        "monitor --port x",
    ] {
        assert!(
            crate::Args::try_parse_from(std::iter::once("cli").chain(args.split_whitespace()))
                .is_err()
        );
    }
    assert!(
        crate::Args::try_parse_from([
            "cli",
            "monitor",
            "--baud",
            "9600",
            "--port",
            if cfg!(windows) {
                "com7"
            } else {
                "/dev/ttyUSB7"
            },
            "--timestamps",
            "--reconnect",
            "--log",
            "out.txt"
        ])
        .is_ok()
    );
}
#[test]
fn split_crlf_prompt_and_millisecond_prefix() {
    let mut lines = Lines::default();
    let at = Some(Duration::from_millis(86_400_000 + 3723004));
    assert_eq!(
        lines.render(b"a\rb\r", at),
        b"[01:02:03.004] a\n[01:02:03.004] b\n"
    );
    assert_eq!(
        lines.render(b"\n\nx", at),
        b"[01:02:03.004] \n[01:02:03.004] x"
    );
    assert_eq!(lines.render(b"> ", Some(Duration::ZERO)), b"> ");
}
#[test]
fn rx_log_is_visible_before_close_and_matches_stdout() {
    let dir = test_dir("monitor");
    let path = dir.path().join("stream.log");
    let mut output = Output {
        console: Vec::new(),
        log: Some(File::create(&path).unwrap()),
        timestamps: false,
        lines: Lines::default(),
    };
    output.receive(b"abc\r").unwrap();
    output.receive(b"\nZ").unwrap();
    assert_eq!(output.console, b"abc\nZ");
    output.timestamps = true;
    output.receive(b"\nhello\n").unwrap();
    assert_eq!(std::fs::read(path).unwrap(), output.console);
    assert!(output.console.ends_with(b"] hello\n"));
}
#[cfg(windows)]
#[test]
fn reconnect_through_dump_pins_identity_and_rejects_ambiguity() {
    let d = |id: &str, name: &str| Device {
        id: format!(r"USB\VID_2C7C&PID_{id}\B"),
        name: name.into(),
    };
    let mut sel = Selector::default();
    let mut devs = vec![d("6005", "parent"), d("6005&MI_03", "AT (COM15)")];
    assert_eq!(sel.select(&devs, None).unwrap(), Link::Absent);
    devs.push(d("6005&MI_20", "REPL (COM19)"));
    assert_eq!(
        sel.select(&devs, None).unwrap(),
        Link::Ready("COM19".into())
    );
    assert_eq!(sel.select(&[], None).unwrap(), Link::Absent);
    let dump = [d("6000", "Dump (COM19)")];
    for port in [None, Some("COM19")] {
        assert_eq!(sel.select(&dump, port).unwrap(), Link::Dump);
    }
    assert!(DUMP_HINT.contains("ec200a-cli ramdump"));
    devs[2].name = "REPL (COM88)".into();
    assert_eq!(
        sel.select(&devs, None).unwrap(),
        Link::Ready("COM88".into())
    );
    devs[0].id.push('2');
    assert_eq!(sel.select(&devs, None).unwrap(), Link::Absent);
    devs.push(d("6005", "other"));
    assert!(sel.select(&devs, None).is_err());
    assert_eq!(
        sel.select(&devs, Some("COM88")).unwrap(),
        Link::Ready("COM88".into())
    );
}
#[test]
fn serial_timeout_is_idle_disconnect_drops_stale_tx() {
    #[derive(Default)]
    struct Fake {
        reads: usize,
        tx: Vec<u8>,
    }
    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.reads += 1;
            match self.reads {
                1..=4 => Err(io::ErrorKind::TimedOut.into()),
                5 => {
                    buf[..2].copy_from_slice(b"ok");
                    Ok(2)
                }
                _ => Err(io::ErrorKind::BrokenPipe.into()),
            }
        }
    }
    impl Write for Fake {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.tx.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let (tx, rx) = mpsc::sync_channel(10);
    input_lines(&b"offline\n"[..], &AtomicUsize::new(0), tx.clone());
    assert!(rx.try_recv().is_err());
    input_lines(&b"old\n"[..], &AtomicUsize::new(1), tx.clone());
    input_lines(&b" A \n\r\nB\r\nC\r"[..], &AtomicUsize::new(2), tx);
    let mut fake = Fake::default();
    let mut out = Output {
        console: Vec::new(),
        log: None,
        timestamps: false,
        lines: Lines::default(),
    };
    assert_eq!(
        pump(&mut fake, &mut out, &rx, 2).unwrap().unwrap().kind(),
        io::ErrorKind::BrokenPipe
    );
    assert_eq!(fake.tx, b" A \r\n\r\nB\r\nC\r\n");
    assert_eq!(out.console, b"ok");
}
