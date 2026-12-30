//! Host tools. No firmware crates or online operations during build/test.
use anyhow::{Context, Result};
use clap::Parser;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
mod build;
mod cfi;
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;
mod doctor;
mod dump;
mod flash;
mod fota;
mod gdb;
mod monitor;
mod output;
mod platform;
mod project;
mod rsp;
mod sdk;
mod size;
mod stacks;
use output::{Failure, Mode};
use sdk::Sdk;
use std::process::ExitCode;
#[cfg(test)]
mod tests;
mod ymodem;

#[derive(Parser)]
#[command(version, about = "EC200A BETA0905 host tools")]
struct Args {
    /// Use a specific ec200a-rs checkout instead of automatic discovery.
    #[arg(long, global = true, value_name = "DIR")]
    sdk_root: Option<PathBuf>,
    /// One JSON document for non-interactive reports (overrides EC200A_OUTPUT).
    #[arg(long, global = true, conflicts_with = "verbose")]
    json: bool,
    /// Stream complete build logs (overrides EC200A_OUTPUT).
    #[arg(short, long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Cli,
}

#[derive(clap::Subcommand)]
enum Cli {
    /// Prepare the SDK and optionally create, build and preflight a standalone project.
    Init(build::Init),
    /// Create an independent no_std project with local or Git SDK dependencies.
    New(project::New),
    /// Build, check, package and verify a firmware image without device access.
    Build(project::Source),
    /// Check host tools and local SDK inputs without installing or opening devices.
    Doctor,
    /// Measure static APP RAM, ARM/Thumb-2 stack frames and optional direct call paths.
    Size(size::Options),
    /// Inspect ThreadX stack watermarks in an existing BETA0905 Ramdump, offline.
    Stacks(stacks::Options),
    /// Windows-only FULL vendor flash (boot, FS and calibration at risk). Use --dry-run for offline checks.
    Flash(flash::Options),
    /// Create, inspect, serve or push an official BETA0905 differential package.
    #[command(subcommand)]
    Fota(fota::Command),
    /// Interactive serial terminal. Auto-select the unique 2C7C:6005 MI_20 REPL.
    Monitor(monitor::Options),
    /// Receive an existing 2C7C:6000 Dump session without triggering a reset.
    Ramdump(ymodem::Options),
    /// Serve a read-only offline snapshot or launch arm-none-eabi-gdb with --elf.
    Gdb(gdb::Options),
}

