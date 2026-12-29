//! `net_demo` — EC200A 4G / lwIP demo (BETA0002 / BETA0905), **zero-alloc**.
//!
//! Boot flow (diagnostics on USB REPL port 3):
//! 1. SIM card status (`ql_sim_get_card_status`) — printed (the exact "ready"
//!    code is not statically confirmed);
//! 2. network registration — `ql_nw_wait_register(10, 2)` in 10 s slices until
//!    both domains report registered (`stat` 1 home / 5 roaming), printing the
//!    status at start and after each slice (bounded to 90 s);
//! 3. explicit PDP activation: read modem APN (`ql_nw_get_apn(0)`; empty string
//!    only on a successful empty response → network/default APN), `ql_start_data_call(sim=1,
//!    IPv4, apn, "", "", 0)` once, then print the assigned IPv4 and
//!    primary/secondary DNS from the 84-byte data-call info.
//!
//! Then the embassy executor runs the event consumer, heartbeat and shell alongside the worker
//! and the shared network reactor:
//! * [`heartbeat_task`] — prints `net alive #<n> ...` every second; proves the
//!   executor keeps running while async operations wait;
//! * [`shell_task`] — port 3 REPL: `PING`→`PONG`, `STATUS` (live SIM/reg/IP/
//!   DNS/counters), `INFO` (full identifiers and radio diagnostics on demand),
//!   `DNS [host]` (worker thread resolves, default
//!   `example.com`), `SYNC [host]` (background ThreadX thread: blocking
//!   `sync::TcpStream` connect + `HTTP/1.0 GET /` → first response line),
//!   `ASYNC [host]` (embassy task: `AsyncTcpStream` non-blocking connect +
//!   `HTTP/1.0 GET /` → first response line, 15 s timeout), `HTTPS [host]`
//!   and HTTPS_ASYNC (TLS 1.2 verified), explicitly unverified HTTPS_INSECURE,
//!   LISTEN (loopback), LISTEN LAN (single wildcard connection), CELL, NITZ,
//!   PWR, USBNET, EVENTS, SMS, NV, NETSTAT, FW DUMP, PROXY, DIAL and BOOT.
//! * [`net_bg_worker`] — persistent ThreadX thread executing blocking jobs
//!   (DNS, TLS, loopback, dial and modem/AT diagnostics) through a
//!   lock-free job slot (`IDLE → PENDING → BUSY → DONE → IDLE`); the shell
//!   awaits completion with `Timer` polls, so the heartbeat is never blocked.
//!
//! No `alloc`, no `#[global_allocator]`: every buffer is a fixed stack array
//! or a static slot; `Line` builds output lines in a 256-byte buffer.

#![no_std]
#![no_main]

use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::net::{Ipv4Addr, SocketAddrV4};
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, Ordering};

use ec200a_hal::net::async_io::{self, AsyncTcpStream};
use ec200a_hal::net::cellular::{
    APN_CAPACITY, IP_VERSION_BOTH, IP_VERSION_IPV4, Identifier, Modem, NetworkStatus,
};
use ec200a_hal::net::embedded_io::Write as _;
use ec200a_hal::net::embedded_io_async::Write as _;
mod diagnostics;
mod framing;
mod https;
mod lan;
mod netmgr;
mod onchip;
mod proxy;
use ec200a_hal::net::{Error, cellular::CellInfo, netmgr::NetStats, sync, tls::TlsWorkspace};
use ec200a_hal::os::{Semaphore, Task};
use ec200a_hal::{download, port3};
use ec200a_hal::{peripherals::Peripherals, pm::Pm, rtc::Rtc};
use ec200a_rt::embassy;
use ec200a_sys::diag;
use embassy_time::{Duration, Timer, with_timeout};
use framing::{CMD_MAX, Framer};

// ===========================================================================
// Limits
// ===========================================================================

const QUEST_HOST_DEFAULT: &[u8] = b"example.com";
const RESULT_MAX: usize = 576; // header + 512 hex digits for SMS READ
const RESP_MAX: usize = 224;
const REQ_MAX: usize = 160;
/// Dedicated TLS worker stack (32 KiB). The reactor retains its 12 KiB.
const BG_STACK: u32 = 0x8000;
/// Background worker priority (same level as the main task).
const BG_PRIO: u32 = 100;

// Job state machine (single job slot).
const JOB_IDLE: u8 = 0;
const JOB_PENDING: u8 = 1;
const JOB_BUSY: u8 = 2;
const JOB_DONE: u8 = 3;

const JOB_DNS: u8 = 0;
const JOB_SYNC: u8 = 1;
const JOB_DIAL: u8 = 2;
const JOB_INFO: u8 = 3;
const JOB_HTTPS: u8 = 4;
const JOB_LISTEN: u8 = 5;
const JOB_HTTPS_INSECURE: u8 = 6;
const JOB_HTTPS_ASYNC: u8 = 7;
const JOB_CELL: u8 = 8;
const JOB_NITZ: u8 = 9;
const JOB_PWR: u8 = 10;
const JOB_USBNET: u8 = 11;
const JOB_SMS: u8 = 12;
const JOB_NV: u8 = 13;
const JOB_STATUS: u8 = 14;
const COMMANDS: &str = "PING STATUS INFO CELL NITZ PWR USBNET [MODE 1|3|OPEN|CLOSE] DNS SYNC ASYNC HTTPS HTTPS_ASYNC HTTPS_INSECURE [host] LISTEN [LAN [port]] DIAL BOOT EVENTS SMS [READ|SEND|WATCH] NV [READ] NETSTAT FW DUMP PROXY <lan_port> <dst_ipv4:port>";
const LINE_MAX: usize = 256;
const _: () = assert!(COMMANDS.len() + "net: shell ready ()\r\n".len() <= LINE_MAX);

// ===========================================================================
// Line builder (no-alloc output on port 3)
// ===========================================================================

struct Line {
    buf: [u8; LINE_MAX],
    n: usize,
}

impl Line {
    fn new() -> Self {
        Self {
            buf: [0u8; LINE_MAX],
            n: 0,
        }
    }

