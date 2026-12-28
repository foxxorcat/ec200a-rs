//! Device discovery, signal handling and native serial transport.
use anyhow::{Context, Result};
use serialport::SerialPort;
use std::{io, sync::atomic::AtomicBool, time::Duration};

#[cfg(windows)]
#[path = "windows.rs"]
mod native;
#[cfg(unix)]
#[path = "unix.rs"]
mod native;
pub use native::*;

pub static STOP: AtomicBool = AtomicBool::new(false);

pub fn serial(port: &str, ms: u32, dump: bool) -> Result<NativePort> {
    serial_at(port, 115200, ms, dump)
}
pub fn serial_at(port: &str, baud: u32, ms: u32, dump: bool) -> Result<NativePort> {
    let port = parse_port(port)?;
    // Exclusive native open, 8N1 with no flow control. Match pyserial line
    // levels on the Dump port only. Explicitly check both line operations.
    let mut com = serialport::new(&port, baud)
        .timeout(Duration::from_millis(ms.into()))
        .open_native()
        .with_context(|| format!("opening {port}"))?;
    com.write_data_terminal_ready(dump)
        .with_context(|| format!("setting DTR={dump} on {port}"))?;
    com.write_request_to_send(dump)
        .with_context(|| format!("setting RTS={dump} on {port}"))?;
    Ok(com)
}

// Normalize timeouts only. A tty that reaches EOF must reconnect, not spin.
pub fn read_serial(port: &mut impl io::Read, buf: &mut [u8]) -> io::Result<usize> {
    match port.read(buf) {
        Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(0),
        #[cfg(unix)]
        Ok(0) if !buf.is_empty() => Err(io::ErrorKind::UnexpectedEof.into()),
        other => other,
    }
}
