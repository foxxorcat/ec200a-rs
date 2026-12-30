//! Verify the exact bytes that will be staged, before any device enumeration.
use crate::{Path, PathBuf, create, fs, safe_name, sha256, word};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, HashSet},
    io::{Cursor, Read},
};
use zip::{CompressionMethod, ZipArchive};
pub(super) const WARNING: &str = "WARNING: FULL vendor BLF, including boot erase. FS_U / FS_B / WIFI / CALW may be overwritten. BLF/FBF flags differ, actual writes unverified.";
pub(crate) const TOP: &str = "QPY_OCPU_BETA0002_EC200A_CNHA_FW";
pub(crate) const PREFIX: &str = "EC200ACNHAR01A01M16_OCPU_QPY_BETA0905";
pub(crate) const REFERENCE: &str =
    "98e13a8feb52ff34896277ff57b6d9cafad404cd3b3561faa56a68645961b4a0";
const FBF: &str = "eebbed2221d8cceb996d08b36200c4ffb57ed33beb62350e3312814d8c6bdcbc";
pub(crate) const BLF: &str = "10ee8858631dc9e9207001c7e32e233a3167a7311737300534ba292b12c8cf0c";
const APP_ORIG: &str = "fa5a4a01a2fbcfd44310493eee2ff25b6db9d08bbde17f1bdb9900c8b5858fb8";
pub(crate) const APP_START: usize = 0x1966a0;
pub(crate) const WINDOW: usize = 0x60000;
pub(crate) const APP_SIZE: usize = 0x1a930;
pub(crate) const APP_CHECK: usize = 0x1a948;
const TABLE: usize = 0x1a814;
fn xor32(bytes: &[u8]) -> u32 {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .fold(0, |x, &b| x ^ u32::from_le_bytes(b))
}
fn verify_fbf(expected: Vec<u8>, fbf: &[u8], app: &[u8]) -> Result<()> {
    ensure!(
        expected.len() == 9534100 && sha256(&expected) == FBF,
        "invalid vendor FBF"
    );
    verify_patch(expected, fbf, app)
}
pub(crate) fn verify_patch(mut expected: Vec<u8>, fbf: &[u8], app: &[u8]) -> Result<()> {
    ensure!(expected.len() == 9_534_100, "wrong BETA0905 FBF length");
    ensure!(
        (14..=WINDOW).contains(&app.len()) && sha256(app) != APP_ORIG,
        "invalid or roundtrip APP"
    );
    // Build an independent comparison image only. Never write a generated descriptor to disk.
    let window = &mut expected[APP_START..APP_START + WINDOW];
    window.fill(0xff);
    window[..app.len()].copy_from_slice(app);
    let padded = app.len().next_multiple_of(4);
    let check = xor32(&window[..padded]);
    expected[APP_SIZE..APP_SIZE + 4].copy_from_slice(&(padded as u32).to_le_bytes());
    expected[APP_CHECK..APP_CHECK + 4].copy_from_slice(&check.to_le_bytes());
    ensure!(expected == fbf, "FBF descriptors or APP differ");
    Ok(())
}
fn images(dist: &Path, app: &str) -> Result<[Vec<u8>; 3]> {
    let text = fs::read_to_string(dist.join("SHA256SUMS.txt"))?;
    let mut hashes = BTreeMap::new();
    for line in text.lines() {
        let (hash, name) = line.split_once("  ").context("bad SHA256SUMS")?;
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
        let hash = sha256(&bytes);
        ensure!(
            hashes.get(name.as_str()) == Some(&hash),
            "missing or mismatched SHA-256: {name}"
        );
        detail!("[SHA256 OK] {hash} {:>9} B  {name}", bytes.len());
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
type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

// Only the two BETA0905 archive layouts are admissible. zip checks the
// local/central headers and overlaps. Also require contiguous, ordered entries.
pub(crate) fn archive(bytes: &[u8]) -> Result<Archive<'_>> {
    ensure!(
        (22..=64 << 20).contains(&bytes.len()),
        "unexpected ZIP size"
    );
    // The factory footer is single-disk ZIP32 with no comment or trailing data.
    let footer = &bytes[bytes.len() - 22..];
    ensure!(
        footer.starts_with(b"PK\x05\x06\0\0\0\0") && crate::half(footer, 10) <= 64,
        "unexpected ZIP footer"
    );
    let mut zip = ZipArchive::new(Cursor::new(bytes))?;
    ensure!(
        zip.len() <= 64
            && zip.offset() == 0
            && zip.comment().is_empty()
            && zip.raw_zip64_extensible_data_sector().is_none()
            && zip.decompressed_size().is_some_and(|n| n <= 48 << 20),
        "unexpected ZIP directory"
    );
    zip.validate_header_consistency()?;
    let mut names = HashSet::new();
    let mut next = 0;
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i)?;
        let name = std::str::from_utf8(file.name_raw())?;
        ensure!(
            file.enclosed_name().is_some()
                && !file.is_symlink()
                && name
                    .strip_suffix('/')
                    .unwrap_or(name)
                    .split('/')
                    .all(safe_name)
                && names.insert(name.to_ascii_lowercase()),
            "unsafe or duplicate ZIP path"
        );
        ensure!(
            file.header_start() == next
                && file.flags() == 0.into()
                && file.size() <= 16 << 20
                && matches!(
                    file.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                ),
            "unsupported ZIP entry: {name}"
        );
        next = file
            .data_start()
            .context("missing ZIP data")?
            .checked_add(file.compressed_size())
            .context("ZIP offset overflow")?;
    }
    ensure!(next == zip.central_directory_start(), "ZIP gap or overlap");
    Ok(zip)
}
pub(crate) fn member(zip: &mut Archive<'_>, name: &str) -> Result<Vec<u8>> {
    let file = zip.by_name(name)?;
    let (size, crc) = (file.size(), file.crc32());
    let mut data = Vec::with_capacity(size as usize);
    file.take(size + 1)
        .read_to_end(&mut data)
        .with_context(|| format!("decoding {name}"))?;
    ensure!(
        data.len() as u64 == size && crc32fast::hash(&data) == crc,
        "bad size or CRC32: {name}"
    );
    Ok(data)
}

