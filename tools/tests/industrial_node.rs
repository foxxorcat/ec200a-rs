//! Industrial integration probe, built by test_industrial.py. Offline only.
//! No automatic NV writes, network changes, external pin claims or WDT start.
//! Use a trusted local console and wait for each result before the next line.
//! PANIC SAVE and CONFIG SET <1..3600 seconds> write flash. RECOVER DEFAULT can
//! change the shared CID 1 profile and cycle RF. First quiesce all PDP users.
//! UDP sends one DNS query. TLS needs valid RTC time and public demo roots.
//! SPI ID expects 1.8 V JEDEC flash with CS on pin 1 and pin 37 unconnected.
//! RECOVER DEFAULT and WDT START need a separate confirmation within 30 s.
//! WDT START is a separate supervision test. Stop it before maintenance.
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod industrial_input;
use industrial_input::{Action, Input, Parser};

use core::{cell::Cell, ffi::CStr, net::SocketAddrV4};
use ec200a_hal::{
    embedded_hal::spi::{Operation, SpiDevice},
    fs::{
        Fs,
        nv::{NvStoreV2, NvWorkspace},
    },
    net::{
        self,
        async_io::{self, AsyncUdpSocket},
        cellular::{IP_VERSION_IPV4, Modem, RecoveryPolicy},
        eth, sync,
        tls::{TlsStream, TlsWorkspace, Verification},
    },
    peripherals::{self as pins, Peri},
    prelude::*,
    spi::ExclusiveDevice,
    wdt::{Heartbeat, Progress, Supervisor as WdtSupervisor, Wdt},
};
use ec200a_rt::crash::panic_record::{has_pending, persist_pending};
use embassy_sync::{
    blocking_mutex::{Mutex as ShortLock, raw::CriticalSectionRawMutex},
    mutex::Mutex as Workspace,
};
use embassy_time::{Duration, Timer, with_timeout};

// Check the retained record at boot. Only PANIC SAVE may write or acknowledge.
fn pending() -> &'static str {
    match has_pending() {
        Some(false) => "PANIC none",
        Some(true) => "PANIC pending",
        None => "PANIC busy",
    }
}

// Acquire once in the permanent worker. Never move 2 x 1049 B through a task
// stack. try_lock masks IRQs only for bookkeeping, never for OSLO or I/O.
struct Scratch {
    config: NvWorkspace<1024>,
    panic: NvWorkspace<512>,
    tls: Option<TlsWorkspace>,
}
static SCRATCH: Workspace<CriticalSectionRawMutex, Scratch> = Workspace::new(Scratch {
    config: NvWorkspace::new(),
    panic: NvWorkspace::new(),
    // The fd starts at -1. Construct lazily to keep .data empty.
    tls: None,
});
static PROGRESS: Progress = Progress::new();

#[derive(Clone, Copy)]
#[repr(u32)]
enum Job {
    Idle,
    SavePanic,
    Config(Option<u32>),
    SpiId,
    Recover,
    Tls,
}
type Reply = Result<u32, &'static str>;

// One producer and one consumer per slot. The console never posts a second
// job or accepts a download until the worker has returned the first result.
type Slot<T> = ShortLock<CriticalSectionRawMutex, Cell<Option<T>>>;
static REQUEST: ShortLock<CriticalSectionRawMutex, Cell<Job>> =
    ShortLock::new(Cell::new(Job::Idle));
static REPLY: Slot<Reply> = Slot::new(Cell::new(None));

// Keep the blocking job entry points distinct under Release LTO. Inlining
// the whole dispatch into worker merged temporary buffers into a 1304 B frame.
#[inline(never)]
fn configuration(fs: &mut Fs<'_>, w: &mut NvWorkspace<1024>, seconds: Option<u32>) -> Reply {
    let mut store: NvStoreV2<1024> = fs.nv_v2("node_period").map_err(|_| "configuration key")?;
    if let Some(period @ 1..=3600) = seconds {
        store
            .save_if_changed(w, &period.to_le_bytes())
            .map_err(|_| "write or verify")?;
    }
    let record = store.load(w).map_err(|_| "load")?.ok_or("not configured")?;
    let value = u32::from_le_bytes(record.data.try_into().map_err(|_| "record length")?);
    if !(1..=3600).contains(&value) || seconds.is_some_and(|s| s != value) {
        return Err("invalid period");
    }
    Ok(value)
}

