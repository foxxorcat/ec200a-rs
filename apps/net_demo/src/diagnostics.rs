//! Event reporting runs on the executor. SMS and NV operations run on net_bg.
use super::{Line, RESULT_MAX};
use core::sync::atomic::{AtomicBool, Ordering};
use ec200a_hal::fs::{
    Fs,
    nv::{self, Slot},
};
use ec200a_hal::net::{
    events::{Event, Events, Storage},
    sms::{self, Encoding},
};

static WATCH: AtomicBool = AtomicBool::new(false);

pub(super) fn watch(enable: bool) {
    WATCH.store(enable, Ordering::Release);
    Line::new()
        .s(if enable {
            "SMS WATCH ON\r\n"
        } else {
            "SMS WATCH OFF\r\n"
        })
        .send();
}

#[embassy_executor::task]
pub(super) async fn event_task(mut events: Events) {
    loop {
        let event = events.next_event().await;
        // Only the consumer updates the heartbeat from events. The C callback
        // still only enqueues and wakes. Unknown states and other CIDs do not
        // describe the demo's CID 1. STATUS separately samples IPv4 on net_bg.
        if let Event::Pdp {
            cid: 1,
            status: status @ (0 | 1),
        } = event
        {
            super::state().online.store(status == 1, Ordering::Release);
        }
        if matches!(event, Event::Sms { .. }) && WATCH.load(Ordering::Acquire) {
            print_event(event);
        }
    }
}

fn print_event(event: Event) {
    let line = Line::new();
    match event {
        Event::Pdp { cid, status } => line.s("PDP cid=").u(cid).s(" status=").i(status),
        Event::Network {
            event,
            state,
            lac,
            cid,
            rat,
        } => line
            .s("NW event=")
            .u(event)
            .s(" state=")
            .u(state.into())
            .s(" lac=")
            .u(lac)
            .s(" cid=")
            .u(cid)
            .s(" rat=")
            .u(rat.into()),
        Event::Sim { flag } => line.s("SIM flag=").u(flag),
        Event::Sms {
            event,
            storage,
            index,
        } => {
            let line = line
                .s("SMS event=0x")
                .hex(event)
                .s(" index=")
                .u(index.into());
            match storage {
                Storage::Ordinary { kind, storage } => line
                    .s(" type=")
                    .u(kind.into())
                    .s(" storage=")
                    .u(storage.into()),
                Storage::Volte(name) => line
                    .s(" storage=")
                    .s(match &name[..2] {
                        b"ME" => "ME",
                        b"SM" => "SM",
                        b"MT" => "MT",
                        _ => "?",
                    })
                    .s(" raw=0x")
                    .hex(u32::from_be_bytes(name)),
            }
        }
    }
    .s("\r\n")
    .send();
}

pub(super) fn events(results: [i32; 4]) {
    let counts = Events::counts();
    let [p, n, s, m] = results;
    Line::new()
        .s("EVENTS registered=")
        .u(results.iter().filter(|&&rc| rc == 0).count() as u32)
        .s(" rc(PDP,NW,SIM,SMS)=")
        .i(p)
        .s(",")
        .i(n)
        .s(",")
        .i(s)
        .s(",")
        .i(m)
        .s(" PDP=")
        .u(counts.pdp)
        .s(" NW=")
        .u(counts.network)
        .s(" SIM=")
        .u(counts.sim)
        .s(" SMS=")
        .u(counts.sms)
        .s(" dropped=")
        .u(counts.dropped)
        .s(" newest first\r\n")
        .send();
    for age in 0..12 {
        let Some(event) = Events::recent(age) else {
            break;
        };
        print_event(event);
    }
}

fn sms_info() -> Line {
    let status = sms::status();
    let line = Line::new()
        .s("SMS status=")
        .i(status)
        .s(" ready=")
        .u((status == 0) as u32)
        .s(" SMSC=");
    let mut address = [0; 258];
    let mut line = match sms::center_address(&mut address) {
        Ok(number) => line.s(number),
        Err(e) => line.s("err=").i(e.code()),
    }
    .s(" CPMS");
    match sms::usage() {
        Ok(u) => {
            for (name, store) in [(" rd=", u.read), (" wr=", u.write), (" rx=", u.receive)] {
                line = line
                    .s(name)
                    .s(match store.storage {
                        1 => "ME",
                        3 => "SM",
                        _ => "?",
                    })
                    .s(" ")
                    .u(store.used)
                    .s("/")
                    .u(store.capacity);
            }
            line
        }
        Err(e) => line.s(" err=").i(e.code()),
    }
}

