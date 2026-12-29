//! Each test models a fresh boot. Run serially via test_hal.py. No target I/O.
#![forbid(unsafe_code)]
extern crate self as ec200a_sys;
#[path = "../../crates/ec200a-sys/src/addr.rs"]
pub mod addr;
#[path = "../../crates/ec200a-hal/src/fota.rs"]
pub mod fota;

use fota::{
    Confirm::PersistUpdate, Error, PACKAGE_PATH, Package, Writer, commit_update, remove_package,
    verify_package,
};
use fs::Fs;
use std::sync::{LazyLock, Mutex, MutexGuard};

#[derive(Default)]
struct Mock {
    cpsr: u32,
    bad_word: usize,
    no_task: bool,
    downloading: bool,
    bytes: Vec<u8>,
    claimed: Option<u32>,
    directory: bool,
    write_error: bool,
    close_error: bool,
    open: bool,
    verify_rc: i32,
    commit_rc: i32,
    calls: Vec<u8>,
}

fn state() -> MutexGuard<'static, Mock> {
    static MOCK: LazyLock<Mutex<Mock>> = LazyLock::new(Default::default);
    MOCK.lock().unwrap()
}

mod raw {
    use super::*;
    pub fn cpsr() -> u32 {
        state().cpsr
    }
    pub fn has_task() -> bool {
        !state().no_task
    }
    pub fn downloading() -> bool {
        state().downloading
    }
    pub fn word(address: usize) -> u32 {
        assert_eq!(address % 4, 0);
        let (_, word) = addr::FOTA_PROBES.iter().find(|p| p.0 == address).unwrap();
        word ^ u32::from(state().bad_word == address)
    }
    pub fn verify() -> i32 {
        let mut m = state();
        assert!(!m.open);
        m.calls.push(104);
        m.verify_rc
    }
    pub fn commit() -> i32 {
        let mut m = state();
        assert!(!m.open);
        m.calls.push(105);
        m.commit_rc
    }
}

pub mod sys {
    pub enum ShutdownReady {
        Drained,
    }
    pub fn reboot(_: ShutdownReady) -> ! {
        super::state().calls.push(92);
        panic!("mock reset")
    }
}

pub mod fs {
    use super::{PACKAGE_PATH, state};
    #[derive(Debug)]
    pub struct Error(i32);
    impl Error {
        pub fn code(self) -> i32 {
            self.0
        }
    }
    pub enum OpenMode {
        Read,
        Write,
        Append,
    }
    #[derive(Default)]
    pub struct Fs<'d>(core::marker::PhantomData<&'d mut ()>);
    pub struct File(usize);
    pub struct Stat;
    impl Stat {
        pub fn attrib(&self) -> u32 {
            if state().directory { 0x10 } else { 0x20 }
        }
        pub fn size(&self) -> u32 {
            let m = state();
            m.claimed.unwrap_or(m.bytes.len() as u32)
        }
    }
    impl Fs<'_> {
        pub fn open(&self, path: &str, mode: OpenMode) -> Result<File, Error> {
            assert_eq!(path, PACKAGE_PATH);
            let mut m = state();
            assert!(!m.open);
            m.open = true;
            if matches!(mode, OpenMode::Write) {
                m.bytes.clear();
            }
            Ok(File(0))
        }
        pub fn stat(&self, path: &str) -> Result<Stat, Error> {
            assert_eq!(path, PACKAGE_PATH);
            Ok(Stat)
        }
        pub fn remove(&self, path: &str) -> Result<(), Error> {
            assert_eq!(path, PACKAGE_PATH);
            state().bytes.clear();
            Ok(())
        }
    }
    impl File {
        pub fn write_all(&mut self, data: &[u8]) -> Result<(), Error> {
            let mut m = state();
            if m.write_error {
                m.bytes.push(data[0]);
                return Err(Error(-5));
            }
            m.bytes.extend_from_slice(data);
            Ok(())
        }
        pub fn read_count(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
            let m = state();
            let n = 17.min(buf.len()).min(m.bytes.len() - self.0);
            buf[..n].copy_from_slice(&m.bytes[self.0..self.0 + n]);
            self.0 += n;
            Ok(n)
        }
        pub fn close_checked(self) -> Result<(), Error> {
            let mut m = state();
            assert!(m.open);
            m.open = false;
            if m.close_error {
                Err(Error(-8))
            } else {
                Ok(())
            }
        }
    }
}

const LEN: usize = 0x808;
// Python hashlib.sha256 of repeated 0x5a. No vendor data or valid package.
const HASH: &str = "6d64ca6d4c03ff616a69e447e709e703329a8168945e1b4f579bd693b39887ad";
fn boot(len: usize, hash: &str) -> Package {
    fota::reset_for_test();
    *state() = Mock {
        cpsr: 0x13,
        bytes: vec![0x5a; len],
        ..Default::default()
    };
    let bytes = core::array::from_fn(|i| u8::from_str_radix(&hash[i * 2..i * 2 + 2], 16).unwrap());
    Package::from_trusted_manifest(len as u32, bytes).unwrap()
}

