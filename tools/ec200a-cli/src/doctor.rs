//! Offline checks only. No package setup, file creation, serial inventory or vendor process.
use crate::{build, flash};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(clap::Args)]
pub struct Options {
    /// Print one JSON object. Build blockers still return a nonzero exit code.
    #[arg(long)]
    json: bool,
}

#[derive(Serialize)]
struct Check {
    name: &'static str,
    status: &'static str,
    detail: String,
    fix: Option<String>,
}
#[derive(Default, Serialize)]
struct Summary {
    pass: usize,
    warn: usize,
    fail: usize,
    skip: usize,
}
#[derive(Default, Serialize)]
struct Report {
    mode: &'static str,
    home: PathBuf,
    vendor: PathBuf,
    scripts: PathBuf,
    venv: PathBuf,
    checks: Vec<Check>,
    summary: Summary,
}
impl Report {
    fn add(&mut self, name: &'static str, result: Result<String>, required: bool, fix: &str) {
        let (status, detail, fix) = match result {
            Ok(text) => {
                self.summary.pass += 1;
                ("PASS", text, None)
            }
            Err(err) => {
                let level = if required {
                    self.summary.fail += 1;
                    "FAIL"
                } else {
                    self.summary.warn += 1;
                    "WARN"
                };
                (level, format!("{err:#}"), Some(fix.to_owned()))
            }
        };
        self.checks.push(Check {
            name,
            status,
            detail,
            fix,
        });
    }
}

fn version(mut cmd: Command, args: &[&str]) -> Result<String> {
    let out = cmd
        .args(args)
        .env("RUSTUP_AUTO_INSTALL", "0")
        .env("RUSTUP_NO_UPDATE_CHECK", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .output()
        .with_context(|| format!("launching {}", cmd.get_program().to_string_lossy()))?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}
fn rustc() -> Result<String> {
    let output = version(Command::new("rustc"), &["-vV"])?;
    let line = output.lines().next().context("missing Rust release")?;
    let host = output
        .lines()
        .find_map(|s| s.strip_prefix("host: "))
        .context("missing Rust host tuple")?;
    // Check necessary capabilities only. No promise of a tested SDK MSRV.
    check_version(
        line,
        "rustc",
        89,
        "let chains and the locked host dependencies",
    )?;
    Ok(format!("{line} ({host})"))
}
fn check_version(line: &str, program: &str, minimum: u32, capability: &str) -> Result<()> {
    let mut parts = line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .split('.');
    let mut component = || {
        parts
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or_default()
    };
    ensure!(
        (component(), component()) >= (1, minimum),
        "{line}: need {program} >= 1.{minimum} for {capability}"
    );
    Ok(())
}
fn cargo() -> Result<String> {
    let line = version(Command::new("cargo"), &["--version"])?;
    check_version(&line, "cargo", 91, "--target host-tuple")?;
    Ok(line)
}
fn target() -> Result<String> {
    let lib = build::rustc_print("target-libdir", &["--target", build::TARGET])?;
    let installed = fs::read_dir(&lib)
        .with_context(|| format!("checking {lib}"))?
        .flatten()
        .any(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("libcore-") && name.ends_with(".rlib") && e.path().is_file()
        });
    ensure!(installed, "no libcore in {lib}");
    Ok(lib)
}
#[cfg(unix)]
pub(crate) fn executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
#[cfg(not(unix))]
pub(crate) fn executable(p: &Path) -> bool {
    p.is_file()
}
fn debugger() -> Result<String> {
    let name = env::var_os("EC200A_GDB")
        .map(PathBuf::from)
        .unwrap_or_else(|| "arm-none-eabi-gdb".into());
    for dir in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        let p = dir.join(&name);
        if executable(&p) {
            return Ok(p.display().to_string());
        }
        if cfg!(windows)
            && !p.extension().is_some_and(|s| s.eq_ignore_ascii_case("exe"))
            && executable(&p.with_extension("exe"))
        {
            return Ok(p.with_extension("exe").display().to_string());
        }
    }
    anyhow::bail!("{} unavailable", name.display())
}
fn verified(p: &Path, expected: &str) -> Result<String> {
    ensure!(
        p.symlink_metadata()
            .with_context(|| p.display().to_string())?
            .is_file(),
        "expected a regular file: {}",
        p.display()
    );
    let mut hash = Sha256::new();
    let mut file = fs::File::open(p)?;
    let mut chunk = [0; 16384];
    loop {
        let n = file.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        hash.update(&chunk[..n]);
    }
    let got = crate::hex(&hash.finalize());
    ensure!(
        got == expected,
        "{} SHA-256 {got}, expected {expected}",
        p.display()
    );
    Ok(format!("{} SHA-256 {got}", p.display()))
}

// Probe directory access rights without creating a test file or setting any
// attributes. Disk quotas, free space and future writes cannot be guaranteed.
#[cfg(windows)]
fn writable(dir: &Path) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY and FILE_FLAG_BACKUP_SEMANTICS.
    fs::OpenOptions::new()
        .access_mode(0x0006)
        .custom_flags(0x0200_0000)
        .open(dir)?;
    Ok(())
}
#[cfg(unix)]
fn writable(dir: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes())?;
    // SAFETY: the NUL-terminated path remains valid for the duration of access.
    if unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
fn directory(dir: &Path, allow_missing: bool) -> Result<String> {
    let absent = allow_missing && !dir.try_exists()?;
    let parent = if absent {
        dir.ancestors()
            .skip(1)
            .find(|p| p.exists())
            .context("no accessible parent")?
    } else {
        dir
    };
    ensure!(parent.is_dir(), "not a directory: {}", parent.display());
    writable(parent).with_context(|| parent.display().to_string())?;
    Ok(format!(
        "{} ({} permission check only)",
        dir.display(),
        if absent { "parent" } else { "directory" }
    ))
}

