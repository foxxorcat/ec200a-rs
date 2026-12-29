//! Run via python -B tools/tests/test_proxy.py. The app, reactor, fd_set packing and
//! errno handling are real. Host substitutes supply time, OS primitives,
//! console output, interface types and the OSLO ABI.
#![allow(dead_code, non_snake_case)]
extern crate self as ec200a_hal;
extern crate self as ec200a_sys;
extern crate self as embassy_time;

pub use std::time::Duration;
use std::{
    future::{Future, poll_fn},
    net::{Ipv4Addr, SocketAddrV4},
    pin::{Pin, pin},
    sync::{Arc, LazyLock, Mutex},
    task::{Context, Poll, Wake, Waker},
    thread,
    time::Instant,
};
#[path = "../../crates/ec200a-hal/src/net/async_io.rs"]
pub mod async_io;
#[path = "../../crates/ec200a-hal/src/net/datagram.rs"]
mod datagram;
#[path = "../../crates/ec200a-hal/src/net/error.rs"]
mod error;
#[path = "../../crates/ec200a-hal/src/io06.rs"]
mod io06;
#[path = "../../crates/ec200a-hal/src/net/lwip.rs"]
mod lwip;
#[path = "../../examples/net_demo/src/proxy.rs"]
mod proxy;
#[path = "../../crates/ec200a-hal/src/net/sync.rs"]
mod sync;
mod udp_mock;
use error::Error;
use lwip::init;

mod net {
    pub use crate::async_io;
    pub(crate) use crate::{error::Error, sync};
    pub mod netmgr {
        use super::super::*;
        #[derive(Clone, Copy)]
        pub struct Interface {
            pub ip: Ipv4Addr,
            pub flags: u32,
            pub mask: Ipv4Addr,
        }
        type Slot = Result<Option<Interface>, Error>;
        pub struct NetStats {
            pub usb: Slot,
            pub eth: Slot,
            pub wan: [Slot; 32],
        }
    }
}

mod os {
    use super::*;
    pub const WAIT_FOREVER_MS: u32 = u32::MAX;
    pub use std::sync::MutexGuard;
    pub struct Mutex<T>(std::sync::Mutex<T>);
    impl<T> Mutex<T> {
        pub fn new(t: T) -> Result<Self, Error> {
            Ok(Self(std::sync::Mutex::new(t)))
        }
        pub fn lock_timeout(&self, _: u32) -> Result<MutexGuard<'_, T>, Error> {
            Ok(self.0.lock().unwrap())
        }
    }
    pub struct Task;
    impl Task {
        pub fn sleep_ms(ms: u32) -> Result<(), Error> {
            thread::sleep(Duration::from_millis(ms as u64));
            Ok(())
        }
        pub fn spawn(
            cb: unsafe extern "C" fn(usize),
            a: usize,
            _: u32,
            _: u32,
            _: &[u8],
        ) -> Result<thread::JoinHandle<()>, Error> {
            Ok(thread::spawn(move || unsafe { cb(a) }))
        }
    }
    pub fn systicks() -> u32 {
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);
        (START.elapsed().as_millis() / 5) as u32
    }
}

