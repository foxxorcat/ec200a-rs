#![no_std]
#![no_main]

use ec200a_hal::{download, prelude::*};

// The runtime starts this task only after checking the BETA0905 hand-off.
#[ec200a_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    // SAFETY: sole REPL owner, task context, no RX callback installed.
    let rc = unsafe {
        port3::enable_tx();
        port3::open()
    };
    if !matches!(rc, 0 | -2) {
        loop {
            let _ = Task::sleep_ms(1000);
        }
    }
    let mut repl = Port3::new(p.port3);
    let _ = repl.write_all(b"EC200A ready\r\n");
    serve(repl)
}

fn serve(mut repl: Port3<'_>) -> ! {
    let mut line = [0; 32];
    let mut used = 0;
    let mut buf = [0; 64];
    loop {
        let Ok(n) = repl.read(&mut buf) else {
            used = line.len() + 1;
            let _ = Task::sleep_ms(50);
            continue;
        };
        for &byte in &buf[..n] {
            if matches!(byte, b'\r' | b'\n') {
                // Reject the entire line after an overflow or RX error.
                match line.get(..used) {
                    Some(b"PING") => {
                        let _ = repl.write_all(b"PONG\r\n");
                    }
                    Some(b"BOOT") => {
                        // SAFETY: explicit full command, no storage activity.
                        unsafe { download::enter_download() }
                    }
                    _ => {}
                }
                used = 0;
            } else if used <= line.len() {
                if let Some(slot) = line.get_mut(used) {
                    *slot = byte;
                }
                used += 1;
            }
        }
    }
}
