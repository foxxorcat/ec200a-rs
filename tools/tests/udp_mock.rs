//! Model BETA0905 UDP, including its non-BSD remainder after short reads.
use std::{collections::VecDeque, net::SocketAddrV4, sync::Mutex};

static QUEUE: Mutex<VecDeque<(SocketAddrV4, Vec<u8>)>> = Mutex::new(VecDeque::new());
static OFFSET: Mutex<usize> = Mutex::new(0);
pub static SHORT_SEND: Mutex<bool> = Mutex::new(false);
pub static FAIL_AFTER_CHUNK: Mutex<bool> = Mutex::new(false);

pub fn enqueue(peer: SocketAddrV4, bytes: &[u8]) {
    QUEUE.lock().unwrap().push_back((peer, bytes.to_vec()));
}

pub fn ready() -> bool {
    !QUEUE.lock().unwrap().is_empty()
}

pub unsafe fn lwip_sendto(
    _: i32,
    _: *const u8,
    n: u32,
    flags: i32,
    addr: *const u8,
    len: u32,
) -> i32 {
    assert_eq!((flags, len, addr as usize % 4), (0, 16, 0));
    assert!(n <= 65507);
    assert_eq!(
        unsafe { addr.cast::<[u8; 8]>().read() },
        [16, 2, 0x12, 0x34, 192, 0, 2, 1]
    );
    n as i32 - i32::from(*SHORT_SEND.lock().unwrap())
}

pub unsafe fn lwip_ioctl(_: i32, cmd: u32, out: *mut u8) -> i32 {
    assert_eq!(cmd, 0x4004667f);
    let q = QUEUE.lock().unwrap();
    unsafe {
        assert_eq!(out.cast::<u32>().read(), 0);
        out.cast::<u16>().write(q.front().unwrap().1.len() as u16);
    }
    0
}

pub unsafe fn lwip_recvfrom(
    _: i32,
    buf: *mut u8,
    cap: u32,
    flags: i32,
    from: *mut u8,
    len: *mut u32,
) -> i32 {
    assert_eq!((from as usize % 4, unsafe { *len }), (0, 16));
    assert!(cap > 0);
    let mut q = QUEUE.lock().unwrap();
    let Some((peer, data)) = q.front() else {
        return -1;
    };
    let mut offset = OFFSET.lock().unwrap();
    if *offset != 0 && *FAIL_AFTER_CHUNK.lock().unwrap() {
        return -1;
    }
    let n = (data.len() - *offset).min(cap as usize);
    let sa = unsafe { &mut *from.cast::<[u8; 16]>() };
    sa[..2].copy_from_slice(&[16, 2]);
    sa[2..4].copy_from_slice(&peer.port().to_be_bytes());
    sa[4..8].copy_from_slice(&peer.ip().octets());
    unsafe { buf.copy_from_nonoverlapping(data[*offset..].as_ptr(), n) };
    match flags {
        1 => assert_eq!((*offset, cap), (0, 1)),
        0 => {
            *offset += n;
            if *offset == data.len() {
                *offset = 0;
                q.pop_front();
            }
        }
        _ => panic!("unexpected flags"),
    }
    n as i32
}
