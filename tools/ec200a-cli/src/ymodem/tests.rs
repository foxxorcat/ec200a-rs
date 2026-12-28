use super::*;
use crate::common::{synthetic_fixture as fixture, test_dir};
use serde_json::{Value, json};
use std::collections::VecDeque;
fn block(n: u8, data: &[u8]) -> Vec<u8> {
    let mut b = vec![
        match data.len() {
            128 => 1,
            1024 => 2,
            _ => panic!(),
        },
        n,
        !n,
    ];
    b.extend(data);
    b.extend(crc16(data).to_be_bytes());
    b
}
fn head(name: &str, size: usize) -> Vec<u8> {
    let mut b = format!("{name}\0{size}").into_bytes();
    b.resize(128, 0);
    block(0, &b)
}
fn end() -> Vec<u8> {
    block(0, &[0; 128])
}
fn chunks(data: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let mut v = vec![];
    let mut pos = 0;
    let mut n = 1u8;
    while pos < data.len() {
        let left = data.len() - pos;
        let size = if left >= 1024 { 1024 } else { 128 };
        let take = size.min(left);
        let mut b = vec![0x1a; size];
        b[..take].copy_from_slice(&data[pos..pos + take]);
        v.push((ACK, block(n, &b)));
        pos += take;
        n = n.wrapping_add(1)
    }
    v.push((ACK, vec![4]));
    v
}
fn batch(path: &Path) -> Vec<(u8, Vec<u8>)> {
    let mut v = vec![];
    for i in [0, 2, 1] {
        let (file, size) = CORE[i];
        v.push((if i == 0 { C } else { ACK }, head(file, size)));
        v.extend(chunks(&fs::read(path.join(file)).unwrap()))
    }
    v.extend([(ACK, end()), (ACK, vec![])]);
    v
}
// One control byte must unlock exactly one scripted response. Fragment every
// packet and reject any extra C, response before the read, or redundant switch.
struct Sender {
    script: VecDeque<(u8, Vec<u8>)>,
    pending: io::Cursor<Vec<u8>>,
    timeout: u32,
}
impl Read for Sender {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = buf.len().min(171);
        match self.pending.read(&mut buf[..n])? {
            0 => Err(io::ErrorKind::TimedOut.into()),
            n => Ok(n),
        }
    }
}
impl Write for Sender {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let (code, b) = self.script.pop_front().unwrap();
        assert_eq!(buf, &[code]);
        assert_eq!(self.pending.position(), self.pending.get_ref().len() as u64);
        if code == C {
            assert_eq!(self.timeout, 15000)
        }
        // The only valid ACK before the timeout switch is an empty batch.
        if code == ACK && !self.script.is_empty() {
            assert!(matches!(self.timeout, 3000 | 4000))
        }
        self.pending = io::Cursor::new(b);
        Ok(1)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Port for Sender {
    fn block_timeout(&mut self, ms: u32) -> io::Result<()> {
        assert_eq!(self.timeout, 15000);
        self.timeout = ms;
        Ok(())
    }
}
fn sender(script: Vec<(u8, Vec<u8>)>) -> Sender {
    Sender {
        script: script.into(),
        pending: io::Cursor::new(vec![]),
        timeout: 15000,
    }
}
fn rx(script: Vec<(u8, Vec<u8>)>) -> Receiver<Sender> {
    Receiver::new(sender(script), 4).unwrap()
}
fn temp() -> tempfile::TempDir {
    test_dir("ymodem")
}
fn report(out: &Path) -> Value {
    serde_json::from_slice(&fs::read(out.join("manifest.json")).unwrap()).unwrap()
}
#[test]
fn full_batch() {
    let tmp = temp();
    let out = tmp.path().join("out");
    fixture(tmp.path(), 350);
    let mut r = Receiver::new(sender(batch(tmp.path())), 3).unwrap();
    let files = r.receive(&out).unwrap();
    assert_eq!(r.port.timeout, 3000);
    assert!(r.port.script.is_empty());
    assert_eq!((r.total, r.retries), (33587976, 0));
    let rows = [0, 2, 1].map(|i| {
        let (file, n) = CORE[i];
        let hash = sha256(&fs::read(tmp.path().join(file)).unwrap());
        json!({"source": file, "file": file, "declared": n, "expected": n,
            "payload": n.next_multiple_of(128), "saved": n, "sha256": hash})
    });
    let sum = Image::load(&out).unwrap().checksum;
    assert_eq!(
        report(&out),
        json!({"files": rows, "total":33587976, "retries":0,
        "ee_type":350, "checksum":sum, "warnings":[]})
    );
    assert!(
        Image::load(&out).unwrap().tasks[0]
            .label
            .ends_with("ASSERT handler")
    );
    for e in files {
        assert_eq!(
            e.sha256,
            sha256(&fs::read(tmp.path().join(&e.file)).unwrap())
        );
        assert_eq!(e.declared, e.saved)
    }
}
#[test]
fn bad_ee_after_transfer() {
    let tmp = temp();
    let out = tmp.path().join("out");
    fixture(tmp.path(), 450);
    fs::write(tmp.path().join(CORE[2].0), [0; 780]).unwrap();
    let mut r = rx(batch(tmp.path()));
    assert!(
        r.receive(&out)
            .err()
            .unwrap()
            .to_string()
            .contains("checksum")
    );
    assert!(r.port.script.is_empty());
    let doc = report(&out);
    assert!(doc["error"].as_str().unwrap().contains("checksum"));
    assert_eq!(doc["files"].as_array().unwrap().len(), 3);
    assert!(doc.get("ee_type").is_none());
}
#[test]
fn timeout_at_646() {
    let tmp = temp();
    let mut v = vec![(C, vec![]), (C, head("stall.bin", 647 * 1024))];
    for i in 1..=647 {
        let p = block(i as u8, &[i as u8; 1024]);
        v.push((ACK, p.clone()));
        if i == 646 {
            v.extend([(ACK, vec![]), (NAK, p)])
        }
    }
    v.extend([(ACK, vec![4]), (ACK, vec![]), (NAK, end()), (ACK, vec![])]);
    let mut r = rx(v);
    let files = r.batch(tmp.path()).unwrap();
    assert_eq!(r.port.timeout, 4000);
    assert!(r.port.script.is_empty());
    assert_eq!((r.retries, files[0].saved), (4, 647 * 1024));
    let b = fs::read(tmp.path().join("stall.bin")).unwrap();
    assert_eq!(&b[645 * 1024..], &[[0x86; 1024], [0x87; 1024]].concat());
    assert!(Receiver::new(sender(vec![]), 0).is_err());
}
#[test]
fn handshake() {
    assert_eq!(crc16(b"123456789"), 0x31c3);
    let tmp = temp();
    let h = head("com_errlog.bin", 2);
    let mut data = [0x1a; 128];
    data[0] = b'X';
    let p = block(1, &data);
    let mut inv = p.clone();
    inv[2] = 0;
    let mut crc = p.clone();
    *crc.last_mut().unwrap() ^= 1;
    let mut raw = [0x1a; 128];
    raw[..5].copy_from_slice(b"hello");
    let mut r = rx(vec![
        (C, vec![]),
        (C, h.clone()),
        (ACK, h.clone()),
        (ACK, inv),
        (NAK, crc),
        (NAK, p.clone()),
        (ACK, p.clone()),
        (ACK, vec![4]),
        (ACK, vec![4]),
        (ACK, h),
        (ACK, p.clone()),
        (ACK, vec![4]),
        (ACK, head("com_rti.bin", 0xa00000)),
        (ACK, p),
        (ACK, block(1, &raw)),
        (ACK, vec![4]),
        (ACK, end()),
        (ACK, vec![]),
    ]);
    let files = r.batch(tmp.path()).unwrap();
    assert!(r.port.script.is_empty());
    assert_eq!((files.len(), r.retries), (3, 6));
    assert!(files[2].expected.is_none());
    let rti = serde_json::to_value(&files[2]).unwrap();
    assert_eq!(rti.get("expected"), Some(&Value::Null));
    for f in ["com_errlog.bin", "com_errlog.2.bin"] {
        assert_eq!(fs::read(tmp.path().join(f)).unwrap(), b"X\x1a")
    }
    assert_eq!(
        fs::read(tmp.path().join("com_rti.bin")).unwrap(),
        [data, raw].concat()
    );
}
#[test]
fn callback_and_retransmit() {
    let tmp = temp();
    let mut v = vec![
        (C, head("com_IPCDump.bin", 0xa00000)),
        (ACK, block(2, &[0; 1024])),
        (NAK, vec![2, 1]),
        (NAK, block(1, &[0; 1024])),
    ];
    v.extend(chunks(&[0; 0x1008]).into_iter().skip(1));
    v.push((ACK, head("com_gbdump.bin", 0xa00000)));
    v.extend(chunks(&vec![0; 0x100000]));
    v.extend([(ACK, end()), (ACK, vec![])]);
    let mut r = rx(v);
    let files = r.batch(tmp.path()).unwrap();
    assert_eq!(
        (files[0].declared, files[0].saved, r.retries),
        (0xa00000, 0x1008, 2)
    );
    assert_eq!(files[1].saved, 0x100000);
    assert!(r.port.script.is_empty());
    assert_eq!(
        fs::read(tmp.path().join("com_IPCDump.bin")).unwrap(),
        vec![0; 0x1008]
    );
}
#[test]
fn rejects() {
    for name in [
        "", "..", "../out", "CON.bin", "COM1", "nul.A", "dir/exe", "x:y", "a.", "a\\b",
    ] {
        assert!(header(&head(name, 10)[3..131]).is_err())
    }
    for size in ["x", "-1", "536870912"] {
        assert!(header(format!("ok.bin\0{size}\0").as_bytes()).is_err())
    }
    let tmp = temp();
    let dir = tmp.path();
    let check = |script, why: &str| {
        assert!(
            rx(script)
                .batch(dir)
                .err()
                .unwrap()
                .to_string()
                .contains(why)
        )
    };
    check(vec![(C, vec![]); 10], "retry limit");
    check(vec![(C, head("tiny.bin", 1)), (ACK, vec![4])], "early EOT");
    assert!(
        rx(vec![])
            .receive(dir)
            .err()
            .unwrap()
            .to_string()
            .contains("empty output")
    );
    assert!(
        rx(vec![(C, end()), (ACK, vec![])])
            .receive(&dir.join("out"))
            .err()
            .unwrap()
            .to_string()
            .contains("missing")
    );
    check(
        vec![(C, head("bad.bin", 1)), (ACK, block(1, &[0; 128]))],
        "padding",
    );
    assert!(
        destination(
            "COM_DTCM.BIN",
            &mut HashSet::from(["com_dtcm.bin".to_owned()])
        )
        .is_err()
    );
}
#[cfg(windows)]
#[test]
fn port_filter() {
    let dev = |port, pid| Device {
        id: format!(r"USB\VID_2C7C&PID_{pid}\A"),
        name: format!("USB Port (COM{port})"),
    };
    let mut ports = vec![dev(19, 6005), dev(59, 6000)];
    assert_eq!(select(&ports, Some("COM19")).unwrap(), None);
    assert_eq!(select(&ports, None).unwrap().unwrap(), "COM59");
    ports.push(dev(99, 6000));
    assert!(select(&ports, None).is_err());
    assert_eq!(select(&ports, Some("com99")).unwrap().unwrap(), "COM99");
}
#[test]
fn disconnect_is_not_a_timeout() {
    struct Disconnect;
    impl Read for Disconnect {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
    assert_eq!(
        platform::read_serial(&mut Disconnect, &mut [0])
            .unwrap_err()
            .kind(),
        io::ErrorKind::BrokenPipe
    );
}