    fn bytes(&mut self, s: &[u8]) -> &mut Self {
        let take = core::cmp::min(s.len(), self.buf.len() - self.n);
        self.buf[self.n..self.n + take].copy_from_slice(&s[..take]);
        self.n += take;
        self
    }

    fn s(&mut self, s: &str) -> &mut Self {
        self.bytes(s.as_bytes())
    }

    fn u(&mut self, mut v: u32) -> &mut Self {
        let mut tmp = [0u8; 10];
        let mut i = tmp.len();
        loop {
            i -= 1;
            tmp[i] = b'0' + (v % 10) as u8;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        self.bytes(&tmp[i..])
    }

    fn hex(&mut self, value: u32) -> &mut Self {
        let mut out = [0; 8];
        for (i, digit) in out.iter_mut().enumerate() {
            *digit = b"0123456789ABCDEF"[((value >> (28 - i * 4)) & 15) as usize];
        }
        self.bytes(&out)
    }

    fn i(&mut self, v: i32) -> &mut Self {
        if v < 0 {
            self.s("-").u(v.unsigned_abs())
        } else {
            self.u(v as u32)
        }
    }

    fn identifier(&mut self, id: Result<Identifier, Error>) -> &mut Self {
        match id {
            Ok(id) => self.bytes(id.as_bytes()),
            Err(e) => self.s("err(").i(e.code()).s(")"),
        }
    }

    fn reading(&mut self, value: Option<i32>) -> &mut Self {
        match value {
            Some(n) => self.i(n),
            None => self.s("n/a"),
        }
    }

    fn ip(&mut self, ip: Ipv4Addr) -> &mut Self {
        let o = ip.octets();
        self.u(o[0] as u32).s(".").u(o[1] as u32).s(".");
        self.u(o[2] as u32).s(".").u(o[3] as u32)
    }

    fn send(&self) {
        Self::send_bytes(&self.buf[..self.n]);
    }

    fn send_bytes(bytes: &[u8]) {
        unsafe {
            let _ = port3::write_all(bytes);
        }
    }
}

// ===========================================================================
// Shared state
// ===========================================================================

struct NetState {
    registrations: [i32; 4],
    // One static waker target, exclusively waited on by net_bg. Timer and
    // reactor wakeups can arrive after a timeout or a finished operation.
    tls_wake: Result<Semaphore, ec200a_hal::os::Error>,
    job_state: AtomicU8,
    job_kind: AtomicU8,
    args_len: AtomicU32,
    args: UnsafeCell<[u8; CMD_MAX]>,
    result: UnsafeCell<[u8; RESULT_MAX]>,
    result_len: AtomicU32,
    result_ip: AtomicU32,
    result_ms: AtomicU32,
    err: AtomicI32,
    online: AtomicBool,
    ip: AtomicU32,
    dns1: AtomicU32,
    dns2: AtomicU32,
    dns_cnt: AtomicU32,
    sync_cnt: AtomicU32,
    async_cnt: AtomicU32,
}

struct StateCell(UnsafeCell<MaybeUninit<NetState>>);
// SAFETY: written once by `rust_main` before spawning the worker thread /
// executor tasks; afterwards only accessed through `&NetState` (interior
// mutability is provided by atomics + the job-slot handoff protocol).
unsafe impl Sync for StateCell {}
static STATE: StateCell = StateCell(UnsafeCell::new(MaybeUninit::uninit()));

fn state() -> &'static NetState {
    unsafe { (*STATE.0.get()).assume_init_ref() }
}

#[inline]
fn ip_to_atom(ip: Ipv4Addr) -> u32 {
    u32::from_ne_bytes(ip.octets())
}

#[inline]
fn ip_from_atom(v: u32) -> Ipv4Addr {
    Ipv4Addr::from(v.to_ne_bytes())
}

fn elapsed_ms_since(start: u32) -> u32 {
    ec200a_hal::os::systicks()
        .wrapping_sub(start)
        .wrapping_mul(5)
}

// ===========================================================================
// Small parsers / request builder
// ===========================================================================

fn parse_ipv4(s: &[u8]) -> Option<Ipv4Addr> {
    let mut parts = [0u8; 4];
    let mut idx = 0usize;
    let mut val: u32 = 0;
    let mut digits = 0u32;
    for &b in s {
        if b == b'.' {
            if digits == 0 || idx >= 3 {
                return None;
            }
            parts[idx] = val as u8;
            idx += 1;
            val = 0;
            digits = 0;
        } else if b.is_ascii_digit() {
            val = val * 10 + (b - b'0') as u32;
            digits += 1;
            if val > 255 || digits > 3 {
                return None;
            }
        } else {
            return None;
        }
    }
    if digits == 0 || idx != 3 {
        return None;
    }
    parts[3] = val as u8;
    Some(Ipv4Addr::new(parts[0], parts[1], parts[2], parts[3]))
}

fn is_host_ok(host: &[u8]) -> bool {
    if host.is_empty() || host.len() > 63 {
        return false;
    }
    host.iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
}

/// Build `GET / HTTP/1.0\r\nHost: <host>\r\nUser-Agent: ec200a-net/1\r\n\r\n`.
fn build_request(host: &[u8], buf: &mut [u8]) -> usize {
    const P1: &[u8] = b"GET / HTTP/1.0\r\nHost: ";
    const P2: &[u8] = b"\r\nUser-Agent: ec200a-net/1\r\n\r\n";
    let mut n = 0usize;
    let total = P1.len() + host.len() + P2.len();
    if total > buf.len() {
        return 0;
    }
    buf[..P1.len()].copy_from_slice(P1);
    n += P1.len();
    buf[n..n + host.len()].copy_from_slice(host);
    n += host.len();
    buf[n..n + P2.len()].copy_from_slice(P2);
    n + P2.len()
}

/// Length of the first response line (bytes before `\r`/`\n`, or all bytes).
fn first_line_len(s: &[u8]) -> usize {
    for (i, &b) in s.iter().enumerate() {
        if b == b'\r' || b == b'\n' {
            return i;
        }
    }
    s.len()
}

