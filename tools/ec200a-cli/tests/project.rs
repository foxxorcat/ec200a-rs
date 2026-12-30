//! End-to-end SDK contract. Never enumerate USB or invoke the download engine.
use std::{fs, path::Path, process::Command};

fn invoke(dir: &Path, args: &[&str], success: bool) -> String {
    let r = Command::new(env!("CARGO_BIN_EXE_ec200a-cli"))
        .env_remove("EC200A_OUTPUT")
        .current_dir(dir)
        .env_remove("CARGO_TARGET_DIR")
        .env("CARGO_NET_OFFLINE", "true")
        .arg("--sdk-root")
        .arg(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .unwrap(),
        )
        .args(args)
        .output()
        .unwrap();
    if args.contains(&"--json") {
        assert_eq!(r.status.success(), success, "{args:?} {r:?}");
        assert!(!r.stdout.contains(&0x1b));
        let value: serde_json::Value = serde_json::from_slice(&r.stdout).unwrap();
        assert_eq!(value["ok"], success);
        return String::from_utf8(r.stdout).unwrap();
    }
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
    let json = |dir: &Path, args: &[&str], ok: bool| -> serde_json::Value {
        serde_json::from_str(&invoke(dir, args, ok)).unwrap()
    };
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
    let output = invoke(
        &project,
        &[
            "size",
            "--manifest-path",
            "Cargo.toml",
            "--build",
            "--json",
            "--top",
            "5",
        ],
        true,
    );
    // A successful JSON build must keep the reports from the Python validators
    // out of the result stream.
    let size: serde_json::Value = serde_json::from_str(&output).unwrap();
    assert_eq!(
        size["app_bin_bytes"],
        fs::metadata(dist.join("app.bin")).unwrap().len()
    );
    assert_eq!(size["frames"].as_array().unwrap().len(), 5);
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
    let mut args = custom.to_vec();
    args.push("--json");
    let report = json(&project, &args, true);
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["build"]["app_bin_bytes"], bytes.len());
    assert_eq!(report["status"], "dry_run_pass");
    assert_eq!(fs::read(base.join("custom output/app.bin")).unwrap(), bytes);
    // Valid images from another checkout of the same name must not be used.
    invoke(
        base,
        &[
            "new",
            "other",
            "--name",
            "board-demo",
            "--template",
            "embassy",
        ],
        true,
    );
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
    let failed = json(&project, &["flash", "--dry-run", "--json"], false);
    assert!(failed["error"].as_str().unwrap().contains("SHA-256"));
    // Build the second independent project with the same executor version
    // as the SDK. No changes to either of the SDK lockfiles.
    fs::write(
        other.join("src/main.rs"),
        include_bytes!("../../tests/embassy_entry.rs"),
    )
    .unwrap();
    let report = invoke(
        &other,
        &["flash", "--project", ".", "--build", "--dry-run"],
        true,
    );
    assert!(report.contains("DRY RUN PASS app=board-demo"));
    assert!(!report.contains("Starting SWDConsole"));
    check_image(&other.join("dist/board-demo"), "embassy + ThreadX");
    // Exercise RMII with the original sync manifest, without extra features.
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
            args.extend(["--offline", "--no-flash-tools", "--json"]);
        }
        let created = invoke(base, &args, true);
        let project = base.join(&folder);
        let lock = fs::read(project.join("Cargo.lock")).unwrap();
        if command == "new" {
            let args = if mode == "sync" {
                vec!["build", "--project", "."]
            } else {
                vec!["build", "-v"]
            };
            let build = invoke(&project, &args, true);
            assert!(build.contains("BUILD PASS  app=board-demo"));
            if mode == "sync" {
                assert!(build.trim().lines().count() <= 8 && !build.contains("[PASS]"));
                assert!(build.contains("check_image 28/28 | verify_zip 23/23 | roundtrip 22/22"));
            } else {
                assert!(build.contains("[PASS]") && build.contains("RESULT: ALL PASS"));
            }
        } else {
            let r: serde_json::Value = serde_json::from_str(&created).unwrap();
            assert_eq!(r["project"]["template"], "bringup-eth");
            assert_eq!(r["preflight"]["dry_run"], true);
            assert_eq!(r["preflight"]["build"]["ok"], true);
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
    let report = json(&project, &["build", "--json"], true);
    assert_eq!(report["target"], "board-demo");
    for key in ["zip_path", "app_bin_path"] {
        assert!(Path::new(report[key].as_str().unwrap()).is_file());
    }
    assert_eq!(report["app_bin_sha256"].as_str().unwrap().len(), 64);
    assert!(report["elapsed_ms"].is_number());
    for (name, total) in [("check_image", 28), ("verify_zip", 23), ("roundtrip", 22)] {
        assert_eq!(
            report["checks"][name],
            serde_json::json!({"passed":total,"total":total,"failed":[]})
        );
    }
    let preflight = json(&project, &["flash", "--dry-run", "--json"], true);
    assert_eq!(preflight["zip_path"], report["zip_path"]);
    // Break only the disposable project. A nested build must return its own stage and log.
    fs::write(
        project.join("src/main.rs"),
        "compile_error!(\"intentional failure\");",
    )
    .unwrap();
    for command in [
        &["build", "--json"][..],
        &["flash", "--build", "--dry-run", "--json"],
    ] {
        let failure = json(&project, command, false);
        assert_eq!(failure["stage"], "cargo");
        let path = Path::new(failure["log_path"].as_str().unwrap());
        assert_eq!(path, dist.join("build.log"));
        assert!(
            fs::read_to_string(path)
                .unwrap()
                .contains("intentional failure")
        );
        let tail = failure["stderr_tail"].as_str().unwrap();
        assert!(tail.lines().count() <= 40 && !tail.contains('\x1b'));
        assert!(!dist.join("SHA256SUMS.txt").exists());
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
