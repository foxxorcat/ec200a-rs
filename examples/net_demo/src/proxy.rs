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
        let mut report = Report::default();
        let result = self.once(&mut report).await;
        let (stage, error) = match result {
            Ok(stage) => (stage, None),
            Err((stage, error)) => (stage, Some(error)),
        };
        let mut line = Line::new();
        let line = line
            .s("PROXY END ")
            .s(stage)
            .s(" up=")
            .u(report.up)
            .s(" down=")
            .u(report.down)
            .s(" err=")
            .reading(error.map(Error::code))
            .s(" errno=")
            .reading(match error {
                Some(Error::Socket(e)) => Some(e),
                _ => None,
            });
        report.source(line).s("\r\n").send();
        // Allow port3 to drain before the shell consumes the next command.
        Timer::after_millis(100).await;
    }

    async fn once(&self, report: &mut Report) -> Outcome {
        let mut listener = AsyncTcpListener::bind(SocketAddrV4::new(USB, self.port))
            .map_err(|e| ("bind_err", e))?;
        listener.listen(1).map_err(|e| ("listen_err", e))?;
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
            .map_err(|_| ("accept timeout", Error::Timeout))?
            .map_err(|e| ("accept_err", e))?;
        // The accepted stream holds the listener borrow even on early returns.
        if *peer.ip() != PC {
            return Err(("peer rejected", Error::InvalidArg));
        }
        Line::new()
            .s("PROXY accepted peer=")
            .ip(*peer.ip())
            .s(":")
            .u(peer.port().into())
            .s(" upstream connect 10s\r\n")
            .send();
        let mut server = AsyncTcpStream::connect(self.dst, 10_000)
            .await
            .map_err(|e| ("upstream_connect_err", e))?;
        report.local = Some(server.local_addr());
        report
            .source(
                Line::new()
                    .s("PROXY connected peer=")
                    .ip(*peer.ip())
                    .s(":")
                    .u(peer.port().into()),
            )
            .s(" relay 60s\r\n")
            .send();
        let result = with_timeout(
            Duration::from_secs(60),
            relay(&mut client, &mut server, report),
        )
        .await
        .unwrap_or(Err(("relay_timeout", Error::Timeout)));
        drop(server);
        drop(client);
        // Keep the port intact for a final USB ACK even on client-first FIN.
        Timer::after_millis(100).await;
        drop(listener);
        result
    }
}

type Outcome = Result<&'static str, (&'static str, Error)>;

#[derive(Default)]
struct Report {
    up: u32,
    down: u32,
    local: Option<Result<SocketAddrV4, Error>>,
}

impl Report {
    fn source<'a>(&self, line: &'a mut Line) -> &'a mut Line {
        let line = line.s(" up_local=");
        match self.local {
            Some(Ok(addr)) => line.ip(*addr.ip()).s(":").u(addr.port().into()),
            Some(Err(e)) => line.s("n/a getsockname_err=").i(e.code()),
            None => line.s("n/a"),
        }
    }
}

// One read waiter per fd. Drop the losing wait (and invalidate its select
// snapshot) before using that fd for a write or SHUT_WR.
async fn relay<'listener>(
    client: &mut AsyncTcpStream<'listener>,
    server: &mut AsyncTcpStream<'listener>,
    report: &mut Report,
) -> Outcome {
    let mut up = [0; 1024];
    let mut down = [0; 1024];
    let mut client_eof = false;
    let mut up_eof = false;
    let mut prefer_up = true;
    let mut chunks = 0u8;
    loop {
        let (upload, read) = if client_eof {
            (false, server.read(&mut down).await)
        } else if up_eof {
            (true, client.read(&mut up).await)
        } else {
            let mut a = pin!(client.read(&mut up));
            let mut b = pin!(server.read(&mut down));
            poll_fn(|cx| {
                for upload in [prefer_up, !prefer_up] {
                    let read = if upload { a.as_mut() } else { b.as_mut() };
                    if let Poll::Ready(n) = read.poll(cx) {
                        return Poll::Ready((upload, n));
                    }
                }
                Poll::Pending
            })
            .await
        };
        let n = read.map_err(|e| {
            (
                if upload {
                    "client_read_err"
                } else {
                    "up_read_err"
                },
                e,
            )
        })?;
        let (writer, mut data, total, write_err) = if upload {
            (&mut *server, &up[..n], &mut report.up, "up_write_err")
        } else {
            (
                &mut *client,
                &down[..n],
                &mut report.down,
                "client_write_err",
            )
        };
        if n == 0 {
            let reason = if upload {
                client_eof = true;
                "client_eof"
            } else {
                up_eof = true;
                "up_eof"
            };
            Line::new()
                .s("PROXY FIN ")
                .s(reason)
                .s(" -> SHUT_WR\r\n")
                .send();
            writer.shutdown_write().map_err(|e| (write_err, e))?;
            if client_eof && up_eof {
                return Ok(reason);
            }
            continue;
        }
        prefer_up = !upload;
        if *total == 0 {
            Line::new()
                .s(if upload {
                    "PROXY first client_read="
                } else {
                    "PROXY first up_read="
                })
                .u(n as u32)
                .s("\r\n")
                .send();
        }
        while !data.is_empty() {
            let sent = writer.write(data).await.map_err(|e| (write_err, e))?;
            if sent == 0 {
                return Ok(if upload {
                    "up_write_err write-zero"
                } else {
                    "client_write_err write-zero"
                });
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
