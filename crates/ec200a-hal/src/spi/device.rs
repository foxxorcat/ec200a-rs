//! Exclusive, active-low software chip select. Leave SPI0 hardware CS (module
//! pin 37) NC. Never tie it to the software pin or another enabled slave.
use embedded_hal::{
    digital::OutputPin,
    spi::{self, ErrorKind, Operation},
};

/// Bus errors have priority if both transfer and release failed.
#[derive(Debug, PartialEq, Eq)]
pub enum DeviceError<B, C> {
    Bus(B),
    Cs(C),
    BusAndCs(B, C),
}

impl<B: spi::Error, C: embedded_hal::digital::Error> spi::Error for DeviceError<B, C> {
    fn kind(&self) -> ErrorKind {
        match self {
            Self::Bus(e) | Self::BusAndCs(e, _) => e.kind(),
            Self::Cs(_) => ErrorKind::ChipSelectFault,
        }
    }
}

/// Owns the entire bus, one independent GPIO and a delay provider.
/// The OSLO hardware CS pin must be unconnected. The HAL delay has 5 ms
/// granularity. Poll and drop async transactions only from IRQ-enabled tasks.
/// Cancellation releases CS immediately. In-flight worker I/O can still finish
/// with CS high. The next transaction drains it before selecting the slave.
pub struct ExclusiveDevice<BUS, CS, D> {
    bus: BUS,
    cs: CS,
    delay: D,
}

impl<B, C: OutputPin, D> ExclusiveDevice<B, C, D> {
    /// Drive CS high before publishing the device.
    pub fn new(bus: B, mut cs: C, delay: D) -> Result<Self, C::Error> {
        cs.set_high()?;
        Ok(Self { bus, cs, delay })
    }

    /// After cancellation flush the returned async bus before changing pins.
    pub fn into_parts(self) -> (B, C, D) {
        (self.bus, self.cs, self.delay)
    }
}

impl<B: spi::ErrorType, C: OutputPin, D> spi::ErrorType for ExclusiveDevice<B, C, D> {
    type Error = DeviceError<B::Error, C::Error>;
}

struct Selected<'a, C: OutputPin>(Option<&'a mut C>);
impl<'a, C: OutputPin> Selected<'a, C> {
    fn start(pin: &'a mut C) -> Result<Self, C::Error> {
        if let Err(e) = pin.set_low() {
            let _ = pin.set_high();
            return Err(e);
        }
        Ok(Self(Some(pin)))
    }
    fn finish<B>(mut self, result: Result<(), B>) -> Result<(), DeviceError<B, C::Error>> {
        let release = self.0.take().unwrap().set_high();
        match (result, release) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(e), Ok(())) => Err(DeviceError::Bus(e)),
            (Ok(()), Err(e)) => Err(DeviceError::Cs(e)),
            (Err(bus), Err(cs)) => Err(DeviceError::BusAndCs(bus, cs)),
        }
    }
}
impl<C: OutputPin> Drop for Selected<'_, C> {
    fn drop(&mut self) {
        if let Some(pin) = self.0.take() {
            let _ = pin.set_high();
        }
    }
}

fn empty(op: &Operation<'_, u8>) -> bool {
    match op {
        Operation::Read(r) | Operation::TransferInPlace(r) => r.is_empty(),
        Operation::Write(w) => w.is_empty(),
        Operation::Transfer(r, w) => r.is_empty() && w.is_empty(),
        Operation::DelayNs(ns) => *ns == 0,
    }
}

impl<B, C, D> embedded_hal::spi::SpiDevice<u8> for ExclusiveDevice<B, C, D>
where
    B: embedded_hal::spi::SpiBus<u8>,
    C: OutputPin,
    D: embedded_hal::delay::DelayNs,
{
    fn transaction(&mut self, ops: &mut [Operation<'_, u8>]) -> Result<(), Self::Error> {
        if ops.iter().all(empty) {
            return self.cs.set_high().map_err(DeviceError::Cs);
        }

        let selected = Selected::start(&mut self.cs).map_err(DeviceError::Cs)?;
        let mut result = Ok(());
        for op in ops {
            if empty(op) {
                continue;
            }
            result = match op {
                Operation::Read(r) => self.bus.read(r),
                Operation::Write(w) => self.bus.write(w),
                Operation::Transfer(r, w) => self.bus.transfer(r, w),
                Operation::TransferInPlace(r) => self.bus.transfer_in_place(r),
                Operation::DelayNs(ns) => match self.bus.flush() {
                    Ok(()) => {
                        self.delay.delay_ns(*ns);
                        Ok(())
                    }
                    Err(e) => Err(e),
                },
            };
            if result.is_err() {
                break;
            }
        }
        selected.finish(result.and(self.bus.flush()))
    }
}

#[cfg(feature = "embassy")]
impl<B, C, D> embedded_hal_async::spi::SpiDevice<u8> for ExclusiveDevice<B, C, D>
where
    B: embedded_hal_async::spi::SpiBus<u8>,
    C: OutputPin,
    D: embedded_hal_async::delay::DelayNs,
{
    async fn transaction(&mut self, ops: &mut [Operation<'_, u8>]) -> Result<(), Self::Error> {
        if ops.iter().all(empty) {
            return self.cs.set_high().map_err(DeviceError::Cs);
        }
        // A cancelled worker may still be clocking out the last chunk.
        self.bus.flush().await.map_err(DeviceError::Bus)?;
        let selected = Selected::start(&mut self.cs).map_err(DeviceError::Cs)?;
        let mut result = Ok(());
        for op in ops {
            if empty(op) {
                continue;
            }
            result = match op {
                Operation::Read(r) => self.bus.read(r).await,
                Operation::Write(w) => self.bus.write(w).await,
                Operation::Transfer(r, w) => self.bus.transfer(r, w).await,
                Operation::TransferInPlace(r) => self.bus.transfer_in_place(r).await,
                Operation::DelayNs(ns) => match self.bus.flush().await {
                    Ok(()) => {
                        self.delay.delay_ns(*ns).await;
                        Ok(())
                    }
                    Err(e) => Err(e),
                },
            };
            if result.is_err() {
                break;
            }
        }
        selected.finish(result.and(self.bus.flush().await))
    }
}
