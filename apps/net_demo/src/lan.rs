//! Single-use bench service. Wildcard bind can include WAN interfaces.
use super::{Error, Line};
use core::net::{Ipv4Addr, SocketAddrV4};
use ec200a_hal::net::{
    async_io::AsyncTcpListener,
    embedded_io_async::{Read, Write as _},
};
use embassy_time::{Duration, Timer, with_timeout};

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

// Only the embedded-io-async contract is needed to read the request.
async fn drain_headers(client: &mut impl Read<Error = Error>) -> Result<bool, Error> {
    // Drain ordinary curl headers so close won't reset an unread request.
    // A silent nc peer also gets the banner. Never reflect untrusted bytes.
    let mut buf = [0u8; 768];
    let mut n = 0;
    while n < buf.len() {
        let got = client.read(&mut buf[n..]).await?;
        if got == 0 {
            return Ok(true);
        }
        n += got;
        if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    Ok(false)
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
    // The accepted stream borrows the listener until its final close.
    let eof = with_timeout(Duration::from_millis(500), drain_headers(&mut client))
        .await
        .unwrap_or(Ok(false))?;
    let mut body = Line::new();
    body.s("EC200A peer=")
        .ip(*peer.ip())
        .s(":")
        .u(peer.port().into())
        .s("\r\n");
    let mut response = Line::new();
    response
        .s("HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\nContent-Length: ")
        .u(body.n as u32)
        .s("\r\n\r\n")
        .bytes(&body.buf[..body.n]);
    client.write_all(&response.buf[..response.n]).await?;
    client.shutdown_write()?;
    // Give the peer time to ACK the response and finish its half. Keep the
    // wait bounded for silent nc clients and the listener alive throughout.
    if !eof {
        let mut tail = [0; 128];
        let _ = with_timeout(Duration::from_millis(750), async {
            for _ in 0..8 {
                if !matches!(client.read(&mut tail).await, Ok(1..)) {
                    break;
                }
            }
        })
        .await;
    }
    drop(client);
    Timer::after_millis(100).await;
    drop(listener);
    Ok(peer)
}

pub(super) async fn listen(arg: &[u8]) {
    let Some(port) = port(arg) else {
        Line::new().s("ERR LISTEN LAN [1..65535]\r\n").send();
        return;
    };
    let mut line = Line::new();
    line.s("LISTEN LAN");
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
