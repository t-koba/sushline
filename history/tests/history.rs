#![allow(unused_variables)] // `dir` from tmp_history_path() is an RAII guard; only `path` is read.
use std::fs;
#[cfg(unix)]
use std::num::NonZeroUsize;

use history::HistoryWriteOptions;
use history::expansion::{
    HistoryChars, HistoryExpansionError, HistoryExpansionPolicy, HistoryExpansionState,
    HistoryExpansionStatus, HistoryWordIndex, expand_history, expand_history_with_state,
    expand_history_with_status, expand_history_with_status_with_state, get_history_event,
    history_arg_extract, history_tokenize,
};
use history::{
    History, HistoryAppendOptions, HistoryBackend, HistoryDirection, HistoryEntry,
    HistoryMultiline, HistoryNulPolicy, HistoryRangePolicy, HistoryReadOptions, HistoryUndoEntry,
};

#[path = "history/expansion.rs"]
mod expansion;
#[path = "history/files.rs"]
mod files;
#[path = "history/state.rs"]
mod state;

#[cfg(unix)]
fn write_options_with_hops(hops: usize) -> HistoryWriteOptions {
    let mut options = HistoryWriteOptions::default();
    options.maximum_symlink_hops = NonZeroUsize::new(hops).unwrap();
    options
}

fn tmp_history_path() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    (dir, path)
}

fn write_options(write_timestamps: bool) -> HistoryWriteOptions {
    let mut options = HistoryWriteOptions::default();
    options.write_timestamps = Some(write_timestamps);
    options
}

fn write_options_with(
    mut options: HistoryWriteOptions,
    write_timestamps: bool,
) -> HistoryWriteOptions {
    options.write_timestamps = Some(write_timestamps);
    options
}

fn append_options(write_timestamps: bool) -> HistoryAppendOptions {
    HistoryAppendOptions {
        write_timestamps: Some(write_timestamps),
        ..Default::default()
    }
}

fn append_options_with(
    mut options: HistoryAppendOptions,
    write_timestamps: bool,
) -> HistoryAppendOptions {
    options.write_timestamps = Some(write_timestamps);
    options
}

fn per_line_opts() -> HistoryReadOptions {
    HistoryReadOptions {
        multiline: HistoryMultiline::PerLine,
        ..Default::default()
    }
}

fn joined_opts() -> HistoryReadOptions {
    HistoryReadOptions {
        multiline: HistoryMultiline::Joined,
        write_timestamps: true,
        ..Default::default()
    }
}

fn timestamped_opts(marker: u8, write_timestamps: bool) -> HistoryReadOptions {
    HistoryReadOptions {
        timestamp_marker: Some(marker),
        write_timestamps,
        ..Default::default()
    }
}

#[cfg(unix)]
fn write_options_preserving_mode(preserve: bool) -> HistoryWriteOptions {
    let mut options = HistoryWriteOptions::default();
    options.preserve_symlink_target_mode = preserve;
    options
}

#[cfg(any(unix, windows))]
fn history_append_batch(writer: usize, records: usize, timestamps: bool) -> (History, Vec<u8>) {
    let mut history = History::new();
    let mut batch = Vec::new();
    for record in 0..records {
        let mut line = format!("writer {writer} record {record} ").into_bytes();
        line.push(0xff);
        let timestamp = format!("#{}", 1700000000 + writer * records + record);
        history.push_bytes(line.clone());
        history.add_time(&timestamp);
        if timestamps {
            batch.extend_from_slice(timestamp.as_bytes());
            batch.push(b'\n');
        }
        batch.extend_from_slice(&line);
        batch.push(b'\n');
    }
    (history, batch)
}

#[cfg(any(unix, windows))]
fn assert_whole_history_batches(
    path: &std::path::Path,
    mut expected: Vec<Vec<u8>>,
    timestamps: bool,
) {
    let bytes = fs::read(path).unwrap();
    let mut remaining = bytes.as_slice();
    // Batch order is unspecified, but each batch must appear exactly once.
    for batch in 0..expected.len() {
        let index = expected
            .iter()
            .position(|expected| remaining.starts_with(expected))
            .unwrap_or_else(|| {
                panic!("missing or interleaved batch {batch} (timestamps={timestamps})")
            });
        remaining = &remaining[expected.swap_remove(index).len()..];
    }
    assert!(
        remaining.is_empty(),
        "trailing bytes (timestamps={timestamps})"
    );
}

fn current_unix_seconds_for_marker_tests() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn assert_generated_marker_timestamp(
    timestamp: Option<&[u8]>,
    marker: u8,
    before: u64,
    after: u64,
) {
    let bytes = timestamp.expect("unmarked command must carry a generated timestamp");
    assert_eq!(
        bytes.first().copied(),
        Some(marker),
        "generated record must start with the selected marker"
    );
    let digits = &bytes[1..];
    assert!(
        !digits.is_empty() && digits.iter().all(|byte| byte.is_ascii_digit()),
        "generated record must be marker plus decimal seconds"
    );
    let text = std::str::from_utf8(digits).expect("generated seconds must be ASCII");
    let seconds: u64 = text.parse().expect("generated seconds must parse");
    assert!(
        seconds >= before && seconds <= after,
        "generated seconds {seconds} must lie within [{before}, {after}]"
    );
}

fn assert_history_expansion_cases(event: &str, cases: &[(&str, &[u8])]) {
    let mut history = History::new();
    history.push(event);
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();

    for (input, expected) in cases {
        assert_eq!(
            expand_history(input.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
            *expected,
            "event={event:?} input={input:?}"
        );
    }
}

fn assert_caret_range_cases(entry: &str, cases: &[(&str, &str)], failures: &[(&str, &str)]) {
    let mut history = History::new();
    history.push(entry);
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();

    for (typed, expected) in cases {
        assert_eq!(
            expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
            expected.as_bytes(),
            "{entry}: {typed}"
        );
    }
    for (typed, spec) in failures {
        assert_eq!(
            expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false),
            Err(HistoryExpansionError::BadWordSpecifier(spec.to_string())),
            "{entry}: {typed}"
        );
    }
}
