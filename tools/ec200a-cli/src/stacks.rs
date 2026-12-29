//! BETA0905 ThreadX stack paint. See dev_debug_toolchain §3.2.1.
use crate::{
    cfi,
    dump::{Image, Thread},
};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{cmp::Ordering, fs, ops::Range, path::PathBuf};

const FILL: u8 = 0xef;
const NOTE: &str = "Current = exclusive end minus saved SP (EE SP for current). Peak estimates use the leading 0xEF run, not a sampled minimum SP. Zero prefix with evidence of paint indicates risk, not proof of overflow. No ISR stack or deleted threads.";

#[derive(Clone, Copy, clap::ValueEnum)]
enum Sort {
    Used,
    Pct,
    Free,
    Size,
}

#[derive(clap::Args)]
pub struct Options {
    /// Existing BETA0905 Dump directory, including DDR and EE files.
    #[arg(long, value_name = "DIR")]
    dump: PathBuf,
    /// Require a matching APP ELF and mark threads entering its executable segments.
    #[arg(long)]
    elf: Option<PathBuf>,
    /// Limit rows after filtering and sorting. Zero shows only the summary.
    #[arg(long, default_value_t = 20)]
    top: usize,
    /// Highest peak bytes, highest peak percentage, least free bytes or largest size.
    #[arg(long, value_enum, default_value = "pct")]
    sort: Sort,
    /// Case-insensitive ASCII substring of the ThreadX name.
    #[arg(long)]
    filter: Option<String>,
    /// Warn at or above this peak percentage.
    #[arg(long, default_value_t = 80, value_parser = clap::value_parser!(u8).range(0..=100))]
    warn_pct: u8,
    /// Print one JSON object. Unknown values are null.
    #[arg(long)]
    json: bool,
}

#[derive(Serialize)]
struct Row {
    #[serde(flatten)]
    thread: Thread,
    app: Option<bool>,
    graph_entry: Option<u32>,
    current_used: Option<u32>,
    free_bytes: Option<u32>,
    peak_used: Option<u32>,
    peak_pct: Option<f64>,
    measurement: &'static str,
    status: &'static str,
    reason: Option<&'static str>,
}

impl Row {
    fn measure(img: &Image, thread: Thread, code: Option<&[Range<u32>]>, threshold: u8) -> Self {
        let graph_entry =
            code.and_then(|ranges| crate::size::graph_entry(img, thread.entry, ranges));
        let mut row = Self {
            thread,
            app: code.map(|_| graph_entry.is_some()),
            graph_entry,
            current_used: None,
            free_bytes: None,
            peak_used: None,
            peak_pct: None,
            measurement: "unknown",
            status: "UNKNOWN",
            reason: None,
        };
        let t = &row.thread;
        let Some(stack) = t.stack(img) else {
            row.reason = Some("invalid or unmapped stack");
            return row;
        };
        // stack() checked the complete interval, including this addition.
        let end = t.stack_end + 1;
        if !t.sp.is_multiple_of(4) || !(t.stack_start..=end).contains(&t.sp) {
            row.reason = Some(if t.current {
                "EE SP outside stack or unaligned"
            } else {
                "invalid saved SP"
            });
            return row;
        }
        if t.runs == 0 && !t.current {
            row.reason = Some("no recorded run");
            return row;
        }
        let current = end - t.sp;
        row.current_used = Some(current);
        let free = stack.iter().take_while(|&&b| b == FILL).count() as u32;
        if free == 0 {
            // ThreadX paints the allocation before reserving the last word.
            // A non-EF first byte alone cannot distinguish an unpainted stack
            // from a bottom write. Never count an interior run as free space.
            if img.read(end, 4) == Some(&[FILL; 4]) || stack.windows(16).any(|s| s == [FILL; 16]) {
                row.status = "OVERFLOW_RISK";
                row.free_bytes = Some(0);
                row.reason = Some("bottom overwritten, depth unknown");
            } else {
                row.measurement = "unfilled";
                row.reason = Some("no recognizable fill");
            }
            return row;
        }
        let peak = t.stack_size - free;
        if peak == 0 || peak < current {
            row.reason = Some("fill inconsistent with SP or initial frame");
            return row;
        }
        row.free_bytes = Some(free);
        row.peak_used = Some(peak);
        row.peak_pct = Some(f64::from(peak) * 100.0 / f64::from(t.stack_size));
        row.measurement = "measured";
        row.status = if u64::from(peak) * 100 >= u64::from(t.stack_size) * u64::from(threshold) {
            "WARN"
        } else {
            "OK"
        };
        row
    }

