//! Local official DFOTA packages. Package hashes establish byte equality only.
mod diff;
mod push;
mod serve;

use crate::{flash::plan::PREFIX, sha256};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{self, Read},
    net::SocketAddr,
    path::{Path, PathBuf},
};

#[derive(clap::Subcommand)]
pub enum Command {
    /// Check two single-layer QFlash ZIPs and run the local official adiff tool.
    Diff(diff::Options),
    /// Check length, 8-byte alignment and SHA-256 without opening a device.
    Inspect {
        #[command(flatten)]
        input: Input,
        /// Print one JSON object.
        #[arg(long)]
        json: bool,
    },
    /// Serve only /package.bin and /manifest.json over plain HTTP (GET/HEAD).
    Serve {
        #[command(flatten)]
        input: Input,
        /// Use a non-loopback address only on an isolated, trusted network.
        #[arg(long, default_value = "127.0.0.1:8080")]
        bind: SocketAddr,
    },
    /// Port3 FOTA-TEST-A to B. Live writes and reboot require local confirmations.
    Push(push::Options),
}

#[derive(clap::Args)]
pub struct Input {
    /// Official differential package, never a full QFlash ZIP or raw APP.
    #[arg(long)]
    pkg: PathBuf,
    /// Verify this manifest (default: adjacent manifest.json if present).
    #[arg(long)]
    manifest: Option<PathBuf>,
}

pub(crate) fn tool(path: Option<PathBuf>) -> Result<PathBuf> {
    let path = path
        .or_else(|| {
            env::var_os("EC200A_FOTA_TOOL")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
        })
        .context("set EC200A_FOTA_TOOL or pass --tool <official adiff executable>")?;
    ensure!(
        crate::doctor::executable(&path),
        "missing or non-executable tool: {}",
        path.display()
    );
    ensure!(
        !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("bat") || s.eq_ignore_ascii_case("cmd")),
        "specify adiff directly, never a batch file"
    );
    #[cfg(windows)]
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe")),
        "expected a Windows adiff .exe file"
    );
    Ok(std::path::absolute(path)?)
}

fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let metadata = path
        .symlink_metadata()
        .with_context(|| format!("reading {}", path.display()))?;
    ensure!(
        metadata.is_file() && metadata.len() <= limit,
        "expected a regular file of at most {limit} bytes: {}",
        path.display()
    );
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "file size exceeds {limit}");
    Ok(bytes)
}

// Mirror ec200a_hal::fota::Package::from_trusted_manifest on the host.
const MAX_PACKAGE: u64 = 0x3a0000;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    len: usize,
    sha256: String,
    old_app_sha256: String,
    new_app_sha256: String,
    base_fw: String,
}

struct Package {
    bytes: Vec<u8>,
    hash: String,
    manifest: Option<Manifest>,
}

impl Package {
    fn read(path: &Path) -> Result<Self> {
        let bytes = read_file(path, MAX_PACKAGE)?;
        let len = bytes.len();
        ensure!(
            len >= 0x808 && len.is_multiple_of(8),
            "invalid package length {len}: require 2056..=3801088 bytes and 8-byte alignment"
        );
        Ok(Self {
            hash: sha256(&bytes),
            bytes,
            manifest: None,
        })
    }

    fn load(input: Input) -> Result<Self> {
        let mut package = Self::read(&input.pkg)?;
        let path = if let Some(path) = input.manifest {
            path
        } else {
            let path = input.pkg.with_file_name("manifest.json");
            if let Err(e) = path.symlink_metadata() {
                if e.kind() == io::ErrorKind::NotFound {
                    eprintln!(
                        "No manifest. Only the measured package length and SHA-256 are available."
                    );
                    return Ok(package);
                }
                return Err(e.into());
            }
            path
        };
        let manifest: Manifest =
            serde_json::from_slice(&read_file(&path, 8192)?).context("invalid manifest")?;
        ensure!(
            manifest.len == package.bytes.len(),
            "manifest length mismatch"
        );
        ensure!(
            manifest.sha256.eq_ignore_ascii_case(&package.hash),
            "manifest SHA-256 mismatch"
        );
        let valid = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        ensure!(
            manifest.base_fw == PREFIX,
            "manifest base_fw must be {PREFIX}"
        );
        ensure!(
            valid(&manifest.old_app_sha256)
                && valid(&manifest.new_app_sha256)
                && !manifest
                    .old_app_sha256
                    .eq_ignore_ascii_case(&manifest.new_app_sha256),
            "invalid or identical APP digests"
        );
        package.manifest = Some(manifest);
        Ok(package)
    }

    fn json(&self) -> Result<String> {
        Ok(match &self.manifest {
            Some(m) => serde_json::to_string(m)?,
            None => serde_json::json!({"len": self.bytes.len(), "sha256": self.hash}).to_string(),
        })
    }

    fn report(&self, json: bool) -> Result<()> {
        if json {
            println!("{}", self.json()?);
        } else {
            println!("len={} sha256={}", self.bytes.len(), self.hash);
            if let Some(m) = &self.manifest {
                println!(
                    "base_fw={}\nold_app_sha256={}\nnew_app_sha256={}",
                    m.base_fw, m.old_app_sha256, m.new_app_sha256
                );
            }
            println!("Byte checks only. Authenticate the official release independently.");
        }
        Ok(())
    }
}

pub fn run(command: Command) -> Result<()> {
    match command {
        Command::Diff(options) => diff::run(options),
        Command::Inspect { input, json } => Package::load(input)?.report(json),
        Command::Serve { input, bind } => serve::run(Package::load(input)?, bind),
        Command::Push(options) => push::run(options),
    }
}
