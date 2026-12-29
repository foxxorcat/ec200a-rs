//! Experimental local submission of official BETA0905 packages. Blocking,
//! IRQ-enabled SVC tasks only. No download task, callback, key change or
//! implicit reset. See `docs/abi/fota_abi.md` for the hardware test gaps.
//!
//! Use only authenticated release metadata for this exact device and source
//! build. Quiesce other users of the package (including raw file APIs, AT and
//! vendor tasks) through reboot. This module serializes its own users only.
//! Keep power stable and have a recovery plan. Do not retry after reset
//! without first determining the running version and recovery state.

use crate::{
    fs::{self, Fs, OpenMode},
    sys,
};
use core::{
    marker::PhantomData,
    sync::atomic::{AtomicU8, Ordering},
};
use ec200a_sys::addr;

#[path = "fota/digest.rs"]
mod digest;
#[cfg(not(test))]
#[path = "fota/raw.rs"]
mod raw;
#[cfg(test)]
use crate::raw;

/// The only accepted name. No drive, directory, alias or case folding.
pub const PACKAGE_PATH: &str = "QUEC_fota_pkg.bin";

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Error {
    FirmwareMismatch,
    WrongContext,
    InvalidPath,
    InvalidLength,
    Busy,
    /// A vendor check or submission was already attempted this boot.
    Exhausted,
    File(i32),
    Incomplete,
    DigestMismatch,
    Verify(i32),
    /// Persistent changes may already have occurred.
    Commit(i32),
}

impl From<fs::Error> for Error {
    fn from(e: fs::Error) -> Self {
        Self::File(e.code())
    }
}

/// Exact file identity from an independently authenticated official release.
/// Never take the digest from an untrusted download alongside the package.
#[derive(Copy, Clone)]
pub struct Package {
    len: u32,
    sha256: [u8; 32],
}

impl Package {
    /// The release policy must also authorize the SKU, old/new versions and
    /// affected partitions. Limit this API to files already aligned like the
    /// vendor downloader. The FDI data window is only a physical upper bound.
    pub fn from_trusted_manifest(len: u32, sha256: [u8; 32]) -> Result<Self, Error> {
        if !(0x808..=0x3a0000).contains(&len) || len & 7 != 0 {
            return Err(Error::InvalidLength);
        }
        Ok(Self { len, sha256 })
    }
}

fn guard() -> Result<(), Error> {
    if raw::cpsr() & 0x9f != 0x13 {
        return Err(Error::WrongContext);
    }
    if addr::FOTA_PROBES
        .iter()
        .any(|&(address, word)| raw::word(address) != word)
    {
        return Err(Error::FirmwareMismatch);
    }
    if !raw::has_task() {
        return Err(Error::WrongContext);
    }
    if raw::downloading() {
        return Err(Error::Busy);
    }
    Ok(())
}

const IDLE: u8 = 0;
const BUSY: u8 = 1;
const CHECKED: u8 = 2;
const SUBMITTED: u8 = 3;
static STATE: AtomicU8 = AtomicU8::new(IDLE);

// No IRQ masking across FDI or firmware calls. Drop only releases RAM state.
struct Lease {
    next: u8,
    _task: PhantomData<*mut ()>,
}

impl Lease {
    fn take(path: &str, cleanup: bool) -> Result<Self, Error> {
        if path != PACKAGE_PATH {
            return Err(Error::InvalidPath);
        }
        guard()?;
        let next = STATE.load(Ordering::Acquire);
        match next {
            IDLE => (),
            CHECKED if cleanup => (),
            BUSY => return Err(Error::Busy),
            _ => return Err(Error::Exhausted),
        }
        STATE
            .compare_exchange(next, BUSY, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Error::Busy)?;
        Ok(Self {
            next,
            _task: PhantomData,
        })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        STATE.store(self.next, Ordering::Release);
    }
}

/// Truncate and stream the exact authorized bytes. Each chunk is closed
/// synchronously. A failed write poisons the writer. Drop leaves the partial
/// file in place. Use [`remove_package`] only if no update is pending.
pub struct Writer<'a, 'd> {
    fs: &'a mut Fs<'d>,
    package: Package,
    written: Option<u32>,
    lease: Lease,
}

impl<'a, 'd> Writer<'a, 'd> {
    /// Explicitly replace any existing file. Never start over a pending update.
    pub fn create(fs: &'a mut Fs<'d>, path: &str, package: Package) -> Result<Self, Error> {
        let lease = Lease::take(path, false)?;
        fs.open(PACKAGE_PATH, OpenMode::Write)?.close_checked()?;
        Ok(Self {
            fs,
            package,
            written: Some(0),
            lease,
        })
    }

