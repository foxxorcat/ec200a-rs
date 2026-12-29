#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use ec200a_hal::{console::Console, prelude::*};

// The runtime starts this task only after checking the BETA0905 hand-off.
#[ec200a_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let Ok(mut repl) = Port3::open(p.port3) else {
        loop {
            let _ = Task::sleep_ms(1000);
        }
    };
    let _ = repl.write_all(b"EC200A ready\r\n");
    serve(repl)
}

fn serve(mut repl: Console<'_>) -> ! {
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
                    Some(b"BOOT") => repl.enter_download(),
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
