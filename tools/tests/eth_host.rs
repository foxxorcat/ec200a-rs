//! HAL Ethernet control logic over simulated foreign memory, MDIO and NV.
#![allow(dead_code)]
extern crate self as ec200a_sys;
#[path = "../../crates/ec200a-sys/src/addr.rs"]
mod addr;
#[path = "../../crates/ec200a-hal/src/net/eth.rs"]
mod eth;

use addr::{
    eth as abi,
    netmgr::{ETH, WAN},
};
use eth::{BootConfig, Error as EthError, EthNetif, StaticIpv4};
use std::{cell::RefCell, collections::HashMap, net::Ipv4Addr};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Error {
    NotInitialized,
    WouldBlock,
}

const BUS: usize = 0x0700_0000;
const PHY: usize = BUS + 0x100;
const MAC: [u8; 6] = [2, 0, 0, 0, 0, 1];
const ADDRESS: StaticIpv4 = StaticIpv4 {
    ip: Ipv4Addr::new(192, 0, 2, 20),
    mask: Ipv4Addr::new(255, 255, 255, 0),
    gateway: Ipv4Addr::new(192, 0, 2, 1),
};

#[derive(Default)]
struct Mock {
    words: HashMap<usize, u32>,
    reads: Vec<usize>,
    commands: Vec<u32>,
    calls: Vec<&'static str>,
    irq: bool,
    stalled: bool,
    busy: bool,
    no_net: bool,
    fail: i32,
    wrong_id: bool,
    torn: bool,
    records: [Option<[u8; 22]>; 2],
}
thread_local! { static STATE:RefCell<Mock>=RefCell::new(Mock::default()); }
fn state<T>(f: impl FnOnce(&mut Mock) -> T) -> T {
    STATE.with_borrow_mut(f)
}
fn set(a: usize, w: u32) {
    state(|s| {
        s.words.insert(a, w);
    });
}
fn is_initialized() -> bool {
    state(|s| !s.no_net)
}
fn at_transaction<T>(f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    if state(|s| s.busy) {
        return Err(Error::WouldBlock);
    }
    f()
}
fn reset() {
    state(|s| *s = Mock::default());
    for &(a, v) in abi::PROBES {
        set(a, v);
    }
    for (a, v) in [
        (abi::CONFIG, 1),
        (abi::HOST, BUS as u32),
        (abi::HOST + 4, PHY as u32),
        (abi::HOST + 0x10, abi::EMAC),
        (abi::HOST + 0x28, 2),
        (BUS + 0x20, abi::HOST as u32),
        (BUS + 0x24, abi::READ_FN),
        (BUS + 0x28, abi::WRITE_FN),
        (BUS + 0x30, PHY as u32),
        (PHY, BUS as u32),
        (PHY + 0x18, 6),
        (PHY + 0x38, 0x128),
        (abi::CLOCK, 0x30003),
        (ETH + 0x9c, addr::netmgr::LAN_INPUT),
        (ETH + 0xc8, 0x74650000),
        (abi::TCPIP_QUEUE, 1),
    ] {
        set(a, v);
    }
}
mod raw {
    use super::*;
    use eth::Error;
    pub fn word(a: usize) -> u32 {
        state(|s| {
            s.reads.push(a);
            *s.words.get(&a).unwrap_or(&0)
        })
    }
    pub fn task_context() -> bool {
        state(|s| !s.irq)
    }
    pub fn critical<T>(f: impl FnOnce() -> T) -> T {
        assert!(task_context());
        state(|s| s.irq = true);
        let v = f();
        state(|s| s.irq = false);
        v
    }
    pub fn start_read(reg: u32) {
        state(|s| {
            assert!(s.irq);
            s.commands.push(reg);
            if s.stalled {
                s.words.insert(abi::COMMAND, 0x8000);
            }
            let value = match reg {
                2 => 0,
                3 if s.wrong_id => 0x118,
                3 => 0x128,
                0 => 0x1000,
                1 => 0x7849,
                0x13 => 0xc00,
                _ => panic!(),
            };
            s.words.insert(abi::DATA, value);
        });
    }
    fn call(name: &'static str) -> i32 {
        state(|s| {
            assert!(!s.irq);
            s.calls.push(name);
            s.fail
        })
    }
    pub fn set_address(mac: Option<&[u8; 6]>, addr: StaticIpv4) -> i32 {
        let rc = call(if mac.is_some() { "register" } else { "address" });
        if rc == 0 {
            set(abi::REGISTERED, 1);
            for (i, v) in [addr.ip, addr.mask, addr.gateway].into_iter().enumerate() {
                set(ETH + 0x10 + 4 * i, u32::from_le_bytes(v.octets()));
            }
        }
        rc
    }
    pub fn admin(up: bool) -> i32 {
        set(ETH + 0xd4, 16 + up as u32);
        call("admin")
    }
    pub fn dns(dns: [Ipv4Addr; 2]) -> i32 {
        for (i, ip) in dns.into_iter().enumerate() {
            set(ETH + 0x1c + 4 * i, u32::from_le_bytes(ip.octets()));
        }
        call("dns")
    }
    pub fn dhcp() -> i32 {
        call("dhcp")
    }
    pub fn status() -> [u32; 3] {
        call("status");
        [1, 1, 0]
    }
    pub fn set_default(_: Ipv4Addr) -> i32 {
        set(abi::DEFAULT, ETH as u32);
        call("route")
    }
    pub fn read_config(backup: bool) -> Result<Option<[u8; 22]>, Error> {
        Ok(state(|s| s.records[backup as usize]))
    }
    pub fn write_config(payload: &[u8; 6]) -> i32 {
        let rc = call("write");
        if rc != 0 {
            return rc;
        }
        // Independent, known CRC-32/ISO-HDLC vector for this record.
        let crc: u32 = match *payload {
            [1, 1, 0xef, 0, 0xef, 0] => 0x1004_e5fb,
            [0, 1, 0xef, 0, 0xef, 0] => 0xdb58_365e,
            _ => panic!("unexpected boot configuration: {payload:?}"),
        };
        let mut r = [0; 22];
        r[0] = 1;
        r[8..12].copy_from_slice(&crc.to_le_bytes());
        r[12] = 6;
        r[15] = 0x55;
        r[16..].copy_from_slice(payload);
        state(|s| {
            s.records[0] = Some(r);
            if !s.torn {
                s.records[1] = Some(r);
            }
        });
        0
    }
}

