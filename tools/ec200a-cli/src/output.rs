//! One output policy per invocation. Nested commands never publish their own JSON document.
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    env, fmt,
    io::{self, Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::OnceLock,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Compact,
    Json,
    Verbose,
}

impl Mode {
    pub fn resolve(json: bool, verbose: bool) -> Result<Self> {
        ensure!(!(json && verbose), "--json conflicts with --verbose");
        if json {
            return Ok(Self::Json);
        }
        if verbose {
            return Ok(Self::Verbose);
        }
        match env::var_os("EC200A_OUTPUT")
            .as_deref()
            .unwrap_or_default()
            .to_str()
            .map(str::trim)
        {
            Some("" | "compact") => Ok(Self::Compact),
            Some("json") => Ok(Self::Json),
            Some("verbose") => Ok(Self::Verbose),
            _ => bail!("EC200A_OUTPUT must be compact, json or verbose"),
        }
    }
}

struct Policy {
    mode: Mode,
    flash_details: bool,
}
static POLICY: OnceLock<Policy> = OnceLock::new();
pub fn configure(mode: Mode, build_first: bool) {
    POLICY.get_or_init(|| Policy {
        mode,
        flash_details: mode == Mode::Verbose || (mode == Mode::Compact && !build_first),
    });
}
pub fn json() -> bool {
    POLICY.get().is_some_and(|p| p.mode == Mode::Json)
}
pub fn verbose() -> bool {
    POLICY.get().is_some_and(|p| p.mode == Mode::Verbose)
}
pub fn flash_details() -> bool {
    POLICY.get().is_some_and(|p| p.flash_details)
}

pub fn publish(report: &impl Serialize) -> Result<()> {
    if json() {
        println!("{}", serde_json::to_string(report)?);
    }
    Ok(())
}

// Terminal colour, progress and hyperlinks (CSI / OSC). Keep raw bytes in build.log.
fn plain(bytes: &[u8]) -> String {
    let mut out = Vec::new();
    let mut iter = bytes.iter().copied();
    while let Some(b) = iter.next() {
        match b {
            0x1b => match iter.next() {
                Some(b'[') => {
                    iter.find(|b| (0x40..=0x7e).contains(b));
                }
                Some(b']') => {
                    let mut esc = false;
                    for c in iter.by_ref() {
                        if c == 7 || (esc && c == b'\\') {
                            break;
                        }
                        esc = c == 0x1b;
                    }
                }
                _ => {}
            },
            b'\n' | b'\t' | 32..=255 => out.push(b),
            _ => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Debug, Serialize)]
pub struct Failure {
    ok: bool,
    stage: &'static str,
    error: String,
    failed_checks: Vec<String>,
    stderr_tail: String,
    log_path: Option<String>,
}
impl Failure {
    fn new(stage: &'static str, message: &str, bytes: &[u8]) -> Self {
        let text = plain(bytes);
        let mut failed_checks = Vec::new();
        let mut tail = Vec::new();
        for line in text.lines().map(str::trim_end) {
            let item = line.trim_start();
            if item.starts_with("[FAIL]") {
                failed_checks.push(item.to_owned());
            } else if !item.is_empty()
                && !item.starts_with("[PASS]")
                && !item.starts_with("RESULT: PASS")
                && !item.starts_with("RESULT: ALL PASS")
            {
                tail.push(line);
            }
        }
        Self {
            ok: false,
            stage,
            error: plain(message.as_bytes()),
            failed_checks,
            stderr_tail: tail[tail.len().saturating_sub(40)..].join("\n"),
            log_path: None,
        }
    }
    pub fn from_error(stage: &'static str, error: &anyhow::Error) -> Self {
        let message = format!("{error:#}");
        let (summary, details) = message.split_once('\n').unwrap_or((&message, ""));
        Self::new(stage, summary, details.as_bytes())
    }
    pub fn report(stage: &'static str, error: &anyhow::Error, json: bool) {
        let fallback;
        let failure = if let Some(failure) = error.downcast_ref::<Self>() {
            failure
        } else {
            fallback = Self::from_error(stage, error);
            &fallback
        };
        if json {
            println!("{}", serde_json::json!(failure));
        } else {
            eprintln!("{failure}");
        }
    }
}
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed: {}", self.stage, self.error)?;
        for item in &self.failed_checks {
            write!(f, "\n{item}")?;
        }
        if !self.stderr_tail.is_empty() {
            write!(f, "\n{}", self.stderr_tail)?;
        }
        if let Some(path) = &self.log_path {
            write!(f, "\nFull log: {path}")?;
        }
        Ok(())
    }
}
impl std::error::Error for Failure {}

