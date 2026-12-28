//! Experimental RMII (YT8512H, PHYAD 0) on BETA0905. See
//! `docs/abi/eth_pm_abi.md` for evidence, board requirements and untested limits.
//!
//! Start with [`snapshot`] (RAM only). [`EthNetif::probe`] issues bounded MDIO
//! **read** commands, never writes the PHY and does not register a netif.
//! Use an ordinary IRQ-enabled task after OSLO hand-off. Do not race another
//! EMAC controller, AT client, power transition, DHCP client or file writer.
//! The exclusive handle serializes HAL callers only. Nothing runs at boot.
//!
//! Call [`super::init`] before netif operations. Registration can write NV and
//! block indefinitely. DHCP can take several seconds or longer. Stop traffic
//! first. Default route changes are global, including cellular and USB users.

use core::net::Ipv4Addr;
use core::sync::atomic::{AtomicBool, Ordering};
use ec200a_sys::addr::{eth as abi, netmgr as slots};

#[cfg(not(test))]
mod raw;
#[cfg(test)]
use crate::raw;
use raw::word;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Error {
    FirmwareMismatch,
    Busy,
    WrongContext,
    NotReady,
    ClockMismatch,
    MdioBusy,
    MdioTimeout,
    WrongPhy(u32),
    AlreadyRegistered,
    NotRegistered,
    InvalidArgument,
    Network(super::Error),
    Os(i32),
    VerificationFailed,
    InvalidConfig,
}

/// Live OSLO fields. Pointers are diagnostic values only, never Rust references.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub enable: u8,
    pub mdio_host: u32,
    pub phy: u32,
    pub emac_base: u32,
    pub init_state: u8,
    pub registered: u32,
}

fn firmware() -> Result<(), Error> {
    if abi::PROBES.iter().any(|&(a, expected)| word(a) != expected) {
        return Err(Error::FirmwareMismatch);
    }
    Ok(())
}

fn sample() -> Snapshot {
    Snapshot {
        enable: word(abi::CONFIG) as u8,
        mdio_host: word(abi::HOST),
        phy: word(abi::HOST + 4),
        emac_base: word(abi::HOST + 0x10),
        init_state: word(abi::HOST + 0x28) as u8,
        registered: word(abi::REGISTERED),
    }
}

/// Passive check even when disabled. No MMIO, indirect reads, FFI or NV access.
/// Two matching reads do not exclude later changes by OSLO.
pub fn snapshot() -> Result<Snapshot, Error> {
    firmware()?;
    let state = sample();
    if state != sample() {
        return Err(Error::Busy);
    }
    Ok(state)
}

// OSLO's own DDR windows (memory_map.md §3.1), excluding the APP,
// retention area, gaps and MMIO. Bounds include the whole foreign object.
fn in_ram(address: usize, size: usize) -> bool {
    address & 3 == 0
        && [
            (0x06B2_0000, 0x06FD_4800),
            (0x06FD_5000, 0x0733_0000),
            (0x0748_0000, 0x0799_C000),
            (0x07A0_0000, 0x07BC_0000),
            (0x07D8_0000, 0x0800_0000),
        ]
        .iter()
        .any(|&(lo, hi)| address >= lo && address <= hi - size)
}

fn ready() -> Result<Snapshot, Error> {
    let state = sample();
    let bus = state.mdio_host as usize;
    let phy = state.phy as usize;
    if state.enable != 1
        || state.init_state != 2
        || state.emac_base != abi::EMAC
        || !in_ram(bus, 0xb4)
        || !in_ram(phy, 0x44)
        || word(bus + 0x20) != abi::HOST as u32
        || word(bus + 0x24) != abi::READ_FN
        || word(bus + 0x28) != abi::WRITE_FN
        || word(bus + 0x30) != state.phy
        || word(phy) != state.mdio_host
        || word(phy + 0x2c) != 0
        || word(phy + 0x18) as u8 != 6
        || state != sample()
    {
        return Err(Error::NotReady);
    }
    // Only accept the exact RMII clock setting observed in the init path.
    if word(abi::CLOCK) != 0x30003 {
        return Err(Error::ClockMismatch);
    }
    Ok(state)
}

fn task() -> Result<(), Error> {
    firmware()?;
    if !raw::task_context() {
        return Err(Error::WrongContext);
    }
    Ok(())
}

