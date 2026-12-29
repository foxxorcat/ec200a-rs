//! Never invoke the vendor batch file. adiff receives only checked snapshots
//! and writes into its own empty working directory, never an SDK or user tree.
use super::{Manifest, Package, read_file, tool};
#[cfg(test)]
#[path = "diff_tests.rs"]
mod tests;
use crate::{
    create,
    flash::plan::{self, APP_CHECK, APP_SIZE, APP_START, PREFIX, TOP, WINDOW},
    hex, platform, sha256,
};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

#[derive(clap::Args)]
pub struct Options {
    /// Original single-layer BETA0905 QFlash ZIP.
    #[arg(long)]
    old: PathBuf,
    /// Target ZIP. Only app.bin and the matching FBF patch may change.
    #[arg(long)]
    new: PathBuf,
    /// Write package.bin and manifest.json without replacing existing files.
    #[arg(long, value_name = "DIR")]
    out: PathBuf,
    /// Trusted local official adiff executable (default: EC200A_FOTA_TOOL).
    #[arg(long, value_name = "PATH")]
    tool: Option<PathBuf>,
    /// Print just the generated manifest as JSON.
    #[arg(long)]
    json: bool,
}

const CONFIG: &str = "Falcon_EVB_QSPI_Nor_LWG_Only_Nontrusted_PM802_LPDDR2.blf";
const RESULT: &str = "dfota_file.bin";

struct Baseline<'a> {
    members: &'a str,
    blf: &'a str,
    diff_blf: &'a str,
}

// Reference ZIP (flash::REFERENCE), excluding the nested <TOP>.bin. In central
// directory order hash each name + NUL + method byte, then its raw SHA-256
// digest (omit the digest of app.bin, zero the three mutable FBF ranges).
// This also rejects two matching but wrong bases on a standalone installation.
const BETA0905: Baseline = Baseline {
    members: "5f5998bb45e56a41e092e00117296a78f311d5e4050441760d1f4fd9bc44f09e",
    blf: plan::BLF,
    diff_blf: "f8d650899817f316df3739e9c8b9bd57693a58db187e26ba737ab01892c6309a",
};

fn config(stage: &Path, baseline: &Baseline<'_>) -> Result<()> {
    let mut blf = fs::read_to_string(stage.join("old").join(CONFIG))?;
    ensure!(
        sha256(blf.as_bytes()) == baseline.blf,
        "unexpected QFlash BLF"
    );
    // QPYcom 4.2.0 DFOTA profile. Leave both original BLFs intact.
    for i in [1, 2, 3, 9, 10, 11, 12, 13, 14] {
        let key = format!("\n{i}_Image_Enable = 1\r\n");
        let offset = blf.find(&key).context("missing BLF image flag")? + key.len() - 3;
        blf.replace_range(offset..offset + 1, "0");
    }
    blf.push_str("\r\n");
    ensure!(
        sha256(blf.as_bytes()) == baseline.diff_blf,
        "unexpected DFOTA profile"
    );
    create(&stage.join(CONFIG), blf.as_bytes())
}

fn stage_pair(stage: &Path, old: &[u8], new: &[u8]) -> Result<(String, String, String)> {
    let mut a = plan::archive(old).context("old ZIP")?;
    let mut b = plan::archive(new).context("new ZIP")?;
    ensure!(
        a.file_names_raw().eq(b.file_names_raw()),
        "ZIP member names or order differ"
    );
    let inner = format!("{TOP}/{TOP}/");
    let app = format!("{inner}app.bin");
    let fbf = format!("{inner}{PREFIX}_fbf.bin");
    let source = plan::member(&mut a, &app)?;
    let target = plan::member(&mut b, &app)?;
    ensure!(source != target, "unchanged app.bin");
    for image in [&source, &target] {
        ensure!(
            image.len() > 13 && image.starts_with(&[0x5d, 0, 0, 0x10, 0]) && image[5..13] != [0; 8],
            "invalid app.bin LZMA header"
        );
    }
    for side in ["old", "new"] {
        fs::create_dir(stage.join(side))?;
    }
    let mut hash = Sha256::new();
    for index in 0..a.len() {
        let entry = a.by_index_raw(index)?;
        let name = std::str::from_utf8(entry.name_raw())?.to_owned();
        let method = entry.compression();
        drop(entry);
        ensure!(
            method == b.by_index_raw(index)?.compression(),
            "compression differs: {name}"
        );
        hash.update(name.as_bytes());
        hash.update([
            0,
            if method == zip::CompressionMethod::Stored {
                0
            } else {
                8
            },
        ]);
        let mut left = plan::member(&mut a, &name)?;
        let right = plan::member(&mut b, &name)?;
        // plan::archive checks every component. Rebuild paths from those
        // components only, including the FLCN/hotfix.bin subdirectory.
        if let Some(file) = name
            .strip_prefix(&inner)
            .filter(|s| !s.ends_with('/') && !s.is_empty())
        {
            let relative = file.split('/').collect::<PathBuf>();
            for (side, bytes) in [("old", &left), ("new", &right)] {
                let path = stage.join(side).join(&relative);
                fs::create_dir_all(path.parent().unwrap())?;
                create(&path, bytes)?;
            }
        }
        if name == app {
            continue;
        }
        if name == fbf {
            ensure!(left != right, "unchanged FBF");
            plan::verify_patch(left.clone(), &left, &source).context("old FBF")?;
            plan::verify_patch(left.clone(), &right, &target).context("new FBF")?;
            left[APP_START..APP_START + WINDOW].fill(0);
            left[APP_SIZE..APP_SIZE + 4].fill(0);
            left[APP_CHECK..APP_CHECK + 4].fill(0);
        } else {
            ensure!(left == right, "different firmware base: {name}");
        }
        hash.update(Sha256::digest(&left));
    }
    Ok((hex(&hash.finalize()), sha256(&source), sha256(&target)))
}

