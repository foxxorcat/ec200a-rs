//! Synthetic process for fota::diff. Has no vendor, network or serial dependencies.
use std::{env, fs, path::Path};

fn main() {
    const CONFIG: &str = "Falcon_EVB_QSPI_Nor_LWG_Only_Nontrusted_PM802_LPDDR2.blf";
    assert_eq!(
        env::args().skip(1).collect::<Vec<_>>(),
        [
            "-f",
            CONFIG,
            "-o",
            "old",
            "-n",
            "new",
            "-x",
            "dfota_file.bin"
        ]
    );
    for (side, expected) in [("old", b'A'), ("new", b'B')] {
        let root = Path::new(side);
        assert_eq!(
            fs::read(root.join("app.bin")).unwrap().last(),
            Some(&expected)
        );
        assert_eq!(fs::read(root.join("FLCN/hotfix.bin")).unwrap(), b"fixture");
        let original = fs::read_to_string(root.join(CONFIG)).unwrap();
        assert_eq!(original.matches("_Image_Enable = 1\r\n").count(), 14);
    }
    let profile = fs::read_to_string(CONFIG).unwrap();
    assert!(profile.ends_with("\r\n\r\n"));
    assert!(profile.contains("\n8_Image_Enable = 1\r\n"));
    assert_eq!(profile.matches("_Image_Enable = 0\r\n").count(), 9);
    let exe = env::current_exe().unwrap();
    let data = exe.parent().unwrap();
    let sentinel = data.join("called");
    fs::File::create_new(sentinel).unwrap();
    println!("vendor stdout must never corrupt JSON");
    let size: usize = fs::read_to_string(data.join("length"))
        .unwrap()
        .parse()
        .unwrap();
    if size != 0 {
        fs::write("dfota_file.bin", vec![0x42; size]).unwrap();
    }
    if size == 4096 {
        std::process::exit(2);
    }
}
