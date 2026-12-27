//! Windows inventory checks. No device or process enumeration on offline paths.
use anyhow::{Context, Result, ensure};
use serialport::{COMPort, SerialPort};
use std::{
    io,
    os::windows::{
        fs::MetadataExt,
        io::{FromRawHandle, OwnedHandle},
    },
    ptr::null,
    time::Duration,
};
use windows_sys::Win32::{
    Devices::DeviceAndDriverInstallation::*,
    Foundation::{ERROR_INVALID_DATA, ERROR_NO_MORE_ITEMS, INVALID_HANDLE_VALUE},
    System::Diagnostics::ToolHelp::*,
};

pub fn ordinary_directory(path: &std::path::Path) -> io::Result<bool> {
    let m = path.symlink_metadata()?;
    Ok(m.is_dir() && m.file_attributes() & 0x400 == 0) // FILE_ATTRIBUTE_REPARSE_POINT
}

struct List(HDEVINFO);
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
    if e.raw_os_error() == Some(ERROR_NO_MORE_ITEMS as i32) {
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
fn valid_port(s: &str) -> bool {
    s.to_ascii_uppercase().strip_prefix("COM").is_some_and(|n| {
        !n.is_empty() && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit())
    })
}

pub fn devices() -> Result<Vec<Device>> {
    // SAFETY: use a fresh, owned DIGCF_PRESENT | DIGCF_ALLCLASSES set, cbSize
    // initialized for every index. Instance ID counts WCHARs, SPDRP uses bytes.
    unsafe {
        let raw = SetupDiGetClassDevsW(null(), null(), 0, DIGCF_PRESENT | DIGCF_ALLCLASSES);
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        let list = List(raw);
        let mut result = Vec::new();
        for i in 0.. {
            let mut info: SP_DEVINFO_DATA = std::mem::zeroed();
            info.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiEnumDeviceInfo(list.0, i, &mut info) == 0 {
                end_of_list()?;
                break;
            }
            let mut buf = [0u16; 2048];
            let mut need = 0;
            ok(SetupDiGetDeviceInstanceIdW(
                list.0,
                &info,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut need,
            ))?;
            let id = from_wide(&buf).to_ascii_uppercase();
            let mut name = String::new();
            for prop in [SPDRP_FRIENDLYNAME, SPDRP_DEVICEDESC] {
                // friendly name, then device description
                buf.fill(0);
                let mut kind = 0;
                if SetupDiGetDeviceRegistryPropertyW(
                    list.0,
                    &info,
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
                if e.raw_os_error() != Some(ERROR_INVALID_DATA as i32) {
                    return Err(e.into());
                }
            }
            result.push(Device { id, name });
        }
        Ok(result)
    }
}

pub fn check_download_tools() -> Result<()> {
    // SAFETY: snapshot is a CloseHandle-owned kernel object. POD struct uses SDK layout.
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        let _owner = OwnedHandle::from_raw_handle(h as _);
        let mut p: PROCESSENTRY32W = std::mem::zeroed();
        p.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        ok(Process32FirstW(h, &mut p))?;
        loop {
            let exe = from_wide(&p.szExeFile).to_ascii_lowercase();
            ensure!(
                !matches!(&*exe, "swdconsole.exe" | "qflash.exe" | "qpycom.exe"),
                "close {exe} before downloading"
            );
            if Process32NextW(h, &mut p) == 0 {
                end_of_list()?;
                break;
            }
        }
    }
    Ok(())
}

pub fn parse_port(name: &str) -> Result<String> {
    ensure!(valid_port(name), "expected COM port, e.g. COM19");
    Ok(name.to_ascii_uppercase())
}

pub fn serial(port: &str, ms: u32, dump: bool) -> Result<COMPort> {
    ensure!(valid_port(port), "invalid COM port");
    // Exclusive Windows open, 8N1 with no flow control. Match pyserial line
    // levels on the Dump port only. Explicitly check both line operations.
    let mut com = serialport::new(port, 115200)
        .timeout(Duration::from_millis(ms.into()))
        .open_native()
        .with_context(|| format!("opening {port}"))?;
    com.write_data_terminal_ready(dump)?;
    com.write_request_to_send(dump)?;
    Ok(com)
}

// A serialport timeout is the old zero-byte read. Keep other I/O errors fatal.
pub fn read_serial(port: &mut impl io::Read, buf: &mut [u8]) -> io::Result<usize> {
    match port.read(buf) {
        Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(0),
        other => other,
    }
}
