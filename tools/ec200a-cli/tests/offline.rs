//! Host-only process tests. The ignored cases need local builds, tools or captures.
mod common;
use common::*;
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
};
fn cli() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ec200a-cli"));
    cmd.env_remove("EC200A_OUTPUT").current_dir(repo());
    cmd
}
fn run(cmd: &mut Command) -> String {
    let r = cmd.output().unwrap();
    let output = format!(
        "{}\n{}",
        String::from_utf8_lossy(&r.stdout),
        String::from_utf8_lossy(&r.stderr)
    )
    .replace('\\', "/");
    // Never print private symbols, memory, or thread lists on assertion failure.
    assert!(r.status.success(), "process exited {}", r.status);
    assert!(!output.contains("Error in sourced command file"));
    output
}
fn markers(s: &str, items: &[&str]) {
    for item in items {
        assert!(s.contains(item), "missing {item}")
    }
}
fn gdb(source: &str, path: &std::path::Path, commands: &[&str]) -> String {
    gdb_with_elf(
        source,
        path,
        commands,
        repo().join("dist/net_demo/net_demo.elf"),
    )
}
fn gdb_with_elf(source: &str, path: &std::path::Path, commands: &[&str], elf: PathBuf) -> String {
    let mut cmd = cli();
    cmd.args(["gdb", source])
        .arg(path)
        .arg("--elf")
        .arg(elf)
        .arg("--batch");
    for op in commands {
        cmd.args(["-ex", op]);
    }
    let s = run(&mut cmd);
    markers(&s, &["detached]"]);
    s
}
#[test]
#[ignore = "requires vendor ZIP and dist builds"]
fn five_dry_runs() {
    for app in [
        "bringup",
        "embassy_demo",
        "os_demo",
        "net_demo",
        "periph_demo",
    ] {
        let output = run(cli().args(["flash", "--example", app, "--dry-run", "--monitor"]));
        markers(
            &output,
            &[
                "FBF: 13 descriptors OK",
                "EraseOnly #1 enable=1",
                "FS_U / FS_B / WIFI / CALW",
                "BLF directory probe OK",
                &format!("DRY RUN PASS example={app}"),
            ],
        );
        assert_eq!(output.matches("[SHA256 OK]").count(), 3);
        let blf = output
            .lines()
            .find_map(|s| s.strip_prefix("BLF: "))
            .unwrap();
        let path = PathBuf::from(blf);
        let stage = path.ancestors().nth(3).unwrap();
        #[cfg(windows)]
        {
            let copy = format!("{}/SWDConsole.exe", stage.display());
            markers(
                &output,
                &[
                    &format!("Staged SWDConsole SHA256 OK: {copy}"),
                    &format!("Command: \"{copy}\" -f \"{blf}\" -n 1 -t 180"),
                ],
            );
        }
        #[cfg(unix)]
        assert!(output.contains("SWDConsole validation skipped"));
        assert!(!stage.exists());
    }
}
#[test]
#[ignore = "requires vendor ZIP and dist builds"]
fn temp_fallback() {
    // Force failure regardless of the account's normal TEMP permissions.
    let tmp = test_dir("temp-blocked");
    let file = tmp.path().join("file");
    fs::write(&file, b"keep").unwrap();
    let out = run(cli()
        .env("TMP", &file)
        .env("TEMP", &file)
        .env("TMPDIR", &file)
        .args([
            "flash",
            "--example",
            "net_demo",
            "--dry-run",
            "--no-flash-tools",
        ]));
    markers(
        &out,
        &[
            "TEMP unavailable",
            "tools/scratch/fw-",
            "SWDConsole validation skipped",
            "DRY RUN PASS",
        ],
    );
    assert_eq!(fs::read(file).unwrap(), b"keep");
    let blf = out.lines().find_map(|s| s.strip_prefix("BLF: ")).unwrap();
    assert!(
        !std::path::Path::new(blf)
            .ancestors()
            .nth(3)
            .unwrap()
            .exists()
    );
}
fn text_check(s: &str, app: &str, sp: &str, w: &str, r9: &str) {
    markers(
        s,
        &[
            "Thread 1 (CRASH snapshot)",
            &format!("examples/{app}/src/main.rs\" starts at address"),
            "rust_main",
            "detached]",
        ],
    );
    for (reg, v) in [
        ("pc", "0x680958c"),
        ("lr", "0x6809617"),
        ("sp", sp),
        ("r6", "0x733a8cc"),
        ("r7", "0x733ace0"),
        ("r8", "0x3"),
        ("r9", r9),
        ("r0", "<unavailable>"),
        ("r12", "<unavailable>"),
        ("cpsr", "<unavailable>"),
    ] {
        assert!(
            s.lines().any(|l| l.split_whitespace().take(2).eq([reg, v])),
            "missing {reg}"
        );
    }
    let row = format!("{sp}:");
    assert!(s.lines().any(|l| l.split_whitespace().eq([
        &row[..],
        w,
        "0x200001d3",
        "0x0733a8cc",
        "0x0683d553"
    ])));
}
const TEXT_OPS: [&str; 4] = [
    "info threads",
    "info registers",
    "x/4wx $sp",
    "info line rust_main",
];
#[test]
#[ignore = "requires dist builds and GNU ARM debugging tools"]
fn spi_stdio() {
    let temp = test_dir("spi");
    let log = temp.path().join("spi.log");
    fs::write(&log, SPI).unwrap();
    let s = gdb("--crash", &log, &TEXT_OPS);
    text_check(&s, "net_demo", "0x71846fc", "0x070e0200", "0x10")
}
#[test]
#[ignore = "requires dist builds and GNU ARM debugging tools"]
fn i2c_tcp() {
    let mut proc = cli()
        .args(["gdb", "--crash", "-", "--listen", "127.0.0.1:0"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    proc.stdin
        .take()
        .unwrap()
        .write_all(I2C.as_bytes())
        .unwrap();
    let mut lines = BufReader::new(proc.stderr.take().unwrap()).lines();
    assert!(lines.next().unwrap().unwrap().contains("utilities.c:2167"));
    let target = lines.next().unwrap().unwrap();
    assert!(target.starts_with("target remote 127.0.0.1:"));
    let mut cmd =
        Command::new(env::var_os("EC200A_GDB").unwrap_or_else(|| "arm-none-eabi-gdb".into()));
    cmd.env_remove("EC200A_OUTPUT").current_dir(repo()).args([
        "-nx",
        "-nh",
        "-batch",
        "-iex",
        "set auto-load off",
        "dist/periph_demo/periph_demo.elf",
        "-ex",
        &target,
    ]);
    for op in TEXT_OPS {
        cmd.args(["-ex", op]);
    }
    let s = run(cmd.args(["-ex", "detach"]));
    assert!(proc.wait().unwrap().success());
    text_check(&s, "periph_demo", "0x716487c", "0x07127ec0", "0x1");
}
#[test]
#[ignore = "requires dist builds and GNU ARM debugging tools"]
fn synthetic_frames_and_fallback() {
    let temp = test_dir("sample & spaces");
    fixture(temp.path(), 450);
    let s = gdb(
        "--ramdump",
        temp.path(),
        &[
            "info threads",
            "bt 3",
            "x/wx $sp+1204",
            "set language c",
            "x/wx &__bss_start",
            "set language auto",
            "x/wx 0xb0020000",
            "thread 2",
            "info registers sp r4 r0",
            "thread 3",
            "info registers sp r12",
            "bt 3",
            "thread 1",
        ],
    );
    markers(
        &s,
        &[
            "0/7 sites verified",
            "rust_mai tcb=",
            "writer tcb=",
            "reactor tcb=",
            "0xcafed00d",
            "0xd7c01234",
            "0x06809617",
            "0x7105000",
            "0x7109000",
        ],
    );
    assert!(!s.contains("add symbol table"));
    assert!(s.matches("net_demo::_::__ec200a_start::main").count() >= 2);
    assert!(s.matches("#2  0x06809616").count() >= 2);
    for pair in [["r0", "<unavailable>"], ["r4", "0x44"], ["r12", "0x99"]] {
        assert!(s.lines().any(|l| l.split_whitespace().take(2).eq(pair)))
    }
}
fn paired_net_demo() -> (PathBuf, PathBuf) {
    let dir = env::var_os("EC200A_TEST_RAMDUMP")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo().join("tools/scratch/real_ramdump_20261227"));
    // The historical DDR snapshot must match the archived ELF byte-for-byte.
    // Synthetic tests always use the current build instead.
    let archived = repo().join("dist/net_demo-4721b65/net_demo.elf");
    let elf = env::var_os("EC200A_TEST_ELF")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            if archived.is_file() {
                archived
            } else {
                repo().join("dist/net_demo/net_demo.elf")
            }
        });
    (dir, elf)
}

