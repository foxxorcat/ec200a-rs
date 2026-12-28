//! Synchronous ConPTY pipes, drained independently of the SWDConsole process.
//! Windows 10 can block in ClosePseudoConsole until the output pipe is drained.
use anstyle_parse::{Params, Parser, Perform};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{OsStr, OsString},
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    sync::mpsc,
    thread,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON},
        Threading::*,
    },
};

struct Console(HPCON);
impl Drop for Console {
    fn drop(&mut self) {
        // SAFETY: this is the only owner of the successfully created HPCON.
        unsafe { ClosePseudoConsole(self.0) }
    }
}
struct Attributes(Vec<usize>);
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: allocation stays aligned and live until the list is deleted.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) }
    }
}
fn ok(rc: i32) -> io::Result<()> {
    if rc == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn wide(value: &OsStr) -> Result<Vec<u16>> {
    let mut w: Vec<_> = value.encode_wide().collect();
    ensure!(!w.contains(&0), "embedded NUL in process argument");
    w.push(0);
    Ok(w)
}

pub(super) struct Process(OwnedHandle);
impl Process {
    fn spawn(exe: &Path, args: &OsStr, dir: &Path, console: &Console) -> Result<Self> {
        let mut line = OsString::from("\"");
        line.push(exe);
        line.push("\" ");
        line.push(args);
        let (image, mut command, cwd) =
            (wide(exe.as_os_str())?, wide(&line)?, wide(dir.as_os_str())?);
        // SAFETY: the first call sizes the one-entry attribute list. All buffers
        // and the HPCON outlive CreateProcessW. No pipe handles are inherited.
        unsafe {
            let mut size = 0;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
            ensure!(size > 0, "missing process attribute size");
            let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
            let list = storage.as_mut_ptr().cast();
            ok(InitializeProcThreadAttributeList(list, 1, 0, &mut size))
                .context("InitializeProcThreadAttributeList")?;
            let _guard = Attributes(storage);
            ok(UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                console.0 as _,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            ))
            .context("attach ConPTY to child")?;
            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            si.lpAttributeList = list;
            // Explicit null std handles let ConPTY supply the console handles.
            // Without this flag Win10 can propagate the host's redirected pipes.
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            ok(CreateProcessW(
                image.as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT,
                null(),
                cwd.as_ptr(),
                &si.StartupInfo,
                &mut pi,
            ))
            .context("CreateProcessW with ConPTY")?;
            drop(OwnedHandle::from_raw_handle(pi.hThread as _));
            Ok(Self(OwnedHandle::from_raw_handle(pi.hProcess as _)))
        }
    }
    pub(super) fn exited(&self) -> io::Result<bool> {
        // SAFETY: borrowed handle stays valid throughout this non-blocking poll.
        match unsafe { WaitForSingleObject(self.0.as_raw_handle() as _, 0) } {
            WAIT_TIMEOUT => Ok(false),
            WAIT_OBJECT_0 => Ok(true),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

// Keep one parser across reads, including partial UTF-8, OSC, CSI and DCS.
#[derive(Default)]
struct Lines {
    pending: String,
    ready: Vec<String>,
}
impl Lines {
    fn finish(&mut self) {
        if !self.pending.is_empty() {
            self.ready.push(std::mem::take(&mut self.pending));
        }
    }
}
impl Perform for Lines {
    fn print(&mut self, c: char) {
        self.pending.push(c);
    }
    fn execute(&mut self, byte: u8) {
        match byte {
            b'\r' | b'\n' => self.finish(),
            b'\t' => self.pending.push(' '),
            8 => {
                self.pending.pop();
            }
            _ => (),
        }
    }
    fn csi_dispatch(&mut self, _: &Params, _: &[u8], _: bool, action: u8) {
        // ConPTY may address the cursor instead of emitting a literal CR/LF.
        if matches!(action, b'H' | b'f' | b'G' | b'E' | b'F' | b'A' | b'B') {
            self.finish();
        }
    }
}

pub(super) enum Event {
    Text(String),
    Idle,
    Error(io::Error),
}

// Start the reader before the child. Never wait for EOF before closing the
// console, and never close the console while its client is still running.
fn run(
    exe: &Path,
    args: &OsStr,
    dir: &Path,
    mut raw: impl Write + Send + 'static,
    mut handle: impl FnMut(&Process, Event),
) -> Result<i32> {
    let (input, writer) = io::pipe()?;
    let (mut output, sink) = io::pipe()?;
    let mut hpc = 0;
    // SAFETY: synchronous pipe endpoints remain live through creation. ConPTY
    // takes its own references, so the parent must release both local copies.
    let hr = unsafe {
        CreatePseudoConsole(
            COORD { X: 512, Y: 384 },
            input.as_raw_handle() as _,
            sink.as_raw_handle() as _,
            0,
            &mut hpc,
        )
    };
    ensure!(hr >= 0, "CreatePseudoConsole HRESULT {hr:#x}");
    let console = Console(hpc);
    drop((input, sink));
    let (tx, rx) = mpsc::channel();
    let reader = thread::Builder::new()
        .name("conpty-output".into())
        .spawn(move || {
            let mut buf = [0; 8192];
            let mut logging = true;
            loop {
                let n = match output.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == io::ErrorKind::BrokenPipe => break,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        break;
                    }
                };
                if logging && let Err(e) = raw.write_all(&buf[..n]) {
                    logging = false;
                    let _ = tx.send(Err(e));
                }
                // Unbounded channel: a slow logger or USB recheck cannot block ConPTY.
                let _ = tx.send(Ok(buf[..n].to_vec()));
            }
        })?;
    let process = match Process::spawn(exe, args, dir, &console) {
        Ok(process) => process,
        Err(e) => {
            drop((writer, console));
            let _ = reader.join();
            return Err(e);
        }
    };
    let mut live = Some((writer, console));
    let mut parser: Parser = Parser::default();
    let mut lines = Lines::default();
    let mut eof = false;
    while live.is_some() || !eof {
        if live.is_some() {
            // Closing the console could terminate a still-active burn. A wait
            // error invalidates success but does not authorize an early close.
            match process.exited() {
                Ok(true) => drop(live.take()),
                Ok(false) => (),
                Err(e) => handle(&process, Event::Error(e)),
            }
        }
        if eof {
            thread::sleep(Duration::from_millis(25));
            continue;
        }
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(Ok(bytes)) => {
                for b in bytes {
                    parser.advance(&mut lines, b);
                }
            }
            Ok(Err(e)) => handle(&process, Event::Error(e)),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                eof = true;
                lines.finish();
                if live.is_some() && !matches!(process.exited(), Ok(true)) {
                    handle(
                        &process,
                        Event::Error(io::Error::other("premature ConPTY EOF")),
                    );
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // A waiting prompt may have no final newline in a screen update.
                if lines
                    .pending
                    .to_ascii_lowercase()
                    .contains("please plug in usb device")
                {
                    lines.finish();
                }
                handle(&process, Event::Idle);
            }
        }
        for line in lines.ready.drain(..) {
            handle(&process, Event::Text(line));
        }
    }
    reader
        .join()
        .map_err(|_| anyhow::anyhow!("ConPTY reader panicked"))?;
    let mut code = 0;
    // SAFETY: the process has signalled and its handle is still owned here.
    ok(unsafe { GetExitCodeProcess(process.0.as_raw_handle() as _, &mut code) })
        .context("GetExitCodeProcess")?;
    Ok(code as i32)
}

