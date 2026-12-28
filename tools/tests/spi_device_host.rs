use super::*;
use crate::spi::{DeviceError, ExclusiveDevice};
use embedded_hal::{
    digital,
    spi::{self as eh, Operation::*, SpiDevice},
};
use std::cell::RefCell;

type Events = RefCell<Vec<&'static str>>;
struct Pin<'a>(&'a Events, Option<bool>);
impl digital::ErrorType for Pin<'_> {
    type Error = digital::ErrorKind;
}
impl digital::OutputPin for Pin<'_> {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        self.drive(false)
    }
    fn set_high(&mut self) -> Result<(), Self::Error> {
        self.drive(true)
    }
}
impl Pin<'_> {
    fn drive(&self, high: bool) -> Result<(), digital::ErrorKind> {
        self.0.borrow_mut().push(if high { "high" } else { "low" });
        if self.1 == Some(high) && self.0.borrow().len() > 1 {
            Err(digital::ErrorKind::Other)
        } else {
            Ok(())
        }
    }
}
struct Bus<'a>(&'a Events, bool);
impl eh::ErrorType for Bus<'_> {
    type Error = eh::ErrorKind;
}
impl eh::SpiBus for Bus<'_> {
    fn write(&mut self, w: &[u8]) -> Result<(), Self::Error> {
        assert!(!w.is_empty());
        self.0.borrow_mut().push("write");
        if self.1 {
            Err(eh::ErrorKind::Overrun)
        } else {
            Ok(())
        }
    }
    fn read(&mut self, r: &mut [u8]) -> Result<(), Self::Error> {
        assert!(!r.is_empty());
        self.0.borrow_mut().push("read");
        r.fill(55);
        Ok(())
    }
    fn transfer(&mut self, r: &mut [u8], w: &[u8]) -> Result<(), Self::Error> {
        assert!(!r.is_empty() || !w.is_empty());
        self.0.borrow_mut().push("transfer");
        Ok(())
    }
    fn transfer_in_place(&mut self, r: &mut [u8]) -> Result<(), Self::Error> {
        assert!(!r.is_empty());
        self.0.borrow_mut().push("inplace");
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.0.borrow_mut().push("flush");
        Ok(())
    }
}
struct Pause<'a>(&'a Events);
impl embedded_hal::delay::DelayNs for Pause<'_> {
    fn delay_ns(&mut self, ns: u32) {
        assert_eq!(ns, 5);
        self.0.borrow_mut().push("delay");
    }
}
#[test]
fn whole_transaction_and_empty_ops() {
    let log = Events::default();
    let mut dev = ExclusiveDevice::new(Bus(&log, false), Pin(&log, None), Pause(&log)).unwrap();
    let mut r = [0];
    dev.transaction(&mut [
        Write(&[1]),
        DelayNs(5),
        Read(&mut r),
        Transfer(&mut [], &[2]),
        TransferInPlace(&mut [7]),
    ])
    .unwrap();
    assert_eq!(r, [55]);
    assert_eq!(
        *log.borrow(),
        [
            "high", "low", "write", "flush", "delay", "read", "transfer", "inplace", "flush",
            "high"
        ]
    );
    log.borrow_mut().clear();
    dev.transaction(&mut []).unwrap();
    dev.transaction(&mut [
        Read(&mut []),
        Write(&[]),
        Transfer(&mut [], &[]),
        TransferInPlace(&mut []),
        DelayNs(0),
    ])
    .unwrap();
    assert_eq!(*log.borrow(), ["high", "high"]);
}
#[test]
fn release_on_bus_or_pin_failure() {
    use digital::ErrorKind::Other;
    use eh::ErrorKind::Overrun;
    for (bus, cs, error) in [
        (true, None, DeviceError::Bus(Overrun)),
        (false, Some(false), DeviceError::Cs(Other)),
        (false, Some(true), DeviceError::Cs(Other)),
        (true, Some(true), DeviceError::BusAndCs(Overrun, Other)),
    ] {
        let log = Events::default();
        let mut dev = ExclusiveDevice::new(Bus(&log, bus), Pin(&log, cs), Pause(&log)).unwrap();
        assert_eq!(
            dev.transaction(&mut [Write(&[1]), Read(&mut [0])]),
            Err(error)
        );
        assert_eq!(log.borrow().last(), Some(&"high"));
        assert_eq!(log.borrow().contains(&"read"), !bus && cs == Some(true));
    }
}
#[test]
fn cancelled_worker_drains_before_reselection() {
    use embedded_hal_async::spi::SpiDevice;
    use peripherals::*;
    let bus = crate::spi::Spi::new_async(
        Peri::new(Spi0),
        Peri::new(Gpio10),
        Peri::new(Gpio12),
        Peri::new(Gpio13),
        Peri::new(Gpio11),
        0,
        0,
    )
    .unwrap();
    let log = Events::default();
    let mut dev = ExclusiveDevice::new(bus, Pin(&log, None), delay::Delay).unwrap();
    let mut cx = Context::from_waker(Waker::noop());
    ffi::HOLD_SPI.store(true, SeqCst);
    {
        let mut tx = pin!(dev.write(&[7]));
        assert!(tx.as_mut().poll(&mut cx).is_pending());
        ffi::SPI_GATE.wait();
        assert_eq!(log.borrow().last(), Some(&"low"));
    }
    let mut tx = pin!(dev.write(&[8]));
    let waiting = tx.as_mut().poll(&mut cx);
    ffi::SPI_GATE.wait();
    assert!(waiting.is_pending());
    assert_eq!(*log.borrow(), ["high", "low", "high"]);
    run(tx).unwrap();
    assert_eq!(*log.borrow(), ["high", "low", "high", "low", "high"]);
}