// ===========================================================================
// Sync worker job: blocking resolve + TCP GET (runs on the background thread)
// ===========================================================================

fn run_sync(host: &[u8], out: &mut [u8]) -> Result<(usize, Ipv4Addr, u32), Error> {
    let host_str = core::str::from_utf8(host).map_err(|_| Error::InvalidArg)?;
    let start = ec200a_hal::os::systicks();
    let ip = sync::resolve_v4(host_str)?;
    let mut stream = sync::TcpStream::connect(SocketAddrV4::new(ip, 80), 8000)?;
    stream.set_write_timeout(Some(5000));
    stream.set_read_timeout(Some(5000));
    let mut req = [0u8; REQ_MAX];
    let rn = build_request(host, &mut req);
    if rn == 0 {
        return Err(Error::InvalidArg);
    }
    stream.write_all(&req[..rn])?;
    let mut total = 0usize;
    loop {
        if total >= out.len() {
            break;
        }
        let n = stream.read(&mut out[total..])?;
        if n == 0 {
            break;
        }
        total += n;
        if out[..total].contains(&b'\n') {
            break;
        }
    }
    let ll = first_line_len(&out[..total]);
    Ok((ll, ip, elapsed_ms_since(start)))
}

// Loopback only. The optional wildcard bench command is in lan.rs.
fn listen_sync() -> Result<(), Error> {
    let local = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 18101);
    let mut listener = sync::TcpListener::bind(local)?;
    listener.listen(1)?;
    listener.set_accept_timeout(Some(1_000));
    let client = sync::TcpStream::connect(local, 1_000)?;
    let (_accepted, peer) = listener.accept()?;
    drop(client); // Prefer TIME_WAIT on the ephemeral port.
    if !peer.ip().is_loopback() {
        return Err(Error::InvalidArg);
    }
    Ok(())
}

async fn listen_async() -> Result<(), Error> {
    let local = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 18102);
    let mut listener = async_io::AsyncTcpListener::bind(local)?;
    listener.listen(1)?;
    // Exercise cancellation and rearming on the same listener.
    match with_timeout(Duration::from_millis(100), listener.accept()).await {
        Err(_) => {}
        Ok(Err(e)) => return Err(e),
        Ok(Ok(_)) => return Err(Error::InvalidArg),
    }
    let client = AsyncTcpStream::connect(local, 1_000).await?;
    let (_accepted, peer) = listener.accept().await?;
    drop(client);
    if !peer.ip().is_loopback() {
        return Err(Error::InvalidArg);
    }
    Ok(())
}

/// Only an explicit USB INFO command reveals these identifiers. CSQ may wait
/// on OSLO's internal AT channel, so collect every field on the worker.
fn run_info<'a>(line: &'a mut Line, modem: &Modem) -> &'a mut Line {
    let ids = modem.identifiers();
    let line = line
        .s("INFO IMEI=")
        .identifier(ids.imei)
        .s(" ICCID=")
        .identifier(ids.iccid)
        .s(" IMSI=")
        .identifier(ids.imsi)
        .s(" CSQ=");
    let line = match modem.csq() {
        Ok(csq) => line.reading(csq.map(i32::from)),
        Err(e) => line.s("err(").i(e.code()).s(")"),
    };
    match modem.signal_strength() {
        Ok(signal) => line
            .s(" RSRP(dBm)=")
            .reading(signal.rsrp_dbm())
            .s(" RSRQ(dB)=")
            .reading(signal.rsrq_db())
            .s(" SINR(raw)=")
            .reading(signal.sinr_raw()),
        Err(e) => line.s(" signal_err=").i(e.code()),
    }
}