#[inline(never)]
fn journal(fs: &mut Fs<'_>, w: &mut NvWorkspace<512>) -> Reply {
    #[inline(never)]
    fn save<'w>(
        fs: &mut Fs<'_>,
        w: &'w mut NvWorkspace<512>,
        bytes: &[u8],
    ) -> Result<&'w [u8], ec200a_hal::fs::nv::Error> {
        fs.panic_journal().save_if_changed(w, bytes).map(|r| r.data)
    }
    persist_pending(|bytes| save(fs, w, bytes))
        .map_err(|_| "journal not acknowledged")
        .map(Option::unwrap_or_default) // generation zero = no pending record
}

struct Sensor {
    bus: Peri<'static, pins::Spi0>,
    clk: Peri<'static, pins::Gpio10>,
    mosi: Peri<'static, pins::Gpio12>,
    miso: Peri<'static, pins::Gpio13>,
    hw_cs: Peri<'static, pins::Gpio11>,
    cs: Peri<'static, pins::Gpio28>,
}
impl Sensor {
    fn read_id(&mut self) -> Reply {
        let cs = Output::new_with(self.cs.reborrow(), true).map_err(|_| "CS pin")?;
        let bus = Spi::new_blocking(
            self.bus.reborrow(),
            self.clk.reborrow(),
            self.mosi.reborrow(),
            self.miso.reborrow(),
            self.hw_cs.reborrow(),
            0,
            0,
        )
        .map_err(|_| "SPI init")?;
        let mut dev = ExclusiveDevice::new(bus, cs, Delay).map_err(|_| "CS high")?;
        let mut id = [0; 3];
        dev.transaction(&mut [Operation::Write(&[0x9f]), Operation::Read(&mut id)])
            .map_err(|_| "SPI transaction")?;
        if id == [0; 3] || id == [255; 3] {
            return Err("no device");
        }
        Ok(u32::from_be_bytes([0, id[0], id[1], id[2]]))
    }
}

#[inline(never)]
fn recover() -> Reply {
    net::init().map_err(|_| "network init")?;
    let modem = Modem::new(1).map_err(|_| "CID")?;
    let mut apn = [0; 100];
    let n = modem
        .read_default_apn(&mut apn)
        .map_err(|_| "profile unavailable")?;
    let name = core::str::from_utf8(&apn[..n]).map_err(|_| "profile encoding")?;
    let policy = RecoveryPolicy {
        attempts: 2,
        stop_timeout_ms: 5000,
        initial_backoff_ms: 1000,
        max_backoff_ms: 2000,
    };
    modem
        .recover_ipv4(name, policy)
        .map(|call| call.info().v4_state())
        .map_err(|_| "recovery failed")
}

const ROOTS: &CStr =
    match CStr::from_bytes_with_nul(concat!(include_str!("demo-roots.pem"), "\0").as_bytes()) {
        Ok(ca) => ca,
        Err(_) => panic!("invalid demo CA data"),
    };

#[inline(never)]
fn https(w: &mut TlsWorkspace) -> Reply {
    net::init().map_err(|_| "network init")?;
    let host = "example.com";
    let addr = SocketAddrV4::new(sync::resolve_v4(host).map_err(|_| "DNS")?, 443);
    let socket = sync::TcpStream::connect(addr, 8000).map_err(|_| "TCP")?;
    let mut tls = TlsStream::connect(socket, w, host, Verification::Pem(ROOTS), 15000)
        .map_err(|_| "TLS handshake")?;
    tls.write_all(b"HEAD / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n")
        .map_err(|_| "TLS write")?;
    // Return the status code only. Never copy untrusted response text to USB.
    let mut start = [0; 12];
    tls.read_exact(&mut start).map_err(|_| "TLS read")?;
    if !start.starts_with(b"HTTP/1.")
        || start[8] != b' '
        || !start[9..].iter().all(u8::is_ascii_digit)
    {
        return Err("HTTP response");
    }
    Ok(start[9..]
        .iter()
        .fold(0, |n, b| n * 10 + u32::from(b - b'0')))
}

