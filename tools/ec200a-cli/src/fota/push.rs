//! One command at a time, matching tools/tests/fota_ab_probe. No alternative
//! reset path. A lost reply after #105 can mean the medium already changed.
use super::{Input, PREFIX, Package};
#[cfg(test)]
#[path = "push_tests.rs"]
mod tests;
use crate::{
    hex,
    platform::{self, NativePort},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    hash::{BuildHasher, RandomState},
    io::{self, IsTerminal, Write},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(clap::Args)]
pub struct Options {
    #[command(flatten)]
    input: Input,
    /// Require this port on the single detected MI_20 REPL.
    #[arg(long, value_parser = platform::parse_port)]
    port: Option<String>,
    /// Total seconds for USB disappearance, return, PING and VER after reboot.
    #[arg(long, default_value_t = 300, value_parser = clap::value_parser!(u32).range(1..=86400))]
    wait_secs: u32,
    /// Simulate all exchanges. No USB inventory, serial access or real confirmations.
    #[arg(long)]
    dry_run: bool,
}

const CHUNK: usize = 128;
const LIMIT: Duration = Duration::from_secs(30);
const RECEIVE: &str = "Replace staging file? Local operator must rule out any pending update \
    and use an independently authenticated official manifest for this SKU, \
    source, target and partitions. FOTA RECV CONFIRM <len> <sha256> within 30s";
const STAGED: &str = "STAGED FOTA VERIFY";
const VERIFIED: &str = "VERIFIED #104=0, FOTA COMMIT within 30s";
const COMMIT: &str = "Persistent write! Authenticated release, exclusive access, stable power, \
    backups and recovery ready? FOTA COMMIT CONFIRM within 30s";
const COMMITTED: &str = "#105=0 installation unknown, FOTA REBOOT within 30s";
const REBOOT: &str = "Reset! All I/O drained, stable power and recovery ready? \
    FOTA REBOOT CONFIRM within 30s";

trait Port {
    fn send(&mut self, line: &str) -> Result<()>;
    fn reply(&mut self, expected: &str, until: Instant) -> Result<Option<String>>;
    fn approve(&mut self, command: &str, until: Instant) -> Result<String>;
    fn reconnect(&mut self, until: Instant) -> Result<()>;
}

fn expect(port: &mut impl Port, expected: &str, until: Instant) -> Result<()> {
    let line = port
        .reply(expected, until)?
        .with_context(|| format!("timeout waiting for {expected}"))?;
    ensure!(
        line == expected && Instant::now() < until,
        "expected {expected:?}, received {line:?}"
    );
    Ok(())
}

fn confirm(port: &mut impl Port, prompt: &str, command: &str) -> Result<()> {
    let until = Instant::now() + LIMIT;
    expect(port, prompt, until)?;
    eprintln!("{prompt}");
    let answer = port.approve(command, until)?;
    ensure!(
        answer == command && Instant::now() < until,
        "confirmation refused or expired"
    );
    port.send(&answer)
}

fn identify(port: &mut impl Port, build: char, until: Instant) -> Result<()> {
    loop {
        let now = Instant::now();
        ensure!(now < until, "timeout waiting for PONG");
        port.send("PING")?;
        let next = until.min(now + Duration::from_secs(1));
        if let Some(line) = port.reply("PONG", next)? {
            ensure!(line == "PONG", "expected PONG, received {line:?}");
            break;
        }
    }
    ensure!(Instant::now() < until, "timeout before VER");
    port.send("VER")?;
    let version = format!("FOTA-TEST-{build} BETA0002/BETA0905 fw={PREFIX}");
    expect(port, &version, until.min(Instant::now() + LIMIT))?;
    println!("PONG, VER {version}");
    Ok(())
}

