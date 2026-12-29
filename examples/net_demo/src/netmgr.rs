//! Passive diagnostics on the shell task. Yield between rows for the USB TX ring.
use super::{Line, Timer};
use ec200a_hal::net::netmgr::{self, Endpoint, Error, Slot, Traffic};

fn report(line: &mut Line, err: Error) {
    line.s(match err {
        Error::FirmwareMismatch => " BETA0905 fingerprint mismatch",
        Error::Unstable => " unstable, retry",
        Error::UnexpectedInterface => " unexpected netif layout",
    })
    .s("\r\n")
    .send();
}

fn endpoint(line: &mut Line, ep: Endpoint) -> &mut Line {
    line.ip(ep.address)
        .s("/")
        .ip(ep.mask)
        .s(":")
        .u(ep.port_lo as u32)
        .s("-")
        .u(ep.port_hi as u32)
}

pub(super) async fn dump() {
    let table = match netmgr::firewall() {
        Ok(t) => t,
        Err(e) => return report(Line::new().s("FW DUMP"), e),
    };
    Line::new()
        .s("FW DUMP 448B gate=0x")
        .hex(table.gate)
        .s(" mode=")
        .u(table.mode)
        .s(" l2=")
        .u(table.l2_active)
        .s(" proto bits 1=TCP 2=UDP 4=ICMP(mode dependent)\r\n")
        .send();
    for (i, row) in table.rules.iter().enumerate() {
        Timer::after_millis(10).await;
        let rule = row.decode();
        let line = &mut Line::new();
        let line = line
            .s("FW[")
            .u(i as u32)
            .s("] en=")
            .u(rule.enabled as u32)
            .s(" proto=")
            .u(rule.protocol as u32);
        let line = endpoint(line.s(" src="), rule.source);
        let line = endpoint(line.s(" dst="), rule.destination).s(" raw=");
        for w in row.0 {
            line.hex(w.swap_bytes()); // increasing addresses, including padding
        }
        line.s("\r\n").send();
    }
    Line::new().s("FW END rows=16\r\n").send();
}

fn slot(line: &mut Line, result: Slot) {
    match result {
        Ok(Some(s)) => line
            .s(" ip=")
            .ip(s.ip)
            .s(" mask=")
            .ip(s.mask)
            .s(" flags=0x")
            .hex(s.flags)
            .s(" flags2=0x")
            .hex(s.flags2)
            .s(" rx_queued=")
            .u(s.rx_queued)
            .s(" tx_ok=")
            .u(s.tx_ok)
            .s("\r\n")
            .send(),
        Ok(None) => line.s(" absent\r\n").send(),
        Err(e) => report(line, e),
    }
}

fn decimal(line: &mut Line, mut n: u64) -> &mut Line {
    let mut digits = [0; 20];
    let mut pos = digits.len();
    loop {
        pos -= 1;
        digits[pos] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            return line.bytes(&digits[pos..]);
        }
    }
}

fn totals(label: &str, result: Result<Traffic, Error>) {
    let line = &mut Line::new();
    let line = line.s(label).s(" bytes/packets");
    match result {
        Ok(t) => {
            let line = decimal(line.s(" RX="), t.rx_bytes).s("/").u(t.rx_packets);
            let line = decimal(line.s(" TX="), t.tx_bytes).s("/").u(t.tx_packets);
            decimal(line.s(" RX_fail="), t.rx_fail_bytes)
                .s("/")
                .u(t.rx_fail_packets)
                .s("\r\n")
                .send();
        }
        Err(e) => report(line, e),
    }
}

pub(super) async fn netstat(stats: &mut netmgr::NetStats) {
    if let Err(e) = netmgr::netstat_into(stats) {
        return report(Line::new().s("NETSTAT"), e);
    }
    Line::new()
        .s("NETSTAT driver counters, WAN shared across PDPs\r\n")
        .send();
    slot(Line::new().s("USB pc"), stats.usb);
    totals("USB", stats.usb_traffic);
    slot(Line::new().s("ETH et"), stats.eth);
    if matches!(stats.eth, Ok(Some(_))) {
        totals("ETH", stats.eth_traffic);
    }
    let mut count = 0;
    for (i, &s) in stats.wan.iter().enumerate() {
        if matches!(s, Ok(None)) {
            continue;
        }
        Timer::after_millis(10).await;
        count += 1;
        slot(
            Line::new()
                .s("WAN nw group=")
                .u((i / 16) as u32)
                .s(" pcid=")
                .u((i % 16) as u32),
            s,
        );
    }
    if count == 0 {
        Line::new().s("WAN absent\r\n").send();
    }
    totals("WAN aggregate", stats.wan_traffic);
}