    /// Append one transport chunk. No borrowed data survives the call.
    pub fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        let done = self.written.take().ok_or(Error::Incomplete)?;
        guard()?;
        if data.is_empty() || data.len() > (self.package.len - done) as usize {
            return Err(Error::InvalidLength);
        }
        let mut file = self.fs.open(PACKAGE_PATH, OpenMode::Append)?;
        let result = file.write_all(data);
        file.close_checked()?;
        result?;
        self.written = Some(done + data.len() as u32);
        Ok(())
    }

    /// Finish staging and perform the same readback and #104 as [`verify_package`].
    pub fn verify(self) -> Result<Verified<'a, 'd>, Error> {
        if self.written != Some(self.package.len) {
            return Err(Error::Incomplete);
        }
        check(self.fs, self.package, self.lease)
    }
}

/// Discard a partial or rejected package. Forbidden after any #105 attempt
/// this boot. The caller must rule out a pending update from an earlier boot.
pub fn remove_package(fs: &mut Fs<'_>, path: &str) -> Result<(), Error> {
    let _lease = Lease::take(path, true)?;
    fs.remove(PACKAGE_PATH)?;
    Ok(())
}

/// Non-transferable, single-use result of the file and old-image check.
#[must_use]
pub struct Verified<'a, 'd> {
    fs: &'a mut Fs<'d>,
    package: Package,
    lease: Lease,
}

/// For a closed file staged separately. Check exact length, SHA-256 and
/// then #104 (file type and old image). At most one #104 call per boot,
/// including a rejection. No persistence request or reboot here.
pub fn verify_package<'a, 'd>(
    fs: &'a mut Fs<'d>,
    path: &str,
    package: Package,
) -> Result<Verified<'a, 'd>, Error> {
    check(fs, package, Lease::take(path, false)?)
}

fn check<'a, 'd>(
    fs: &'a mut Fs<'d>,
    package: Package,
    mut lease: Lease,
) -> Result<Verified<'a, 'd>, Error> {
    readback(fs, package)?;
    guard()?;
    lease.next = CHECKED;
    let rc = raw::verify();
    if rc != 0 {
        return Err(Error::Verify(rc));
    }
    Ok(Verified { fs, package, lease })
}

fn readback(fs: &Fs<'_>, package: Package) -> Result<(), Error> {
    guard()?;
    let stat = fs.stat(PACKAGE_PATH)?;
    if stat.attrib() & 0x10 != 0 || stat.size() != package.len {
        return Err(Error::InvalidLength);
    }
    let mut file = fs.open(PACKAGE_PATH, OpenMode::Read)?;
    let result = digest::read(package.len, |buf| file.read_count(buf).map_err(Error::from));
    file.close_checked()?;
    if result? != package.sha256 {
        return Err(Error::DigestMismatch);
    }
    Ok(())
}

/// Caller confirms authenticated release policy, exclusive access, stable
/// power, drained I/O, backups and an independent recovery procedure.
pub enum Confirm {
    PersistUpdate,
}

/// #105 returned zero. This is not evidence that installation succeeded.
#[must_use]
pub struct CommitReturned(PhantomData<*mut ()>);

/// **High risk.** Re-read the complete file, then call #105 exactly once.
/// OSLO may erase or write persistent storage even on error, before completing
/// authentication. Zero can also mean an early return. Never retry or remove
/// the file after this call. No automatic reset. During subsequent boot UPTE
/// can wait forever after 12 consecutive parameter persistence failures.
/// Check the actual running build and health after reboot. No rollback guarantee.
pub fn commit_update(mut verified: Verified<'_, '_>, _: Confirm) -> Result<CommitReturned, Error> {
    readback(verified.fs, verified.package)?;
    guard()?;
    verified.lease.next = SUBMITTED;
    let rc = raw::commit();
    if rc != 0 {
        return Err(Error::Commit(rc));
    }
    Ok(CommitReturned(PhantomData))
}

impl CommitReturned {
    /// Explicit #92 after draining all I/O. Only guard failures return.
    pub fn reboot(self, ready: sys::ShutdownReady) -> Result<core::convert::Infallible, Error> {
        guard()?;
        sys::reboot(ready)
    }
}

#[cfg(test)]
pub(crate) fn reset_for_test() {
    STATE.store(IDLE, Ordering::Release);
}
