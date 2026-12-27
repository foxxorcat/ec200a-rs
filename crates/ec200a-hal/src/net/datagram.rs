//! BETA0905 UDP keeps a short read's remainder in sock+4/+8. See net_abi.md.
use super::error::Error;
use super::lwip::{errno, guard};
use core::net::{Ipv4Addr, SocketAddrV4};
use ec200a_sys::ffi::{lwip_ioctl, lwip_recvfrom, lwip_sendto};

const MSG_PEEK: i32 = 1;
const FIONREAD: u32 = 0x4004_667f;
const MAX_PAYLOAD: usize = 65535 - 20 - 8;

/// BSD sockaddr_in. OSLO checks pointer alignment in bind and sendto.
#[repr(C, align(4))]
#[derive(Default)]
pub(super) struct SockAddr(pub(super) [u8; 16]);

impl SockAddr {
    pub(super) fn new(addr: SocketAddrV4) -> Self {
        let mut sa = Self::default();
        sa.0[..2].copy_from_slice(&[16, 2]);
        sa.0[2..4].copy_from_slice(&addr.port().to_be_bytes());
        sa.0[4..8].copy_from_slice(&addr.ip().octets());
        sa
    }

    pub(super) fn decode(&self, len: u32) -> Option<SocketAddrV4> {
        let a = &self.0;
        if len != 16 || a[..2] != [16, 2] {
            return None;
        }
        let ip = Ipv4Addr::new(a[4], a[5], a[6], a[7]);
        Some(SocketAddrV4::new(ip, u16::from_be_bytes([a[2], a[3]])))
    }
}

pub(super) fn send(fd: i32, buf: &[u8], remote: SocketAddrV4) -> Result<usize, Error> {
    if buf.len() > MAX_PAYLOAD {
        return Err(Error::DatagramTooLarge(buf.len()));
    }
    let sa = SockAddr::new(remote);
    let _g = guard()?;
    let n = unsafe { lwip_sendto(fd, buf.as_ptr(), buf.len() as u32, 0, sa.0.as_ptr(), 16) };
    if n < 0 {
        Err(Error::Socket(errno()))
    } else if n as usize != buf.len() {
        Err(Error::DatagramDesync)
    } else {
        Ok(buf.len())
    }
}

// Caller holds the lwIP mutex. Every read uses fresh address storage.
fn read(fd: i32, buf: &mut [u8], flags: i32) -> Result<(usize, SocketAddrV4), Error> {
    let mut from = SockAddr::default();
    let mut len = 16;
    // SAFETY: at most u16::MAX bytes, writable through the synchronous call.
    let n = unsafe {
        lwip_recvfrom(
            fd,
            buf.as_mut_ptr(),
            buf.len() as u32,
            flags,
            from.0.as_mut_ptr(),
            &mut len,
        )
    };
    if n < 0 {
        return Err(Error::Socket(errno()));
    }
    Ok((n as usize, from.decode(len).ok_or(Error::DatagramDesync)?))
}

fn peek(fd: i32) -> Result<(usize, SocketAddrV4), Error> {
    let _g = guard()?;
    // FIONREAD alone cannot distinguish EAGAIN from an empty datagram.
    // PEEK caches the first packet without advancing its offset (0x065FCE38).
    let (n, peer) = read(fd, &mut [0], MSG_PEEK)?;
    let mut size = 0u32;
    if unsafe { lwip_ioctl(fd, FIONREAD, (&raw mut size).cast()) } != 0 {
        return Err(Error::Socket(errno()));
    }
    if size > u16::MAX as u32 || n != size.min(1) as usize {
        return Err(Error::DatagramDesync);
    }
    Ok((size as usize, peer))
}

// Exclusive fd ownership spans peek and consumption. Release the global lock
// between chunks. Never await or retry once consumption has begun.
fn consume(fd: i32, peer: SocketAddrV4, buf: &mut [u8]) -> Result<(), Error> {
    let _g = guard()?;
    let expected = buf.len();
    let mut byte = [0];
    let dst = if expected == 0 { &mut byte[..] } else { buf };
    if read(fd, dst, 0)? != (expected, peer) {
        return Err(Error::DatagramDesync);
    }
    Ok(())
}

#[inline(never)]
fn discard(fd: i32, peer: SocketAddrV4, mut left: usize) -> Result<(), Error> {
    let mut scratch = [0; 128];
    while left != 0 {
        let n = left.min(scratch.len());
        consume(fd, peer, &mut scratch[..n])?;
        left -= n;
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Receiver {
    desynced: bool,
}

impl Receiver {
    pub(super) fn receive(
        &mut self,
        fd: i32,
        buf: &mut [u8],
    ) -> Result<(usize, SocketAddrV4), Error> {
        if self.desynced {
            return Err(Error::DatagramDesync);
        }
        let (size, peer) = match peek(fd) {
            Err(Error::DatagramDesync) => {
                self.desynced = true;
                return Err(Error::DatagramDesync);
            }
            result => result?,
        };
        let fits = size <= buf.len();
        let result = if fits {
            consume(fd, peer, &mut buf[..size])
        } else {
            discard(fd, peer, size)
        };
        if result.is_err() {
            // Even EAGAIN here cannot be retried as a fresh packet. The
            // cached pbuf may already have a nonzero offset (0x065FCE44).
            self.desynced = true;
            return Err(Error::DatagramDesync);
        }
        if !fits {
            return Err(Error::DatagramTooLarge(size));
        }
        Ok((size, peer))
    }
}
