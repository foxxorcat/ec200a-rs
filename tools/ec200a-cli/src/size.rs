//! BETA0905 APP layout and single-function stack estimates. Uses only the
//! linked ELF. nm -C is optional and used solely for human-readable names.
mod prologue;
use crate::{build, half, project, word};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const BASE: u32 = 0x07330000;
const LIMIT: u32 = 0x07470000;
const NOTE: &str = "Single-function static frame lower bounds from recognized ARM/Thumb-2 entry instructions only. Excludes later or dynamic adjustments, call chains, indirect calls, recursion and OSLO stack use.";

#[derive(clap::Args)]
#[command(group(clap::ArgGroup::new("input").required(true).args(["app", "manifest_path", "elf"])))]
pub struct Options {
    /// Existing SDK example in dist/<app>.
    #[arg(long, value_parser=project::APPS)]
    app: Option<String>,
    /// Standalone project or its Cargo.toml.
    #[arg(long = "project", visible_alias = "manifest-path", value_name = "DIR")]
    manifest_path: Option<PathBuf>,
    /// Custom output directory of an external project.
    #[arg(long, requires = "manifest_path", conflicts_with_all = ["app", "elf"])]
    out_dir: Option<PathBuf>,
    /// Inspect a linked ARM ELF directly, without a project or vendor SDK inputs.
    #[arg(long, conflicts_with = "build")]
    elf: Option<PathBuf>,
    /// Rebuild and verify using the normal offline build pipeline first.
    #[arg(long)]
    build: bool,
    /// Number of largest frames to list. Zero prints totals only.
    #[arg(long, default_value_t = 20)]
    top: usize,
    /// Warn on frames strictly larger than this many bytes, across all functions.
    #[arg(long, default_value_t = 1024, value_name = "BYTES")]
    stack_warn: u64,
    /// Print one JSON object.
    #[arg(long)]
    json: bool,
}

#[derive(Serialize)]
struct Section {
    name: String,
    address: u32,
    bytes: u32,
    nobits: bool,
}
#[derive(Serialize)]
struct Frame {
    name: String,
    address: u32,
    thumb: bool,
    bytes: u64,
    warn: bool,
}
#[derive(Serialize)]
struct Report {
    base: u32,
    limit: u32,
    capacity_bytes: u32,
    static_bytes: u32,
    remaining_bytes: u32,
    app_bin_bytes: Option<u64>,
    sections: Vec<Section>,
    stack_warn: u64,
    warning_count: usize,
    functions: usize,
    frames: Vec<Frame>,
    note: &'static str,
    warning: Option<&'static str>,
}

fn string(table: &[u8], offset: u32) -> Result<String> {
    let raw = table
        .get(offset as usize..)
        .context("bad ELF string offset")?;
    let end = raw
        .iter()
        .position(|&b| b == 0)
        .context("unterminated ELF string")?;
    Ok(String::from_utf8_lossy(&raw[..end]).into_owned())
}
fn data<'a>(elf: &'a [u8], section: &[u8]) -> Result<&'a [u8]> {
    elf.get(word(section, 16) as usize..)
        .and_then(|b| b.get(..word(section, 20) as usize))
        .context("section outside ELF")
}

