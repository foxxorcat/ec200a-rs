//! Verify the exact bytes that will be staged, before any device enumeration.
use crate::{Path, PathBuf, Result, create, fs, sha256, word, zip};
use std::collections::BTreeMap;
const TOP: &str = "QPY_OCPU_BETA0002_EC200A_CNHA_FW";
const PREFIX: &str = "EC200ACNHAR01A01M16_OCPU_QPY_BETA0905";
const REFERENCE: &str = "98e13a8feb52ff34896277ff57b6d9cafad404cd3b3561faa56a68645961b4a0";
const FBF: &str = "eebbed2221d8cceb996d08b36200c4ffb57ed33beb62350e3312814d8c6bdcbc";
const BLF: &str = "10ee8858631dc9e9207001c7e32e233a3167a7311737300534ba292b12c8cf0c";
const APP_ORIG: &str = "fa5a4a01a2fbcfd44310493eee2ff25b6db9d08bbde17f1bdb9900c8b5858fb8";
const APP_START: usize = 0x1966a0;
const WINDOW: usize = 0x60000;
const TABLE: usize = 0x1a814;
fn xor32(bytes: &[u8]) -> u32 {
    bytes.chunks_exact(4).fold(0, |x, b| x ^ word(b, 0))
}
fn verify_fbf(mut expected: Vec<u8>, fbf: &[u8], app: &[u8]) -> Result<()> {
    ensure!(
        expected.len() == 9534100 && sha256(&expected)? == FBF,
        "invalid vendor FBF"
    );
    ensure!(
        (14..=WINDOW).contains(&app.len()) && sha256(app)? != APP_ORIG,
        "invalid or roundtrip APP"
    );
    // Build an independent comparison image only. Never write a generated descriptor to disk.
    let window = &mut expected[APP_START..APP_START + WINDOW];
    window.fill(0xff);
    window[..app.len()].copy_from_slice(app);
    let padded = app.len().next_multiple_of(4);
    let check = xor32(&window[..padded]);
    expected[0x1a930..0x1a934].copy_from_slice(&(padded as u32).to_le_bytes());
    expected[0x1a948..0x1a94c].copy_from_slice(&check.to_le_bytes());
    ensure!(expected == fbf, "FBF descriptors or APP differ");
    Ok(())
}
fn images(dist: &Path, app: &str) -> Result<[Vec<u8>; 3]> {
    let text = fs::read_to_string(dist.join("SHA256SUMS.txt"))?;
    let mut hashes = BTreeMap::new();
    for line in text.lines() {
        let (hash, name) = line.split_once("  ").ok_or("bad SHA256SUMS")?;
        ensure!(
            hash.len() == 64
                && hash.bytes().all(|b| b.is_ascii_hexdigit())
                && crate::safe_name(name)
                && hashes.insert(name, hash.to_ascii_lowercase()).is_none(),
            "invalid or duplicate SHA256SUMS entry"
        );
    }
    let load = |name: String| -> Result<Vec<u8>> {
        let bytes = fs::read(dist.join(&name))?;
        let hash = sha256(&bytes)?;
        ensure!(
            hashes.get(name.as_str()) == Some(&hash),
            "missing or mismatched SHA-256: {name}"
        );
        println!("[SHA256 OK] {hash} {:>9} B  {name}", bytes.len());
        Ok(bytes)
    };
    for file in ["check.txt", "verify.txt", "verify_orig_roundtrip.txt"] {
        let report = fs::read_to_string(dist.join(file))?;
        let mut lines = report.lines().filter_map(|s| s.strip_prefix("RESULT: "));
        let result = lines.next().unwrap_or_default();
        ensure!(
            result
                .strip_prefix("ALL ")
                .unwrap_or(result)
                .strip_prefix("PASS ")
                .is_some_and(|s| s.trim_start().starts_with("(0 checks failed,"))
                && lines.next().is_none(),
            "{file} missing PASS, run a full build"
        );
    }
    Ok([
        load(format!("{PREFIX}_{app}.zip"))?,
        load(format!("{PREFIX}_{app}_fbf.bin"))?,
        load("app.bin".into())?,
    ])
}
pub(super) fn stage(root: &Path, app: &str, out: &Path) -> Result<PathBuf> {
    ensure!(fs::read_dir(out)?.next().is_none(), "stage must be empty");
    let [package, fbf, app_bin] =
        images(&root.join("dist").join(app), app).map_err(|e| format!("dist/{app}: {e}"))?;
    let vendor = fs::read(root.join(format!("vendor/{TOP}.zip")))?;
    ensure!(sha256(&vendor)? == REFERENCE, "wrong BETA0002 vendor ZIP");
    let excluded = format!("{TOP}/{TOP}.bin");
    let reference: Vec<_> = zip::entries(&vendor)?
        .into_iter()
        .filter(|e| e.name != excluded)
        .collect();
    let files = zip::entries(&package)?;
    ensure!(
        files
            .iter()
            .map(|e| e.name)
            .eq(reference.iter().map(|e| e.name)),
        "unexpected ZIP layout"
    );
    let inner = format!("{TOP}/{TOP}/");
    let mut blf = None;
    for (item, original) in files.iter().zip(reference) {
        let name = item.name;
        let bytes = item.decode()?;
        if name == format!("{inner}{PREFIX}_fbf.bin") {
            verify_fbf(original.decode()?, &fbf, &app_bin)?;
            ensure!(bytes == fbf, "ZIP FBF mismatch");
        } else if name == format!("{inner}app.bin") {
            ensure!(bytes == app_bin, "ZIP APP mismatch");
        } else {
            ensure!(bytes == original.decode()?, "vendor image differs: {name}");
        }
        if name.ends_with('/') {
            continue;
        }
        // Construct native paths exclusively from the authenticated reference.
        let path = original
            .name
            .split('/')
            .fold(out.to_owned(), |p, s| p.join(s));
        fs::create_dir_all(path.parent().unwrap())?;
        create(&path, &bytes)?;
        if name.ends_with(".blf") {
            ensure!(blf.is_none() && sha256(&bytes)? == BLF, "unexpected BLF");
            blf = Some(path)
        }
    }
    let path = blf.ok_or("missing BLF")?;
    describe(&path, &fbf)?;
    Ok(path)
}
fn number(s: &str) -> Result<u32> {
    Ok(if let Some(h) = s.strip_prefix("0x") {
        u32::from_str_radix(h, 16)?
    } else {
        s.parse()?
    })
}
fn describe(blf: &Path, fbf: &[u8]) -> Result<()> {
    let text = fs::read_to_string(blf)?;
    ensure!(sha256(text.as_bytes())? == BLF, "staged BLF changed");
    let fields: BTreeMap<_, _> = text
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect();
    let mut descriptors = BTreeMap::new();
    for i in 0..13 {
        let d = &fbf[TABLE + i * 0x34..];
        let off = 0x1a6a0 + word(d, 20) as usize * 4096;
        let len = word(d, 24) as usize;
        let data = fbf.get(off..off + len).ok_or("FBF range")?;
        ensure!(
            xor32(data) == word(d, 48)
                && descriptors
                    .insert(word(d, 0), (word(d, 4), word(d, 28), word(d, 12), len))
                    .is_none(),
            "invalid FBF entry {i}"
        );
    }
    println!("BLF: {}", blf.display());
    println!(
        "FBF: 13 descriptors OK. Erase_All_Flash={}",
        fields["Erase_All_Flash"]
    );
    for i in 1..=number(fields["Total_Eraseonly_Areas"])? {
        let f = |k: &str| fields[format!("{i}_Eraseonly_Area_{k}").as_str()];
        let a = number(f("FlashStartAddress"))?;
        let n = number(f("Size"))?;
        println!(
            "EraseOnly #{i} enable={} partition={} [0x{a:08X},0x{:08X}) size=0x{n:X}",
            f("Enable"),
            f("Partition"),
            a + n
        );
    }
    println!("Image  BLF/FBF enable  Flash base   BLF erase   FBF erase   FBF bytes");
    for i in 1..=number(fields["Number_of_Images"])? {
        let f = |k: &str| fields[format!("{i}_Image_{k}").as_str()];
        let name = f("ID_Name");
        ensure!(
            blf.parent().unwrap().join(f("Path")).is_file(),
            "missing image {name}"
        );
        let addr = number(f("Flash_Entry_Address"))?;
        let flag = number(f("Enable"))?;
        let erase = match f("Erase_Size") {
            "" => "unspecified",
            s => s,
        };
        let (other, details) =
            if let Some(&(on, start, span, n)) = descriptors.get(&number(f("Image_ID"))?) {
                let hint = if flag != on || addr != start {
                    "  ** DIFFERENT **"
                } else {
                    ""
                };
                (on.to_string(), format!("0x{span:08X}  {n}{hint}"))
            } else {
                ("-".to_owned(), "-           -".to_owned())
            };
        println!("{name:6}    {flag}/{other}         0x{addr:08X}   {erase:11} {details}");
    }
    println!(
        "WARNING: FULL vendor BLF, including boot erase. FS_U / FS_B / WIFI / CALW may be overwritten. BLF/FBF flags differ, actual writes unverified."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Temp, common::repo};

    #[test]
    fn authenticated_images_only() {
        // Copy only text and synthetic payloads. Keep dist untouched.
        let tmp = Temp::new(&repo().join("tools/scratch"), "hash").unwrap();
        let dir = &tmp.0;
        for name in ["check.txt", "verify.txt", "verify_orig_roundtrip.txt"] {
            create(
                &dir.join(name),
                b"RESULT: PASS   (0 checks failed, 1 passed)\n",
            )
            .unwrap();
        }
        let names = [
            format!("{PREFIX}_net_demo.zip"),
            format!("{PREFIX}_net_demo_fbf.bin"),
            "app.bin".into(),
        ];
        let hash = sha256(b"fixture").unwrap();
        let mut lines = String::new();
        for n in &names {
            create(&dir.join(n), b"fixture").unwrap();
            lines.push_str(&format!("{hash}  {n}\n"))
        }
        let sums = dir.join("SHA256SUMS.txt");
        create(&sums, lines.as_bytes()).unwrap();
        images(dir, "net_demo").unwrap();
        for n in names {
            fs::write(dir.join(&n), b"changed").unwrap();
            assert!(
                images(dir, "net_demo")
                    .unwrap_err()
                    .to_string()
                    .contains(&n)
            );
            fs::write(dir.join(&n), b"fixture").unwrap();
        }
        fs::write(&sums, lines.repeat(2)).unwrap();
        assert!(images(dir, "net_demo").is_err());
        fs::write(sums, lines).unwrap();
        fs::write(dir.join("verify.txt"), b"RESULT: FAIL").unwrap();
        assert!(images(dir, "net_demo").is_err());
    }

    #[test]
    fn altered_descriptor_and_original_app_rejected() {
        let vendor = fs::read(repo().join(format!("vendor/{TOP}.zip"))).unwrap();
        let reference = zip::entries(&vendor).unwrap();
        let original = |suffix: &str| {
            reference
                .iter()
                .find(|e| e.name.ends_with(suffix))
                .unwrap()
                .decode()
                .unwrap()
        };
        let base = original("_fbf.bin");
        assert!(verify_fbf(base.clone(), &base, &original("/app.bin")).is_err());
        let [_, mut fbf, app] = images(&repo().join("dist/net_demo"), "net_demo").unwrap();
        fbf[TABLE + 4] ^= 1;
        assert!(verify_fbf(base, &fbf, &app).is_err());
    }
}
