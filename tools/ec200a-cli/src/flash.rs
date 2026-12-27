//! Full BLF download via the existing vendor engine. All live I/O is below run's dry-run return.
mod plan;
#[cfg(test)]
mod tests;
use crate::{
    Path, PathBuf, create, env, fs, io, root, scratch, sha256,
    windows::{self, Device},
};
use anyhow::{Context, Result, bail, ensure};
use serialport::{ClearBuffer, SerialPort};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
const ENGINE: &str = "13fc957a9d93305a51badafebbc52f7e414ba8997ddd67fc3c7b1545fa1388e3";
const PROBE: &str = "marvellswd_testfile";
fn stage_engine(blf: &Path, stage: &Path, engine: &Path, bundled: bool) -> Result<PathBuf> {
    let probe = blf.parent().unwrap().join(PROBE);
    let f = fs::OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&probe)?;
    drop(f);
    fs::remove_file(&probe)?;
    println!(
        "BLF directory probe OK ({} characters)",
        probe.to_string_lossy().encode_utf16().count()
    );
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
    println!("Staged SWDConsole SHA256 OK: {}", copy.display());
    Ok(copy)
}
#[derive(clap::Args)]
pub struct Options {
    #[arg(long, value_parser=["bringup", "embassy_demo", "os_demo", "net_demo", "periph_demo"])]
    app: String,
    /// Run tools/build.ps1 before checking the package.
    #[arg(long)]
    build: bool,
    /// Validate and stage only. No USB enumeration, serial I/O or engine launch.
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Require this MI_20 REPL port on the single detected device.
    #[arg(long, conflicts_with = "skip_boot", value_parser = windows::parse_port, value_name = "COMx")]
    repl_port: Option<String>,
    /// Override the bundled SWDConsole.exe.
    #[arg(long, value_name = "PATH")]
    swd_console: Option<PathBuf>,
    /// Vendor download timeout. An active burn is never killed.
    #[arg(long, default_value_t = 180, value_parser = clap::value_parser!(u32).range(1..=86400), value_name = "SEC")]
    pub(crate) timeout: u32,
    /// Require a single target already in download mode.
    #[arg(long)]
    skip_boot: bool,
    /// Check REPL after re-enumeration (except bringup).
    #[arg(long)]
    ping: bool,
}

fn cleanup(stage: tempfile::TempDir) -> Result<()> {
    if !windows::ordinary_directory(stage.path())? {
        bail!("staging directory replaced: {}", stage.keep().display());
    }
    stage.close().context("clean up flash staging directory")
}