// Serialize one command against OSLO's IRQ 171 and local task switches.
// No FFI, formatting, indirect calls or unbounded polling with IRQ masked.
fn read(reg: u32) -> Result<u16, Error> {
    raw::critical(|| {
        ready()?;
        if word(abi::COMMAND) & 0x8000 != 0 {
            return Err(Error::MdioBusy);
        }
        raw::start_read(reg);
        for _ in 0..2048 {
            if word(abi::COMMAND) & 0x8000 == 0 {
                return Ok(word(abi::DATA) as u16);
            }
        }
        Err(Error::MdioTimeout)
    })
}

fn id() -> Result<u32, Error> {
    Ok(u32::from(read(2)?) << 16 | u32::from(read(3)?))
}

fn yt8512h() -> Result<(), Error> {
    let observed = id()?;
    if observed != 0x128 {
        return Err(Error::WrongPhy(observed));
    }
    let cached = word(ready()?.phy as usize + 0x38);
    if cached != 0x128 {
        return Err(Error::WrongPhy(cached));
    }
    Ok(())
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Phy {
    /// Register 2 in bits 31..16 and register 3 in bits 15..0. Expect 0x0000_0128.
    pub id: u32,
    pub bmcr: u16,
    pub bmsr: u16,
}

/// Static IPv4. Supply a real gateway distinct from the host address. The
/// vendor register routine can write DHCP configuration if they are equal.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct StaticIpv4 {
    pub ip: Ipv4Addr,
    pub mask: Ipv4Addr,
    pub gateway: Ipv4Addr,
}

fn valid_ip(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified() && !ip.is_broadcast() && !ip.is_multicast() && !ip.is_loopback()
}

impl StaticIpv4 {
    fn validate(self) -> Result<(), Error> {
        let mask = self.mask.to_bits();
        let host = self.ip.to_bits() & !mask;
        let router = self.gateway.to_bits() & !mask;
        if !valid_ip(self.ip)
            || !valid_ip(self.gateway)
            || self.ip == self.gateway
            || mask == 0
            || mask.leading_ones() != mask.count_ones()
            || (self.ip.to_bits() ^ self.gateway.to_bits()) & mask != 0
            || host == 0
            || host == !mask
            || router == 0
            || router == !mask
        {
            return Err(Error::InvalidArgument);
        }
        Ok(())
    }
}

// Always terminated, including 255.255.255.255. Never pass nullable strings.
pub(super) fn dotted(ip: Ipv4Addr) -> [u8; 16] {
    let mut out = [0; 16];
    let mut n = 0;
    for value in ip.octets() {
        if n != 0 {
            out[n] = b'.';
            n += 1;
        }
        if value >= 100 {
            out[n] = b'0' + value / 100;
            n += 1;
        }
        if value >= 10 {
            out[n] = b'0' + value / 10 % 10;
            n += 1;
        }
        out[n] = b'0' + value % 10;
        n += 1;
    }
    out
}

/// `status` reads PHY registers including the interrupt status latch.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct LinkStatus {
    pub port_ok: bool,
    pub admin_up: bool,
    pub link: bool,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct IpConfig {
    pub address: StaticIpv4,
    pub dns: [Ipv4Addr; 2],
}

fn address(netif: usize) -> Ipv4Addr {
    Ipv4Addr::from(word(netif + 0x10).to_le_bytes())
}

fn config() -> IpConfig {
    let get = |offset: usize| Ipv4Addr::from(word(slots::ETH + offset).to_le_bytes());
    IpConfig {
        address: StaticIpv4 {
            ip: get(0x10),
            mask: get(0x14),
            gateway: get(0x18),
        },
        dns: [get(0x1c), get(0x20)],
    }
}

fn registered() -> Result<(), Error> {
    if word(abi::REGISTERED) != 1 {
        return Err(Error::NotRegistered);
    }
    Ok(())
}

fn rc(value: i32) -> Result<(), Error> {
    if value == 0 {
        Ok(())
    } else {
        Err(Error::Os(value))
    }
}

fn verify(ok: bool) -> Result<(), Error> {
    if ok {
        Ok(())
    } else {
        Err(Error::VerificationFailed)
    }
}

fn exclusive<T>(f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    super::at_transaction(|| Ok(f())).map_err(Error::Network)?
}

fn control<T>(registering: bool, f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    task()?;
    if !super::is_initialized() {
        return Err(Error::Network(super::Error::NotInitialized));
    }
    // Do not hold the socket lock over unbounded driver/AT/semaphore waits.
    exclusive(|| {
        if word(abi::TCPIP_QUEUE) == 0
            || word(slots::ETH + 0x9c) != slots::LAN_INPUT
            || word(slots::ETH + 0xc8) >> 16 != u32::from(u16::from_le_bytes(*b"et"))
        {
            return Err(Error::NotReady);
        }
        if registering {
            if word(abi::REGISTERED) != 0 {
                return Err(Error::AlreadyRegistered);
            }
        } else {
            registered()?;
        }
        yt8512h()?;
        f()
    })
}

