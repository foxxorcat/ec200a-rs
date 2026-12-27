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

#[test]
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
    let init = ["new", dir, "--name", "board-demo"];
    invoke(base, &init, true);
    let manifest = fs::read(project.join("Cargo.toml")).unwrap();
    invoke(base, &init, false);
    assert_eq!(manifest, fs::read(project.join("Cargo.toml")).unwrap());
    assert!(project.join("Cargo.lock").is_file());
    assert!(project.join(".cargo/config.toml").is_file());
    for path in ["vendor", "tools", "link.ld", "ec200a.ld"] {
        assert!(!project.join(path).exists());
    }
    let build = invoke(base, &["build", "--project", dir], true);
    assert!(build.contains("BUILD PASS  app=board-demo"));
    let dist = project.join("dist/board-demo");
    for file in ["check.txt", "verify.txt", "verify_orig_roundtrip.txt"] {
        let report = fs::read_to_string(dist.join(file)).unwrap();
        assert!(report.contains("0 checks failed,"));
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
    // Also build directly from the external CWD with the SDK script and a
    // relative manifest. Reuse this project's output without clearing it.
    fs::write(dist.join("keep.txt"), b"keep").unwrap();
    let direct = Command::new("pwsh")
        .current_dir(&project)
        .env_remove("CARGO_TARGET_DIR")
        .args(["-NoProfile", "-File"])
        .arg(sdk.join("tools/build.ps1"))
        .args(["-ManifestPath", "Cargo.toml"])
        .output()
        .unwrap();
    assert!(
        direct.status.success(),
        "{}",
        String::from_utf8_lossy(&direct.stderr)
    );
    assert_eq!(fs::read(dist.join("keep.txt")).unwrap(), b"keep");
    let bytes = fs::read(dist.join("app.bin")).unwrap();
    println!("board-demo app.bin: {} B", bytes.len());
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
    let location = tmp.path().to_owned();
    tmp.close().unwrap();
    assert!(!location.exists());
}
