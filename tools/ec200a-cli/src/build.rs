//! Host-only SDK orchestration. No shell, USB, serial or vendor process.
use crate::{
    Sdk, create, platform,
    project::{self, Project},
    sha256,
};
use anyhow::{Context, Result, bail, ensure};
use std::{env, fs, path::PathBuf, process::Command};

pub(super) const TARGET: &str = "armv7r-none-eabi";
const PREFIX: &str = "EC200ACNHAR01A01M16_OCPU_QPY_BETA0905";

#[derive(clap::Args)]
pub struct Init {
    /// Also create this standalone project, build it and run an offline preflight.
    dir: Option<PathBuf>,
    #[arg(long, requires = "dir")]
    name: Option<String>,
    /// Starter firmware when creating a project (default: sync).
    #[arg(long, value_enum, requires = "dir")]
    template: Option<project::Template>,
    #[command(flatten)]
    deps: project::Dependencies,
    /// Never download SDK inputs, Python packages, Rust targets or crate sources.
    #[arg(long)]
    offline: bool,
    /// Local source for the BETA0002 and QPYcom ZIPs and optional Capstone wheel.
    #[arg(long)]
    cache_dir: Option<PathBuf>,
    /// Skip QPYcom and the Windows-only SWDConsole (automatic on Unix).
    #[arg(long)]
    no_flash_tools: bool,
}

fn run(cmd: &mut Command) -> Result<()> {
    let status = cmd.status().with_context(|| format!("launching {cmd:?}"))?;
    ensure!(status.success(), "{cmd:?} returned {status}");
    Ok(())
}

pub(super) fn python(sdk: &Sdk) -> PathBuf {
    if let Some(p) = env::var_os("EC200A_PYTHON").filter(|p| !p.is_empty()) {
        return p.into();
    }
    let (path, fallback) = if cfg!(windows) {
        ("Scripts/python.exe", "python")
    } else {
        ("bin/python3", "python3")
    };
    let venv = sdk.venv().join(path);
    if venv.is_file() {
        venv
    } else {
        fallback.into()
    }
}

