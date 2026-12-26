//! Single-use bench service. Wildcard bind can include WAN interfaces.
use super::{Error, Line};
use core::net::{Ipv4Addr, SocketAddrV4};
use ec200a_hal::net::{async_io::AsyncTcpListener, embedded_io_async::Write as _};
use embassy_time::{Duration, with_timeout};

fn port(arg: &[u8]) -> Option<u16> {
    if arg == b"LAN" {
        return Some(18101);
    }
    let digits = arg.strip_prefix(b"LAN ")?;
    if digits.len() > 5 || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    core::str::from_utf8(digits)
        .ok()?
        .parse()
        .ok()
        .filter(|v| *v != 0)
}

async fn serve_once(port: u16) -> Result<SocketAddrV4, Error> {
    let mut listener = AsyncTcpListener::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port))?;
    listener.listen(1)?;
    Line::new()
        .s("LISTEN LAN 0.0.0.0:")
        .u(port.into())
        .s(" all interfaces, one connection, 30s\r\n")
        .send();
    let (mut client, peer) = listener.accept().await?;
    drop(listener);
    // Drain ordinary curl headers so close won't reset an unread request.
    // A silent nc peer also gets the banner. Never reflect untrusted bytes.
    let drain = async {
        let mut buf = [0u8; 768];
        let mut n = 0;
        while n < buf.len() {
            let got = client.read(&mut buf[n..]).await?;
            if got == 0 {
                break;
            }
            n += got;
            if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        Ok::<(), Error>(())
    };
    if let Ok(result) = with_timeout(Duration::from_millis(500), drain).await {
        result?;
    }
    let body = Line::new()
        .s("EC200A peer=")
        .ip(*peer.ip())
        .s(":")
        .u(peer.port().into())
        .s("\r\n");
    let response = Line::new()
        .s("HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\nContent-Length: ")
        .u(body.n as u32)
        .s("\r\n\r\n")
        .bytes(&body.buf[..body.n]);
    client.write_all(&response.buf[..response.n]).await?;
    Ok(peer)
}

pub(super) async fn listen(arg: &[u8]) {
    let Some(port) = port(arg) else {
        Line::new().s("ERR LISTEN LAN [1..65535]\r\n").send();
        return;
    };
    let line = Line::new().s("LISTEN LAN");
    match with_timeout(Duration::from_secs(30), serve_once(port)).await {
        Ok(Ok(peer)) => line
            .s(" OK peer=")
            .ip(*peer.ip())
            .s(":")
            .u(peer.port().into()),
        Ok(Err(e)) => line.s(" err=").i(e.code()),
        Err(_) => line.s(" timeout"),
    }
    .s("\r\n")
    .send();
}