pub(super) fn vendor(
    exe: &Path,
    blf: &Path,
    dir: &Path,
    timeout: u32,
    raw: std::fs::File,
    handle: impl FnMut(&Process, Event),
) -> Result<i32> {
    // Both paths denote existing files, so cannot contain quotes or end with a slash.
    let mut args = OsString::from("-f \"");
    args.push(blf);
    args.push(format!("\" -n 1 -t {timeout}"));
    run(exe, &args, dir, raw, handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_vt_and_progress_updates() {
        let mut parser: Parser = Parser::default();
        let mut lines = Lines::default();
        let chunks: &[&[u8]] = &[
            b"\x1b]0;failed please plug in USB device\x07\x1b[?25l\x1b[3",
            b"2mInitializeBL su\x1b[0mccessfully\r\n\x1b]2;timeout\x1b",
            b"\\please plug in USB device\x1b[3;1H10%\r20%\r\n\x1b[K",
            b"\xe4\xb8",
            b"\xad\nDownload Completed successfully",
        ];
        for chunk in chunks {
            for &b in *chunk {
                parser.advance(&mut lines, b);
            }
        }
        lines.finish();
        assert_eq!(
            lines.ready,
            [
                "InitializeBL successfully",
                "please plug in USB device",
                "10%",
                "20%",
                "中",
                "Download Completed successfully"
            ]
        );
        let mut status = super::super::Progress::default();
        assert_eq!(
            lines.ready.iter().filter(|l| status.line(l, false)).count(),
            1
        );
        assert!(status.confirmed(false, Some(0)));
    }

    // Run this same test executable under the pseudoconsole. No shell is required.
    #[test]
    fn console_fixture() {
        use std::io::IsTerminal;
        if !std::env::args_os().any(|a| a == "--exact") || !io::stdout().is_terminal() {
            return;
        }
        println!("fixture-console");
        println!("InitializeBL successfully");
        println!("please plug in USB device");
        thread::sleep(Duration::from_millis(700));
        println!("fixture-timeout");
    }

    #[test]
    fn local_child_reports_before_exit_and_drains_tail() -> Result<()> {
        // A console-only fixture. Does not launch the vendor tool or enumerate devices.
        let dir = crate::common::test_dir("ConPTY & spaces");
        let exe = std::env::current_exe()?;
        let args = OsStr::new("--exact flash::windows::conpty::tests::console_fixture --nocapture");
        let mut live_prompt = false;
        let mut output = Vec::new();
        let raw = dir.path().join("output");
        let code = run(
            &exe,
            args,
            dir.path(),
            std::fs::File::create_new(&raw)?,
            |child, ev| match ev {
                Event::Text(s) => {
                    if s.contains("please plug in USB device") {
                        live_prompt = matches!(child.exited(), Ok(false));
                    }
                    output.push(s);
                }
                Event::Error(e) => output.push(format!("error {e}")),
                Event::Idle => (),
            },
        )?;
        let vt = std::fs::read(raw)?;
        assert!(vt.contains(&0x1b));
        assert!(
            output.iter().any(|s| s.contains("fixture-console")),
            "{output:?}"
        );
        assert_eq!(code, 0);
        assert!(live_prompt, "{output:?}");
        assert!(
            output.iter().any(|s| s.contains("fixture-timeout")),
            "{output:?}"
        );
        assert!(
            !output.iter().any(|s| s.starts_with("error ")),
            "{output:?}"
        );
        Ok(())
    }
}
