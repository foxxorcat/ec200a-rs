//! Compile with the actual bare-metal library via tools/test_hal.py.
#![no_std]
use ec200a_hal::{
    delay::Delay,
    embedded_hal as hal, embedded_hal_async as ah, embedded_io as io, embedded_io_async as aio,
    fs::{File, Fs, SeekOrigin},
    gpio::{ExtiInput, Flex, Input, Output},
    i2c::I2c0,
    net::{async_io::*, sync::*},
    periph::{Async, Blocking},
    peripherals::Peripherals,
    port3::Port3,
    spi::Spi,
    uart::{Uart, UartRx, UartTx},
};

pub fn contracts() {
    fn input<P: hal::digital::InputPin>() {}
    fn output<P: hal::digital::StatefulOutputPin>() {}
    fn interrupt<P: hal::digital::InputPin + ah::digital::Wait>() {}
    fn bus<S: hal::spi::SpiBus<u8>, I: hal::i2c::I2c, D: hal::delay::DelayNs>() {}
    fn async_bus<S: ah::spi::SpiBus<u8>, I: ah::i2c::I2c>() {}
    fn serial<R: io::Read, W: io::Write<Error = R::Error>>() {}
    fn async_serial<R: aio::Read, W: aio::Write<Error = R::Error>>() {}
    input::<Input>();
    input::<Flex>();
    interrupt::<ExtiInput>();
    output::<Output>();
    output::<Flex>();
    bus::<Spi<Blocking>, I2c0<Blocking>, Delay>();
    async_bus::<Spi<Async>, I2c0<Async>>();
    serial::<Uart<Blocking>, Uart<Blocking>>();
    serial::<UartRx<Blocking>, UartTx<Blocking>>();
    serial::<Port3, Port3>();
    serial::<TcpStream, TcpStream>();
    async_serial::<Uart<Async>, Uart<Async>>();
    async_serial::<UartRx<Async>, UartTx<Async>>();
    async_serial::<Port3, Port3>();
    async_serial::<AsyncTcpStream, AsyncTcpStream>();
}

// The same code must compile with the child released first. Each negative
// case enables exactly one premature release / competing borrow.
pub async fn asynchronous(mut listener: AsyncTcpListener) {
    let (child, _) = listener.accept().await.unwrap();
    #[cfg(drop_async_listener)]
    drop(listener);
    drop(child);
    #[cfg(not(drop_async_listener))]
    drop(listener);
}
pub fn synchronous(mut listener: TcpListener) {
    let (child, _) = listener.accept().unwrap();
    #[cfg(drop_sync_listener)]
    drop(listener);
    drop(child);
    #[cfg(not(drop_sync_listener))]
    drop(listener);
}
pub fn port(mut port: Port3<'_>) {
    let mut buf = [0];
    let pending = port.read_async(&mut buf);
    #[cfg(release_port3)]
    port.release();
    drop(pending);
}
pub fn uart(mut rx: UartRx<'_, Async>) {
    let mut buf = [0];
    let pending = rx.read(&mut buf);
    #[cfg(reuse_uart_rx)]
    drop(rx.read(&mut [0]));
    drop(pending);
}

pub fn filesystem(mut fs: Fs<'_>, file: &mut File) {
    file.seek_from(0, SeekOrigin::Start).unwrap();
    let mut store = fs.nv("config").unwrap();
    #[cfg(reuse_fs)]
    drop(fs.nv("other"));
    let _ = store.save(&[42]);
}

pub fn pins(mut p: Peripherals) {
    let out = Output::new(p.gpio28.reborrow()).unwrap();
    #[cfg(reuse_pin)]
    drop(Input::new(p.gpio28.reborrow()));
    drop(out);
    drop(Input::new(p.gpio28.reborrow()));
}

// A software stream is usable by all three APIs, never by a crypto-only driver.
pub fn random(rng: &mut ec200a_hal::rng::Rng) {
    use ec200a_hal::{rand_core as r10, rand_core_06 as r06, rand_core_09 as r09};
    fn driver<R: r06::RngCore + r09::RngCore + r10::Rng>(_: &mut R) {}
    driver(rng);
    #[cfg(crypto06)]
    {
        fn secure<R: r06::CryptoRng>(_: &mut R) {}
        secure(rng);
    }
    #[cfg(crypto09)]
    {
        fn secure<R: r09::CryptoRng>(_: &mut R) {}
        secure(rng);
    }
    #[cfg(crypto10)]
    {
        fn secure<R: r10::CryptoRng>(_: &mut R) {}
        secure(rng);
    }
}
