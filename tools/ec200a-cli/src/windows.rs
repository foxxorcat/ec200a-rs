//! Windows inventory checks. Dry runs skip device and process enumeration.
use super::STOP;
use anyhow::{Context, Result, ensure};
use std::sync::atomic::Ordering;
use windows_sys::Win32::System::Console::{CTRL_C_EVENT, SetConsoleCtrlHandler};
pub type NativePort = serialport::COMPort;
use std::{
    io,
    os::windows::{
        fs::MetadataExt,
        io::{FromRawHandle, OwnedHandle},
    },
    ptr::null,
};
use windows_sys::Win32::{
    Devices::DeviceAndDriverInstallation::*,
    Foundation::{
        ERROR_INVALID_DATA, ERROR_NO_MORE_FILES, ERROR_NO_MORE_ITEMS, INVALID_HANDLE_VALUE,
    },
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
// Only the documented terminator for the API that just returned FALSE is benign.
fn end_of_list(e: io::Error, expected: u32) -> io::Result<()> {
    if e.raw_os_error() == Some(expected as i32) {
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
    // SetupAPI returns uppercase instance IDs here. Match the complete USB key.
    pub fn usb_key(&self) -> &str {
        self.id
            .strip_prefix("USB\\VID_")
            .and_then(|s| s.split_once('\\'))
            .map_or("", |(k, _)| k)
    }
    pub fn is_parent(&self) -> bool {
        self.usb_key() == "2C7C&PID_6005"
    }
    pub fn is_repl(&self) -> bool {
        self.usb_key() == "2C7C&PID_6005&MI_20"
    }
    pub fn is_dump(&self) -> bool {
        self.usb_key() == "2C7C&PID_6000"
    }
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
            return Err(io::Error::last_os_error())
                .context("SetupDiGetClassDevsW (present devices)");
        }
        let list = List(raw);
        let mut result = Vec::new();
        for i in 0.. {
            let mut info: SP_DEVINFO_DATA = std::mem::zeroed();
            info.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiEnumDeviceInfo(list.0, i, &mut info) == 0 {
                end_of_list(io::Error::last_os_error(), ERROR_NO_MORE_ITEMS)
                    .with_context(|| format!("SetupDiEnumDeviceInfo at index {i}"))?;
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
            ))
            .with_context(|| format!("SetupDiGetDeviceInstanceIdW at index {i}"))?;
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
                    ensure!(
                        kind == 1,
                        "invalid type {kind} for device property {prop} at index {i}"
                    );
                    name = from_wide(&buf);
                    break;
                }
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(ERROR_INVALID_DATA as i32) {
                    return Err(e).with_context(|| {
                        format!("SetupDiGetDeviceRegistryPropertyW property {prop} at index {i}")
                    });
                }
            }
            result.push(Device { id, name });
        }
        Ok(result)
    }
}

fn for_each_process(mut visit: impl FnMut(&PROCESSENTRY32W) -> Result<()>) -> Result<()> {
    // SAFETY: snapshot is a CloseHandle-owned kernel object. POD struct uses SDK layout.
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error()).context("CreateToolhelp32Snapshot (processes)");
        }
        let _owner = OwnedHandle::from_raw_handle(h as _);
        let mut p: PROCESSENTRY32W = std::mem::zeroed();
        p.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(h, &mut p) == 0 {
            return end_of_list(io::Error::last_os_error(), ERROR_NO_MORE_FILES)
                .context("Process32FirstW");
        }
        loop {
            visit(&p)?;
            if Process32NextW(h, &mut p) == 0 {
                end_of_list(io::Error::last_os_error(), ERROR_NO_MORE_FILES)
                    .context("Process32NextW")?;
                break;
            }
        }
    }
    Ok(())
}

pub fn check_download_tools() -> Result<()> {
    for_each_process(|p| {
        let exe = from_wide(&p.szExeFile).to_ascii_lowercase();
        ensure!(
            !matches!(&*exe, "swdconsole.exe" | "qflash.exe" | "qpycom.exe"),
            "close {exe} before downloading"
        );
        Ok(())
    })
}

pub fn parse_port(name: &str) -> Result<String> {
    ensure!(valid_port(name), "expected COM port, e.g. COM19");
    Ok(name.to_ascii_uppercase())
}

unsafe extern "system" fn interrupt(event: u32) -> i32 {
    if event == CTRL_C_EVENT {
        STOP.store(true, Ordering::Relaxed);
        return 1;
    }
    0
}
pub struct CtrlC;
impl CtrlC {
    pub fn install() -> Result<Self> {
        // SAFETY: static callback, no borrowed state or I/O on the handler thread.
        if unsafe { SetConsoleCtrlHandler(Some(interrupt), 1) } == 0 {
            return Err(io::Error::last_os_error()).context("installing monitor Ctrl+C handler");
        }
        Ok(Self)
    }
}
impl Drop for CtrlC {
    fn drop(&mut self) {
        unsafe {
            SetConsoleCtrlHandler(Some(interrupt), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumeration_terminators_are_api_specific() {
        for (api, end) in [(ERROR_NO_MORE_FILES, 18), (ERROR_NO_MORE_ITEMS, 259)] {
            for code in [18, 259, 5, 6] {
                let result = end_of_list(io::Error::from_raw_os_error(code), api);
                if code == end {
                    result.unwrap();
                } else {
                    assert_eq!(result.unwrap_err().raw_os_error(), Some(code));
                }
            }
        }
    }

    #[test]
    fn toolhelp_walk_reaches_end_and_finds_current_process() -> Result<()> {
        let mut found = false;
        for_each_process(|p| {
            found |= p.th32ProcessID == std::process::id();
            Ok(())
        })?;
        assert!(found);
        Ok(())
    }
}