#[test]
fn thumb_entries_match_exports_and_probes() {
    let exports = include_str!("../../docs/abi/oslo_exports.csv");
    for (index, name, entry) in [
        ("104", "ql_fota_image_verify", addr::QL_FOTA_IMAGE_VERIFY),
        ("105", "ql_updater_fota_param", addr::QL_UPDATER_FOTA_PARAM),
    ] {
        let fields: Vec<_> = exports
            .lines()
            .find(|line| line.split(',').next() == Some(index))
            .unwrap()
            .split(',')
            .collect();
        assert_eq!(fields[5], name);
        assert_eq!(fields[2], format!("0x{entry:08X}"));
        assert_eq!(entry & 1, 1);
        assert!(addr::FOTA_PROBES.iter().any(|&(a, _)| a == entry - 1));
    }
}

#[test]
fn exact_name_and_physical_bounds() {
    let p = boot(LEN, HASH);
    let fs = &mut Fs::default();
    assert_eq!(PACKAGE_PATH, "QUEC_fota_pkg.bin");
    for path in [
        "",
        "../QUEC_fota_pkg.bin",
        "/QUEC_fota_pkg.bin",
        "U:/QUEC_fota_pkg.bin",
        "quec_fota_pkg.bin",
        "QUEC_fota_pkg.bin\0",
        &"x".repeat(96),
    ] {
        assert_eq!(verify_package(fs, path, p).err(), Some(Error::InvalidPath));
        assert_eq!(Writer::create(fs, path, p).err(), Some(Error::InvalidPath));
        assert_eq!(remove_package(fs, path), Err(Error::InvalidPath));
    }
    assert_eq!(state().bytes.len(), LEN);
    for len in [0, 0x800, 0x809, 0x3a0008, u32::MAX] {
        assert_eq!(
            Package::from_trusted_manifest(len, [0; 32]).err(),
            Some(Error::InvalidLength)
        );
    }
}

#[test]
fn guards_precede_file_and_vendor_operations() {
    let p = boot(LEN, HASH);
    let fs = &mut Fs::default();
    for cpsr in [0x93, 0x12, 0x10, 0x1f] {
        state().cpsr = cpsr;
        assert_eq!(remove_package(fs, PACKAGE_PATH), Err(Error::WrongContext));
    }
    state().cpsr = 0x13;
    state().no_task = true;
    assert_eq!(
        verify_package(fs, PACKAGE_PATH, p).err(),
        Some(Error::WrongContext)
    );
    state().no_task = false;
    for &(address, _) in addr::FOTA_PROBES {
        state().bad_word = address;
        assert_eq!(
            Writer::create(fs, PACKAGE_PATH, p).err(),
            Some(Error::FirmwareMismatch)
        );
    }
    state().bad_word = 0;
    state().downloading = true;
    assert_eq!(remove_package(fs, PACKAGE_PATH), Err(Error::Busy));
    assert_eq!(state().bytes.len(), LEN);
    assert!(state().calls.is_empty());
}

#[test]
fn partial_writes_poison_writer_and_drop_never_deletes() {
    let p = boot(LEN, HASH);
    let fs = &mut Fs::default();
    let mut w = Writer::create(fs, PACKAGE_PATH, p).unwrap();
    state().write_error = true;
    assert_eq!(w.write(&[7; 32]), Err(Error::File(-5)));
    assert!(!state().open);
    assert_eq!(w.write(&[1]), Err(Error::Incomplete));
    assert_eq!(w.verify().err(), Some(Error::Incomplete));
    assert_eq!(state().bytes, [7]);
    remove_package(fs, PACKAGE_PATH).unwrap();
    assert!(state().bytes.is_empty());
    let mut w = Writer::create(fs, PACKAGE_PATH, p).unwrap();
    assert_eq!(w.write(&[0; LEN + 1]), Err(Error::InvalidLength));
    assert_eq!(w.verify().err(), Some(Error::Incomplete));
    assert!(state().calls.is_empty());
}

#[test]
fn readback_rejects_bad_stat_short_or_extra_bytes_and_close_errors() {
    let p = boot(LEN, HASH);
    let fs = &mut Fs::default();
    state().directory = true;
    assert_eq!(
        verify_package(fs, PACKAGE_PATH, p).err(),
        Some(Error::InvalidLength)
    );
    state().directory = false;
    state().bytes.pop();
    assert_eq!(
        verify_package(fs, PACKAGE_PATH, p).err(),
        Some(Error::InvalidLength)
    );
    state().claimed = Some(LEN as u32);
    assert_eq!(
        verify_package(fs, PACKAGE_PATH, p).err(),
        Some(Error::Incomplete)
    );
    state().bytes.extend([0x5a; 2]);
    assert_eq!(
        verify_package(fs, PACKAGE_PATH, p).err(),
        Some(Error::InvalidLength)
    );
    state().bytes.pop();
    state().close_error = true;
    assert_eq!(
        verify_package(fs, PACKAGE_PATH, p).err(),
        Some(Error::File(-8))
    );
    state().close_error = false;
    state().bytes[0] ^= 1;
    assert_eq!(
        verify_package(fs, PACKAGE_PATH, p).err(),
        Some(Error::DigestMismatch)
    );
    assert!(state().calls.is_empty());
}

