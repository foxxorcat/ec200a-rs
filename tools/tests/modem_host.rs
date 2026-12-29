//! Exercise the real network modules with synthetic fixed-buffer replies only.
use crate::net::{
    cellular::Modem,
    error::Error,
    events::{Event, Events, Storage},
    sms::{self, Encoding},
    usbnet::UsbNet,
};
use std::{
    ffi::CStr,
    sync::{
        Mutex,
        atomic::{AtomicI32, AtomicU32, Ordering::SeqCst},
    },
};

// Model the event ring's critical section on a native host.
pub mod blocking_mutex {
    pub mod raw {
        pub struct CriticalSectionRawMutex;
    }
    pub struct Mutex<R, T>(std::sync::Mutex<T>, std::marker::PhantomData<R>);
    impl<R, T> Mutex<R, T> {
        pub const fn new(data: T) -> Self {
            Self(std::sync::Mutex::new(data), std::marker::PhantomData)
        }
        pub fn lock<V>(&self, f: impl FnOnce(&T) -> V) -> V {
            f(&self.0.lock().unwrap())
        }
    }
}

type Callback = unsafe extern "C" fn(u32, *const u8, u32, *mut u8);
static ARRIVAL: Mutex<Option<Callback>> = Mutex::new(None);
static READ_INDEX: AtomicI32 = AtomicI32::new(-1);
static MODE: AtomicU32 = AtomicU32::new(1);
static SENT: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static ID_CASE: AtomicU32 = AtomicU32::new(0);
static NITZ: Mutex<&[u8]> = Mutex::new(&[]);
static USB_CASE: AtomicU32 = AtomicU32::new(0);
static USB_READS: AtomicU32 = AtomicU32::new(0);

pub mod mocks {
    use super::*;

    fn write_id(out: *mut u8, len: u32, bytes: &[u8]) -> i32 {
        assert_eq!(len, 32);
        let buf = unsafe { &mut *out.cast::<[u8; 32]>() };
        assert_eq!(buf, &[0; 32]);
        buf[..bytes.len()].copy_from_slice(bytes);
        0
    }
    pub unsafe fn ql_dev_get_imei(out: *mut u8, len: u32) -> i32 {
        write_id(out, len, &[b'0'; 15])
    }
    pub unsafe fn ql_sim_get_iccid(out: *mut u8, len: u32) -> i32 {
        let mut data = [b'0'; 20];
        data[19] = b'F';
        match ID_CASE.load(SeqCst) {
            1 => -7,
            2 => write_id(out, len, &data[..19]),
            _ => write_id(out, len, &data),
        }
    }
    pub unsafe fn ql_sim_get_imsi(out: *mut u8, len: u32) -> i32 {
        let data: &[u8] = match ID_CASE.load(SeqCst) {
            1 => b"42\0tail",
            2 => &[b'1'; 32],
            3 => b"1x",
            _ => &[b'0'; 15],
        };
        write_id(out, len, data)
    }
    pub unsafe fn ql_nw_get_nitz_time_info(out: *mut [u32; 10]) -> i32 {
        let words = unsafe { &mut *out };
        assert_eq!(words, &[0; 10]);
        let src = *NITZ.lock().unwrap();
        assert!(src.len() <= 32);
        unsafe {
            words
                .as_mut_ptr()
                .cast::<u8>()
                .copy_from_nonoverlapping(src.as_ptr(), src.len());
        }
        words[8] = 123;
        words[9] = 1;
        0
    }
    pub unsafe fn ql_nw_get_operator_name(out: *mut [u8; 74]) -> i32 {
        let data = unsafe { &mut *out };
        data[33..37].copy_from_slice(b"TEST");
        0
    }
    pub unsafe fn ql_atcmd_send_sync(
        cmd: *const u8,
        out: *mut u8,
        cap: u32,
        prefix: *const u8,
        timeout: u32,
    ) -> i32 {
        // Only the two query commands can reach this mock, never a setter.
        assert!(!out.is_null() && prefix.is_null());
        assert_eq!((cap, timeout), (64, 5));
        USB_READS.fetch_add(1, SeqCst);
        let case = USB_CASE.load(SeqCst);
        let reply: &[u8] = match unsafe { CStr::from_ptr(cmd.cast()) }.to_bytes() {
            b"AT+QCFG=\"usbnet\"\r\n" => match case {
                1 => return -4,
                2 => &[b'1'; 64],
                3 => b"2",
                _ => b"3",
            },
            b"AT+QNETDEVCTL?\r\n" => match case {
                1 => b"1\n",
                2 => b"2",
                3 => b"x",
                _ => b"0",
            },
            _ => panic!("unexpected modem operation"),
        };
        unsafe { out.copy_from_nonoverlapping(reply.as_ptr(), reply.len()) };
        0
    }
    pub unsafe fn ql_atcmd_get_para_value_str(
        src: *mut u8,
        row: i32,
        col: i32,
        dst: *mut u8,
        cap: i32,
    ) -> i32 {
        assert_eq!((row, cap), (0, 30));
        assert_eq!(
            col,
            if USB_READS.load(SeqCst) % 2 == 1 {
                1
            } else {
                3
            }
        );
        let src = unsafe { CStr::from_ptr(src.cast()) }.to_bytes();
        assert_eq!(src[1], b'\n');
        unsafe { *dst = src[0] };
        1
    }
    pub unsafe fn ql_wan_start(_: unsafe extern "C" fn(u32, i32)) -> i32 {
        0
    }
    pub unsafe fn ql_nw_add_event_handler(_: Callback, _: *mut u8) -> i32 {
        0
    }
    pub unsafe fn ql_sim_add_event_handler(
        _: unsafe extern "C" fn(u32, *mut u8),
        _: *mut u8,
    ) -> i32 {
        0
    }
    pub unsafe fn ql_sms_add_event_handler(cb: Callback, _: *mut u8) -> i32 {
        *ARRIVAL.lock().unwrap() = Some(cb);
        0
    }
    pub unsafe fn ql_get_sms_save_location_and_nums(
        rd: *mut [u32; 3],
        wr: *mut [u32; 3],
        rx: *mut [u32; 3],
    ) -> i32 {
        unsafe {
            *rd = [1, 2, 180];
            *wr = [3, 0, 10];
            *rx = [2, 2, 190]
        };
        0
    }
    pub unsafe fn ql_get_sms_msg_mode(mode: *mut u32) -> i32 {
        unsafe { *mode = MODE.load(SeqCst) };
        0
    }
    pub unsafe fn ql_set_sms_msg_mode(value: u32) -> i32 {
        MODE.store(value, SeqCst);
        0
    }
    pub unsafe fn ql_search_sms_pdu_message(index: i32, out: *mut [u8; 513]) -> i32 {
        READ_INDEX.store(index, SeqCst);
        MODE.store(0, SeqCst);
        // Synthetic SMS-SUBMIT, single UCS2 character, no SMSC or address.
        let pdu = b"00010000810008024F60";
        let buf = unsafe { &mut *out };
        assert_eq!(buf, &[0; 513]);
        buf[..pdu.len()].copy_from_slice(pdu);
        0
    }
    pub unsafe fn ql_sms_send_pdu_msg(number: *const u8, body: *const u8, code: u32) -> i32 {
        assert_eq!(MODE.load(SeqCst), 0);
        assert_eq!(unsafe { CStr::from_ptr(number.cast()) }.to_bytes(), b"+0");
        SENT.lock().unwrap().push(code);
        if unsafe { CStr::from_ptr(body.cast()) }.to_bytes() == b"fail" {
            -7
        } else {
            0
        }
    }
    unsafe extern "C" {
        pub fn ql_sms_get_msg_status() -> i32;
        pub fn ql_get_sms_center_address(out: *mut [u8; 258]) -> i32;
        pub fn ql_sms_delete_msg(index: i32) -> i32;
    }
}

