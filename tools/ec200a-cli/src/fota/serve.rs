//! Single-request HTTP/1.x over a fixed in-memory snapshot. No filesystem routing.
use super::Package;
use anyhow::Result;
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    time::{Duration, Instant},
};

fn serve(mut stream: TcpStream, pkg: &[u8], manifest: &[u8]) -> io::Result<()> {
    const LIMIT: Duration = Duration::from_secs(5);
    stream.set_write_timeout(Some(LIMIT))?;
    let mut buffer = [0; 8192];
    let mut used = 0;
    let start = Instant::now();
    let request = loop {
        if used == buffer.len() || start.elapsed() >= LIMIT {
            break None;
        }
        stream.set_read_timeout(Some(LIMIT.saturating_sub(start.elapsed())))?;
        let n = stream.read(&mut buffer[used..])?;
        if n == 0 {
            break None;
        }
        used += n;
        if buffer[..used].windows(4).any(|s| s == b"\r\n\r\n") {
            break std::str::from_utf8(&buffer[..used])
                .ok()
                .and_then(|s| s.split_once("\r\n"));
        }
    };
    let line = request.map_or("", |(line, _)| line);
    let mut parts = line.split(' ');
    let method = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or_default();
    let (status, mime, body): (_, _, &[u8]) =
        if !matches!(parts.next(), Some("HTTP/1.0" | "HTTP/1.1")) || parts.next().is_some() {
            ("400 Bad Request", "text/plain", b"")
        } else if !matches!(method, "GET" | "HEAD") {
            ("405 Method Not Allowed", "text/plain", b"")
        } else {
            match path {
                "/package.bin" => ("200 OK", "application/octet-stream", pkg),
                "/manifest.json" => ("200 OK", "application/json", manifest),
                _ => ("404 Not Found", "text/plain", b""),
            }
        };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nAllow: GET, HEAD\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    if method != "HEAD" {
        stream.write_all(body)?;
    }
    Ok(())
}

pub(super) fn run(package: Package, bind: SocketAddr) -> Result<()> {
    let manifest = package.json()?;
    let listener = TcpListener::bind(bind)?;
    let addr = listener.local_addr()?;
    if !addr.ip().is_loopback() {
        eprintln!("WARNING: plain HTTP without authentication, exposed beyond loopback");
    }
    println!("GET/HEAD http://{addr}/package.bin http://{addr}/manifest.json");
    io::stdout().flush()?;
    for incoming in listener.incoming() {
        if let Err(e) = serve(incoming?, &package.bytes, manifest.as_bytes()) {
            eprintln!("HTTP request failed: {e}");
        }
    }
    Ok(())
}
