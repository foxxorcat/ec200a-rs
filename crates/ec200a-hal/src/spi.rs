//! SPI master over OSLO `ql_spi_*`.
//!
//! `SpiId::Spi0` → `ql_spi` port 0 (SSP0: CS pin 37, CLK 40, MOSI 38, MISO 39)
//! and `SpiId::Spi1` → `ql_spi` port 2 (SSP1: CS 26, CLK 27, MOSI 25, MISO 24).
//! There is **no** OSLO `ql_spi_release` export: dropping the handle is a
//! software state reset only (a later `Spi::new` re-initialises the port).
//!
//! Implements `embedded-hal` v1.0 `SpiBus<u8>`.

use ec200a_sys::ffi;

pub use crate::periph::Error;

/// Physical SPI peripheral.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum SpiId {
    /// SSP0 — `ql_spi` port 0 (MOSI 38, MISO 39, CS 37, CLK 40).
    Spi0 = 0,
    /// SSP1 — `ql_spi` port 2 (MOSI 25, MISO 24, CS 26, CLK 27).
    Spi1 = 2,
}

/// SPI master handle.
pub struct Spi {
    port: u32,
}

impl Spi {
    /// Initialise `id` with CPOL/CPHA `mode` (`0..=3`) and clock code `clk`
    /// (`0..=6` → 812.5 kHz, 1.625, 3.25, 6.5, 13, 26, 52 MHz).
    pub fn new(id: SpiId, mode: u8, clk: u8) -> Result<Self, Error> {
        if mode > 3 || clk > 6 {
            return Err(Error(-22));
        }
        let port = id as u32;
        let rc = unsafe { ffi::ql_spi_init(port, mode as u32, clk as u32 + 7) };
        Error::check(rc)?;
        Ok(Self { port })
    }

    /// The `ql_spi` port number.
    #[inline(always)]
    pub fn port(&self) -> u32 {
        self.port
    }

    /// Full-duplex transfer of `read.len() == write.len()` bytes.
    pub fn transfer_bytes(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Error> {
        if read.len() != write.len() {
            return Err(Error(-22));
        }
        let rc = unsafe {
            ffi::ql_spi_write_read(self.port, read.as_mut_ptr(), write.as_ptr(), read.len() as u32)
        };
        Error::check(rc)
    }
}

impl embedded_hal::spi::ErrorType for Spi {
    type Error = Error;
}

impl embedded_hal::spi::SpiBus<u8> for Spi {
    fn read(&mut self, words: &mut [u8]) -> Result<(), Error> {
        let rc = unsafe { ffi::ql_spi_read(self.port, words.as_mut_ptr(), words.len() as u32) };
        Error::check(rc)
    }

    fn write(&mut self, words: &[u8]) -> Result<(), Error> {
        let rc = unsafe { ffi::ql_spi_write(self.port, words.as_ptr(), words.len() as u32) };
        Error::check(rc)
    }

    fn transfer(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Error> {
        self.transfer_bytes(read, write)
    }

    fn transfer_in_place(&mut self, words: &mut [u8]) -> Result<(), Error> {
        // `ql_spi_write_read` needs separate TX/RX buffers; chunk through a
        // small stack buffer so `words` can be used for both directions.
        const CHUNK: usize = 32;
        let mut tx = [0u8; CHUNK];
        for chunk in words.chunks_mut(CHUNK) {
            let n = chunk.len();
            tx[..n].copy_from_slice(chunk);
            let rc = unsafe {
                ffi::ql_spi_write_read(self.port, chunk.as_mut_ptr(), tx.as_ptr(), n as u32)
            };
            Error::check(rc)?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}