pub struct Timer(Instant);
impl Timer {
    pub fn after_millis(ms: u64) -> Self {
        Self(Instant::now() + Duration::from_millis(ms))
    }
}
impl Future for Timer {
    type Output = ();
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if Instant::now() >= self.0 {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}
async fn with_timeout<T>(d: Duration, f: impl Future<Output = T>) -> Result<T, ()> {
    let mut f = pin!(f);
    let ms = match (model().case, d.as_secs()) {
        ("accept timeout", 30) | ("relay_timeout", 60) => 150,
        _ => 3000,
    };
    let deadline = Instant::now() + Duration::from_millis(ms);
    poll_fn(|cx| {
        if Instant::now() >= deadline {
            Poll::Ready(Err(()))
        } else {
            f.as_mut().poll(cx).map(Ok)
        }
    })
    .await
}
struct Notify(thread::Thread);
impl Wake for Notify {
    fn wake(self: Arc<Self>) {
        self.0.unpark()
    }
}
fn run(f: impl Future<Output = ()>) {
    let w = Waker::from(Arc::new(Notify(thread::current())));
    let mut cx = Context::from_waker(&w);
    let mut f = pin!(f);
    let t = Instant::now();
    while f.as_mut().poll(&mut cx).is_pending() {
        assert!(t.elapsed().as_secs() < 5);
        thread::park_timeout(Duration::from_millis(10));
    }
}
struct Line(String);
impl Line {
    fn new() -> Self {
        Self(String::new())
    }
    fn s(&mut self, v: &str) -> &mut Self {
        self.0.push_str(v);
        self
    }
    fn u(&mut self, v: u32) -> &mut Self {
        self.s(&v.to_string())
    }
    fn i(&mut self, v: i32) -> &mut Self {
        self.s(&v.to_string())
    }
    fn reading(&mut self, v: Option<i32>) -> &mut Self {
        match v {
            Some(n) => self.i(n),
            None => self.s("n/a"),
        }
    }
    fn ip(&mut self, v: Ipv4Addr) -> &mut Self {
        self.s(&v.to_string())
    }
    fn send(&self) {
        assert!(self.0.len() <= 256);
        model().last.clone_from(&self.0);
    }
}

// Nonconsecutive fds in different bitmap bytes. Slot 0 never arms after accept.
const LISTEN: i32 = 0;
const CLIENT: i32 = 9;
const UP: i32 = 23;
const BOTH: u32 = (1 << CLIENT) | (1 << UP);
#[derive(Default)]
struct Model {
    case: &'static str,
    last: String,
    errno: i32,
    open: u32,
    port: u16,
    dual: bool,
    syn_seen: bool,
    checked: bool,
    sent: u32,
    fin: u32,
    would_block: u32,
    written: [usize; 24],
}
impl Model {
    fn fail(&mut self, e: i32) -> i32 {
        self.errno = e;
        -1
    }
    fn readable(&self, fd: i32) -> bool {
        // Force two simultaneous read waits. The other peer requires FIN
        // before responding, even if its read was cancelled for a short write.
        let first = if self.case == "client_eof" {
            UP
        } else {
            CLIENT
        };
        self.dual && self.case != "relay_timeout" && (fd == first || self.fin & (1 << fd) != 0)
    }
    fn open(&mut self, fd: i32) -> i32 {
        assert_eq!(self.open & (1 << fd), 0);
        self.open |= 1 << fd;
        fd
    }
}
fn model() -> std::sync::MutexGuard<'static, Model> {
    static STATE: LazyLock<Mutex<Model>> = LazyLock::new(Default::default);
    STATE.lock().unwrap()
}

