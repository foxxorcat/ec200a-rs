//! One explicit bench connection. Only the local console picks the upstream.
use super::{Error, Line};
use core::{
    future::{Future, poll_fn},
    net::{Ipv4Addr, SocketAddrV4},
    pin::pin,
    task::Poll,
};
use ec200a_hal::net::{
    async_io::{AsyncTcpListener, AsyncTcpStream},
    netmgr::NetStats,
};
use embassy_time::{Duration, Timer, with_timeout};

const USB: Ipv4Addr = Ipv4Addr::new(192, 168, 43, 1);
const PC: Ipv4Addr = Ipv4Addr::new(192, 168, 43, 100);

pub(super) struct Route {
    port: u16,
    dst: SocketAddrV4,
}

impl Route {
    pub(super) fn parse(args: &[u8]) -> Option<Self> {
        let mut fields = core::str::from_utf8(args).ok()?.split_ascii_whitespace();
        let port = fields.next()?;
        if port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let port = port.parse().ok()?;
        let dst: SocketAddrV4 = fields.next()?.parse().ok()?;
        let ip = dst.ip();
        if fields.next().is_some()
            || port == 0
            || dst.port() == 0
            || !(1..224).contains(&ip.octets()[0])
            || ip.is_loopback()
            || ip.is_link_local()
            || ip.octets()[..3] == USB.octets()[..3]
        {
            return None;
        }
        Some(Self { port, dst })
    }

    // USB and ETH can share an IPv4 address. Refuse ambiguous snapshots.
    pub(super) fn ready(&self, s: &NetStats) -> bool {
        let usb = matches!(s.usb, Ok(Some(u)) if u.ip == USB && u.flags & 1 != 0
            && u.mask == Ipv4Addr::new(255, 255, 255, 0));
        let eth_down =
            matches!(s.eth, Ok(None)) || matches!(s.eth, Ok(Some(e)) if e.flags & 1 == 0);
        let mut online = false;
        for slot in &s.wan {
            match slot {
                Err(_) => return false,
                Ok(Some(w)) if w.ip == *self.dst.ip() => return false,
                Ok(Some(w)) if w.flags & 1 != 0 && !w.ip.is_unspecified() => online = true,
                _ => {}
            }
        }
        usb && eth_down && online
    }

    pub(super) async fn run(self) {
        let mut count = Counts::default();
        let mut stage = "bind";
        let result = self.once(&mut count, &mut stage).await;
        let line = Line::new().s("PROXY END ").s(stage);
        match result {
            Ok(reason) => line.s(reason),
            Err(Error::Timeout) => line.s(" timeout"),
            Err(e) => line.s(" err=").i(e.code()),
        }
        .s(" up=")
        .u(count.up)
        .s(" down=")
        .u(count.down)
        .s("\r\n")
        .send();
    }

    async fn once(
        &self,
        count: &mut Counts,
        stage: &mut &'static str,
    ) -> Result<&'static str, Error> {
        let mut listener = AsyncTcpListener::bind(SocketAddrV4::new(USB, self.port))?;
        listener.listen(1)?;
        *stage = "accept";
        Line::new()
            .s("PROXY listen=")
            .ip(USB)
            .s(":")
            .u(self.port.into())
            .s(" peer=")
            .ip(PC)
            .s(" dst=")
            .ip(*self.dst.ip())
            .s(":")
            .u(self.dst.port().into())
            .s(" once 30s\r\n")
            .send();
        let (mut client, peer) = with_timeout(Duration::from_secs(30), listener.accept())
            .await
            .map_err(|_| Error::Timeout)??;
        drop(listener);
        if *peer.ip() != PC {
            *stage = "peer rejected";
            return Err(Error::InvalidArg);
        }
        *stage = "connect";
        let mut server = AsyncTcpStream::connect(self.dst, 10_000).await?;
        Line::new()
            .s("PROXY connected peer=")
            .ip(*peer.ip())
            .s(":")
            .u(peer.port().into())
            .s(" relay 60s\r\n")
            .send();
        *stage = "relay";
        with_timeout(
            Duration::from_secs(60),
            relay(&mut client, &mut server, count),
        )
        .await
        .map_err(|_| Error::Timeout)?
    }
}

#[derive(Default)]
struct Counts {
    up: u32,
    down: u32,
}

// One read waiter per fd. Poll only until the first completed read, then drop
// the other wait (ReadyFuture disarms its slot) before writing on that fd.
async fn relay(
    client: &mut AsyncTcpStream,
    server: &mut AsyncTcpStream,
    count: &mut Counts,
) -> Result<&'static str, Error> {
    let mut up = [0; 1024];
    let mut down = [0; 1024];
    let mut client_eof = false;
    let mut prefer_up = true;
    let mut chunks = 0u8;
    loop {
        let (upload, n) = if client_eof {
            (false, server.read(&mut down).await?)
        } else {
            let mut a = pin!(client.read(&mut up));
            let mut b = pin!(server.read(&mut down));
            poll_fn(|cx| {
                for upload in [prefer_up, !prefer_up] {
                    let read = if upload { a.as_mut() } else { b.as_mut() };
                    if let Poll::Ready(n) = read.poll(cx) {
                        return Poll::Ready(n.map(|n| (upload, n)));
                    }
                }
                Poll::Pending
            })
            .await?
        };
        if n == 0 {
            if !upload {
                return Ok(" EOF");
            }
            // Client sent FIN. Allow a response even if the request was small.
            client_eof = true;
            continue;
        }
        prefer_up = !upload;
        let (writer, mut data, total) = if upload {
            (&mut *server, &up[..n], &mut count.up)
        } else {
            (&mut *client, &down[..n], &mut count.down)
        };
        while !data.is_empty() {
            let sent = writer.write(data).await?;
            if sent == 0 {
                return Ok(" write-zero");
            }
            *total = total.saturating_add(sent as u32);
            data = &data[sent..];
        }
        // Continuous immediate I/O must yield to the timer, heartbeat and reactor.
        chunks += 1;
        if chunks == 8 {
            Timer::after_millis(5).await;
            chunks = 0;
        }
    }
}