// clap uses two dashes for long options. Keep GDB's historical -ex spelling
// without rewriting its argument, which may itself start with a dash.
fn normalize(mut args: Vec<std::ffi::OsString>) -> Vec<std::ffi::OsString> {
    if args.len() == 1 {
        args.push("--help".into());
    }
    let mut pos = 1;
    while let Some(arg) = args.get(pos).and_then(|a| a.to_str()) {
        match arg {
            "--sdk-root" => pos += 2,
            "-v" | "--verbose" | "--json" => pos += 1,
            s if s.starts_with("--sdk-root=") => pos += 1,
            _ => break,
        }
    }
    if args.get(pos).is_some_and(|a| a == "gdb") {
        let mut rest = args[pos + 1..].iter_mut();
        while let Some(arg) = rest.next() {
            if arg == "-ex" || arg == "--ex" {
                *arg = "--ex".into();
                rest.next();
            }
        }
    }
    args
}
fn main() -> ExitCode {
    let raw = normalize(env::args_os().collect());
    let args = match Args::try_parse_from(&raw) {
        Ok(args) => args,
        Err(e) => {
            let json = raw.iter().any(|a| a == "--json")
                || Mode::resolve(false, raw.iter().any(|a| a == "-v" || a == "--verbose")).ok()
                    == Some(Mode::Json);
            if !json {
                e.exit();
            }
            if e.use_stderr() {
                Failure::report(
                    "arguments",
                    &anyhow::anyhow!(e.to_string().trim().to_owned()),
                    true,
                );
                return ExitCode::from(2);
            }
            println!("{}", serde_json::json!({"ok":true,"help":e.to_string()}));
            return ExitCode::SUCCESS;
        }
    };
    let stage = match &args.command {
        Cli::Init(_) => "init",
        Cli::Build(_) => "build",
        Cli::Size(_) => "size",
        Cli::Doctor => "doctor",
        Cli::Stacks(_) => "stacks",
        Cli::New(_) => "new",
        Cli::Flash(_) => "flash",
        Cli::Fota(_) => "fota",
        Cli::Gdb(_) => "gdb",
        Cli::Monitor(_) => "monitor",
        Cli::Ramdump(_) => "ramdump",
    };
    let mode = match Mode::resolve(args.json, args.verbose) {
        Ok(mode) => mode,
        Err(e) => {
            Failure::report("arguments", &e, args.json);
            return ExitCode::from(2);
        }
    };
    let stream = matches!(
        args.command,
        Cli::Gdb(_)
            | Cli::Monitor(_)
            | Cli::Ramdump(_)
            | Cli::Fota(fota::Command::Push(_) | fota::Command::Serve { .. })
    );
    if stream && args.json {
        Failure::report(
            "arguments",
            &anyhow::anyhow!("--json is unavailable for this interactive command"),
            true,
        );
        return ExitCode::from(2);
    }
    let build_first = match &args.command {
        Cli::Init(_) => true,
        Cli::Flash(a) => a.build,
        _ => false,
    };
    output::configure(
        if stream && mode == Mode::Json {
            Mode::Compact
        } else {
            mode
        },
        build_first,
    );
    match execute(args) {
        Ok(code) => code,
        Err(e) => {
            // Existing doctor/inspect/stacks clients also read their error on stderr.
            if output::json() && matches!(stage, "doctor" | "fota" | "stacks") {
                eprintln!("{e:#}");
            }
            Failure::report(stage, &e, output::json());
            ExitCode::FAILURE
        }
    }
}

fn execute(args: Args) -> Result<ExitCode> {
    let sdk = || Sdk::discover(args.sdk_root.as_deref());
    match args.command {
        Cli::Init(a) => build::init(a, &sdk()?),
        Cli::New(a) => output::publish(&project::new(a, &sdk()?)?),
        Cli::Build(a) => {
            let sdk = sdk()?;
            output::publish(&a.resolve(&sdk)?.build(&sdk)?)
        }
        Cli::Doctor => return doctor::run(&sdk()?),
        Cli::Size(a) => size::run(a, args.sdk_root.as_deref()),
        Cli::Stacks(a) => stacks::run(a),
        Cli::Flash(a) => output::publish(&flash::run(a, &sdk()?)?),
        Cli::Fota(a) => fota::run(a),
        Cli::Monitor(a) => monitor::run(a),
        Cli::Ramdump(a) => ymodem::run(a),
        Cli::Gdb(a) => gdb::run(a, args.sdk_root.as_deref()).context("GDB replay"),
    }?;
    Ok(ExitCode::SUCCESS)
}
fn sha256(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}
fn word(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}
fn half(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes(b[off..off + 2].try_into().unwrap())
}
fn hex(data: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(data.len() * 2);
    for &b in data {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 15) as usize] as char)
    }
    s
}
fn create(path: &Path, data: &[u8]) -> Result<()> {
    fs::File::create_new(path)?.write_all(data)?;
    Ok(())
}
fn safe_name(s: &str) -> bool {
    let stem = s.split('.').next().unwrap().to_ascii_uppercase();
    !s.is_empty()
        && !s.starts_with(['.', '-'])
        && !s.ends_with('.')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        && !matches!(&*stem, "CON" | "PRN" | "AUX" | "NUL")
        && !matches!(
            stem.as_bytes(),
            [b'C', b'O', b'M', b'0'..=b'9'] | [b'L', b'P', b'T', b'0'..=b'9']
        )
}
fn scratch(root: &Path, prefix: &str) -> io::Result<tempfile::TempDir> {
    let base = root.join("tools/scratch");
    fs::create_dir_all(&base)?;
    tempfile::Builder::new().prefix(prefix).tempdir_in(base)
}
