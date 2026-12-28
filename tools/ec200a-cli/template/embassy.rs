//! Async USB console. Keep blocking driver work on a separate ThreadX task.
#![no_std]
#![no_main]

use core::sync::atomic::{AtomicU32, Ordering};
use ec200a_hal::{download, prelude::*};

static WORK: AtomicU32 = AtomicU32::new(0);

#[embassy_executor::main(entry = "ec200a_rt::entry", executor = "ec200a_rt::embassy::Executor")]
async fn main(spawner: embassy_executor::Spawner) {
    let _worker = spawn_task!(
        name = "worker",
        priority = 101,
        stack = 4096,
        context = 250,
        |period: u32| {
            loop {
                WORK.fetch_add(1, Ordering::Relaxed);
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
    let mut repl = Port3::new(p.port3);
    // read_async falls back to timed waits if RX notifications are unavailable.
    let _ = repl.enable_async();
    let _ = embedded_io_async::Write::write_all(&mut repl, b"EC200A async ready\r\n").await;
    let mut line = [0; 16];
    let mut used = 0;
    let mut byte = [0];
    loop {
        match repl.read_async(&mut byte).await {
            Ok(1) if matches!(byte[0], b'\r' | b'\n') => {
                match line.get(..used) {
                    Some(b"PING") => {
                        let _ = embedded_io_async::Write::write_all(&mut repl, b"PONG\r\n").await;
                    }
                    Some(b"WORK") => {
                        let mut buf = [0; 32];
                        let mut free = &mut buf[..];
                        if writeln!(free, "worker ticks={}\r", WORK.load(Ordering::Relaxed)).is_ok()
                        {
                            let used = 32 - free.len();
                            let _ =
                                embedded_io_async::Write::write_all(&mut repl, &buf[..used]).await;
                        }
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
            Ok(_) => used = line.len() + 1, // Discard through the next newline.
            Err(_) => {
                used = line.len() + 1;
                embedded_hal_async::delay::DelayNs::delay_ms(&mut Delay, 50).await;
            }
        }
    }
}