/// Persistent background ThreadX thread: executes blocking jobs posted in the
/// single job slot by the async shell.
///
/// # Safety
/// Start exactly one consumer after publishing the network state and
/// initializing the networking and time drivers. It owns the job slot
/// while busy and must run in a blocking ThreadX task with IRQ enabled.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn net_bg_worker(_arg: usize) {
    let Some(p) = Peripherals::take() else {
        fatal(-16)
    };
    struct Scratch {
        cells: CellInfo,
        tls: Option<TlsWorkspace>,
        text: [u8; 480],
    }
    static mut WORK: Scratch = Scratch {
        cells: CellInfo::empty(),
        tls: None,
        text: [0; 480],
    };
    let ptr = &raw mut WORK;
    // SAFETY: the unique consumer (also guarded by Peripherals::take) owns
    // these workspaces for its lifetime. No references escape the job loop.
    let Scratch { cells, tls, text } = unsafe { &mut *ptr };
    let pm = Pm::new(p.pm);
    let mut fs = ec200a_hal::fs::Fs::new(p.fs);
    let mut rtc = Rtc::new(p.rtc);
    let modem = Modem::new(1).unwrap_or_else(|e| fatal(e.code()));
    let st = state();
    loop {
        if st.job_state.load(Ordering::Acquire) != JOB_PENDING {
            let _ = Task::sleep_ms(10);
            continue;
        }
        st.job_state.store(JOB_BUSY, Ordering::Release);
        let kind = st.job_kind.load(Ordering::Relaxed);
        let n = st.args_len.load(Ordering::Relaxed) as usize;
        // Exclusive access until publish releases the slot. Clear SMS arguments.
        let args = unsafe { &mut *st.args.get() };
        let host = &args[..n.min(CMD_MAX)];

        let start = ec200a_hal::os::systicks();
        let mut err = 0i32;
        let mut rlen = 0usize;
        let mut result_ip = 0u32;
        let mut result_ms = 0u32;
        // SAFETY: JOB_BUSY grants exclusive access until JOB_DONE (Release).
        let result = unsafe { &mut *st.result.get() };
        result.fill(0);

        match kind {
            JOB_INFO | JOB_HTTPS | JOB_HTTPS_ASYNC | JOB_HTTPS_INSECURE | JOB_LISTEN | JOB_CELL
            | JOB_NITZ | JOB_PWR | JOB_USBNET | JOB_NV | JOB_STATUS => {
                let line = &mut Line::new();
                let info = match kind {
                    JOB_STATUS => run_status(line, st, &modem),
                    JOB_INFO => run_info(line, &modem),
                    JOB_HTTPS => https::run_https(
                        line,
                        st,
                        tls.get_or_insert_with(TlsWorkspace::new),
                        host,
                        https::Mode::Verified,
                    ),
                    JOB_HTTPS_ASYNC => https::run_https(
                        line,
                        st,
                        tls.get_or_insert_with(TlsWorkspace::new),
                        host,
                        https::Mode::Async,
                    ),
                    JOB_HTTPS_INSECURE => https::run_https(
                        line,
                        st,
                        tls.get_or_insert_with(TlsWorkspace::new),
                        host,
                        https::Mode::Insecure,
                    ),
                    JOB_CELL => onchip::cell(line, &modem, cells),
                    JOB_NITZ => onchip::nitz(line, &modem, &mut rtc),
                    JOB_PWR => onchip::power(line, &pm),
                    JOB_USBNET => onchip::usbnet(line, host),
                    JOB_NV => diagnostics::nv_job(line, &mut fs, host),
                    _ => match listen_sync() {
                        Ok(()) => line.s("LISTEN sync OK"),
                        Err(e) => line.s("LISTEN sync err=").i(e.code()),
                    },
                };
                rlen = info.n;
                result[..rlen].copy_from_slice(&info.buf[..rlen]);
                result_ms = elapsed_ms_since(start);
            }
            JOB_DNS => match core::str::from_utf8(host)
                .map_err(|_| Error::InvalidArg)
                .and_then(sync::resolve_v4)
            {
                Ok(ip) => {
                    result_ip = ip_to_atom(ip);
                    result_ms = elapsed_ms_since(start);
                }
                Err(e) => {
                    err = e.code();
                    result_ms = elapsed_ms_since(start);
                }
            },
            JOB_SMS => {
                rlen = diagnostics::sms_job(host, result, text);
                text.fill(0);
                result_ms = elapsed_ms_since(start);
            }
            JOB_SYNC => match run_sync(host, &mut result[..RESP_MAX]) {
                Ok((ll, ip, ms)) => {
                    rlen = ll;
                    result_ip = ip_to_atom(ip);
                    result_ms = ms;
                }
                Err(e) => {
                    err = e.code();
                    result_ms = elapsed_ms_since(start);
                }
            },
            JOB_DIAL => {
                let mut apn = [0u8; APN_CAPACITY];
                let result = modem.read_default_apn(&mut apn).and_then(|n| {
                    let name = core::str::from_utf8(&apn[..n]).map_err(|_| Error::InvalidArg)?;
                    let _ = modem.stop_data_call(IP_VERSION_IPV4);
                    let _ = Task::sleep_ms(300);
                    modem.start_data_call(name, IP_VERSION_IPV4)
                });
                match result {
                    Ok(dc) => {
                        let ip = dc.ipv4();
                        st.ip.store(ip_to_atom(ip), Ordering::Relaxed);
                        st.dns1.store(ip_to_atom(dc.dns1()), Ordering::Relaxed);
                        st.dns2.store(ip_to_atom(dc.dns2()), Ordering::Relaxed);
                        st.online.store(true, Ordering::Release);
                        result_ip = ip_to_atom(ip);
                    }
                    Err(e) => {
                        st.online.store(false, Ordering::Relaxed);
                        err = e.code();
                    }
                }
                result_ms = elapsed_ms_since(start);
            }
            _ => {
                err = -22;
            }
        }
        args.fill(0);
        publish(st, rlen, result_ip, result_ms, err);
    }
}

/// Publish job results (stored before the release-store of `JOB_DONE`).
fn publish(st: &NetState, rlen: usize, result_ip: u32, result_ms: u32, err: i32) {
    let n = rlen.min(RESULT_MAX);
    st.result_len.store(n as u32, Ordering::Relaxed);
    st.result_ip.store(result_ip, Ordering::Relaxed);
    st.result_ms.store(result_ms, Ordering::Relaxed);
    st.err.store(err, Ordering::Relaxed);
    st.job_state.store(JOB_DONE, Ordering::Release);
}

// ===========================================================================
// Async job-slot helpers (executor task side; never block the executor)
// ===========================================================================

async fn submit_job(st: &'static NetState, kind: u8, args: &[u8]) -> Result<(), i32> {
    if args.len() > CMD_MAX {
        return Err(-22);
    }
    let start = ec200a_hal::os::systicks();
    loop {
        if st.job_state.load(Ordering::Acquire) == JOB_IDLE {
            break;
        }
        if elapsed_ms_since(start) > 5000 {
            return Err(-16); // slot still busy (previous job not collected)
        }
        Timer::after_millis(10).await;
    }
    if !args.is_empty() {
        let hp = unsafe { &mut *st.args.get() };
        hp[..args.len()].copy_from_slice(args);
    }
    st.args_len.store(args.len() as u32, Ordering::Relaxed);
    st.job_kind.store(kind, Ordering::Relaxed);
    st.job_state.store(JOB_PENDING, Ordering::Release);
    Ok(())
}

async fn wait_done(st: &'static NetState) {
    while st.job_state.load(Ordering::Acquire) != JOB_DONE {
        Timer::after_millis(50).await;
    }
}

async fn resolve_host_async(st: &'static NetState, host: &[u8]) -> Result<Ipv4Addr, i32> {
    if let Some(ip) = parse_ipv4(host) {
        return Ok(ip);
    }
    submit_job(st, JOB_DNS, host).await?;
    wait_done(st).await;
    let err = st.err.load(Ordering::Acquire);
    let ip = ip_from_atom(st.result_ip.load(Ordering::Relaxed));
    st.job_state.store(JOB_IDLE, Ordering::Release);
    if err != 0 { Err(err) } else { Ok(ip) }
}

// ===========================================================================
// Shell command handlers
// ===========================================================================

fn pick_host(arg: &[u8]) -> Result<&[u8], ()> {
    let host = if arg.is_empty() {
        QUEST_HOST_DEFAULT
    } else {
        arg
    };
    if is_host_ok(host) { Ok(host) } else { Err(()) }
}

