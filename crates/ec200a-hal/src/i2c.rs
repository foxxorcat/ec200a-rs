//! Typed I2C0 master (ql port 0) with blocking and Embassy-async modes.
//!
//! SCL is dedicated module pin 41; SDA is Gpio35/module pin 42 and is consumed
//! by the constructor.  Both are open-drain and require external 1.8 V
//! pull-ups (2.2–4.7 kΩ).  There is no OSLO `ql_i2c_release` export.

use core::marker::PhantomData;

use ec200a_sys::ffi;

use crate::periph::{Async, Blocking, Error};
use crate::peripherals::{I2cToken, Peri};

/// Bus speed.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum I2cMode {
    Standard = 0,
    Fast = 1,
}

/// The single bonded-out I2C master, parameterized by mode and lifetime.
pub struct I2c0<'d, M> {
    init_rc: i32,
    _mode: PhantomData<M>,
    _lifetime: PhantomData<&'d mut ()>,
}

impl<'d, M> I2c0<'d, M> {
    #[inline(always)]
    pub fn port(&self) -> u32 {
        0
    }

    /// Raw return value from the most recent `ql_i2c_init` call.
    pub fn init_rc(&self) -> i32 {
        self.init_rc
    }
}

impl<'d> I2c0<'d, Blocking> {
    pub fn new_blocking<T: I2cToken>(
        _token: Peri<'d, T>,
        _sda: Peri<'d, T::Sda>,
        mode: I2cMode,
    ) -> Result<Self, Error> {
        let init_rc = unsafe { ffi::ql_i2c_init(T::PORT, mode as u32) };
        Error::check(init_rc)?;
        Ok(Self {
            init_rc,
            _mode: PhantomData,
            _lifetime: PhantomData,
        })
    }

    pub fn write(&mut self, addr: u8, data: &[u8]) -> Result<(), Error> {
        Error::check(unsafe {
            ffi::ql_i2c_write_ext(
                0,
                addr as u32,
                core::ptr::null(),
                0,
                data.as_ptr(),
                data.len() as u32,
            )
        })
    }

    pub fn read(&mut self, addr: u8, buf: &mut [u8]) -> Result<(), Error> {
        Error::check(unsafe {
            ffi::ql_i2c_read_ext_delay(
                0,
                addr as u32,
                core::ptr::null(),
                0,
                buf.as_mut_ptr(),
                buf.len() as u32,
                0,
            )
        })
    }

    pub fn write_read(&mut self, addr: u8, wr: &[u8], rd: &mut [u8]) -> Result<(), Error> {
        Error::check(unsafe {
            ffi::ql_i2c_read_ext_delay(
                0,
                addr as u32,
                wr.as_ptr(),
                wr.len() as u32,
                rd.as_mut_ptr(),
                rd.len() as u32,
                0,
            )
        })
    }

    /// Probe a 7-bit address with a one-byte read.
    pub fn probe(&mut self, addr: u8) -> bool {
        let mut b = [0u8; 1];
        self.read(addr, &mut b).is_ok()
    }
}

impl<'d> I2c0<'d, Async> {
    pub fn new_async<T: I2cToken>(
        _token: Peri<'d, T>,
        _sda: Peri<'d, T::Sda>,
        mode: I2cMode,
    ) -> Result<Self, Error> {
        let init_rc = unsafe { ffi::ql_i2c_init(T::PORT, mode as u32) };
        Error::check(init_rc)?;
        Ok(Self {
            init_rc,
            _mode: PhantomData,
            _lifetime: PhantomData,
        })
    }
}

impl<'d> embedded_hal::i2c::ErrorType for I2c0<'d, Blocking> {
    type Error = Error;
}

impl<'d> embedded_hal::i2c::I2c<embedded_hal::i2c::SevenBitAddress> for I2c0<'d, Blocking> {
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
                    if let Some(embedded_hal::i2c::Operation::Read(r)) = tail.first_mut() {
                        I2c0::write_read(self, address, w, r)?;
                        i += 2;
                        continue;
                    }
                    I2c0::write(self, address, w)?;
                }
                embedded_hal::i2c::Operation::Read(r) => I2c0::read(self, address, r)?,
            }
            i += 1;
        }
        Ok(())
    }
}

#[cfg(feature = "embassy")]
impl<'d> embedded_hal_async::i2c::ErrorType for I2c0<'d, Async> {
    type Error = Error;
}

#[cfg(feature = "embassy")]
impl<'d> embedded_hal_async::i2c::I2c<embedded_hal_async::i2c::SevenBitAddress>
    for I2c0<'d, Async>
{
    async fn read(&mut self, address: u8, read: &mut [u8]) -> Result<(), Error> {
        crate::worker::i2c_read(0, address, read).await
    }

    async fn write(&mut self, address: u8, write: &[u8]) -> Result<(), Error> {
        crate::worker::i2c_write(0, address, write).await
    }

    async fn write_read(
        &mut self,
        address: u8,
        write: &[u8],
        read: &mut [u8],
    ) -> Result<(), Error> {
        crate::worker::i2c_write_read(0, address, write, read).await
    }

    async fn transaction(
        &mut self,
        address: u8,
        operations: &mut [embedded_hal_async::i2c::Operation<'_>],
    ) -> Result<(), Error> {
        let mut i = 0usize;
        while i < operations.len() {
            let (head, tail) = operations.split_at_mut(i + 1);
            match &mut head[i] {
                embedded_hal_async::i2c::Operation::Write(w) => {
                    if let Some(embedded_hal_async::i2c::Operation::Read(r)) = tail.first_mut() {
                        crate::worker::i2c_write_read(0, address, w, r).await?;
                        i += 2;
                        continue;
                    }
                    crate::worker::i2c_write(0, address, w).await?;
                }
                embedded_hal_async::i2c::Operation::Read(r) => {
                    crate::worker::i2c_read(0, address, r).await?;
                }
            }
            i += 1;
        }
        Ok(())
    }
}
