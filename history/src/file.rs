use super::{
    History, HistoryAppendOptions, HistoryEntry, HistoryHomeUnsetPolicy, HistoryMultiline,
    HistoryNulPolicy, HistoryRangePolicy, HistoryReadOptions, HistoryWriteOptions,
    current_unix_seconds,
};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
const HISTORY_TRUNCATE_BUFFER_SIZE: usize = 64 * 1024;
type HistoryFileRecord = (Vec<u8>, Option<Vec<u8>>);
mod read;
mod write;

#[cfg(test)]
use self::read::{
    load_default_file_from_environment, read_default_file_from_environment, read_history_joined,
    read_history_per_line_records, read_history_records,
};
#[cfg(test)]
use self::write::{history_tmp_path, unique_tmp_path, write_atomic, write_in_place};

fn default_file_path_from_home(home: Option<&std::ffi::OsStr>) -> PathBuf {
    home.map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".history")
}

fn default_file_path_from_environment_with_home_unset_policy(
    get: impl Fn(&str) -> Option<OsString>,
    windows: bool,
    policy: HistoryHomeUnsetPolicy,
) -> Option<PathBuf> {
    let home = get("HOME").or_else(|| {
        if !windows {
            return None;
        }
        get("USERPROFILE").or_else(|| {
            let drive = get("HOMEDRIVE")?;
            let path = get("HOMEPATH")?;
            Some(Path::new(&drive).join(path).into_os_string())
        })
    });
    match home {
        Some(home) => Some(default_file_path_from_home(Some(&home))),
        None => match policy {
            HistoryHomeUnsetPolicy::CurrentDirectory => Some(default_file_path_from_home(None)),
            HistoryHomeUnsetPolicy::NoFile => None,
        },
    }
}

fn default_file_path_from_environment(
    get: impl Fn(&str) -> Option<OsString>,
    windows: bool,
) -> PathBuf {
    default_file_path_from_environment_with_home_unset_policy(
        get,
        windows,
        HistoryHomeUnsetPolicy::CurrentDirectory,
    )
    .expect("current-directory policy always selects a history path")
}

impl History {
    /// Return the default history file path.
    ///
    /// A present `HOME` yields `$HOME/.history`, including the relative
    /// `.history` path when `HOME` is empty. If `HOME` is unset on Windows,
    /// `USERPROFILE` is used, then the `HOMEDRIVE`/`HOMEPATH` pair; otherwise
    /// the path is relative `./.history`. On Unix, non-UTF-8 `HOME` bytes are
    /// preserved. This path helper keeps the current-directory fallback; use
    /// [`Self::default_file_path_with_home_unset_policy`] to choose the
    /// no-home policy explicitly, or
    /// [`HistoryReadOptions::home_unset_policy`] to apply it to default-file
    /// reads and loads.
    pub fn default_file_path() -> PathBuf {
        default_file_path_from_environment(|name| std::env::var_os(name), cfg!(windows))
    }

    /// Return the default history file path for an explicit unset-home policy.
    ///
    /// Resolves like [`Self::default_file_path`], except
    /// [`HistoryHomeUnsetPolicy::NoFile`] returns `None` when no home source is
    /// set instead of falling back to `./.history`. A present but empty `HOME`
    /// still selects `.history`.
    pub fn default_file_path_with_home_unset_policy(
        policy: HistoryHomeUnsetPolicy,
    ) -> Option<PathBuf> {
        default_file_path_from_environment_with_home_unset_policy(
            |name| std::env::var_os(name),
            cfg!(windows),
            policy,
        )
    }
}

/// The explicitly selected timestamp marker that enables generated
/// timestamps, or `None` for the implicit default `#` behavior. `None` and
/// `Some(0)` keep the existing no-timestamp result for command lines without
/// an explicit record; any other `Some(marker)` (including explicit
/// `Some(b'#')`) generates `<marker><current Unix seconds>` records.
fn explicit_timestamp_marker(timestamp_marker: Option<u8>) -> Option<u8> {
    match timestamp_marker {
        Some(marker) if marker != 0 => Some(marker),
        _ => None,
    }
}

fn generated_timestamp_record(marker: u8, now: u64) -> Vec<u8> {
    let mut record = Vec::with_capacity(1 + 20);
    record.push(marker);
    record.extend_from_slice(now.to_string().as_bytes());
    record
}

#[cfg(test)]
mod tests;
