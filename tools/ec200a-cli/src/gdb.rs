//! Offline GDB launcher. Only local operators supply -ex commands. No dump path
//! or crash text is interpolated into the GDB command file or shell command.
use crate::{Args, Path, Result, Temp, cfi, create, dump::Image, env, fs, io, rsp, sha256};
use std::{
    io::Read,
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    process::Command,
};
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
fn session(a: &Args) -> Result<(Image, String)> {
    let private = a.has("--session");
    if private {
        ensure!(
            a.has("--stdio") && a.values.len() == 2,
            "invalid pipe arguments"
        );
    }
    let (kind, path) = if private {
        (
            env::var("EC200A_SESSION_KIND")?,
            env::var("EC200A_SESSION_PATH")?,
        )
    } else {
        ensure!(
            a.has("--ramdump") != a.has("--crash"),
            "select one --ramdump or --crash"
        );
        let kind = if a.has("--ramdump") {
            "--ramdump"
        } else {
            "--crash"
        };
        (kind.to_owned(), a.need(kind)?.into())
    };
    let (img, digest) = if kind == "--ramdump" {
        let img = Image::load(Path::new(&path))?;
        let hash = sha256(&img.ddr)?;
        if !private {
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
        let data = if path == "-" {
            ensure!(
                !a.has("--stdio") && !a.has("--elf"),
                "stdin crash input requires a standalone TCP server"
            );
            let mut data = vec![];
            io::stdin().read_to_end(&mut data)?;
            data
        } else {
            fs::read(path)?
        };
        (rsp::crash(&String::from_utf8_lossy(&data))?, sha256(&data)?)
    };
    if private {
        ensure!(
            digest == env::var("EC200A_SESSION_SHA")?,
            "snapshot changed after verification"
        );
    }
    Ok((img, digest))
}
pub fn run(a: Args) -> Result<()> {
    ensure!(
        !(a.has("--listen") && a.has("--stdio")),
        "choose --listen or --stdio"
    );
    ensure!(
        a.has("--elf") || (!a.has("--batch") && a.commands.is_empty()),
        "--batch and -ex require --elf"
    );
    let (img, digest) = session(&a)?;
    let Some(elf) = a.get("--elf") else {
        if a.has("--stdio") {
            rsp::serve(&img, io::stdin().lock(), io::stdout().lock())?
        } else {
            let server = bind(a.get("--listen").unwrap_or("127.0.0.1:2333"))?;
            eprintln!("target remote {}", server.local_addr()?);
            tcp(&img, server)?;
        }
        return Ok(());
    };
    let elf = std::path::absolute(elf)?;
    let helper = if a.has("--ramdump") {
        cfi::check_app(&img, &fs::read(&elf)?)?;
        cfi::build(&img)?
    } else {
        ensure!(elf.is_file(), "missing ELF");
        None
    };
    let root = crate::root()?;
    let tmp = Temp::new(&root.join("tools/scratch"), "gdb")?;
    let relative = tmp
        .0
        .strip_prefix(&root)?
        .to_string_lossy()
        .replace('\\', "/");
    let mut cmd = Command::new("arm-none-eabi-gdb");
    cmd.current_dir(&root)
        .args(["-nx", "-nh", "-iex", "set auto-load off"]);
    let target = if let Some(addr) = a.get("--listen") {
        let server = bind(addr)?;
        let target = server.local_addr()?.to_string();
        std::thread::spawn(move || {
            if let Err(e) = tcp(&img, server) {
                eprintln!("RSP: {e}")
            }
        });
        target
    } else {
        let exe = env::current_exe()?
            .to_str()
            .ok_or("invalid executable path")?
            .replace('\\', "/");
        ensure!(
            !exe.contains(['%', '!', '"', '\r', '\n']),
            "unsupported pipe executable path"
        );
        let kind = if a.has("--ramdump") {
            "--ramdump"
        } else {
            "--crash"
        };
        cmd.env("EC200A_SESSION_KIND", kind)
            .env("EC200A_SESSION_PATH", std::path::absolute(a.need(kind)?)?)
            .env("EC200A_SESSION_SHA", digest);
        format!("| \"{exe}\" gdb --stdio --session")
    };
    let mut script =
        format!("set pagination off\nset width 0\nset remotetimeout 10\ntarget remote {target}\n");
    if let Some(data) = helper {
        create(&tmp.0.join("oslo.elf"), &data)?;
        script.push_str(&format!("set trust-readonly-sections on\nset confirm off\nadd-symbol-file {relative}/oslo.elf\nset confirm on\n"));
    }
    if a.has("--batch") {
        cmd.arg("-batch");
    } else {
        script.push_str("set pagination on\n")
    }
    for op in &a.commands {
        script.push_str(op);
        script.push('\n')
    }
    if a.has("--batch") {
        script.push_str("detach\n")
    }
    create(&tmp.0.join("init.gdb"), script.as_bytes())?;
    let status = cmd
        .arg(elf)
        .arg("-x")
        .arg(format!("{relative}/init.gdb"))
        .status()?;
    ensure!(status.success(), "GDB exited with {status}");
    Ok(())
}
