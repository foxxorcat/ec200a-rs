//! Typed SPI master with blocking and Embassy-async modes.
//!
//! `Spi0` uses ql port 0 (CS 37, CLK 40, MOSI 38, MISO 39); `Spi1` uses ql
//! port 2 (CS 26, CLK 27, MOSI 25, MISO 24).  Construction consumes the
//! peripheral and all four pin tokens.  There is no OSLO `ql_spi_release`:
//! dropping a driver is only a software ownership release.
//! SPI1 shares pads with PCM CLK, DOUT, DIN and SYNC. Reserve all four
//! with [`crate::peripherals::PcmPins`] on a board wired for PCM. Never
//! drive them as SPI while an external codec or OSLO is using those pins.
//!
//! `SpiBus<u8>` exposes a dedicated bus. OSLO owns the hardware CS pin.
//! Completed transfers need no drain. After cancelling an async transfer,
//! await `flush` before reconfiguring the pins. CS continuity across OSLO calls or DMA
//! chunks is unverified. Do not treat this bus as a `SpiDevice` transaction.

use core::marker::PhantomData;

use ec200a_sys::ffi;

#[cfg(feature = "embassy")]
use crate::periph::Async;
use crate::periph::{Blocking, Error};
use crate::peripherals::{Peri, SpiToken};

/// SPI master handle.  `M` is [`Blocking`] or [`crate::periph::Async`].
pub struct Spi<'d, M> {
    port: u32,
    init_rc: i32,
    _mode: PhantomData<M>,
    _lifetime: PhantomData<&'d mut ()>,
}

impl<'d, M> Spi<'d, M> {
    #[inline(always)]
    pub fn port(&self) -> u32 {
        self.port
    }

    /// Raw return value from the most recent `ql_spi_init` call.
    pub fn init_rc(&self) -> i32 {
        self.init_rc
    }
}

fn init<T: SpiToken>(mode: u8, clk: u8) -> i32 {
    if mode > 3 || clk > 6 {
        return -22;
    }
    unsafe { ffi::ql_spi_init(T::PORT, mode as u32, clk as u32 + 7) }
}

impl<'d> Spi<'d, Blocking> {
    /// Initialise a blocking SPI master, consuming its four associated pins.
    pub fn new_blocking<T: SpiToken>(
        _token: Peri<'d, T>,
        _clk_pin: Peri<'d, T::Clk>,
        _mosi_pin: Peri<'d, T::Mosi>,
        _miso_pin: Peri<'d, T::Miso>,
        _cs_pin: Peri<'d, T::Cs>,
        mode: u8,
        clk: u8,
    ) -> Result<Self, Error> {
        let init_rc = init::<T>(mode, clk);
        Error::check(init_rc)?;
        Ok(Self {
            port: T::PORT,
            init_rc,
            _mode: PhantomData,
            _lifetime: PhantomData,
        })
    }

    /// Full-duplex transfer.  For the common equal-length prefix this uses
    /// `ql_spi_write_read`; a longer RX side is clocked with `ql_spi_read`,
    /// and a longer TX side with `ql_spi_write` (zero-fill is not needed for
    /// the full-duplex prefix).
    pub fn transfer_bytes(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Error> {
        let common = read.len().min(write.len());
        for (r, w) in read[..common]
            .chunks_mut(32)
            .zip(write[..common].chunks(32))
        {
            Error::check(unsafe {
                ffi::ql_spi_write_read(self.port, r.as_mut_ptr(), w.as_ptr(), r.len() as u32)
            })?;
        }
        if read.len() > common {
            for r in read[common..].chunks_mut(32) {
                Error::check(unsafe {
                    ffi::ql_spi_read(self.port, r.as_mut_ptr(), r.len() as u32)
                })?;
            }
        } else if write.len() > common {
            for w in write[common..].chunks(32) {
                Error::check(unsafe { ffi::ql_spi_write(self.port, w.as_ptr(), w.len() as u32) })?;
            }
        }
        Ok(())
    }
}

#[cfg(feature = "embassy")]
impl<'d> Spi<'d, Async> {
    /// Initialise an async SPI master.  Transfers are executed by the shared
    /// ThreadX offload worker, never by polling the executor thread.
    pub fn new_async<T: SpiToken>(
        _token: Peri<'d, T>,
        _clk_pin: Peri<'d, T::Clk>,
        _mosi_pin: Peri<'d, T::Mosi>,
        _miso_pin: Peri<'d, T::Miso>,
        _cs_pin: Peri<'d, T::Cs>,
        mode: u8,
        clk: u8,
    ) -> Result<Self, Error> {
        let init_rc = init::<T>(mode, clk);
        Error::check(init_rc)?;
        Ok(Self {
            port: T::PORT,
            init_rc,
            _mode: PhantomData,
            _lifetime: PhantomData,
        })
    }
}

impl<'d> embedded_hal::spi::ErrorType for Spi<'d, Blocking> {
    type Error = Error;
}

impl<'d> embedded_hal::spi::SpiBus<u8> for Spi<'d, Blocking> {
    fn read(&mut self, words: &mut [u8]) -> Result<(), Error> {
        if words.is_empty() {
            return Ok(());
        }
        Error::check(unsafe { ffi::ql_spi_read(self.port, words.as_mut_ptr(), words.len() as u32) })
    }

    fn write(&mut self, words: &[u8]) -> Result<(), Error> {
        if words.is_empty() {
            return Ok(());
        }
        Error::check(unsafe { ffi::ql_spi_write(self.port, words.as_ptr(), words.len() as u32) })
    }

    fn transfer(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Error> {
        self.transfer_bytes(read, write)
    }

    fn transfer_in_place(&mut self, words: &mut [u8]) -> Result<(), Error> {
        // ql_spi_write_read is full duplex; a small stack TX bounce avoids
        // relying on an undocumented in-place aliasing guarantee.
        let mut tx = [0u8; 32];
        for chunk in words.chunks_mut(32) {
            tx[..chunk.len()].copy_from_slice(chunk);
            Error::check(unsafe {
                ffi::ql_spi_write_read(
                    self.port,
                    chunk.as_mut_ptr(),
                    tx.as_ptr(),
                    chunk.len() as u32,
                )
            })?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

#[cfg(feature = "embassy")]
impl<'d> embedded_hal_async::spi::ErrorType for Spi<'d, Async> {
    type Error = Error;
}

#[cfg(feature = "embassy")]
impl<'d> embedded_hal_async::spi::SpiBus<u8> for Spi<'d, Async> {
    async fn read(&mut self, words: &mut [u8]) -> Result<(), Error> {
        crate::worker::spi_read(self.port, words).await
    }

    async fn write(&mut self, words: &[u8]) -> Result<(), Error> {
        crate::worker::spi_write(self.port, words).await
    }

    async fn transfer(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Error> {
        crate::worker::spi_transfer(self.port, read, write).await
    }

    async fn transfer_in_place(&mut self, words: &mut [u8]) -> Result<(), Error> {
        crate::worker::spi_transfer_in_place(self.port, words).await
    }

    async fn flush(&mut self) -> Result<(), Error> {
        // A cancelled worker job can still be in blocking FFI. Don't steal
        // the shared worker's single submitter waker from another bus.
        while crate::worker::cancellation_pending() {
            embassy_time::Timer::after_millis(5).await;
        }
        Ok(())
    }
}

#[path = "spi/device.rs"]
mod device;
pub use device::{DeviceError, ExclusiveDevice};