pub(super) fn rustc_print(what: &str, extra: &[&str]) -> Result<String> {
    let output = Command::new("rustc")
        .env("RUSTUP_AUTO_INSTALL", "0")
        .env("RUSTUP_NO_UPDATE_CHECK", "1")
        .args(["--print", what])
        .args(extra)
        .output()?;
    ensure!(output.status.success(), "rustc --print {what} failed");
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

pub(super) fn tool(name: &str) -> Result<PathBuf> {
    let key = format!("EC200A_{}", name.to_uppercase());
    if let Some(p) = env::var_os(&key).filter(|p| !p.is_empty()) {
        let path = PathBuf::from(p);
        ensure!(
            path.is_file(),
            "{key} does not point to a file: {}",
            path.display()
        );
        return Ok(path);
    }
    let suffix = env::consts::EXE_SUFFIX;
    for bin in [
        format!("llvm-{name}{suffix}"),
        format!("arm-none-eabi-{name}{suffix}"),
    ] {
        for dir in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
            let path = dir.join(&bin);
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    let path = PathBuf::from(rustc_print("sysroot", &[])?)
        .join("lib/rustlib")
        .join(rustc_print("host-tuple", &[])?)
        .join(format!("bin/llvm-{name}{suffix}"));
    ensure!(
        path.is_file(),
        "missing {name}: install llvm-tools or set {key}"
    );
    Ok(path)
}

pub fn init(a: Init, sdk: &Sdk) -> Result<()> {
    if let Some(path) = &a.dir {
        ensure!(
            !path.try_exists()?,
            "destination already exists: {}",
            path.display()
        );
    }
    let mut prepare = Command::new(python(sdk));
    prepare
        .arg("-B")
        .arg(sdk.prepare_scripts()?.join("vendor_inputs.py"))
        .arg("--setup-python");
    if !sdk.repo {
        prepare.arg("--venv").arg(sdk.venv());
    }
    let no_flash_tools = cfg!(unix) || a.no_flash_tools;
    if no_flash_tools {
        prepare.arg("--no-flash-tools");
    }
    if a.offline {
        prepare.arg("--offline");
    }
    if let Some(dir) = a.cache_dir {
        ensure!(dir.is_dir(), "cache directory not found: {}", dir.display());
        prepare.arg("--cache-dir").arg(dir);
    }
    run(&mut prepare)?;
    let target_dir = PathBuf::from(rustc_print("target-libdir", &["--target", TARGET])?);
    if !target_dir.is_dir() && !a.offline {
        run(Command::new("rustup").args(["target", "add", TARGET]))?;
    }
    ensure!(
        target_dir.is_dir(),
        "missing Rust target {TARGET}: install it with rustup target add {TARGET}"
    );
    if !a.offline && (tool("nm").is_err() || tool("objcopy").is_err()) {
        run(Command::new("rustup").args(["component", "add", "llvm-tools"]))?;
    }
    tool("objcopy")?;
    tool("nm")?;
    if let Some(local) = a.deps.local(sdk) {
        let mut fetch = Command::new("cargo");
        fetch
            .current_dir(local)
            .args(["fetch", "--locked", "--target", TARGET]);
        if a.offline {
            fetch.arg("--offline");
        }
        run(&mut fetch)?;
    }
    if let Some(path) = a.dir {
        // Fixed arguments: initialization must never dispatch a live flash.
        let exe = env::current_exe()?;
        project::new(
            project::New {
                dir: path.clone(),
                name: a.name,
                template: a.template.unwrap_or_default(),
                deps: a.deps,
                offline: a.offline,
            },
            sdk,
        )?;
        let mut check = Command::new(&exe);
        check
            .env("CARGO_NET_OFFLINE", "true")
            .args(["flash", "--build", "--dry-run", "--project"])
            .arg(path);
        if sdk.repo {
            check.arg("--sdk-root").arg(&sdk.root);
        }
        if no_flash_tools {
            check.arg("--no-flash-tools");
        }
        run(&mut check)?;
    }
    println!("SDK ready: {}", sdk.root.display());
    Ok(())
}

impl Project {
    fn prepare_output(&self) -> Result<()> {
        let dist = &self.dist;
        if self.manifest.is_none() {
            let parent = dist.parent().unwrap();
            fs::create_dir_all(parent)?;
            ensure!(
                platform::ordinary_directory(parent)?,
                "refusing linked dist"
            );
        }
        fs::create_dir_all(dist)?;
        ensure!(
            platform::ordinary_directory(dist)?,
            "refusing linked output directory"
        );
        if let Some(path) = &self.manifest {
            if fs::read_dir(dist)?.next().is_none() {
                create(
                    &dist.join(".ec200a-build"),
                    format!("{}\n{}\n", path.display(), self.name).as_bytes(),
                )?;
            } else {
                self.check_output()?;
            }
        }
        // Invalidate stale PASS evidence before any new build. Never empty the directory.
        for f in ["SHA256SUMS.txt", "verify_orig_roundtrip.txt"] {
            match fs::remove_file(dist.join(f)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => (),
            }
        }
        Ok(())
    }

    pub fn build(&self, sdk: &Sdk) -> Result<()> {
        self.build_with_output(sdk, true)
    }

    pub(super) fn build_with_output(&self, sdk: &Sdk, verbose: bool) -> Result<()> {
        // Keep stdout machine-readable for size --build --json. Capture the
        // scripts' detailed reports, retaining full diagnostics on failure.
        let run = |cmd: &mut Command| -> Result<()> {
            if verbose {
                return run(cmd);
            }
            let out = cmd.output().with_context(|| format!("launching {cmd:?}"))?;
            ensure!(
                out.status.success(),
                "{cmd:?} returned {}\n{}{}",
                out.status,
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            Ok(())
        };
        let scripts = sdk.prepare_scripts()?;
        ensure!(
            sdk.root
                .join("vendor/QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip")
                .is_file(),
            "missing firmware inputs: run ec200a-cli init"
        );
        let app = self.name.as_str();
        let mut cargo = Command::new("cargo");
        // Cargo's package identity includes the workspace-relative path. Give
        // the example bins a common metadata namespace to preserve the pre-move
        // LTO layout on Rust 1.97.1. Do not pass flags to dependencies or users' projects.
        let command = if self.manifest.is_some() {
            "build"
        } else {
            "rustc"
        };
        cargo
            .args([
                command,
                "--offline",
                "--locked",
                "--release",
                "--target",
                TARGET,
                "--target-dir",
            ])
            .arg(&self.target);
        let profile = if let Some(path) = &self.manifest {
            cargo
                .current_dir(path.parent().unwrap())
                .arg("--manifest-path")
                .arg(path)
                .arg("--bin")
                .arg(app);
            for k in ["TMP", "TEMP", "TMPDIR"] {
                cargo.env(k, &self.dist);
            }
            "external"
        } else {
            cargo.current_dir(&sdk.root).args([
                "-p",
                app,
                "--bin",
                app,
                "--",
                "-Cmetadata=ec200a:release",
            ]);
            app
        };
        let objcopy = tool("objcopy")?;
        let nm = tool("nm")?;
        let python = python(sdk);
        let script = |file: &str| {
            let mut py = Command::new(&python);
            py.env("PYTHONIOENCODING", "utf-8")
                .env("EC200A_NM", &nm)
                .arg("-B")
                .arg(scripts.join(file));
            py
        };
        self.prepare_output()?;
        run(&mut cargo)?;
        // Write only to a private staging directory. Publish checksums last.
        let stage = tempfile::Builder::new()
            .prefix(".building-")
            .tempdir_in(&self.dist)?;
        let dir = stage.path();
        let elf = self.target.join(TARGET).join("release").join(app);
        let raw = dir.join(format!("{app}.raw.bin"));
        let bin = dir.join("app.bin");
        run(Command::new(objcopy)
            .args(["-O", "binary"])
            .arg(&elf)
            .arg(&raw))?;
        fs::copy(&elf, dir.join(format!("{app}.elf")))?;
        run(script("lzma_alone.py").arg(&raw).arg(&bin))?;
        run(script("check_image.py")
            .args(["--example", profile, "--elf"])
            .arg(&elf)
            .arg("--raw")
            .arg(&raw)
            .arg("--expect-bin")
            .arg(&bin)
            .arg("--report")
            .arg(dir.join("check.txt")))?;
        let mut artifacts = vec![raw, bin.clone()];
        for roundtrip in [false, true] {
            let (suffix, report) = if roundtrip {
                ("orig_roundtrip", "_orig_roundtrip")
            } else {
                (app, "")
            };
            let zip = dir.join(format!("{PREFIX}_{suffix}.zip"));
            let fbf = dir.join(format!("{PREFIX}_{suffix}_fbf.bin"));
            let mut pack = script("pack_zip.py");
            let mut verify = script("verify_zip.py");
            if roundtrip {
                pack.arg("--roundtrip");
            } else {
                pack.arg("--image").arg(&bin);
                verify.arg("--expect-app").arg(&bin);
            }
            run(pack
                .arg("--out")
                .arg(&zip)
                .arg("--fbf-out")
                .arg(&fbf)
                .arg("--report")
                .arg(dir.join(format!("layout{report}.txt"))))?;
            run(verify
                .arg("--zip")
                .arg(&zip)
                .arg("--report")
                .arg(dir.join(format!("verify{report}.txt"))))?;
            artifacts.extend([zip, fbf]);
        }
        let mut sums = String::new();
        for file in artifacts {
            let hash = sha256(&fs::read(&file)?);
            sums.push_str(&format!(
                "{hash}  {}\n",
                file.file_name().unwrap().to_string_lossy()
            ));
        }
        let files = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
        for file in files {
            if !file.file_type()?.is_file() {
                bail!("unexpected build output");
            }
            fs::rename(file.path(), self.dist.join(file.file_name()))?;
        }
        create(&self.dist.join("SHA256SUMS.txt"), sums.as_bytes())?;
        if verbose {
            println!(
                "BUILD PASS  {}\n{}\n{sums}",
                self.label(),
                self.dist.display()
            );
        }
        Ok(())
    }
}