fn output_dir(out: &Path) -> Result<()> {
    // Validate ancestors before creating anything below them. Never clear or
    // repurpose a user directory, even if its final component does not exist.
    for path in out.ancestors().collect::<Vec<_>>().into_iter().rev() {
        match platform::ordinary_directory(path) {
            Ok(true) => (),
            Ok(false) => anyhow::bail!(
                "refusing linked or non-directory output component: {}",
                path.display()
            ),
            Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(path)?,
            Err(e) => return Err(e.into()),
        }
    }
    for file in ["package.bin", "manifest.json"] {
        ensure!(
            matches!(out.join(file).symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound),
            "refusing to overwrite {file}"
        );
    }
    Ok(())
}

fn adiff(executable: &Path, stage: &Path) -> Result<()> {
    let mut cmd = Command::new(executable);
    cmd.current_dir(stage)
        .args(["-f", CONFIG, "-o", "old", "-n", "new", "-x", RESULT])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    // Linux ETXTBSY can be transient after executable creation. Retry only
    // spawn itself. Never launch another process after one has started.
    let mut retries = 0;
    let child = loop {
        match cmd.spawn() {
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && retries < 20 => {
                retries += 1;
                thread::sleep(Duration::from_millis(10));
            }
            result => break result.context("launching local adiff")?,
        }
    };
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success(),
        "adiff failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

fn generate(options: Options, baseline: &Baseline<'_>) -> Result<()> {
    let executable = tool(options.tool)?;
    let out = std::path::absolute(options.out)?;
    output_dir(&out)?;
    let temp = tempfile::Builder::new()
        .prefix(".adiff-")
        .tempdir_in(&out)?;
    let stage = temp.path();
    let (base, old_app_sha256, new_app_sha256) = stage_pair(
        stage,
        &read_file(&options.old, 64 << 20)?,
        &read_file(&options.new, 64 << 20)?,
    )?;
    ensure!(
        base == baseline.members,
        "unexpected BETA0905 QFlash base or layout"
    );
    config(stage, baseline)?;
    adiff(&executable, stage)?;
    let mut package = Package::read(&stage.join(RESULT))
        .context("adiff did not produce a valid dfota_file.bin")?;
    package.manifest = Some(Manifest {
        len: package.bytes.len(),
        sha256: package.hash.clone(),
        old_app_sha256,
        new_app_sha256,
        base_fw: PREFIX.into(),
    });
    temp.close().context("clean up adiff working directory")?;
    output_dir(&out)?;
    let pkg = out.join("package.bin");
    let manifest = out.join("manifest.json");
    let mut data = tempfile::NamedTempFile::new_in(&out)?;
    let mut info = tempfile::NamedTempFile::new_in(&out)?;
    data.write_all(&package.bytes)?;
    info.write_all(package.json()?.as_bytes())?;
    data.persist_noclobber(&pkg)?;
    if let Err(e) = info.persist_noclobber(&manifest) {
        fs::remove_file(&pkg).context("manifest publication failed, package.bin remains")?;
        return Err(e.into());
    }
    if !options.json {
        println!("{}\n{}", pkg.display(), manifest.display());
    }
    package.report(options.json)
}

pub(super) fn run(options: Options) -> Result<()> {
    generate(options, &BETA0905)
}
