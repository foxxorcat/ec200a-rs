//! EC200A-CNHA + YT8512H, PHYAD 0. Start with ETH SNAP and ETH CFG.
//! Use an isolated LAN, a unique MAC and an independent supply. Quiesce all
//! other networking before changing the interface or measuring sleep current.
#![no_std]
#![no_main]

mod commands;
mod sleep;

use commands::{Change, Command, Input};
use core::net::Ipv4Addr;
use ec200a_hal::{
    adc::{Adc, Channel},
    download,
    net::{
        self,
        eth::{self, EthNetif, StaticIpv4},
    },
    pm::Pm,
    prelude::*,
    sys,
};

fn address([ip, mask, gateway]: [Ipv4Addr; 3]) -> StaticIpv4 {
    StaticIpv4 { ip, mask, gateway }
}

fn ethernet(cmd: Command, repl: &mut Port3<'_>) -> Result<(), eth::Error> {
    if cmd == Command::Snap {
        let _ = writeln!(repl, "ETH SNAP {:x?}\r", eth::snapshot()?);
        return Ok(());
    }
    let mut eth = EthNetif::take()?;
    match cmd {
        Command::Cfg => {
            let _ = writeln!(repl, "ETH CFG {:?}\r", eth.boot_config()?);
        }
        Command::Probe => {
            let phy = eth.probe()?;
            let _ = writeln!(
                repl,
                "ETH PROBE PHYID={:04x}:{:04x} expected=0000:0128 BMCR={:04x} BMSR={:04x}\r",
                phy.id >> 16,
                phy.id as u16,
                phy.bmcr,
                phy.bmsr
            );
            if phy.id != 0x128 {
                return Err(eth::Error::WrongPhy(phy.id));
            }
        }
        Command::Confirmed(Change::BootEnabled(on)) => {
            let changed = eth.set_boot_enabled(on)?;
            let _ = writeln!(repl, "ETH next boot enable={on} NV changed={changed}\r");
        }
        _ => {
            // No implicit registration, PDP, DHCP, routing or persistent writes.
            net::init().map_err(eth::Error::Network)?;
            match cmd {
                Command::Confirmed(Change::Register(mac, args)) => {
                    eth.register(mac, address(args))?
                }
                Command::Confirmed(Change::Default(ip)) => {
                    eth.set_default(ip)?;
                    let _ = writeln!(repl, "ETH DEFAULT {ip}\r");
                }
                Command::Static(args) => eth.set_static(address(args))?,
                Command::Dhcp => {
                    eth.dhcp()?;
                }
                Command::Status => {
                    // Vendor status may consume a latch or wait indefinitely.
                    let _ = writeln!(repl, "ETH STATUS {:?}\r", eth.status()?);
                }
                _ => return Err(eth::Error::InvalidArgument),
            }
            let _ = writeln!(repl, "ETH IP {:?}\r", eth.ip_config()?);
        }
    }
    Ok(())
}

fn prompt(repl: &mut Port3<'_>, change: Change) -> bool {
    let warning = match change {
        Change::BootEnabled(_) => "writes NV for next boot, no reset",
        Change::Register(..) => "registration may rewrite NV and interrupt traffic",
        Change::Default(_) => "changes global routing and may change DNS and cellular service",
        Change::Sleep => "independent VBAT required, disconnect USB only when prompted",
    };
    writeln!(
        repl,
        "{warning}. Within 30 s send {}\r",
        change.confirmation()
    )
    .is_ok()
}

