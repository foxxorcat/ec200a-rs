//! USB inventory via Linux sysfs / macOS IOKit. Enumeration never opens a tty.
use super::STOP;
use anyhow::{Context, Result, ensure};
use serialport::{SerialPortInfo, SerialPortType};
use std::{collections::HashSet, io, path::Path, sync::atomic::Ordering};

pub type NativePort = serialport::TTYPort;

pub fn ordinary_directory(path: &Path) -> io::Result<bool> {
    Ok(path.symlink_metadata()?.is_dir())
}

pub fn parse_port(name: &str) -> Result<String> {
    ensure!(
        name.starts_with("/dev/")
            && !name.chars().any(char::is_control)
            && name[5..].split('/').all(|c| !matches!(c, "" | "." | "..")),
        "expected a serial device path under /dev (e.g. /dev/ttyUSB0 or /dev/cu.usbmodem...)"
    );
    Ok(name.into())
}

#[derive(PartialEq)]
enum Kind {
    Parent,
    Repl,
    Dump,
}

pub struct Device {
    pub id: String,
    kind: Kind,
    port: Option<String>,
}
impl Device {
    pub fn is_parent(&self) -> bool {
        self.kind == Kind::Parent
    }
    pub fn is_repl(&self) -> bool {
        self.kind == Kind::Repl
    }
    pub fn is_dump(&self) -> bool {
        self.kind == Kind::Dump
    }
    pub fn port(&self) -> Option<&str> {
        self.port.as_deref()
    }
}

fn inventory(ports: Vec<SerialPortInfo>) -> Vec<Device> {
    let mut devices = Vec::new();
    let mut parents = HashSet::new();
    for port in ports {
        let SerialPortType::UsbPort(usb) = port.port_type else {
            continue;
        };
        if usb.vid != 0x2c7c || !matches!(usb.pid, 0x6000 | 0x6005) {
            continue;
        }
        // IOKit emits both callout and dial-in aliases for each serial port.
        if cfg!(target_os = "macos") && port.port_name.starts_with("/dev/tty.") {
            continue;
        }
        // Used only for reconnect identity. Never display the USB serial.
        let id = format!("{:?}/{:?}", usb.location, usb.serial_number);
        let kind = if usb.pid == 0x6000 {
            Kind::Dump
        } else {
            if parents.insert(id.clone()) {
                devices.push(Device {
                    id: id.clone(),
                    kind: Kind::Parent,
                    port: None,
                });
            }
            // Do not infer MI_20 from enumeration order, path suffix or an
            // adjacent data interface. Missing metadata requires --port.
            if usb.interface != Some(0x20)
                || (usb.location.is_none()
                    && usb.serial_number.as_deref().is_none_or(str::is_empty))
            {
                continue;
            }
            Kind::Repl
        };
        devices.push(Device {
            id,
            kind,
            port: Some(port.port_name),
        });
    }
    devices
}

pub fn devices() -> Result<Vec<Device>> {
    #[cfg(target_os = "linux")]
    std::fs::read_dir("/sys/class/tty").context("Linux USB enumeration requires sysfs")?;
    Ok(inventory(
        serialport::available_ports().context("enumerating serial devices")?,
    ))
}

extern "C" fn interrupt(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}
pub struct CtrlC(libc::sigaction);
impl CtrlC {
    pub fn install() -> Result<Self> {
        // SAFETY: the handler only stores one atomic flag. Both C structures
        // are valid through sigaction, which copies the new action by value.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            let mut old = std::mem::zeroed();
            action.sa_sigaction = interrupt as *const () as libc::sighandler_t;
            if libc::sigemptyset(&mut action.sa_mask) != 0
                || libc::sigaction(libc::SIGINT, &action, &mut old) != 0
            {
                return Err(io::Error::last_os_error())
                    .context("installing monitor SIGINT handler");
            }
            Ok(Self(old))
        }
    }
}
impl Drop for CtrlC {
    fn drop(&mut self) {
        // SAFETY: restore the previous action returned by sigaction.
        unsafe {
            libc::sigaction(libc::SIGINT, &self.0, std::ptr::null_mut());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serialport::UsbPortInfo;
    fn usb(pid: u16, interface: u8, parent: &str, name: &str) -> SerialPortInfo {
        SerialPortInfo {
            port_name: name.into(),
            port_type: SerialPortType::UsbPort(UsbPortInfo {
                vid: 0x2c7c,
                pid,
                interface: Some(interface),
                serial_number: Some(parent.into()),
                location: None,
                product: None,
                manufacturer: None,
            }),
        }
    }
    #[test]
    fn signal_sets_stop_and_tty_eof_is_not_idle() {
        // Never install a process-wide handler in a concurrent test harness.
        const CHILD: &str = "EC200A_TEST_SIGNAL_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("signal_sets_stop_and_tty_eof_is_not_idle")
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        assert_eq!(
            crate::platform::read_serial(&mut io::empty(), &mut [0])
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
        let _ctrl = CtrlC::install().unwrap();
        assert!(!STOP.load(Ordering::Relaxed));
        // SAFETY: SIGINT targets this isolated test process only.
        assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
        assert!(STOP.load(Ordering::Relaxed));
    }
    #[test]
    fn inventory_filters_composite_ports_without_opening_them() {
        let list = inventory(vec![
            usb(0x6005, 3, "a", "/dev/ttyUSB0"),
            usb(0x6005, 0x20, "a", "/dev/ttyUSB1"),
            usb(0x6005, 0x21, "b", "/dev/ttyUSB2"),
            usb(0x6000, 0, "c", "/dev/ttyUSB3"),
            usb(0x6005, 0x20, "", "/dev/ttyUSB4"),
        ]);
        assert_eq!(list.iter().filter(|d| d.is_parent()).count(), 3);
        assert_eq!(
            list.iter()
                .filter(|d| d.is_repl())
                .filter_map(Device::port)
                .collect::<Vec<_>>(),
            ["/dev/ttyUSB1"]
        );
        assert_eq!(
            list.iter().find(|d| d.is_dump()).unwrap().port(),
            Some("/dev/ttyUSB3")
        );
        assert_eq!(
            parse_port("/dev/cu.usbModemA").unwrap(),
            "/dev/cu.usbModemA"
        );
        for bad in ["ttyUSB0", "/dev/", "/dev/../etc", "/dev//tty", "/dev/tty\n"] {
            assert!(parse_port(bad).is_err());
        }
    }
}
