//! Offline package and erase checks shared by all hosts.
macro_rules! detail {
    ($($arg:tt)*) => { if crate::output::flash_details() { println!($($arg)*); } };
}
macro_rules! event {
    ($($arg:tt)*) => { if !crate::output::json() { println!($($arg)*); } };
}
pub(crate) mod plan;
pub(crate) use plan::{REFERENCE, TOP};
#[cfg(windows)]
pub(crate) use windows::ENGINE;
#[cfg(windows)]
mod windows;
use crate::{Path, PathBuf, fs, platform, scratch};
use anyhow::{Context, Result, bail, ensure};

const PROBE: &str = "marvellswd_testfile";
fn probe_directory(blf: &Path) -> Result<()> {
    let probe = blf.parent().unwrap().join(PROBE);
    let f = fs::OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&probe)?;
    drop(f);
    fs::remove_file(&probe)?;
    detail!(
        "BLF directory probe OK ({} characters)",
        probe.to_string_lossy().encode_utf16().count()
    );
    Ok(())
}
#[derive(clap::Args)]
pub struct Options {
    #[command(flatten)]
    source: crate::project::Source,
    /// Build and verify the image offline before checking the package.
    #[arg(long)]
    pub(crate) build: bool,
    /// Validate and stage only. No USB enumeration, serial I/O or engine launch.
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Skip SWDConsole validation on a dry run (automatic on Unix).
    #[arg(long, requires = "dry_run", conflicts_with = "swd_console")]
    no_flash_tools: bool,
    /// Timing probe only. Runs bundled SWDConsole -t 3 with no serial access.
    /// Disconnect all download targets. Expected result is an unconfirmed download.
    #[arg(long, conflicts_with_all = ["dry_run", "skip_boot", "repl_port", "ping", "swd_console", "build", "monitor"], requires = "timeout")]
    probe_console: bool,
    /// Require this MI_20 REPL port on the single detected device.
    #[arg(long, conflicts_with = "skip_boot", value_parser = platform::parse_port, value_name = "COMx")]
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
    /// Probe REPL once per second for up to 30 s after re-enumeration (except bringup).
    #[arg(long)]
    ping: bool,
    /// Keep the re-enumerated REPL open as an interactive terminal after success.
    #[arg(long)]
    monitor: bool,
}

fn cleanup(stage: tempfile::TempDir) -> Result<()> {
    if !platform::ordinary_directory(stage.path())? {
        bail!("staging directory replaced: {}", stage.keep().display());
    }
    stage.close().context("clean up flash staging directory")
}

// Initialization can only request a build and offline validation.
pub fn preflight(
    path: PathBuf,
    no_flash_tools: bool,
    sdk: &crate::Sdk,
) -> Result<serde_json::Value> {
    run(
        Options {
            source: crate::project::Source {
                example: None,
                manifest_path: Some(path),
                out_dir: None,
            },
            build: true,
            dry_run: true,
            no_flash_tools,
            probe_console: false,
            repl_port: None,
            swd_console: None,
            timeout: 180,
            skip_boot: false,
            ping: false,
            monitor: false,
        },
        sdk,
    )
}

pub fn run(a: Options, sdk: &crate::Sdk) -> Result<serde_json::Value> {
    ensure!(
        !crate::output::json() || !a.monitor || a.dry_run,
        "--monitor requires interactive output, remove --json or set EC200A_OUTPUT=compact"
    );
    #[cfg(unix)]
    {
        ensure!(
            a.dry_run,
            "the official SWDConsole download engine only runs on Windows. Use flash --dry-run here or run the live download on Windows"
        );
        ensure!(a.swd_console.is_none(), "--swd-console is Windows-only");
    }
    let root = &sdk.root;
    let project = a.source.resolve(sdk)?;
    let label = project.label();
    let timeout = a.timeout;
    ensure!(
        !a.probe_console || timeout == 3,
        "--probe-console requires --timeout 3"
    );
    ensure!(
        !a.ping || !project.builtin_bringup(),
        "bringup does not support PING"
    );
    let build = a.build.then(|| project.build(sdk)).transpose()?;
    project.check_output()?;
    let skip_engine = cfg!(unix) || a.no_flash_tools;
    #[cfg(windows)]
    let engine = if skip_engine {
        None
    } else {
        Some(windows::engine(root, &label, &a)?)
    };
    let stage = tempfile::Builder::new()
        .prefix("ec200a-flash-")
        .tempdir()
        .or_else(|e| {
            eprintln!("TEMP unavailable ({e}), staging in tools/scratch");
            scratch(root, "fw-")
        })?;
    let blf = plan::stage(root, &project.dist, &project.name, stage.path())
        .context("checking package and erase plan")?;
    if skip_engine {
        probe_directory(&blf)?;
        detail!("SWDConsole validation skipped (offline package checks only)");
    }
    let report = serde_json::json!({
        "ok": true,
        "status": if a.dry_run { "dry_run_pass" } else { "completed" },
        "dry_run": a.dry_run,
        "build": build,
        "target": project.name,
        "output_dir": project.dist.to_string_lossy(),
        "zip_path": project.dist.join(format!("{}_{}.zip",plan::PREFIX,project.name)).to_string_lossy(),
        "app_bin_path": project.dist.join("app.bin").to_string_lossy(),
        "engine_checked": !skip_engine,
        "skip_boot": a.skip_boot,
        "timeout_secs": timeout,
        "ping": a.ping,
        "monitor": a.monitor,
        "repl_port": a.repl_port,
        "warning": plan::WARNING,
    });
    #[cfg(windows)]
    if let Some((engine, builtin)) = engine {
        windows::finish(root, stage, &blf, &engine, builtin, &a, &label)?;
        return Ok(report);
    }
    dry_run_pass(stage, &label)?;
    Ok(report)
}

fn dry_run_pass(stage: tempfile::TempDir, label: &str) -> Result<()> {
    cleanup(stage)?;
    event!("DRY RUN PASS {label} (offline only)");
    Ok(())
}
