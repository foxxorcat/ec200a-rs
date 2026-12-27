//! Windows 10+ API boundary. No device or process enumeration on offline paths.
use crate::{Result, hex};
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    },
    ptr::null,
};

pub fn ordinary_directory(path: &std::path::Path) -> io::Result<bool> {
    let m = path.symlink_metadata()?;
    Ok(m.is_dir() && m.file_attributes() & 0x400 == 0) // FILE_ATTRIBUTE_REPARSE_POINT
}

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptOpenAlgorithmProvider(
        out: *mut usize,
        name: *const u16,
        implementation: *const u16,
        flags: u32,
    ) -> i32;
    fn BCryptHash(
        alg: usize,
        key: *const u8,
        key_len: u32,
        input: *const u8,
        len: u32,
        out: *mut u8,
        size: u32,
    ) -> i32;
    fn BCryptCloseAlgorithmProvider(alg: usize, flags: u32) -> i32;
}
pub fn sha256(bytes: &[u8]) -> Result<String> {
    let mut alg = 0;
    let mut digest = [0; 32];
    let n = bytes.len().try_into()?;
    let name: Vec<_> = "SHA256\0".encode_utf16().collect();
    // SAFETY: NUL-terminated provider name and valid buffers for synchronous CNG calls.
    unsafe {
        let rc = BCryptOpenAlgorithmProvider(&mut alg, name.as_ptr(), null(), 0);
        ensure!(rc >= 0, "CNG SHA256 open {rc:x}");
        let rc = BCryptHash(alg, null(), 0, bytes.as_ptr(), n, digest.as_mut_ptr(), 32);
        BCryptCloseAlgorithmProvider(alg, 0);
        ensure!(rc >= 0, "CNG SHA256 hash {rc:x}");
    }
    Ok(hex(&digest))
}

#[repr(C)]
#[derive(Default)]
struct DeviceInfo {
    size: u32,
    guid: [u32; 4],
    devinst: u32,
    reserved: usize,
}
#[link(name = "setupapi")]
unsafe extern "system" {
    fn SetupDiGetClassDevsW(
        class: *const u8,
        enumerator: *const u16,
        window: usize,
        flags: u32,
    ) -> isize;
    fn SetupDiDestroyDeviceInfoList(list: isize) -> i32;
    fn SetupDiEnumDeviceInfo(list: isize, index: u32, info: *mut DeviceInfo) -> i32;
    fn SetupDiGetDeviceInstanceIdW(
        list: isize,
        info: *mut DeviceInfo,
        id: *mut u16,
        size: u32,
        need: *mut u32,
    ) -> i32;
    fn SetupDiGetDeviceRegistryPropertyW(
        list: isize,
        info: *mut DeviceInfo,
        key: u32,
        kind: *mut u32,
        buf: *mut u8,
        len: u32,
        need: *mut u32,
    ) -> i32;
}
struct List(isize);
impl Drop for List {
    fn drop(&mut self) {
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}
fn from_wide(w: &[u16]) -> String {
    String::from_utf16_lossy(w.split(|&v| v == 0).next().unwrap())
}
fn ok(rc: i32) -> io::Result<()> {
    if rc == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn end_of_list() -> io::Result<()> {
    let e = io::Error::last_os_error();
    if e.raw_os_error() == Some(259) {
        Ok(())
    } else {
        Err(e)
    }
}

#[derive(Clone, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
}
impl Device {
    pub fn port(&self) -> Option<&str> {
        let (_, s) = self.name.strip_suffix(')')?.rsplit_once('(')?;
        valid_port(s).then_some(s)
    }
}
pub fn valid_port(s: &str) -> bool {
    s.to_ascii_uppercase().strip_prefix("COM").is_some_and(|n| {
        !n.is_empty() && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit())
    })
}

