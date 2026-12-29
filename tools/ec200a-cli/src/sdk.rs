//! Resolve state without creating it. Only init and build unpack scripts.
use crate::{create, hex, platform};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf, absolute},
};

const SCRIPTS: &[(&str, &str)] = &[
    ("check_image.py", include_str!("../../build/check_image.py")),
    ("lzma_alone.py", include_str!("../../build/lzma_alone.py")),
    ("pack_zip.py", include_str!("../../build/pack_zip.py")),
    (
        "vendor_inputs.py",
        include_str!("../../build/vendor_inputs.py"),
    ),
    ("verify_zip.py", include_str!("../../build/verify_zip.py")),
];

fn digest() -> String {
    let mut hash = Sha256::new();
    for (name, body) in SCRIPTS {
        hash.update(name);
        hash.update([0]);
        hash.update((body.len() as u64).to_le_bytes());
        hash.update(body);
    }
    hex(&hash.finalize())
}

fn var(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}
fn home() -> Result<PathBuf> {
    if let Some(dir) = var("EC200A_HOME") {
        return Ok(absolute(dir)?);
    }
    #[cfg(windows)]
    let dir = var("LOCALAPPDATA");
    #[cfg(target_os = "macos")]
    let dir = var("HOME").map(|h| h.join("Library/Application Support"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let dir = var("XDG_DATA_HOME")
        .filter(|p| p.is_absolute())
        .or_else(|| var("HOME").map(|h| h.join(".local/share")));
    Ok(dir
        .context("no user data directory, set EC200A_HOME")?
        .join("ec200a-rs"))
}

fn checkout(path: &Path) -> bool {
    [
        "tools/ec200a-cli/Cargo.toml",
        "tools/build/check_image.py",
        "crates/ec200a-rt/Cargo.toml",
        "crates/ec200a-hal/Cargo.toml",
    ]
    .iter()
    .all(|f| path.join(f).is_file())
}

pub(crate) struct Sdk {
    pub root: PathBuf,
    pub repo: bool,
}
impl Sdk {
    pub fn discover(explicit: Option<&Path>) -> Result<Self> {
        if let Some(dir) = explicit {
            let root = absolute(dir)?;
            ensure!(
                checkout(&root),
                "--sdk-root must point to an ec200a-rs checkout: {}",
                root.display()
            );
            return Ok(Self { root, repo: true });
        }
        if let Some(dir) = env::current_dir()?.ancestors().find(|p| checkout(p)) {
            return Ok(Self {
                root: dir.to_owned(),
                repo: true,
            });
        }
        // Preserve external launches of a repo-built binary. An installed CLI
        // never needs access to its Cargo source checkout.
        if var("EC200A_HOME").is_none() {
            let exe = env::current_exe()?;
            if let Some(dir) = exe
                .ancestors()
                .find(|p| exe.starts_with(p.join("tools/ec200a-cli/target")) && checkout(p))
            {
                return Ok(Self {
                    root: dir.to_owned(),
                    repo: true,
                });
            }
        }
        Ok(Self {
            root: home()?,
            repo: false,
        })
    }
    pub fn venv(&self) -> PathBuf {
        self.root
            .join(if self.repo { "tools/.venv" } else { "venv" })
    }
    pub fn scripts(&self) -> PathBuf {
        if self.repo {
            self.root.join("tools/build")
        } else {
            self.root.join("scripts").join(digest())
        }
    }
    // Python imports vendor_inputs from its script directory. Reject extra files
    // (including bytecode), links, or changed content before executing anything.
    fn verify(dir: &Path) -> Result<()> {
        ensure!(
            platform::ordinary_directory(dir)? && fs::read_dir(dir)?.count() == SCRIPTS.len(),
            "unexpected script directory contents"
        );
        for (name, body) in SCRIPTS {
            let file = dir.join(name);
            let meta = file.symlink_metadata()?;
            ensure!(
                meta.is_file()
                    && meta.len() == body.len() as u64
                    && fs::read(&file)? == body.as_bytes(),
                "embedded script mismatch: {name}"
            );
        }
        Ok(())
    }
    pub fn prepare_scripts(&self) -> Result<PathBuf> {
        let dir = self.scripts();
        if self.repo {
            return Ok(dir);
        }
        let parent = dir.parent().unwrap();
        fs::create_dir_all(parent)?;
        ensure!(
            platform::ordinary_directory(parent)?,
            "refusing linked scripts directory"
        );
        if !dir.try_exists()? {
            let tmp = tempfile::Builder::new()
                .prefix(".unpack-")
                .tempdir_in(parent)?;
            for (name, body) in SCRIPTS {
                create(&tmp.path().join(name), body.as_bytes())?;
            }
            // Publish a complete set in one rename. A concurrent winner is checked too.
            if let Err(e) = fs::rename(tmp.path(), &dir)
                && !dir.is_dir()
            {
                return Err(e.into());
            }
        }
        Self::verify(&dir).with_context(|| {
            format!(
                "invalid script cache, move {} aside and rerun",
                dir.display()
            )
        })?;
        Ok(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_publication_and_tamper_detection() {
        let temp = crate::common::test_dir("sdk-");
        let sdk = Sdk {
            root: temp.path().join("data"),
            repo: false,
        };
        let dir = sdk.scripts();
        assert!(!sdk.root.exists());
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| assert_eq!(sdk.prepare_scripts().unwrap(), dir));
            }
        });
        assert_eq!(fs::read_dir(dir.parent().unwrap()).unwrap().count(), 1);
        let path = dir.join("vendor_inputs.py");
        let modified = path.metadata().unwrap().modified().unwrap();
        sdk.prepare_scripts().unwrap();
        assert_eq!(modified, path.metadata().unwrap().modified().unwrap());
        fs::write(dir.join("extra.py"), b"x").unwrap();
        assert!(sdk.prepare_scripts().is_err());
        fs::remove_file(dir.join("extra.py")).unwrap();
        fs::write(&path, vec![0; fs::metadata(&path).unwrap().len() as usize]).unwrap();
        assert!(sdk.prepare_scripts().is_err());
    }
}
