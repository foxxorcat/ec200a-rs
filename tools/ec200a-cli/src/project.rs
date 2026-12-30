//! Standalone cargo packages consume the SDK by path or Git, with their own lockfile,
//! target, and dist. Only the SDK provides tools and vendor archives.
use crate::{Sdk, create, safe_name};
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
            Self::Sync => include_str!("../template/main.rs").as_bytes(),
            Self::Embassy => include_str!("../template/embassy.rs").as_bytes(),
            Self::BringupEth => {
                create(
                    &src.join("commands.rs"),
                    include_str!("../template/bringup-eth/commands.rs").as_bytes(),
                )?;
                create(
                    &src.join("sleep.rs"),
                    include_str!("../template/bringup-eth/sleep.rs").as_bytes(),
                )?;
                include_str!("../template/bringup-eth/main.rs").as_bytes()
            }
        };
        create(&src.join("main.rs"), main)
    }
}

const DEFAULT_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), ".git");

#[derive(clap::Args, Default)]
pub(crate) struct Dependencies {
    /// Git repository for the SDK. Standalone default: the public ec200a-rs repository.
    #[arg(long, requires = "dir", value_name = "URL")]
    sdk_url: Option<String>,
    /// Select a Git release tag for both SDK crates.
    #[arg(long, requires="dir", conflicts_with_all=["sdk_rev","sdk_branch"])]
    sdk_tag: Option<String>,
    /// Select a Git revision for both SDK crates.
    #[arg(long, requires = "dir", conflicts_with = "sdk_branch")]
    sdk_rev: Option<String>,
    /// Track a branch when generating the project lockfile.
    #[arg(long, requires = "dir")]
    sdk_branch: Option<String>,
    /// Use a local SDK checkout for dependencies without changing the tool state directory.
    #[arg(long, requires="dir", value_name="DIR", conflicts_with_all=["sdk_url","sdk_tag","sdk_rev","sdk_branch"])]
    sdk_path: Option<PathBuf>,
}

