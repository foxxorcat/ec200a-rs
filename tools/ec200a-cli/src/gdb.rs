//! Offline GDB launcher. Only local operators supply -ex commands. No dump path
//! or crash text is interpolated into the GDB command file or shell command.
use crate::{Path, PathBuf, cfi, create, dump::Image, env, fs, io, rsp, scratch, sha256};
use anyhow::{Context, Result, ensure};
use std::{
    io::Read,
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    process::Command,
};
#[derive(clap::Args)]
pub struct Options {
    /// Original BETA0905 Dump directory.
    #[arg(long, value_name = "DIR", required_unless_present_any = ["crash", "session"], conflicts_with = "crash")]
    ramdump: Option<PathBuf>,
    /// Black-box text log, or - for stdin (standalone TCP server only).
    #[arg(long, value_name = "FILE", required_unless_present_any = ["ramdump", "session"])]
    crash: Option<PathBuf>,
    #[arg(long, hide = true, requires = "stdio", conflicts_with_all = ["elf", "ramdump", "crash"])]
    session: bool,
    /// Bind one loopback connection (standalone default 127.0.0.1:2333).
    #[arg(long, conflicts_with = "stdio")]
    listen: Option<String>,
    /// Serve RSP over stdin/stdout instead of TCP.
    #[arg(long)]
    stdio: bool,
    /// Launch GDB with this APP ELF, using a private pipe by default.
    #[arg(long)]
    elf: Option<PathBuf>,
    /// Detach and exit after the GDB commands.
    #[arg(long, requires = "elf")]
    batch: bool,
    /// GDB command, repeatable. Also accepts -ex COMMAND.
    #[arg(long = "ex", requires = "elf", value_name = "COMMAND",
        allow_hyphen_values = true, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub(crate) commands: Vec<String>,
}
fn bind(s: &str) -> Result<TcpListener> {
    let addr: SocketAddrV4 = s.parse()?;
    ensure!(
        *addr.ip() == Ipv4Addr::LOCALHOST,
        "only 127.0.0.1 is allowed"
    );
    Ok(TcpListener::bind(addr)?)
}
fn tcp(img: &Image, server: TcpListener) -> io::Result<()> {
    let (conn, _) = server.accept()?;
    conn.set_nodelay(true)?;
    rsp::serve(img, &conn, &conn)
}
pub fn run(a: Options, sdk_root: Option<&Path>) -> Result<()> {
    // The GDB pipe receives the same input via the environment, never a shell argument.
    let (kind, path) = if a.session {
        let kind = env::var("EC200A_SESSION_KIND")?;
        ensure!(
            matches!(kind.as_str(), "--ramdump" | "--crash"),
            "unknown snapshot type"
        );
        let path = env::var_os("EC200A_SESSION_PATH").context("missing snapshot path")?;
        (kind, PathBuf::from(path))
    } else if let Some(dir) = a.ramdump {
        ("--ramdump".into(), dir)
    } else {
        ("--crash".into(), a.crash.context("missing --crash")?)
    };
    let (img, digest) = if kind == "--ramdump" {
        let img = Image::load(&path).with_context(|| format!("loading {}", path.display()))?;
        let hash = sha256(&img.ddr);
        if !a.session {
            eprintln!(
                "EE type={} checksum={:#06x} contexts={} FATAL text: {:?}",
                img.kind,
                img.checksum,
                img.tasks.len(),
                img.fatal
            );
            for w in &img.warnings {
                eprintln!("WARNING: {w}")
            }
        }
        (img, hash)
    } else {
        let data = if path == Path::new("-") {
            ensure!(
                !a.stdio && a.elf.is_none(),
                "stdin crash input requires a standalone TCP server"
            );
            let mut data = vec![];
            io::stdin().read_to_end(&mut data)?;
            data
        } else {
            fs::read(&path).with_context(|| format!("reading {}", path.display()))?
        };
        (rsp::crash(&String::from_utf8_lossy(&data))?, sha256(&data))
    };
    if a.session {
        ensure!(
            digest == env::var("EC200A_SESSION_SHA")?,
            "snapshot changed after verification"
        );
    }

    let Some(elf) = a.elf else {
        if a.stdio {
            rsp::serve(&img, io::stdin().lock(), io::stdout().lock())?
        } else {
            let server = bind(a.listen.as_deref().unwrap_or("127.0.0.1:2333"))?;
            eprintln!("target remote {}", server.local_addr()?);
            tcp(&img, server)?;
        }
        return Ok(());
    };
    let elf = std::path::absolute(elf)?;
    let helper = if kind == "--ramdump" {
        cfi::check_app(&img, &fs::read(&elf)?)?;
        cfi::build(&img)?
    } else {
        ensure!(elf.is_file(), "missing ELF");
        None
    };
    let root = crate::Sdk::discover(sdk_root)?.root;
    let tmp = scratch(&root, "gdb-")?;
    let relative = tmp
        .path()
        .strip_prefix(&root)?
        .to_string_lossy()
        .replace('\\', "/");
    let mut cmd =
        Command::new(env::var_os("EC200A_GDB").unwrap_or_else(|| "arm-none-eabi-gdb".into()));
    cmd.current_dir(&root)
        .args(["-nx", "-nh", "-iex", "set auto-load off"]);
    let target = if let Some(addr) = a.listen.as_deref() {
        let server = bind(addr)?;
        let target = server.local_addr()?.to_string();
        std::thread::spawn(move || {
            if let Err(e) = tcp(&img, server) {
                eprintln!("RSP: {e}")
            }
        });
        target
    } else {
        cmd.env("EC200A_SESSION_KIND", kind)
            .env("EC200A_SESSION_PATH", std::path::absolute(path)?)
            .env("EC200A_SESSION_SHA", digest);
        #[cfg(unix)]
        {
            // The executable path may contain shell metacharacters. Keep the
            // command constant and quote the variable at the POSIX shell.
            cmd.env("EC200A_SESSION_EXE", env::current_exe()?);
            r#"| "$EC200A_SESSION_EXE" gdb --stdio --session"#.to_owned()
        }
        #[cfg(windows)]
        {
            let exe = env::current_exe()?
                .to_str()
                .context("invalid executable path")?
                .replace('\\', "/");
            ensure!(
                !exe.contains(['%', '!', '"', '\r', '\n']),
                "unsupported pipe executable path"
            );
            format!("| \"{exe}\" gdb --stdio --session")
        }
    };
    let mut script =
        format!("set pagination off\nset width 0\nset remotetimeout 10\ntarget remote {target}\n");
    if let Some(data) = helper {
        create(&tmp.path().join("oslo.elf"), &data)?;
        script.push_str(&format!("set trust-readonly-sections on\nset confirm off\nadd-symbol-file {relative}/oslo.elf\nset confirm on\n"));
    }
    if a.batch {
        cmd.arg("-batch");
    } else {
        script.push_str("set pagination on\n")
    }
    for op in &a.commands {
        script.push_str(op);
        script.push('\n')
    }
    if a.batch {
        script.push_str("detach\n")
    }
    create(&tmp.path().join("init.gdb"), script.as_bytes())?;
    let status = cmd
        .arg(elf)
        .arg("-x")
        .arg(format!("{relative}/init.gdb"))
        .status()
        .context("launch arm-none-eabi-gdb (or set EC200A_GDB)")?;
    ensure!(status.success(), "GDB exited with {status}");
    Ok(())
}
