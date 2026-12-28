//! End-to-end SDK contract. Never enumerate USB or invoke the download engine.
use std::{fs, path::Path, process::Command};

fn invoke(dir: &Path, args: &[&str], success: bool) -> String {
    let r = Command::new(env!("CARGO_BIN_EXE_ec200a-cli"))
        .current_dir(dir)
        .env_remove("CARGO_TARGET_DIR")
        .env("CARGO_NET_OFFLINE", "true")
        .args(args)
        .output()
        .unwrap();
    let out = format!(
        "{}\n{}",
        String::from_utf8_lossy(&r.stdout),
        String::from_utf8_lossy(&r.stderr)
    );
    assert_eq!(r.status.success(), success, "{args:?} {out}");
    out
}

fn template() -> String {
    include_str!("../template/main.rs").replace("\r\n", "\n")
}

// Keep both previews covered even in the public, vendor-free job.
#[test]
fn readme_previews_match_template() {
    let sdk = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let source = template();
    let preview = source.split_once("\nfn serve(").unwrap().0;
    for name in ["README.md", "README_EN.md"] {
        let readme = fs::read_to_string(sdk.join(name))
            .unwrap()
            .replace("\r\n", "\n");
        assert!(
            readme.contains(&format!("```rust\n{preview}```")),
            "{name} template preview differs"
        );
    }
}

