//! Explicit, serialized worker jobs. No GPIO initialization, USB mode or
//! network sharing changes when taking the service tokens.
use super::Line;
use ec200a_hal::net::{
    Error,
    cellular::Modem,
    usbnet::{UsbNet, WorkType},
};
use ec200a_hal::{pm::Pm, rtc::Rtc};

fn text(line: Line, raw: &[u8]) -> Line {
    match core::str::from_utf8(raw) {
        Ok("") => line.s("n/a"),
        Ok(s) if !s.chars().any(char::is_control) => line.s(s),
        _ => line.s("<non-text>"),
    }
}

#[inline(never)]
pub(super) fn cell(modem: &Modem) -> Line {
    let line = Line::new().s("CELL");
    let line = match modem.operator_name() {
        Ok(op) => {
            let line = text(line.s(" op="), op.name());
            let line = text(line.s(" MCC="), op.mcc());
            text(line.s(" MNC="), op.mnc())
        }
        Err(e) => line.s(" op_err=").i(e.code()),
    };
    let cells = match modem.cell_info() {
        Ok(c) => c,
        Err(e) => return line.s(" cells_err=").i(e.code()),
    };
    let line = line
        .s(" GSM=")
        .u(cells.gsm_raw().len() as u32)
        .s(" UMTS=")
        .u(cells.umts_raw().len() as u32)
        .s(" LTE=")
        .u(cells.lte().len() as u32);
    let line = match cells.serving_lte() {
        Some(c) => line
            .s(" ECI=")
            .u(c.eci)
            .s(" TAC=")
            .u(c.tac)
            .s(" PCI=")
            .u(c.pci)
            .s(" EARFCN=")
            .u(c.earfcn)
            .s(" strength=")
            .i(c.strength),
        None => line.s(" serving=n/a"),
    };
    let neighbors = cells.neighbors_lte();
    let mut line = line.s(" neighbors=").u(neighbors.clone().count() as u32);
    for c in neighbors {
        // Bounded PCI/strength summary. Retain the total even if elided.
        if line.n + 26 > super::RESP_MAX {
            return line.s(" ...");
        }
        line = line.s(" ").u(c.pci).s("/").i(c.strength);
    }
    line
}

fn two(line: Line, v: u8) -> Line {
    let line = if v < 10 { line.s("0") } else { line };
    line.u(v.into())
}

pub(super) fn nitz(modem: &Modem, rtc: &mut Rtc<'_>) -> Line {
    let line = Line::new().s("NITZ");
    let line = match modem.nitz_time() {
        Ok(t) => line
            .s(" network=")
            .s(match t.checked_text() {
                Ok(Some(s)) => s,
                Ok(None) => "n/a",
                Err(_) => "<non-text>",
            })
            .s(" raw=")
            .u(t.raw_time)
            .s(" leap=")
            .u(t.leap.into()),
        Err(e) => line.s(" err=").i(e.code()),
    };
    match rtc.read() {
        Ok((t, weekday)) => {
            let l = two(line.s(" RTC=").u(t.year.into()).s("-"), t.month);
            let l = two(l.s("-"), t.day);
            let l = two(l.s(" "), t.hour);
            let l = two(l.s(":"), t.minute);
            two(l.s(":"), t.second).s(" weekday=").u(weekday.into())
        }
        Err(ec200a_hal::rtc::Error::Oslo(rc)) => line.s(" RTC err=").i(rc),
        Err(_) => line.s(" RTC invalid"),
    }
}

pub(super) fn power(pm: &Pm<'_>) -> Line {
    Line::new()
        .s("PWR VBAT=")
        .u(pm.get_vbatt())
        .s("mV power_on=")
        .i(pm.power_on_reason())
        .s(" power_down=")
        .i(pm.power_down_reason())
}

fn reading(line: Line, result: Result<u8, Error>) -> Line {
    match result {
        Ok(v) => line.u(v.into()),
        Err(e) => line.s("err(").i(e.code()).s(")"),
    }
}

#[inline(never)]
pub(super) fn usbnet(args: &[u8]) -> Line {
    let mut usb = UsbNet;
    let line = Line::new().s("USBNET");
    let (result, message) = match args {
        b"" => {
            let state = usb.snapshot();
            let line = reading(line.s(" worktype="), state.worktype);
            return reading(line.s(" status="), state.status.map(u8::from))
                .s(" (CID/PDP binding, independent of USB link)");
        }
        b"MODE 1" => (
            usb.set_worktype(WorkType::Ecm),
            " MODE 1 ECM saved, reboot required",
        ),
        b"MODE 3" => (
            usb.set_worktype(WorkType::Rndis),
            " MODE 3 RNDIS saved, reboot required",
        ),
        b"OPEN" => (usb.open(), " OPEN requested CID=1, check USBNET"),
        b"CLOSE" => (usb.close(), " CLOSE requested CID=1, check USBNET"),
        _ => return line.s(" usage USBNET [MODE 1|MODE 3|OPEN|CLOSE]"),
    };
    match result {
        Ok(()) => line.s(message),
        Err(e) => line.s(" err=").i(e.code()).s(" check state before retry"),
    }
}