#[test]
fn identifiers_keep_errors_local_and_hide_unused_bytes() {
    let modem = Modem::new(1).unwrap();
    let ids = modem.identifiers();
    assert!(size_of_val(&ids) <= 120);
    assert_eq!(ids.imei.unwrap().as_bytes().len(), 15);
    assert_eq!(ids.iccid.unwrap().as_bytes()[19], b'F');
    assert_eq!(ids.imsi.unwrap().as_bytes().len(), 15);
    ID_CASE.store(1, SeqCst);
    let ids = modem.identifiers();
    assert_eq!(ids.iccid.err(), Some(Error::Os(-7)));
    assert_eq!(ids.imsi.unwrap().as_bytes(), b"42");
    ID_CASE.store(2, SeqCst);
    let ids = modem.identifiers();
    assert_eq!(ids.iccid.err(), Some(Error::InvalidArg));
    assert_eq!(ids.imsi.err(), Some(Error::InvalidArg));
    ID_CASE.store(3, SeqCst);
    assert_eq!(modem.imsi().err(), Some(Error::InvalidArg));
}

#[test]
fn nitz_preserves_cache_boundaries_and_empty_or_malformed_text() {
    let modem = Modem::new(1).unwrap();
    assert_eq!(modem.operator_name().unwrap().name(), b"TEST");
    for (bytes, result) in [
        (&b""[..], Ok(None)),
        (b"UTC+8\0tail", Ok(Some("UTC+8"))),
        (b"bad\r", Err(Error::InvalidArg)),
        (b"\xff", Err(Error::InvalidArg)),
    ] {
        *NITZ.lock().unwrap() = bytes;
        let t = modem.nitz_time().unwrap();
        assert_eq!(t.checked_text(), result);
        assert_eq!((t.raw_time, t.leap), (123, 1));
    }
    *NITZ.lock().unwrap() = &[b'X'; 32];
    assert_eq!(modem.nitz_time().unwrap().text(), &[b'X'; 32]);
}