#[inline(never)]
fn run_status<'a>(line: &'a mut Line, st: &NetState, modem: &Modem) -> &'a mut Line {
    line.s("net status: ");
    match modem.sim_status() {
        Ok(s) => line.s("sim=").u(s.code()),
        Err(e) => line.s("sim_err=").i(e.code()),
    };
    match modem.network_status() {
        Ok(n) => line
            .s(" reg_a=")
            .u(n.reg_a() as u32)
            .s(" reg_b=")
            .u(n.reg_b() as u32)
            .s(" reg=")
            .u(n.is_registered() as u32),
        Err(e) => line.s(" net_err=").i(e.code()),
    };
    // The DIAL result is historical. Sample the current PDP on net_bg and
    // never show the previous lease as current after a disconnect.
    let line = match modem.query_data_call(IP_VERSION_BOTH) {
        Ok(info) => {
            let active = info.is_active();
            st.online.store(active, Ordering::Release);
            let address = |ip| if active { ip } else { Ipv4Addr::UNSPECIFIED };
            line.s(" online=")
                .u(active as u32)
                .s(" ip=")
                .ip(address(info.ipv4()))
                .s(" dns1=")
                .ip(address(info.dns1()))
                .s(" dns2=")
                .ip(address(info.dns2()))
        }
        Err(e) => line.s(" online=? pdp_err=").i(e.code()),
    };
    line.s(" dns_n=")
        .u(st.dns_cnt.load(Ordering::Relaxed))
        .s(" sync_n=")
        .u(st.sync_cnt.load(Ordering::Relaxed))
        .s(" async_n=")
        .u(st.async_cnt.load(Ordering::Relaxed))
}

async fn worker_line(st: &'static NetState, kind: u8, args: &[u8]) {
    if let Err(e) = submit_job(st, kind, args).await {
        Line::new().s("worker err=").i(e).s("\r\n").send();
        return;
    }
    wait_done(st).await;
    let n = st.result_len.load(Ordering::Relaxed) as usize;
    // The shell owns the slot from DONE until IDLE. Clear the identifiers
    // before allowing another command to reuse the response buffer.
    let result = unsafe { &mut *st.result.get() };
    // The full raw PDU can be longer than a regular diagnostic Line.
    Line::send_bytes(&result[..n.min(RESULT_MAX)]);
    result.fill(0);
    st.job_state.store(JOB_IDLE, Ordering::Release);
    Line::new().s("\r\n").send();
}

async fn cmd_dns(st: &'static NetState, arg: &[u8]) {
    let host = match pick_host(arg) {
        Ok(h) => h,
        Err(()) => {
            Line::new().s("dns err=bad-host\r\n").send();
            return;
        }
    };
    if let Err(e) = submit_job(st, JOB_DNS, host).await {
        Line::new()
            .s("dns ")
            .bytes(host)
            .s(" err=")
            .i(e)
            .s("\r\n")
            .send();
        return;
    }
    wait_done(st).await;
    let err = st.err.load(Ordering::Acquire);
    let ip = ip_from_atom(st.result_ip.load(Ordering::Relaxed));
    let ms = st.result_ms.load(Ordering::Relaxed);
    st.job_state.store(JOB_IDLE, Ordering::Release);
    if err != 0 {
        Line::new()
            .s("dns ")
            .bytes(host)
            .s(" err=")
            .i(err)
            .s("\r\n")
            .send();
    } else {
        st.dns_cnt.fetch_add(1, Ordering::Relaxed);
        Line::new()
            .s("dns ")
            .bytes(host)
            .s(" -> ")
            .ip(ip)
            .s(" ms=")
            .u(ms)
            .s("\r\n")
            .send();
    }
}

async fn cmd_sync(st: &'static NetState, arg: &[u8]) {
    let host = match pick_host(arg) {
        Ok(h) => h,
        Err(()) => {
            Line::new().s("sync err=bad-host\r\n").send();
            return;
        }
    };
    if let Err(e) = submit_job(st, JOB_SYNC, host).await {
        Line::new()
            .s("sync ")
            .bytes(host)
            .s(" err=")
            .i(e)
            .s("\r\n")
            .send();
        return;
    }
    wait_done(st).await;
    let err = st.err.load(Ordering::Acquire);
    let ip = ip_from_atom(st.result_ip.load(Ordering::Relaxed));
    let ms = st.result_ms.load(Ordering::Relaxed);
    let ll = st.result_len.load(Ordering::Relaxed) as usize;
    let mut rbuf = [0u8; RESP_MAX];
    if ll > 0 {
        let rp = unsafe { &*st.result.get() };
        rbuf[..ll.min(RESP_MAX)].copy_from_slice(&rp[..ll.min(RESP_MAX)]);
    }
    st.job_state.store(JOB_IDLE, Ordering::Release);
    if err != 0 {
        Line::new()
            .s("sync ")
            .bytes(host)
            .s(" err=")
            .i(err)
            .s("\r\n")
            .send();
    } else {
        st.sync_cnt.fetch_add(1, Ordering::Relaxed);
        Line::new()
            .s("sync ")
            .bytes(host)
            .s(" ip=")
            .ip(ip)
            .s(" ms=")
            .u(ms)
            .s(" resp=\"")
            .bytes(&rbuf[..ll.min(RESP_MAX)])
            .s("\"\r\n")
            .send();
    }
}

async fn cmd_dial(st: &'static NetState) {
    if let Err(e) = submit_job(st, JOB_DIAL, b"").await {
        Line::new().s("dial err=").i(e).s("\r\n").send();
        return;
    }
    wait_done(st).await;
    let err = st.err.load(Ordering::Acquire);
    let ip = ip_from_atom(st.ip.load(Ordering::Relaxed));
    let d1 = ip_from_atom(st.dns1.load(Ordering::Relaxed));
    let d2 = ip_from_atom(st.dns2.load(Ordering::Relaxed));
    st.job_state.store(JOB_IDLE, Ordering::Release);
    if err != 0 {
        Line::new().s("dial err=").i(err).s("\r\n").send();
    } else {
        Line::new()
            .s("dial ok ip=")
            .ip(ip)
            .s(" dns1=")
            .ip(d1)
            .s(" dns2=")
            .ip(d2)
            .s("\r\n")
            .send();
    }
}

