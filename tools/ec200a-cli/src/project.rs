//! Standalone cargo packages consume the SDK by path, with their own lockfile,
//! target, and dist. Only the SDK provides tools and vendor archives.
use crate::{create, root, safe_name};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf, absolute},
    process::Command,
};

#[derive(Clone, Copy, Default, clap::ValueEnum)]
pub enum Template {
    /// Minimal synchronous Port3 console.
    #[default]
    Sync,
    /// Async Port3 console and one ThreadX worker.
    Embassy,
    /// YT8512H diagnostics, explicit provisioning and a sleep measurement window.
    BringupEth,
}

impl Template {
    fn manifest(self, name: &str, rt: &str, hal: &str) -> String {
        let (features, extra) = match self {
            Self::Sync | Self::BringupEth => ("", ""),
            Self::Embassy => (
                r#", features = ["embassy"]"#,
                "embassy-executor = \"=0.10.0\"\n",
            ),
        };
        include_str!("../template/Cargo.toml.in")
            .replace("@NAME@", name)
            .replace("@FEATURES@", features)
            .replace("@EXTRA@", extra)
            .replace("@RT@", rt)
            .replace("@HAL@", hal)
    }

    fn write_sources(self, src: &Path) -> Result<()> {
        let main: &[u8] = match self {
            Self::Sync => include_bytes!("../template/main.rs"),
            Self::Embassy => include_bytes!("../template/embassy.rs"),
            Self::BringupEth => {
                create(
                    &src.join("commands.rs"),
                    include_bytes!("../template/bringup-eth/commands.rs"),
                )?;
                create(
                    &src.join("sleep.rs"),
                    include_bytes!("../template/bringup-eth/sleep.rs"),
                )?;
                include_bytes!("../template/bringup-eth/main.rs")
            }
        };
        create(&src.join("main.rs"), main)
    }
}

#[derive(clap::Args)]
pub struct New {
    /// A new directory. Existing files are never replaced.
    pub(crate) dir: PathBuf,
    /// Package and binary name (default: directory name).
    #[arg(long)]
    pub(crate) name: Option<String>,
    /// Starter firmware for the new project.
    #[arg(long, value_enum, default_value = "sync")]
    pub(crate) template: Template,
}

fn validate(name: &str) -> Result<()> {
    ensure!(
        safe_name(name)
            && !name.contains('.')
            && !name.as_bytes()[0].is_ascii_digit()
            && !name.eq_ignore_ascii_case("orig_roundtrip"),
        "invalid firmware name {name:?}: use ASCII letters, digits, '_' or '-', starting with a letter or '_'"
    );
    Ok(())
}

pub fn new(options: New) -> Result<()> {
    let sdk = root()?;
    let dir = absolute(options.dir)?;
    let name = options
        .name
        .as_deref()
        .or_else(|| dir.file_name()?.to_str())
        .context("supply --name")?;
    validate(name)?;
    ensure!(
        !dir.try_exists()?,
        "destination already exists: {}",
        dir.display()
    );
    let parent = dir.parent().context("missing project parent")?;
    fs::create_dir_all(parent)?;
    // Publish only after Cargo has resolved every dependency offline.
    let stage = tempfile::Builder::new()
        .prefix("ec200a-new-")
        .tempdir_in(parent)?;
    let tmp = stage.path();
    let dependency = |krate: &str| -> Result<String> {
        let path = sdk.join("crates").join(krate);
        ensure!(
            path.join("Cargo.toml").is_file(),
            "missing SDK dependency {krate}"
        );
        Ok(serde_json::to_string(
            &path
                .to_str()
                .context("SDK path must be UTF-8")?
                .replace(std::path::MAIN_SEPARATOR, "/"),
        )?)
    };
    let manifest =
        options
            .template
            .manifest(name, &dependency("ec200a-rt")?, &dependency("ec200a-hal")?);
    fs::create_dir(tmp.join("src"))?;
    fs::create_dir(tmp.join(".cargo"))?;
    create(&tmp.join("Cargo.toml"), manifest.as_bytes())?;
    create(
        &tmp.join(".cargo/config.toml"),
        b"[build]\ntarget = \"armv7r-none-eabi\"\n",
    )?;
    create(&tmp.join(".gitignore"), b"/target/\n/dist/\n")?;
    create(
        &tmp.join("build.rs"),
        include_bytes!("../template/build.rs"),
    )?;
    options.template.write_sources(&tmp.join("src"))?;
    ensure!(
        Command::new("cargo")
            .current_dir(tmp)
            .args(["generate-lockfile", "--offline"])
            .status()?
            .success(),
        "could not resolve template dependencies offline"
    );
    fs::rename(tmp, &dir).with_context(|| format!("creating {}", dir.display()))?;
    let _ = stage.keep();
    println!(
        "Created {name} in {}\nNext: ec200a-cli flash --project \"{}\" --build --dry-run",
        dir.display(),
        dir.display()
    );
    Ok(())
}

pub(crate) const APPS: [&str; 5] = [
    "bringup",
    "embassy_demo",
    "os_demo",
    "net_demo",
    "periph_demo",
];

