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
mod tests {
    use super::*;
    use crate::expansion::{HistoryChars, HistoryExpansionPolicy, expand_history};
    use std::cell::{Cell, RefCell};
    use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
    use std::time::Duration;

    type PauseGate = (SyncSender<()>, Receiver<()>);
    const PAUSE_TIMEOUT: Duration = Duration::from_secs(10);

    // Thread-local, one-shot failure after the actual close: parallel tests
    // cannot interfere and injected failures never leak an open file handle.
    thread_local! {
        pub(super) static FAIL_CLOSE: Cell<bool> = const { Cell::new(false) };
        pub(super) static FAIL_SYNC_DATA: Cell<bool> = const { Cell::new(false) };
        pub(super) static SYNC_DATA_CALLS: Cell<usize> = const { Cell::new(0) };
        pub(super) static TMP_NONCE: Cell<Option<u64>> = const { Cell::new(None) };
        static FAIL_READ_AFTER_LINES: Cell<Option<usize>> = const { Cell::new(None) };
        static APPEND_AFTER_OPEN: RefCell<Option<PauseGate>> = const { RefCell::new(None) };
        static TRUNCATE_AFTER_LOCK: RefCell<Option<PauseGate>> = const { RefCell::new(None) };
    }

    pub(super) fn pause_append_after_open() {
        let pause = APPEND_AFTER_OPEN.with(|slot| slot.borrow_mut().take());
        if let Some((reached, resume)) = pause {
            reached.send(()).expect("test is waiting for append open");
            resume
                .recv_timeout(PAUSE_TIMEOUT)
                .expect("test releases paused append");
        }
    }

    pub(super) fn pause_truncate_after_lock() {
        let pause = TRUNCATE_AFTER_LOCK.with(|slot| slot.borrow_mut().take());
        if let Some((reached, resume)) = pause {
            reached.send(()).expect("test is waiting for truncate lock");
            resume
                .recv_timeout(PAUSE_TIMEOUT)
                .expect("test releases paused truncate");
        }
    }

    // Fail a scan after completed lines, without platform-specific special
    // files or concurrent file changes. One-shot and local to this test thread.
    pub(super) fn check_read_error() -> io::Result<()> {
        FAIL_READ_AFTER_LINES.with(|fail| match fail.get() {
            Some(0) => {
                fail.set(None);
                Err(io::Error::other("injected read error"))
            }
            Some(left) => {
                fail.set(Some(left - 1));
                Ok(())
            }
            None => Ok(()),
        })
    }

    #[test]
    fn default_file_path_distinguishes_nonempty_empty_and_unset_home() {
        assert_eq!(
            default_file_path_from_home(Some(std::ffi::OsStr::new("/home/test"))),
            PathBuf::from("/home/test/.history")
        );
        assert_eq!(
            default_file_path_from_home(Some(std::ffi::OsStr::new(""))),
            PathBuf::from(".history")
        );
        assert_eq!(
            default_file_path_from_home(None),
            PathBuf::from("./.history")
        );
    }

