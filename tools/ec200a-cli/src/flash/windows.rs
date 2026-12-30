//! Windows-only engine verification, ConPTY download and REPL handoff.
#[cfg(test)]
use super::PROBE;
use super::{Options, cleanup, dry_run_pass, probe_directory};
#[path = "conpty.rs"]
mod conpty;
#[cfg(test)]
#[path = "tests.rs"]
mod tests;
use crate::{
    Path, PathBuf, create, env, fs, io,
    platform::{self, Device},
    sha256,
};
use anyhow::{Context, Result, bail, ensure};
use serialport::{ClearBuffer, SerialPort};
use std::{
    io::Write,
    thread,
    time::{Duration, Instant},
};
pub(crate) const ENGINE: &str = "13fc957a9d93305a51badafebbc52f7e414ba8997ddd67fc3c7b1545fa1388e3";
fn stage_engine(blf: &Path, stage: &Path, engine: &Path, bundled: bool) -> Result<PathBuf> {
    probe_directory(blf)?;
    // External overrides may need DLLs next to the executable.
    if !bundled {
        return Ok(engine.into());
    }
    let copy = stage.join("SWDConsole.exe");
    create(&copy, &fs::read(engine)?)?;
    ensure!(
        sha256(&fs::read(&copy)?) == ENGINE,
        "Staged SWDConsole hash mismatch"
    );
    detail!("Staged SWDConsole SHA256 OK: {}", copy.display());
    Ok(copy)
}

pub(super) fn engine(root: &Path, label: &str, a: &Options) -> Result<(PathBuf, bool)> {
    let timeout = a.timeout;
    let bundled = root.join("tools").join("swdconsole").join("SWDConsole.exe");
    let engine = if let Some(path) = &a.swd_console {
        std::path::absolute(path)?
    } else if bundled.is_file() {
        bundled.clone()
    } else if let Some(path) = env::var_os("EC200A_SWDCONSOLE") {
        std::path::absolute(path)?
    } else {
        bail!("missing SWDConsole.exe: run ec200a-cli init or specify --swd-console")
    };
    ensure!(
        engine
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
            && engine.is_file(),
        "missing engine {}",
        engine.display()
    );
    let builtin = bundled.is_file() && engine.canonicalize()? == bundled.canonicalize()?;
    ensure!(
        !a.probe_console || builtin,
        "the probe requires the bundled SWDConsole"
    );
    let hash = sha256(&fs::read(&engine)?);
    ensure!(
        !builtin || hash == ENGINE,
        "bundled SWDConsole hash mismatch"
    );
    detail!(
        "BETA0905 FULL BLF {label} timeout={timeout}s\nEngine: {} SHA256={hash}",
        engine.display()
    );
    Ok((engine, builtin))
}
pub(super) fn finish(
    root: &Path,
    stage: tempfile::TempDir,
    blf: &Path,
    engine: &Path,
    builtin: bool,
    a: &Options,
    label: &str,
) -> Result<()> {
    let timeout = a.timeout;
    let exe = stage_engine(blf, stage.path(), engine, builtin).context("preparing SWDConsole")?;
    detail!(
        "Command: \"{}\" -f \"{}\" -n 1 -t {timeout}",
        exe.display(),
        blf.display()
    );
    if a.dry_run {
        return dry_run_pass(stage, label);
    }
    if crate::output::json() {
        eprintln!("{}", super::plan::WARNING);
    }
    let result = download(root, &exe, blf, stage.path(), timeout, a);
    if let Err(e) = cleanup(stage) {
        result.with_context(|| format!("cleanup also failed: {e:#}"))?;
        return Err(e);
    }
    event!("Flash staging directory removed");
    result?;
    wait_repl(a.ping, a.monitor).context("checking REPL after download")
}