    fn compare(&self, other: &Self, sort: Sort) -> Ordering {
        match sort {
            Sort::Used => other.peak_used.cmp(&self.peak_used),
            Sort::Pct => other
                .peak_pct
                .unwrap_or(-1.0)
                .total_cmp(&self.peak_pct.unwrap_or(-1.0)),
            Sort::Free => self
                .free_bytes
                .unwrap_or(u32::MAX)
                .cmp(&other.free_bytes.unwrap_or(u32::MAX)),
            Sort::Size => other.thread.stack_size.cmp(&self.thread.stack_size),
        }
        .then_with(|| self.thread.tcb.cmp(&other.thread.tcb))
    }
}

#[derive(Serialize)]
struct Report {
    total: usize,
    matched: usize,
    measured: usize,
    warn_pct: u8,
    warn_count: usize,
    overflow_risk_count: usize,
    app_count: Option<usize>,
    threads: Vec<Row>,
    warnings: Vec<String>,
    note: &'static str,
}

fn report(options: &Options) -> Result<Report> {
    let (mut img, ee_sp) = Image::snapshot(&options.dump)?;
    let ring = img.thread_ring(ee_sp)?;
    let total = ring.len();
    // Bound the total scan even if many corrupt TCBs refer to the same memory.
    let mapped: u64 = ring
        .iter()
        .filter(|t| t.stack(&img).is_some())
        .map(|t| u64::from(t.stack_size))
        .sum();
    ensure!(
        mapped <= (img.ddr.len() + img.dtcm.len()) as u64,
        "inconsistent combined thread stack sizes"
    );
    let code = options
        .elf
        .as_ref()
        .map(|path| cfi::check_app(&img, &fs::read(path)?))
        .transpose()?;
    let filter = options
        .filter
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut threads: Vec<_> = ring
        .into_iter()
        .filter(|t| t.name.to_ascii_lowercase().contains(&filter))
        .map(|t| Row::measure(&img, t, code.as_deref(), options.warn_pct))
        .collect();
    threads.sort_by(|a, b| a.compare(b, options.sort));
    let mut report = Report {
        total,
        matched: threads.len(),
        measured: threads.iter().filter(|t| t.peak_used.is_some()).count(),
        warn_pct: options.warn_pct,
        warn_count: threads.iter().filter(|t| t.status == "WARN").count(),
        overflow_risk_count: threads
            .iter()
            .filter(|t| t.status == "OVERFLOW_RISK")
            .count(),
        app_count: code.map(|_| threads.iter().filter(|t| t.app == Some(true)).count()),
        threads,
        warnings: img.warnings,
        note: NOTE,
    };
    report.threads.truncate(options.top);
    Ok(report)
}

fn number(x: Option<u32>) -> String {
    x.map_or_else(|| "-".into(), |v| v.to_string())
}