#[derive(clap::Args)]
pub struct Source {
    /// Built-in SDK example.
    #[arg(long, required_unless_present="manifest_path",conflicts_with="manifest_path",value_parser=APPS)]
    pub(crate) app: Option<String>,
    /// Standalone project directory or Cargo.toml (single binary).
    #[arg(
        long,
        visible_alias = "project",
        required_unless_present = "app",
        value_name = "PATH"
    )]
    pub(crate) manifest_path: Option<PathBuf>,
    /// Exact external output directory. Default: <project>/dist/<binary>.
    #[arg(
        long,
        requires = "manifest_path",
        conflicts_with = "app",
        value_name = "DIR"
    )]
    pub(crate) out_dir: Option<PathBuf>,
}

#[derive(serde::Deserialize)]
struct Metadata {
    target_directory: PathBuf,
    packages: Vec<Package>,
}
#[derive(serde::Deserialize)]
struct Package {
    manifest_path: PathBuf,
    targets: Vec<Target>,
}
#[derive(serde::Deserialize)]
struct Target {
    name: String,
    kind: Vec<String>,
}

pub struct Project {
    pub name: String,
    pub dist: PathBuf,
    pub(crate) manifest: Option<PathBuf>,
    pub(crate) target: PathBuf,
}
impl Source {
    pub fn resolve(&self, sdk: &Path) -> Result<Project> {
        if let Some(app) = &self.app {
            return Ok(Project {
                name: app.clone(),
                dist: sdk.join("dist").join(app),
                manifest: None,
                target: sdk.join("target"),
            });
        }
        let mut path = absolute(self.manifest_path.as_ref().context("missing manifest")?)?;
        if path.is_dir() {
            path.push("Cargo.toml");
        }
        ensure!(path.is_file(), "missing manifest {}", path.display());
        let dir = path.parent().unwrap();
        // Use Cargo's bin target, not the directory or package name. Do not
        // accept a virtual workspace or fall back to a same-named SDK build.
        let result = Command::new("cargo")
            .current_dir(dir)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
                "--locked",
                "--manifest-path",
            ])
            .arg(&path)
            .output()?;
        ensure!(
            result.status.success(),
            "cargo metadata: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let meta: Metadata = serde_json::from_slice(&result.stdout)?;
        let [pkg] = meta.packages.as_slice() else {
            anyhow::bail!("expected a standalone Cargo package");
        };
        ensure!(
            pkg.manifest_path.canonicalize()? == path.canonicalize()?,
            "expected a package manifest"
        );
        let mut bins = pkg
            .targets
            .iter()
            .filter(|t| t.kind.iter().any(|k| k == "bin"));
        let name = &bins.next().context("no binary target")?.name;
        ensure!(bins.next().is_none(), "expected a single binary");
        validate(name)?;
        let dist = match &self.out_dir {
            Some(p) => absolute(p)?,
            None => dir.join("dist").join(name),
        };
        Ok(Project {
            name: name.to_owned(),
            dist,
            manifest: Some(path),
            target: meta.target_directory,
        })
    }
}
impl Project {
    // A user supplied --out-dir may contain a perfectly valid package for
    // another checkout with the same bin name. Verify ownership before staging.
    pub fn check_output(&self) -> Result<()> {
        if let Some(path) = &self.manifest {
            let marker = fs::read_to_string(self.dist.join(".ec200a-build"))
                .context("no SDK build marker, run build for this project first")?;
            let mut lines = marker.lines();
            let owner = Path::new(lines.next().context("missing build owner")?);
            ensure!(
                owner.is_absolute()
                    && owner.canonicalize()? == path.canonicalize()?
                    && lines.next() == Some(&self.name)
                    && lines.next().is_none(),
                "output belongs to a different project or binary"
            );
        }
        Ok(())
    }
    pub fn builtin_bringup(&self) -> bool {
        self.manifest.is_none() && self.name == "bringup"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn templates_only_enable_the_required_features() {
        for (template, executor, ethernet) in [
            (Template::default(), false, false),
            (Template::Embassy, true, false),
            (Template::BringupEth, false, true),
        ] {
            let cargo = template.manifest("sample", "rt", "hal");
            assert!(!cargo.contains('@'));
            assert_eq!(cargo.contains("embassy-executor = \"=0.10.0\""), executor);
            assert!(!cargo.contains("[features]"));
            assert_eq!(cargo.matches("features = ").count(), 2 * executor as usize);
            for name in ["rt", "hal"] {
                let expected = if executor {
                    r#", features = ["embassy"]"#
                } else {
                    ""
                };
                assert!(cargo.contains(&format!("ec200a-{name} = {{ path = {name}{expected} }}")));
            }
            let out = crate::scratch(&crate::root().unwrap(), "template-").unwrap();
            template.write_sources(out.path()).unwrap();
            assert!(out.path().join("main.rs").is_file());
            for path in ["commands.rs", "sleep.rs"] {
                assert_eq!(out.path().join(path).is_file(), ethernet);
            }
        }
    }

    #[test]
    fn binary_names_cannot_escape_or_overwrite_the_roundtrip() {
        for name in [
            "",
            "..",
            "../test",
            "x/y",
            "x.z",
            "1a",
            "COM1",
            "orig_roundtrip",
            "ORIG_ROUNDTRIP",
        ] {
            assert!(validate(name).is_err(), "{name}");
        }
        validate("my-app_2").unwrap();
    }
}
