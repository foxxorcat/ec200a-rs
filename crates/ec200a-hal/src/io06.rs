//! Implement both generations on the same objects. Delegate to 0.7 so EOF,
//! backpressure, wakeups and flush never diverge between trait versions.
pub(crate) use embedded_io_06 as old;
#[cfg(feature = "embassy")]
pub(crate) use embedded_io_async_06 as old_async;

pub(crate) fn kind(error: &impl embedded_io::Error) -> old::ErrorKind {
    pub(crate) use embedded_io::ErrorKind as New;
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

#[cfg(feature = "embassy")]
pub(crate) use async_io;
pub(crate) use {error_types, sync_io};