fn transfer(port: &mut impl Port, package: &Package, wait: Duration) -> Result<()> {
    identify(port, 'A', Instant::now() + LIMIT).context("source probe")?;
    let id = format!("{} {}", package.bytes.len(), package.hash);
    port.send(&format!("FOTA RECV {id}"))?;
    confirm(port, RECEIVE, &format!("FOTA RECV CONFIRM {id}"))?;
    // READY authorizes one block only. STAGED acknowledges the last block.
    for (index, chunk) in package.bytes.chunks(CHUNK).enumerate() {
        expect(port, "READY HEX", Instant::now() + LIMIT)
            .with_context(|| format!("before HEX block {}", index + 1))?;
        port.send(&format!("HEX {}", hex(chunk)))?;
    }
    expect(port, STAGED, Instant::now() + LIMIT)?;
    println!(
        "STAGED {} bytes in {} HEX blocks",
        package.bytes.len(),
        package.bytes.len().div_ceil(CHUNK)
    );
    port.send("FOTA VERIFY")?;
    expect(port, VERIFIED, Instant::now() + LIMIT)?;
    println!("{VERIFIED}");
    port.send("FOTA COMMIT")?;
    confirm(port, COMMIT, "FOTA COMMIT CONFIRM")?;
    expect(port, COMMITTED, Instant::now() + LIMIT)?;
    println!("{COMMITTED}");
    port.send("FOTA REBOOT")?;
    confirm(port, REBOOT, "FOTA REBOOT CONFIRM")?;
    // The probe deliberately enqueues no ACK before reset.
    let until = Instant::now() + wait;
    port.reconnect(until).context("USB re-enumeration")?;
    identify(port, 'B', until).context("target probe")
}

// A strict cycle requires an observed disappearance. A stale live port must
// never count as a reboot even if it could answer PING.
fn cycle(until: Instant, mut poll: impl FnMut() -> Result<Option<String>>) -> Result<String> {
    let mut gone = false;
    while Instant::now() < until {
        match poll()? {
            None => gone = true,
            Some(port) if gone => return Ok(port),
            Some(_) => (),
        }
    }
    bail!("USB timeout (disappearance observed={gone})")
}

struct Simulation;
impl Port for Simulation {
    fn send(&mut self, line: &str) -> Result<()> {
        if !line.starts_with("HEX ") {
            println!("[simulation] {line}");
        }
        Ok(())
    }
    fn reply(&mut self, expected: &str, _: Instant) -> Result<Option<String>> {
        Ok(Some(expected.into()))
    }
    fn approve(&mut self, command: &str, _: Instant) -> Result<String> {
        Ok(command.into())
    }
    fn reconnect(&mut self, until: Instant) -> Result<()> {
        let mut events = [None, Some("Port3".into())].into_iter();
        cycle(until, || {
            events.next().context("missing simulated USB event")
        })?;
        println!("[simulation] USB disconnected and re-enumerated");
        Ok(())
    }
}

struct Live {
    parent: String,
    port: Option<NativePort>,
}

fn target(parent: Option<&str>) -> Result<Option<(String, String)>> {
    let devices = platform::devices()?;
    ensure!(!devices.iter().any(|d| d.is_dump()), "Dump device detected");
    let mut parents = devices.iter().filter(|d| d.is_parent());
    let mut ports = devices.iter().filter(|d| d.is_repl());
    let pair = (parents.next(), ports.next());
    ensure!(
        parents.next().is_none() && ports.next().is_none(),
        "ambiguous Port3 target"
    );
    if let Some(device) = pair.0 {
        ensure!(
            parent.is_none_or(|id| id == device.id),
            "USB parent changed"
        );
        if let Some(port) = pair.1.and_then(|d| d.port()) {
            return Ok(Some((device.id.clone(), platform::parse_port(port)?)));
        }
    }
    Ok(None)
}

fn write_line(writer: &mut impl Write, line: &str) -> Result<()> {
    let data = format!("{line}\n");
    ensure!(
        writer.write(data.as_bytes())? == data.len(),
        "short Port3 write"
    );
    Ok(())
}