pub(super) fn stage(root: &Path, dist: &Path, app: &str, out: &Path) -> Result<PathBuf> {
    ensure!(fs::read_dir(out)?.next().is_none(), "stage must be empty");
    let [package, fbf, app_bin] =
        images(dist, app).with_context(|| format!("checking {}", dist.display()))?;
    let vendor = fs::read(root.join(format!("vendor/{TOP}.zip")))?;
    ensure!(sha256(&vendor) == REFERENCE, "wrong BETA0002 vendor ZIP");
    let excluded = format!("{TOP}/{TOP}.bin");
    let mut reference = archive(&vendor).context("vendor ZIP")?;
    let mut files = archive(&package).context("application ZIP")?;
    let names: Vec<_> = reference
        .file_names_raw()
        .filter(|&n| n != excluded.as_bytes())
        .map(<[u8]>::to_vec)
        .collect();
    ensure!(files.file_names_raw().eq(&names), "unexpected ZIP layout");
    let inner = format!("{TOP}/{TOP}/");
    let mut blf = None;
    for raw in &names {
        let name = std::str::from_utf8(raw)?;
        let bytes = member(&mut files, name)?;
        if name == format!("{inner}{PREFIX}_fbf.bin") {
            verify_fbf(member(&mut reference, name)?, &fbf, &app_bin)?;
            ensure!(bytes == fbf, "ZIP FBF mismatch");
        } else if name == format!("{inner}app.bin") {
            ensure!(bytes == app_bin, "ZIP APP mismatch");
        } else {
            ensure!(
                bytes == member(&mut reference, name)?,
                "vendor image differs: {name}"
            );
        }
        if name.ends_with('/') {
            continue;
        }
        // Construct native paths exclusively from the authenticated reference.
        let path = out.join(name.split('/').collect::<PathBuf>());
        fs::create_dir_all(path.parent().unwrap())?;
        create(&path, &bytes)?;
        if name.ends_with(".blf") {
            ensure!(blf.is_none() && sha256(&bytes) == BLF, "unexpected BLF");
            blf = Some(path)
        }
    }
    let path = blf.context("missing BLF")?;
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
    ensure!(sha256(text.as_bytes()) == BLF, "staged BLF changed");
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
        let data = fbf.get(off..off + len).context("FBF range")?;
        ensure!(
            xor32(data) == word(d, 48)
                && descriptors
                    .insert(word(d, 0), (word(d, 4), word(d, 28), word(d, 12), len))
                    .is_none(),
            "invalid FBF entry {i}"
        );
    }
    detail!("BLF: {}", blf.display());
    detail!(
        "FBF: 13 descriptors OK. Erase_All_Flash={}",
        fields["Erase_All_Flash"]
    );
    for i in 1..=number(fields["Total_Eraseonly_Areas"])? {
        let f = |k: &str| fields[format!("{i}_Eraseonly_Area_{k}").as_str()];
        let a = number(f("FlashStartAddress"))?;
        let n = number(f("Size"))?;
        detail!(
            "EraseOnly #{i} enable={} partition={} [0x{a:08X},0x{:08X}) size=0x{n:X}",
            f("Enable"),
            f("Partition"),
            a + n
        );
    }
    detail!("Image  BLF/FBF enable  Flash base   BLF erase   FBF erase   FBF bytes");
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
        detail!("{name:6}    {flag}/{other}         0x{addr:08X}   {erase:11} {details}");
    }
    event!("{WARNING}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::{repo, test_dir};

    fn package(names: &[&str], method: CompressionMethod) -> Vec<u8> {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default().compression_method(method);
        for &name in names {
            writer.start_file(name, options).unwrap();
            writer.write_all(b"fixture").unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn bounded_zip_members() {
        assert!(archive(&[0; 22]).is_err());
        for method in [CompressionMethod::Stored, CompressionMethod::Deflated] {
            let mut z = package(&["app.bin"], method);
            let mut a = archive(&z).unwrap();
            assert_eq!(member(&mut a, "app.bin").unwrap(), b"fixture");
            let off = a.by_index_raw(0).unwrap().data_start().unwrap() as usize;
            z[off] ^= 0xff;
            assert!(member(&mut archive(&z).unwrap(), "app.bin").is_err());
            assert!(archive(&z[..z.len() - 1]).is_err());
            z.push(0);
            assert!(archive(&z).is_err());
        }
    }
    #[test]
    fn reject_untrusted_entries() {
        let z = package(&["app.bin", "APP.BIN"], CompressionMethod::Stored);
        assert!(archive(&z).is_err());
        // Rewrite both names in a valid archive to create duplicate entries.
        let mut z = package(&["app.bin", "dup.bin"], CompressionMethod::Stored);
        while let Some(i) = z.windows(7).position(|w| w == b"dup.bin") {
            z[i..i + 3].copy_from_slice(b"app");
        }
        assert!(archive(&z).is_err());
        let z = package(&["dir/app.bin"], CompressionMethod::Stored);
        let cd = archive(&z).unwrap().central_directory_start() as usize;
        let mut bad = z.clone();
        bad[30] = b'!';
        assert!(archive(&bad).is_err());
        let mut bad = z.clone();
        bad[cd + 8] = 1;
        assert!(archive(&bad).is_err());
        let mut bad = z;
        bad[30..33].copy_from_slice(b"../");
        bad[cd + 46..cd + 49].copy_from_slice(b"../");
        assert!(archive(&bad).is_err());
    }

    #[test]
    fn authenticated_images_only() {
        // Copy only text and synthetic payloads. Keep dist untouched.
        let tmp = test_dir("hash");
        let dir = tmp.path();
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
        let hash = sha256(b"fixture");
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
    #[ignore = "requires vendor ZIP and net_demo dist"]
    fn altered_descriptor_and_original_app_rejected() {
        let vendor = fs::read(repo().join(format!("vendor/{TOP}.zip"))).unwrap();
        let mut reference = archive(&vendor).unwrap();
        let mut original =
            |suffix: &str| member(&mut reference, &format!("{TOP}/{TOP}/{suffix}")).unwrap();
        let base = original(&format!("{PREFIX}_fbf.bin"));
        assert!(verify_fbf(base.clone(), &base, &original("app.bin")).is_err());
        let [_, mut fbf, app] = images(&repo().join("dist/net_demo"), "net_demo").unwrap();
        fbf[TABLE + 4] ^= 1;
        assert!(verify_fbf(base, &fbf, &app).is_err());
    }
}
