//! Windows host tools. No firmware crates or online operations during build/test.
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
macro_rules! ensure {
    ($ok:expr, $($arg:tt)*) => {
        if !$ok {
            return Err(format!($($arg)*).into());
        }
    };
}
mod cfi;
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;
mod dump;
mod flash;
mod gdb;
mod rsp;
#[cfg(test)]
mod tests;
mod windows;
mod ymodem;
mod zip;
use windows::sha256;

const USAGE: &str = "ec200a-cli (Windows host, BETA0905)
  flash --app bringup|embassy_demo|os_demo|net_demo|periph_demo [--build] [--dry-run]
        [--repl-port COMx | --skip-boot] [--swd-console PATH] [--timeout 180] [--ping]
        WARNING: without --dry-run this starts FULL vendor flashing, including boot/FS/calibration risks.
  ramdump --out DIR [--port COMx] [--wait 0] [--timeout 5] [--block-timeout 4]
        Receive only from an already enumerated 2C7C:6000 Dump port.
  gdb (--crash FILE|- | --ramdump DIR) [--listen 127.0.0.1:2333 | --stdio]
      [--elf APP.elf [--batch] [-ex COMMAND] ...]
        Read-only offline snapshot. With --elf launch arm-none-eabi-gdb automatically.";

#[derive(Default)]
struct Args {
    values: std::collections::BTreeMap<String, String>,
    commands: Vec<String>,
}
impl Args {
    fn parse(mut input: impl Iterator<Item = String>, flags: &str, values: &str) -> Result<Self> {
        let mut a = Self::default();
        while let Some(k) = input.next() {
            let val = if flags.split_ascii_whitespace().any(|f| f == k) {
                String::new()
            } else {
                ensure!(
                    values.split_ascii_whitespace().any(|v| v == k),
                    "unknown option {k}"
                );
                let v = input
                    .next()
                    .ok_or_else(|| format!("missing value for {k}"))?;
                ensure!(
                    !v.is_empty() && (!v.starts_with("--") || k == "-ex"),
                    "invalid value for {k}"
                );
                v
            };
            if k == "-ex" {
                a.commands.push(val)
            } else {
                ensure!(a.values.insert(k.clone(), val).is_none(), "duplicate {k}");
            }
        }
        Ok(a)
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.values.get(k).map(String::as_str)
    }
    fn has(&self, k: &str) -> bool {
        self.get(k).is_some()
    }
    fn need(&self, k: &str) -> Result<&str> {
        self.get(k).ok_or_else(|| format!("missing {k}").into())
    }
    fn seconds(&self, k: &str, default: u32) -> Result<u32> {
        let n = self
            .get(k)
            .map(str::parse::<u32>)
            .transpose()?
            .unwrap_or(default);
        ensure!(n <= 86400 && (n > 0 || k == "--wait"), "invalid {k}");
        Ok(n)
    }
}
fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let cmd = args.next().unwrap_or_default();
    if cmd.is_empty() || env::args().skip(1).any(|s| s == "--help" || s == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    match cmd.as_str() {
        "flash" => flash::run(Args::parse(
            args,
            "--build --dry-run --skip-boot --ping",
            "--app --repl-port --swd-console --timeout",
        )?),
        "ramdump" => ymodem::run(Args::parse(
            args,
            "",
            "--out --port --wait --timeout --block-timeout",
        )?),
        "gdb" => gdb::run(Args::parse(
            args,
            "--stdio --batch --session",
            "--listen --elf --crash --ramdump -ex",
        )?),
        _ => Err(format!("unknown command {cmd}\n{USAGE}").into()),
    }
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ec200a-cli: {e}");
            ExitCode::FAILURE
        }
    }
}

fn root() -> Result<PathBuf> {
    for start in [env::current_dir()?, env::current_exe()?] {
        for p in start.ancestors() {
            if p.join("tools/ec200a-cli/Cargo.toml").is_file()
                && p.join("tools/build.ps1").is_file()
            {
                return Ok(p.to_owned());
            }
        }
    }
    Err("run from the ec200a-rs checkout".into())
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
// Only ever own an exclusively created directory under the caller's fixed root.
struct Temp(PathBuf);
impl Temp {
    fn new(base: &Path, prefix: &str) -> Result<Self> {
        if !base.is_dir() {
            fs::create_dir_all(base).map_err(|e| format!("{}: {e}", base.display()))?;
        }
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let path = base.join(format!(
            "{prefix}-{:x}-{nonce:x}-{:x}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self(path))
    }
    fn clean(&mut self) -> io::Result<()> {
        if !windows::ordinary_directory(&self.0)? {
            return Err(io::Error::other("staging directory replaced"));
        }
        fs::remove_dir_all(&self.0)?;
        self.0.clear();
        Ok(())
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty()
            && let Err(e) = self.clean()
        {
            eprintln!("cleanup {}: {e}", self.0.display())
        }
    }
}