async fn cmd_async(st: &'static NetState, arg: &[u8]) {
    let host = match pick_host(arg) {
        Ok(h) => h,
        Err(()) => {
            Line::new().s("async err=bad-host\r\n").send();
            return;
        }
    };
    Line::new()
        .s("[async] 1:parse host=")
        .bytes(host)
        .s("\r\n")
        .send();
    // Resolve through the worker unless the host is already an IPv4 literal;
    // no blocking DNS call is made on rust_main itself.
    let ip = match resolve_host_async(st, host).await {
        Ok(ip) => ip,
        Err(e) => {
            Line::new().s("[async] 2:dns err=").i(e).s("\r\n").send();
            return;
        }
    };
    Line::new().s("[async] 2:dns ip=").ip(ip).s("\r\n").send();
    Line::new()
        .s("[async] 3:reactor init=")
        .u(ec200a_hal::net::async_io::is_initialized() as u32)
        .s(" ticks=")
        .u(ec200a_hal::net::async_io::reactor_ticks())
        .s("\r\n")
        .send();
    let start = ec200a_hal::os::systicks();
    let mut req = [0u8; REQ_MAX];
    let rn = build_request(host, &mut req);
    if rn == 0 {
        Line::new().s("async err=bad-host\r\n").send();
        return;
    }
    let mut resp = [0u8; RESP_MAX];
    let op = async {
        Line::new().s("[async] 4:socket\r\n").send();
        let mut s = AsyncTcpStream::connect(SocketAddrV4::new(ip, 80), 8000).await?;
        Line::new().s("[async] 5:connect ok\r\n").send();
        Line::new()
            .s("[async] 6:send len=")
            .u(rn as u32)
            .s("\r\n")
            .send();
        s.write_all(&req[..rn]).await?;
        Line::new().s("[async] 7:recv\r\n").send();
        let mut total = 0usize;
        loop {
            if total >= resp.len() {
                break;
            }
            let n = s.read(&mut resp[total..]).await?;
            if n == 0 {
                break;
            }
            total += n;
            if resp[..total].contains(&b'\n') {
                break;
            }
        }
        Ok::<usize, Error>(total)
    };
    let res: Result<usize, Error> = match with_timeout(Duration::from_secs(15), op).await {
        Ok(r) => r,
        Err(_) => Err(Error::Timeout),
    };
    let ms = elapsed_ms_since(start);
    match &res {
        Ok(total) => {
            Line::new()
                .s("[async] 8:done bytes=")
                .u(*total as u32)
                .s(" ms=")
                .u(ms)
                .s("\r\n")
                .send();
        }
        Err(e) => {
            Line::new()
                .s("[async] 8:done err=")
                .i(e.code())
                .s(" ms=")
                .u(ms)
                .s("\r\n")
                .send();
        }
    }
    match res {
        Ok(total) => {
            let ll = first_line_len(&resp[..total]);
            st.async_cnt.fetch_add(1, Ordering::Relaxed);
            Line::new()
                .s("async ")
                .bytes(host)
                .s(" ip=")
                .ip(ip)
                .s(" ms=")
                .u(ms)
                .s(" resp=\"")
                .bytes(&resp[..ll])
                .s("\"\r\n")
                .send();
        }
        Err(e) => {
            Line::new()
                .s("async ")
                .bytes(host)
                .s(" err=")
                .i(e.code())
                .s(" ms=")
                .u(ms)
                .s("\r\n")
                .send();
        }
    }
}

// ===========================================================================
// Embassy tasks
// ===========================================================================

#[embassy_executor::task]
async fn heartbeat_task() {
    let st = state();
    let mut n = 0u32;
    loop {
        Timer::after_secs(1).await;
        n = n.wrapping_add(1);
        Line::new()
            .s("net alive #")
            .u(n)
            .s(" online=")
            .u(st.online.load(Ordering::Acquire) as u32)
            .s(" dns=")
            .u(st.dns_cnt.load(Ordering::Relaxed))
            .s(" sync=")
            .u(st.sync_cnt.load(Ordering::Relaxed))
            .s(" async=")
            .u(st.async_cnt.load(Ordering::Relaxed))
            .s(" reactor=")
            .u(ec200a_hal::net::async_io::reactor_ticks())
            .s("\r\n")
            .send();
    }
}

