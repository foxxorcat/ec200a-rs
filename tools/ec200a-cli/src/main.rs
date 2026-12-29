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
mod platform;
mod project;
mod rsp;
mod sdk;
mod size;
mod stacks;
use sdk::Sdk;
#[cfg(test)]
mod tests;
mod ymodem;

#[derive(Parser)]
#[command(version, about = "EC200A BETA0905 host tools")]
struct Args {
    /// Use a specific ec200a-rs checkout instead of automatic discovery.
    #[arg(long, global = true, value_name = "DIR")]
    sdk_root: Option<PathBuf>,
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
    Doctor(doctor::Options),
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
    let pos = match args.get(1).and_then(|a| a.to_str()) {
        Some("--sdk-root") => 3,
        Some(s) if s.starts_with("--sdk-root=") => 2,
        _ => 1,
    };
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
fn main() -> Result<()> {
    let args = Args::parse_from(normalize(env::args_os().collect()));
    let sdk = || Sdk::discover(args.sdk_root.as_deref());
    match args.command {
        Cli::Init(a) => build::init(a, &sdk()?).context("init"),
        Cli::New(a) => project::new(a, &sdk()?).context("new"),
        Cli::Build(a) => {
            let sdk = sdk()?;
            a.resolve(&sdk)?.build(&sdk).context("build")
        }
        Cli::Doctor(a) => doctor::run(a, &sdk()?).context("doctor"),
        Cli::Size(a) => size::run(a, args.sdk_root.as_deref()).context("size"),
        Cli::Stacks(a) => stacks::run(a).context("ThreadX stacks"),
        Cli::Flash(a) => flash::run(a, &sdk()?).context("flash"),
        Cli::Fota(a) => fota::run(a).context("fota"),
        Cli::Monitor(a) => monitor::run(a).context("monitor"),
        Cli::Ramdump(a) => ymodem::run(a).context("ramdump"),
        Cli::Gdb(a) => gdb::run(a, args.sdk_root.as_deref()).context("GDB replay"),
    }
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
