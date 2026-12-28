//! Common task and driver types for `use ec200a_hal::prelude::*;`.
//! Synchronous traits use their current names. Async traits live in the
//! re-exported modules to avoid ambiguous methods on dual-mode drivers.
#[cfg(feature = "periph")]
pub use crate::{
    delay::Delay,
    gpio::{ExtiInput, Flex, Input, Output, Pull},
    i2c::I2c0,
    periph::{Async, Blocking},
    peripherals::{Peri, Peripherals},
    port3::Port3,
    spi::Spi,
    uart::Uart,
};
pub use crate::{
    os::{Mutex, Queue, Semaphore, SpawnError, Task, block_on, spawn_task, systicks},
    port3,
};
#[cfg(feature = "periph")]
pub use embedded_hal::{
    delay::DelayNs,
    digital::{InputPin, OutputPin, StatefulOutputPin},
    i2c::I2c,
    spi::SpiBus,
};
#[cfg(all(feature = "periph", feature = "embassy"))]
pub use embedded_hal_async;
#[cfg(any(feature = "periph", feature = "net"))]
pub use embedded_io::{Read, Write};
#[cfg(feature = "embassy")]
pub use embedded_io_async;
