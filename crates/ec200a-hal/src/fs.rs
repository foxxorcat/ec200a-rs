//! File access over the OSLO `ql_fopen` family (`ql_fopen` / `ql_fclose` /
//! `ql_fread` / `ql_fwrite` / `ql_fseek` / `ql_remove` / `ql_rename` /
//! `ql_stat`).
//!
//! * Paths are **flat root names** (`"periph_fs.bin"`): the underlying layer
//!   skips a leading `/` or `\` and rejects any other `/` `\` `?` `*`, so
//!   directories are not addressable.
//! * `ql_fopen` uses the FDI FAT volume (`docs/abi/fota_abi.md` §9.5).
//! * Nothing here touches raw flash; there is **no** `ql_ftell` — use
//!   [`stat`] for the size and track the position yourself.

use ec200a_sys::ffi;

pub mod nv;

pub use crate::periph::Error;

/// Maximum path length accepted by the wrappers (including the NUL).
pub const MAX_PATH: usize = 96;

/// Open mode for [`File::open`]; the underlying API requires the `b` flag.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum OpenMode {
    /// `"rb"` — read an existing file.
    Read,
    /// `"wb"` — create/truncate for writing.
    Write,
    /// `"ab"` — append.
    Append,
    /// `"rb+"` — read/write, file must exist.
    ReadWrite,
    /// `"wb+"` — read/write, create/truncate.
    WriteRead,
    /// `"ab+"` — read/append.
    AppendRead,
}

impl OpenMode {
    const fn cstr(self) -> &'static [u8] {
        match self {
            OpenMode::Read => b"rb\0",
            OpenMode::Write => b"wb\0",
            OpenMode::Append => b"ab\0",
            OpenMode::ReadWrite => b"rb+\0",
            OpenMode::WriteRead => b"wb+\0",
            OpenMode::AppendRead => b"ab+\0",
        }
    }
}

/// Copy `path` into `buf` with a NUL terminator.
fn cstr(path: &str, buf: &mut [u8; MAX_PATH]) -> Result<*const u8, Error> {
    let b = path.as_bytes();
    if b.len() >= MAX_PATH || b.contains(&0) {
        return Err(Error(-22));
    }
    buf[..b.len()].copy_from_slice(b);
    buf[b.len()] = 0;
    Ok(buf.as_ptr())
}

/// OSLO `ql_fseek` origin. There is no `ql_ftell` to report a new position.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum SeekOrigin {
    Start = 0,
    Current = 1,
    End = 2,
}

/// An open file handle; `Drop` closes it (`ql_fclose`).
pub struct File {
    fp: u16,
}

impl File {
    /// Open `path` with `mode`; at most 8 files may be open at once.
    pub fn open(path: &str, mode: OpenMode) -> Result<Self, Error> {
        let mut buf = [0u8; MAX_PATH];
        let p = cstr(path, &mut buf)?;
        let rc = unsafe { ffi::ql_fopen(p, mode.cstr().as_ptr()) };
        if rc <= 0 {
            return Err(Error(-1));
        }
        Ok(Self { fp: rc as u16 })
    }

    /// The 1-based OSLO handle (`1..=8`).
    #[inline(always)]
    pub fn handle(&self) -> u16 {
        self.fp
    }

    /// Read up to `buf.len()` bytes; returns `0` at EOF.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        self.read_count(buf)
    }

    // Inline the shared FDI call in the private streaming reader so its use
    // does not move the public File::read in existing LTO firmware images.
    #[inline(always)]
    pub(crate) fn read_count(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        let rc = unsafe { ffi::ql_fread(buf.as_mut_ptr(), 1, buf.len() as u32, self.fp) };
        if rc < 0 {
            Err(Error(rc))
        } else {
            Ok(rc as usize)
        }
    }

    /// Write up to `data.len()` bytes; returns the number of bytes written.
    pub fn write(&mut self, data: &[u8]) -> Result<usize, Error> {
        let rc = unsafe { ffi::ql_fwrite(data.as_ptr(), 1, data.len() as u32, self.fp) };
        if rc < 0 {
            Err(Error(rc))
        } else {
            Ok(rc as usize)
        }
    }

    /// Write all of `data`, looping on short writes.
    pub fn write_all(&mut self, data: &[u8]) -> Result<(), Error> {
        let mut done = 0usize;
        while done < data.len() {
            let n = self.write(&data[done..])?;
            if n == 0 {
                return Err(Error(-1));
            }
            done += n;
        }
        Ok(())
    }

    pub fn seek_from(&mut self, offset: i32, origin: SeekOrigin) -> Result<(), Error> {
        Error::check(unsafe { ffi::ql_fseek(self.fp, offset, origin as i32) })
    }

    /// Compatibility entry point. Prefer [`Self::seek_from`].
    pub fn seek(&mut self, offset: i32, whence: u8) -> Result<(), Error> {
        let origin = match whence {
            0 => SeekOrigin::Start,
            1 => SeekOrigin::Current,
            2 => SeekOrigin::End,
            _ => return Err(Error::INVALID_ARG),
        };
        self.seek_from(offset, origin)
    }

    /// Close the handle explicitly (the same as dropping it).
    pub fn close(self) {}

    /// Report the close result without retrying a consumed handle in Drop.
    pub(crate) fn close_checked(self) -> Result<(), Error> {
        let file = core::mem::ManuallyDrop::new(self);
        // SAFETY: sole owner of this open FDI handle, consumed exactly once.
        Error::check(unsafe { ffi::ql_fclose(file.fp) })
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = unsafe { ffi::ql_fclose(self.fp) };
    }
}

