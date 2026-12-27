use super::*;
#[test]
fn inventory_cases() {
    let device = |id: &str, name: &str| Device {
        id: format!(r"USB\VID_{id}\A"),
        name: name.into(),
    };
    let parent = device("2C7C&PID_6005", "USB Composite Device");
    let repl = device("2C7C&PID_6005&MI_20", "REPL (COM120)");
    let at = device("2C7C&PID_6005&MI_03", "AT (COM119)");
    let dl = device("1286&PID_8130", "Quectel USB Download Port");
    let other = device("19D2&PID_1491", "ZTE OBM USB Device");
    let dump = device("2C7C&PID_6000", "Quectel USB Dump Debug Port");
    let inv = |v: &[&Device]| Inventory::from(v.iter().copied().cloned().collect());
    let normal = inv(&[&parent, &repl, &at]);
    for port in [None, Some("COM120")] {
        assert_eq!(normal.target(false, port).unwrap(), "COM120")
    }
    assert!(normal.target(false, Some("COM119")).is_err());
    for group in [
        vec![&parent, &repl, &dl],
        vec![&parent, &repl, &parent],
        vec![&parent, &repl, &repl],
        vec![&parent, &at],
        vec![],
        vec![&parent, &repl, &dump],
    ] {
        assert!(inv(&group).target(false, None).is_err())
    }
    assert_eq!(inv(&[&dl]).target(true, None).unwrap(), dl.id);
    for group in [
        vec![&other],
        vec![&dl, &other],
        vec![&dl, &parent],
        vec![&dump],
    ] {
        assert!(inv(&group).target(true, None).is_err())
    }
    for id in [
        "2ECC&PID_3001",
        "2ECC&PID_3002",
        "2ECC&PID_3003",
        "1286&PID_812A",
        "1286&PID_8181",
    ] {
        let port = device(id, "Quectel USB Download Port");
        assert_eq!(inv(&[&port]).target(true, None).unwrap(), port.id);
        assert!(inv(&[&device(id, "unknown")]).target(true, None).is_err())
    }
}
#[test]
fn vendor_log_and_single_edge() {
    const READY: &str = "please plug in USB device";
    const INIT: &str = "InitializeBL successfully....";
    for failure in [
        "Dircetory have not written permission: example.",
        "Error: Images TIMH and OBMI overlap in flash",
        "Read blf file failed",
        "SWDConsole download images timeout,please increase timeout time to retry",
        "invalid parameters",
    ] {
        let mut p = Progress::default();
        assert!(!p.line(failure, false));
        p.line(INIT, false);
        assert!(!p.line(READY, false));
        p.line("Download Completed successfully", false);
        assert!(!p.confirmed(true, Some(0)));
        assert!(p.failure.unwrap().contains(failure));
    }
    let mut p = Progress::default();
    for s in [
        READY,
        "GenerateTim  Successfully.....",
        "Successfully to prepare temp folder file for wtptp download",
        INIT,
    ] {
        assert!(!p.line(s, false));
        assert!(p.failure.is_none())
    }
    assert!(p.line(READY, false));
    assert!(!p.line(READY, false));
    assert!(!p.confirmed(false, Some(0)));
    p.line("Download Completed successfully", false);
    assert!(p.confirmed(false, Some(0)));
    assert!(!p.confirmed(false, Some(1)));
    let mut skip = Progress::default();
    skip.line(INIT, true);
    assert!(!skip.line(READY, true));
}
#[test]
fn probe_and_copy() {
    let tmp = crate::common::test_dir("stage");
    let folder = tmp.path();
    let probe = folder.join(PROBE);
    let blf = folder.join("synthetic.blf");
    let engine = folder.join("fixture.exe");
    create(&probe, b"keep").unwrap();
    assert!(stage_engine(&blf, folder, &engine, false).is_err());
    assert_eq!(fs::read(&probe).unwrap(), b"keep");
    fs::remove_file(probe).unwrap();
    assert_eq!(stage_engine(&blf, folder, &engine, false).unwrap(), engine);
    create(&engine, b"fixture").unwrap();
    assert!(
        stage_engine(&blf, folder, &engine, true)
            .unwrap_err()
            .to_string()
            .contains("hash mismatch")
    );
}
#[test]
fn ordered_prompt_and_timeout_with_zero_exit() {
    let mut reversed = Progress::default();
    assert!(!reversed.line(
        "please plug in USB device   InitializeBL successfully",
        false
    ));
    assert!(!reversed.attempted);
    let mut p = Progress::default();
    assert!(p.line(
        "InitializeBL successfully   please plug in USB device",
        false
    ));
    assert!(!p.line("please plug in USB device", false));
    p.line(
        "SWDConsole download images timeout,please increase timeout time to retry",
        false,
    );
    p.line("Download Completed successfully", false);
    assert!(!p.confirmed(false, Some(0)));
    assert!(!p.confirmed(true, Some(0)));
}
#[test]
fn probe_is_separate_from_download_and_dry_run() {
    use clap::Parser;
    let args = [
        "ec200a-cli",
        "flash",
        "--app",
        "net_demo",
        "--probe-console",
        "--timeout",
        "3",
    ];
    assert!(crate::Cli::try_parse_from(args).is_ok());
    for flag in ["--skip-boot", "--ping", "--dry-run", "--build"] {
        assert!(crate::Cli::try_parse_from(args.into_iter().chain([flag])).is_err());
    }
    assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--repl-port", "COM19"])).is_err());
}
