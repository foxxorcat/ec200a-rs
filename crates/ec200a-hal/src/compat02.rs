//! embedded-hal 0.2 adapters. Keep all hardware policy in the current drivers.
use crate::{
    delay::Delay,
    gpio::{ExtiInput, Flex, Input, Output},
    i2c::I2c0,
    periph::{Blocking, Error},
    spi::Spi,
};
use embedded_hal::{delay::DelayNs, spi::SpiBus};
use embedded_hal_02::{
    blocking::{delay, i2c, spi},
    digital::v2 as digital,
};

macro_rules! input {
    ($pin:ident) => {
        impl digital::InputPin for $pin<'_> {
            type Error = Error;
            fn is_high(&self) -> Result<bool, Error> {
                $pin::is_high(self)
            }
            fn is_low(&self) -> Result<bool, Error> {
                $pin::is_low(self)
            }
        }
    };
}
input!(Input);
input!(ExtiInput);
input!(Flex);

macro_rules! output {
    ($pin:ident) => {
        impl digital::OutputPin for $pin<'_> {
            type Error = Error;
            fn set_high(&mut self) -> Result<(), Error> {
                $pin::set_high(self)
            }
            fn set_low(&mut self) -> Result<(), Error> {
                $pin::set_low(self)
            }
        }
        impl digital::StatefulOutputPin for $pin<'_> {
            fn is_set_high(&self) -> Result<bool, Error> {
                self.driven_high()
            }
            fn is_set_low(&self) -> Result<bool, Error> {
                self.driven_high().map(|high| !high)
            }
        }
        impl digital::toggleable::Default for $pin<'_> {}
    };
}
output!(Output);
output!(Flex);

macro_rules! delay {
    ($n:ty) => {
        impl delay::DelayMs<$n> for Delay {
            fn delay_ms(&mut self, ms: $n) {
                DelayNs::delay_ms(self, ms.into())
            }
        }
        impl delay::DelayUs<$n> for Delay {
            fn delay_us(&mut self, us: $n) {
                DelayNs::delay_us(self, us.into())
            }
        }
    };
}
delay!(u8);
delay!(u16);
delay!(u32);

impl spi::Transfer<u8> for Spi<'_, Blocking> {
    type Error = Error;
    fn transfer<'w>(&mut self, words: &'w mut [u8]) -> Result<&'w [u8], Error> {
        SpiBus::transfer_in_place(self, words)?;
        Ok(words)
    }
}
impl spi::Write<u8> for Spi<'_, Blocking> {
    type Error = Error;
    fn write(&mut self, words: &[u8]) -> Result<(), Error> {
        SpiBus::write(self, words)
    }
}
impl i2c::Read for I2c0<'_, Blocking> {
    type Error = Error;
    fn read(&mut self, addr: u8, buf: &mut [u8]) -> Result<(), Error> {
        I2c0::read(self, addr, buf)
    }
}
impl i2c::Write for I2c0<'_, Blocking> {
    type Error = Error;
    fn write(&mut self, addr: u8, buf: &[u8]) -> Result<(), Error> {
        I2c0::write(self, addr, buf)
    }
}
impl i2c::WriteRead for I2c0<'_, Blocking> {
    type Error = Error;
    fn write_read(&mut self, addr: u8, wr: &[u8], rd: &mut [u8]) -> Result<(), Error> {
        I2c0::write_read(self, addr, wr, rd)
    }
}
