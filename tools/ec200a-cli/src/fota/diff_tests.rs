use super::*;
use crate::{common::test_dir, fota::Input};
use std::{
    env,
    io::{Cursor, Write},
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn blf(diff: bool) -> String {
    let mut blf = String::from("fixture\r\n");
    for i in 1..=14 {
        let enable = u8::from(!diff || (4..=8).contains(&i));
        blf.push_str(&format!("{i}_Image_Enable = {enable}\r\n"));
    }
    if diff {
        blf.push_str("\r\n");
    }
    blf
}

fn image(id: u8) -> Vec<u8> {
    vec![0x5d, 0, 0, 0x10, 0, 1, 0, 0, 0, 0, 0, 0, 0, id]
}

fn bundle(id: u8, change: &str) -> Vec<u8> {
    let app = image(id);
    let mut fbf = vec![0; 9_534_100];
    fbf[APP_START..APP_START + WINDOW].fill(0xff);
    fbf[APP_START..APP_START + app.len()].copy_from_slice(&app);
    fbf[APP_SIZE] = 16;
    for i in 0..16 {
        fbf[APP_CHECK + i % 4] ^= fbf[APP_START + i];
    }
    match change {
        "descriptor" => fbf[APP_CHECK] ^= 1,
        "padding" => fbf[APP_START + 22] ^= 1,
        "outside" => fbf[APP_START - 1] ^= 1,
        _ => (),
    }
    let inner = format!("{TOP}/{TOP}/");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut file = |name: &str, data: &[u8]| {
        zip.start_file(format!("{inner}{name}"), options).unwrap();
        zip.write_all(if change == name { b"changed" } else { data })
            .unwrap();
    };
    file("app.bin", &app);
    file("FALCON_CP_MIFI_TX_lzma.bin", b"oslo");
    file("updater.bin", b"updater");
    file(CONFIG, blf(false).as_bytes());
    file("FLCN/hotfix.bin", b"fixture");
    file(&format!("{PREFIX}_fbf.bin"), &fbf);
    zip.finish().unwrap().into_inner()
}

#[test]
fn reject_zip_and_fbf_changes_before_launch() {
    let a = bundle(b'A', "");
    for change in [
        "FALCON_CP_MIFI_TX_lzma.bin",
        "updater.bin",
        CONFIG,
        "FLCN/hotfix.bin",
        "descriptor",
        "padding",
        "outside",
    ] {
        let tmp = test_dir("different-");
        let result = stage_pair(tmp.path(), &a, &bundle(b'B', change));
        assert!(result.is_err(), "accepted change: {change}");
    }
    let tmp = test_dir("same-");
    assert!(stage_pair(tmp.path(), &a, &a).is_err());
}

#[test]
fn official_command_shape_and_validated_output_only() {
    let tmp = test_dir("fake adiff ");
    let root = tmp.path();
    let exe = root.join(format!("fixture{}", env::consts::EXE_SUFFIX));
    // rustc owns and closes the executable before returning. The test process
    // never opens it for writing, even while unrelated tests are forking.
    let status = Command::new("rustc")
        .env("TEMP", root)
        .env("TMP", root)
        .env("TMPDIR", root)
        .arg("--edition=2024")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/adiff.rs"))
        .arg("-o")
        .arg(&exe)
        .status()
        .unwrap();
    assert!(status.success());
    for suffix in ["cmd", "bat"] {
        let script = root.join(format!("fixture.{suffix}"));
        fs::copy(&exe, &script).unwrap();
        assert!(tool(Some(script)).is_err());
    }
    let a = bundle(b'A', "");
    let b = bundle(b'B', "");
    fs::write(root.join("old.zip"), &a).unwrap();
    fs::write(root.join("new.zip"), &b).unwrap();
    let opts = || Options {
        old: root.join("old.zip"),
        new: root.join("new.zip"),
        out: root.join("out"),
        tool: Some(exe.clone()),
        json: true,
    };
    let called = root.join("called");
    let pkg = root.join("out/package.bin");
    assert!(run(opts()).is_err()); // Matching synthetic bases cannot pass production checks.
    assert!(!called.exists());
    let stage = test_dir("profile-");
    let (base, _, _) = stage_pair(stage.path(), &a, &b).unwrap();
    let synthetic = Baseline {
        members: &base,
        blf: &sha256(blf(false).as_bytes()),
        diff_blf: &sha256(blf(true).as_bytes()),
    };
    let invalid = Baseline {
        diff_blf: "wrong",
        ..synthetic
    };
    assert!(generate(opts(), &invalid).is_err());
    assert!(!called.exists());
    for length in [0, 7, 2057, 4096, 2056] {
        fs::write(root.join("length"), length.to_string()).unwrap();
        let result = generate(opts(), &synthetic);
        assert!(called.exists(), "{result:?}");
        fs::remove_file(&called).unwrap();
        assert_eq!(result.is_ok(), length == 2056, "{result:?}");
        assert_eq!(pkg.exists(), length == 2056);
    }
    let package = Package::load(Input {
        pkg,
        manifest: None,
    })
    .unwrap();
    assert_eq!(package.bytes, vec![0x42; 2056]);
    let m = package.manifest.unwrap();
    assert_eq!(m.old_app_sha256, sha256(&image(b'A')));
    assert_eq!(m.new_app_sha256, sha256(&image(b'B')));
    assert!(generate(opts(), &synthetic).is_err());
    assert!(!called.exists());
}
