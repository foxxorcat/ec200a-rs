//! Full external ARM probe. Build and audit offline, never run it on a module.
#![no_std]
#![no_main]

use core::sync::atomic::{AtomicBool, Ordering};
use ec200a_hal::{download, prelude::*};

static ALIVE: AtomicBool = AtomicBool::new(false);

#[embassy_executor::main(entry = "ec200a_rt::entry", executor = "ec200a_rt::embassy::Executor")]
async fn main(spawner: embassy_executor::Spawner) {
    let _worker = spawn_task!(
        name = "worker",
        priority = 101,
        stack = 4096,
        context = 250,
        |period: u32| {
            loop {
                ALIVE.store(true, Ordering::Release);
                let _ = Task::sleep_ms(period);
            }
        }
    )
    .unwrap();
    spawner.spawn(console().unwrap());
    core::future::pending::<()>().await;
}

#[embassy_executor::task]
async fn console() {
    let p = Peripherals::take().unwrap();
    // SAFETY: sole owner, task context, callback installed only after open.
    let rc = unsafe {
        port3::enable_tx();
        port3::open()
    };
    assert!(matches!(rc, 0 | -2));
    let mut repl = Port3::new_async(p.port3).unwrap();
    let mut line = [0; 4];
    let mut used = 0;
    let mut byte = [0];
    loop {
        match repl.read_async(&mut byte).await {
            Ok(1) if matches!(byte[0], b'\r' | b'\n') => {
                match line.get(..used) {
                    Some(b"PING") if ALIVE.load(Ordering::Acquire) => {
                        let _ = repl.write_all(b"PONG\r\n");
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
            Ok(0) => (),
            _ => used = line.len() + 1, // Discard through the next newline.
        }
    }
}