#[ec200a_rt::entry]
fn main() -> ! {
    let mut p = Peripherals::take().unwrap();
    // SAFETY: sole REPL owner, task context, no RX callback installed.
    let rc = unsafe {
        port3::enable_tx();
        port3::open()
    };
    assert!(matches!(rc, 0 | -2));
    let mut repl = Port3::new(p.port3);
    let pm = Pm::new(p.pm);
    let mut last_sleep: Option<sleep::Report> = None;
    let mut input = Input::new();
    let mut buf = [0; 128];
    let _ = repl.write_all(b"EC200A ready. Start with ETH SNAP and ETH CFG.\r\n");
    loop {
        // Blocking Port3 reads normally wait forever. Keep polling expiry and
        // cable state while armed, even if the user sends no more characters.
        if input.waiting() {
            input.expire(systicks());
            // SAFETY: this task owns the open Port3, no other reader exists.
            let available = unsafe { port3::rx_len() };
            if available < 0 || !pm.usb_connected() {
                input.corrupt();
            } else if available == 0 {
                let _ = Task::sleep_ms(50);
                continue;
            }
        }
        let Ok(n) = repl.read(&mut buf) else {
            input.corrupt();
            let _ = Task::sleep_ms(50);
            continue;
        };
        for (i, &byte) in buf[..n].iter().enumerate() {
            let Some(cmd) = input.feed(byte, systicks()) else {
                continue;
            };
            match cmd {
                Command::Ping => {
                    let _ = repl.write_all(b"PONG\r\n");
                }
                Command::Boot => {
                    // SAFETY: complete line, no concurrent storage or network work.
                    unsafe { download::enter_download() }
                }
                Command::Sys => {
                    let _ = writeln!(
                        repl,
                        "SYS on={:?} down={:?} heap_free={} ticks_5ms={}\r",
                        sys::power_on_reason(),
                        sys::power_down_reason(),
                        sys::heap_free(),
                        systicks()
                    );
                    for (name, value) in [
                        ("model", sys::model()),
                        ("firmware", sys::firmware_version()),
                    ] {
                        let text = value
                            .as_ref()
                            .ok()
                            .and_then(|v| core::str::from_utf8(v.as_bytes()).ok());
                        let _ = writeln!(repl, "{name}={}\r", text.unwrap_or("unavailable"));
                    }
                }
                Command::Pm => {
                    let _ = writeln!(
                        repl,
                        "PM {:?} last_sleep_d2_delta={last_sleep:?}\r",
                        pm.snapshot()
                    );
                }
                Command::Adc => {
                    let samples = Adc::new(p.adc.reborrow()).and_then(|mut adc| {
                        Ok([
                            adc.read_timed(Channel::Adc0)?,
                            adc.read_timed(Channel::Adc1)?,
                        ])
                    });
                    let _ = writeln!(repl, "ADC [0,1] {samples:?}\r");
                }
                Command::Ask(change) => {
                    // A confirmation must be a separate request after the prompt.
                    if buf[i + 1..n].iter().all(|b| matches!(b, b'\r' | b'\n'))
                        && pm.usb_connected()
                        && prompt(&mut repl, change)
                    {
                        input.arm(change, systicks());
                    } else {
                        let _ = repl.write_all(b"ERR send one command at a time\r\n");
                    }
                }
                Command::Confirmed(_) if !pm.usb_connected() => {
                    let _ = repl.write_all(b"ERR USB unavailable\r\n");
                }
                Command::Confirmed(Change::Sleep) => {
                    last_sleep = Some(sleep::measure(
                        &pm,
                        || {
                            repl.write_all(b"Unplug USB now within 10 s. Reconnect after 70 s and query PM.\r\n").is_ok()
                        },
                        |ms| Task::sleep_ms(ms).is_ok(),
                    ));
                    if pm.usb_connected() {
                        let _ = writeln!(repl, "PM last_sleep_d2_delta={last_sleep:?}\r");
                    }
                }
                Command::Invalid => {
                    let _ = repl.write_all(
                        b"ERR invalid command or confirmation\r\n\
                          ETH REGISTER <mac> <ip> <mask> <gateway>\r\n\
                          ETH STATIC <ip> <mask> <gateway> | ETH DEFAULT <ipv4>\r\n",
                    );
                }
                _ => {
                    if let Err(e) = ethernet(cmd, &mut repl) {
                        let _ =
                            writeln!(repl, "ETH ERR {e:?}. Stop and inspect before continuing.\r");
                    }
                }
            }
        }
    }
}
