//! Public CLI checks. Synthetic data only, no vendor packages or devices needed.
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::RwLock,
    thread,
    time::Duration,
};

// Even an unrelated fork in this test process can inherit a writable executable
// descriptor until exec. Keep all spawns out of the copy (including permissions).
static EXECUTABLE: RwLock<()> = RwLock::new(());

fn installed_cli(dir: &Path) -> PathBuf {
    let exe = dir.join(format!("installed{}", std::env::consts::EXE_SUFFIX));
    let _write = EXECUTABLE.write().unwrap();
    fs::copy(env!("CARGO_BIN_EXE_ec200a-cli"), &exe).unwrap();
    exe
}

fn retry_busy<T>(mut spawn: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut retries = 0;
    loop {
        match spawn() {
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && retries < 20 => {
                retries += 1;
                thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
}

fn run_cli(cmd: &mut Command) -> Output {
    if !cmd.get_envs().any(|(key, _)| key == "EC200A_OUTPUT") {
        cmd.env_remove("EC200A_OUTPUT");
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Drop the read lock before sleeping or waiting. Never rerun a started child.
    let child = retry_busy(|| {
        let _read = EXECUTABLE.read().unwrap();
        cmd.spawn()
    })
    .unwrap_or_else(|e| panic!("failed to start {cmd:?}: {e}"));
    child.wait_with_output().unwrap()
}

#[test]
fn retry_only_busy_spawns_and_stop_at_the_limit() {
    use io::ErrorKind::{ExecutableFileBusy, PermissionDenied};
    let mut attempts = 0;
    let result = retry_busy(|| {
        attempts += 1;
        match attempts {
            1 => Err(ExecutableFileBusy.into()),
            2 => Err(PermissionDenied.into()),
            _ => Ok(()),
        }
    });
    assert_eq!(result.unwrap_err().kind(), PermissionDenied);
    assert_eq!(attempts, 2);

    let mut attempts = 0;
    let result = retry_busy::<()>(|| {
        attempts += 1;
        Err(ExecutableFileBusy.into())
    });
    assert_eq!(result.unwrap_err().kind(), ExecutableFileBusy);
    assert_eq!(attempts, 21);
}

fn scratch() -> tempfile::TempDir {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    fs::create_dir_all(&target).unwrap();
    tempfile::Builder::new()
        .prefix("diagnostics-")
        .tempdir_in(target)
        .unwrap()
}

#[test]
fn doctor_reports_blockers_and_optional_tools_as_json() {
    let tmp = scratch();
    // Use a miniature checkout so the same test sees no proprietary inputs
    // even on a developer machine. No generated files in its SDK tree.
    for stub in [
        "tools/ec200a-cli/Cargo.toml",
        "tools/build/check_image.py",
        "crates/ec200a-rt/Cargo.toml",
        "crates/ec200a-hal/Cargo.toml",
    ] {
        let file = tmp.path().join(stub);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, []).unwrap();
    }
    let missing = tmp.path().join("missing");
    let result = run_cli(
        Command::new(env!("CARGO_BIN_EXE_ec200a-cli"))
            .current_dir(tmp.path())
            .args(["doctor", "--json"])
            .env("EC200A_PYTHON", &missing)
            .env("EC200A_NM", &missing)
            .env_remove("EC200A_FOTA_TOOL")
            .env("EC200A_GDB", &missing),
    );
    assert_eq!(result.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["mode"], "repo");
    assert_eq!(
        Path::new(report["home"].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        tmp.path().canonicalize().unwrap()
    );
    let checks = report["checks"].as_array().unwrap();
    let find = |name: &str| checks.iter().find(|c| c["name"] == name).unwrap();
    for key in ["python3", "nm", "capstone", "BETA0002"] {
        assert_eq!(find(key)["status"], "FAIL");
        assert!(find(key)["fix"].as_str().is_some_and(|s| !s.is_empty()));
    }
    assert_eq!(find("arm-none-eabi-gdb")["status"], "WARN");
    assert_eq!(find("EC200A_FOTA_TOOL")["status"], "WARN");
    assert!(
        find("EC200A_FOTA_TOOL")["fix"]
            .as_str()
            .unwrap()
            .contains("--tool")
    );
    assert_eq!(
        find("SWDConsole.exe")["status"],
        if cfg!(windows) { "WARN" } else { "SKIP" }
    );
    assert!(report["summary"]["fail"].as_u64().unwrap() >= 4);
    assert!(!tmp.path().join("tools/scratch").exists());
    assert!(!tmp.path().join("vendor").exists());
}

// ELF32 with one ARM and one Thumb-2 function. BSS is not stored in the ELF.
fn image() -> Vec<u8> {
    let base = 0x07330000u32;
    let mut elf = vec![0; 52];
    elf[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
    elf[16..20].copy_from_slice(&[2, 0, 40, 0]);
    elf[46..52].copy_from_slice(&[40, 0, 5, 0, 4, 0]);
    let words =
        |elf: &mut Vec<u8>, values: &[u32]| elf.extend(values.iter().flat_map(|w| w.to_le_bytes()));
    words(&mut elf, &[0xe92d4ff0, 0xe24dd0c4]); // 36 + 196 B
    elf.extend([0x30, 0xb5, 0xad, 0xf5, 0x00, 0x6d]); // 12 + 2048 B
    elf.extend([0; 2]);
    let labels = b"\0.text\0.bss\0.symtab\0.strtab\0arm\0thumb\0";
    words(
        &mut elf,
        &[0, 0, 0, 0, 28, base, 8, 0x10012, 32, base + 9, 6, 0x10012],
    );
    elf.extend(labels);
    let sections = elf.len() as u32;
    elf[32..36].copy_from_slice(&sections.to_le_bytes());
    words(&mut elf, &[0; 10]);
    words(&mut elf, &[1, 1, 6, base, 52, 16, 0, 0, 4, 0]);
    words(&mut elf, &[7, 8, 3, base + 16, 68, 12, 0, 0, 4, 0]);
    words(&mut elf, &[12, 2, 0, 0, 68, 48, 4, 1, 4, 16]);
    words(
        &mut elf,
        &[20, 3, 0, 0, 116, labels.len() as u32, 0, 0, 1, 0],
    );
    elf
}

#[test]
fn size_measures_frames_padding_and_threshold_without_building() {
    let tmp = scratch();
    let path = tmp.path().join("test.elf");
    fs::write(&path, image()).unwrap();
    fs::write(tmp.path().join("app.bin"), [0; 5]).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ec200a-cli"));
    cmd.current_dir(tmp.path())
        .args(["size", "--elf", "test.elf"])
        .env("EC200A_NM", tmp.path().join("missing"));
    let out = run_cli(&mut cmd);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("WARN 0x07330008 Thumb") && text.contains("lower bounds"));
    let out = run_cli(cmd.args(["--json", "--top", "1", "--stack-warn", "2060"]));
    assert!(out.status.success());
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["static_bytes"], 32);
    assert_eq!(r["remaining_bytes"], 1_310_720 - 32);
    assert_eq!(r["app_bin_bytes"], 5);
    assert_eq!(r["frames"].as_array().unwrap().len(), 1);
    assert_eq!(r["frames"][0]["name"], "thumb");
    assert_eq!(r["frames"][0]["bytes"], 2060);
    assert_eq!(r["warning_count"], 0);
    // Remove the symbol table and adjacent compressed image.
    let mut stripped = image();
    let header = usize::try_from(u32::from_le_bytes(stripped[32..36].try_into().unwrap())).unwrap();
    stripped[header + 3 * 40 + 4] = 0;
    fs::write(&path, stripped).unwrap();
    fs::remove_file(tmp.path().join("app.bin")).unwrap();
    let out = run_cli(&mut cmd);
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(r["warning"].as_str().unwrap().contains("unstripped"));
    assert!(r["app_bin_bytes"].is_null());
    fs::write(&path, b"not an ELF").unwrap();
    assert_eq!(run_cli(&mut cmd).status.code(), Some(1));
}

#[test]
fn size_follows_interworking_calls_and_labels_missing_edges() {
    let tmp = scratch();
    let path = tmp.path().join("chain.elf");
    let mut elf = image();
    // PUSH 36, BLX from +4 to Thumb +8. PUSH 12, BLX r3, BX lr.
    elf[56..60].copy_from_slice(&0xfaffffffu32.to_le_bytes());
    elf[62..66].copy_from_slice(&[0x98, 0x47, 0x70, 0x47]);
    fs::write(&path, &elf).unwrap();
    let cli = |args: &[&str]| {
        run_cli(
            Command::new(env!("CARGO_BIN_EXE_ec200a-cli"))
                .args(["size", "--elf"])
                .arg(&path)
                .env("EC200A_NM", tmp.path().join("missing"))
                .args(args),
        )
    };
    let out = cli(&["--call-graph", "--top", "1"]);
    assert!(out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout)
            .contains("arm (36 B) -> thumb (12 B) = 48 B +indirect")
    );
    let graph = |entry: &str| {
        let out = cli(&["--call-graph", "--json", "--top", "0", "--entry", entry]);
        assert!(out.status.success());
        let r: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(r["frames"].as_array().unwrap().len(), 0);
        r["call_graph"]["entries"][0].clone()
    };
    let all = cli(&["--call-graph", "--json", "--top", "0", "--stack-warn", "10"]);
    let r: Value = serde_json::from_slice(&all.stdout).unwrap();
    assert_eq!(r["max_frame_bytes"], 36);
    assert_eq!(r["over_threshold"].as_array().unwrap().len(), 2);
    assert_eq!(r["top_frames"], serde_json::json!([]));
    assert_eq!(r["call_graph"]["max_chain_bytes"], 48);
    assert_eq!(r["call_graph"]["max_chain_flags"][0], "+indirect");
    let chain = graph("arm");
    assert_eq!(chain["total_bytes"], 48);
    assert_eq!(chain["path"][1]["call_site"], 0x07330004);
    assert_eq!(chain["path"][1]["via"], "call");
    assert_eq!(chain["flags"][0], "+indirect");
    assert_eq!(graph("0x07330008")["total_bytes"], 12);
    assert!(!cli(&["--entry", "arm"]).status.success());
    assert!(!cli(&["--call-graph", "--entry", "absent"]).status.success());
    // Repoint the branch to the caller, a firmware address, and an unknown APP address.
    for (target, flag) in [
        (0x07330000u32, "+cycle"),
        (0x06ab59a4, "+ffi"),
        (0x07330080, "+unresolved"),
    ] {
        let bl = 0xeb000000 | ((target.wrapping_sub(0x0733000c) >> 2) & 0xffffff);
        elf[56..60].copy_from_slice(&bl.to_le_bytes());
        fs::write(&path, &elf).unwrap();
        let c = graph("arm");
        assert_eq!(c["flags"][0], flag);
        assert_eq!(c["total_bytes"], 36);
    }
}

// No SDK registry dependencies, prebuilt images, Python modules or vendor tools.
#[test]
fn standalone_state_and_current_project() {
    let temp = tempfile::tempdir()
        .or_else(|_| {
            let parent = Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(3)
                .unwrap();
            tempfile::tempdir_in(parent)
        })
        .unwrap();
    let cwd = temp.path();
    let home = cwd.join("private state");
    let sdk = cwd.join("local");
    let exe = installed_cli(cwd);
    let run = |dir: &Path, args: &[&str]| {
        run_cli(
            Command::new(&exe)
                .current_dir(dir)
                .env("EC200A_HOME", &home)
                .env("CARGO_NET_OFFLINE", "true")
                .env_remove("CARGO_TARGET_DIR")
                .args(args),
        )
    };
    let out = run(cwd, &["doctor", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["mode"], "standalone");
    for (field, path) in [
        ("home", home.clone()),
        ("vendor", home.join("vendor")),
        ("venv", home.join("venv")),
    ] {
        assert_eq!(Path::new(r[field].as_str().unwrap()), path);
    }
    let scripts = Path::new(r["scripts"].as_str().unwrap());
    assert_eq!(scripts.parent().unwrap(), home.join("scripts"));
    assert_eq!(scripts.file_name().unwrap().len(), 64);
    assert!(!home.exists());
    for cmd in ["size", "build", "flash"] {
        let mut args = vec![cmd, "--example", "bringup"];
        if cmd == "flash" {
            args.push("--dry-run");
        }
        let out = run(cwd, &args);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("--sdk-root")
        );
    }
    for name in ["ec200a-hal", "ec200a-rt"] {
        let dir = sdk.join("crates").join(name);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname='{name}'\nversion='0.1.0'\nedition='2024'\n"),
        )
        .unwrap();
        fs::write(dir.join("src/lib.rs"), "").unwrap();
    }
    let out = run(cwd, &["new", "board", "--offline", "--sdk-path", "local"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let board = cwd.join("board");
    assert!(board.join("Cargo.lock").is_file());
    let out = run(&board, &["build"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("missing firmware inputs"));
    assert_eq!(fs::read_dir(scripts).unwrap().count(), 5);
    let out = run(&board, &["flash", "--dry-run"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("no SDK build marker"));
    let dist = board.join("dist/board");
    fs::create_dir_all(&dist).unwrap();
    fs::write(
        dist.join(".ec200a-build"),
        format!("{}\nboard\n", board.join("Cargo.toml").display()),
    )
    .unwrap();
    fs::write(dist.join("board.elf"), image()).unwrap();
    let out = run(&board, &["size", "--json", "--call-graph"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let size: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(size.get("example").is_none());
    assert_eq!(size["static_bytes"], 32);
    assert!(size["call_graph"]["deepest"].is_array());
    // An explicit root selects the checkout even from a standalone project.
    for stub in ["tools/ec200a-cli/Cargo.toml", "tools/build/check_image.py"] {
        let file = sdk.join(stub);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, []).unwrap();
    }
    let out = run(&board, &["--sdk-root", "../local", "doctor", "--json"]);
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["mode"], "repo");
    assert_eq!(
        Path::new(report["home"].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        sdk.canonicalize().unwrap()
    );
    let out = run(&board, &["doctor", "--sdk-root", "..", "--json"]);
    let error: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(error["ok"], false);
    assert_eq!(error["stage"], "doctor");
    assert!(String::from_utf8_lossy(&out.stderr).contains("--sdk-root"));
}

// Guard the release LTO result, not a source-level estimate. Keep this out
// of public CI because the five dist builds need the local vendor archive.
#[test]
#[ignore = "requires five release dist builds"]
fn release_stack_budgets() {
    for app in [
        "bringup",
        "embassy_demo",
        "os_demo",
        "net_demo",
        "periph_demo",
    ] {
        let output = run_cli(Command::new(env!("CARGO_BIN_EXE_ec200a-cli")).args([
            "size",
            "--example",
            app,
            "--call-graph",
            "--top",
            "1",
            "--stack-warn",
            "1023",
            "--json",
        ]));
        assert!(output.status.success(), "{app}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["example"], app);
        let graph = &report["call_graph"];
        let largest = report["frames"][0]["bytes"].as_u64().unwrap();
        assert!(largest > 0 && largest < 1024, "{app}: {largest} B");
        assert_eq!(report["warning_count"], 0, "{app}");
        assert!(graph["deepest"][0]["total_bytes"].as_u64().unwrap() >= largest);
        let entries = graph["entries"].as_array().unwrap();
        let entry = |suffix: &str| {
            entries
                .iter()
                .find(|e| e["path"][0]["name"].as_str().unwrap().ends_with(suffix))
                .unwrap_or_else(|| panic!("{app} missing {suffix}"))
        };
        let main = entry("rust_main");
        assert!(
            main["path"][1]["name"]
                .as_str()
                .unwrap()
                .ends_with("__ec200a_start::main")
        );
        if matches!(app, "os_demo" | "periph_demo" | "embassy_demo") {
            let poll = entry("::poll");
            assert!(
                poll["path"][0]["name"]
                    .as_str()
                    .unwrap()
                    .contains("embassy_main_task")
            );
            assert!(
                main["flags"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v == "+indirect")
            );
        }
        if matches!(app, "net_demo" | "os_demo") {
            let worker = entry("__ec200a_trampoline");
            let body = if app == "net_demo" {
                "net_demo::net_bg_worker"
            } else {
                "os_demo::os_bg_entry"
            };
            assert_eq!(worker["path"][1]["name"], body);
            assert!(
                worker["flags"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v == "+ffi")
            );
            assert!(worker["path"].as_array().unwrap().len() > 1);
        }
    }
}

#[test]
fn output_precedence_and_one_error_document() {
    let dir = scratch();
    fs::write(dir.path().join("test.elf"), image()).unwrap();
    let run = |mode: &str, args: &[&str]| {
        run_cli(
            Command::new(env!("CARGO_BIN_EXE_ec200a-cli"))
                .current_dir(dir.path())
                .env("EC200A_OUTPUT", mode)
                .env("CARGO_NET_OFFLINE", "true")
                .env("EC200A_NM", dir.path().join("absent"))
                .args(args),
        )
    };
    let json = |out: Output, code: i32| {
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        assert!(!out.stdout.contains(&0x1b));
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    for (mode, flags) in [
        ("json", vec![]),
        ("verbose", vec!["--json"]),
        ("invalid", vec!["--json"]),
    ] {
        let mut args = vec!["size", "--elf", "test.elf"];
        args.extend(flags);
        let r = json(run(mode, &args), 0);
        assert_eq!(r["ok"], true);
        assert_eq!(r["top_frames"], r["frames"]);
        assert_eq!(r["max_frame_bytes"], 2060);
    }
    for mode in ["json", "invalid"] {
        let out = run(mode, &["size", "--elf", "test.elf", "-v"]);
        assert!(
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains("lower bounds")
        );
    }
    let invalid = run("invalid", &["size", "--elf", "test.elf"]);
    assert!(
        !invalid.status.success()
            && String::from_utf8_lossy(&invalid.stderr).contains("EC200A_OUTPUT")
    );
    for args in [
        &["build", "--project", "missing", "--json"][..],
        &["size", "--elf", "missing", "--json"],
        &["flash", "--project", "missing", "--dry-run", "--json"],
        &["init", ".", "--offline", "--json"],
    ] {
        let error = json(run("compact", args), 1);
        assert_eq!(error["ok"], false);
        assert_eq!(error["stage"], args[0]);
        assert!(error["error"].is_string() && error["failed_checks"].is_array());
        assert!(error["stderr_tail"].is_string() && error.get("log_path").is_some());
    }
    for args in [
        &["build", "--example", "bad"][..],
        &["build", "--json", "-v"],
        &["--json", "flash", "--dry-run", "--bad"],
    ] {
        assert_eq!(json(run("json", args), 2)["stage"], "arguments");
    }
}