#[derive(Default)]
pub struct Log {
    stage: &'static str,
    start: usize,
    bytes: Vec<u8>,
}
impl Log {
    pub fn stage(&mut self, stage: &'static str) {
        self.stage = stage;
        writeln!(self.bytes, "\n=== {stage} ===").unwrap();
        self.start = self.bytes.len();
    }
    // Use one pipe to retain the order of diagnostics on both streams. Drop
    // both parent writers before draining, including on Windows.
    pub fn run(&mut self, stage: &'static str, cmd: &mut Command) -> Result<()> {
        self.stage(stage);
        let (mut reader, writer) = io::pipe()?;
        let mut child = cmd
            .stdout(writer.try_clone()?)
            .stderr(writer)
            .spawn()
            .with_context(|| format!("launching {:?}", cmd.get_program()))?;
        cmd.stdout(Stdio::inherit()).stderr(Stdio::inherit());
        let mut buffer = [0; 8192];
        let read = loop {
            match reader.read(&mut buffer) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    self.bytes.extend_from_slice(&buffer[..n]);
                    if verbose() {
                        let mut out = io::stdout().lock();
                        let _ = out.write_all(&buffer[..n]).and_then(|_| out.flush());
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => break Err(e),
            }
        };
        drop(reader);
        let status = child.wait()?;
        read?;
        ensure!(
            status.success(),
            "{:?} returned {status}",
            cmd.get_program()
        );
        Ok(())
    }
    pub fn failure(mut self, error: anyhow::Error, dist: Option<&Path>) -> anyhow::Error {
        let mut failure =
            Failure::new(self.stage, &format!("{error:#}"), &self.bytes[self.start..]);
        if let Some(dir) = dist {
            let path = dir.join("build.log");
            writeln!(self.bytes, "\n{error:#}").unwrap();
            let save = || -> Result<()> {
                let mut file = tempfile::NamedTempFile::new_in(dir)?;
                file.write_all(&self.bytes)?;
                file.persist(&path)?;
                Ok(())
            };
            match save() {
                Ok(()) => failure.log_path = Some(path.to_string_lossy().into_owned()),
                Err(e) => failure
                    .error
                    .push_str(&format!(" (cannot save build.log: {e})")),
            }
        }
        failure.into()
    }
}

pub fn prepare(stage: &'static str, command: &mut Command) -> Result<()> {
    let mut log = Log::default();
    log.run(stage, command).map_err(|e| log.failure(e, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_focus_and_raw_log_are_independent() {
        let tmp = crate::common::test_dir("log-");
        let mut log = Log::default();
        log.stage("cargo");
        log.bytes.extend_from_slice(b"previous stage\n");
        log.stage("check_image");
        log.bytes.extend_from_slice(
            b"\x1b[31m[FAIL] IRQ1\x1b[0m\n\x1b]8;;link\x07[PASS] hidden\x1b]8;;\x1b\\\n",
        );
        for n in 0..50 {
            writeln!(log.bytes, "line {n}").unwrap();
        }
        log.bytes.extend_from_slice(b"[PASS] end\n");
        let raw = log.bytes.clone();
        let err = log.failure(anyhow::anyhow!("bad image"), Some(tmp.path()));
        let failure = err.downcast_ref::<Failure>().unwrap();
        assert_eq!(failure.stage, "check_image");
        assert_eq!(failure.failed_checks, ["[FAIL] IRQ1"]);
        assert_eq!(failure.stderr_tail.lines().count(), 40);
        assert!(failure.stderr_tail.starts_with("line 10\n"));
        assert!(failure.stderr_tail.ends_with("line 49"));
        assert!(!failure.to_string().contains('\x1b'));
        assert!(!failure.to_string().contains("PASS"));
        let path = failure.log_path.as_ref().unwrap();
        assert!(std::fs::read(path).unwrap().starts_with(&raw));
    }
}