static TAKEN: AtomicBool = AtomicBool::new(false);

/// One caller at a time. Drop releases the HAL token only. It never issues
/// destroy, changes routing, tears down a lease or writes persistent state.
pub struct EthNetif {
    _private: (),
}
impl Drop for EthNetif {
    fn drop(&mut self) {
        TAKEN.store(false, Ordering::Release);
    }
}

impl EthNetif {
    pub fn take() -> Result<Self, Error> {
        task()?;
        TAKEN
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map_err(|_| Error::Busy)?;
        Ok(Self { _private: () })
    }

    /// PHYAD 0. Read reg 2, 3, 0 and 1 once each. Reading BMSR may clear
    /// latched state. This does not read the MotorComm interrupt register.
    pub fn probe(&mut self) -> Result<Phy, Error> {
        task()?;
        Ok(Phy {
            id: id()?,
            bmcr: read(0)?,
            bmsr: read(1)?,
        })
    }

    /// Explicit diagnostic only. Register 0x13 is also sampled by IRQ 171.
    /// A read may consume a pending event. Never use as a periodic poll.
    pub fn read_interrupt_status(&mut self) -> Result<u16, Error> {
        task()?;
        yt8512h()?;
        read(0x13)
    }

    /// Reads the two NV copies without invoking OSLO's auto-repair path.
    /// A missing pair is returned as `None`. A mismatch fails closed.
    pub fn boot_config(&self) -> Result<Option<BootConfig>, Error> {
        task()?;
        exclusive(boot_config)
    }

    /// **Explicit NV write**. Enables or disables EMAC at the next boot.
    /// Requires qualified hardware and stable power. Back up the current
    /// settings first. Preserves existing parameters, creates a missing pair
    /// with automatic negotiation when enabling and never resets the module.
    /// Returns true only after a change and successful dual readback. A failure
    /// can leave one or both copies changed. Stop and inspect before continuing.
    pub fn set_boot_enabled(&mut self, enable: bool) -> Result<bool, Error> {
        task()?;
        exclusive(|| {
            let current = boot_config()?;
            if current.is_some_and(|c| c.enable > 1) {
                return Err(Error::InvalidConfig);
            }
            if current.is_some_and(|c| c.enable == 1) == enable {
                return Ok(false);
            }
            let mut cfg = current.unwrap_or(BootConfig {
                enable: 0,
                autoneg: 1,
                duplex: 0xef,
                speed: 0xef,
            });
            // Avoid enabling a 1 Gbit or incomplete forced profile on RMII.
            if enable
                && !matches!(
                    (cfg.autoneg, cfg.duplex, cfg.speed),
                    (0 | 1, 0 | 1, 10 | 100) | (1, 0xef, 0xef)
                )
            {
                return Err(Error::InvalidConfig);
            }
            cfg.enable = enable as u8;
            rc(raw::write_config(&cfg.bytes()))?;
            verify(boot_config()? == Some(cfg))?;
            Ok(true)
        })
    }

    /// #430. **May rewrite NV multiple times** and interrupt connectivity.
    /// Use only with a provisioned board, stable supply and explicit consent.
    /// Requires a valid unicast MAC and an initialized, live YT8512H. A failure
    /// can leave configuration changed. Never use for discovery or blind retries.
    pub fn register(&mut self, mac: [u8; 6], address: StaticIpv4) -> Result<(), Error> {
        address.validate()?;
        if mac == [0; 6] || mac[0] & 1 != 0 {
            return Err(Error::InvalidArgument);
        }
        control(true, || {
            // Recheck immediately before the unguarded host->phy dereference.
            if ready()?.registered != 0 {
                return Err(Error::AlreadyRegistered);
            }
            rc(raw::set_address(Some(&mac), address))?;
            registered()?;
            verify(config().address == address)
        })
    }

    /// #431 stops DHCP first. A failure need not restore the prior address.
    pub fn set_static(&mut self, address: StaticIpv4) -> Result<(), Error> {
        address.validate()?;
        control(false, || {
            rc(raw::set_address(None, address))?;
            verify(config().address == address)
        })
    }

    /// #432. If this is the default interface, OSLO can update global DNS too.
    pub fn set_dns(&mut self, dns: [Ipv4Addr; 2]) -> Result<(), Error> {
        if !dns.into_iter().all(valid_ip) {
            return Err(Error::InvalidArgument);
        }
        control(false, || {
            rc(raw::dns(dns))?;
            verify(config().dns == dns)
        })
    }