pub fn run(options: Options) -> Result<()> {
    let report = report(&options)?;
    if options.json {
        println!("{}", serde_json::to_string(&report)?);
        return Ok(());
    }
    println!(
        "ThreadX: {} total, {} matched, {} measured, {} WARN (>= {}%), {} OVERFLOW_RISK, {} shown",
        report.total,
        report.matched,
        report.measured,
        report.warn_count,
        report.warn_pct,
        report.overflow_risk_count,
        report.threads.len()
    );
    if let Some(n) = report.app_count {
        println!(
            "APP: {n} matched entries. Compare with size --call-graph --elf <ELF> --entry <ENTRY>"
        );
    }
    for w in report.warnings {
        println!("WARNING: {w}");
    }
    println!("    ENTRY      PRIO STATE   SIZE CURRENT    PEAK    FREE   PEAK% STATUS        NAME");
    for row in report.threads {
        let t = row.thread;
        let app = if row.app == Some(true) { "APP" } else { "" };
        let pct = row
            .peak_pct
            .map_or_else(|| "-".into(), |v| format!("{v:.2}"));
        let why = row.reason.map_or_else(String::new, |s| format!(" ({s})"));
        println!(
            "{app:3} {:#010x} {:4} {:5} {:6} {:7} {:7} {:7} {pct:>7} {:13} {}{why}",
            row.graph_entry.unwrap_or(t.entry & !1),
            t.priority,
            t.state,
            t.stack_size,
            number(row.current_used),
            number(row.peak_used),
            number(row.free_bytes),
            row.status,
            t.name
        );
    }
    println!("{NOTE}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dump::DDR;

    fn thread() -> Thread {
        Thread {
            name: "example".into(),
            tcb: DDR + 0x200,
            priority: 1,
            state: 3,
            entry: 0,
            runs: 1,
            current: false,
            sp: DDR + 80,
            stack_start: DDR,
            stack_end: DDR + 99,
            stack_size: 100,
        }
    }

    #[test]
    fn byte_granular_watermarks_and_saturation() {
        let mut img = Image {
            ddr: vec![0; 104],
            ..Image::default()
        };
        let measure = |img: &Image| Row::measure(img, thread(), None, 80);
        let row = measure(&img);
        assert_eq!(row.measurement, "unfilled");
        assert_eq!((row.peak_used, row.free_bytes), (None, None));
        img.ddr[..21].fill(FILL);
        img.ddr[40..70].fill(FILL); // interior paint cannot count towards free space
        let row = measure(&img);
        assert_eq!(
            (row.free_bytes, row.peak_used, row.current_used),
            (Some(21), Some(79), Some(20))
        );
        assert_eq!(row.status, "OK");
        img.ddr[20] = 0;
        let row = measure(&img);
        assert_eq!(row.peak_pct, Some(80.0));
        assert_eq!(row.status, "WARN");
        img.ddr[0] = 0;
        let row = measure(&img);
        assert_eq!(row.status, "OVERFLOW_RISK");
        assert_eq!(
            (row.free_bytes, row.peak_used, row.peak_pct),
            (Some(0), None, None)
        );
        img.ddr[..100].fill(0);
        img.ddr[100..].fill(FILL); // reserved word is outside the usable interval
        assert_eq!(measure(&img).status, "OVERFLOW_RISK");
    }

    #[test]
    fn invalid_or_never_started_stacks_do_not_report_peaks() {
        let mut img = Image {
            ddr: vec![0; 100],
            ..Image::default()
        };
        img.ddr[..16].fill(FILL);
        for t in [
            Thread {
                sp: DDR + 1,
                ..thread()
            },
            Thread {
                sp: u32::MAX - 3,
                current: true,
                ..thread()
            },
            Thread {
                runs: 0,
                ..thread()
            },
            Thread {
                stack_start: DDR + 1,
                ..thread()
            },
            Thread {
                stack_end: u32::MAX,
                ..thread()
            },
            Thread {
                stack_start: u32::MAX - 3,
                stack_end: 95,
                ..thread()
            },
            Thread {
                stack_size: 0,
                ..thread()
            },
            Thread {
                stack_size: u32::MAX,
                ..thread()
            },
            Thread {
                stack_end: DDR + 103,
                stack_size: 104,
                ..thread()
            },
        ] {
            let row = Row::measure(&img, t, None, 80);
            assert_eq!(row.measurement, "unknown");
            assert_eq!(
                (row.peak_used, row.current_used, row.free_bytes),
                (None, None, None)
            );
        }
        img.ddr[..81].fill(FILL);
        assert_eq!(Row::measure(&img, thread(), None, 80).peak_used, None);
    }
}