pub fn devices() -> Result<Vec<Device>> {
    // SAFETY: use a fresh, owned DIGCF_PRESENT | DIGCF_ALLCLASSES set, cbSize
    // initialized for every index. Instance ID counts WCHARs, SPDRP uses bytes.
    unsafe {
        let raw = SetupDiGetClassDevsW(null(), null(), 0, 6);
        if raw == -1 {
            return Err(io::Error::last_os_error().into());
        }
        let list = List(raw);
        let mut result = Vec::new();
        for i in 0.. {
            let mut info = DeviceInfo {
                size: size_of::<DeviceInfo>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInfo(list.0, i, &mut info) == 0 {
                end_of_list()?;
                break;
            }
            let mut buf = [0u16; 2048];
            let mut need = 0;
            ok(SetupDiGetDeviceInstanceIdW(
                list.0,
                &mut info,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut need,
            ))?;
            let id = from_wide(&buf).to_ascii_uppercase();
            let mut name = String::new();
            for prop in [12, 0] {
                // friendly name, then device description
                buf.fill(0);
                let mut kind = 0;
                if SetupDiGetDeviceRegistryPropertyW(
                    list.0,
                    &mut info,
                    prop,
                    &mut kind,
                    buf.as_mut_ptr().cast(),
                    size_of_val(&buf) as u32,
                    &mut need,
                ) != 0
                {
                    ensure!(kind == 1, "invalid device property");
                    name = from_wide(&buf);
                    break;
                }
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(13) {
                    return Err(e.into());
                }
            }
            result.push(Device { id, name });
        }
        Ok(result)
    }
}

#[repr(C)]
struct ProcessEntry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    priority: i32,
    flags: u32,
    name: [u16; 260],
}
#[repr(C)]
#[derive(Default)]
struct Dcb {
    size: u32,
    baud: u32,
    flags: u32,
    reserved: u16,
    xon_limit: u16,
    xoff_limit: u16,
    bits: u8,
    parity: u8,
    stop: u8,
    chars: [u8; 5],
    reserved2: u16,
}
const _: () = assert!(size_of::<Dcb>() == 28);
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> RawHandle;
    fn Process32FirstW(list: RawHandle, entry: *mut ProcessEntry) -> i32;
    fn Process32NextW(list: RawHandle, entry: *mut ProcessEntry) -> i32;
    fn GetCommState(h: RawHandle, dcb: *mut Dcb) -> i32;
    fn SetCommState(h: RawHandle, dcb: *const Dcb) -> i32;
    fn SetCommTimeouts(h: RawHandle, timeouts: *const [u32; 5]) -> i32;
    fn PurgeComm(h: RawHandle, flags: u32) -> i32;
}
pub fn check_download_tools() -> Result<()> {
    // SAFETY: snapshot is a CloseHandle-owned kernel object. POD struct uses SDK layout.
    unsafe {
        let h = CreateToolhelp32Snapshot(2, 0);
        if h as isize == -1 {
            return Err(io::Error::last_os_error().into());
        }
        let list = OwnedHandle::from_raw_handle(h);
        let mut p: ProcessEntry = std::mem::zeroed();
        p.size = size_of::<ProcessEntry>() as u32;
        ok(Process32FirstW(list.as_raw_handle(), &mut p))?;
        loop {
            let exe = from_wide(&p.name).to_ascii_lowercase();
            ensure!(
                !matches!(&*exe, "swdconsole.exe" | "qflash.exe" | "qpycom.exe"),
                "close {exe} before downloading"
            );
            if Process32NextW(list.as_raw_handle(), &mut p) == 0 {
                end_of_list()?;
                break;
            }
        }
    }
    Ok(())
}

pub fn serial(port: &str, ms: u32, dump: bool) -> Result<File> {
    ensure!(valid_port(port), "invalid COM port");
    // OpenOptions uses CreateFileW (OPEN_EXISTING, exclusive, synchronous).
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(format!(r"\\.\{port}"))?;
    let mut cfg = Dcb {
        size: size_of::<Dcb>() as u32,
        ..Default::default()
    };
    // SAFETY: the File owns the live handle and the DCB outlives both calls.
    unsafe {
        ok(GetCommState(file.as_raw_handle(), &mut cfg))?;
        cfg.baud = 115200;
        cfg.bits = 8;
        cfg.stop = 0;
        cfg.parity = 0;
        cfg.flags = if dump { 0x1011 } else { 1 }; // binary, pyserial defaults DTR/RTS on for Dump only
        cfg.chars[0] = 17;
        cfg.chars[1] = 19;
        ok(SetCommState(file.as_raw_handle(), &cfg))?;
    }
    timeout(&file, ms)?;
    Ok(file)
}
pub fn timeout(file: &File, ms: u32) -> io::Result<()> {
    // Constant per read/write, no multiplier, no inter-byte timer.
    unsafe { ok(SetCommTimeouts(file.as_raw_handle(), &[0, 0, ms, 0, ms])) }
}
pub fn discard_rx(file: &File) -> io::Result<()> {
    unsafe { ok(PurgeComm(file.as_raw_handle(), 8)) }
}

#[test]
fn cng_vector() {
    assert_eq!(
        sha256(b"abc").unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}
