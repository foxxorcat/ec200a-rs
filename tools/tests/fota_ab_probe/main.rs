//! Standalone lab image for test_fota_ab.py. The operator owns Port3 and the
//! independently authenticated release manifest. Never pipe a package source
//! into the command channel. No write, submission or reset at startup.
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod protocol;

use ec200a_hal::{
    StaticCell,
    console::Console,
    fota::{self, Confirm, PACKAGE_PATH, Package, Writer},
    fs::{
        Fs,
        nv::{NvStoreV2, NvWorkspace},
    },
    pm,
    prelude::*,
    sys,
};
use protocol::{CHUNK, Command, Input, Manifest, Port, Step, Token};

const VERSION: &str = include_str!("version.txt");
static NV: StaticCell<NvWorkspace<512>> = StaticCell::new();

impl Port for Console<'_> {
    fn ticks(&self) -> u32 {
        systicks()
    }
    fn connected(&self) -> bool {
        pm::usb_connected()
    }
    fn empty(&self) -> bool {
        matches!(self.available(), Ok(0))
    }
    fn poll(&mut self, buf: &mut [u8]) -> Result<usize, ()> {
        let rc = self.try_read(buf);
        if !matches!(rc, Ok(1..)) {
            Task::sleep_ms(10).map_err(|_| ())?;
        }
        rc.map_err(|_| ())
    }
    fn send(&mut self, bytes: &[u8]) -> Result<(), ()> {
        self.write_all(bytes).map_err(|_| ())
    }
}

fn version(io: &mut Console<'_>) -> Result<(), ()> {
    io.send(VERSION.as_bytes())?;
    io.send(b" BETA0002/BETA0905 fw=")?;
    match sys::firmware_version() {
        Ok(fw)
            if fw
                .as_bytes()
                .iter()
                .all(|b| b.is_ascii_graphic() || *b == b' ') =>
        {
            io.send(fw.as_bytes())?
        }
        _ => io.send(b"unavailable")?,
    }
    io.send(b"\r\n")
}

#[inline(never)]
fn sentinel(
    io: &mut Console<'_>,
    fs: &mut Fs<'_>,
    work: &mut NvWorkspace<512>,
    write: Option<Token>,
) -> Result<(), ()> {
    let mut store: NvStoreV2<512> = fs.nv_v2("fota_ab_probe").map_err(|_| ())?;
    if let Some(t) = &write {
        store.save(work, t.bytes()).map_err(|_| ())?;
    }
    let Some(record) = store.load(work).map_err(|_| ())? else {
        return if write.is_none() {
            io.send(b"NV missing\r\n")
        } else {
            Err(())
        };
    };
    let token = Token::parse(record.data)?;
    if write.is_some_and(|expected| expected != token) {
        return Err(());
    }
    let mut buf = [0; 64];
    let mut out = &mut buf[..];
    write!(
        out,
        "NV slot={:?} seq={} token=",
        record.slot, record.sequence
    )
    .map_err(|_| ())?;
    let used = 64 - out.len();
    io.send(&buf[..used])?;
    io.send(token.bytes())?;
    io.send(b"\r\n")
}

fn checked<T>(io: &mut Console<'_>, result: Result<T, fota::Error>) -> Result<T, ()> {
    result.map_err(|error| {
        let mut buf = [0; 64];
        let mut out = &mut buf[..];
        if writeln!(out, "ERR FOTA {error:?}\r").is_ok() {
            let used = 64 - out.len();
            let _ = io.send(&buf[..used]);
        }
    })
}

// A single synchronous owner holds the HAL lease from truncation through #105.
// Dropping it never cleans up, retries, enters download mode or resets.
#[inline(never)]
fn update(
    io: &mut Console<'_>,
    input: &mut Input,
    fs: &mut Fs<'_>,
    release: Manifest,
) -> Result<(), ()> {
    let package = checked(
        io,
        Package::from_trusted_manifest(release.len, release.sha256),
    )?;
    let mut writer = checked(io, Writer::create(fs, PACKAGE_PATH, package))?;
    let mut left = release.len;
    let mut data = [0; CHUNK];
    while left != 0 {
        io.send(b"READY HEX\r\n")?;
        let n = input.chunk(io, &mut data, left)?;
        checked(io, writer.write(&data[..n]))?;
        left -= n as u32;
    }
    io.send(b"STAGED FOTA VERIFY\r\n")?;
    input.verify(io)?;
    let verified = checked(io, writer.verify())?;
    io.send(b"VERIFIED #104=0, FOTA COMMIT within 30s\r\n")?;
    input.permit(io, Step::Commit)?;
    let returned = checked(io, fota::commit_update(verified, Confirm::PersistUpdate))?;
    io.send(b"#105=0 installation unknown, FOTA REBOOT within 30s\r\n")?;
    input.permit(io, Step::Reboot)?;
    // No acknowledgement enqueued between the operator's final drain and #92.
    checked(io, returned.reboot(sys::ShutdownReady::Drained))?;
    Ok(())
}

#[ec200a_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let Ok(mut io) = Port3::open(p.port3) else {
        loop {
            let _ = Task::sleep_ms(1000);
        }
    };
    let mut fs = Fs::new(p.fs);
    let work = NV.try_init_with(NvWorkspace::new).unwrap();
    let mut input = Input::new();
    let mut locked = false;
    let _ = io.send(b"Ready. VER\r\n");
    loop {
        let result = match input.command(&mut io, locked) {
            Ok(Command::Ping) => io.send(b"PONG\r\n"),
            Ok(Command::Version) => version(&mut io),
            Ok(Command::Check) => sentinel(&mut io, &mut fs, work, None),
            Ok(Command::Write(t)) => sentinel(&mut io, &mut fs, work, Some(t)),
            Ok(Command::Download) => io.enter_download(),
            Ok(Command::Receive(release)) => {
                // No retries or alternate reset path after any staging attempt.
                locked = true;
                let _ = update(&mut io, &mut input, &mut fs, release);
                io.send(b"STOP inspect state, read-only this boot\r\n")
            }
            Err(()) => Err(()),
        };
        if result.is_err() {
            let _ = io.send(b"ERR command, confirmation or I/O\r\n");
        }
    }
}