fn read_line(reader: &mut impl io::Read, ping: bool, until: Instant) -> Result<Option<String>> {
    let mut bytes = Vec::new();
    let mut buf = [0; 512];
    while Instant::now() < until {
        let n = platform::read_serial(reader, &mut buf)?;
        bytes.extend_from_slice(&buf[..n]);
        ensure!(bytes.len() <= 512, "oversize Port3 reply");
        if ping && bytes.starts_with(b"Ready. VER\r\n") {
            bytes.drain(..b"Ready. VER\r\n".len());
        }
        if bytes.contains(&b'\n') {
            let line = bytes
                .strip_suffix(b"\r\n")
                .context("malformed Port3 reply")?;
            ensure!(
                line.iter().all(|b| b.is_ascii_graphic() || *b == b' '),
                "multiple or malformed Port3 replies"
            );
            return Ok(Some(std::str::from_utf8(line)?.into()));
        }
    }
    ensure!(bytes.is_empty(), "incomplete Port3 reply");
    Ok(None)
}

fn local_answer(line: &str, prefix: &str) -> Result<String> {
    let answer = line
        .trim_end_matches(['\r', '\n'])
        .strip_prefix(prefix)
        .context("wrong local confirmation code")?;
    Ok(answer.into())
}

impl Port for Live {
    fn send(&mut self, line: &str) -> Result<()> {
        write_line(self.port.as_mut().context("offline")?, line)
    }
    fn reply(&mut self, expected: &str, until: Instant) -> Result<Option<String>> {
        read_line(
            self.port.as_mut().context("offline")?,
            expected == "PONG",
            until,
        )
    }
    fn approve(&mut self, command: &str, until: Instant) -> Result<String> {
        // A fresh local prefix after each prompt prevents a pasted sequence
        // from authorizing multiple steps. It is not release authentication.
        let code = RandomState::new().hash_one(command) % 1_000_000;
        let prefix = format!("{code:06} ");
        eprintln!(
            "Type {code:06} followed by a space and the full confirmation line. Use independently authenticated release data."
        );
        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut answer = String::new();
            let result = io::stdin().read_line(&mut answer).map(|_| answer);
            let _ = tx.send(result);
        });
        let line = rx
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .context("operator confirmation timeout")??;
        local_answer(&line, &prefix)
    }
    fn reconnect(&mut self, until: Instant) -> Result<()> {
        self.port.take();
        let port = cycle(until, || {
            thread::sleep(Duration::from_millis(250));
            Ok(target(Some(&self.parent))?.map(|(_, p)| p))
        })?;
        println!("Port3 re-enumerated: {port}");
        self.port = Some(platform::serial(&port, 100, false)?);
        Ok(())
    }
}

pub(super) fn run(options: Options) -> Result<()> {
    let package = Package::load(options.input)?;
    package.report(false)?;
    let wait = Duration::from_secs(options.wait_secs.into());
    if options.dry_run {
        println!(
            "DRY RUN (simulated Port3, wait={} s, no device access)",
            options.wait_secs
        );
        transfer(&mut Simulation, &package, wait)?;
        println!("DRY RUN PASS (simulation only)");
        return Ok(());
    }
    ensure!(
        io::stdin().is_terminal(),
        "live push requires an interactive local terminal"
    );
    let (parent, port) = target(None)?.context("expected a unique 2C7C:6005 MI_20 Port3")?;
    ensure!(options.port.is_none_or(|p| p == port), "wrong Port3");
    println!(
        "Port3 {port}. Authorized recoverable test units only. No pending update. Live writes and reboot require three separate confirmations."
    );
    let mut link = Live {
        parent,
        port: Some(platform::serial(&port, 100, false)?),
    };
    transfer(&mut link, &package, wait)
        .context("STOP. Preserve power and inspect state. Do not retry or reset automatically")?;
    println!(
        "Port3 returned FOTA-TEST-B. Independently check target identity, NV and application health."
    );
    Ok(())
}
