use crate::{common::*, dump::Image, rsp::Session, *};
use std::io::{Seek, SeekFrom};

#[test]
fn reject_ambiguous_flags_and_timeouts() {
    let parse = |s: &str| {
        Args::try_parse_from(normalize(
            std::iter::once("ec200a-cli")
                .chain(s.split_whitespace())
                .map(Into::into)
                .collect(),
        ))
        .map(|args| args.command)
    };
    for example in project::EXAMPLES {
        for command in ["build", "size", "flash --dry-run"] {
            assert!(parse(&format!("{command} --example {example}")).is_ok());
            assert!(parse(&format!("{command} --example {example} --project dir")).is_err());
        }
    }
    for ok in [
        "build",
        "size",
        "flash --dry-run",
        "flash --example bringup --build --dry-run --no-flash-tools",
        "fota push --pkg package.bin --dry-run",
        "fota inspect --pkg package.bin --manifest manifest.json --json",
        "fota serve --pkg package.bin --bind 0.0.0.0:8080",
        "fota diff --old a.zip --new b.zip --out dist --tool adiff --json",
        "--sdk-root sdk doctor",
        "new app --sdk-tag v0.1.0",
        "init app --sdk-url file:///local --sdk-rev abc --offline",
    ] {
        assert!(parse(ok).is_ok(), "{ok}");
    }
    for bad in [
        "new app --sdk-path here --sdk-tag v0.1.0",
        "new app --sdk-url file:///local --sdk-path here",
        "init app --sdk-branch main --sdk-rev abc",
        "init app --sdk-tag v1 --sdk-branch main",
        "new app --sdk-tag v1 --sdk-rev abc",
        "doctor --build",
        "fota diff --old a.zip --out dist",
        "fota inspect --json",
        "fota push --pkg p --yes",
        "fota push --pkg p --wait-secs 0",
        "fota serve --pkg p --bind invalid",
        "size --example bringup --project dir",
        "size --example bringup --elf raw",
        "size --elf raw --build",
        "size --example bringup --out-dir foo",
        "size --elf raw --top -1",
        "init --template bringup-eth",
        "init project --template typo",
        "new project --template typo",
        "new project --template embassy --template sync",
        "flash --example --dry-run",
        "flash --example net_demo --dryrun",
        "flash --example net_demo --dry-run --dry-run",
        "flash --example net_demo --example os_demo",
        "flash --example net_demo --skip-boot --repl-port COM19",
        "flash --example invalid",
        "flash --no-flash-tools --example net_demo",
        "flash --dry-run --no-flash-tools --swd-console file --example net_demo",
        "flash --example os_demo --project dir",
        "flash --example net_demo --out-dir dir",
        "build --manifest-path project --example os_demo",
        "flash --example net_demo --repl-port COM0",
        "ramdump --port COM1/other --out dir",
        "gdb --ramdump dir --crash log",
        "gdb --stdio --listen 127.0.0.1:0 --crash log",
        "gdb --crash log -ex bt",
        "gdb --crash log --batch",
        "gdb --session",
        "gdb --session --stdio --crash log",
        "gdb --crash log --stdio --elf app.elf --session",
        "gdb --stdio",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
    for bad in ["0", "-1", "86401", "invalid"] {
        assert!(parse(&format!("ramdump --out dir --block-timeout {bad}")).is_err());
        assert!(parse(&format!("flash --example net_demo --timeout {bad}")).is_err());
    }
    let Cli::Flash(a) = parse("flash --dry-run --example net_demo").unwrap() else {
        panic!()
    };
    assert!(a.dry_run);
    assert!(parse("init --offline --no-flash-tools").is_ok());
    for template in ["sync", "embassy", "bringup-eth"] {
        assert!(parse(&format!("init --offline project --template {template}")).is_ok());
        assert!(parse(&format!("new project --template {template}")).is_ok());
    }
    assert!(parse("flash --example net_demo --dry-run --no-flash-tools").is_ok());
    assert_eq!(a.timeout, 180);
    assert!(parse("gdb --session --stdio").is_ok());
    let port = if cfg!(windows) {
        "com100"
    } else {
        "/dev/ttyUSB7"
    };
    assert!(parse(&format!("ramdump --port {port} --out dir --wait 0")).is_ok());
    let Cli::Gdb(a) = parse("gdb --ramdump dir --elf app.elf -ex bt -ex -ex").unwrap() else {
        panic!()
    };
    assert_eq!(a.commands, ["bt", "-ex"]);
}
#[test]
fn digest_vectors() {
    assert_eq!(
        sha256(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(crc32fast::hash(b"123456789"), 0xcbf43926);
}
fn sample() -> tempfile::TempDir {
    let tmp = test_dir("sample");
    synthetic_fixture(tmp.path(), 450);
    tmp
}
fn overwrite(dir: &Path, addr: usize, data: &[u8]) {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .open(dir.join(FILE))
        .unwrap();
    f.seek(SeekFrom::Start((addr - BASE) as u64)).unwrap();
    f.write_all(data).unwrap();
}
#[test]
fn partial() {
    let img = rsp::crash(SPI).unwrap();
    assert!(img.fatal.contains("utilities.c:2167"));
    let mut s = Session::new(&img);
    assert_eq!(s.reply("g").len(), 17 * 8);
    for (q, a) in [
        ("p6", "cca83307"),
        ("pf", "8c958006"),
        ("pc", "xxxxxxxx"),
        ("p19", "xxxxxxxx"),
        ("m71846fd,4", "020e07d3"),
        ("vMustReplyEmpty", ""),
    ] {
        assert_eq!(s.reply(q), a)
    }
    for q in ["m71846fb,1", "m71846fc,11", "m0,ffffffff", "m680958c,4"] {
        assert_eq!(s.reply(q), "E14")
    }
    for q in [
        "M0,1:ab",
        "X0,1:a",
        "P0=ffffffff",
        "G00",
        "Z0,0,2",
        "z1,0,2",
        "vFlashErase:0,ff",
        "c",
        "s",
        "vCont;c",
        "qRcmd,00",
    ] {
        assert_eq!(s.reply(q), "E01")
    }
}
#[test]
fn large_incomplete_and_conflicting() {
    let mut text = format!(
        "{SPI}\n[12:46] RX CRASH generation=2 text_len=0\nPC=0x1 LR=0x2 SP=0x1000\nSPSR=0x13 DFSR=0x10 DFAR=0x200\n"
    );
    for i in 0..12 {
        text.push_str(&format!(" R{i}=0x{i:x}"))
    }
    let mut hole = text.clone();
    for i in (0..1536).step_by(16) {
        let mut row = format!("\n[12:46] RX [SP+0x{i:02x}]");
        for j in (i..i + 16).step_by(4) {
            row.push_str(&format!(" 0x{j:08x}"))
        }
        text.push_str(&row);
        if i != 16 {
            hole.push_str(&row)
        }
    }
    let img = rsp::crash(&text).unwrap();
    assert_eq!(img.sparse.len(), 1536);
    let mut s = Session::new(&img);
    for (q, a) in [
        ("pb", "0b000000"),
        ("p19", "xxxxxxxx"),
        ("m14b4,4", "b4040000"),
        ("m15fc,4", "fc050000"),
    ] {
        assert_eq!(s.reply(q), a)
    }
    assert_eq!(
        Session::new(&rsp::crash(&hole).unwrap()).reply("m100f,12"),
        "E14"
    );
    for suffix in [
        "CRASH no fatal text\nCRASH no record",
        "CRASH generation=3",
        "R1=0x1234",
        "[SP+0x02] 0x12345678",
        "[SP+0x00] 0xffffffff",
    ] {
        assert!(rsp::crash(&format!("{text}\n{suffix}")).is_err())
    }
    assert!(rsp::crash("PC=0 LR=0 SP=fffffffc\n[SP+0] 12345678 12345678").is_err());
}
#[test]
fn wire() {
    let packet = |s: &str| format!("\x24{s}#{:02x}", s.bytes().fold(0u8, u8::wrapping_add));
    let bytes = format!(
        "$g#00{}-{}{}",
        packet("qfThreadInfo"),
        packet("qsThreadInfo"),
        packet("k")
    );
    let mut out = vec![];
    rsp::serve(&rsp::crash(I2C).unwrap(), bytes.as_bytes(), &mut out).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        format!("-+{}+{}+", packet("m1").repeat(2), packet("l"))
    );
}
#[test]
fn frames_and_pages() {
    let tmp = sample();
    let mut img = Image::load(tmp.path()).unwrap();
    assert!(img.warnings.is_empty());
    let mut s = Session::new(&img);
    for (q, a) in [
        ("qfThreadInfo", "m1,2,3"),
        ("qsThreadInfo", "l"),
        ("pd", "00101007"),
        ("Hg2", "OK"),
        ("p0", "xxxxxxxx"),
        ("p4", "44000000"),
        ("p19", "33000000"),
        ("pf", "38003307"),
        ("Hg3", "OK"),
        ("pc", "99000000"),
        ("pf", hex(&SYNTHETIC_PC.to_le_bytes()).as_str()),
        ("Hg4", "E01"),
        ("mb0020000,4", "3412c0d7"),
        ("M7000000,1:ab", "E01"),
    ] {
        assert_eq!(s.reply(q), a)
    }
    for q in ["m7fffffc,1", "m7fffffb,2", "mb0027fff,2", "m5ffffff,2"] {
        assert_eq!(s.reply(q), "E14")
    }
    img.tasks = img.tasks.iter().cycle().take(129).cloned().collect();
    let mut s = Session::new(&img);
    assert_eq!(s.reply("qfThreadInfo").split(',').count(), 128);
    for (q, a) in [
        ("qsThreadInfo", "m81"),
        ("qsThreadInfo", "l"),
        ("T81", "OK"),
        ("T82", "E01"),
        ("Hg81", "OK"),
    ] {
        assert_eq!(s.reply(q), a)
    }
    assert!(s.reply("qThreadExtraInfo,81").contains(&hex(b"reactor")));
}
#[test]
fn invalid_images() {
    let tmp = sample();
    let dir = tmp.path();
    let fails = |s: &str| assert!(Image::load(dir).err().unwrap().to_string().contains(s));
    overwrite(dir, EE, &[0, 0]);
    fails("magic");
    overwrite(dir, EE, &[0xe2, 0x57]);
    overwrite(dir, EE + 16, b"!");
    fails("differ");
    fs::write(dir.join("com_EE_Hbuf.bin"), [0; 780]).unwrap();
    fails("checksum");
    fs::write(dir.join(FILE), [0; 64]).unwrap();
    fails("expected");
}
#[test]
fn regions_and_origin() {
    let tmp = sample();
    let dir = tmp.path();
    overwrite(dir, SP, &words(&[0x55aa]));
    overwrite(dir, 0x06b47a8c, &words(&[TCB as u32 + 256]));
    fs::remove_file(dir.join("COM_DTCM.BIN")).unwrap();
    let img = Image::load(dir).unwrap();
    assert!(img.warnings.join(" ").contains("stack copy differs"));
    assert_eq!(word(img.read(SP as u32, 4).unwrap(), 0), 0x55aa);
    assert_eq!(img.tasks.len(), 4);
    assert_eq!(img.tasks[2].regs, [None; 17]);
    assert_eq!(Session::new(&img).reply("mb0020000,1"), "E14");
    overwrite(dir, 0x0676cbae, &[0; 16]);
    assert!(
        Image::load(dir)
            .err()
            .unwrap()
            .to_string()
            .contains("BETA0905 mismatch")
    );
}
#[test]
fn invalid_tasks() {
    let tmp = sample();
    let dir = tmp.path();
    overwrite(dir, TCB + 0x108, &words(&[0xd4000000]));
    let img = Image::load(dir).unwrap();
    assert_eq!(img.tasks[1].regs, [None; 17]);
    assert!(img.warnings[0].contains("bad SP"));
    overwrite(dir, TCB + 0x88, &words(&[TCB as u32]));
    let img = Image::load(dir).unwrap();
    assert_eq!(img.tasks.len(), 1);
    assert!(img.warnings[0].contains("cycle"));
}
#[test]
#[ignore = "requires net_demo dist and arm-none-eabi-readelf"]
fn cfi_guards() {
    let tmp = test_dir("cfi");
    fixture(tmp.path(), 450);
    let mut img = Image::load(tmp.path()).unwrap();
    let elf = fs::read(repo().join("dist/net_demo/net_demo.elf")).unwrap();
    cfi::check_app(&img, &elf).unwrap();
    assert!(cfi::build(&img).unwrap().is_none());
    let p = 0x06949820 - BASE;
    img.ddr[p..p + 12].copy_from_slice(&words(&[0xe8a0ffff, 0xe10f1000, 0xe5801000]));
    let helper = cfi::build(&img).unwrap().unwrap();
    let labels = String::from_utf8_lossy(&helper);
    assert!(labels.contains("ee_save") && !labels.contains("tx_wait"));
    let file = tmp.path().join("sample.elf");
    fs::write(&file, helper).unwrap();
    let result = std::process::Command::new("arm-none-eabi-readelf")
        .arg("--debug-dump=frames")
        .arg(file)
        .output()
        .unwrap();
    assert!(result.status.success());
    let frames = String::from_utf8_lossy(&result.stdout);
    assert!(frames.contains("pc=06949824..0694982c"));
    assert_eq!(frames.matches(" FDE ").count(), 1);
    img.ddr[p] = 0;
    assert!(cfi::build(&img).unwrap().is_none());
    img.ddr[0x07330010 - BASE] ^= 1;
    assert!(cfi::check_app(&img, &elf).is_err());
    assert!(cfi::check_app(&img, &[0; 780]).is_err());
}