#[test]
fn usb_snapshot_only_reads_and_preserves_partial_errors() {
    for (case, mode, bound) in [
        (0, Ok(3), Ok(false)),
        (1, Err(Error::Os(-4)), Ok(true)),
        (2, Err(Error::InvalidArg), Err(Error::InvalidArg)),
        (3, Ok(2), Err(Error::InvalidArg)),
    ] {
        USB_CASE.store(case, SeqCst);
        let sample = UsbNet.snapshot();
        assert_eq!((sample.worktype, sample.status), (mode, bound));
    }
    assert_eq!(USB_READS.load(SeqCst), 8);
}

#[test]
fn sms_arrivals_keep_ordinary_and_volte_indices_separate() {
    let mut events = Events::register().unwrap();
    let cb = ARRIVAL.lock().unwrap().unwrap();
    let emit = |code, data: &[u8]| unsafe {
        cb(code, data.as_ptr(), data.len() as u32, std::ptr::null_mut())
    };
    emit(0x1003, &[0, 1, 6]);
    emit(0x1005, &[0; 4]);
    assert!(events.try_recv_event().is_none());
    assert!(Event::Sim { flag: 1 }.sms_arrival().is_none());
    emit(0x1003, &[0, 1, 5, 0]);
    emit(0x1005, &[b'M', b'E', 0, 0, 5, 1]);
    let first = events.try_recv_event().unwrap().sms_arrival().unwrap();
    assert_eq!(first.storage.name(), Some("ME"));
    assert_eq!(first.me_index(), Some(5));
    let volte = events.try_recv_event().unwrap().sms_arrival().unwrap();
    assert_eq!(volte.index, 261);
    assert_eq!(volte.storage.name(), Some("ME"));
    assert_eq!(volte.me_index(), None);
    for payload in [[0, 3, 7, 0], [1, 1, 0, 0], [0, 1, 255, 255], [0, 2, 0, 0]] {
        emit(0x1003, &payload);
        assert_eq!(
            events
                .try_recv_event()
                .unwrap()
                .sms_arrival()
                .unwrap()
                .me_index(),
            None
        );
    }
    assert_eq!(Storage::Volte(*b"XX00").name(), None);
    assert_eq!(READ_INDEX.load(SeqCst), -1);
    let usage = sms::usage().unwrap();
    assert_eq!(usage.read.name(), Some("ME"));
    assert_eq!(usage.write.name(), Some("SM"));
    assert_eq!(usage.receive.name(), None);
    let pdu = sms::read(first.me_index().unwrap()).unwrap();
    assert_eq!(pdu.text(&mut [0; 2]), Err(sms::DecodeError::NoSpace));
    assert_eq!(pdu.text(&mut [0; 16]).unwrap(), "你");
    assert_eq!(MODE.load(SeqCst), 1);
    assert!(matches!(sms::read(u16::MAX), Err(Error::InvalidArg)));
    assert_eq!(READ_INDEX.load(SeqCst), 5);
}

#[test]
fn sms_pdu_requires_complete_hex_and_ucs2_pairs() {
    use sms::{DecodeError::Invalid, Pdu};
    for hex in [&b""[..], b"ABC", b"0g", &[b'0'; 514]] {
        assert!(matches!(Pdu::from_hex(hex), Err(Invalid)));
    }
    assert_eq!(
        Pdu::from_hex(&[b'F'; 512]).unwrap().as_bytes(),
        &[0xff; 256]
    );
    // SMS-SUBMIT with a one-byte empty UDH. Pairing starts after the header.
    let valid = Pdu::from_hex(b"0041000081000803004f60").unwrap();
    assert_eq!(valid.text(&mut [0; 3]), Ok("你"));
    let odd = Pdu::from_hex(b"0041000081000804004f6000").unwrap();
    assert_eq!(odd.text(&mut [0; 3]), Err(Invalid));
}

#[test]
fn sms_send_chooses_one_segment_and_restores_mode_even_on_error() {
    let send = |text: &str| sms::send_text("+0", text, Encoding::for_text(text));
    assert_eq!(send(&"^".repeat(80)), Ok(()));
    assert_eq!(send(&"^".repeat(81)), Err(Error::InvalidArg));
    assert_eq!(send(&"你".repeat(70)), Ok(()));
    assert_eq!(send(&"你".repeat(71)), Err(Error::InvalidArg));
    assert_eq!(send("`"), Ok(()));
    assert_eq!(send("x\n"), Err(Error::InvalidArg));
    assert_eq!(send("fail"), Err(Error::Os(-7)));
    assert_eq!(MODE.load(SeqCst), 1);
    assert_eq!(*SENT.lock().unwrap(), [0, 1, 1, 0]);
}