async fn dispatch_line(stats: &mut NetStats, st: &'static NetState, line: &[u8]) {
    // Trim ASCII spaces/tabs/CR at both ends.
    let mut l = line;
    while let Some((&f, rest)) = l.split_first() {
        if f == b' ' || f == b'\t' || f == b'\r' {
            l = rest;
        } else {
            break;
        }
    }
    while let Some((&last, rest)) = l.split_last() {
        if last == b' ' || last == b'\t' || last == b'\r' {
            l = rest;
        } else {
            break;
        }
    }
    if l.is_empty() {
        return;
    }
    let (cmd, arg) = match l.iter().position(|&b| b == b' ' || b == b'\t') {
        Some(pos) => {
            let mut a = &l[pos..];
            while let Some((&f, rest)) = a.split_first() {
                if f == b' ' || f == b'\t' {
                    a = rest;
                } else {
                    break;
                }
            }
            (&l[..pos], a)
        }
        None => (l, &b""[..]),
    };
    match cmd {
        b"PING" => Line::new().s("PONG\r\n").send(),
        b"STATUS" if arg.is_empty() => worker_line(st, JOB_STATUS, b"").await,
        b"INFO" if arg.is_empty() => worker_line(st, JOB_INFO, b"").await,
        b"CELL" if arg.is_empty() => worker_line(st, JOB_CELL, b"").await,
        b"NITZ" if arg.is_empty() => worker_line(st, JOB_NITZ, b"").await,
        b"PWR" if arg.is_empty() => worker_line(st, JOB_PWR, b"").await,
        b"EVENTS" if arg.is_empty() => diagnostics::events(st.registrations),
        b"NETSTAT" if arg.is_empty() => netmgr::netstat(stats).await,
        b"FW" if arg == b"DUMP" => netmgr::dump().await,
        b"PROXY" => {
            let Some(route) = proxy::Route::parse(arg) else {
                Line::new()
                    .s("ERR PROXY <lan_port> <dst_ipv4:port>\r\n")
                    .send();
                return;
            };
            if !ec200a_hal::net::netmgr::netstat_into(stats).is_ok_and(|()| route.ready(stats)) {
                Line::new()
                    .s("PROXY refused, check USB/ETH/WAN with NETSTAT\r\n")
                    .send();
                return;
            }
            route.run().await;
        }
        b"SMS" if matches!(arg, b"WATCH" | b"WATCH OFF") => diagnostics::watch(arg == b"WATCH"),
        b"SMS" => worker_line(st, JOB_SMS, arg).await,
        b"NV" if matches!(arg, b"" | b"READ") => worker_line(st, JOB_NV, arg).await,
        b"USBNET" => {
            if matches!(arg, b"MODE 1" | b"MODE 3") {
                Line::new().s("USBNET writes NV, reboot may change USB ports. Save original mode for recovery.\r\n").send();
            } else if matches!(arg, b"OPEN" | b"CLOSE") {
                Line::new()
                    .s("USBNET may clear saved auto-dial settings.\r\n")
                    .send();
            }
            worker_line(st, JOB_USBNET, arg).await;
        }
        b"HTTPS" | b"HTTPS_ASYNC" | b"HTTPS_INSECURE" => {
            // Only 443 is supported. Never pass a port suffix to DNS or SNI.
            let host = if arg.is_empty() {
                QUEST_HOST_DEFAULT
            } else {
                arg.strip_suffix(b":443").unwrap_or(arg)
            };
            if !is_host_ok(host) {
                Line::new().s("HTTPS err=bad-host\r\n").send();
                return;
            }
            let job = match cmd {
                b"HTTPS_INSECURE" => {
                    Line::new().s("WARNING HTTPS_INSECURE peer authentication disabled for this request only\r\n").send();
                    JOB_HTTPS_INSECURE
                }
                b"HTTPS_ASYNC" => JOB_HTTPS_ASYNC,
                _ => JOB_HTTPS,
            };
            worker_line(st, job, host).await;
        }
        b"LISTEN" if !arg.is_empty() => lan::listen(arg).await,
        b"LISTEN" if arg.is_empty() => {
            worker_line(st, JOB_LISTEN, b"").await;
            match with_timeout(Duration::from_secs(3), listen_async()).await {
                Ok(Ok(())) => Line::new().s("LISTEN async OK\r\n").send(),
                Ok(Err(e)) => Line::new()
                    .s("LISTEN async err=")
                    .i(e.code())
                    .s("\r\n")
                    .send(),
                Err(_) => Line::new().s("LISTEN async timeout\r\n").send(),
            }
        }
        b"DNS" => cmd_dns(st, arg).await,
        b"SYNC" => cmd_sync(st, arg).await,
        b"ASYNC" => cmd_async(st, arg).await,
        b"DIAL" => {
            if !arg.is_empty() {
                Line::new().s("ERR DIAL takes no args\r\n").send();
            } else {
                cmd_dial(st).await;
            }
        }
        b"BOOT" => {
            if !arg.is_empty() {
                Line::new().s("ERR BOOT takes no args\r\n").send();
            } else {
                unsafe {
                    download::enter_download();
                }
            }
        }
        _ => Line::new().s("ERR commands: ").s(COMMANDS).s("\r\n").send(),
    }
}

#[embassy_executor::task]
async fn shell_task() {
    let st = state();
    // Owned by the statically allocated shell future, including between rows.
    let mut stats = NetStats::empty();
    let mut framer = Framer::new();
    loop {
        Timer::after_millis(10).await;
        for _ in 0..8 {
            let avail = unsafe { port3::rx_len() };
            if avail <= 0 {
                break;
            }
            let mut tmp = [0u8; 32];
            let want = tmp.len().min(avail as usize);
            let got = unsafe { port3::read(&mut tmp[..want]) };
            if got <= 0 {
                break;
            }
            if got as usize > want {
                framer.reject();
                Line::new().s("ERR RX length\r\n").send();
                break;
            }
            for &b in &tmp[..got as usize] {
                match framer.feed(b) {
                    Ok(Some(line)) => dispatch_line(&mut stats, st, line).await,
                    Ok(None) => (),
                    Err(()) => Line::new().s("ERR malformed or long command\r\n").send(),
                }
            }
            if unsafe { port3::rx_len() } == 0 {
                if let Some(line) = framer.bare() {
                    dispatch_line(&mut stats, st, line).await;
                }
                break;
            }
        }
    }
}

// ===========================================================================
// Boot flow + application entry
// ===========================================================================

fn print_net_status(n: &NetworkStatus) {
    Line::new()
        .s("net: reg_a=")
        .u(n.reg_a() as u32)
        .s(" reg_b=")
        .u(n.reg_b() as u32)
        .s(" registered=")
        .u(n.is_registered() as u32)
        .s("\r\n")
        .send();
}

fn fatal(code: i32) -> ! {
    Line::new().s("net demo FATAL rc=").i(code).s("\r\n").send();
    loop {
        let _ = Task::sleep_ms(1000);
    }
}

