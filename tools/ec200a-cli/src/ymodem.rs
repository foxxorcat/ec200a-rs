//! BETA0905 ACK-driven YModem. A second C after a header would desynchronize
//! this sender. Complete the batch before reading it back for validation.
use crate::{
    Args, Path, Result, create,
    dump::{CORE, Image},
    fs, io, safe_name, sha256,
    windows::{self, Device},
};
use std::{
    collections::HashSet,
    io::{Read, Write},
    time::{Duration, Instant},
};
#[cfg(test)]
mod tests;
const C: u8 = 67;
const ACK: u8 = 6;
const NAK: u8 = 21;
const MAX_FILE: usize = 64 << 20;
fn select(devices: &[Device], requested: Option<&str>) -> Result<Option<String>> {
    let mut matched = None;
    for d in devices {
        if d.id.starts_with("USB\\VID_2C7C&PID_6000\\")
            && let Some(port) = d.port()
            && requested.is_none_or(|p| p.eq_ignore_ascii_case(port))
        {
            ensure!(matched.is_none(), "multiple Dump ports, use --port");
            matched = Some(port.to_ascii_uppercase());
        }
    }
    Ok(matched)
}
pub fn run(a: Args) -> Result<()> {
    let requested = a.get("--port");
    ensure!(
        requested.is_none_or(windows::valid_port),
        "invalid COM port"
    );
    let wait = Duration::from_secs(a.seconds("--wait", 0)?.into());
    let timeout = a.seconds("--timeout", 5)?;
    let block = a.seconds("--block-timeout", 4)?;
    let out = Path::new(a.need("--out")?);
    empty(out)?;
    let start = Instant::now();
    let port = loop {
        if let Some(p) = select(&windows::devices()?, requested)? {
            break p;
        }
        ensure!(start.elapsed() < wait, "no matching 2C7C:6000 Dump port");
        std::thread::sleep(Duration::from_millis(250));
    };
    eprintln!("Opening {port} (2C7C:6000)");
    let mut rx = Receiver::new(windows::serial(&port, timeout * 1000, true)?, block)?;
    let files = rx.receive(out)?;
    println!(
        "{} files, {} bytes, retries={}, EE OK",
        files.len(),
        rx.total,
        rx.retries
    );
    Ok(())
}
fn empty(dir: &Path) -> Result<()> {
    if dir.try_exists()? {
        ensure!(
            windows::ordinary_directory(dir)? && fs::read_dir(dir)?.next().is_none(),
            "expected empty output directory"
        );
    }
    Ok(())
}
fn header(b: &[u8]) -> Result<(&str, usize)> {
    let mut parts = b.splitn(3, |&v| v == 0);
    let name = std::str::from_utf8(parts.next().unwrap())?;
    ensure!(
        name.len() <= 96 && safe_name(name),
        "unsafe or missing filename"
    );
    let digits = std::str::from_utf8(parts.next().ok_or("missing length")?)?;
    ensure!(
        parts.next().is_some()
            && (1..=10).contains(&digits.len())
            && digits.bytes().all(|c| c.is_ascii_digit()),
        "invalid length"
    );
    let size = digits.parse()?;
    ensure!(size <= MAX_FILE, "file size limit");
    Ok((name, size))
}
fn destination(name: &str, used: &mut HashSet<String>) -> Result<String> {
    if used.insert(name.to_ascii_lowercase()) {
        return Ok(name.to_owned());
    }
    ensure!(
        !CORE.iter().any(|(s, _)| s.eq_ignore_ascii_case(name)),
        "duplicate core file {name}"
    );
    let i = name.rfind('.').unwrap_or(name.len());
    let (stem, suffix) = name.split_at(i);
    for n in 2.. {
        let s = format!("{stem}.{n}{suffix}");
        if used.insert(s.to_ascii_lowercase()) {
            return Ok(s);
        }
    }
    unreachable!()
}
fn crc16(data: &[u8]) -> u16 {
    let mut v = 0u16;
    for &b in data {
        v ^= (b as u16) << 8;
        for _ in 0..8 {
            v = (v << 1) ^ if v & 0x8000 != 0 { 0x1021 } else { 0 }
        }
    }
    v
}
trait Port: Read + Write {
    fn block_timeout(&mut self, ms: u32) -> io::Result<()>;
}
impl Port for fs::File {
    fn block_timeout(&mut self, ms: u32) -> io::Result<()> {
        windows::timeout(self, ms)
    }
}
#[derive(PartialEq)]
struct Packet(u8, Vec<u8>);
enum Frame {
    Data(Packet),
    End,
    Timeout,
    Bad,
}
fn read_frame(p: &mut impl Port) -> io::Result<Frame> {
    let mut marker = [0];
    if p.read(&mut marker)? == 0 {
        return Ok(Frame::Timeout);
    }
    let size = match marker[0] {
        1 => 128,
        2 => 1024,
        4 => return Ok(Frame::End),
        _ => return Ok(Frame::Bad),
    };
    let mut buf = [0; 1028];
    let mut have = 0;
    while have < size + 4 {
        let n = p.read(&mut buf[have..size + 4])?;
        if n == 0 {
            return Ok(Frame::Bad);
        }
        have += n;
    }
    let data = &buf[2..size + 2];
    if buf[0] ^ buf[1] != 255 || crc16(data).to_be_bytes() != buf[size + 2..size + 4] {
        return Ok(Frame::Bad);
    }
    Ok(Frame::Data(Packet(buf[0], data.to_vec())))
}
struct Entry {
    source: String,
    file: String,
    declared: usize,
    expected: Option<usize>,
    payload: usize,
    saved: usize,
}
struct Receiver<P> {
    port: P,
    block_ms: u32,
    total: usize,
    retries: usize,
}
impl<P: Port> Receiver<P> {
    fn new(port: P, seconds: u32) -> Result<Self> {
        ensure!((1..=86400).contains(&seconds), "invalid block timeout");
        Ok(Self {
            port,
            block_ms: seconds * 1000,
            total: 0,
            retries: 0,
        })
    }
    fn send(&mut self, v: u8) -> Result<()> {
        ensure!(self.port.write(&[v])? == 1, "short control write");
        Ok(())
    }
    fn get(&mut self, prev: Option<&Packet>, first: bool, raw: bool) -> Result<Option<Packet>> {
        let seq = prev.map_or(0, |p| p.0.wrapping_add(1));
        for attempt in 0..=9 {
            let response = match read_frame(&mut self.port)? {
                Frame::End if prev.is_some() => return Ok(None),
                Frame::End if !first => ACK,
                Frame::Timeout if first => C,
                Frame::Data(p) if p.0 == seq || (raw && prev.is_some_and(|b| p.0 == b.0)) => {
                    return Ok(Some(p));
                }
                Frame::Data(p) if prev == Some(&p) => ACK,
                _ => NAK,
            };
            ensure!(attempt < 9, "retry limit at sequence {seq}");
            self.retries += 1;
            self.send(response)?;
        }
        unreachable!()
    }
    fn file(
        &mut self,
        out: &Path,
        mut prev: Packet,
        file: String,
        declared: usize,
        source: String,
    ) -> Result<Entry> {
        // 0x0676CAAC announces the same placeholder for all callback writes.
        let expected = match (declared, source.to_ascii_lowercase().as_str()) {
            (0xa00000, "com_ipcdump.bin") => Some(0x1008),
            (0xa00000, "com_gbdump.bin") => Some(0x100000),
            (0xa00000, "com_rti.bin") => None,
            _ => Some(declared),
        };
        let partial = out.join(format!("{file}.part"));
        let mut f = fs::File::create_new(&partial)?;
        let (mut saved, mut payload) = (0, 0);
        self.send(ACK)?;
        while let Some(pkt) = self.get(Some(&prev), false, expected.is_none() && payload != 0)? {
            let mut data = &pkt.1[..];
            payload += data.len();
            if let Some(size) = expected {
                ensure!(saved < size, "{file}: extra block");
                let n = (size - saved).min(data.len());
                ensure!(
                    data[n..].iter().all(|&b| b == 0x1a),
                    "{file}: invalid padding"
                );
                data = &data[..n];
            }
            saved += data.len();
            ensure!(
                saved <= MAX_FILE && self.total + saved <= 128 << 20,
                "batch limit"
            );
            f.write_all(data)?;
            prev = pkt;
            self.send(ACK)?;
        }
        ensure!(
            expected.is_none_or(|n| n == saved),
            "{file}: early EOT ({saved}/{expected:?})"
        );
        let path = out.join(&file);
        ensure!(
            f.metadata()?.len() == saved as u64 && !path.try_exists()?,
            "output size or name conflict"
        );
        drop(f);
        fs::rename(partial, path)?;
        self.total += saved;
        self.send(ACK)?;
        Ok(Entry {
            source,
            file,
            declared,
            expected,
            payload,
            saved,
        })
    }
    fn batch(&mut self, out: &Path) -> Result<Vec<Entry>> {
        let mut files = vec![];
        let mut used = HashSet::from(["manifest.json".to_owned()]);
        self.send(C)?;
        loop {
            let head = self
                .get(None, files.is_empty(), false)?
                .ok_or("missing header")?;
            ensure!(head.1.len() == 128, "expected SOH header");
            if head.1.iter().all(|&b| b == 0) {
                self.send(ACK)?;
                return Ok(files);
            }
            ensure!(files.len() < 128, "too many files");
            let (src, n) = header(&head.1)?;
            let file = destination(src, &mut used)?;
            let name = src.to_owned();
            if files.is_empty() {
                self.port.block_timeout(self.block_ms)?
            }
            eprintln!("{name} -> {file} header={n}");
            files.push(self.file(out, head, file, n, name)?);
        }
    }
    fn receive(&mut self, out: &Path) -> Result<Vec<Entry>> {
        fs::create_dir_all(out)?;
        empty(out)?;
        let files = self.batch(out)?;
        // Delay disk readback and CNG hashing until the final ACK is on the wire.
        let mut rows = Vec::new();
        let mut verify = || -> Result<Image> {
            for e in &files {
                let bytes = fs::read(out.join(&e.file))?;
                ensure!(bytes.len() == e.saved, "batch size mismatch");
                let expected = e
                    .expected
                    .map_or_else(|| "null".to_owned(), |v| v.to_string());
                rows.push(format!(
                    concat!(
                        r#"    {{"source": {}, "file": {}, "declared": {}, "expected": {}, "#,
                        r#""payload": {}, "saved": {}, "sha256": "{}"}}"#
                    ),
                    quote(&e.source),
                    quote(&e.file),
                    e.declared,
                    expected,
                    e.payload,
                    e.saved,
                    sha256(&bytes)?
                ));
            }
            for (name, size) in CORE {
                ensure!(
                    files
                        .iter()
                        .any(|e| e.file.eq_ignore_ascii_case(name) && e.saved == size),
                    "missing or wrong-sized {name}"
                );
            }
            Image::load(out)
        };
        let result = verify();
        let extra = match &result {
            Ok(img) => {
                let mut warnings = img.warnings.clone();
                if files.iter().any(|e| e.expected.is_none()) {
                    warnings.push("RTI kept with padding, logical fragment lengths unknown".into())
                }
                for w in &warnings {
                    eprintln!("WARNING: {w}")
                }
                println!("EE type={} checksum={:#06x}", img.kind, img.checksum);
                format!(
                    r#""ee_type": {}, "checksum": {}, "warnings": [{}]"#,
                    img.kind,
                    img.checksum,
                    warnings
                        .iter()
                        .map(|w| quote(w))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            Err(e) => format!("\"error\": {}", quote(&e.to_string())),
        };
        let manifest = format!(
            "{{\n  \"files\": [\n{}\n  ],\n  \"total\": {}, \"retries\": {},\n  {extra}\n}}\n",
            rows.join(",\n"),
            self.total,
            self.retries
        );
        create(&out.join("manifest.json"), manifest.as_bytes())?;
        result?;
        Ok(files)
    }
}
fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