mod ffi {
    use super::*;
    pub unsafe fn ql_get_soc_errno() -> i32 {
        let mut m = model();
        if m.case == "udp" {
            return std::mem::replace(&mut m.errno, 11);
        }
        m.errno
    }
    pub unsafe fn lwip_socket(_: i32, _: i32, _: i32) -> i32 {
        let mut m = model();
        let fd = if m.case == "udp_slots" {
            m.open.trailing_ones() as i32
        } else if m.open == 0 {
            LISTEN
        } else {
            UP
        };
        m.open(fd)
    }
    pub unsafe fn lwip_fcntl(_: i32, cmd: i32, arg: i32) -> i32 {
        assert_eq!((cmd, arg), (4, 1));
        0
    }
    pub unsafe fn lwip_bind(_: i32, addr: *const u8, len: u32) -> i32 {
        assert_eq!((len, addr as usize % 4), (16, 0));
        let sa = unsafe { addr.cast::<[u8; 16]>().read() };
        assert_eq!(&sa[..8], &[16, 2, 0x46, 0xb7, 192, 168, 43, 1]);
        0
    }
    pub unsafe fn lwip_listen(fd: i32, n: i32) -> i32 {
        assert_eq!((fd, n), (LISTEN, 1));
        0
    }
    pub unsafe fn lwip_close(fd: i32) -> i32 {
        let mut m = model();
        assert_ne!(m.open & (1 << fd), 0);
        m.open &= !(1 << fd);
        // OSLO 0x0663AC54. Windows TCP does not implement this quirk.
        if fd == LISTEN && m.open & (1 << CLIENT) != 0 {
            m.port = 0;
        }
        0
    }
    fn addr(out: *mut u8, len: *mut u32, ip: [u8; 4], port: u16) {
        let sa = datagram::SockAddr::new(SocketAddrV4::new(ip.into(), port)).0;
        unsafe {
            assert_eq!(*len, 16);
            out.copy_from_nonoverlapping(sa.as_ptr(), 16);
        }
    }
    pub unsafe fn lwip_accept(_: i32, out: *mut u8, len: *mut u32) -> i32 {
        let mut m = model();
        if m.case == "accept timeout" {
            return m.fail(11);
        }
        let pc = if m.case == "peer rejected" { 101 } else { 100 };
        addr(out, len, [192, 168, 43, pc], 51730);
        m.port = 18103;
        m.open(CLIENT)
    }
    pub unsafe fn lwip_connect(fd: i32, _: *const u8, _: u32) -> i32 {
        assert_eq!(fd, UP);
        model().fail(115)
    }
    pub unsafe fn lwip_getTcpState(_: i32) -> i32 {
        let mut m = model();
        if m.syn_seen {
            4
        } else {
            m.syn_seen = true;
            2 // First readiness was premature. SO_ERROR must remain unread.
        }
    }
    pub unsafe fn lwip_getsockopt(
        fd: i32,
        level: i32,
        key: i32,
        out: *mut u8,
        len: *mut u32,
    ) -> i32 {
        assert_eq!((fd, level, key, unsafe { *len }), (UP, 0xfff, 0x1007, 4));
        let mut m = model();
        assert!(m.syn_seen && !m.checked);
        m.checked = true;
        let value = if m.case == "upstream_connect_err" {
            111
        } else {
            0
        };
        unsafe { out.cast::<i32>().write(value) };
        0
    }
    pub unsafe fn lwip_getsockname(fd: i32, out: *mut u8, len: *mut u32) -> i32 {
        assert_eq!(fd, UP);
        addr(out, len, [198, 51, 100, 13], 40001);
        0
    }
    pub unsafe fn lwip_select(max: i32, r: *mut u8, w: *mut u8, x: *mut u8, _: *mut u8) -> i32 {
        let mut m = model();
        let bits = |p: *mut u8| unsafe { u32::from_le(p.cast::<u32>().read_unaligned()) };
        if m.case == "udp" && w.is_null() && x.is_null() {
            assert_eq!(bits(r), 1 << LISTEN);
            return i32::from(udp_mock::ready());
        }
        let (reads, writes) = (bits(r), bits(w));
        assert_eq!(bits(x), writes);
        assert_eq!(max, (32 - (reads | writes).leading_zeros()) as i32);
        m.dual |= reads == BOTH;
        let mut ready = 0u32;
        for fd in [CLIENT, UP] {
            if m.readable(fd) {
                ready |= 1 << fd
            }
        }
        if m.case == "udp" && udp_mock::ready() {
            ready |= 1 << LISTEN;
        }
        ready &= reads;
        unsafe {
            r.cast::<u32>().write_unaligned(ready.to_le());
            if m.case == "upstream_connect_err" {
                w.cast::<u32>().write_unaligned(0); // exception set alone must wake connect
            } else {
                x.cast::<u32>().write_unaligned(0);
            }
        }
        (ready.count_ones() + writes.count_ones()) as i32
    }
    pub unsafe fn lwip_recv(fd: i32, buf: *mut u8, len: u32, _: i32) -> i32 {
        let mut m = model();
        if !m.readable(fd) {
            return m.fail(11);
        }
        if m.port == 0
            || matches!(
                (fd, m.case),
                (CLIENT, "client_read_err") | (UP, "up_read_err")
            )
        {
            return m.fail(104);
        }
        if m.sent & (1 << fd) != 0 {
            return 0;
        }
        m.sent |= 1 << fd;
        let n = if fd == CLIENT { 37 } else { 892 };
        assert!(len >= n);
        unsafe { buf.write_bytes(fd as u8, n as usize) };
        n as i32
    }
    pub unsafe fn lwip_send(fd: i32, buf: *const u8, len: u32, _: i32) -> i32 {
        let mut m = model();
        let bit = 1 << fd;
        assert_eq!(m.fin & bit, 0);
        if m.would_block & bit == 0 {
            m.would_block |= bit;
            return m.fail(11);
        }
        if matches!(
            (fd, m.case),
            (CLIENT, "client_write_err") | (UP, "up_write_err")
        ) {
            return m.fail(104);
        }
        if m.case == "zero write" {
            return 0;
        }
        let n = len.min(17) as usize;
        let src = if fd == CLIENT { UP } else { CLIENT };
        assert!(
            unsafe { std::slice::from_raw_parts(buf, n) }
                .iter()
                .all(|&b| b == src as u8)
        );
        m.written[fd as usize] += n;
        n as i32
    }
    pub unsafe fn lwip_shutdown(fd: i32, how: i32) -> i32 {
        let mut m = model();
        assert_eq!(how, 1);
        assert_eq!(m.fin & (1 << fd), 0);
        assert_eq!(m.written[fd as usize], if fd == CLIENT { 892 } else { 37 });
        m.fin |= 1 << fd;
        0
    }
    pub use crate::udp_mock::{lwip_ioctl, lwip_recvfrom, lwip_sendto};
    // Unused DNS paths are discarded by the host linker.
    unsafe extern "C" {
        pub fn lwip_getaddrinfo(h: *const u8, s: *const u8, i: *const u8, r: *mut *mut u8) -> i32;
        pub fn lwip_getaddrinfo_with_pcid(
            h: *const u8,
            s: *const u8,
            i: *const u8,
            r: *mut *mut u8,
            p: u8,
        ) -> i32;
        pub fn lwip_freeaddrinfo(a: *mut u8);
        pub fn netif_get_default_nw() -> *mut u8;
    }
}