/// # Safety
/// The runtime must call this once on the APP thread after OSLO hand-off,
/// with interrupts enabled and exclusive access to Port3 initialization.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rust_main(_arg: usize) {
    unsafe {
        // 1) port 3: force TX gate + open
        let gate_before = port3::enable_tx();
        let open_rc = port3::open();
        diag::write(diag::OFF_GATE_BEFORE, gate_before as u32);
        diag::write(diag::OFF_OPEN_RC, open_rc as u32);
        Line::new().s("net demo: boot\r\n").send();

        // 2) global lwIP lock (ec200a_hal::os::Mutex) — required before any socket.
        if let Err(e) = ec200a_hal::net::init() {
            diag::write(diag::OFF_TASK_RC, e.code() as u32);
            fatal(e.code());
        }

        // Install persistent observers before registration and initial activation.
        let events = ec200a_hal::net::events::Events::register().unwrap_or_else(|| fatal(-16));
        // 3) shared state
        STATE.0.get().write(MaybeUninit::new(NetState {
            tls_wake: Semaphore::new(0),
            job_state: AtomicU8::new(JOB_IDLE),
            job_kind: AtomicU8::new(JOB_DNS),
            registrations: events.registration(),
            args_len: AtomicU32::new(0),
            args: UnsafeCell::new([0u8; CMD_MAX]),
            result: UnsafeCell::new([0u8; RESULT_MAX]),
            result_len: AtomicU32::new(0),
            result_ip: AtomicU32::new(0),
            result_ms: AtomicU32::new(0),
            err: AtomicI32::new(0),
            online: AtomicBool::new(false),
            ip: AtomicU32::new(0),
            dns1: AtomicU32::new(0),
            dns2: AtomicU32::new(0),
            dns_cnt: AtomicU32::new(0),
            sync_cnt: AtomicU32::new(0),
            async_cnt: AtomicU32::new(0),
        }));
        let st = state();

        let modem = match Modem::new(1) {
            Ok(m) => m,
            Err(e) => {
                diag::write(diag::OFF_TASK_RC, e.code() as u32);
                fatal(e.code());
            }
        };

        // 4) SIM status (diagnostic: the "SIM ready" code is not statically
        //    confirmed; the registration wait below is authoritative)
        match modem.sim_status() {
            Ok(s) => {
                Line::new()
                    .s("net: sim status=")
                    .u(s.code())
                    .s("\r\n")
                    .send();
            }
            Err(e) => {
                Line::new()
                    .s("net: sim query err=")
                    .i(e.code())
                    .s("\r\n")
                    .send();
            }
        }

        // 5) network registration: OSLO's own wait helper
        //    `ql_nw_wait_register(10, domain=2)` in 10 s slices (both domains;
        //    registered when each domain's 3GPP stat is 1 home / 5 roaming),
        //    printing the status at start and after each timeout slice, up to
        //    90 s in total.
        let mut reg_ok = false;
        if let Ok(n) = modem.network_status() {
            print_net_status(&n);
        }
        for _attempt in 0..=9u32 {
            match modem.wait_register(10, 2) {
                Ok(true) => {
                    reg_ok = true;
                    break;
                }
                Ok(false) => {
                    if let Ok(n) = modem.network_status() {
                        print_net_status(&n);
                    }
                }
                Err(e) => {
                    Line::new()
                        .s("net: wait_register err=")
                        .i(e.code())
                        .s("\r\n")
                        .send();
                }
            }
        }
        if reg_ok {
            if let Ok(n) = modem.network_status() {
                print_net_status(&n);
            }
            Line::new().s("net: registered\r\n").send();
        } else {
            Line::new()
                .s("net: registration wait timeout (use DIAL to retry)\r\n")
                .send();
        }

        // A failed read must never become an implicit empty-profile dial.
        let mut apn = [0u8; APN_CAPACITY];
        let result = modem.read_default_apn(&mut apn).and_then(|n| {
            let name = core::str::from_utf8(&apn[..n]).map_err(|_| Error::InvalidArg)?;
            Line::new()
                .s("net: dial apn=\"")
                .s(if name.is_empty() {
                    "\" (empty -> network/default)"
                } else {
                    "<configured>\""
                })
                .s("\r\n")
                .send();
            modem.start_data_call(name, IP_VERSION_IPV4)
        });
        match result {
            Ok(dc) => {
                let ip = dc.ipv4();
                let d1 = dc.dns1();
                let d2 = dc.dns2();
                st.ip.store(ip_to_atom(ip), Ordering::Relaxed);
                st.dns1.store(ip_to_atom(d1), Ordering::Relaxed);
                st.dns2.store(ip_to_atom(d2), Ordering::Relaxed);
                st.online.store(true, Ordering::Release);
                Line::new()
                    .s("net: dial ok ip=")
                    .ip(ip)
                    .s(" dns1=")
                    .ip(d1)
                    .s(" dns2=")
                    .ip(d2)
                    .s("\r\n")
                    .send();
            }
            Err(e) => Line::new()
                .s("net: dial failed rc=")
                .i(e.code())
                .s(" (use DIAL to retry)\r\n")
                .send(),
        }

        // 7) async reactor (slot table + net_reactor thread) and embassy
        if let Err(e) = async_io::init() {
            diag::write(diag::OFF_TASK_RC, e.code() as u32);
            Line::new()
                .s("net: async_io init failed rc=")
                .i(e.code())
                .s(" (sync/DNS still available)\r\n")
                .send();
        }
        let rc = embassy::init();
        if rc != 0 {
            diag::write(diag::OFF_TASK_RC, rc as u32);
            fatal(rc);
        }
        // Keep TLS, DNS and other blocking jobs off the executor stack.
        let bg = match Task::spawn(net_bg_worker, 0, BG_STACK, BG_PRIO, b"net_bg\0") {
            Ok(t) => t,
            Err(e) => {
                diag::write(diag::OFF_TASK_RC, e.code() as u32);
                fatal(e.code());
            }
        };
        let spawner = embassy::spawner();
        match diagnostics::event_task(events) {
            Ok(t) => spawner.spawn(t),
            Err(_) => fatal(-16),
        }
        match heartbeat_task() {
            Ok(t) => spawner.spawn(t),
            Err(_) => {
                diag::write(diag::OFF_TASK_RC, 0xE001);
            }
        }
        match shell_task() {
            Ok(t) => spawner.spawn(t),
            Err(_) => {
                diag::write(diag::OFF_TASK_RC, 0xE002);
            }
        }
        Line::new()
            .s("net: shell ready (")
            .s(COMMANDS)
            .s(")\r\n")
            .send();
        let _bg = bg;
        embassy::run();
    }
}
