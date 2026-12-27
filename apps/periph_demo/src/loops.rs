//! Explicit EVB loopbacks. Use the module-side 1.8 V points through 1 kΩ.
use super::{ExtiInput, Line, Output, Peripherals, Pull, Spi, Uart, put_err, put_line};
use core::{future::poll_fn, pin::pin, task::Poll};
use ec200a_hal::{
    embedded_hal::{digital::StatefulOutputPin, spi::SpiBus},
    embedded_io as io, embedded_io_06 as old, embedded_io_async as aio,
    embedded_io_async_06 as old_async,
    gpio::Trigger,
    periph::Error,
    pwm::{Clock, Config, Pwm0},
    rtc::Instant,
};
use embassy_time::{Duration, Timer, with_timeout};
use embedded_hal_async::spi::SpiBus as AsyncSpiBus;

pub(super) enum Failure {
    Driver(Error),
    Check(&'static [u8]),
}
impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Self::Driver(e)
    }
}

type Test = Result<(), Failure>;
fn check(ok: bool, stage: &'static [u8]) -> Test {
    if ok {
        Ok(())
    } else {
        Err(Failure::Check(stage))
    }
}

pub(super) fn report(tag: &[u8], result: Test) {
    match result {
        Ok(()) => put_line(tag, b"PASS"),
        Err(Failure::Driver(e)) => put_err(tag, e.code()),
        Err(Failure::Check(why)) => Line::new().s(tag).s(b" FAIL ").s(why).s(b"\r\n").send(),
    }
}

pub(super) async fn gpio(p: &mut Peripherals) -> Test {
    let mut out = Output::new_with(p.gpio28.reborrow(), false)?;
    let mut ext = ExtiInput::new(p.gpio29.reborrow(), Pull::Down)?;
    for high in [true, false] {
        out.set_level(high)?;
        Timer::after_millis(10).await;
        check(ext.is_high()? == high, b"drive/read pin 1 -> 2")?;
    }
    let start = ext.count();
    if let Ok(result) = with_timeout(Duration::from_millis(40), ext.wait_for_rising_edge()).await {
        result?;
        return Err(Failure::Check(b"edge on steady low"));
    }
    // Dropping the timed-out wait must unregister the callback.
    out.toggle()?;
    Timer::after_millis(20).await;
    check(
        ext.is_high()? && ext.count() == start,
        b"cancelled EXTI still armed",
    )?;
    out.set_low()?;
    Timer::after_millis(10).await;
    for high in [true, false] {
        let before = ext.count();
        {
            let wait = if high {
                ext.wait_for_rising_edge()
            } else {
                ext.wait_for_falling_edge()
            };
            let mut wait = pin!(wait);
            // Register the waker before driving the pad. Fail on a stale edge.
            if let Poll::Ready(result) = poll_fn(|cx| Poll::Ready(wait.as_mut().poll(cx))).await {
                result?;
                return Err(Failure::Check(b"edge before toggle"));
            }
            out.toggle()?;
            with_timeout(Duration::from_millis(300), wait)
                .await
                .map_err(|_| Error::TIMED_OUT)??;
        }
        check(
            ext.count().wrapping_sub(before) == 1 && ext.is_high()? == high,
            b"toggle/edge",
        )?;
    }
    let _ = ext.release();
    let _ = out.release();
    put_line(b"GPIO", b"levels cancel rearm rising falling released");
    Ok(())
}

async fn static_level(ext: &mut ExtiInput<'_>, high: bool) -> Test {
    Timer::after_millis(10).await;
    check(
        ext.is_high()? == high
            && ext.count_edges_for(Trigger::Both, 80).await? == 0
            && ext.is_high()? == high,
        if high { b"100%" } else { b"0%" },
    )
}

#[derive(Default)]
struct Levels {
    high: u32,
    low: u32,
    transitions: u32,
    max_gap: u32,
    ticks: u32,
}