impl Dependencies {
    fn selector(&self) -> Option<(&'static str, &str)> {
        [
            ("tag", &self.sdk_tag),
            ("rev", &self.sdk_rev),
            ("branch", &self.sdk_branch),
        ]
        .into_iter()
        .find_map(|(k, v)| v.as_deref().map(|s| (k, s)))
    }
    pub fn local(&self, sdk: &Sdk) -> Option<PathBuf> {
        self.sdk_path.clone().or_else(|| {
            (sdk.repo && self.sdk_url.is_none() && self.selector().is_none())
                .then(|| sdk.root.clone())
        })
    }
    fn declaration(&self, sdk: &Sdk, krate: &str) -> Result<String> {
        if let Some(dir) = self.local(sdk) {
            let path = absolute(dir)?.join("crates").join(krate);
            ensure!(
                path.join("Cargo.toml").is_file(),
                "missing SDK dependency {krate} at {}",
                path.display()
            );
            let path = path
                .to_str()
                .context("SDK path must be UTF-8")?
                .replace(std::path::MAIN_SEPARATOR, "/");
            return Ok(format!("path = {}", serde_json::to_string(&path)?));
        }
        let url = self.sdk_url.as_deref().unwrap_or(DEFAULT_URL);
        ensure!(!url.trim().is_empty(), "empty --sdk-url");
        let mut git = format!("git = {}", serde_json::to_string(url)?);
        if let Some((key, value)) = self.selector() {
            ensure!(!value.trim().is_empty(), "empty --sdk-{key}");
            git.push_str(&format!(", {key} = {}", serde_json::to_string(value)?));
        }
        Ok(git)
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
    #[command(flatten)]
    pub(crate) deps: Dependencies,
    /// Resolve only from existing Cargo registry and Git caches.
    #[arg(long)]
    pub(crate) offline: bool,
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

pub fn new(options: New, sdk: &Sdk) -> Result<serde_json::Value> {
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
    // Publish only after Cargo has locked and cached the target dependencies.
    let stage = tempfile::Builder::new()
        .prefix("ec200a-new-")
        .tempdir_in(parent)?;
    let tmp = stage.path();
    let dependency = |krate: &str| options.deps.declaration(sdk, krate);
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
        include_str!("../template/build.rs").as_bytes(),
    )?;
    options.template.write_sources(&tmp.join("src"))?;
    let offline = options.offline || (sdk.repo && options.deps.local(sdk).is_some());
    for args in [
        &["generate-lockfile"][..],
        &["fetch", "--locked", "--target", crate::build::TARGET],
    ] {
        let mut cargo = Command::new("cargo");
        cargo.current_dir(tmp).args(args).arg("--color=never");
        if offline {
            cargo.arg("--offline");
        }
        crate::output::prepare(args[0], &mut cargo)?;
    }
    fs::rename(tmp, &dir).with_context(|| format!("creating {}", dir.display()))?;
    let _ = stage.keep();
    if !crate::output::json() {
        println!(
            "Created {name} in {}\nNext: ec200a-cli flash --project \"{}\" --build --dry-run",
            dir.display(),
            dir.display()
        );
    }
    let template = clap::ValueEnum::to_possible_value(&options.template).unwrap();
    Ok(serde_json::json!({
        "ok": true,
        "name": name,
        "project_path": dir.to_string_lossy(),
        "manifest_path": dir.join("Cargo.toml").to_string_lossy(),
        "offline": offline,
        "template": template.get_name(),
    }))
}

pub(crate) const EXAMPLES: [&str; 5] = [
    "bringup",
    "embassy_demo",
    "os_demo",
    "net_demo",
    "periph_demo",
];

#[derive(clap::Args)]
pub struct Source {
    /// Built-in SDK example.
    #[arg(long, conflicts_with="manifest_path",value_parser=EXAMPLES)]
    pub(crate) example: Option<String>,
    /// Standalone project directory or Cargo.toml (default: current directory).
    #[arg(long, visible_alias = "project", value_name = "PATH")]
    pub(crate) manifest_path: Option<PathBuf>,
    /// Exact external output directory. Default: <project>/dist/<binary>.
    #[arg(long, conflicts_with = "example", value_name = "DIR")]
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
    pub fn resolve(&self, sdk: &Sdk) -> Result<Project> {
        if let Some(example) = &self.example {
            ensure!(
                sdk.repo,
                "--example requires an ec200a-rs checkout. Use --sdk-root DIR or build a standalone project with --project DIR"
            );
            return Ok(Project {
                name: example.clone(),
                dist: sdk.root.join("dist").join(example),
                manifest: None,
                target: sdk.root.join("target"),
            });
        }
        let mut path = absolute(self.manifest_path.as_deref().unwrap_or(Path::new(".")))?;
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
                "--color=never",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
                "--locked",
                "--manifest-path",
            ])
            .arg(&path)
            .output()?;
        if !result.status.success() {
            let error = anyhow::anyhow!(
                "cargo metadata returned {}\n{}",
                result.status,
                String::from_utf8_lossy(&result.stderr)
            );
            return Err(crate::output::Failure::from_error("metadata", &error).into());
        }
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
    pub fn label(&self) -> String {
        let kind = if self.manifest.is_none() {
            "example"
        } else {
            "app"
        };
        format!("{kind}={}", self.name)
    }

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
            let cargo = template.manifest("sample", "path = rt", "path = hal");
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
            let out = crate::common::test_dir("template-");
            template.write_sources(out.path()).unwrap();
            assert!(out.path().join("main.rs").is_file());
            for path in ["commands.rs", "sleep.rs"] {
                assert_eq!(out.path().join(path).is_file(), ethernet);
            }
        }
    }

    #[test]
    fn standalone_git_templates() {
        let sdk = Sdk {
            root: PathBuf::new(),
            repo: false,
        };
        let mut deps = Dependencies::default();
        assert_eq!(
            deps.declaration(&sdk, "ec200a-hal").unwrap(),
            r#"git = "https://github.com/foxxorcat/ec200a-rs.git""#
        );
        deps.sdk_url = Some("file:///local/sdk".into());
        for (key, value) in [("rev", "abcd"), ("tag", "v0.1.0"), ("branch", "main")] {
            deps.sdk_tag = (key == "tag").then(|| value.into());
            deps.sdk_rev = (key == "rev").then(|| value.into());
            deps.sdk_branch = (key == "branch").then(|| value.into());
            for template in [Template::Sync, Template::Embassy, Template::BringupEth] {
                let manifest = template.manifest(
                    "board",
                    &deps.declaration(&sdk, "ec200a-rt").unwrap(),
                    &deps.declaration(&sdk, "ec200a-hal").unwrap(),
                );
                assert_eq!(
                    manifest
                        .matches(&format!(r#"git = "file:///local/sdk", {key} = "{value}""#))
                        .count(),
                    2
                );
                assert!(!manifest.contains("{ path = "));
                assert_eq!(
                    manifest.matches("features = ").count(),
                    2 * matches!(template, Template::Embassy) as usize
                );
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