    /// #433 or #434. Waits for the TCP/IP thread. Does not power off the PHY.
    pub fn set_up(&mut self, up: bool) -> Result<(), Error> {
        control(false, || {
            rc(raw::admin(up))?;
            verify((word(slots::ETH + 0xd4) & 1 != 0) == up)
        })
    }

    /// #435. Clears any prior address and restarts DHCP. Returns the current
    /// nonzero address after OSLO reports an offer. This is not lease proof.
    pub fn dhcp(&mut self) -> Result<IpConfig, Error> {
        control(false, || {
            rc(raw::dhcp())?;
            let current = config();
            verify(valid_ip(current.address.ip) && current == config())?;
            Ok(current)
        })
    }

    /// Passive equivalent of #436 address fields. Never exposes its MAC pointer.
    pub fn ip_config(&self) -> Result<IpConfig, Error> {
        firmware()?;
        registered()?;
        let current = config();
        verify(current == config())?;
        Ok(current)
    }

    /// #439. Runs vendor diagnostics including a possible read-to-clear 0x13
    /// and unbounded MDIO waits. Use [`Self::probe`] for bounded reads.
    pub fn status(&mut self) -> Result<LinkStatus, Error> {
        control(false, || {
            let [port, up, link] = raw::status();
            Ok(LinkStatus {
                port_ok: port != 0,
                admin_up: up != 0,
                link: link != 0,
            })
        })
    }

    /// #437 changes the **global** default route and may change DNS or issue
    /// internal profile AT commands. Pass the unique active IPv4 of Ethernet
    /// or an existing cellular netif. Success confirms the default pointer only.
    pub fn set_default(&mut self, ip: Ipv4Addr) -> Result<(), Error> {
        if !valid_ip(ip) {
            return Err(Error::InvalidArgument);
        }
        control(false, || {
            let target = route(ip)?;
            rc(raw::set_default(ip))?;
            verify(word(abi::DEFAULT) as usize == target && address(target) == ip)
        })
    }
}

// #437 selects the first match regardless of interface type or flags. Reject
// duplicates, unknown targets, cycles, unmapped entries and inactive links.
fn route(ip: Ipv4Addr) -> Result<usize, Error> {
    let mut next = word(abi::LIST) as usize;
    let mut found = None;
    for _ in 0..64 {
        if next == 0 {
            return found.ok_or(Error::NotReady);
        }
        if !in_ram(next, slots::STRIDE) {
            return Err(Error::NotReady);
        }
        if address(next) == ip {
            let wan = (slots::WAN..slots::WAN + 32 * slots::STRIDE).contains(&next)
                && (next - slots::WAN).is_multiple_of(slots::STRIDE);
            if found.is_some() || (next != slots::ETH && !wan) || word(next + 0xd4) & 0x11 != 0x11 {
                return Err(Error::InvalidArgument);
            }
            found = Some(next);
        }
        next = word(next) as usize;
    }
    Err(Error::NotReady)
}

/// Six-byte NV payload without the reserved zero byte. 0xEF indicates
/// unspecified duplex/speed in the one-argument vendor configuration path.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct BootConfig {
    pub enable: u8,
    pub autoneg: u8,
    pub duplex: u8,
    pub speed: u16,
}

impl BootConfig {
    fn bytes(self) -> [u8; 6] {
        let [lo, hi] = self.speed.to_le_bytes();
        [self.enable, self.autoneg, self.duplex, 0, lo, hi]
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn read_config(backup: bool) -> Result<Option<BootConfig>, Error> {
    let Some(record) = raw::read_config(backup)? else {
        return Ok(None);
    };
    let [enable, autoneg, duplex, pad, lo, hi] = record[16..].try_into().unwrap();
    let speed = u16::from_le_bytes([lo, hi]);
    if record[0..4] != 1u32.to_le_bytes()
        || !(record[4..8] == [0; 4] || record[4..8] == [0xaa, 0, 0, 0])
        || record[8..12] != crc32(&record[16..]).to_le_bytes()
        || record[12..16] != 0x55000006u32.to_le_bytes()
        || enable > 2
        || autoneg > 1
        || !matches!(duplex, 0 | 1 | 0xef)
        || pad != 0
        || !matches!(speed, 0 | 10 | 100 | 1000 | 0xef)
    {
        return Err(Error::InvalidConfig);
    }
    Ok(Some(BootConfig {
        enable,
        autoneg,
        duplex,
        speed,
    }))
}

fn boot_config() -> Result<Option<BootConfig>, Error> {
    let primary = read_config(false)?;
    if primary != read_config(true)? {
        return Err(Error::InvalidConfig);
    }
    Ok(primary)
}
