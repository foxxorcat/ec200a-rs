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
    cmd.current_dir(repo());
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
    cmd.current_dir(repo()).args([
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
#[test]
#[ignore = "requires private 20261227 capture, run with --include-ignored"]
fn real_net_demo() {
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