#[derive(Default)]
struct Inventory {
    parents: Vec<String>,
    ports: Vec<String>,
    download: Vec<String>,
    eligible: usize,
}
impl Inventory {
    fn from(devs: Vec<Device>) -> Self {
        let mut inv = Self::default();
        for d in devs {
            let id = d.id.to_ascii_uppercase();
            let name = d.name.to_ascii_uppercase();
            let key = d.usb_key();
            if key == "2C7C&PID_6005" {
                inv.parents.push(id.clone())
            }
            if key == "2C7C&PID_6005&MI_20"
                && let Some(p) = d.port()
            {
                inv.ports.push(p.to_ascii_uppercase())
            }
            let known = matches!(
                key,
                "1286&PID_8130"
                    | "1286&PID_8181"
                    | "1286&PID_812A"
                    | "2ECC&PID_3001"
                    | "2ECC&PID_3002"
                    | "2ECC&PID_3003"
            );
            if known
                && name
                    .strip_prefix("QUECTEL USB DOWNLOAD PORT")
                    .is_some_and(|s| s.is_empty() || s.starts_with([' ', '(']))
            {
                inv.eligible += 1
            }
            if known
                || matches!(key, "19D2&PID_1491" | "305A&PID_1413" | "2C7C&PID_6000")
                || [
                    "QUECTEL USB DOWNLOAD PORT",
                    "QUECTEL USB DUMP DEBUG PORT",
                    "WTPTP",
                    "OBM USB DEVICE",
                ]
                .iter()
                .any(|k| name.contains(k))
            {
                inv.download.push(id)
            }
        }
        inv
    }
    fn target(&self, skip: bool, port: Option<&str>) -> Result<&str> {
        if skip {
            ensure!(
                self.parents.is_empty()
                    && self.ports.is_empty()
                    && self.download.len() == 1
                    && self.eligible == 1,
                "--skip-boot requires exactly one Quectel download target"
            );
            return Ok(&self.download[0]);
        }
        ensure!(
            self.parents.len() == 1 && self.ports.len() == 1 && self.download.is_empty(),
            "expected a single 6005 target and MI_20 REPL, no other download or Dump device"
        );
        ensure!(
            port.is_none_or(|s| s.eq_ignore_ascii_case(&self.ports[0])),
            "wrong REPL port"
        );
        Ok(&self.ports[0])
    }
}
#[derive(Default)]
struct Progress {
    initialized: bool,
    attempted: bool,
    completed: bool,
    failure: Option<String>,
}
impl Progress {
    fn fail(&mut self, why: String) {
        if self.failure.is_none() {
            #[cfg(not(test))]
            let _ = writeln!(io::stderr(), "{why}");
            self.failure = Some(why)
        }
    }
    // Consume a ready edge at most once, even if opening/checking/writing fails.
    fn line(&mut self, line: &str, skip: bool) -> bool {
        let s = line.to_ascii_lowercase();
        if s.contains("dircetory have not written permission") {
            self.fail(format!("TIM output redirected: {line}"))
        } else if ["failed", "timeout", "invalid parameters", "error:"]
            .iter()
            .any(|v| s.contains(v))
        {
            self.fail(line.into())
        }
        let init = s.find("initializebl successfully");
        let prompt = s.find("please plug in usb device");
        let ordered = self.initialized || matches!((init,prompt), (Some(i), Some(p)) if i<p);
        self.initialized |= init.is_some();
        self.completed |= s.contains("download completed successfully");
        if !skip
            && !self.attempted
            && ordered
            && !self.completed
            && self.failure.is_none()
            && prompt.is_some()
        {
            self.attempted = true;
            true
        } else {
            false
        }
    }
    fn confirmed(&self, skip: bool, code: Option<i32>) -> bool {
        code == Some(0) && self.failure.is_none() && self.completed && (skip || self.attempted)
    }
    fn reason(&self, code: Option<i32>) -> &str {
        self.failure
            .as_deref()
            .unwrap_or(if code == Some(0) && !self.completed {
                "exit 0 without Download Completed successfully (possible timeout)"
            } else {
                "check exit code, BOOT and completion marker"
            })
    }
}
fn download(
    root: &Path,
    exe: &Path,
    blf: &Path,
    stage: &Path,
    timeout: u32,
    options: &Options,
) -> Result<()> {
    let skip = options.skip_boot;
    platform::check_download_tools().context("checking for conflicting download tools")?;
    event!("Download tool process check passed");
    let before =
        Inventory::from(platform::devices().context("enumerating USB devices before download")?);
    let target = if options.probe_console {
        ensure!(
            before.download.is_empty(),
            "download or Dump device present during probe"
        );
        event!("ConPTY probe: no download device, serial disabled");
        None
    } else {
        let target = before
            .target(skip, options.repl_port.as_deref())
            .context("selecting a unique download target")?;
        event!("Single target: {target}");
        (!skip).then_some(target)
    };
    let mut serial = target
        .map(|p| platform::serial(p, 1500, false))
        .transpose()
        .context("opening REPL before SWDConsole launch")?;
    let scratch = root.join("tools/scratch");
    fs::create_dir_all(&scratch)?;
    let (raw, path) = tempfile::Builder::new()
        .prefix("swd-")
        .suffix(".vt")
        .tempfile_in(scratch)?
        .keep()?;
    event!("Raw ConPTY log: {}", path.display());
    event!("Starting SWDConsole with ConPTY");
    let start = Instant::now();
    let limit = Duration::from_secs(timeout.min(15).into());
    let mut progress = Progress::default();
    let mut progress_out: Box<dyn Write> = if crate::output::json() {
        Box::new(io::sink())
    } else {
        Box::new(io::stdout())
    };
    let code = conpty::vendor(exe, blf, stage, timeout, raw, |child, event| {
        let elapsed = start.elapsed();
        if target.is_some() && !progress.attempted && elapsed >= limit {
            progress.fail("late ready marker, BOOT suppressed".into());
        }
        if elapsed.as_secs() > timeout as u64 + 10 {
            progress.fail("vendor timeout exceeded, waiting for exit".into());
        }
        if progress.failure.is_some() {
            serial.take();
        }
        let line = match event {
            conpty::Event::Text(line) => line,
            conpty::Event::Idle => return,
            conpty::Event::Error(e) => {
                progress.fail(format!("ConPTY I/O: {e}"));
                return;
            }
        };
        let _ = writeln!(
            progress_out,
            "[+{} ms] {}",
            elapsed.as_millis(),
            line.trim_end()
        );
        if !progress.line(&line, skip) {
            return;
        }
        let Some(target) = target else {
            let _ = writeln!(
                progress_out,
                "Probe observed ordered ready markers at +{} ms, no BOOT",
                elapsed.as_millis()
            );
            return;
        };
        let mut send = || -> Result<()> {
            let mut file = serial.take().context("no REPL")?;
            let now = Inventory::from(
                platform::devices().context("enumerating USB devices before BOOT")?,
            );
            now.target(false, Some(target))
                .context("rechecking the REPL target before BOOT")?;
            ensure!(
                now.parents == before.parents
                    && !child.exited().context("checking SWDConsole before BOOT")?
                    && start.elapsed() < limit,
                "target changed or engine no longer ready"
            );
            ensure!(
                file.write(b"BOOT\r\n").context("writing BOOT to REPL")? == 6,
                "short BOOT write"
            );
            file.flush().context("flushing BOOT to REPL")?;
            Ok(())
        };
        if let Err(e) = send() {
            progress.fail(format!("{e:#}"));
        } else {
            let _ = writeln!(progress_out, "Sent one BOOT to {target}");
        }
    })
    .with_context(|| format!("running SWDConsole with ConPTY at {}", exe.display()))?;
    event!(
        "ConPTY EOF, reader joined at +{} ms",
        start.elapsed().as_millis()
    );
    let code = Some(code);
    event!("SWDConsole exit={code:?}, completed={}", progress.completed);
    ensure!(
        progress.confirmed(skip, code) && !options.probe_console,
        "Download unconfirmed. No retry. {}",
        progress.reason(code)
    );
    Ok(())
}
fn wait_repl(ping: bool, monitor: bool) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(60) {
        thread::sleep(Duration::from_millis(750));
        let inv =
            Inventory::from(platform::devices().context("enumerating USB devices after download")?);
        ensure!(
            inv.parents.len() <= 1
                && inv.ports.len() <= 1
                && inv.download.len() <= 1
                && (inv.download.is_empty() || inv.parents.is_empty()),
            "multiple targets after download"
        );
        if let Ok(port) = inv.target(false, None) {
            event!("REPL enumerated: {port}");
            if !ping && !monitor {
                return Ok(());
            }
            let mut f =
                platform::serial(port, 100, false).context("opening REPL after download")?;
            let mut pending = Vec::new();
            if ping {
                f.clear(ClearBuffer::Input)
                    .context("clearing REPL input before PING")?;
                let start = Instant::now();
                let attempts = ping_repl(&mut f, || start.elapsed(), &mut pending)?;
                event!(
                    "PING PASS attempts={attempts} elapsed={} ms",
                    start.elapsed().as_millis()
                );
            }
            if monitor {
                return crate::monitor::take_over(port, f, &pending);
            }
            return Ok(());
        }
    }
    bail!("no REPL in 60 s, do not automatically reflash")
}