    #[test]
    fn default_read_no_file_policy_handles_only_an_unset_home() {
        assert_eq!(
            default_file_path_from_environment_with_home_unset_policy(
                |_| None,
                false,
                HistoryHomeUnsetPolicy::NoFile,
            ),
            None
        );
        assert_eq!(
            default_file_path_from_environment_with_home_unset_policy(
                |_| None,
                false,
                HistoryHomeUnsetPolicy::CurrentDirectory,
            ),
            Some(PathBuf::from("./.history"))
        );
        assert_eq!(
            default_file_path_from_environment_with_home_unset_policy(
                |name| (name == "HOME").then(OsString::new),
                false,
                HistoryHomeUnsetPolicy::NoFile,
            ),
            Some(PathBuf::from(".history"))
        );

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".history");
        fs::write(&path, "home-entry\n").unwrap();
        let home = dir.path().as_os_str().to_os_string();
        let loaded = read_default_file_from_environment(
            |name| (name == "HOME").then(|| home.clone()),
            false,
            HistoryReadOptions {
                home_unset_policy: HistoryHomeUnsetPolicy::NoFile,
                ..HistoryReadOptions::default()
            },
        )
        .unwrap();
        assert_eq!(loaded.entries()[0].line(), "home-entry");
    }

    #[test]
    fn default_reads_combine_home_resolution_with_parser_options() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".history");
        fs::write(&path, b"!1700000000\nalpha\0hidden\nbeta\n").unwrap();
        let home = dir.path().as_os_str().to_os_string();
        let options = HistoryReadOptions {
            nul_policy: HistoryNulPolicy::TruncateAtNul,
            timestamp_marker: Some(b'!'),
            ..HistoryReadOptions::default()
        };

        let read = read_default_file_from_environment(
            |name| (name == "HOME").then(|| home.clone()),
            false,
            HistoryReadOptions {
                home_unset_policy: HistoryHomeUnsetPolicy::NoFile,
                ..options
            },
        )
        .unwrap();
        let mut loaded = History::new();
        load_default_file_from_environment(
            &mut loaded,
            |name| (name == "HOME").then(|| home.clone()),
            false,
            None,
            HistoryReadOptions {
                home_unset_policy: HistoryHomeUnsetPolicy::NoFile,
                ..options
            },
        )
        .unwrap();

        for history in [&read, &loaded] {
            assert_eq!(history.entries().len(), 2);
            assert_eq!(history.entries()[0].line_bytes, b"alpha");
            assert_eq!(
                history.entries()[0].timestamp.as_deref(),
                Some(b"!1700000000" as &[u8])
            );
            assert_eq!(history.entries()[1].line_bytes, b"beta");
        }
    }

    #[test]
    fn default_read_no_file_policy_is_a_noop_without_home() {
        let options = HistoryReadOptions {
            nul_policy: HistoryNulPolicy::TruncateAtNul,
            timestamp_marker: Some(b'!'),
            ..HistoryReadOptions::default()
        };
        let read = read_default_file_from_environment(
            |_| None,
            false,
            HistoryReadOptions {
                home_unset_policy: HistoryHomeUnsetPolicy::NoFile,
                ..options
            },
        )
        .unwrap();
        assert!(read.is_empty());

        let mut loaded = History::new();
        loaded.push("existing");
        load_default_file_from_environment(
            &mut loaded,
            |_| None,
            false,
            None,
            HistoryReadOptions {
                home_unset_policy: HistoryHomeUnsetPolicy::NoFile,
                ..options
            },
        )
        .unwrap();
        assert_eq!(loaded.entries()[0].line(), "existing");
        assert_eq!(loaded.where_history(), 0);
    }

    #[test]
    fn default_file_path_uses_userprofile_when_windows_home_is_unset() {
        let path = default_file_path_from_environment(
            |name| match name {
                "HOME" => None,
                "USERPROFILE" => Some(OsString::from(r"C:\Users\test")),
                other => panic!("unexpected environment lookup: {other}"),
            },
            true,
        );
        assert_eq!(path, PathBuf::from(r"C:\Users\test").join(".history"));
    }

    #[test]
    fn default_file_path_uses_home_drive_pair_as_windows_fallback() {
        let home_path = PathBuf::from(std::path::MAIN_SEPARATOR.to_string())
            .join("Users")
            .join("test");
        let path = default_file_path_from_environment(
            |name| match name {
                "HOME" | "USERPROFILE" => None,
                "HOMEDRIVE" => Some(OsString::from("C:")),
                "HOMEPATH" => Some(home_path.as_os_str().to_os_string()),
                other => panic!("unexpected environment lookup: {other}"),
            },
            true,
        );
        assert_eq!(path, PathBuf::from("C:").join(home_path).join(".history"));
    }

    #[test]
    fn default_file_path_prefers_present_home_and_uses_only_it_on_unix() {
        let path = default_file_path_from_environment(
            |name| match name {
                "HOME" => Some(OsString::from("")),
                other => panic!("fallback must not be queried: {other}"),
            },
            true,
        );
        assert_eq!(path, PathBuf::from(".history"));

        let path = default_file_path_from_environment(
            |name| match name {
                "HOME" => None,
                other => panic!("no Unix fallback is queried: {other}"),
            },
            false,
        );
        assert_eq!(path, PathBuf::from("./.history"));
    }

    #[test]
    fn default_file_path_uses_the_current_platform_home_sources() {
        let path = default_file_path_from_environment(
            |name| match name {
                "HOME" => None,
                "USERPROFILE" => Some(OsString::from(r"C:\Users\test")),
                other => panic!("unexpected environment lookup: {other}"),
            },
            cfg!(windows),
        );
        let expected = if cfg!(windows) {
            PathBuf::from(r"C:\Users\test").join(".history")
        } else {
            PathBuf::from("./.history")
        };
        assert_eq!(path, expected);
    }

    #[cfg(unix)]
    #[test]
    fn default_file_path_preserves_non_utf8_home_bytes() {
        use std::os::unix::ffi::OsStrExt;

        let home = std::ffi::OsStr::from_bytes(b"/home/sushline-\xff");
        let path = default_file_path_from_home(Some(home));
        assert_eq!(path.as_os_str().as_bytes(), b"/home/sushline-\xff/.history");
    }

    fn assert_same_history(actual: &History, expected: &History) {
        assert_eq!(actual.entries, expected.entries);
        assert_eq!(actual.event_base(), expected.event_base());
        assert_eq!(actual.cursor_state(), expected.cursor_state());
        assert_eq!(actual.max_entries, expected.max_entries);
        assert_eq!(actual.file_loaded_len, expected.file_loaded_len);
    }

    fn seeded_history(stifle: Option<usize>, position: usize) -> History {
        let mut history = History::new();
        for line in ["old one", "old two", "old three", "old four"] {
            history.push(line);
            history.add_time("#99");
        }
        history.entries[0].modified = true;
        if let Some(limit) = stifle {
            history.stifle(limit);
        }
        history.restore_offset(position);
        history.current_edit = b"current\0\xffedit".to_vec();
        history.file_loaded_len = history.entries.len().saturating_sub(1);
        history
    }

    #[test]
    fn capped_mixed_size_file_loads_bound_memory() {
        // Cap 3 with three 1 MiB commands followed by six 1-byte commands, as
        // in the reviewer reproduction. Both groupings go through the scanner
        // (`line`) and, for Joined, the incremental `joined` buffer, so this
        // exercises the reuse path end to end.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut bytes = Vec::new();
        for index in 0..3usize {
            bytes.extend_from_slice(format!("#{}\n", 1000 + index).as_bytes());
            bytes.extend_from_slice(&vec![b'A' + index as u8; 1024 * 1024]);
            bytes.extend_from_slice(b"\n");
        }
        for (index, command) in b"xyzabc".iter().enumerate() {
            bytes.extend_from_slice(format!("#{}\n", 2000 + index).as_bytes());
            bytes.push(*command);
            bytes.extend_from_slice(b"\n");
        }
        fs::write(&path, &bytes).unwrap();
        for multiline in [HistoryMultiline::PerLine, HistoryMultiline::Joined] {
            let mut history = History::new();
            history
                .load_file_with_multiline(&path, Some(3), multiline)
                .unwrap();
            assert_eq!(history.len(), 3, "multiline {multiline:?}");
            let expected: [(&[u8], &[u8]); 3] =
                [(b"a", b"#2003"), (b"b", b"#2004"), (b"c", b"#2005")];
            for (entry, (expected_bytes, expected_timestamp)) in
                history.entries().iter().zip(expected.iter())
            {
                assert_eq!(
                    entry.line_bytes.as_slice(),
                    *expected_bytes,
                    "multiline {multiline:?}"
                );
                assert_eq!(
                    entry.timestamp.as_deref(),
                    Some(*expected_timestamp),
                    "multiline {multiline:?}"
                );
                assert!(
                    entry.line_bytes.capacity() <= 4096,
                    "multiline {multiline:?} retained capacity {} for len {}",
                    entry.line_bytes.capacity(),
                    entry.line_bytes.len()
                );
            }
        }
    }

    #[test]
    fn capped_joined_suffix_load_streams_large_timestamped_file() {
        // Bounded retention: a 200k-line timestamped file loads capped at one
        // through the streaming suffix readers, for both the default-effective
        // Joined grouping (fresh flag, stamped file) and the explicit Joined
        // policy. Returning the correct last entry is the structural evidence
        // (capped/unbounded state parity is checked by
        // `capped_load_matches_unbounded_streaming_import`); no timing is asserted.
        const ENTRIES: usize = 100_000;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut bytes = Vec::new();
        for index in 0..ENTRIES {
            bytes.extend_from_slice(format!("#{index}\nline-{index}\n").as_bytes());
        }
        assert_eq!(bytes.iter().filter(|&&byte| byte == b'\n').count(), 200_000);
        fs::write(&path, &bytes).unwrap();
        let expected_line = format!("line-{}", ENTRIES - 1).into_bytes();
        let expected_stamp = format!("#{}", ENTRIES - 1).into_bytes();

        let mut default = History::new();
        default.set_write_timestamps(true);
        default.load_file(&path, Some(1)).unwrap();
        assert_eq!(default.len(), 1);
        assert_eq!(default.entries()[0].line_bytes, expected_line);
        assert_eq!(
            default.entries()[0].timestamp.as_deref(),
            Some(expected_stamp.as_slice())
        );
        assert_eq!(default.multiline_entries(), 1);

        let mut joined = History::new();
        joined
            .load_file_with_options(
                &path,
                Some(1),
                HistoryReadOptions {
                    multiline: HistoryMultiline::Joined,
                    write_timestamps: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(joined.len(), 1);
        assert_eq!(joined.entries()[0].line_bytes, expected_line);
        assert_eq!(
            joined.entries()[0].timestamp.as_deref(),
            Some(expected_stamp.as_slice())
        );
        assert_eq!(joined.multiline_entries(), 1);

        // A large plain file takes the peek-selected PerLine suffix instead.
        let plain_path = dir.path().join("plain");
        let mut plain_bytes = Vec::new();
        for index in 0..200_000 {
            plain_bytes.extend_from_slice(format!("command-{index}\n").as_bytes());
        }
        fs::write(&plain_path, &plain_bytes).unwrap();
        let mut plain = History::new();
        plain.load_file(&plain_path, Some(1)).unwrap();
        assert_eq!(plain.len(), 1);
        assert_eq!(plain.entries()[0].line_bytes, b"command-199999");
        assert_eq!(plain.entries()[0].timestamp, None);
        assert_eq!(plain.multiline_entries(), 0);

        // Capped default continuation: with the flag set, a capped plain load
        // merges its single undelimited entry into the resident last entry.
        let stamped_path = dir.path().join("stamped");
        fs::write(&stamped_path, b"#1\ncmd1\n#2\ncmd2a\ncmd2b\n").unwrap();
        let plain_small = dir.path().join("plain-small");
        fs::write(&plain_small, b"a\nb\n").unwrap();
        let mut continued = History::new();
        continued.set_write_timestamps(true);
        continued.load_file(&stamped_path, None).unwrap();
        assert_eq!(continued.multiline_entries(), 1);
        continued.load_file(&plain_small, Some(10)).unwrap();
        assert_eq!(continued.len(), 2);
        assert_eq!(continued.entries()[1].line_bytes, b"cmd2a\ncmd2b\na\nb");

        // A truncated suffix drops the first entry, so the retained
        // timestamped entry starts a new entry instead of merging. (Under the
        // implicit marker the first line alone selects stamped format, hence
        // the leading `#0` record here.)
        let mixed_path = dir.path().join("mixed");
        fs::write(&mixed_path, b"#0\npre\n#5\npost\n").unwrap();
        let mut truncated = History::new();
        truncated.push("resident");
        truncated.set_write_timestamps(true);
        truncated.load_file(&stamped_path, None).unwrap();
        truncated.load_file(&mixed_path, Some(1)).unwrap();
        // The load cap also trims the history to one entry; without a merge
        // that survivor is exactly the retained suffix entry.
        assert_eq!(truncated.len(), 1);
        assert_eq!(truncated.entries()[0].line_bytes, b"post");
        assert_eq!(
            truncated.entries()[0].timestamp.as_deref(),
            Some(b"#5".as_slice())
        );
    }

    #[test]
    fn capped_range_suffix_load_streams_large_timestamped_file() {
        // Bounded range retention: a 200k-line timestamped file loads a large
        // range capped at one through the streaming range suffix readers, for
        // default-effective, explicit PerLine and explicit Joined policies.
        // Returning the correct last entry is the structural evidence
        // (full-parse parity for ranges is pinned by the existing range
        // fixtures); no timing is asserted.
        const ENTRIES: usize = 100_000;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut bytes = Vec::new();
        for index in 0..ENTRIES {
            bytes.extend_from_slice(format!("#{index}\nline-{index}\n").as_bytes());
        }
        fs::write(&path, &bytes).unwrap();
        let expected_line = format!("line-{}", ENTRIES - 1).into_bytes();
        let expected_stamp = format!("#{}", ENTRIES - 1).into_bytes();

        // Default-effective PerLine via stifle: the range still streams only
        // the effective-limit suffix.
        let mut stifled = History::new();
        stifled.stifle(1);
        stifled.load_file_range(&path, 0, None, None).unwrap();
        assert_eq!(stifled.len(), 1);
        assert_eq!(stifled.entries()[0].line_bytes, expected_line);
        assert_eq!(
            stifled.entries()[0].timestamp.as_deref(),
            Some(expected_stamp.as_slice())
        );

        // Explicit PerLine range with a call cap.
        let mut per_line = History::new();
        per_line
            .load_file_range_with_options(
                &path,
                0,
                None,
                Some(1),
                HistoryReadOptions {
                    multiline: HistoryMultiline::PerLine,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(per_line.len(), 1);
        assert_eq!(per_line.entries()[0].line_bytes, expected_line);
        assert_eq!(
            per_line.entries()[0].timestamp.as_deref(),
            Some(expected_stamp.as_slice())
        );

        // Explicit Joined range with a call cap and a flipped counter.
        let mut joined = History::new();
        joined
            .load_file_range_with_options(
                &path,
                0,
                None,
                Some(1),
                HistoryReadOptions {
                    multiline: HistoryMultiline::Joined,
                    write_timestamps: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(joined.len(), 1);
        assert_eq!(joined.entries()[0].line_bytes, expected_line);
        assert_eq!(
            joined.entries()[0].timestamp.as_deref(),
            Some(expected_stamp.as_slice())
        );
        assert_eq!(joined.multiline_entries(), 1);

        // A mid-file window still selects the range suffix, not the file suffix.
        let mut window = History::new();
        window
            .load_file_range_with_options(
                &path,
                90_000,
                Some(95_000),
                Some(1),
                HistoryReadOptions {
                    multiline: HistoryMultiline::PerLine,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(window.len(), 1);
        assert_eq!(window.entries()[0].line_bytes, b"line-94999");
        assert_eq!(
            window.entries()[0].timestamp.as_deref(),
            Some(b"#94999".as_slice())
        );
    }

    #[test]
    fn empty_resident_joined_merge_keeps_leading_newline() {
        // GNU `add_history("")` with `history_multiline_entries` set joins a
        // following plain `x\ny` load as `"\nx\ny"`: the merge always
        // appends `"\\n" + segment`, even when the resident entry is empty.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        fs::write(&path, b"x\ny\n").unwrap();
        for cap in [None, Some(1)] {
            let mut history = History::new();
            history.push("");
            history.set_multiline_entries(1);
            history.load_file(&path, cap).unwrap();
            assert_eq!(history.len(), 1);
            assert_eq!(history.entries()[0].line_bytes, b"\nx\ny");
        }
    }

    #[test]
    fn capped_load_matches_unbounded_streaming_import() {
        fn options(
            multiline: HistoryMultiline,
            nul_policy: HistoryNulPolicy,
        ) -> HistoryReadOptions {
            HistoryReadOptions {
                multiline,
                nul_policy,
                ..Default::default()
            }
        }

        #[derive(Clone, Copy)]
        struct Fixture<'a> {
            bytes: &'a [u8],
            options: HistoryReadOptions,
            caps: &'a [usize],
        }

        let small_caps = [0, 1, usize::MAX];
        let suffix_caps = [0, 1, 10, usize::MAX];
        let nul_input = b"#1\0suffix\n\0hidden\nalpha\0tail\n\n#2\nbeta\n#3\nlast\n";
        let mut many_blocks = Vec::new();
        for index in 0..14usize {
            let command = "x".repeat(if index % 2 == 0 { 9000 } else { index + 1 });
            many_blocks.extend_from_slice(
                format!(
                    "#{}\n\n{command}\nraw\n\n#{}\n\n#{}\n",
                    index * 3,
                    index * 3 + 1,
                    index * 3 + 2
                )
                .as_bytes(),
            );
        }
        // The timestamp carrier is deliberately outside the retained suffix.
        let carrier_outside_suffix = b"#1\n\n0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n\n";
        let fixtures = [
            Fixture {
                bytes: b"alpha\n\nbravo\r\ncharlie\nunterminated",
                options: options(HistoryMultiline::PerLine, HistoryNulPolicy::Preserve),
                caps: &small_caps,
            },
            Fixture {
                bytes: b"\nalpha\n\nbravo\r\ncharlie\nunterminated",
                options: options(HistoryMultiline::Joined, HistoryNulPolicy::Preserve),
                caps: &small_caps,
            },
            Fixture {
                bytes: nul_input,
                options: options(HistoryMultiline::PerLine, HistoryNulPolicy::Preserve),
                caps: &small_caps,
            },
            Fixture {
                bytes: nul_input,
                options: options(HistoryMultiline::PerLine, HistoryNulPolicy::TruncateAtNul),
                caps: &small_caps,
            },
            Fixture {
                bytes: nul_input,
                options: options(HistoryMultiline::Joined, HistoryNulPolicy::Preserve),
                caps: &small_caps,
            },
            Fixture {
                bytes: nul_input,
                options: options(HistoryMultiline::Joined, HistoryNulPolicy::TruncateAtNul),
                caps: &small_caps,
            },
            Fixture {
                bytes: b"#1\n\nfirst\n\nsecond\n#2\n\n#3\nlast\n",
                options: options(HistoryMultiline::Joined, HistoryNulPolicy::Preserve),
                caps: &small_caps,
            },
            Fixture {
                bytes: b"\nplain\n\nlast\n",
                options: options(HistoryMultiline::Joined, HistoryNulPolicy::Preserve),
                caps: &small_caps,
            },
            Fixture {
                bytes: carrier_outside_suffix,
                options: options(HistoryMultiline::PerLine, HistoryNulPolicy::Preserve),
                caps: &suffix_caps,
            },
            Fixture {
                bytes: &many_blocks,
                options: options(HistoryMultiline::PerLine, HistoryNulPolicy::Preserve),
                caps: &suffix_caps,
            },
            Fixture {
                bytes: &many_blocks,
                options: options(HistoryMultiline::Joined, HistoryNulPolicy::Preserve),
                caps: &suffix_caps,
            },
        ];

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut empty_stifled = History::new();
        empty_stifled.stifle(0);
        let initial_histories = [
            History::new(),
            empty_stifled,
            seeded_history(Some(2), 1),
            seeded_history(Some(2), 7),
        ];

        // Exercise each distinct parser path once or twice, then cross only
        // the cap and resident-state boundaries that affect import accounting.
        // The public file fixtures cover the broader parser compatibility
        // matrix; repeating every fixture across every cursor and cap added
        // thousands of equivalent comparisons without strengthening parity.
        for fixture in fixtures {
            fs::write(&path, fixture.bytes).unwrap();
            let (full, leading_full) = if fixture.options.multiline == HistoryMultiline::Joined {
                let (records, _, _, leading_unmarked) = read_history_joined(
                    fs::File::open(&path).unwrap(),
                    None,
                    fixture.options.nul_policy,
                    fixture.options.timestamp_marker,
                )
                .unwrap();
                (records, leading_unmarked)
            } else {
                (
                    read_history_records(fs::File::open(&path).unwrap(), fixture.options)
                        .unwrap()
                        .0,
                    false,
                )
            };

            for &cap in fixture.caps {
                for initial in &initial_histories {
                    let mut expected = initial.clone();
                    if fixture.options.multiline == HistoryMultiline::Joined {
                        expected.import_joined_records(full.clone(), leading_full, Some(cap));
                    } else {
                        expected.import_records(full.clone(), Some(cap));
                    }
                    expected.file_loaded_len = expected.entries.len();

                    let mut actual = initial.clone();
                    actual
                        .load_file_with_options(&path, Some(cap), fixture.options)
                        .unwrap();
                    assert_same_history(&actual, &expected);
                }
            }
        }
    }

    #[test]
    fn per_line_streaming_read_matches_collected_import() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        // Explicit markers plus blank lines: leading plain entries need
        // generated stamps, blanks are filtered, and pending timestamps attach
        // to the next nonblank command.
        let fixture = b"first\n\n!1700000000\nsecond\nthird\n\n!1700000001\nfourth\nplain-tail\n";
        fs::write(&path, fixture).unwrap();
        let options = HistoryReadOptions {
            multiline: HistoryMultiline::PerLine,
            nul_policy: HistoryNulPolicy::Preserve,
            timestamp_marker: Some(b'!'),
            ..Default::default()
        };

        let direct = History::read_file_with_options(&path, options).unwrap();
        let (collected, _) = read_history_per_line_records(
            fs::File::open(&path).unwrap(),
            options.nul_policy,
            options.timestamp_marker,
        )
        .unwrap();
        let mut expected = History::new();
        expected.import_records(collected, None);
        expected.file_loaded_len = expected.entries.len();

        assert_eq!(direct.len(), expected.len(), "entry count");
        assert_eq!(direct.len(), 5, "fixture entry count");
        for (direct_entry, expected_entry) in direct.entries().iter().zip(expected.entries().iter())
        {
            assert_eq!(
                direct_entry.line_bytes, expected_entry.line_bytes,
                "command bytes"
            );
            assert!(!direct_entry.line_bytes.is_empty(), "blanks are filtered");
            if direct_entry.timestamp == expected_entry.timestamp {
                continue;
            }
            // Generated `<marker><seconds>` stamps may straddle a second
            // boundary between the two parses; only their shape is pinned
            // here, while explicit stamps must match exactly.
            for timestamp in [&direct_entry.timestamp, &expected_entry.timestamp] {
                let timestamp = timestamp.as_ref().expect("generated stamp is Some");
                assert_eq!(timestamp[0], b'!', "generated marker");
                assert!(
                    timestamp.len() > 1 && timestamp[1..].iter().all(|byte| byte.is_ascii_digit()),
                    "generated stamp is marker plus digits: {timestamp:?}"
                );
            }
        }
        // Explicit records survive the streaming path unchanged.
        assert_eq!(
            direct.entries()[1].timestamp.as_deref(),
            Some(b"!1700000000".as_slice())
        );
        assert_eq!(
            direct.entries()[3].timestamp.as_deref(),
            Some(b"!1700000001".as_slice())
        );
        // Generated entries are filled on both paths.
        assert!(
            direct
                .entries()
                .iter()
                .all(|entry| entry.timestamp.is_some())
        );
        // A fresh read starts positioned at the first entry, like the
        // collected/import path, and reports the loaded length.
        assert_eq!(direct.where_history(), 0);
        assert_eq!(direct.where_history(), expected.where_history());
        assert_eq!(direct.cursor_state(), expected.cursor_state());
        assert_eq!(direct.file_loaded_len, expected.file_loaded_len);
        assert_eq!(direct.file_loaded_len, direct.len());

        // A mid-scan failure still propagates before a History is returned.
        FAIL_READ_AFTER_LINES.with(|fail| fail.set(Some(2)));
        let error = History::read_file_with_options(&path, options).unwrap_err();
        assert_eq!(error.to_string(), "injected read error");
        assert_eq!(FAIL_READ_AFTER_LINES.with(Cell::get), None);
    }

    #[test]
    fn range_nul_truncation_counts_blank_physical_lines_in_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        fs::write(&path, b"before\n\0hidden\nafter\nlast\n").unwrap();
        let options = HistoryReadOptions {
            nul_policy: HistoryNulPolicy::TruncateAtNul,
            range_policy: HistoryRangePolicy::GnuReadline83,
            ..HistoryReadOptions::default()
        };
        let history = History::read_file_range_with_options(&path, 1, Some(3), options).unwrap();
        assert_eq!(
            history
                .entries()
                .iter()
                .map(|entry| entry.line())
                .collect::<Vec<_>>(),
            ["after"]
        );
    }

    #[test]
    fn stifled_full_and_range_imports_match_pinned_read_history_event_bases() {
        fn assert_event_expansion(history: &History, event: usize, line: &str) {
            let expression = format!("!{event}");
            let expanded = expand_history(
                expression.as_bytes(),
                history,
                HistoryChars::parse("!^#"),
                &HistoryExpansionPolicy::default(),
                |_| false,
            )
            .unwrap();
            assert_eq!(expanded, line.as_bytes());
        }

        fn assert_import_result(
            history: &History,
            base: usize,
            lines: &[&str],
            position: usize,
            current: Option<&str>,
            first_event_line: &str,
            last_event_line: &str,
        ) {
            assert_eq!(history.event_base(), Some(base));
            assert_eq!(
                history
                    .entries()
                    .iter()
                    .map(|entry| entry.line())
                    .collect::<Vec<_>>(),
                lines.to_vec()
            );
            assert_eq!(history.where_history(), position);
            let current_line = history
                .current_history()
                .map(|entry| entry.line().into_owned());
            assert_eq!(current_line.as_deref(), current);
            assert_event_expansion(history, base, first_event_line);
            assert_event_expansion(history, base + lines.len() - 1, last_event_line);
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        fs::write(&path, b"file-alpha\nfile-beta\nfile-gamma\nfile-delta\n").unwrap();

        // Match the pinned oracle's active cap, not the separate per-load cap.
        let mut full_empty = History::new();
        full_empty.stifle(2);
        full_empty.load_file(&path, None).unwrap();
        assert_import_result(
            &full_empty,
            3,
            &["file-gamma", "file-delta"],
            0,
            Some("file-gamma"),
            "file-gamma",
            "file-delta",
        );

        let mut range_empty = History::new();
        range_empty.stifle(2);
        range_empty
            .load_file_range(&path, 0, Some(3), None)
            .unwrap();
        assert_import_result(
            &range_empty,
            2,
            &["file-beta", "file-gamma"],
            0,
            Some("file-beta"),
            "file-beta",
            "file-gamma",
        );

        let mut full_existing = History::new();
        for line in ["old-a", "old-b", "old-c"] {
            full_existing.push(line);
        }
        assert!(full_existing.set_pos(3));
        full_existing.stifle(2);
        full_existing.load_file(&path, None).unwrap();
        assert_import_result(
            &full_existing,
            5,
            &["file-gamma", "file-delta"],
            3,
            None,
            "file-gamma",
            "file-delta",
        );

        let mut range_existing = History::new();
        for line in ["old-a", "old-b", "old-c"] {
            range_existing.push(line);
        }
        assert!(range_existing.set_pos(3));
        range_existing.stifle(2);
        range_existing
            .load_file_range(&path, 0, Some(3), None)
            .unwrap();
        assert_import_result(
            &range_existing,
            4,
            &["file-beta", "file-gamma"],
            3,
            None,
            "file-beta",
            "file-gamma",
        );
    }

    #[test]
    fn capped_load_errors_do_not_mutate_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        for multiline in [HistoryMultiline::PerLine, HistoryMultiline::Joined] {
            for cap in [0, 1, 10, usize::MAX] {
                let mut history = seeded_history(Some(3), 7);
                let before = history.clone();
                assert!(
                    history
                        .load_file_with_multiline(dir.path().join("missing"), Some(cap), multiline)
                        .is_err()
                );
                assert_same_history(&history, &before);
                assert!(
                    history
                        .load_file_with_multiline(dir.path(), Some(cap), multiline)
                        .is_err()
                );
                assert_same_history(&history, &before);
                #[cfg(unix)]
                {
                    let error = history
                        .load_file_with_multiline("/dev/null", Some(cap), multiline)
                        .unwrap_err();
                    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
                    assert_same_history(&history, &before);
                }
                for fixture in [
                    b"one\ntwo\nthree\n".as_slice(),
                    b"#1\none\n#2\ntwo\n#3\nthree\n",
                ] {
                    fs::write(&path, fixture).unwrap();
                    // Fail at EOF, after Joined has accumulated plain payload or
                    // emitted timestamped blocks (and evicted one at cap=1).
                    FAIL_READ_AFTER_LINES.with(|fail| {
                        fail.set(Some(fixture.iter().filter(|b| **b == b'\n').count()))
                    });
                    let error = history
                        .load_file_with_multiline(&path, Some(cap), multiline)
                        .unwrap_err();
                    assert_eq!(error.to_string(), "injected read error");
                    assert_eq!(FAIL_READ_AFTER_LINES.with(Cell::get), None);
                    assert_same_history(&history, &before);
                }
            }
        }
    }

    #[test]
    fn range_stops_before_later_scan_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        fs::write(&path, b"#1\n\ncarrier\nlater\n").unwrap();
        // The blank counts, the timestamp does not. Neither grouping may
        // continue reading after the two selected command lines.
        for multiline in [HistoryMultiline::PerLine, HistoryMultiline::Joined] {
            FAIL_READ_AFTER_LINES.with(|fail| fail.set(Some(3)));
            let result = History::read_file_range_with_multiline(&path, 0, Some(2), multiline);
            let remaining = FAIL_READ_AFTER_LINES.with(|fail| fail.replace(None));
            assert_eq!(remaining, Some(0));
            assert_eq!(result.unwrap().entries[0].line_bytes, b"carrier");
        }
    }

    #[test]
    fn append_sync_data_is_requested_only_when_enabled_and_propagates_failure() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                SYNC_DATA_CALLS.with(|calls| calls.set(0));
                FAIL_SYNC_DATA.with(|fail| fail.set(false));
            }
        }
        SYNC_DATA_CALLS.with(|calls| calls.set(0));
        FAIL_SYNC_DATA.with(|fail| fail.set(false));
        let _reset = Reset;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut history = History::new();
        history.push("alpha");
        history.append_file(&path, 0).unwrap();
        assert_eq!(SYNC_DATA_CALLS.with(Cell::get), 0);

        let options = HistoryAppendOptions {
            sync_data: true,
            ..HistoryAppendOptions::default()
        };
        FAIL_SYNC_DATA.with(|fail| fail.set(true));
        let error = history
            .append_file_with_options(&path, 0, options)
            .unwrap_err();
        assert_eq!(error.to_string(), "injected sync_data error");
        assert_eq!(SYNC_DATA_CALLS.with(Cell::get), 1);

        #[cfg(any(unix, windows))]
        {
            let lock_probe = OpenOptions::new().write(true).open(&path).unwrap();
            lock_probe
                .try_lock()
                .expect("sync error released append lock");
            lock_probe.unlock().unwrap();
        }

        history.append_file_with_options(&path, 0, options).unwrap();
        assert_eq!(SYNC_DATA_CALLS.with(Cell::get), 2);
        assert_eq!(fs::read(&path).unwrap(), b"alpha\nalpha\nalpha\n");
    }

    fn with_close_error(operation: impl FnOnce() -> io::Result<()>) {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                FAIL_CLOSE.with(|fail| fail.set(false));
            }
        }
        assert!(!FAIL_CLOSE.with(|fail| fail.replace(true)));
        let _reset = Reset;
        let error = operation().unwrap_err();
        assert_eq!(error.to_string(), "injected close error");
        assert!(!FAIL_CLOSE.with(Cell::get), "close seam was not reached");
    }

    // Override only this thread's name sequence, resetting even after a panic.
    fn with_tmp_nonce<T>(operation: impl FnOnce() -> T) -> T {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                TMP_NONCE.with(|next| next.set(None));
            }
        }
        assert_eq!(TMP_NONCE.with(|next| next.replace(Some(0))), None);
        let _reset = Reset;
        operation()
    }

    #[test]
    fn atomic_attempt_budget_controls_collision_success_and_exhaustion() {
        use std::num::NonZeroUsize;

        assert_eq!(
            HistoryWriteOptions::default().temporary_file_attempts.get(),
            100
        );
        let mut history = History::new();
        history.push("replacement");
        history.add_time("#123");
        // A default write stops at 100 collisions, while a configured write
        // can reach the free 101st name. A one-attempt policy never retries.
        for (attempts, collisions, succeeds) in [
            (None, 100, false),
            (Some(1), 1, false),
            (Some(2), 1, true),
            (Some(101), 100, true),
        ] {
            for operation in 0..4 {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("history");
                fs::write(&path, b"one\ntwo\ntail").unwrap();
                let base = history_tmp_path(&path);
                for nonce in 0..collisions {
                    fs::write(unique_tmp_path(&base, nonce), b"collision").unwrap();
                }
                with_tmp_nonce(|| {
                    let result = if let Some(attempts) = attempts {
                        let options = HistoryWriteOptions {
                            temporary_file_attempts: NonZeroUsize::new(attempts).unwrap(),
                            ..HistoryWriteOptions::default()
                        };
                        match operation {
                            0 => history.write_file_with_options(&path, options),
                            1 => history.write_file_with_options(
                                &path,
                                HistoryWriteOptions {
                                    write_timestamps: Some(true),
                                    ..options
                                },
                            ),
                            limit => History::truncate_file_with_options(&path, limit - 2, options),
                        }
                    } else {
                        match operation {
                            0 => history.write_file(&path),
                            1 => history.write_file_with_options(
                                &path,
                                HistoryWriteOptions {
                                    write_timestamps: Some(true),
                                    ..HistoryWriteOptions::default()
                                },
                            ),
                            limit => History::truncate_file(&path, limit - 2),
                        }
                    };
                    if succeeds {
                        result.unwrap();
                    } else {
                        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
                    }
                    let used = collisions + u64::from(succeeds);
                    assert_eq!(TMP_NONCE.with(Cell::get), Some(used));
                });
                let expected: &[u8] = if succeeds {
                    match operation {
                        0 => b"replacement\n",
                        1 => b"#123\nreplacement\n",
                        2 => b"",
                        _ => b"two\ntail",
                    }
                } else {
                    b"one\ntwo\ntail"
                };
                assert_eq!(fs::read(&path).unwrap(), expected);
                for nonce in 0..collisions {
                    assert_eq!(
                        fs::read(unique_tmp_path(&base, nonce)).unwrap(),
                        b"collision"
                    );
                }
                assert_eq!(
                    fs::read_dir(dir.path()).unwrap().count(),
                    collisions as usize + 1
                );
            }
        }
    }

    #[test]
    fn atomic_non_collision_error_returns_without_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing-parent/history");
        with_tmp_nonce(|| {
            let error = History::new()
                .write_file_with_options(&path, HistoryWriteOptions::default())
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
            assert_eq!(TMP_NONCE.with(Cell::get), Some(1));
        });
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn atomic_close_failure_preserves_destination_and_removes_temp() {
        for existing in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("history");
            if existing {
                fs::write(&path, b"sentinel\n").unwrap();
            }
            let mut history = History::new();
            history.push("replacement");
            with_close_error(|| history.write_file(&path));
            if existing {
                assert_eq!(fs::read(&path).unwrap(), b"sentinel\n");
            } else {
                assert!(!path.exists());
            }
            assert_eq!(
                fs::read_dir(dir.path()).unwrap().count(),
                usize::from(existing)
            );

            // A later successful close publishes the replacement normally.
            history.write_file(&path).unwrap();
            assert_eq!(fs::read(&path).unwrap(), b"replacement\n");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn truncate_close_failure_preserves_destination_and_removes_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        for limit in [0, 1] {
            fs::write(&path, b"one\ntwo\ntail").unwrap();
            with_close_error(|| History::truncate_file(&path, limit));
            assert_eq!(fs::read(&path).unwrap(), b"one\ntwo\ntail");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
            History::truncate_file(&path, limit).unwrap();
            let expected: &[u8] = if limit == 0 { b"" } else { b"two\ntail" };
            assert_eq!(fs::read(&path).unwrap(), expected);
        }
    }

    #[test]
    fn atomic_write_failure_preserves_primary_error_and_removes_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        fs::write(&path, b"sentinel\n").unwrap();
        let error = write_atomic(&path, HistoryWriteOptions::default(), |file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("write failure"))
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "write failure");
        assert_eq!(fs::read(&path).unwrap(), b"sentinel\n");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    #[cfg(unix)]
    fn preserved_mode_is_not_exposed_during_writing_or_after_failure() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        let link = dir.path().join("link");
        fs::write(&target, b"sentinel\n").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
        symlink("target", &link).unwrap();
        let options = HistoryWriteOptions {
            preserve_symlink_target_mode: true,
            ..HistoryWriteOptions::default()
        };
        for fail_write in [true, false] {
            let operation = || {
                write_atomic(&link, options, |file| {
                    assert_eq!(file.metadata()?.permissions().mode() & 0o7777, 0o600);
                    file.write_all(b"partial")?;
                    if fail_write {
                        Err(io::Error::other("write failure"))
                    } else {
                        Ok(())
                    }
                })
            };
            if fail_write {
                assert_eq!(operation().unwrap_err().to_string(), "write failure");
            } else {
                with_close_error(operation);
            }
            assert_eq!(fs::read(&target).unwrap(), b"sentinel\n");
            assert_eq!(
                fs::metadata(&target).unwrap().permissions().mode() & 0o7777,
                0o640
            );
            assert_eq!(fs::read_link(&link).unwrap(), Path::new("target"));
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn coordinated_truncate_orders_waiting_append_new_on_replacement() {
        use std::thread;

        let dir = tempfile::tempdir().unwrap();
        for (case, max_len, initial, expected) in [
            (
                "truncate",
                1usize,
                &b"old1\nold2\n"[..],
                &b"old2\nappended\n"[..],
            ),
            (
                "no-truncate",
                2usize,
                &b"old1\nold2\n"[..],
                &b"old1\nold2\nappended\n"[..],
            ),
        ] {
            let path = dir.path().join(case);
            fs::write(&path, initial).unwrap();
            let mut history = History::read_file(&path).unwrap();
            history.push("appended");

            let (truncate_locked, truncate_locked_wait) = sync_channel(0);
            let (truncate_resume, truncate_resume_wait) = sync_channel(0);
            let truncate_path = path.clone();
            let truncator = thread::spawn(move || {
                TRUNCATE_AFTER_LOCK.with(|slot| {
                    *slot.borrow_mut() = Some((truncate_locked, truncate_resume_wait));
                });
                History::truncate_file(&truncate_path, max_len)
            });
            truncate_locked_wait
                .recv_timeout(PAUSE_TIMEOUT)
                .expect("truncate acquires the file lock");

            let (append_opened, append_opened_wait) = sync_channel(0);
            let (append_resume, append_resume_wait) = sync_channel(0);
            let append_path = path.clone();
            let appender = thread::spawn(move || {
                APPEND_AFTER_OPEN.with(|slot| {
                    *slot.borrow_mut() = Some((append_opened, append_resume_wait));
                });
                let result = history.append_new_to_file(&append_path);
                (history, result)
            });
            append_opened_wait
                .recv_timeout(PAUSE_TIMEOUT)
                .expect("append opens the pre-replacement file");

            // Let truncate finish while the append still waits on the old inode.
            truncate_resume.send(()).unwrap();
            truncator.join().unwrap().unwrap();
            append_resume.send(()).unwrap();
            let (history, result) = appender.join().unwrap();
            result.unwrap();

            assert_eq!(fs::read(&path).unwrap(), expected, "{case}");
            assert_eq!(history.file_loaded_len, 3, "{case}");
        }
    }

    #[test]
    fn append_close_failure_does_not_advance_loaded_watermark() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        fs::write(&path, b"loaded\n").unwrap();
        let mut history = History::read_file(&path).unwrap();
        history.push("new");
        history.add_time("#123");
        let loaded = history.file_loaded_len;
        with_close_error(|| {
            history.append_new_to_file_with_options(
                &path,
                HistoryAppendOptions {
                    write_timestamps: Some(true),
                    ..HistoryAppendOptions::default()
                },
            )
        });
        assert_eq!(history.file_loaded_len, loaded);
        // Append is not transactional: bytes may already have been written.
        assert_eq!(fs::read(&path).unwrap(), b"loaded\n#123\nnew\n");
        history
            .append_new_to_file_with_options(
                &path,
                HistoryAppendOptions {
                    write_timestamps: Some(true),
                    ..HistoryAppendOptions::default()
                },
            )
            .unwrap();
        assert_eq!(history.file_loaded_len, history.entries.len());
        assert_eq!(fs::read(&path).unwrap(), b"loaded\n#123\nnew\n#123\nnew\n");
    }

    #[test]
    fn in_place_write_reports_close_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        with_close_error(|| write_in_place(&path, |file| file.write_all(b"new\n")));
        assert_eq!(fs::read(&path).unwrap(), b"new\n");
    }

    #[cfg(unix)]
    #[test]
    fn non_regular_write_reports_close_failure() {
        let mut history = History::new();
        history.push("discarded");
        with_close_error(|| history.write_file("/dev/null"));
    }
}