#[test]
fn vendor_rejection_is_preserved_and_exhausts_the_one_check() {
    for rc in [0x204, 0x205, 0x1f5, -1] {
        let p = boot(LEN, HASH);
        let fs = &mut Fs::default();
        state().verify_rc = rc;
        assert_eq!(
            verify_package(fs, PACKAGE_PATH, p).err(),
            Some(Error::Verify(rc))
        );
        remove_package(fs, PACKAGE_PATH).unwrap();
        assert_eq!(
            verify_package(fs, PACKAGE_PATH, p).err(),
            Some(Error::Exhausted)
        );
        assert_eq!(state().calls, [104]);
    }
}

#[test]
fn commit_rechecks_file_and_task_before_persistence() {
    for cause in [Error::DigestMismatch, Error::WrongContext, Error::Busy] {
        let p = boot(LEN, HASH);
        let fs = &mut Fs::default();
        let v = verify_package(fs, PACKAGE_PATH, p).unwrap();
        match cause {
            Error::DigestMismatch => state().bytes[42] ^= 1,
            Error::WrongContext => state().cpsr = 0x93,
            _ => state().downloading = true,
        }
        assert_eq!(commit_update(v, PersistUpdate).err(), Some(cause));
        assert_eq!(state().calls, [104]);
    }
}

#[test]
fn commit_failure_prevents_rewrite_retry_or_cleanup() {
    let p = boot(LEN, HASH);
    let fs = &mut Fs::default();
    let v = verify_package(fs, PACKAGE_PATH, p).unwrap();
    state().commit_rc = 0x21a;
    assert_eq!(
        commit_update(v, PersistUpdate).err(),
        Some(Error::Commit(0x21a))
    );
    assert_eq!(remove_package(fs, PACKAGE_PATH), Err(Error::Exhausted));
    assert_eq!(
        Writer::create(fs, PACKAGE_PATH, p).err(),
        Some(Error::Exhausted)
    );
    assert_eq!(
        verify_package(fs, PACKAGE_PATH, p).err(),
        Some(Error::Exhausted)
    );
    assert_eq!(state().calls, [104, 105]);
}

#[test]
fn nonuniform_digest_and_reboot_guard() {
    // Python hashlib.sha256(bytes(i % 251 for i in range(11016))).
    let p = boot(
        11016,
        "09042d007145699197b60bd47a5a83d7370f3f195528485bc8d9ee14d9ff62be",
    );
    for (i, byte) in state().bytes.iter_mut().enumerate() {
        *byte = (i % 251) as u8;
    }
    let fs = &mut Fs::default();
    let v = verify_package(fs, PACKAGE_PATH, p).unwrap();
    let receipt = commit_update(v, PersistUpdate).unwrap();
    state().bad_word = addr::RESOLVER_SLOT_ADDR;
    assert_eq!(
        receipt.reboot(sys::ShutdownReady::Drained),
        Err(Error::FirmwareMismatch)
    );
    assert_eq!(state().calls, [104, 105]);
}

#[test]
fn stream_excludes_other_tasks_through_commit_and_requires_explicit_reset() {
    for (n, hash) in [
        (LEN, HASH),
        (
            2104,
            "9b0985690137d7c667b19bffe9b890fbc17dbdf8ef2b6e82aa96414a8749ef7f",
        ),
        (
            8192,
            "1ae62b3110141bf43af6a7a14875442afaea8460122b814e36466febf39ca654",
        ),
    ] {
        let p = boot(n, hash);
        let fs = &mut Fs::default();
        let mut w = Writer::create(fs, PACKAGE_PATH, p).unwrap();
        let compete = || {
            std::thread::spawn(|| remove_package(&mut Fs::default(), PACKAGE_PATH))
                .join()
                .unwrap()
        };
        assert_eq!(compete(), Err(Error::Busy));
        for chunk in vec![0x5a; n].chunks(79) {
            w.write(chunk).unwrap();
        }
        let v = w.verify().unwrap();
        assert_eq!(compete(), Err(Error::Busy));
        let receipt = commit_update(v, PersistUpdate).unwrap();
        assert_eq!(compete(), Err(Error::Exhausted));
        assert_eq!(state().calls, [104, 105]);
        assert!(std::panic::catch_unwind(|| receipt.reboot(sys::ShutdownReady::Drained)).is_err());
        assert_eq!(state().calls, [104, 105, 92]);
    }
}