fn measure(elf: &[u8], stack_warn: u64, top: usize) -> Result<Report> {
    ensure!(
        elf.len() >= 52
            && &elf[..7] == b"\x7fELF\x01\x01\x01"
            && half(elf, 16) == 2
            && half(elf, 18) == 40,
        "expected a linked little-endian ARM ELF32 executable"
    );
    let count = usize::from(half(elf, 48));
    ensure!(
        half(elf, 46) == 40 && count != 0,
        "missing ELF32 section table"
    );
    let headers: Vec<_> = elf
        .get(word(elf, 32) as usize..)
        .and_then(|b| b.get(..40 * count))
        .context("invalid section table")?
        .chunks_exact(40)
        .collect();
    let section = |i: u32| {
        headers
            .get(i as usize)
            .copied()
            .context("invalid section index")
    };
    let names = data(elf, section(half(elf, 50).into())?)?;
    let mut sections = Vec::new();
    let mut functions = BTreeMap::new();
    for &s in &headers {
        let kind = word(s, 4);
        if word(s, 8) & 2 != 0 {
            // SHF_ALLOC includes .bss and all anchors kept in .rodata
            if kind != 8 {
                data(elf, s)?;
            }
            sections.push(Section {
                name: string(names, word(s, 0))?,
                address: word(s, 12),
                bytes: word(s, 20),
                nobits: kind == 8,
            });
        }
        if kind != 2 {
            continue;
        } // SHT_SYMTAB
        let symbols = data(elf, s)?;
        ensure!(
            word(s, 36) == 16 && symbols.len().is_multiple_of(16),
            "invalid symbol table"
        );
        let labels = data(elf, section(word(s, 24))?)?;
        for sym in symbols.chunks_exact(16) {
            let index = half(sym, 14);
            if sym[12] & 15 != 2 || index == 0 || index >= 0xff00 {
                continue;
            } // defined STT_FUNC
            let text = section(index.into())?;
            if word(text, 8) & 6 != 6 || word(text, 4) != 1 {
                continue;
            } // ALLOC + EXECINSTR, PROGBITS
            let addr = word(sym, 4);
            let address = addr & !1; // ARM ELF ABI: Thumb STT_FUNC has bit zero set
            let offset = address
                .checked_sub(word(text, 12))
                .context("symbol before code")?;
            let len = word(sym, 8) as usize;
            let code = data(elf, text)?
                .get(offset as usize..)
                .and_then(|b| b.get(..len))
                .context("function outside code")?;
            if code.is_empty() {
                continue;
            } // e.g. OSLO veneers without symbol extents
            let thumb = addr & 1 != 0;
            let bytes = prologue::bytes(code, thumb);
            functions.entry(address).or_insert(Frame {
                name: string(labels, word(sym, 0))?,
                address,
                thumb,
                bytes,
                warn: bytes > stack_warn,
            });
        }
    }
    sections.sort_by_key(|s| (s.address, s.bytes));
    ensure!(
        sections.first().is_some_and(|s| s.address == BASE),
        "expected APP at {BASE:#010x}"
    );
    let mut end = BASE;
    for s in &sections {
        ensure!(
            s.address >= end && s.address <= LIMIT && s.bytes <= LIMIT - s.address,
            "overlap or APP RAM limit exceeded in {:?}",
            s.name
        );
        end = s.address + s.bytes;
    }
    // link.ld sets __heap_start = ALIGN8(__bss_end). Include gaps and padding.
    end = end.next_multiple_of(8);
    let mut frames: Vec<_> = functions.into_values().collect();
    frames.sort_by_key(|f| (std::cmp::Reverse(f.bytes), f.address));
    let warning_count = frames.iter().filter(|f| f.warn).count();
    let functions = frames.len();
    frames.truncate(top);
    Ok(Report {
        base: BASE,
        limit: LIMIT,
        capacity_bytes: LIMIT - BASE,
        static_bytes: end - BASE,
        remaining_bytes: LIMIT - end,
        app_bin_bytes: None,
        sections,
        stack_warn,
        warning_count,
        functions,
        frames,
        note: NOTE,
        warning: (functions == 0).then_some("No sized function symbols. Use the unstripped ELF."),
    })
}

fn demangle(path: &Path, frames: &mut [Frame]) -> Result<()> {
    let out = Command::new(build::tool("nm")?)
        .args(["-C", "--defined-only"])
        .arg(path)
        .output()?;
    if out.status.success() {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut fields = line.trim().splitn(3, ' ');
            if let (Some(hex), Some("T" | "t"), Some(name)) =
                (fields.next(), fields.next(), fields.next())
                && let Ok(addr) = u32::from_str_radix(hex, 16)
                && let Some(f) = frames
                    .iter_mut()
                    .find(|f| f.address == addr && f.name.starts_with('_'))
                && !name.starts_with("__text_")
            {
                f.name = name.to_owned();
            }
        }
    }
    Ok(())
}

pub fn run(a: Options) -> Result<()> {
    let path = if let Some(elf) = a.elf {
        std::path::absolute(elf)?
    } else {
        let sdk = crate::root()?;
        let p = project::Source {
            app: a.app,
            manifest_path: a.manifest_path,
            out_dir: a.out_dir,
        }
        .resolve(&sdk)?;
        if a.build {
            p.build_with_output(&sdk, !a.json)?;
        }
        p.check_output()?;
        p.dist.join(format!("{}.elf", p.name))
    };
    let elf = fs::read(&path)
        .with_context(|| format!("reading {} (build the project first)", path.display()))?;
    let mut report = measure(&elf, a.stack_warn, a.top)?;
    if !report.frames.is_empty() {
        let _ = demangle(&path, &mut report.frames);
    }
    let bin = path.with_file_name("app.bin");
    if bin.is_file() {
        report.app_bin_bytes = Some(bin.metadata()?.len());
    }
    if a.json {
        println!("{}", serde_json::to_string(&report)?);
        return Ok(());
    }
    println!(
        "{}\nAPP [{:#010x}, {:#010x})  {} B",
        path.display(),
        BASE,
        LIMIT,
        report.capacity_bytes
    );
    for s in &report.sections {
        println!(
            "{:#010x}  {:>9} B  {}{}",
            s.address,
            s.bytes,
            s.name.escape_debug(),
            if s.nobits { " (NOBITS)" } else { "" }
        );
    }
    println!(
        "Static RAM: {} B (including gaps, BSS and 8-byte alignment)\nRemaining: {} B",
        report.static_bytes, report.remaining_bytes
    );
    if let Some(size) = report.app_bin_bytes {
        println!("Adjacent app.bin: {size} B");
    }
    println!(
        "\nTop {} of {} functions, {} above {} B",
        report.frames.len(),
        report.functions,
        report.warning_count,
        a.stack_warn
    );
    if let Some(reason) = report.warning {
        println!("WARN {reason}");
    }
    for f in &report.frames {
        println!(
            "{} {:#010x} {:<5} {:>7} B  {}",
            if f.warn { "WARN" } else { "    " },
            f.address,
            if f.thumb { "Thumb" } else { "ARM" },
            f.bytes,
            f.name.escape_debug()
        );
    }
    println!("{NOTE}");
    Ok(())
}