// The HAL intentionally exposes only one token across threads. Independent
// tests need independent simulated hardware even under the default test runner.
static TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn start() -> std::sync::MutexGuard<'static, ()> {
    let g = TEST.lock().unwrap();
    reset();
    g
}

#[test]
fn passive_and_fail_closed() {
    let _g = start();
    let mut eth = EthNetif::take().unwrap();
    assert!(matches!(EthNetif::take(), Err(EthError::Busy)));
    for &(a, v) in abi::PROBES {
        set(a, !v);
        assert_eq!(eth::snapshot(), Err(EthError::FirmwareMismatch));
        assert_eq!(eth.register(MAC, ADDRESS), Err(EthError::FirmwareMismatch));
        assert_eq!(eth.set_boot_enabled(true), Err(EthError::FirmwareMismatch));
        set(a, v);
    }
    state(|s| {
        assert!(s.calls.is_empty());
        assert!(s.commands.is_empty());
    });
    for (a, v) in [
        (abi::CONFIG, 0),
        (abi::HOST, 0),
        (abi::HOST + 4, 0),
        (abi::HOST + 4, 3),
        (abi::HOST + 4, 0x07330000),
        (abi::HOST + 4, 0xfffffffc),
        (abi::HOST + 0x28, 1),
        (abi::HOST + 0x10, 0),
        (BUS + 0x20, 0),
        (BUS + 0x24, 0),
        (BUS + 0x30, 0),
        (PHY + 0x2c, 1),
        (PHY + 0x18, 7),
    ] {
        reset();
        set(a, v);
        eth::snapshot().unwrap();
        assert_eq!(eth.probe(), Err(EthError::NotReady));
        assert_eq!(eth.register(MAC, ADDRESS), Err(EthError::NotReady));
        state(|s| {
            assert!(!s.reads.iter().any(|&a| a >= abi::EMAC as usize));
            assert!(s.calls.is_empty());
        });
    }
    reset();
    set(abi::CLOCK, 0x30007);
    assert_eq!(eth.probe(), Err(EthError::ClockMismatch));
    state(|s| assert!(!s.reads.contains(&abi::COMMAND)));
    drop(eth);
    let _again = EthNetif::take().unwrap();
}

