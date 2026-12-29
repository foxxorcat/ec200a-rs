//! Explicit, passive BETA0905 observations. No AT, lwIP calls, pointer chasing,
//! IRQ masking, or writes to OSLO. Equal samples are not a transactional snapshot.
//! See docs/net/net_firewall_abi.md for counter scope, exclusions and matching semantics.

use core::net::Ipv4Addr;
use ec200a_sys::addr::netmgr as abi;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    FirmwareMismatch,
    Unstable,
    UnexpectedInterface,
}

// Private callers use only the fixed aligned OSLO words and bounded offsets
// below. Never turn a value read from OSLO into a pointer or a Rust reference.
// Keep the only foreign-memory access auditable in the final ELF (N16).
#[inline(never)]
fn word(address: usize) -> u32 {
    // SAFETY: the boot guard establishes the BETA0905 mapping. All addresses
    // here refer to mapped, initialized firmware memory outside Rust objects.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}

#[inline(never)]
fn check_firmware() -> Result<(), Error> {
    for &(address, expected) in &abi::PROBES {
        if word(address) != expected {
            return Err(Error::FirmwareMismatch);
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
    pub address: Ipv4Addr,
    pub mask: Ipv4Addr,
    pub port_lo: u16,
    pub port_hi: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub enabled: u8,
    /// Raw bit field. ICMP has separate mode-dependent handling.
    pub protocol: u8,
    pub source: Endpoint,
    pub destination: Endpoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleWords(pub [u32; 7]);

fn ipv4(value: u32) -> Ipv4Addr {
    Ipv4Addr::from(value.to_le_bytes())
}

impl RuleWords {
    pub fn decode(&self) -> Rule {
        let [header, sp, src, sm, dp, dst, dm] = self.0;
        let endpoint = |ports: u32, ip, mask| Endpoint {
            address: ipv4(ip),
            mask: ipv4(mask),
            port_lo: ports as u16,
            port_hi: (ports >> 16) as u16,
        };
        Rule {
            enabled: header as u8,
            protocol: (header >> 8) as u8,
            source: endpoint(sp, src, sm),
            destination: endpoint(dp, dst, dm),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct FirewallSnapshot {
    /// Raw gate, not a confirmed rule count.
    pub gate: u32,
    pub mode: u32,
    pub l2_active: u32,
    pub rules: [RuleWords; 16],
}

#[inline(never)]
fn sample_table(out: &mut FirewallSnapshot) {
    out.gate = word(abi::CONTROL);
    out.mode = word(abi::CONTROL + 4);
    out.l2_active = word(abi::CONTROL + 8);
    for (i, row) in out.rules.iter_mut().enumerate() {
        for (j, w) in row.0.iter_mut().enumerate() {
            *w = word(abi::FIREWALL + i * 28 + j * 4);
        }
    }
}

/// Refuse to print a known-torn table. Even two equal reads cannot exclude
/// an OSLO writer paused after clearing the table. Never use this for restore.
#[inline(never)]
pub fn firewall() -> Result<FirewallSnapshot, Error> {
    check_firmware()?;
    const EMPTY: FirewallSnapshot = FirewallSnapshot {
        gate: 0,
        mode: 0,
        l2_active: 0,
        rules: [RuleWords([0; 7]); 16],
    };
    let mut first = EMPTY;
    let mut second = EMPTY;
    for _ in 0..3 {
        sample_table(&mut first);
        sample_table(&mut second);
        if first == second
            && second.l2_active == word(abi::CONTROL + 8)
            && second.mode == word(abi::CONTROL + 4)
            && second.gate == word(abi::CONTROL)
        {
            return Ok(first);
        }
    }
    Err(Error::Unstable)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Traffic {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_packets: u32,
    pub tx_packets: u32,
    /// Input failures are included in OSLO's get_rx_byte_all, kept separate here.
    pub rx_fail_bytes: u64,
    pub rx_fail_packets: u32,
}

#[inline(never)]
fn traffic(base: usize) -> Result<Traffic, Error> {
    // Each byte pair holds whole MiB followed by the remaining bytes.
    // The second RX pair is updated on input failure, not successful delivery.
    let sample = || {
        [
            word(base),
            word(base + 4),
            word(base + 8),
            word(base + 12),
            word(base + 16),
            word(base + 20),
            word(base + 32),
            word(base + 36),
            word(base + 40),
        ]
    };
    for _ in 0..3 {
        let s = sample();
        let [
            tx,
            t,
            rx,
            r,
            extra,
            e,
            tx_packets,
            rx_packets,
            rx_fail_packets,
        ] = s;
        if s == sample() && (t | r | e) < 1 << 20 {
            let bytes = |hi: u32, lo: u32| ((hi as u64) << 20) + lo as u64;
            return Ok(Traffic {
                tx_bytes: bytes(tx, t),
                rx_bytes: bytes(rx, r),
                tx_packets,
                rx_packets,
                rx_fail_bytes: bytes(extra, e),
                rx_fail_packets,
            });
        }
    }
    Err(Error::Unstable)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interface {
    pub ip: Ipv4Addr,
    pub mask: Ipv4Addr,
    pub flags: u32,
    pub flags2: u32,
    pub rx_queued: u32,
    pub tx_ok: u32,
}

pub type Slot = Result<Option<Interface>, Error>;

#[inline(never)]
fn interface(base: usize, tag: [u8; 2], input: u32) -> Slot {
    let sample = || {
        [
            word(base + 0xc8) >> 16,
            word(base + 0x9c),
            word(base + 0x10),
            word(base + 0x14),
            word(base + 0xd4),
            word(base + 0xd8),
            word(base + 0xe4),
            word(base + 0xe8),
        ]
    };
    for _ in 0..3 {
        let s = sample();
        if s != sample() {
            continue;
        }
        let [name, callback, ip, mask, flags, flags2, rx_queued, tx_ok] = s;
        if name == 0 && callback == 0 {
            return Ok(None);
        }
        if name != u16::from_le_bytes(tag) as u32 || callback != input {
            return Err(Error::UnexpectedInterface);
        }
        return Ok(Some(Interface {
            ip: ipv4(ip),
            mask: ipv4(mask),
            flags,
            flags2,
            rx_queued,
            tx_ok,
        }));
    }
    Err(Error::Unstable)
}

pub struct NetStats {
    pub usb: Slot,
    pub eth: Slot,
    /// Physical slots, indexed by group * 16 + zero-based PCID. A slot may be down.
    pub wan: [Slot; 32],
    pub usb_traffic: Result<Traffic, Error>,
    pub eth_traffic: Result<Traffic, Error>,
    /// Shared across PDPs. Never attribute all bytes to an individual CID.
    pub wan_traffic: Result<Traffic, Error>,
}

/// Per-slot netif data and independent driver totals. Each sample has its own
/// consistency check. No atomicity across interfaces or across a redial.
#[inline(never)]
pub fn netstat() -> Result<NetStats, Error> {
    let mut stats = NetStats::empty();
    netstat_into(&mut stats)?;
    Ok(stats)
}

impl NetStats {
    /// Unsampled slots for [`netstat_into`]. No driver counters are valid yet.
    pub const fn empty() -> Self {
        Self {
            usb: Ok(None),
            eth: Ok(None),
            wan: [Ok(None); 32],
            usb_traffic: Err(Error::Unstable),
            eth_traffic: Err(Error::Unstable),
            wan_traffic: Err(Error::Unstable),
        }
    }
}

/// Like [`netstat`], without a large return value. A fingerprint error
/// leaves the previous snapshot untouched. Only consume results on success.
#[inline(never)]
pub fn netstat_into(out: &mut NetStats) -> Result<(), Error> {
    check_firmware()?;
    out.usb = interface(abi::USB, *b"pc", abi::LAN_INPUT);
    out.eth = interface(abi::ETH, *b"et", abi::LAN_INPUT);
    for (i, slot) in out.wan.iter_mut().enumerate() {
        *slot = interface(abi::WAN + i * abi::STRIDE, *b"nw", abi::WAN_INPUT);
    }
    out.usb_traffic = traffic(abi::USB_STATS);
    out.eth_traffic = traffic(abi::ETH_STATS);
    out.wan_traffic = traffic(abi::WAN_STATS);
    Ok(())
}