fn inspect(sdk: &crate::Sdk) -> Report {
    let root = &sdk.root;
    let mut r = Report {
        mode: if sdk.repo { "repo" } else { "standalone" },
        home: root.clone(),
        vendor: root.join("vendor"),
        scripts: sdk.scripts(),
        venv: sdk.venv(),
        ..Report::default()
    };
    r.add("rustc", rustc(), true, "rustup update stable");
    r.add("cargo", cargo(), true, "rustup update stable");
    r.add(
        build::TARGET,
        target(),
        true,
        "rustup target add armv7r-none-eabi",
    );
    for name in ["objcopy", "nm", "objdump", "size"] {
        let check = build::tool(name).and_then(|p| {
            ensure!(executable(&p), "not executable: {}", p.display());
            Ok(p.display().to_string())
        });
        r.add(
            name,
            check,
            matches!(name, "nm" | "objcopy"),
            &format!(
                "rustup component add llvm-tools or set EC200A_{} to the executable",
                name.to_ascii_uppercase()
            ),
        );
    }
    let python = build::python(sdk);
    let probe = |code: &str| version(Command::new(&python), &["-B", "-c", code]);
    let py = probe(
        "import sys; assert sys.version_info.major == 3; print(sys.executable,sys.version.split()[0])",
    );
    r.add(
        "python3",
        py,
        true,
        "Set EC200A_PYTHON to a Python 3 executable with Capstone and lzma",
    );
    r.add(
        "capstone",
        probe("import capstone,lzma; print('Capstone',capstone.__version__,'+ lzma')"),
        true,
        "ec200a-cli init --offline --no-flash-tools --cache-dir <downloads> \
         (include a Capstone 5.0.7 wheel or install it in EC200A_PYTHON)",
    );
    r.add(
        "arm-none-eabi-gdb",
        debugger(),
        false,
        "Set EC200A_GDB to the Arm GNU Toolchain debugger",
    );
    r.add(
        "EC200A_FOTA_TOOL",
        crate::fota::tool(None).map(|p| format!("{} (path only)", p.display())),
        false,
        "Optional for fota diff only. Set EC200A_FOTA_TOOL to the official adiff executable or use --tool",
    );
    r.add(
        "BETA0002",
        verified(
            &root.join(format!("vendor/{}.zip", flash::TOP)),
            flash::REFERENCE,
        ),
        true,
        "Move any invalid reference aside, then run \
         ec200a-cli init --offline --no-flash-tools --cache-dir <downloads>",
    );
    #[cfg(windows)]
    r.add(
        "SWDConsole.exe",
        verified(&root.join("tools/swdconsole/SWDConsole.exe"), flash::ENGINE),
        false,
        "For Windows downloads, move invalid inputs aside and run \
         ec200a-cli init --offline --cache-dir <downloads>",
    );
    #[cfg(unix)]
    {
        r.summary.skip += 1;
        r.checks.push(Check {
            name: "SWDConsole.exe",
            status: "SKIP",
            detail: "Windows-only".into(),
            fix: None,
        });
    }
    let temp = directory(&env::temp_dir(), false);
    let scratch = directory(&root.join("tools/scratch"), true);
    let fix_temp = if cfg!(windows) {
        "PowerShell: $env:TMP = $env:TEMP = (New-Item -ItemType Directory -Force $HOME/.ec200a-tmp).FullName"
    } else {
        "export TMPDIR=/tmp"
    };
    r.add("temp", temp, scratch.is_err(), fix_temp);
    r.add(
        "tools/scratch",
        scratch,
        false,
        "Use a writable SDK checkout and grant write access to tools/scratch",
    );
    r
}

pub fn run(a: Options, sdk: &crate::Sdk) -> Result<()> {
    let report = inspect(sdk);
    let s = &report.summary;
    if a.json {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        println!("mode: {}", report.mode);
        println!("EC200A_HOME: {}", report.home.display());
        println!("vendor: {}", report.vendor.display());
        println!("scripts: {}", report.scripts.display());
        println!("venv: {}", report.venv.display());
        for c in report.checks {
            println!("{:<4} {:<20} {}", c.status, c.name, c.detail);
            if let Some(fix) = c.fix {
                println!("     Fix: {fix}");
            }
        }
        println!(
            "PASS {}  WARN {}  FAIL {}  SKIP {}",
            s.pass, s.warn, s.fail, s.skip
        );
    }
    ensure!(s.fail == 0, "{} build prerequisite(s) failed", s.fail);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_reference_and_optional_absence() {
        let tmp = crate::common::test_dir("doctor-");
        let file = tmp.path().join("input");
        let digest = crate::sha256(b"fixture");
        fs::write(&file, b"fixture").unwrap();
        assert!(verified(&file, &digest).is_ok());
        fs::write(&file, b"corrupt").unwrap();
        let mut r = Report::default();
        r.add("optional", verified(&file, &digest), false, "replace");
        assert_eq!((r.summary.warn, r.summary.fail), (1, 0));
        assert!(r.checks[0].detail.contains("SHA-256"));
        assert!(directory(&file, false).is_err());
        assert!(directory(&tmp.path().join("absent"), true).is_ok());
        assert!(!tmp.path().join("absent").exists());
    }

    #[test]
    fn check_tool_versions() {
        assert!(check_version("cargo 1.90.0", "cargo", 91, "host-tuple").is_err());
        assert!(check_version("cargo 1.91.0-nightly", "cargo", 91, "host-tuple").is_ok());
        assert!(check_version("rustc 1.85.0", "rustc", 89, "deps").is_err());
        assert!(check_version("rustc 1.100.0", "rustc", 89, "deps").is_ok());
    }
}