#[test]
fn probe_bounds_and_separate_interrupt_read() {
    let _g = start();
    let mut eth = EthNetif::take().unwrap();
    assert_eq!(eth::snapshot().unwrap().phy, PHY as u32);
    state(|s| assert!(!s.reads.contains(&abi::CLOCK)));
    let p = eth.probe().unwrap();
    assert_eq!((p.id, p.bmcr, p.bmsr), (0x128, 0x1000, 0x7849));
    state(|s| assert_eq!(s.commands, [2, 3, 0, 1]));
    assert_eq!(eth.read_interrupt_status(), Ok(0xc00));
    state(|s| {
        assert_eq!(s.commands, [2, 3, 0, 1, 2, 3, 0x13]);
        s.commands.clear();
        s.wrong_id = true;
    });
    assert_eq!(eth.register(MAC, ADDRESS), Err(EthError::WrongPhy(0x118)));
    assert_eq!(eth.read_interrupt_status(), Err(EthError::WrongPhy(0x118)));
    state(|s| {
        assert_eq!(s.commands, [2, 3, 2, 3]);
        assert!(s.calls.is_empty());
    });
    reset();
    set(abi::COMMAND, 0x8000);
    assert_eq!(eth.probe(), Err(EthError::MdioBusy));
    reset();
    state(|s| s.stalled = true);
    assert_eq!(eth.probe(), Err(EthError::MdioTimeout));
    state(|s| {
        assert!(!s.irq);
        assert_eq!(s.commands, [2]);
        assert_eq!(s.reads.iter().filter(|&&a| a == abi::COMMAND).count(), 2049);
    });
}

#[test]
fn netif_preconditions_readback_and_global_route() {
    let _g = start();
    let mut eth = EthNetif::take().unwrap();
    assert_eq!(eth::dotted(Ipv4Addr::BROADCAST), *b"255.255.255.255\0");
    assert_eq!(eth::dotted(ADDRESS.ip), *b"192.0.2.20\0\0\0\0\0\0");
    assert_eq!(
        eth.register([1; 6], ADDRESS),
        Err(EthError::InvalidArgument)
    );
    assert_eq!(
        eth.register(
            MAC,
            StaticIpv4 {
                gateway: ADDRESS.ip,
                ..ADDRESS
            }
        ),
        Err(EthError::InvalidArgument)
    );
    assert_eq!(eth.set_static(ADDRESS), Err(EthError::NotRegistered));
    state(|s| s.no_net = true);
    assert_eq!(
        eth.register(MAC, ADDRESS),
        Err(EthError::Network(Error::NotInitialized))
    );
    state(|s| {
        s.no_net = false;
        s.busy = true;
    });
    assert_eq!(
        eth.register(MAC, ADDRESS),
        Err(EthError::Network(Error::WouldBlock))
    );
    state(|s| {
        assert!(s.calls.is_empty());
        s.busy = false;
        s.fail = 1;
    });
    assert_eq!(eth.register(MAC, ADDRESS), Err(EthError::Os(1)));
    reset();
    eth.register(MAC, ADDRESS).unwrap();
    assert_eq!(eth.register(MAC, ADDRESS), Err(EthError::AlreadyRegistered));
    eth.set_static(ADDRESS).unwrap();
    eth.set_up(true).unwrap();
    let dns = [ADDRESS.ip, ADDRESS.gateway];
    eth.set_dns(dns).unwrap();
    assert_eq!(eth.ip_config().unwrap().dns, dns);
    assert!(!eth.status().unwrap().link);
    state(|s| s.fail = -1);
    assert_eq!(eth.dhcp(), Err(EthError::Os(-1)));
    state(|s| s.fail = 0);
    set(ETH + 0x10, 0);
    assert_eq!(eth.dhcp(), Err(EthError::VerificationFailed));
    eth.set_static(ADDRESS).unwrap();
    set(abi::LIST, ETH as u32);
    set(ETH, WAN as u32);
    set(WAN + 0xd4, 17);
    set(WAN + 0x10, raw::word(ETH + 0x10));
    assert_eq!(eth.set_default(ADDRESS.ip), Err(EthError::InvalidArgument));
    set(WAN + 0x10, 0);
    set(WAN, WAN as u32);
    assert_eq!(eth.set_default(ADDRESS.ip), Err(EthError::NotReady));
    set(WAN, 0);
    eth.set_default(ADDRESS.ip).unwrap();
    state(|s| assert_eq!(s.calls.iter().filter(|&&c| c == "route").count(), 1));
}

