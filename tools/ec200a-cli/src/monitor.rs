//! The RX loop owns the only serial handle. The stdin thread can block in
//! ReadConsole without holding the port or delaying Ctrl+C teardown.
use crate::windows::{self, Device};
use anyhow::{Context, Result, bail, ensure};
use serialport::COMPort;
use std::{
    fs::{File, OpenOptions},
    io::{self, BufRead, Read, Write},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::System::Console::{CTRL_C_EVENT, SetConsoleCtrlHandler};
#[cfg(test)]
mod tests;

#[derive(clap::Args)]
pub struct Options {
    /// Explicit COM port instead of automatic REPL selection.
    #[arg(long, value_parser = windows::parse_port, value_name = "COMx")]
    port: Option<String>,
    #[arg(long, default_value_t = 115200, value_parser = clap::value_parser!(u32).range(1..))]
    baud: u32,
    /// Prefix received lines with UTC HH:MM:SS.mmm.
    #[arg(long)]
    timestamps: bool,
    /// Append the displayed RX stream to a file.
    #[arg(long)]
    log: Option<PathBuf>,
    /// Wait for a reset/replug. Never resend commands across connections.
    #[arg(long)]
    reconnect: bool,
}

static STOP: AtomicBool = AtomicBool::new(false);
unsafe extern "system" fn interrupt(event: u32) -> i32 {
    if event == CTRL_C_EVENT {
        STOP.store(true, Ordering::Relaxed);
        return 1;
    }
    0
}
struct CtrlC;
impl CtrlC {
    fn install() -> Result<Self> {
        // SAFETY: static callback, no borrowed state or I/O on the handler thread.
        if unsafe { SetConsoleCtrlHandler(Some(interrupt), 1) } == 0 {
            return Err(io::Error::last_os_error()).context("installing monitor Ctrl+C handler");
        }
        Ok(Self)
    }
}
impl Drop for CtrlC {
    fn drop(&mut self) {
        unsafe {
            SetConsoleCtrlHandler(Some(interrupt), 0);
        }
    }
}

#[derive(Debug, PartialEq)]
enum Link {
    Absent,
    Dump,
    Ready(String),
}
const DUMP_HINT: &str = "2C7C:6000 Ramdump detected. Use ec200a-cli ramdump --out <new-dir>";

// Pin automatic selection to the original parent across resets, even if its
// MI_20 is assigned a different COM number. Never open the Dump interface.
#[derive(Default)]
struct Selector {
    parent: Option<String>,
}
impl Selector {
    fn select(&mut self, devices: &[Device], explicit: Option<&str>) -> Result<Link> {
        let mut parents = devices.iter().filter(|d| d.usb_key() == "2C7C&PID_6005");
        let mut ports = devices
            .iter()
            .filter(|d| d.usb_key() == "2C7C&PID_6005&MI_20")
            .filter_map(Device::port);
        let dump = devices.iter().any(|d| d.usb_key() == "2C7C&PID_6000");
        if dump {
            return Ok(Link::Dump);
        }
        if let Some(port) = explicit {
            return Ok(Link::Ready(port.to_owned()));
        }
        let (parent, port) = (parents.next(), ports.next());
        ensure!(
            parents.next().is_none() && ports.next().is_none(),
            "ambiguous REPL, specify --port COMx"
        );
        if let (Some(parent), Some(port)) = (parent, port) {
            let id = self.parent.get_or_insert_with(|| parent.id.clone());
            if *id == parent.id {
                return Ok(Link::Ready(port.to_ascii_uppercase()));
            }
        }
        Ok(Link::Absent)
    }
}

// Stream even partial prompts. A split CRLF counts as one terminator. Keep
// framing state only, so a long line cannot grow an unbounded RX buffer.
#[derive(Default)]
struct Lines {
    mid_line: bool,
    cr: bool,
}
impl Lines {
    fn render(&mut self, bytes: &[u8], time: Option<Duration>) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        for &b in bytes {
            if b == b'\n' && self.cr {
                self.cr = false;
                continue;
            }
            if !self.mid_line
                && let Some(t) = time
            {
                let s = t.as_secs();
                write!(
                    out,
                    "[{:02}:{:02}:{:02}.{:03}] ",
                    s / 3600 % 24,
                    s / 60 % 60,
                    s % 60,
                    t.subsec_millis()
                )
                .unwrap();
            }
            self.cr = b == b'\r';
            self.mid_line = !matches!(b, b'\r' | b'\n');
            out.push(if self.cr { b'\n' } else { b });
        }
        out
    }
}
struct Output<W> {
    console: W,
    log: Option<File>,
    timestamps: bool,
    lines: Lines,
}
impl<W: Write> Output<W> {
    fn receive(&mut self, bytes: &[u8]) -> Result<()> {
        let now = self.timestamps.then(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
        });
        let data = self.lines.render(bytes, now);
        if let Some(log) = self.log.as_mut() {
            log.write_all(&data).context("writing monitor log")?;
            log.flush().context("flushing monitor log")?;
        }
        self.console.write_all(&data).context("writing stdout")?;
        self.console.flush().context("flushing stdout")
    }
}

