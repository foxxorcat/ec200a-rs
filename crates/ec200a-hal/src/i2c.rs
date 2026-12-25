//! I2C master on TWSI0 (`ql_i2c` port 0).
//!
//! SCL = pin 41, SDA = pin 42, open-drain: **external 1.8 V pull-ups are
//! required** (2.2–4.7 kΩ to 1.8 V; the manual suggests 4.7 kΩ × 2).  Port 1
//! (TWSI1) is not bonded out on EC200A-CNHA.  There is **no** OSLO
//! `ql_i2c_release` export.
//!
//! `I2c0` has inherent `read` / `write` / `write_read` / `probe` methods and
//! implements `embedded-hal` v1.0 `I2c<SevenBitAddress>`.

use ec200a_sys::ffi;

pub use crate::periph::Error;

/// Bus speed.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum I2cMode {
    /// Standard mode (`0`).
    Standard = 0,
    /// Fast mode (`1`).
    Fast = 1,
}

/// The single bonded-out I2C master (`ql_i2c` port 0).
pub struct I2c0 {
    _private: (),
}

impl I2c0 {
    /// Initialise TWSI0 in `mode`.
    pub fn new(mode: I2cMode) -> Result<Self, Error> {
        let rc = unsafe { ffi::ql_i2c_init(0, mode as u32) };
        Error::check(rc)?;
        Ok(Self { _private: () })
    }

    /// Write `data` to `addr` (7-bit).
    pub fn write(&mut self, addr: u8, data: &[u8]) -> Result<(), Error> {
        let rc = unsafe {
            ffi::ql_i2c_write_ext(
                0,
                addr as u32,
                core::ptr::null(),
                0,
                data.as_ptr(),
                data.len() as u32,
            )
        };
        Error::check(rc)
    }

    /// Read into `buf` from `addr` (7-bit).
    pub fn read(&mut self, addr: u8, buf: &mut [u8]) -> Result<(), Error> {
        let rc = unsafe {
            ffi::ql_i2c_read_ext_delay(
                0,
                addr as u32,
                core::ptr::null(),
                0,
                buf.as_mut_ptr(),
                buf.len() as u32,
                0,
            )
        };
        Error::check(rc)
    }

    /// Write `wr`, then read into `rd` from `addr` (7-bit).
    pub fn write_read(&mut self, addr: u8, wr: &[u8], rd: &mut [u8]) -> Result<(), Error> {
        let rc = unsafe {
            ffi::ql_i2c_read_ext_delay(
                0,
                addr as u32,
                wr.as_ptr(),
                wr.len() as u32,
                rd.as_mut_ptr(),
                rd.len() as u32,
                0,
            )
        };
        Error::check(rc)
    }

    /// Probe `addr` (7-bit) with a 1-byte read; `true` when the device ACKs.
    pub fn probe(&mut self, addr: u8) -> bool {
        let mut b = [0u8; 1];
        self.read(addr, &mut b).is_ok()
    }
}

impl embedded_hal::i2c::ErrorType for I2c0 {
    type Error = Error;
}

impl embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress> for I2c0 {
    fn read(&mut self, address: u8, read: &mut [u8]) -> Result<(), Error> {
        I2c0::read(self, address, read)
    }

    fn write(&mut self, address: u8, write: &[u8]) -> Result<(), Error> {
        I2c0::write(self, address, write)
    }

    fn write_read(&mut self, address: u8, write: &[u8], read: &mut [u8]) -> Result<(), Error> {
        I2c0::write_read(self, address, write, read)
    }

    fn transaction(
        &mut self,
        address: u8,
        operations: &mut [embedded_hal::i2c::Operation<'_>],
    ) -> Result<(), Error> {
        let mut i = 0usize;
        while i < operations.len() {
            let (head, tail) = operations.split_at_mut(i + 1);
            match &mut head[i] {
                embedded_hal::i2c::Operation::Write(w) => {
                    // A Write immediately followed by a Read is one combined
                    // "command + read" transfer.
                    if let Some(embedded_hal::i2c::Operation::Read(r)) = tail.first_mut() {
                        I2c0::write_read(self, address, w, r)?;
                        i += 2;
                        continue;
                    }
                    I2c0::write(self, address, w)?;
                }
                embedded_hal::i2c::Operation::Read(r) => {
                    I2c0::read(self, address, r)?;
                }
            }
            i += 1;
        }
        Ok(())
    }
}