// EXTI remains disarmed here. Measure the input independently of the HISR.
async fn sample_levels(ext: &ExtiInput<'_>) -> Result<Levels, Error> {
    let end = embassy_time::Instant::now() + Duration::from_secs(1);
    let start = Instant::now();
    let mut last = start;
    let mut previous = None;
    let mut levels = Levels::default();
    while embassy_time::Instant::now() < end {
        let high = ext.is_high()?;
        let now = Instant::now();
        levels.max_gap = levels.max_gap.max(now.ticks_since(last));
        last = now;
        levels.high += u32::from(high);
        levels.low += u32::from(!high);
        levels.transitions += u32::from(previous.is_some_and(|v| v != high));
        previous = Some(high);
        Timer::after_millis(5).await;
    }
    levels.ticks = Instant::now().ticks_since(start);
    Ok(levels)
}

pub(super) async fn pwm(p: &mut Peripherals) -> Test {
    let config = |high| Config::new(Clock::Slow, 4, 512, high);
    let mut ext = ExtiInput::new(p.gpio29.reborrow(), Pull::Down)?;
    let mut pwm = Pwm0::new(p.gpio28.reborrow(), config(0)?)?;
    let measured = async {
        static_level(&mut ext, false).await?;
        pwm.configure(config(512)?)?;
        static_level(&mut ext, true).await?;
        pwm.configure(config(256)?)?;
        let levels = sample_levels(&ext).await?;
        let start = Instant::now();
        let stats = ext.count_edges_with_stats(Trigger::Both, 1000).await?;
        Ok::<_, Failure>((levels, stats, Instant::now().ticks_since(start)))
    }
    .await;
    pwm.stop()?;
    let _ = ext.release();
    let (levels, stats, ticks) = measured?;
    Line::new()
        .s(b"PWM0 low high 16Hz poll samples=")
        .u(levels.high + levels.low)
        .s(b" high=")
        .u(levels.high)
        .s(b" low=")
        .u(levels.low)
        .s(b" transitions=")
        .u(levels.transitions)
        .s(b" max_gap_ticks=")
        .u(levels.max_gap)
        .s(b" rtc_ticks=")
        .u(levels.ticks)
        .s(b"\r\nPWM0 exti edges=")
        .u(stats.edges)
        .s(b" rearms=")
        .u(stats.rearms)
        .s(b" rtc_ticks=")
        .u(ticks)
        .s(b" stopped\r\n")
        .send();
    check(
        (28..=36).contains(&levels.transitions),
        b"expected 28..36 polled transitions in 1s",
    )?;
    check(
        (28..=36).contains(&stats.edges),
        b"expected 28..36 edges in 1s",
    )?;
    check(
        stats.edges.wrapping_sub(stats.rearms) <= 1,
        b"unexpected EXTI rearm count",
    )
}

fn rx_error(e: io::ReadExactError<Error>) -> Failure {
    match e {
        io::ReadExactError::Other(e) => Failure::Driver(e),
        io::ReadExactError::UnexpectedEof => Failure::Check(b"early EOF"),
    }
}
fn old_rx_error(e: old::ReadExactError<Error>) -> Failure {
    match e {
        old::ReadExactError::Other(e) => Failure::Driver(e),
        old::ReadExactError::UnexpectedEof => Failure::Check(b"early EOF"),
    }
}

fn blocking_uart(p: &mut Peripherals) -> Result<Uart<'_, ec200a_hal::periph::Blocking>, Error> {
    Uart::new_blocking(
        p.uart1.reborrow(),
        p.gpio44.reborrow(),
        p.gpio45.reborrow(),
        115200,
    )
}

pub(super) async fn uart(p: &mut Peripherals) -> Test {
    let mut buf = [0; 8];
    {
        let mut uart = blocking_uart(p)?;
        let mut bus = uart.with_timeout_ms(400);
        io::Write::write_all(&mut bus, b"sync-0.7")?;
        io::Read::read_exact(&mut bus, &mut buf).map_err(rx_error)?;
        check(&buf == b"sync-0.7", b"sync 0.7")?;
        let mut bus = uart.with_timeout_ms(400);
        old::Write::write_all(&mut bus, b"sync-0.6")?;
        old::Read::read_exact(&mut bus, &mut buf).map_err(old_rx_error)?;
        check(&buf == b"sync-0.6", b"sync 0.6")?;
    }
    put_line(b"UART1", b"sync 0.7/0.6 OK");
    let exchange = async {
        let uart = Uart::new_async(
            p.uart1.reborrow(),
            p.gpio44.reborrow(),
            p.gpio45.reborrow(),
            115200,
        )?;
        let (mut tx, mut rx) = uart.split();
        aio::Write::write_all(&mut tx, b"asyn-0.7").await?;
        aio::Read::read_exact(&mut rx, &mut buf)
            .await
            .map_err(rx_error)?;
        check(&buf == b"asyn-0.7", b"async 0.7")?;
        old_async::Write::write_all(&mut tx, b"asyn-0.6").await?;
        drop(tx);
        old_async::Read::read_exact(&mut rx, &mut buf)
            .await
            .map_err(old_rx_error)?;
        check(&buf == b"asyn-0.6", b"async 0.6 after TX drop")
    };
    with_timeout(Duration::from_millis(800), exchange)
        .await
        .map_err(|_| Error::TIMED_OUT)??;
    drop(blocking_uart(p)?);
    put_line(b"UART1", b"async 0.7/0.6 RX after TX drop, reopened");
    Ok(())
}