// Session 0 means disconnected. Tag completed input lines so an old command
// cannot be transmitted to a newly opened handle, even if it was queued.
type Input = io::Result<(usize, Vec<u8>)>;
fn input_lines(source: impl BufRead, current: &AtomicUsize, tx: mpsc::SyncSender<Input>) {
    for line in source.lines() {
        let line = match line {
            Ok(s) => s,
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        let generation = current.load(Ordering::Acquire);
        if generation == 0 {
            eprintln!("Disconnected, input discarded");
            continue;
        }
        let mut bytes = line.trim_end_matches('\r').as_bytes().to_owned();
        bytes.extend_from_slice(b"\r\n");
        if tx.send(Ok((generation, bytes))).is_err() {
            return;
        }
    }
}

fn start_input(
    stdin: &mut Option<mpsc::SyncSender<Input>>,
    current: &Arc<AtomicUsize>,
) -> Result<()> {
    if let Some(tx) = stdin.take() {
        let id = current.clone();
        thread::Builder::new()
            .name("monitor-input".into())
            .spawn(move || input_lines(io::stdin().lock(), &id, tx))?;
    }
    Ok(())
}

// Only serial failures are eligible for reconnection. File/console errors
// propagate immediately. Timed reads bound the latency of stdin and Ctrl+C.
fn pump(
    port: &mut (impl Read + Write),
    output: &mut Output<impl Write>,
    input: &Receiver<Input>,
    generation: usize,
) -> Result<Option<io::Error>> {
    let mut buffer = [0; 4096];
    while !STOP.load(Ordering::Relaxed) {
        if let Ok(line) = input.try_recv() {
            let (id, bytes) = line.context("reading stdin")?;
            if id == generation
                && let Err(e) = port.write_all(&bytes)
            {
                return Ok(Some(e));
            }
        }
        match windows::read_serial(port, &mut buffer) {
            Ok(0) => (),
            Ok(n) => output.receive(&buffer[..n])?,
            Err(e) => return Ok(Some(e)),
        }
    }
    Ok(None)
}

pub fn take_over(name: &str, port: COMPort, pending: &[u8]) -> Result<()> {
    let options = Options {
        port: Some(name.into()),
        baud: 115200,
        timestamps: false,
        log: None,
        reconnect: false,
    };
    terminal(options, Some((name.to_owned(), port)), pending)
}
pub fn run(options: Options) -> Result<()> {
    terminal(options, None, &[])
}
fn terminal(a: Options, mut opened: Option<(String, COMPort)>, pending: &[u8]) -> Result<()> {
    let _ctrl = CtrlC::install()?;
    let log = a
        .log
        .map(|p| {
            OpenOptions::new()
                .append(true)
                .create(true)
                .open(&p)
                .with_context(|| format!("opening log {}", p.display()))
        })
        .transpose()?;
    let mut output = Output {
        console: io::stdout(),
        log,
        timestamps: a.timestamps,
        lines: Lines::default(),
    };
    output.receive(pending)?;
    let mut selector = Selector::default();
    let current = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = mpsc::sync_channel(16);
    let mut stdin = Some(tx);
    let mut generation = 0;
    let mut last = String::new();
    while !STOP.load(Ordering::Relaxed) {
        if opened.is_none() {
            let link = selector.select(&windows::devices()?, a.port.as_deref())?;
            let reason = match link {
                Link::Absent => "waiting for 2C7C:6005 MI_20".to_owned(),
                Link::Dump => DUMP_HINT.to_owned(),
                Link::Ready(name) => match windows::serial_at(&name, a.baud, 75, false) {
                    Ok(port) => {
                        opened = Some((name, port));
                        continue;
                    }
                    Err(e) => format!("{e:#}"),
                },
            };
            if !a.reconnect {
                bail!("{reason}");
            }
            // While waiting for the first device, drain stdin too. Do not send
            // lines typed while disconnected to a future device.
            start_input(&mut stdin, &current)?;
            if reason != last {
                eprintln!("{reason}");
                last = reason;
            }
            thread::sleep(Duration::from_millis(500));
            continue;
        }
        let (name, mut port) = opened.take().unwrap();
        last.clear();
        generation += 1;
        current.store(generation, Ordering::Release);
        start_input(&mut stdin, &current)?;
        eprintln!("Connected {name} @ {} 8N1 (Ctrl+C to exit)", a.baud);
        let error = pump(&mut port, &mut output, &rx, generation)?;
        current.store(0, Ordering::Release);
        drop(port);
        let Some(e) = error else { break };
        if !a.reconnect {
            return Err(e).with_context(|| format!("serial I/O on {name}"));
        }
        eprintln!("Disconnected {name}: {e}. Reconnecting...");
        if output.lines.mid_line {
            output.receive(b"\n")?;
        }
        output.lines = Lines::default();
        thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}
