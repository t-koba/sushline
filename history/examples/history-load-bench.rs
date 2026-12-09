//! History load benchmark probe.
//!
//! Times `History::read_file` for one history file, then either prints a
//! single load-only timing line or streams a semantic dump of every entry.
//! The dispatch-only `history-benchmark` workflow builds this example with
//! the workspace lock and compares its dump byte-for-byte against the pinned
//! GNU `read_history` probe before collecting timing samples.
use std::io::Write as _;

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Linux peak resident set size in KiB from `/proc/self/status`'s `VmHWM`.
/// Unlike `getrusage`'s `ru_maxrss`, `VmHWM` is reset for the exec'd image and
/// does not inherit a large parent process's high-water mark.
#[cfg(target_os = "linux")]
fn peak_rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                line.strip_prefix("VmHWM:")
                    .and_then(|value| value.split_whitespace().next())
                    .and_then(|value| value.parse::<u64>().ok())
            })
        })
        .unwrap_or(0)
}

/// Non-Linux builds only need a valid compile for all-target checks; the
/// benchmark itself runs on Linux and reports the real peak there.
#[cfg(not(target_os = "linux"))]
fn peak_rss_kb() -> u64 {
    0
}

fn write_hex(output: &mut impl std::io::Write, bytes: &[u8]) -> std::io::Result<()> {
    let mut pair = [0_u8; 2];
    for &byte in bytes {
        pair[0] = HEX_DIGITS[usize::from(byte >> 4)];
        pair[1] = HEX_DIGITS[usize::from(byte & 0x0f)];
        output.write_all(&pair)?;
    }
    Ok(())
}

fn write_dump(history: &history::History) -> std::io::Result<()> {
    let stdout = std::io::stdout();
    let mut output = std::io::BufWriter::new(stdout.lock());
    for (index, entry) in history.entries().iter().enumerate() {
        write!(
            output,
            "entry[{index}] line_bytes={} line_hex=",
            entry.line_bytes.len()
        )?;
        write_hex(&mut output, &entry.line_bytes)?;
        match entry.gnu_timestamp_bytes() {
            Some(stamped) if !stamped.is_empty() => {
                write!(output, " timestamp_present=1 timestamp_hex=")?;
                write_hex(&mut output, stamped)?;
                writeln!(output)?;
            }
            _ => {
                writeln!(output, " timestamp_present=0 timestamp_hex=-")?;
            }
        }
    }
    output.flush()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4
        || (args[2] != "plain" && args[2] != "timestamped")
        || (args[3] != "dump" && args[3] != "time")
    {
        eprintln!("usage: history-load-bench <history-file> <plain|timestamped> <dump|time>");
        std::process::exit(2);
    }
    let dump = args[3] == "dump";
    let start = std::time::Instant::now();
    let history = match history::History::read_file(&args[1]) {
        Ok(history) => history,
        Err(error) => {
            eprintln!("read_file failed: {error}");
            std::process::exit(1);
        }
    };
    let load_ns = start.elapsed().as_nanos();
    let rss = peak_rss_kb();
    let count = history.entries().len();
    if !dump {
        println!("entries={count} load_ns={load_ns} maxrss_kb={rss}");
        return;
    }
    eprintln!("entries={count} load_ns={load_ns} maxrss_kb={rss}");
    if write_dump(&history).is_err() {
        std::process::exit(1);
    }
}
