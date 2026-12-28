//! Offline-only ARM image. Force retention of the control paths without
//! executing any of them. The diagnostic command reads fixed RAM only.
#![no_std]
#![no_main]

use ec200a_hal::{
    download,
    net::{
        self,
        eth::{self, EthNetif},
    },
    prelude::*,
};

#[ec200a_rt::entry]
fn main() -> ! {
    // Method items alone are zero-sized. Retain the callable ARM addresses.
    core::hint::black_box([
        net::init as *const (),
        EthNetif::take as *const (),
        EthNetif::probe as *const (),
        EthNetif::read_interrupt_status as *const (),
        EthNetif::boot_config as *const (),
        EthNetif::set_boot_enabled as *const (),
        EthNetif::register as *const (),
        EthNetif::set_static as *const (),
        EthNetif::set_dns as *const (),
        EthNetif::set_up as *const (),
        EthNetif::dhcp as *const (),
        EthNetif::ip_config as *const (),
        EthNetif::status as *const (),
        EthNetif::set_default as *const (),
    ]);
    let p = Peripherals::take().unwrap();
    // SAFETY: sole owner, task context, no receive callbacks.
    let rc = unsafe {
        port3::enable_tx();
        port3::open()
    };
    assert!(matches!(rc, 0 | -2));
    let mut repl = Port3::new(p.port3);
    let mut line = [0; 4];
    let mut used = 0;
    let mut byte = [0];
    loop {
        match repl.read(&mut byte) {
            Ok(1) if matches!(byte[0], b'\r' | b'\n') => {
                match line.get(..used) {
                    Some(b"PING") => {
                        let _ = repl.write_all(b"PONG\r\n");
                    }
                    Some(b"ETH") => {
                        let _ = core::hint::black_box(eth::snapshot());
                    }
                    Some(b"BOOT") => {
                        // SAFETY: explicit full line, no storage activity.
                        unsafe { download::enter_download() }
                    }
                    _ => {}
                }
                used = 0;
            }
            Ok(1) if used < line.len() => {
                line[used] = byte[0];
                used += 1;
            }
            Ok(0) => {
                let _ = Task::sleep_ms(50);
            }
            _ => used = line.len() + 1,
        }
    }
}
