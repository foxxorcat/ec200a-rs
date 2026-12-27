//! Typed I2C0 master (ql port 0) with blocking and Embassy-async modes.
//!
//! SCL is dedicated module pin 41; SDA is Gpio35/module pin 42 and is consumed
//! by the constructor.  Both are open-drain and require external 1.8 V
//! pull-ups (2.2–4.7 kΩ).  There is no OSLO `ql_i2c_release` export.

use core::marker::PhantomData;

use ec200a_sys::ffi;

#[cfg(feature = "embassy")]
use crate::periph::Async;
use crate::periph::{Blocking, Error};
use crate::peripherals::{I2cToken, Peri};
use embedded_hal::i2c::Operation::{self, Read, Write};

// BETA0905 shifts the address without masking and underflows on empty
// writes. A zero-byte read sends an address but misses the final STOP.
fn validate(addr: u8, nonempty: bool) -> Result<(), Error> {
    if addr > 0x7f || !nonempty {
        Err(Error::INVALID_ARG)
    } else {
        Ok(())
    }
}

/// Bus speed.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum I2cMode {
    Standard = 0,
    Fast = 1,
}

/// Single bonded-out master. Supply an unshifted 7-bit address and nonempty
/// buffers. OSLO supports one write phase followed by one read phase, or
/// either phase alone. Other direction changes fail before any bus access.
/// The worker and scatter/gather adapter each bound a phase to 256 bytes.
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
        validate(addr, !data.is_empty())?;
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
        validate(addr, !buf.is_empty())?;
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
        validate(addr, !wr.is_empty() && !rd.is_empty())?;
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

#[cfg(feature = "embassy")]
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

    fn transaction(&mut self, address: u8, ops: &mut [Operation<'_>]) -> Result<(), Error> {
        validate(address, true)?;
        match ops {
            [] => Ok(()),
            [Read(r)] => self.read(address, r),
            [Write(w)] => self.write(address, w),
            [Write(w), Read(r)] => self.write_read(address, w, r),
            _ => {
                let mut packed = Packed::new(ops)?;
                let (w, r) = packed.buffers();
                if r.is_empty() {
                    return self.write(address, w);
                }
                if w.is_empty() {
                    self.read(address, r)?;
                } else {
                    self.write_read(address, w, r)?;
                }
                packed.scatter(ops);
                Ok(())
            }
        }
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
        validate(address, !read.is_empty())?;
        crate::worker::i2c_read(0, address, read).await
    }

    async fn write(&mut self, address: u8, write: &[u8]) -> Result<(), Error> {
        validate(address, !write.is_empty())?;
        crate::worker::i2c_write(0, address, write).await
    }

    async fn write_read(
        &mut self,
        address: u8,
        write: &[u8],
        read: &mut [u8],
    ) -> Result<(), Error> {
        validate(address, !write.is_empty() && !read.is_empty())?;
        crate::worker::i2c_write_read(0, address, write, read).await
    }

    async fn transaction(&mut self, address: u8, ops: &mut [Operation<'_>]) -> Result<(), Error> {
        validate(address, true)?;
        match ops {
            [] => Ok(()),
            [Read(r)] => self.read(address, r).await,
            [Write(w)] => self.write(address, w).await,
            [Write(w), Read(r)] => self.write_read(address, w, r).await,
            _ => {
                let mut packed = Packed::new(ops)?;
                let (w, r) = packed.buffers();
                if r.is_empty() {
                    return self.write(address, w).await;
                }
                if w.is_empty() {
                    self.read(address, r).await?;
                } else {
                    self.write_read(address, w, r).await?;
                }
                packed.scatter(ops);
                Ok(())
            }
        }
    }
}

// Adjacent operations of the same direction must share a single address
// phase. Stage fragmented requests only. Validate the entire sequence before
// dispatch so an unsupported repeated START cannot leave partial writes.
const LIMIT: usize = 256;
struct Packed {
    tx: [u8; LIMIT],
    rx: [u8; LIMIT],
    written: usize,
    read: usize,
}
impl Packed {
    fn new(ops: &[Operation<'_>]) -> Result<Self, Error> {
        let mut p = Self {
            tx: [0; LIMIT],
            rx: [0; LIMIT],
            written: 0,
            read: 0,
        };
        for op in ops {
            match op {
                Write(_) if p.read != 0 => return Err(Error::UNSUPPORTED),
                Write(w) if !w.is_empty() && w.len() <= LIMIT - p.written => {
                    p.tx[p.written..p.written + w.len()].copy_from_slice(w);
                    p.written += w.len();
                }
                Read(r) if !r.is_empty() && r.len() <= LIMIT - p.read => p.read += r.len(),
                _ => return Err(Error::INVALID_ARG),
            }
        }
        Ok(p)
    }
    fn buffers(&mut self) -> (&[u8], &mut [u8]) {
        (&self.tx[..self.written], &mut self.rx[..self.read])
    }
    fn scatter(&self, ops: &mut [Operation<'_>]) {
        let mut offset = 0;
        for op in ops {
            if let Read(r) = op {
                r.copy_from_slice(&self.rx[offset..offset + r.len()]);
                offset += r.len();
            }
        }
    }
}