/// Metadata returned by [`stat`] (`ql_stat` writes three `u32`s).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    raw: [u32; 3],
}

impl Stat {
    /// Attribute word (`0x10` directory, `0x20` regular file).
    pub const fn attrib(&self) -> u32 {
        self.raw[0]
    }

    /// File size in bytes (`st[1]`).
    pub const fn size(&self) -> u32 {
        self.raw[1]
    }

    /// Timestamp word (`st[2]`).
    pub const fn time(&self) -> u32 {
        self.raw[2]
    }
}

/// `ql_stat`: entry metadata, or an error when the file does not exist.
pub fn stat(path: &str) -> Result<Stat, Error> {
    let mut buf = [0u8; MAX_PATH];
    let p = cstr(path, &mut buf)?;
    let mut raw = [0u32; 3];
    let rc = unsafe { ffi::ql_stat(p, raw.as_mut_ptr()) };
    Error::check(rc)?;
    Ok(Stat { raw })
}

/// `true` when `path` exists.
pub fn exists(path: &str) -> bool {
    stat(path).is_ok()
}

/// Remove `path` (`ql_remove`).
pub fn remove(path: &str) -> Result<(), Error> {
    let mut buf = [0u8; MAX_PATH];
    let p = cstr(path, &mut buf)?;
    Error::check(unsafe { ffi::ql_remove(p) })
}

/// Rename `from` to `to` (`ql_rename`).
pub fn rename(from: &str, to: &str) -> Result<(), Error> {
    let mut fb = [0u8; MAX_PATH];
    let mut tb = [0u8; MAX_PATH];
    let f = cstr(from, &mut fb)?;
    let t = cstr(to, &mut tb)?;
    Error::check(unsafe { ffi::ql_rename(f, t) })
}

/// Best-effort replacement (the fallback is not power-fail atomic).
/// Write `tmp_path`, close it, then
/// rename it over `path` (removing an existing destination only if the first
/// rename is rejected).
pub fn write_atomic(path: &str, tmp_path: &str, data: &[u8]) -> Result<(), Error> {
    // Reject aliases before truncating the temporary file.
    let root = ['/', '\\'];
    if path
        .trim_start_matches(root)
        .eq_ignore_ascii_case(tmp_path.trim_start_matches(root))
    {
        return Err(Error::INVALID_ARG);
    }
    {
        let mut f = File::open(tmp_path, OpenMode::Write)?;
        f.write_all(data)?;
    }
    match rename(tmp_path, path) {
        Ok(()) => Ok(()),
        Err(_) => {
            let _ = remove(path);
            rename(tmp_path, path)
        }
    }
}

/// Owned file-system service token.  Files remain independent RAII handles;
/// the token only proves which driver owner may use the file API.
pub struct Fs<'d> {
    token: crate::peripherals::Peri<'d, crate::peripherals::Fs>,
}

impl<'d> Fs<'d> {
    pub fn new(token: crate::peripherals::Peri<'d, crate::peripherals::Fs>) -> Self {
        Self { token }
    }

    /// Return the software ownership token (there is no OSLO FS deinit call).
    pub fn release(self) -> crate::peripherals::Peri<'d, crate::peripherals::Fs> {
        self.token
    }

    pub fn open(&self, path: &str, mode: OpenMode) -> Result<File, Error> {
        File::open(path, mode)
    }

    pub fn stat(&self, path: &str) -> Result<Stat, Error> {
        stat(path)
    }

    pub fn exists(&self, path: &str) -> bool {
        exists(path)
    }

    pub fn remove(&self, path: &str) -> Result<(), Error> {
        remove(path)
    }

    pub fn rename(&self, old: &str, new: &str) -> Result<(), Error> {
        rename(old, new)
    }

    pub fn write_atomic(&self, path: &str, tmp_path: &str, data: &[u8]) -> Result<(), Error> {
        write_atomic(path, tmp_path, data)
    }
}