pub fn run(a: Options) -> Result<()> {
    let app = a.app.as_str();
    let timeout = a.timeout;
    ensure!(!a.ping || app != "bringup", "bringup does not support PING");
    let root = root()?;
    if a.build {
        ensure!(
            Command::new("pwsh")
                .current_dir(&root)
                .args(["-NoProfile", "-File", "tools/build.ps1", "-App", app])
                .status()?
                .success(),
            "build failed"
        );
    }
    let bundled = root.join("tools").join("swdconsole").join("SWDConsole.exe");
    let engine = if let Some(path) = a.swd_console {
        std::path::absolute(path)?
    } else if bundled.is_file() {
        bundled.clone()
    } else if let Some(path) = env::var_os("EC200A_SWDCONSOLE") {
        std::path::absolute(path)?
    } else {
        PathBuf::from(r"E:\串口调试工具\QPYcom_V4.2.0\exes\blf_tools\SWDConsole.exe")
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
    let hash = sha256(&fs::read(&engine)?);
    ensure!(
        !builtin || hash == ENGINE,
        "bundled SWDConsole hash mismatch"
    );
    println!(
        "BETA0905 FULL BLF app={app} timeout={timeout}s\nEngine: {} SHA256={hash}",
        engine.display()
    );
    let stage = tempfile::Builder::new()
        .prefix("ec200a-flash-")
        .tempdir()
        .or_else(|e| {
            eprintln!("TEMP unavailable ({e}), staging in tools/scratch");
            scratch(&root, "fw-")
        })?;
    let blf = plan::stage(&root, app, stage.path()).context("checking package and erase plan")?;
    let exe = stage_engine(&blf, stage.path(), &engine, builtin).context("preparing SWDConsole")?;
    println!(
        "Command: \"{}\" -f \"{}\" -n 1 -t {timeout}",
        exe.display(),
        blf.display()
    );
    if a.dry_run {
        cleanup(stage)?;
        println!("DRY RUN PASS app={app} (offline only)");
        return Ok(());
    }
    download(
        &exe,
        &blf,
        stage.path(),
        timeout,
        a.skip_boot,
        a.repl_port.as_deref(),
    )?;
    cleanup(stage)?;
    println!("Flash staging directory removed");
    wait_repl(a.ping).context("checking REPL after download")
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
            let key = id
                .strip_prefix("USB\\VID_")
                .and_then(|s| s.split_once('\\'))
                .map_or("", |(k, _)| k);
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
        self.initialized |= s.contains("initializebl successfully");
        self.completed |= s.contains("download completed successfully");
        if !skip
            && !self.attempted
            && self.initialized
            && !self.completed
            && self.failure.is_none()
            && s.contains("please plug in usb device")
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
}
fn drain(stream: impl Read + Send + 'static, tx: mpsc::Sender<io::Result<Vec<u8>>>) {
    thread::spawn(move || {
        for line in BufReader::new(stream).split(b'\n') {
            let stop = line.is_err();
            if tx.send(line).is_err() || stop {
                break;
            }
        }
    });
}
fn download(
    exe: &Path,
    blf: &Path,
    stage: &Path,
    timeout: u32,
    skip: bool,
    port: Option<&str>,
) -> Result<()> {
    windows::check_download_tools().context("checking for conflicting download tools")?;
    println!("Download tool process check passed");
    let before =
        Inventory::from(windows::devices().context("enumerating USB devices before download")?);
    let target = before
        .target(skip, port)
        .context("selecting a unique download target")?;
    println!("Single target: {target}");
    let mut serial = if skip {
        None
    } else {
        Some(
            windows::serial(target, 1500, false)
                .context("opening REPL before SWDConsole launch")?,
        )
    };
    let mut child = Command::new(exe)
        .creation_flags(0x08000000) // CREATE_NO_WINDOW, keep both redirected streams
        .current_dir(stage)
        .arg("-f")
        .arg(blf)
        .args(["-n", "1", "-t", &timeout.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting SWDConsole at {}", exe.display()))?;
    let start = Instant::now();
    let limit = Duration::from_secs(timeout.min(15).into());
    let (tx, rx) = mpsc::channel();
    drain(child.stdout.take().unwrap(), tx.clone());
    drain(child.stderr.take().unwrap(), tx);
    let mut progress = Progress::default();
    // Keep draining both pipes on every failure, never kill an active burn or release its stage.
    loop {
        if !skip && !progress.attempted && start.elapsed() >= limit {
            progress.fail("late ready marker, BOOT suppressed".into());
            serial.take();
        }
        if start.elapsed().as_secs() > timeout as u64 + 10 && progress.failure.is_none() {
            progress.fail("vendor timeout exceeded, waiting for exit".into());
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(bytes)) => {
                let line = String::from_utf8_lossy(&bytes);
                let _ = writeln!(io::stdout(), "{}", line.trim_end());
                if progress.line(&line, skip) {
                    let mut send = || -> Result<()> {
                        let mut file = serial.take().context("no REPL")?;
                        let now = Inventory::from(
                            windows::devices().context("enumerating USB devices before BOOT")?,
                        );
                        now.target(false, Some(target))
                            .context("rechecking the REPL target before BOOT")?;
                        ensure!(
                            now.parents == before.parents
                                && child
                                    .try_wait()
                                    .context("checking SWDConsole before BOOT")?
                                    .is_none()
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
                        progress.fail(format!("{e:#}"))
                    } else {
                        let _ = writeln!(io::stdout(), "Sent one BOOT to {target}");
                    }
                }
            }
            Ok(Err(e)) => progress.fail(format!("reading SWDConsole output: {e}")),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    let code = child
        .wait()
        .context("waiting for SWDConsole to exit")?
        .code();
    println!("SWDConsole exit={code:?}, completed={}", progress.completed);
    ensure!(
        progress.confirmed(skip, code),
        "Download unconfirmed. No retry. {}",
        progress
            .failure
            .as_deref()
            .unwrap_or("missing success marker or nonzero exit")
    );
    Ok(())
}
fn wait_repl(ping: bool) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(60) {
        thread::sleep(Duration::from_millis(750));
        let inv =
            Inventory::from(windows::devices().context("enumerating USB devices after download")?);
        ensure!(
            inv.parents.len() <= 1
                && inv.ports.len() <= 1
                && inv.download.len() <= 1
                && (inv.download.is_empty() || inv.parents.is_empty()),
            "multiple targets after download"
        );
        if let Ok(port) = inv.target(false, None) {
            println!("REPL enumerated: {port}");
            if !ping {
                return Ok(());
            }
            let mut f = windows::serial(port, 100, false).context("opening REPL for PING")?;
            f.clear(ClearBuffer::Input)
                .context("clearing REPL input before PING")?;
            ensure!(
                f.write(b"PING\r\n").context("writing PING to REPL")? == 6,
                "short PING write"
            );
            let start = Instant::now();
            let mut reply = Vec::new();
            let mut buf = [0; 512];
            while start.elapsed() < Duration::from_secs(5) {
                let n = windows::read_serial(&mut f, &mut buf).context("reading PONG from REPL")?;
                reply.extend_from_slice(&buf[..n]);
                if reply
                    .split(|b| !b.is_ascii_alphanumeric() && *b != b'_')
                    .any(|w| w == b"PONG")
                {
                    println!("PING PASS");
                    return Ok(());
                }
            }
            bail!("no PONG in 5 s");
        }
    }
    bail!("no REPL in 60 s, do not automatically reflash")
}
