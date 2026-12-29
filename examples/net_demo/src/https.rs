//! Both clients run on net_bg. Only network readiness waits are asynchronous
//! in OSLO TLS. Certificate parsing and handshake CPU work stay off rust_main.
use super::{
    Error, Line, NetState, REQ_MAX, RESP_MAX, build_request, elapsed_ms_since, first_line_len, sync,
};
use core::net::SocketAddrV4;
use ec200a_hal::net::async_io::AsyncTcpStream;
use ec200a_hal::net::embedded_io::{Read as _, Write as _};
use ec200a_hal::net::embedded_io_async::{Read as _, Write as _};
use ec200a_hal::net::tls::{AsyncTlsStream, TlsStream, TlsWorkspace, Verification, oslo_free_heap};
use ec200a_hal::os::block_on::block_on_static;
use embassy_time::{Duration, with_timeout};

// Public demo roots only. A deployment should provision its own trust set.
const DEMO_CA: &core::ffi::CStr = match core::ffi::CStr::from_bytes_with_nul(
    concat!(include_str!("demo-roots.pem"), "\0").as_bytes(),
) {
    Ok(ca) => ca,
    Err(_) => panic!("invalid demo CA data"),
};

pub(super) enum Mode {
    Verified,
    Async,
    Insecure,
}

fn status_line(data: &[u8]) -> Result<usize, Error> {
    let end = first_line_len(data);
    // Never reflect terminal escapes from a remote status line.
    if data.starts_with(b"HTTP/") && data[..end].iter().all(|b| (32..=126).contains(b)) {
        Ok(end)
    } else {
        Err(Error::InvalidArg)
    }
}

// Keep the socket and the borrow of the shared TLS workspace in this inner scope so
// the outer job can sample the heap *after* Drop even on early errors.
#[inline(never)]
fn https_get(
    ws: &mut TlsWorkspace,
    host: &[u8],
    out: &mut [u8],
    verification: Verification<'_>,
) -> Result<usize, Error> {
    let name = core::str::from_utf8(host).map_err(|_| Error::InvalidArg)?;
    let ip = sync::resolve_v4(name)?;
    let socket = sync::TcpStream::connect(SocketAddrV4::new(ip, 443), 8_000)?;
    let mut tls = TlsStream::connect(socket, ws, name, verification, 15_000)?;
    let mut request = [0; REQ_MAX];
    let n = build_request(host, &mut request);
    if n == 0 {
        return Err(Error::InvalidArg);
    }
    tls.write_all(&request[..n])?;
    let mut used = 0;
    let start = ec200a_hal::os::systicks();
    while used < out.len() {
        let remaining = 15_000u32.saturating_sub(elapsed_ms_since(start));
        if remaining == 0 {
            return Err(Error::Timeout);
        }
        tls.set_timeout_ms(remaining)?;
        let n = tls.read(&mut out[used..])?;
        if elapsed_ms_since(start) >= 15_000 {
            return Err(Error::Timeout);
        }
        if n == 0 {
            break;
        }
        used += n;
        if out[..used].contains(&b'\n') {
            return status_line(&out[..used]);
        }
    }
    Err(Error::InvalidArg)
}

async fn async_get(ws: &mut TlsWorkspace, host: &[u8], out: &mut [u8]) -> Result<usize, Error> {
    let name = core::str::from_utf8(host).map_err(|_| Error::InvalidArg)?;
    let ip = sync::resolve_v4(name)?;
    let socket = AsyncTcpStream::connect(SocketAddrV4::new(ip, 443), 8_000).await?;
    let mut tls =
        AsyncTlsStream::connect(socket, ws, name, Verification::Pem(DEMO_CA), 15_000).await?;
    let mut request = [0; REQ_MAX];
    let n = build_request(host, &mut request);
    if n == 0 {
        return Err(Error::InvalidArg);
    }
    // Bound the entire status line even if a peer trickles bytes. Dropping
    // this future on expiry also retires the socket and its reactor slot.
    let exchange = async {
        tls.write_all(&request[..n]).await?;
        let mut used = 0;
        while used < out.len() {
            let n = tls.read(&mut out[used..]).await?;
            if n == 0 {
                break;
            }
            used += n;
            if out[..used].contains(&b'\n') {
                return status_line(&out[..used]);
            }
        }
        Err(Error::InvalidArg)
    };
    with_timeout(Duration::from_secs(15), exchange)
        .await
        .map_err(|_| Error::Timeout)?
}

fn verify_error(line: &mut Line, flags: u32) -> &mut Line {
    line.s(" verify_flags=0x").hex(flags);
    if flags == u32::MAX {
        return line.s(" unavailable");
    }
    // Always retain the complete raw mask, even if the labels won't all fit.
    for (bit, label) in [
        (0x08, " BADCERT_NOT_TRUSTED"),
        (0x01, " EXPIRED"),
        (0x02, " REVOKED"),
        (0x04, " CN_MISMATCH"),
        (0x200, " FUTURE"),
        (0x4000, " BAD_MD"),
        (0x8000, " BAD_PK"),
        (0x10000, " BAD_KEY"),
        (0x800, " KEY_USAGE"),
        (0x1000, " EXT_KEY_USAGE"),
        (0x40, " MISSING"),
        (0x80, " SKIP_VERIFY"),
    ] {
        if flags & bit != 0 && line.n + label.len() + 2 <= RESP_MAX {
            line.s(label);
        }
    }
    line
}

#[inline(never)]
pub(super) fn run_https<'a>(
    line: &'a mut Line,
    st: &'static NetState,
    ws: &mut TlsWorkspace,
    host: &[u8],
    mode: Mode,
) -> &'a mut Line {
    let mut response = [0; RESP_MAX];
    let before = oslo_free_heap();
    let result = match mode {
        Mode::Verified => https_get(ws, host, &mut response, Verification::Pem(DEMO_CA)),
        Mode::Insecure => https_get(
            ws,
            host,
            &mut response,
            Verification::InsecureSkipVerification,
        ),
        Mode::Async => match &st.tls_wake {
            Ok(sem) => block_on_static(sem, async_get(ws, host, &mut response)),
            Err(e) => Err(Error::Os(e.code())),
        },
    };
    let after = oslo_free_heap();
    let line = line
        .s(match mode {
            Mode::Verified => "HTTPS ",
            Mode::Async => "HTTPS_ASYNC ",
            Mode::Insecure => "HTTPS_INSECURE ",
        })
        .bytes(host)
        .s(":443 heap_before=")
        .u(before)
        .s(" heap_after=")
        .u(after);
    match result {
        Ok(n) => line
            .s(match mode {
                Mode::Insecure => " TLS1.2 UNVERIFIED ",
                _ => " TLS1.2 verified ",
            })
            .bytes(&response[..n.min(72)]),
        Err(e) => {
            let line = line.s(" err=").i(e.code());
            if let Error::TlsVerify(flags) = e {
                verify_error(line, flags)
            } else {
                line
            }
        }
    }
}