fn sync_trait_io() {
    use embedded_io_06::{Read, Write};
    *model() = Model {
        case: "sync trait IO",
        dual: true,
        ..Default::default()
    };
    let mut listener =
        sync::TcpListener::bind(SocketAddrV4::new([192, 168, 43, 1].into(), 18103)).unwrap();
    listener.listen(1).unwrap();
    let (mut child, _) = listener.accept().unwrap();
    let mut buf = [0; 128];
    assert_eq!(Read::read(&mut child, &mut buf), Ok(37));
    assert_eq!(embedded_io::Read::read(&mut child, &mut buf), Ok(0));
    child.set_write_timeout(Some(0));
    let bytes = [UP as u8; 32];
    assert_eq!(Write::write(&mut child, &bytes), Err(Error::WouldBlock));
    assert_eq!(Write::write(&mut child, &bytes), Ok(17));
    Write::flush(&mut child).unwrap();
    drop(child);
    drop(listener);
    assert_eq!(model().open, 0);
    println!("PASS: TCP sync 0.6/0.7, short read, EOF, WouldBlock, short write and flush");
}

async fn trait_io() {
    use embedded_io_async::{Read, Write};
    *model() = Model {
        case: "trait IO",
        dual: true,
        ..Default::default()
    };
    let mut listener =
        async_io::AsyncTcpListener::bind(SocketAddrV4::new([192, 168, 43, 1].into(), 18103))
            .unwrap();
    listener.listen(1).unwrap();
    let (mut child, _) = listener.accept().await.unwrap();
    let mut bytes = [0; 128];
    assert_eq!(Read::read(&mut child, &mut []).await, Ok(0));
    assert_eq!(Write::write(&mut child, &[]).await, Ok(0));
    assert_eq!(model().would_block, 0);
    assert_eq!(Read::read(&mut child, &mut bytes).await, Ok(37));
    assert_eq!(
        embedded_io_async_06::Read::read(&mut child, &mut bytes).await,
        Ok(0)
    ); // FIN
    // First attempt gets EAGAIN. After a reactor wake, only 17 bytes fit.
    assert_eq!(
        embedded_io_async_06::Write::write(&mut child, &[UP as u8; 32]).await,
        Ok(17)
    );
    embedded_io_async_06::Write::flush(&mut child)
        .await
        .unwrap();
    Write::flush(&mut child).await.unwrap();
    assert_eq!(model().written[CLIENT as usize], 17);
    assert_eq!(model().fin, 0);
    model().case = "zero write";
    let error = Write::write_all(&mut child, &[1]).await.unwrap_err();
    assert_eq!(
        embedded_io::Error::kind(&error),
        embedded_io::ErrorKind::WriteZero
    );
    use embedded_io_06::ErrorKind as Kind;
    for (e, expected) in [
        (error, Kind::WriteZero),
        (Error::Timeout, Kind::TimedOut),
        (Error::Socket(111), Kind::ConnectionRefused),
        (Error::Socket(104), Kind::ConnectionReset),
        (Error::NotInitialized, Kind::NotConnected),
        (Error::Os(12), Kind::OutOfMemory),
        (Error::WouldBlock, Kind::Other),
    ] {
        assert_eq!(embedded_io_06::Error::kind(&e), expected);
    }
    drop(child);
    drop(listener);
    assert_eq!(model().open, 0);
    println!("PASS: TCP async 0.6/0.7, short read, EOF, EAGAIN, short write, flush and WriteZero");
}