fn worker(mut fs: Fs<'static>, mut sensor: Sensor, mut heartbeat: Heartbeat<'static>) -> ! {
    let mut scratch = SCRATCH.try_lock().unwrap();
    loop {
        let job = REQUEST.lock(|slot| slot.replace(Job::Idle));
        if !matches!(job, Job::Idle) {
            let reply = match job {
                Job::Idle => unreachable!(),
                Job::SavePanic => journal(&mut fs, &mut scratch.panic),
                Job::Config(value) => configuration(&mut fs, &mut scratch.config, value),
                Job::SpiId => sensor.read_id(),
                Job::Recover => recover(),
                Job::Tls => https(scratch.tls.get_or_insert_with(TlsWorkspace::new)),
            };
            REPLY.lock(|slot| slot.set(Some(reply)));
        }
        heartbeat.beat();
        Task::sleep_ms(100).unwrap();
    }
}

async fn submit(job: Job) -> Reply {
    REQUEST.lock(|slot| slot.set(job));
    loop {
        Timer::after_millis(100).await;
        if let Some(result) = REPLY.lock(Cell::take) {
            return result;
        }
    }
}

// Bound send and receive together. A cancelled read drops the socket and
// reactor slot. No implicit dial. Do not treat this as an authenticated DNS API.
async fn udp() -> Reply {
    async_io::init().map_err(|_| "reactor")?;
    let profile = Modem::new(1)
        .map_err(|_| "CID")?
        .query_data_call(IP_VERSION_IPV4)
        .map_err(|_| "CID status")?;
    if profile.v4_state() != 1 || profile.dns1().is_unspecified() {
        return Err("need active CID and DNS");
    }
    let peer = SocketAddrV4::new(profile.dns1(), 53);
    let mut socket = AsyncUdpSocket::bind(0).map_err(|_| "UDP bind")?;
    let mut query = *b"\0\0\x01\0\0\x01\0\0\0\0\0\0\x07example\x03com\0\0\x01\0\x01";
    query[..2].copy_from_slice(&(systicks() as u16).to_be_bytes());
    if socket.send_to(&query, peer).await.map_err(|_| "UDP send")? != query.len() {
        return Err("short send");
    }
    let mut reply = [0; 512];
    let (n, source) = socket
        .recv_from(&mut reply)
        .await
        .map_err(|_| "UDP receive")?;
    if source != peer
        || n < query.len()
        || reply[..2] != query[..2]
        || reply[2] & 0xFA != 0x80
        || reply[3] & 0x0F != 0
        || reply[4..6] != query[4..6]
        || reply[6..8] == [0, 0]
        || reply[12..query.len()] != query[12..]
    {
        return Err("DNS response");
    }
    Ok(n as u32)
}

fn command(line: &[u8]) -> Option<Job> {
    Some(match line {
        b"CONFIG GET" => Job::Config(None),
        b"PANIC SAVE" => Job::SavePanic,
        b"SPI ID" => Job::SpiId,
        b"TLS" => Job::Tls,
        _ => {
            let digits = line.strip_prefix(b"CONFIG SET ")?;
            if !digits.iter().all(u8::is_ascii_digit) {
                return None;
            }
            let period = core::str::from_utf8(digits).ok()?.parse().ok()?;
            if !(1..=3600).contains(&period) {
                return None;
            }
            Job::Config(Some(period))
        }
    })
}

async fn print(repl: &mut Port3<'_>, line: &str) -> bool {
    matches!(
        with_timeout(
            Duration::from_millis(500),
            embedded_io_async::Write::write_all(repl, line.as_bytes()),
        )
        .await,
        Ok(Ok(()))
    )
}