// The USB interface can enumerate before the app starts consuming commands.
// Retry only PING, on the same open handle. Never re-enter the download path.
fn ping_repl(
    port: &mut (impl io::Read + Write),
    mut elapsed: impl FnMut() -> Duration,
    pending: &mut Vec<u8>,
) -> Result<u32> {
    const LIMIT: Duration = Duration::from_secs(30);
    const TAIL: usize = 512;
    let mut next = Duration::ZERO;
    let mut attempts = 0;
    let mut tail = Vec::with_capacity(TAIL * 2);
    let mut buf = [0; TAIL];
    let mut line = Vec::new();
    loop {
        let now = elapsed();
        if now >= LIMIT {
            bail!(
                "no PONG in 30 s ({attempts} PINGs), REPL RX tail: {:?}",
                String::from_utf8_lossy(&tail)
            );
        }
        if now >= next {
            ensure!(
                port.write(b"PING\r\n").context("writing PING to REPL")? == 6,
                "short PING write"
            );
            attempts += 1;
            next = now + Duration::from_secs(1);
        }
        let n = platform::read_serial(port, &mut buf).context("reading PONG from REPL")?;
        for (index, &byte) in buf[..n].iter().enumerate() {
            if matches!(byte, b'\r' | b'\n') {
                // All four REPL apps terminate their replies. periph_demo prefixes the tag.
                if matches!(line.as_slice(), b"PONG" | b"PING: PONG") {
                    let rest = &buf[index + 1..n];
                    pending.extend_from_slice(if byte == b'\r' {
                        rest.strip_prefix(b"\n").unwrap_or(rest)
                    } else {
                        rest
                    });
                    return Ok(attempts);
                }
                line.clear();
            } else if line.len() <= b"PING: PONG".len() {
                // Keep one extra byte so an overlong line cannot match a prefix.
                line.push(byte);
            }
        }
        tail.extend_from_slice(&buf[..n]);
        tail.drain(..tail.len().saturating_sub(TAIL));
    }
}
