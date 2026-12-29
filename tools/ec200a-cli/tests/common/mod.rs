//! Public test vectors only. No USB input and no production address shortcuts.
use std::{
    fs,
    path::{Path, PathBuf},
};
pub const SPI: &str = "PC=0x0680958c LR=0x06809617 SP=0x071846fc
R6=0x0733a8cc R7=0x0733ace0 R8=0x00000003 R9=0x00000010
[SP+0x00] 0x070e0200 0x200001d3 0x0733a8cc 0x0683d553
FATAL text: ASSERT utilities.c:2167 mode=1 expr=Task switch out, But INT disable: 0x37f3";
pub const I2C: &str = "PC=0x0680958c LR=0x06809617 SP=0x0716487c
R6=0x0733a8cc R7=0x0733ace0 R8=0x00000003 R9=0x00000001
[SP+0x00] 0x07127ec0 0x200001d3 0x0733a8cc 0x0683d553
FATAL text: ASSERT utilities.c:2167 mode=1 expr=Task switch out, But INT disable: 0xd85";
pub const BASE: usize = 0x06000000;
pub const TCB: usize = 0x07000000;
pub const SP: usize = 0x07101000;
pub const EE: usize = 0x079a6020;
pub const FILE: &str = "com_DDR_RW.bin";
pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_owned()
}
pub fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}
fn put(b: &mut [u8], addr: usize, data: &[u8]) {
    b[addr - BASE..addr - BASE + data.len()].copy_from_slice(data)
}
pub fn fixture_layout() -> (u32, usize) {
    // .bss may start after alignment padding absent from the raw image.
    let symbols = std::process::Command::new("arm-none-eabi-readelf")
        .arg("-Ws")
        .arg(repo().join("dist/net_demo/net_demo.elf"))
        .output()
        .unwrap();
    assert!(symbols.status.success());
    let table = String::from_utf8_lossy(&symbols.stdout);
    let address = |name| {
        let line = table
            .lines()
            .find(|line| line.split_whitespace().last() == Some(name))
            .unwrap();
        u32::from_str_radix(line.split_whitespace().nth(1).unwrap(), 16).unwrap()
    };
    // The exported macro shim is only a few instructions. Simulate a PC
    // inside Port3::open inlined in the Rust main body, past the prologue.
    // Two Rust frames then unwind to the synthetic OSLO return address.
    let main = table
        .lines()
        .find(|line| line.ends_with("__ec200a_start4main"))
        .unwrap();
    let fields: Vec<_> = main.split_whitespace().collect();
    assert!(fields[2].parse::<usize>().unwrap() > 0x40);
    let pc = address(fields[7]) + 0x40;
    let bss = address("__bss_start") as usize;
    (pc, bss)
}

pub fn fixture(dir: &Path, kind: u16) {
    let (pc, bss) = fixture_layout();
    let raw = fs::read(repo().join("dist/net_demo/net_demo.raw.bin")).unwrap();
    fixture_with_app(dir, kind, pc, bss, &raw);
}

// Unit tests exercise thread parsing and transport without an ELF or ARM binutils.
pub const SYNTHETIC_PC: u32 = 0x07330048;
pub fn synthetic_fixture(dir: &Path, kind: u16) {
    fixture_with_app(dir, kind, SYNTHETIC_PC, 0x07330100, &[0x55; 128]);
}
fn fixture_with_app(dir: &Path, kind: u16, pc: u32, bss: usize, raw: &[u8]) {
    fs::create_dir_all(dir).unwrap();
    let mut ee = vec![0u8; 780];
    ee[2..4].copy_from_slice(&kind.to_le_bytes());
    ee[12..22].copy_from_slice(b"synthetic!");
    let mut regs: Vec<u32> = (0..13).collect();
    regs[11] = SP as u32 + 1200;
    regs.extend([SP as u32, pc, pc, 0x13]);
    ee[112..180].copy_from_slice(&words(&regs));
    ee[192] = 2;
    let sum = ee
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&p| u32::from(u16::from_le_bytes(p)))
        .sum::<u32>();
    fs::write(dir.join("com_EE_Hbuf.bin"), &ee).unwrap();
    let mut dtcm = vec![0; 32768];
    dtcm[..4].copy_from_slice(&0xd7c01234u32.to_le_bytes());
    fs::write(dir.join("COM_DTCM.BIN"), dtcm).unwrap();
    let mut b = vec![0; 0x1fffffc];
    put(
        &mut b,
        0x0676cbae,
        &words(&[0x4601b430, 0xb189487d, 0xf5001d02, 0x21007340]),
    );
    put(
        &mut b,
        0x06941874,
        &words(&[0xe92d5fff, 0xe28da03c, 0xe1a04000, 0xe59d7038]),
    );
    put(&mut b, 0x07330000, raw);
    assert!(bss >= 0x07330000 + raw.len());
    put(&mut b, bss, &words(&[0xcafed00d]));
    put(&mut b, EE, &words(&[0x57e2 | (!sum << 16)]));
    put(&mut b, EE + 4, &ee);
    put(
        &mut b,
        0x06b47a8c,
        &words(&[TCB as u32, TCB as u32, TCB as u32, 3]),
    );
    for (i, name) in ["rust_mai", "writer", "reactor"].into_iter().enumerate() {
        let sp = SP + i * 0x4000;
        let ptr = TCB + i * 256;
        let mut w = [0u32; 47];
        w[..6].copy_from_slice(&[
            0x54485244,
            8,
            sp as u32 - if i == 1 { 44 } else { 72 },
            sp as u32 - 4096,
            sp as u32 + 0x2fff,
            0x4000,
        ]);
        w[10..13].copy_from_slice(&[
            ptr as u32 + 0xc0,
            100 + i as u32,
            if i == 0 { 0 } else { 3 },
        ]);
        w[34] = (TCB + (i + 1) % 3 * 256) as u32;
        w[35] = (TCB + (i + 2) % 3 * 256) as u32;
        put(&mut b, ptr, &words(&w));
        put(&mut b, ptr + 0xc0, name.as_bytes());
        put(&mut b, sp + 1204, &words(&[0x06809617]));
        if i == 1 {
            put(
                &mut b,
                sp - 44,
                &words(&[
                    0, 0x13, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x4b, 0x07330039,
                ]),
            )
        }
        if i == 2 {
            put(
                &mut b,
                sp - 72,
                &words(&[
                    1,
                    0x13,
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    10,
                    sp as u32 + 1200,
                    0x99,
                    pc,
                    0xdeadbeef,
                    pc,
                ]),
            )
        }
    }
    fs::write(dir.join(FILE), b).unwrap();
}

pub fn test_dir(prefix: &str) -> tempfile::TempDir {
    let scratch = repo().join("tools/scratch");
    fs::create_dir_all(&scratch).unwrap();
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(scratch)
        .unwrap()
}
