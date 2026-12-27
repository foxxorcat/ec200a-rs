//! Implement both generations on the same objects. Delegate to 0.7 so EOF,
//! backpressure, wakeups and flush never diverge between trait versions.
use embedded_io_06 as old;
#[cfg(feature = "embassy")]
use embedded_io_async_06 as old_async;

fn kind(error: &impl embedded_io::Error) -> old::ErrorKind {
    use embedded_io::ErrorKind as New;
    use old::ErrorKind as Old;
    match error.kind() {
        New::WriteZero => Old::WriteZero,
        New::TimedOut => Old::TimedOut,
        New::ConnectionRefused => Old::ConnectionRefused,
        New::ConnectionReset => Old::ConnectionReset,
        New::NotConnected => Old::NotConnected,
        New::InvalidInput => Old::InvalidInput,
        New::Unsupported => Old::Unsupported,
        New::OutOfMemory => Old::OutOfMemory,
        _ => Old::Other,
    }
}

// Port3 has both sync and async methods, but only one ErrorType.
macro_rules! error_types {
    ($($ty:ty),+) => {
        $(impl old::ErrorType for $ty {
            type Error = <Self as embedded_io::ErrorType>::Error;
        })+
    };
}
macro_rules! sync_io {
    (read $($r:ty),+; write $($w:ty),+) => {
        $(impl old::Read for $r {
            fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
                embedded_io::Read::read(self, buf)
            }
        })+
        $(impl old::Write for $w {
            fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
                embedded_io::Write::write(self, buf)
            }
            fn flush(&mut self) -> Result<(), Self::Error> { embedded_io::Write::flush(self) }
        })+
    };
}
#[cfg(feature = "embassy")]
macro_rules! async_io {
    (read $($r:ty),+; write $($w:ty),+) => {
        $(impl old_async::Read for $r {
            async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
                embedded_io_async::Read::read(self, buf).await
            }
        })+
        $(impl old_async::Write for $w {
            async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
                embedded_io_async::Write::write(self, buf).await
            }
            async fn flush(&mut self) -> Result<(), Self::Error> { embedded_io_async::Write::flush(self).await }
        })+
    };
}

#[cfg(feature = "periph")]
mod serial {
    use super::*;
    use crate::{
        periph::{Blocking, Error},
        port3::Port3,
        uart::{TimedUart, Uart, UartRx, UartTx},
    };
    impl old::Error for Error {
        fn kind(&self) -> old::ErrorKind {
            kind(self)
        }
    }
    error_types!(
        Port3<'_>,
        TimedUart<'_, '_>,
        Uart<'_, Blocking>,
        UartRx<'_, Blocking>,
        UartTx<'_, Blocking>
    );
    sync_io!(read Port3<'_>, TimedUart<'_, '_>, Uart<'_, Blocking>, UartRx<'_, Blocking>;
             write Port3<'_>, TimedUart<'_, '_>, Uart<'_, Blocking>, UartTx<'_, Blocking>);

    #[cfg(feature = "embassy")]
    use crate::periph::Async;
    #[cfg(feature = "embassy")]
    error_types!(Uart<'_, Async>, UartRx<'_, Async>, UartTx<'_, Async>);
    #[cfg(feature = "embassy")]
    async_io!(read Port3<'_>, Uart<'_, Async>, UartRx<'_, Async>;
              write Port3<'_>, Uart<'_, Async>, UartTx<'_, Async>);
}

#[cfg(feature = "net")]
mod tcp {
    use super::*;
    use crate::net::{Error, sync::TcpStream};
    impl old::Error for Error {
        fn kind(&self) -> old::ErrorKind {
            kind(self)
        }
    }
    error_types!(TcpStream<'_>);
    sync_io!(read TcpStream<'_>; write TcpStream<'_>);

    #[cfg(feature = "embassy")]
    use crate::net::async_io::AsyncTcpStream;
    #[cfg(feature = "embassy")]
    error_types!(AsyncTcpStream<'_>);
    #[cfg(feature = "embassy")]
    async_io!(read AsyncTcpStream<'_>; write AsyncTcpStream<'_>);
}