fn read_sms(index: u16, raw: bool, out: &mut [u8; RESULT_MAX]) -> usize {
    let line = Line::new().s("SMS READ index=").u(index.into());
    let pdu = match sms::read(index) {
        Ok(pdu) => pdu,
        Err(e) => return copy(line.s(" err=").i(e.code()), out),
    };
    let mut text = [0; 480];
    let decoded = if raw { None } else { pdu.text(&mut text).ok() };
    if let Some(body) = decoded {
        let mut n = copy(line.s(" text="), out);
        // Never forward terminal controls from an incoming message.
        for c in body.chars() {
            let c = if c.is_control()
                || matches!(c,'\u{2028}'|'\u{2029}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            {
                ' '
            } else {
                c
            };
            n += c.encode_utf8(&mut out[n..]).len();
        }
        return n;
    }
    let mut n = copy(line.s(" PDU="), out);
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &byte in pdu.as_bytes() {
        out[n] = HEX[usize::from(byte >> 4)];
        out[n + 1] = HEX[usize::from(byte & 15)];
        n += 2;
    }
    n
}

fn copy(line: Line, out: &mut [u8; RESULT_MAX]) -> usize {
    out[..line.n].copy_from_slice(&line.buf[..line.n]);
    line.n
}

#[inline(never)]
pub(super) fn sms_job(args: &[u8], out: &mut [u8; RESULT_MAX]) -> usize {
    let args = core::str::from_utf8(args).unwrap_or("?");
    if args.is_empty() {
        return copy(sms_info(), out);
    }
    if let Some(value) = args.strip_prefix("READ ") {
        let digits = value.strip_suffix(" PDU").unwrap_or(value);
        if let Some(index) = digits
            .parse::<u16>()
            .ok()
            .filter(|_| digits.bytes().all(|b| b.is_ascii_digit()))
        {
            return read_sms(index, value != digits, out);
        }
    }
    if let Some((number, text)) = args.strip_prefix("SEND ").and_then(|s| s.split_once(' ')) {
        let encoding = if text.is_ascii() && !text.as_bytes().contains(&96) {
            Encoding::Gsm7
        } else {
            Encoding::Ucs2
        };
        let line = Line::new().s("SMS SEND ").s(match encoding {
            Encoding::Gsm7 => "GSM-7",
            Encoding::Ucs2 => "UCS2",
        });
        let line = match sms::send_text(number, text, encoding) {
            Ok(()) => line.s(" submitted, delivery unconfirmed"),
            Err(e) => line.s(" err=").i(e.code()).s(" check state before retry"),
        };
        return copy(line, out);
    }
    copy(
        Line::new().s("usage SMS [READ <index> [PDU]|SEND <number> <text>|WATCH [OFF]]"),
        out,
    )
}

fn slot(s: Slot) -> &'static str {
    match s {
        Slot::A => "A",
        Slot::B => "B",
    }
}

fn nv_test(fs: &mut Fs<'_>, write: bool) -> Result<Line, nv::Error> {
    let mut store = fs.nv("ab_test")?;
    let mut line = Line::new().s("NV");
    let value = if write {
        let first = store.save(b"rust_ab_test:1")?;
        let second = store.save(b"rust_ab_test:2")?;
        if first.slot() == second.slot()
            || first.sequence().checked_add(1) != Some(second.sequence())
            || store.load()?.as_ref() != Some(&second)
        {
            return Err(nv::Error::Verify);
        }
        line = line
            .s(" verified ")
            .s(slot(first.slot()))
            .s("->")
            .s(slot(second.slot()));
        second
    } else {
        let Some(value) = store.load()? else {
            return Ok(line.s(" empty"));
        };
        value
    };
    let seq = value.sequence();
    Ok(line
        .s(" slot=")
        .s(slot(value.slot()))
        .s(" seq=0x")
        .hex((seq >> 32) as u32)
        .hex(seq as u32)
        .s(" crc32=0x")
        .hex(value.crc())
        .s(" payload=")
        .s(match value.data() {
            b"rust_ab_test:1" => "1",
            b"rust_ab_test:2" => "2",
            _ => "unknown",
        }))
}

#[inline(never)]
pub(super) fn nv_job(fs: &mut Fs<'_>, args: &[u8]) -> Line {
    use nv::Error::*;
    let write = match args {
        b"" => true,
        b"READ" => false,
        _ => return Line::new().s("usage NV [READ]"),
    };
    match nv_test(fs, write) {
        Ok(line) => line,
        Err(e) => Line::new().s("NV err=").s(match e {
            Oslo(rc) => return Line::new().s("NV OSLO rc=").i(rc),
            Corrupt => "corrupt",
            Conflict => "conflict",
            Exhausted => "sequence exhausted",
            Verify => "verify",
            TooLong => "too long",
            InvalidKey => "key",
        }),
    }
}
