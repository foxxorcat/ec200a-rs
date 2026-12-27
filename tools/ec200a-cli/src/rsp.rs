//! Single-client read-only ARM Remote Serial Protocol.
use crate::{
    Result,
    dump::{Image, Regs, Task},
    hex,
};
use anyhow::{Context, ensure};
use std::{
    collections::BTreeMap,
    io::{self, BufReader, Read, Write},
};
const PACKET: usize = 4096;
fn register(k: &str) -> Option<usize> {
    match k {
        "PC" => Some(15),
        "LR" => Some(14),
        "SP" => Some(13),
        "CPSR" => Some(16),
        _ => k.strip_prefix('R')?.parse().ok().filter(|&v| v < 16),
    }
}
fn value(s: &str) -> Option<u32> {
    let d = s.strip_prefix("0X").unwrap_or(s);
    (d.len() <= 8).then(|| u32::from_str_radix(d, 16).ok())?
}
pub fn crash(text: &str) -> Result<Image> {
    let mut regs: Regs = [None; 17];
    let mut words = BTreeMap::new();
    let mut fatal = String::new();
    let mut ended = false;
    let mut generation = "unknown".to_owned();
    let mut len = "unknown".to_owned();
    for raw in text.lines() {
        let line = raw.to_ascii_uppercase();
        if let Some((_, header)) = line.split_once("CRASH GENERATION=") {
            let mut fields = header.split_ascii_whitespace();
            generation = fields.next().unwrap_or("unknown").into();
            len = fields
                .next()
                .and_then(|s| s.strip_prefix("TEXT_LEN="))
                .unwrap_or("unknown")
                .into();
            regs.fill(None);
            words.clear();
            fatal.clear();
            ended = false;
            continue;
        }
        if line.contains("CRASH NO RECORD") {
            ended = true;
            regs.fill(None);
            continue;
        }
        if ended {
            continue;
        }
        if let Some(i) = line.find("FATAL TEXT:") {
            fatal = raw[i + 11..].trim_start().to_owned();
            ended = true;
            continue;
        }
        if line.contains("CRASH NO FATAL TEXT") {
            ended = true;
            continue;
        }
        if let Some((_, row)) = line.split_once("[SP+")
            && let Some((offset, data)) = row.split_once(']')
        {
            let mut offset = value(offset).context("invalid stack offset")?;
            ensure!(offset % 4 == 0, "unaligned stack offset");
            for token in data.split_ascii_whitespace() {
                let digits = token.strip_prefix("0X").unwrap_or(token);
                if digits.len() != 8 {
                    break;
                }
                let Some(v) = value(token) else { break };
                ensure!(
                    words.insert(offset, v).is_none_or(|x| x == v),
                    "conflicting stack data"
                );
                offset = offset.checked_add(4).context("stack offset overflow")?;
            }
            continue;
        }
        for (i, _) in line.match_indices('=') {
            let k = line[..i]
                .trim_end()
                .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap();
            let s = line[i + 1..]
                .trim_start()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .next()
                .unwrap();
            if let (Some(idx), Some(v)) = (register(k), value(s)) {
                ensure!(
                    regs[idx].replace(v).is_none_or(|old| old == v),
                    "conflicting register {k}"
                );
            }
        }
    }
    ensure!(
        regs[13..=15].iter().all(Option::is_some),
        "need PC/LR/SP in the last CRASH record"
    );
    let sp = regs[13].unwrap();
    let mut img = Image {
        fatal,
        ..Default::default()
    };
    for (off, v) in words {
        ensure!(sp != 0 && sp.is_multiple_of(4), "invalid stack base");
        let addr = sp.checked_add(off).context("stack address overflow")?;
        for (i, b) in v.to_le_bytes().into_iter().enumerate() {
            img.sparse.insert(addr + i as u32, b);
        }
    }
    img.tasks.push(Task {
        label: "CRASH snapshot".into(),
        regs,
    });
    eprintln!(
        "CRASH generation={generation} text_len={len} stack={} B FATAL text: {:?}",
        img.sparse.len(),
        img.fatal
    );
    Ok(img)
}
fn xml() -> String {
    let mut s = String::from(
        r#"<?xml version="1.0"?><!DOCTYPE target SYSTEM "gdb-target.dtd"><target><architecture>arm</architecture><feature name="org.gnu.gdb.arm.core">"#,
    );
    for i in (0..16).chain([25]) {
        let (name, ty) = match i {
            13 => ("sp".into(), "data_ptr"),
            14 => ("lr".into(), "code_ptr"),
            15 => ("pc".into(), "code_ptr"),
            25 => ("cpsr".into(), "uint32"),
            _ => (format!("r{i}"), "uint32"),
        };
        s.push_str(&format!(
            r#"<reg name="{name}" bitsize="32" regnum="{i}" type="{ty}"/>"#
        ))
    }
    s + "</feature></target>"
}
fn pair(s: &str) -> Option<(u32, usize)> {
    let (a, n) = s.split_once(',')?;
    Some((
        u32::from_str_radix(a, 16).ok()?,
        usize::from_str_radix(n, 16).ok()?,
    ))
}
pub struct Session<'a> {
    img: &'a Image,
    selected: usize,
    cursor: usize,
}
impl<'a> Session<'a> {
    pub fn new(img: &'a Image) -> Self {
        Self {
            img,
            selected: 0,
            cursor: 0,
        }
    }
    fn reg(&self, i: usize) -> String {
        let regs = &self.img.tasks[self.selected].regs;
        let value = match i {
            0..=15 => regs[i],
            25 => regs[16],
            _ => None,
        };
        match value {
            Some(v) => hex(&v.to_le_bytes()),
            None => "xxxxxxxx".into(),
        }
    }
    fn memory(&self, addr: u32, n: usize) -> Option<String> {
        if n > PACKET / 2 {
            return None;
        }
        if !self.img.ddr.is_empty() {
            return self.img.read(addr, n).map(hex);
        }
        if addr < self.img.tasks[0].regs[13]? {
            return None;
        }
        let bytes: Option<Vec<u8>> = (0..n as u32)
            .map(|i| self.img.sparse.get(&addr.checked_add(i)?).copied())
            .collect();
        Some(hex(&bytes?))
    }
    pub fn reply(&mut self, cmd: &str) -> String {
        let tasks = &self.img.tasks;
        match cmd {
            "?" => return "T05thread:1;".into(),
            "qC" => return "QC1".into(),
            "qAttached" => return "1".into(),
            "D" | "D;1" => return "OK".into(),
            "g" => return (0..16).chain([25]).map(|i| self.reg(i)).collect(),
            "qfThreadInfo" | "qsThreadInfo" => {
                if cmd == "qfThreadInfo" {
                    self.cursor = 0
                }
                let start = self.cursor;
                self.cursor = (start + 128).min(tasks.len());
                if start == self.cursor {
                    return "l".into();
                }
                return format!(
                    "m{}",
                    (start + 1..=self.cursor)
                        .map(|i| format!("{i:x}"))
                        .collect::<Vec<_>>()
                        .join(",")
                );
            }
            _ => {}
        }
        if cmd.starts_with("qSupported") {
            return format!("PacketSize={PACKET:x};qXfer:features:read+");
        }
        if let Some((off, n)) = cmd
            .strip_prefix("qXfer:features:read:target.xml:")
            .and_then(pair)
        {
            let x = xml();
            let start = (off as usize).min(x.len());
            let end = (start + n.min(PACKET - 1)).min(x.len());
            return format!(
                "{}{}",
                if end == x.len() { "l" } else { "m" },
                &x[start..end]
            );
        }
        if let Some(i) = cmd
            .strip_prefix('p')
            .and_then(|s| usize::from_str_radix(s, 16).ok())
        {
            return self.reg(i);
        }
        if let Some(s) = cmd.strip_prefix('m') {
            return pair(s)
                .and_then(|(a, n)| self.memory(a, n))
                .unwrap_or_else(|| "E14".into());
        }
        for op in ["Hc", "Hg", "T", "qThreadExtraInfo,"] {
            if let Some(s) = cmd.strip_prefix(op) {
                let id = if op.starts_with('H') && matches!(s, "-1" | "0") {
                    1
                } else {
                    usize::from_str_radix(s, 16).unwrap_or(0)
                };
                if !(1..=tasks.len()).contains(&id) {
                    return "E01".into();
                }
                if op == "Hg" {
                    self.selected = id - 1
                }
                if op == "qThreadExtraInfo," {
                    return hex(tasks[id - 1].label.as_bytes());
                }
                return "OK".into();
            }
        }
        if [
            "M", "X", "P", "G", "Z", "z", "vFlash", "vCont;", "vRun", "vKill", "c", "s", "C", "S",
            "R", "qRcmd,",
        ]
        .iter()
        .any(|op| cmd.starts_with(op))
        {
            return "E01".into();
        }
        String::new()
    }
}
fn sum(b: &[u8]) -> u8 {
    b.iter().fold(0u8, |x, &v| x.wrapping_add(v))
}
fn packet(s: &str) -> String {
    format!("\x24{s}#{:02x}", sum(s.as_bytes()))
}
pub fn serve(img: &Image, reader: impl Read, mut out: impl Write) -> io::Result<()> {
    let mut session = Session::new(img);
    let mut last = String::new();
    let mut detached = false;
    let mut input = BufReader::new(reader).bytes();
    while let Some(c) = input.next().transpose()? {
        match c {
            b'-' => {}
            _ if detached => break,
            3 => last = packet(&session.reply("?")),
            b'$' => {
                let mut data = Vec::new();
                loop {
                    match input.next().transpose()? {
                        Some(b'#') => break,
                        Some(b) if data.len() < PACKET => data.push(b),
                        _ => return Ok(()),
                    }
                }
                let check = [
                    input.next().transpose()?.unwrap_or(0),
                    input.next().transpose()?.unwrap_or(0),
                ];
                if !check.eq_ignore_ascii_case(format!("{:02x}", sum(&data)).as_bytes()) {
                    out.write_all(b"-")?;
                    out.flush()?;
                    continue;
                }
                out.write_all(b"+")?;
                let cmd = String::from_utf8_lossy(&data);
                if cmd == "k" {
                    return out.flush();
                }
                last = packet(&session.reply(&cmd));
                detached = matches!(cmd.as_ref(), "D" | "D;1");
            }
            _ => continue,
        }
        out.write_all(last.as_bytes())?;
        out.flush()?;
    }
    Ok(())
}
