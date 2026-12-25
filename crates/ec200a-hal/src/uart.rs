//! Hardware UART ports 1 and 2 over OSLO `ql_uart_*`.
//!
//! * **UART0** (port 0) is the OSLO debug console: `ql_uart_open(0, ..)`
//!   silences the debug log and closing restores it.  It is deliberately not
//!   part of [`UartId`] — do not open it from an application.
//! * **UART3** (port 3) is the USB CDC virtual port — use [`crate::port3`].
//! * **UART2** is the main / AT port; opening it takes the AT channel away
//!   from the modem, so it is only for a dedicated data link.
//!
//! `Uart` implements `embedded-io` `Read`/`Write` (blocking) and also exposes
//! non-blocking `write_bytes` / `read_bytes` / `read_timeout` helpers.

use ec200a_sys::ffi;

pub use crate::periph::Error;

/// The two physical UARTs an application may own.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum UartId {
    /// `ql_uart` port 1 — TX pin 63 / RX pin 66, no RTS/CTS.
    Uart1 = 1,
    /// `ql_uart` port 2 — main UART / AT (TX 67, RX 68, RTS 65, CTS 64).
    Uart2 = 2,
}

/// A hardware UART opened through OSLO (8N1 by default).
pub struct Uart {
    port: u32,
}

impl Uart {
    /// Open `id` at `baud`, 8 data bits, 1 stop bit, no parity, no flow
    /// control.
    pub fn new(id: UartId, baud: u32) -> Result<Self, Error> {
        Self::new_with(id, baud, false)
    }

    /// Open `id` at `baud`, 8N1, with the flow-control flag `flow`.
    ///
    /// `ql_uart_open` returning `-2` ("already open") is treated as success.
    pub fn new_with(id: UartId, baud: u32, flow: bool) -> Result<Self, Error> {
        let port = id as u32;
        let rc = unsafe { ffi::ql_uart_open(port, baud, flow as u32) };
        if rc != 0 && rc != -2 {
            return Err(Error(rc));
        }
        // 8-byte DCB: {u32 baud, u8 data_bits_code, u8 stop_code, u8 parity,
        //              u8 flow} — 8N1 = {baud, 3, 0, 0, flow}.
        let mut dcb = [0u8; 8];
        dcb[..4].copy_from_slice(&baud.to_le_bytes());
        dcb[4] = 3;
        dcb[5] = 0;
        dcb[6] = 0;
        dcb[7] = flow as u8;
        let rc = unsafe { ffi::ql_uart_set_dcbconfig(port, dcb.as_ptr()) };
        if rc != 0 {
            let _ = unsafe { ffi::ql_uart_close(port) };
            return Err(Error(rc));
        }
        Ok(Self { port })
    }

    /// The `ql_uart` port number.
    #[inline(always)]
    pub fn port(&self) -> u32 {
        self.port
    }

    /// Queue `buf` into the TX ring without blocking; returns the number of
    /// bytes queued (`0` when the ring is full).
    pub fn write_bytes(&mut self, buf: &[u8]) -> Result<usize, Error> {
        let rc = unsafe { ffi::ql_uart_write(self.port, buf.as_ptr(), buf.len() as u32) };
        if rc < 0 { Err(Error(rc)) } else { Ok(rc as usize) }
    }

    /// Read whatever is available in the RX ring without blocking; `0` when
    /// the ring is empty.
    pub fn read_bytes(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        let rc = unsafe { ffi::ql_uart_read(self.port, buf.as_mut_ptr(), buf.len() as u32) };
        if rc < 0 { Err(Error(rc)) } else { Ok(rc as usize) }
    }

    /// Bytes currently readable from the RX ring.
    pub fn rx_len(&self) -> usize {
        let rc = unsafe { ffi::ql_uart_get_rx_data_len(self.port) };
        if rc < 0 { 0 } else { rc as usize }
    }

    /// Write all of `data`, waiting (1 ms sleeps) while the TX ring is full.
    pub fn write_all(&mut self, data: &[u8]) -> Result<(), Error> {
        let mut done = 0usize;
        while done < data.len() {
            let n = self.write_bytes(&data[done..])?;
            done += n;
            if done < data.len() {
                let _ = crate::os::Task::sleep_ms(1);
            }
        }
        Ok(())
    }

    /// Read into `buf` until it is full or `timeout_ms` elapsed; returns the
    /// number of bytes read.
    pub fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: u32) -> Result<usize, Error> {
        let mut got = 0usize;
        let mut waited = 0u32;
        loop {
            if got < buf.len() {
                let n = unsafe {
                    ffi::ql_uart_read(self.port, buf[got..].as_mut_ptr(), (buf.len() - got) as u32)
                };
                if n < 0 {
                    return Err(Error(n));
                }
                got += n as usize;
            }
            if got >= buf.len() || waited >= timeout_ms {
                return Ok(got);
            }
            let _ = crate::os::Task::sleep_ms(1);
            waited += 1;
        }
    }

    /// Close the port (`ql_uart_close`); `Drop` does the same.
    pub fn release(self) {}
}

impl Drop for Uart {
    fn drop(&mut self) {
        let _ = unsafe { ffi::ql_uart_close(self.port) };
    }
}

impl embedded_io::ErrorType for Uart {
    type Error = Error;
}

impl embedded_io::Read for Uart {
    /// Blocking read: waits (1 ms sleeps) until at least one byte arrives.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            let n = self.read_bytes(buf)?;
            if n > 0 {
                return Ok(n);
            }
            let _ = crate::os::Task::sleep_ms(1);
        }
    }
}

impl embedded_io::Write for Uart {
    /// Blocking write: returns `Ok(buf.len())` once every byte is queued.
    fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        self.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}