#[test]
fn boot_pair_missing_crc_mismatch_torn_and_idempotence() {
    let _g = start();
    let mut eth = EthNetif::take().unwrap();
    assert_eq!(eth.boot_config(), Ok(None));
    assert_eq!(eth.set_boot_enabled(false), Ok(false));
    assert_eq!(eth.set_boot_enabled(true), Ok(true));
    assert_eq!(
        eth.boot_config(),
        Ok(Some(BootConfig {
            enable: 1,
            autoneg: 1,
            duplex: 0xef,
            speed: 0xef
        }))
    );
    assert_eq!(eth.set_boot_enabled(true), Ok(false));
    state(|s| {
        assert_eq!(s.calls, ["write"]);
    });
    assert_eq!(eth.set_boot_enabled(false), Ok(true));
    assert_eq!(eth.set_boot_enabled(false), Ok(false));
    state(|s| {
        assert_eq!(s.calls, ["write", "write"]);
        s.records[0].as_mut().unwrap()[8] ^= 1;
    });
    assert_eq!(eth.set_boot_enabled(false), Err(EthError::InvalidConfig));
    reset();
    // CRC-valid records with incomplete forced settings or gigabit speed.
    for (fields, crc) in [
        ([0, 0, 0xef, 0, 0xef, 0], 0xe638_1feeu32),
        ([0, 0, 1, 0, 0xe8, 3], 0x06d0_ee98),
    ] {
        let mut r = [0; 22];
        r[0] = 1;
        r[8..12].copy_from_slice(&crc.to_le_bytes());
        r[12..16].copy_from_slice(&0x5500_0006u32.to_le_bytes());
        r[16..].copy_from_slice(&fields);
        state(|s| s.records = [Some(r); 2]);
        assert!(eth.boot_config().unwrap().is_some());
        assert_eq!(eth.set_boot_enabled(true), Err(EthError::InvalidConfig));
        state(|s| assert!(s.calls.is_empty()));
    }
    reset();
    state(|s| s.torn = true);
    assert_eq!(eth.set_boot_enabled(true), Err(EthError::InvalidConfig));
    assert_eq!(eth.boot_config(), Err(EthError::InvalidConfig));
    state(|s| assert_eq!(s.calls, ["write"]));
}

#[test]
fn thumb_targets_match_both_export_tables() {
    // These columns are plain ASCII before the free-text notes in each CSV.
    let exports = include_str!("../../docs/abi/oslo_exports.csv");
    let bindings = include_str!("../../docs/abi/ql_symbols.csv");
    let mut pointers = HashMap::new();
    for row in exports.lines().filter(|s| s.contains(",yt8512h_ethnetif_")) {
        let cols: Vec<_> = row.split(',').collect();
        let ptr = usize::from_str_radix(&cols[2][2..], 16).unwrap();
        assert_eq!(ptr & 1, 1);
        assert!(pointers.insert(cols[5], ptr).is_none());
        let binding = bindings
            .lines()
            .find(|line| line.split(',').nth(1) == Some(cols[5]))
            .unwrap();
        assert!(
            binding
                .split(',')
                .nth(6)
                .unwrap()
                .eq_ignore_ascii_case(cols[2])
        );
    }
    assert_eq!(pointers.len(), 13);
    for (suffix, ptr) in [
        ("register", abi::REGISTER),
        ("set_addr", abi::SET_ADDR),
        ("set_dns", abi::SET_DNS),
        ("set_up", abi::UP),
        ("set_down", abi::DOWN),
        ("dhcp", abi::DHCP),
        ("set_defult_network_card", abi::SET_DEFAULT),
        ("status", abi::STATUS),
    ] {
        assert_eq!(pointers[format!("yt8512h_ethnetif_{suffix}").as_str()], ptr);
        assert!(abi::PROBES.iter().any(|&(address, _)| address == ptr & !3));
    }
}