#[embassy_executor::main(entry = "ec200a_rt::entry", executor = "ec200a_rt::embassy::Executor")]
async fn main(_spawner: embassy_executor::Spawner) {
    ec200a_rt::enable_panic_record();
    let p = Peripherals::take().unwrap();
    let mut repl = Port3::open(p.port3).unwrap();
    let _ = repl.enable_async();
    let mut main_beat = PROGRESS.register().unwrap();
    let worker_beat = PROGRESS.register().unwrap();
    let sensor = Sensor {
        bus: p.spi0,
        clk: p.gpio10,
        mosi: p.gpio12,
        miso: p.gpio13,
        hw_cs: p.gpio11,
        cs: p.gpio28,
    };
    let _task = spawn_task!(
        name = "node_bg",
        priority = 101,
        stack = 16384,
        context = (Fs::new(p.fs), sensor, worker_beat),
        |args: (Fs<'static>, Sensor, Heartbeat<'static>)| { worker(args.0, args.1, args.2) }
    )
    .unwrap();
    let mut watchdog = Some(p.wdt);
    let mut supervisor: Option<WdtSupervisor<'static, 'static>> = None;
    let mut window = systicks();
    let mut parser = Parser::default();
    print(&mut repl, pending()).await;
    print(&mut repl, "\r\n").await;
    loop {
        let mut b = [0; 64];
        let received = with_timeout(Duration::from_millis(200), repl.read_async(&mut b)).await;
        // Both tasks must complete work or check for pending work in each
        // 2 s window. Keep long vendor operations out of this supervision test.
        if matches!(received, Err(_) | Ok(Ok(1..))) {
            main_beat.beat();
        }
        parser.expire(systicks(), ec200a_hal::pm::usb_connected);
        if let Some(active) = &mut supervisor
            && systicks().wrapping_sub(window) >= 400
        {
            window = systicks();
            if active.finish_window().is_err() {
                print(&mut repl, "WDT fault\r\n").await;
                core::future::pending::<()>().await;
            }
        }
        let n = match received {
            Err(_) => continue,
            Ok(Ok(n @ 1..)) => n,
            _ => {
                parser.damaged();
                Timer::after_millis(100).await;
                continue;
            }
        };
        let Some(cmd) = parser.feed(&b[..n]) else {
            continue;
        };
        let result = match cmd {
            Input::Invalid => Err("invalid line or confirmation"),
            Input::Line(b"PING") => {
                print(&mut repl, "PONG\r\n").await;
                continue;
            }
            Input::Line(b"WDT STOP") => match supervisor.take() {
                Some(active) => {
                    if active.stop().is_err() {
                        print(&mut repl, "ERR WDT stop uncertain\r\n").await;
                        core::future::pending::<()>().await;
                    }
                    Ok(0)
                }
                None => Err("not armed"),
            },
            _ if supervisor.is_some() => Err("stop WDT first"),
            Input::Ask(action) => {
                let prompt = match action {
                    Action::Recover => {
                        "May change CID 1 profile and cycle RF. Within 30s send RECOVER CONFIRM\r\n"
                    }
                    Action::Watchdog => {
                        "May reset the module. Within 30s send WDT START CONFIRM\r\n"
                    }
                };
                if ec200a_hal::pm::usb_connected() && print(&mut repl, prompt).await {
                    parser.arm(action, systicks());
                }
                continue;
            }
            Input::Confirmed(Action::Recover) => submit(Job::Recover).await,
            Input::Confirmed(Action::Watchdog) => {
                match watchdog.take().and_then(|token| Wdt::start(token, 15).ok()) {
                    Some(wdt) => {
                        supervisor = Some(wdt.supervise(&PROGRESS));
                        window = systicks();
                        Ok(15)
                    }
                    None => Err("WDT unavailable"),
                }
            }
            Input::Line(b"PANIC CHECK") => {
                print(&mut repl, pending()).await;
                print(&mut repl, "\r\n").await;
                continue;
            }
            Input::Line(b"ETH SNAP") => eth::snapshot()
                .map(|s| u32::from(s.enable))
                .map_err(|_| "EMAC snapshot"),
            Input::Line(b"UDP") => with_timeout(Duration::from_secs(8), udp())
                .await
                .unwrap_or(Err("UDP timeout")),
            // All submitted jobs have returned and no storage leases are live.
            Input::Line(b"BOOT") => repl.enter_download(),
            Input::Line(cmd) => match command(cmd) {
                Some(job) => submit(job).await,
                None => Err("command"),
            },
        };
        let mut buf = [0; 64];
        let mut out = &mut buf[..];
        let formatted = match result {
            Ok(value) => writeln!(out, "OK {value}\r"),
            Err(reason) => writeln!(out, "ERR {reason}\r"),
        };
        if formatted.is_ok() {
            let n = 64 - out.len();
            print(&mut repl, core::str::from_utf8(&buf[..n]).unwrap()).await;
        }
    }
}