const TX: [u8; 8] = [0xa5, 0x5a, 0xff, 0x00, 0x42, 0x81, 0x18, 0x77];
// For unequal transfers only the common full-duplex prefix has defined data.
const LENGTHS: [(usize, usize); 3] = [(8, 8), (3, 8), (8, 3)];

fn spi_blocking(p: &mut Peripherals) -> Test {
    let mut spi = Spi::new_blocking(
        p.spi0.reborrow(),
        p.gpio10.reborrow(),
        p.gpio12.reborrow(),
        p.gpio13.reborrow(),
        p.gpio11.reborrow(),
        0,
        0,
    )?;
    for (r, w) in LENGTHS {
        let mut rx = [0; 8];
        spi.transfer(&mut rx[..r], &TX[..w])?;
        check(rx[..r.min(w)] == TX[..r.min(w)], b"sync transfer")?;
    }
    let mut words = TX;
    spi.transfer_in_place(&mut words)?;
    spi.flush()?;
    check(words == TX, b"sync in place")
}

type AsyncBus<'a> = Spi<'a, ec200a_hal::periph::Async>;

async fn cancel_transfer(spi: &mut AsyncBus<'_>) -> Test {
    let mut rx = [0xcc; 8];
    // Give the worker a real transfer, but deliberately withhold the second
    // poll until the timeout drops it. Never claim cancellation on Ready.
    let result = with_timeout(Duration::from_millis(5), async {
        let mut transfer = pin!(spi.transfer(&mut rx, &TX));
        let mut first = true;
        poll_fn(|cx| {
            if core::mem::take(&mut first) {
                transfer.as_mut().poll(cx)
            } else {
                Poll::Pending
            }
        })
        .await
    })
    .await;
    spi.flush().await?;
    if let Ok(done) = result {
        done?;
        return Err(Failure::Check(b"transfer ready before cancellation"));
    }
    check(rx == [0xcc; 8], b"cancelled RX changed")?;
    spi.transfer(&mut rx, &TX).await?;
    check(rx == TX, b"reuse after flush")
}

pub(super) async fn spi(p: &mut Peripherals) -> Test {
    spi_blocking(p)?;
    put_line(b"SPI0", b"sync duplex unequal in-place OK");
    let mut spi = Spi::new_async(
        p.spi0.reborrow(),
        p.gpio10.reborrow(),
        p.gpio12.reborrow(),
        p.gpio13.reborrow(),
        p.gpio11.reborrow(),
        0,
        0,
    )?;
    let exchange = async {
        for (r, w) in LENGTHS {
            let mut rx = [0; 8];
            spi.transfer(&mut rx[..r], &TX[..w]).await?;
            check(rx[..r.min(w)] == TX[..r.min(w)], b"async transfer")?;
        }
        let mut words = TX;
        spi.transfer_in_place(&mut words).await?;
        check(words == TX, b"async in place")?;
        cancel_transfer(&mut spi).await
    };
    let result = with_timeout(Duration::from_millis(1000), exchange).await;
    if result.is_err() {
        put_line(b"SPI0", b"TIMEOUT, draining worker");
    }
    // Even if the outer deadline interrupted the first flush, don't return
    // the pins to the command shell while the OSLO worker is still running.
    spi.flush().await?;
    result.map_err(|_| Error::TIMED_OUT)??;
    put_line(
        b"SPI0",
        b"async duplex unequal in-place cancel flush reuse OK",
    );
    Ok(())
}