fn udp_sockets() {
    *model() = Model {
        case: "udp",
        errno: 11,
        ..Default::default()
    };
    let bind = "192.168.43.1:18103".parse().unwrap();
    let a = "192.0.2.1:4660".parse().unwrap();
    let b = "192.0.2.2:53".parse().unwrap();
    let mut buf = [0; 3];
    {
        let mut udp = sync::UdpSocket::bind_addr(bind).unwrap();
        udp.set_read_timeout(Some(0));
        model().errno = 4; // EINTR, then EAGAIN
        assert_eq!(udp.recv_from(&mut buf), Err(Error::WouldBlock));
        udp.set_read_timeout(Some(10));
        assert_eq!(udp.recv_from(&mut buf), Err(Error::Timeout));
        *udp_mock::SHORT_SEND.lock().unwrap() = true;
        assert_eq!(udp.send_to(b"abc", a), Err(Error::DatagramDesync));
        *udp_mock::SHORT_SEND.lock().unwrap() = false;
        assert_eq!(udp.send_to(b"abc", a), Ok(3));
        udp_mock::enqueue(a, &[0; 257]);
        udp_mock::enqueue(b, b"def");
        assert_eq!(udp.recv_from(&mut buf), Err(Error::DatagramTooLarge(257)));
        assert_eq!(udp.recv_from(&mut buf), Ok((3, b)));
        assert_eq!(&buf, b"def");
    }
    run(async {
        let mut udp = async_io::AsyncUdpSocket::bind_addr(bind).unwrap();
        {
            let mut first = pin!(udp.recv_from(&mut buf));
            assert!(
                first
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
                    .is_pending()
            );
        }
        assert_eq!(
            udp.send_to(&[0; 65508], a).await,
            Err(Error::DatagramTooLarge(65508))
        );
        {
            let mut second = pin!(udp.recv_from(&mut buf));
            poll_fn(|cx| {
                assert!(second.as_mut().poll(cx).is_pending());
                udp_mock::enqueue(a, &[0; 256]);
                udp_mock::enqueue(b, b"");
                udp_mock::enqueue(a, b"end");
                Poll::Ready(())
            })
            .await;
            assert_eq!(second.await, Err(Error::DatagramTooLarge(256)));
        }
        assert_eq!(udp.recv_from(&mut buf).await, Ok((0, b)));
        assert_eq!(udp.recv_from(&mut buf).await, Ok((3, a)));
        assert_eq!(&buf, b"end");
    });
    assert_eq!(model().open, 0);
    model().case = "udp_slots";
    let mut sockets = Vec::new();
    for _ in 0..async_io::MAX_SLOTS {
        sockets.push(async_io::AsyncUdpSocket::bind_addr(bind).unwrap());
    }
    assert!(matches!(
        async_io::AsyncUdpSocket::bind_addr(bind),
        Err(Error::NoSlot)
    ));
    sockets.pop();
    drop(async_io::AsyncUdpSocket::bind_addr(bind).unwrap());
    drop(sockets);
    assert_eq!(model().open, 0);
    println!("PASS: UDP packet boundaries and cancelled read recovery, timeout and slot limits");
}

fn main() {
    async_io::init().unwrap();
    sync_trait_io();
    run(trait_io());
    udp_sockets();
    for case in [
        "up_eof",
        "client_eof",
        "accept timeout",
        "peer rejected",
        "upstream_connect_err",
        "relay_timeout",
        "client_read_err",
        "up_write_err",
        "up_read_err",
        "client_write_err",
        "up_eof",
    ] {
        *model() = Model {
            case,
            ..Default::default()
        };
        run(proxy::Route::parse(b"18103 192.0.2.4:80").unwrap().run());
        let m = model();
        println!("{}", m.last.trim());
        assert_eq!(m.open, 0);
        if case != "accept timeout" {
            assert_eq!(m.port, 18103, "listener closed before child")
        }
        assert!(m.last.starts_with(&format!("PROXY END {case} ")));
        assert_eq!(
            m.checked,
            !matches!(case, "accept timeout" | "peer rejected")
        );
        if case.ends_with("_eof") {
            assert!(m.dual);
            assert_eq!(m.fin, BOTH);
            assert_eq!(m.would_block, BOTH);
            assert!(
                m.last
                    .contains("up=37 down=892 err=n/a errno=n/a up_local=198.51.100.13:40001")
            );
        } else if case == "upstream_connect_err" {
            assert!(m.last.contains("err=111 errno=111"));
        } else if case.ends_with("_err") {
            assert!(m.last.contains("err=104 errno=104"));
        }
    }
    println!("PASS: listener lifetime, fd sets, both FIN orders, retry, cancellation and errors");
}