#[test]
#[ignore = "requires private 20261227 capture, run with --include-ignored"]
fn real_net_demo() {
    let (dir, elf) = paired_net_demo();
    let out = gdb_with_elf(
        "--ramdump",
        &dir,
        &[
            "info threads",
            "thread 1",
            "bt 4",
            "x/wx $sp+44",
            "thread 184",
            "bt 6",
            "frame 4",
            "x/wx $sp+1204",
            "thread 186",
            "bt 4",
            "thread 187",
            "bt 4",
        ],
        elf,
    );
    markers(&out, &["7/7 sites verified", "contexts=187"]);
    let ids: Vec<usize> = out
        .lines()
        .filter(|l| l.contains(" tcb=") && l.contains("Thread "))
        .filter_map(|l| {
            l.trim_start_matches('*')
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
        .collect();
    assert_eq!(ids, (1..=187).collect::<Vec<_>>());
    let mut sections = out.split("[Switching to thread ").skip(1);
    for (id, expected) in [
        (
            "1 ",
            &[
                "ee_save",
                "ee_entry",
                "assert_entry",
                "0x06a21b9a",
                "0x06a21b9b",
            ][..],
        ),
        (
            "184 ",
            &[
                "tx_wait",
                "osa_wait",
                "ql_wait",
                "net_demo::rust_main",
                "main.rs:1326",
                "embassy.rs:425",
                "0x715830c:",
                "0x00003460",
            ],
        ),
        (
            "186 ",
            &["tx_sleep", "net_reactor_entry", "async_io.rs:408"],
        ),
        ("187 ", &["tx_sleep", "net_bg_worker", "main.rs:427"]),
    ] {
        let s = sections.next().unwrap();
        assert!(s.starts_with(id));
        markers(s, expected)
    }
}

#[test]
fn stdio_snapshot_without_elf_or_vendor_files() {
    let temp = test_dir("stdio sample");
    synthetic_fixture(temp.path(), 450);
    let mut child = cli()
        .args(["gdb", "--stdio", "--ramdump"])
        .arg(temp.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"$pf#d6+$k#6b")
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    assert!(result.stdout.starts_with(b"+$48003307#"));
}

fn stack_report(
    dir: &std::path::Path,
    args: &[&str],
    elf: Option<&std::path::Path>,
) -> serde_json::Value {
    let mut cmd = cli();
    cmd.args(["stacks", "--dump"])
        .arg(dir)
        .args(args)
        .arg("--json");
    if let Some(elf) = elf {
        cmd.arg("--elf").arg(elf);
    }
    let out = cmd.output().unwrap();
    assert!(out.status.success());
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn stacks_synthetic_json_and_validation() {
    use std::io::{Seek, SeekFrom};
    let tmp = test_dir("stack test");
    let dir = tmp.path();
    synthetic_fixture(dir, 450);
    let put = |addr: usize, data: &[u8]| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .open(dir.join(FILE))
            .unwrap();
        file.seek(SeekFrom::Start((addr - BASE) as u64)).unwrap();
        file.write_all(data).unwrap();
    };
    // First is current. The EE SP and the last saved SP intentionally differ.
    put(SP - 4096, &[0xef; 4096]);
    put(TCB + 0x44, &words(&[SYNTHETIC_PC | 1]));
    put(SP + 0x4000 - 4096, &[0xef; 2048]);
    put(SP + 0x8000 - 4096 + 32, &[0xef; 512]);
    let report = stack_report(dir, &[], None);
    assert_eq!(report["total"], 3);
    assert_eq!(report["measured"], 2);
    assert_eq!(report["warn_count"], 1);
    assert_eq!(report["overflow_risk_count"], 1);
    assert!(report["app_count"].is_null());
    let rows = report["threads"].as_array().unwrap();
    assert_eq!(rows[0]["name"], "writer");
    assert_eq!(rows[0]["status"], "WARN");
    assert_eq!(rows[0]["peak_pct"], 87.5);
    assert_eq!(rows[0]["current_used"], 0x3000 + 44);
    assert_eq!(rows[1]["current"], true);
    assert_eq!(rows[1]["current_used"], 0x3000);
    assert_eq!(rows[1]["peak_used"], 0x3000);
    assert_eq!(rows[2]["status"], "OVERFLOW_RISK");
    assert!(rows[2]["peak_pct"].is_null());
    let top = stack_report(dir, &["--top", "1", "--sort", "free"], None);
    assert_eq!(top["threads"][0]["free_bytes"], 0);
    assert_eq!(top["warn_count"], 1);
    let filtered = stack_report(
        dir,
        &["--filter", "WRit", "--sort", "used", "--warn-pct", "100"],
        None,
    );
    assert_eq!(filtered["matched"], 1);
    assert_eq!(filtered["warn_count"], 0);
    let summary = stack_report(dir, &["--sort", "size", "--top", "0"], None);
    assert_eq!(summary["threads"].as_array().unwrap().len(), 0);
    assert_eq!(summary["overflow_risk_count"], 1);
    let invoke = || {
        let mut cmd = cli();
        cmd.args(["stacks", "--dump"]).arg(dir);
        cmd
    };
    assert_eq!(
        invoke()
            .args(["--warn-pct", "101"])
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
    // Reject a bad TCB address rather than reporting a plausible prefix.
    put(TCB + 0x88, &words(&[TCB as u32 + 1]));
    let bad = invoke().arg("--json").output().unwrap();
    assert!(!bad.status.success());
    let error: serde_json::Value = serde_json::from_slice(&bad.stdout).unwrap();
    assert_eq!(error["ok"], false);
    assert!(error["error"].as_str().unwrap().contains("unaligned"));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("unaligned"));
}

#[test]
fn stacks_marks_only_matched_elf_code() {
    use std::io::{Seek, SeekFrom};
    let tmp = test_dir("stack elf");
    let dir = tmp.path();
    synthetic_fixture(dir, 450);
    let mut ddr = fs::OpenOptions::new()
        .write(true)
        .open(dir.join(FILE))
        .unwrap();
    ddr.seek(SeekFrom::Start((TCB + 0x44 - BASE) as u64))
        .unwrap();
    ddr.write_all(&words(&[SYNTHETIC_PC | 1])).unwrap();
    drop(ddr);
    let path = dir.join("board.elf");
    let mut elf = vec![0; 52];
    elf[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
    elf[16..20].copy_from_slice(&words(&[(40 << 16) | 2]));
    elf[28..32].copy_from_slice(&words(&[52]));
    elf[42..46].copy_from_slice(&words(&[(1 << 16) | 32]));
    elf.extend(words(&[1, 84, 0x07330000, 0x07330000, 128, 128, 5, 4]));
    elf.extend([0x55; 128]);
    fs::write(&path, &elf).unwrap();
    let result = stack_report(dir, &[], Some(&path));
    assert_eq!(result["app_count"], 1);
    assert_eq!(result["threads"][0]["graph_entry"], SYNTHETIC_PC);
    assert_eq!(result["threads"][0]["measurement"], "unfilled");
    elf[84] ^= 1;
    fs::write(&path, &elf).unwrap();
    let bad = cli()
        .args(["stacks", "--dump"])
        .arg(dir)
        .arg("--elf")
        .arg(path)
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("ELF mismatch"));
}

#[test]
#[ignore = "requires the private 187-thread reference dump and matching ELF"]
fn stacks_paired_net_demo() {
    let (dir, elf) = paired_net_demo();
    let report = stack_report(&dir, &["--top", "1024"], Some(&elf));
    let threads = report["threads"].as_array().unwrap();
    assert_eq!(threads.len(), 187);
    assert_eq!(report["measured"], 184);
    assert_eq!(report["warn_count"], 2);
    assert_eq!(report["overflow_risk_count"], 2);
    assert_eq!(report["app_count"], 3);
    assert!(
        threads
            .iter()
            .any(|t| t["current"] == true && t["current_used"].is_number() && t["app"] == false)
    );
    assert!(
        threads
            .iter()
            .any(|t| t["name"] == "tcpip_th" && t["peak_used"].is_null())
    );
    for t in threads {
        if let Some(peak) = t["peak_used"].as_u64() {
            assert!(t["current_used"].as_u64().unwrap() <= peak);
            assert!(peak + t["free_bytes"].as_u64().unwrap() == t["stack_size"].as_u64().unwrap());
        }
        if t["app"] == true {
            assert!(matches!(
                t["name"].as_str(),
                Some("rust_mai" | "net_bg" | "net_reac")
            ));
            assert!(t["peak_used"].as_u64().unwrap() > 0);
            let addr = t["graph_entry"].as_u64().unwrap();
            let out = cli()
                .args(["size", "--elf"])
                .arg(&elf)
                .args(["--call-graph", "--entry", &format!("{addr:#x}"), "--json"])
                .output()
                .unwrap();
            assert!(out.status.success());
            let size: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert!(
                size["call_graph"]["entries"][0]["total_bytes"]
                    .as_u64()
                    .unwrap()
                    > 0
            );
        }
    }
}