#[test]
#[ignore = "requires initialized SDK including the firmware ZIP"]
fn external_project_offline() {
    let sdk = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let tmp = tempfile::Builder::new()
        .prefix("ec200a-sdk-")
        .tempdir()
        .or_else(|_| {
            tempfile::Builder::new()
                .prefix("ec200a-sdk-")
                .tempdir_in(sdk.parent().unwrap())
        })
        .unwrap();
    let base = tmp.path();
    assert!(
        !base
            .canonicalize()
            .unwrap()
            .starts_with(sdk.canonicalize().unwrap())
    );
    // Deliberately use different folder and target names, spaces and Unicode.
    let dir = "独立 board";
    let project = base.join(dir);
    let init = ["init", "--offline", dir, "--name", "board-demo"];
    let portable = invoke(base, &["init", "--offline", "--no-flash-tools"], true);
    assert!(portable.contains("SDK ready"));
    let first = invoke(base, &init, true);
    assert!(first.contains("DRY RUN PASS app=board-demo"));
    assert!(!first.contains("Starting SWDConsole"));
    let manifest = fs::read(project.join("Cargo.toml")).unwrap();
    invoke(base, &init, false);
    assert_eq!(manifest, fs::read(project.join("Cargo.toml")).unwrap());
    let source = fs::read_to_string(project.join("src/main.rs"))
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(source, template());
    assert!(project.join("Cargo.lock").is_file());
    assert!(project.join(".cargo/config.toml").is_file());
    for path in ["vendor", "tools", "link.ld", "ec200a.ld"] {
        assert!(!project.join(path).exists());
    }
    assert!(first.contains("BUILD PASS  app=board-demo"));
    let dist = project.join("dist/board-demo");
    check_image(&dist, "sync");
    // Use a relative manifest from the external CWD and reuse the output safely.
    fs::write(dist.join("keep.txt"), b"keep").unwrap();
    invoke(&project, &["build", "--manifest-path", "Cargo.toml"], true);
    assert_eq!(fs::read(dist.join("keep.txt")).unwrap(), b"keep");
    let bytes = fs::read(dist.join("app.bin")).unwrap();
    let dry = [
        "flash",
        "--manifest-path",
        "Cargo.toml",
        "--dry-run",
        "--ping",
        "--monitor",
    ];
    let report = invoke(&project, &dry, true);
    for marker in [
        "FBF: 13 descriptors OK",
        "BLF directory probe OK",
        "DRY RUN PASS app=board-demo",
    ] {
        assert!(report.contains(marker));
    }
    assert_eq!(report.matches("[SHA256 OK]").count(), 3);
    assert!(!report.contains("Starting SWDConsole"));
    // A user-selected output directory is never recursively emptied.
    fs::write(project.join("keep.txt"), b"keep").unwrap();
    invoke(
        &project,
        &["build", "--project", ".", "--out-dir", "."],
        false,
    );
    assert_eq!(fs::read(project.join("keep.txt")).unwrap(), b"keep");
    let custom = [
        "flash",
        "--project",
        ".",
        "--build",
        "--out-dir",
        "../custom output",
        "--dry-run",
    ];
    let report = invoke(&project, &custom, true);
    assert!(report.contains("DRY RUN PASS app=board-demo"));
    assert_eq!(fs::read(base.join("custom output/app.bin")).unwrap(), bytes);
    // Valid images from another checkout of the same name must not be used.
    invoke(base, &["new", "other", "--name", "board-demo"], true);
    let other = base.join("other");
    let wrong = invoke(
        &other,
        &[
            "flash",
            "--project",
            ".",
            "--out-dir",
            "../custom output",
            "--dry-run",
        ],
        false,
    );
    assert!(wrong.contains("different project"));
    invoke(
        &other,
        &["build", "--project", ".", "--out-dir", "../custom output"],
        false,
    );
    assert_eq!(fs::read(base.join("custom output/app.bin")).unwrap(), bytes);
    fs::write(dist.join("app.bin"), b"damaged").unwrap();
    assert!(invoke(&project, &dry, false).contains("SHA-256"));
    // Build the second independent project with the same executor version
    // as the SDK. No changes to either of the SDK lockfiles.
    let manifest = other.join("Cargo.toml");
    let text = fs::read_to_string(&manifest)
        .unwrap()
        .replace(
            "[dependencies]",
            "[dependencies]\nembassy-executor = \"=0.10.0\"",
        )
        .replace("ec200a-rt = {", "ec200a-rt = { features = [\"embassy\"],")
        .replace("[\"periph\"]", "[\"periph\", \"embassy\"]");
    fs::write(manifest, text).unwrap();
    fs::write(
        other.join("src/main.rs"),
        include_bytes!("../../tests/embassy_entry.rs"),
    )
    .unwrap();
    assert!(
        Command::new("cargo")
            .current_dir(&other)
            .args(["generate-lockfile", "--offline"])
            .status()
            .unwrap()
            .success()
    );
    let report = invoke(
        &other,
        &["flash", "--project", ".", "--build", "--dry-run"],
        true,
    );
    assert!(report.contains("DRY RUN PASS app=board-demo"));
    assert!(!report.contains("Starting SWDConsole"));
    check_image(&other.join("dist/board-demo"), "embassy + ThreadX");
    // Keep the optional RMII path independent of the async executor. The
    // original template already locks net dependencies. No hardware access.
    let manifest = project.join("Cargo.toml");
    let text = fs::read_to_string(&manifest)
        .unwrap()
        .replace(r#"["periph"]"#, r#"["periph", "eth"]"#);
    fs::write(manifest, text).unwrap();
    fs::write(
        project.join("src/main.rs"),
        include_bytes!("../../tests/eth_entry.rs"),
    )
    .unwrap();
    let report = invoke(
        &project,
        &["flash", "--project", ".", "--build", "--dry-run"],
        true,
    );
    assert!(report.contains("DRY RUN PASS app=board-demo"));
    check_image(&dist, "RMII");
    // Exercise the shipped starter files unmodified. Keep these tests serial
    // to avoid racing init's vendor inputs or competing for ARM linker memory.
    for (mode, command) in [("sync", "new"), ("embassy", "new"), ("bringup-eth", "init")] {
        let folder = format!("独立 {mode}");
        let mut args = vec![command, &folder, "--name", "board-demo", "--template", mode];
        if command == "init" {
            args.extend(["--offline", "--no-flash-tools"]);
        }
        let created = invoke(base, &args, true);
        let project = base.join(&folder);
        let lock = fs::read(project.join("Cargo.lock")).unwrap();
        if command == "new" {
            let build = invoke(&project, &["build", "--project", "."], true);
            assert!(build.contains("BUILD PASS  app=board-demo"));
        } else {
            assert!(created.contains("DRY RUN PASS app=board-demo"));
        }
        let report = invoke(&project, &["flash", "--project", ".", "--dry-run"], true);
        assert!(report.contains("DRY RUN PASS app=board-demo"));
        assert!(!report.contains("Starting SWDConsole"));
        assert_eq!(lock, fs::read(project.join("Cargo.lock")).unwrap());
        let src = project.join("src/main.rs");
        let expected: &[u8] = match mode {
            "embassy" => include_bytes!("../template/embassy.rs"),
            "bringup-eth" => include_bytes!("../template/bringup-eth/main.rs"),
            _ => include_bytes!("../template/main.rs"),
        };
        assert_eq!(fs::read(src).unwrap(), expected);
        check_image(
            &project.join("dist/board-demo"),
            &format!("template {mode}"),
        );
    }
    let location = tmp.path().to_owned();
    tmp.close().unwrap();
    assert!(!location.exists());
}

fn check_image(dist: &Path, mode: &str) {
    println!(
        "board-demo {mode} raw: {} B, app.bin: {} B",
        fs::metadata(dist.join("board-demo.raw.bin")).unwrap().len(),
        fs::metadata(dist.join("app.bin")).unwrap().len()
    );
    for (file, passed) in [
        ("check.txt", 28),
        ("verify.txt", 23),
        ("verify_orig_roundtrip.txt", 22),
    ] {
        let report = fs::read_to_string(dist.join(file)).unwrap();
        assert!(
            report.contains(&format!("0 checks failed, {passed} passed)")),
            "{report}"
        );
        if file == "check.txt" {
            for id in ["L1 ", "E8a ", "D2 ", "D3 ", "W1 ", "A1 ", "IRQ1 ", "SDK1 "] {
                assert!(report.contains(&format!("[PASS] {id}")));
            }
        }
        println!(
            "{file}: {}",
            report.lines().find(|l| l.starts_with("RESULT:")).unwrap()
        );
    }
}

#[cfg(unix)]
#[test]
fn windows_only_download_is_rejected_before_project_access() {
    let tmp = tempfile::tempdir().unwrap();
    let output = invoke(
        tmp.path(),
        &["flash", "--project", "does-not-exist", "--build"],
        false,
    );
    assert!(output.contains("only runs on Windows") && output.contains("--dry-run"));
}
