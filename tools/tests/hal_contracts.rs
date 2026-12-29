//! Compile with the actual bare-metal library via tools/tests/test_hal.py.
#![no_std]
#![forbid(unsafe_code)]
use ec200a_hal::{
    delay::Delay,
    embedded_hal as hal,
    embedded_hal_02::{blocking as old, digital::v2 as d02},
    embedded_hal_async as ah, embedded_io as io, embedded_io_06 as io06, embedded_io_async as aio,
    embedded_io_async_06 as aio06,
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

#[cfg(sync_entry)]
#[ec200a_rt::entry]
fn main() -> ! {
    loop {
        let _ = ec200a_hal::os::Task::sleep_ms(1000);
    }
}

#[cfg(async_entry)]
#[embassy_executor::main(entry = "ec200a_rt::entry", executor = "ec200a_rt::embassy::Executor")]
async fn main(spawner: embassy_executor::Spawner) {
    let spawner: ec200a_rt::embassy::Spawner = spawner;
    spawner.spawn(worker().unwrap());
}

#[cfg(async_entry)]
#[ec200a_rt::embassy::task]
async fn worker() {}

pub fn thread_contract(period: u32) -> Result<ec200a_hal::os::Task, ec200a_hal::os::SpawnError> {
    use ec200a_hal::prelude::*;
    spawn_task!(
        name = "worker",
        priority = 101,
        stack = 4096,
        context = period,
        |ms: u32| {
            let _ = Task::sleep_ms(ms);
        }
    )
}

pub fn prelude_contract() {
    use ec200a_hal::prelude::*;
    fn driver<S: SpiBus<u8>, I: I2c, P: StatefulOutputPin, D: DelayNs, R: Read + Write>() {}
    driver::<Spi<Blocking>, I2c0<Blocking>, Output, Delay, Port3>();
    let _ = Peripherals::take;
    let _ = Task::sleep_ms;
}

pub fn contracts() {
    fn input<P: hal::digital::InputPin + d02::InputPin>() {}
    fn output<
        P: hal::digital::StatefulOutputPin + d02::StatefulOutputPin + d02::ToggleableOutputPin,
    >() {
    }
    fn interrupt<P: hal::digital::InputPin + ah::digital::Wait>() {}
    fn bus<S, I, D>()
    where
        S: hal::spi::SpiBus<u8> + old::spi::Transfer<u8> + old::spi::Write<u8>,
        I: hal::i2c::I2c + old::i2c::Read + old::i2c::Write + old::i2c::WriteRead,
        D: hal::delay::DelayNs
            + old::delay::DelayMs<u8>
            + old::delay::DelayMs<u16>
            + old::delay::DelayMs<u32>
            + old::delay::DelayUs<u8>
            + old::delay::DelayUs<u16>
            + old::delay::DelayUs<u32>,
    {
    }
    fn async_bus<S: ah::spi::SpiBus<u8>, I: ah::i2c::I2c>() {}
    fn serial<R, W>()
    where
        R: io::Read + io06::Read<Error = <R as io::ErrorType>::Error>,
        W: io::Write<Error = <R as io::ErrorType>::Error>
            + io06::Write<Error = <R as io::ErrorType>::Error>,
    {
    }
    fn async_serial<R, W>()
    where
        R: aio::Read + aio06::Read<Error = <R as io::ErrorType>::Error>,
        W: aio::Write<Error = <R as io::ErrorType>::Error>
            + aio06::Write<Error = <R as io::ErrorType>::Error>,
    {
    }
    input::<Input>();
    input::<Flex>();
    input::<ExtiInput>();
    interrupt::<ExtiInput>();
    output::<Output>();
    output::<Flex>();
    bus::<Spi<Blocking>, I2c0<Blocking>, Delay>();
    async_bus::<Spi<Async>, I2c0<Async>>();
    fn device<B: hal::spi::SpiDevice<u8>, A: ah::spi::SpiDevice<u8>>() {}
    use ec200a_hal::spi::ExclusiveDevice;
    device::<
        ExclusiveDevice<Spi<Blocking>, Output, Delay>,
        ExclusiveDevice<Spi<Async>, Output, Delay>,
    >();
    serial::<Uart<Blocking>, Uart<Blocking>>();
    serial::<ec200a_hal::uart::TimedUart, ec200a_hal::uart::TimedUart>();
    serial::<UartRx<Blocking>, UartTx<Blocking>>();
    serial::<Port3, Port3>();
    serial::<TcpStream, TcpStream>();
    async_serial::<Uart<Async>, Uart<Async>>();
    async_serial::<UartRx<Async>, UartTx<Async>>();
    async_serial::<Port3, Port3>();
    async_serial::<AsyncTcpStream, AsyncTcpStream>();
    #[cfg(spi_full_duplex)]
    {
        fn duplex<S: ec200a_hal::embedded_hal_02::spi::FullDuplex<u8>>() {}
        duplex::<Spi<Blocking>>();
    }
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
    #[cfg(fat_as_fdi)]
    let _ = fs.space_info();
    file.seek_from(0, SeekOrigin::Start).unwrap();
    let mut store = fs.nv("config").unwrap();
    #[cfg(reuse_fs)]
    drop(fs.nv("other"));
    let _ = store.save(&[42]);
    #[cfg(oversized_nv)]
    let _ = fs.nv_v2::<1025>("config");
    let _ = fs.nv_v2::<512>("config");
    let _ = fs.nv_v2::<1024>("config");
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

pub fn onchip(mut p: Peripherals, wdt: ec200a_hal::wdt::Wdt<'_>) {
    use ec200a_hal::{adc, pm, pwm, rtc, wdt::Progress};
    let pm = pm::Pm::new(p.pm);
    let _: Result<pm::PmSnapshot, pm::SnapshotError> = pm.snapshot();
    let _: Result<bool, pm::SnapshotError> = pm.power_key_pressed();
    #[cfg(power_key_callback)]
    pm.register_power_key_irq(|| {});
    let vote: pm::SleepLockGuard = pm.sleep_lock(1).unwrap();
    vote.release().unwrap();
    let cfg = pwm::Config::new(pwm::Clock::Fast, 16, 800, 400).unwrap();
    let a = pwm::Pwm0::new(p.gpio28.reborrow(), cfg).unwrap();
    let b = pwm::Pwm1::new(p.gpio30.reborrow(), cfg).unwrap();
    #[cfg(reuse_pwm)]
    drop(Output::new(p.gpio28.reborrow()));
    #[cfg(wrong_pwm_pin)]
    drop(pwm::Pwm1::new(p.gpio46.reborrow(), cfg));
    drop((a, b));
    drop(Output::new(p.gpio28.reborrow()));
    let mut adc = adc::Adc::new(p.adc).unwrap();
    let _ = adc.read_timed(adc::Channel::Adc0);
    #[cfg(raw_adc)]
    let _ = adc.read_mv(2);
    let mut rtc = rtc::Rtc::new(p.rtc);
    let _ = rtc.read();
    #[cfg(rtc_alarm)]
    let _ = rtc.set_alarm();
    let progress = Progress::new();
    let mut heart = progress.register().unwrap();
    let mut supervisor = wdt.supervise(&progress);
    #[cfg(reuse_feeder)]
    drop(wdt);
    heart.beat();
    let _ = supervisor.finish_window();
    supervisor.stop().unwrap();
}

pub async fn datagrams(
    modem: &ec200a_hal::net::cellular::Modem,
    udp: &mut UdpSocket,
    asynchronous: &mut AsyncUdpSocket,
    peer: core::net::SocketAddrV4,
    buf: &mut [u8],
) -> Result<(), ec200a_hal::net::Error> {
    use ec200a_hal::net::{Error, cellular::APN_CAPACITY};
    let _: usize = modem.read_default_apn(&mut [0; APN_CAPACITY])?;
    let _: usize = udp.send_to(buf, peer)?;
    let (_, source) = udp.recv_from(buf)?;
    let _: usize = asynchronous.send_to(buf, source).await?;
    match asynchronous.recv_from(buf).await {
        Err(Error::DatagramTooLarge(_)) | Ok(_) => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn runtime_health() -> Result<(), ec200a_hal::os_diag::Error> {
    use ec200a_hal::{os_diag, pm};
    let boot: Result<pm::BootReason, pm::SnapshotError> = pm::boot_reason();
    if let Ok(pm::BootReason::Unknown(raw)) = boot {
        let _: u32 = raw;
    }
    #[cfg(unchecked_boot)]
    let _: pm::BootReason = pm::boot_reason();
    let task: os_diag::TaskInfo = os_diag::current_task_info()?;
    let _: [u32; 7] = [
        task.priority,
        task.state,
        task.run_count,
        task.entry,
        task.stack_size,
        task.current_used,
        task.created_count,
    ];
    #[cfg(foreign_tasks)]
    let _ = os_diag::list_tasks_into;
    let stack: os_diag::StackStats = os_diag::current_task_stack_stats()?;
    let _: bool = stack.measured();
    let _: (u32, u32) = (stack.stack_size, stack.current_used);
    let _: (Option<u32>, Option<u32>) = (stack.peak_used, stack.free_bytes);
    #[cfg(assume_peak)]
    let _: u32 = stack.peak_used;
    let heap: os_diag::HeapStats = os_diag::heap_stats()?;
    let _: [u32; 5] = [
        heap.total_bytes,
        heap.used_bytes,
        heap.free_bytes,
        heap.peak_used,
        heap.min_free_bytes,
    ];
    Ok(())
}

pub fn diagnostics(
    cells: &ec200a_hal::net::cellular::CellInfo,
) -> Result<(), ec200a_hal::sys::Error> {
    use ec200a_hal::{net::cellular::LteCell, sys};
    let _: sys::PowerOnReason = sys::power_on_reason();
    let _: sys::PowerDownReason = sys::power_down_reason();
    let _: u32 = sys::heap_free();
    for get in [sys::firmware_version, sys::model, sys::serial_number] {
        let _: &[u8] = get()?.as_bytes();
    }
    #[cfg(hw_version)]
    let _ = sys::hardware_version(); // #140 is a success-only stub.
    #[cfg(log_sn)]
    let _ = &sys::serial_number()? as &dyn core::fmt::Debug;
    let _: Option<&LteCell> = cells.serving_cells_lte().next();
    let _: Option<&LteCell> = cells.neighbors_lte().next();
    Ok(())
}

pub fn power_control() {
    use ec200a_hal::sys;
    let _: fn(sys::ShutdownReady) -> ! = sys::power_down;
    let _: fn(sys::ShutdownReady) -> ! = sys::reboot;
}

pub fn recovery(modem: &ec200a_hal::net::cellular::Modem) {
    use ec200a_hal::net::cellular::{RadioMode, RecoveryPolicy};
    let _ = modem.radio_state();
    let _ = modem.set_cfun(RadioMode::Full);
    let _ = modem.stop_data_call_confirmed(0, 1000);
    let _ = modem.recover_ipv4(
        "example",
        RecoveryPolicy {
            attempts: 2,
            stop_timeout_ms: 500,
            initial_backoff_ms: 50,
            max_backoff_ms: 100,
        },
    );
}

pub fn ethernet_contract(
    ip: ec200a_hal::net::eth::StaticIpv4,
) -> Result<(), ec200a_hal::net::eth::Error> {
    use ec200a_hal::net::eth::{self, EthNetif};
    let _ = eth::snapshot()?;
    let mut eth = EthNetif::take()?;
    let _ = eth.boot_config()?;
    let _: bool = eth.set_boot_enabled(true)?;
    let _: u32 = eth.probe()?.id;
    let _: u16 = eth.read_interrupt_status()?;
    eth.register([2, 0, 0, 0, 0, 1], ip)?;
    eth.set_static(ip)?;
    eth.set_up(true)?;
    let _: bool = eth.status()?.link;
    let dns = eth.ip_config()?.dns;
    eth.set_dns(dns)?;
    let current = eth.dhcp()?;
    eth.set_default(current.address.ip)?;
    eth.set_up(false)
}

pub fn flow_control(mut p: Peripherals) -> Result<(), ec200a_hal::periph::Error> {
    #[cfg(pinless_flow)]
    let _ = Uart::new_with_flow(
        p.uart2.reborrow(),
        p.gpio14.reborrow(),
        p.gpio8.reborrow(),
        115200,
        true,
    );
    #[cfg(wrong_cts)]
    let cts = p.gpio2.reborrow();
    #[cfg(not(wrong_cts))]
    let cts = p.gpio19.reborrow();
    let uart = Uart::new_with_rts_cts(
        p.uart2.reborrow(),
        p.gpio14.reborrow(),
        p.gpio8.reborrow(),
        p.gpio18.reborrow(),
        cts,
        115200,
    )?;
    let (tx, rx) = uart.split();
    drop(tx);
    #[cfg(reuse_rts)]
    drop(Input::new(p.gpio18.reborrow()));
    drop(rx);
    let uart = Uart::new_async_with_rts_cts(
        p.uart2.reborrow(),
        p.gpio14.reborrow(),
        p.gpio8.reborrow(),
        p.gpio18.reborrow(),
        p.gpio19.reborrow(),
        115200,
    )?;
    let (tx, rx) = uart.split();
    drop(rx);
    #[cfg(reuse_cts)]
    drop(Output::new(p.gpio19.reborrow()));
    drop(tx);
    Ok(())
}

pub fn shared_pcm_pads(mut p: Peripherals) -> Result<(), ec200a_hal::periph::Error> {
    use ec200a_hal::peripherals::PcmPins;
    let pcm = PcmPins::reserve(
        p.gpio3.reborrow(),
        p.gpio4.reborrow(),
        p.gpio2.reborrow(),
        p.gpio1.reborrow(),
    );
    #[cfg(not(reuse_pcm_spi))]
    drop(pcm);
    let spi = Spi::new_blocking(
        p.spi1.reborrow(),
        p.gpio1.reborrow(),
        p.gpio4.reborrow(),
        p.gpio3.reborrow(),
        p.gpio2.reborrow(),
        0,
        0,
    )?;
    #[cfg(reuse_spi_pcm)]
    let _pcm = PcmPins::reserve(
        p.gpio3.reborrow(),
        p.gpio4.reborrow(),
        p.gpio2.reborrow(),
        p.gpio1.reborrow(),
    );
    let _ = spi.port();
    Ok(())
}

pub async fn audio_contract(
    p: Peripherals,
    block: &mut [u8],
) -> Result<u32, ec200a_hal::audio::Error> {
    use ec200a_hal::{
        audio::{self, Audio, Rate},
        peripherals::PcmPins,
    };
    let _ = (audio::volume()?, audio::route()?);
    {
        let mut device = Audio::internal()?;
        let mut output = device.playback_blocking(Rate::Hz16000)?;
        output.write_block(block)?;
        #[cfg(blocking_event)]
        let _ = output.try_event();
    }
    #[cfg(audio_set_volume)]
    let _ = audio::set_volume(1);
    let pcm = PcmPins::reserve(p.gpio3, p.gpio4, p.gpio2, p.gpio1);
    let mut device = Audio::external(pcm, p.i2c0, p.gpio35)?;
    #[cfg(audio_spi_conflict)]
    let _ = Spi::new_blocking(p.spi1, p.gpio1, p.gpio4, p.gpio3, p.gpio2, 0, 0);
    #[cfg(audio_i2c_conflict)]
    let _ = (p.i2c0, p.gpio35);
    let n = device.recorder(Rate::Hz8000)?.read_block(block)?;
    let mut play = device.playback(Rate::Hz8000)?;
    play.write_block(&block[..n])?;
    Ok(match play.try_event() {
        Some(event) => event,
        None => play.next_event().await,
    })
}

#[cfg(any(send_record, send_playback, send_blocking))]
pub fn audio_task_local() {
    fn send<T: Send>() {}
    #[cfg(send_record)]
    send::<ec200a_hal::audio::Recorder<'static>>();
    #[cfg(send_blocking)]
    send::<ec200a_hal::audio::BlockingPlayback<'static>>();
    #[cfg(send_playback)]
    send::<ec200a_hal::audio::Playback<'static>>();
}

pub fn modem_services(
    modem: &ec200a_hal::net::cellular::Modem,
    event: ec200a_hal::net::events::Event,
) -> Result<(), ec200a_hal::net::Error> {
    use ec200a_hal::net::{cellular::Identifier, sms, usbnet::UsbNet};
    let ids = modem.identifiers();
    let sample = modem.signal_strength()?;
    let _: Option<i32> = sample.lte_rssi_dbm();
    #[cfg(mutate_signal)]
    {
        sample.raw()[4] = -75;
    }
    #[cfg(debug_ids)]
    let _ = &ids as &dyn core::fmt::Debug;
    #[cfg(display_ids)]
    let _ = &ids as &dyn core::fmt::Display;
    let id: Identifier = ids.imei?;
    #[cfg(debug_id)]
    let _ = &id as &dyn core::fmt::Debug;
    #[cfg(display_id)]
    let _ = &id as &dyn core::fmt::Display;
    let _: &[u8] = id.as_bytes();
    let _ = (ids.iccid, ids.imsi);
    let _: Option<&str> = modem.nitz_time()?.checked_text()?;
    let _: &[u8] = modem.operator_name()?.name();
    let usb = UsbNet.snapshot();
    let _: (u8, bool) = (usb.worktype?, usb.status?);
    if let Some(arrival) = event.sms_arrival() {
        let _: Option<&str> = arrival.storage.name();
        let _: Option<u16> = arrival.me_index();
    }
    let _: Option<&str> = sms::usage()?.read.name();
    let _: fn(u16) -> Result<sms::Pdu, _> = sms::read;
    let _: fn(&str, &str, sms::Encoding) -> Result<(), _> = sms::send_text;
    let _ = sms::Encoding::for_text("test");
    Ok(())
}

pub fn console_contract(mut p: Peripherals) -> Result<(), ec200a_hal::periph::Error> {
    let mut console = Port3::open(p.port3.reborrow())?;
    #[cfg(reuse_console)]
    let _other = Port3::open(p.port3.reborrow())?;
    console.enable_async()?;
    let _: &mut Port3<'_> = &mut console;
    console.enter_download()
}

pub fn fota_contract(
    fs: &mut Fs<'_>,
    len: u32,
    sha256: [u8; 32],
    data: Option<&[u8]>,
) -> Result<ec200a_hal::fota::CommitReturned, ec200a_hal::fota::Error> {
    use ec200a_hal::fota::{self, Confirm::PersistUpdate, PACKAGE_PATH, Package, Writer};
    let package = Package::from_trusted_manifest(len, sha256)?;
    let verified = if let Some(data) = data {
        let mut w = Writer::create(fs, PACKAGE_PATH, package)?;
        for chunk in data.chunks(512) {
            w.write(chunk)?;
        }
        w.verify()?
    } else {
        fota::verify_package(fs, PACKAGE_PATH, package)?
    };
    #[cfg(fota_http)]
    let _ = fota::http_download;
    #[cfg(fota_borrow)]
    fota::remove_package(fs, PACKAGE_PATH)?;
    #[cfg(fota_no_check)]
    let _ = fota::commit_update(package, PersistUpdate);
    #[cfg(fota_send)]
    let _ = &verified as &dyn Send;
    #[cfg(fota_reuse)]
    let _ = fota::commit_update(verified, PersistUpdate);
    fota::commit_update(verified, PersistUpdate)
}

#[cfg(bare_download)]
pub fn bare_port(port: Port3<'_>) {
    port.enter_download();
}
