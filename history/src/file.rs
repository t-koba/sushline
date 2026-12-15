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

/// Event evictions and front trims an import would perform with the full set
/// of parsed records, without considering the payloads themselves.
fn import_trim_counts(
    initial_len: usize,
    imported: usize,
    stifle_cap: Option<usize>,
    import_cap: Option<usize>,
) -> (usize, usize) {
    let (event_evictions, resident_len) = if imported == 0 {
        (0, initial_len)
    } else {
        let appended_len = initial_len.saturating_add(imported);
        match stifle_cap {
            Some(cap) => (appended_len.saturating_sub(cap), appended_len.min(cap)),
            None => (0, appended_len),
        }
    };
    let import_trims = import_cap.map_or(0, |cap| resident_len.saturating_sub(cap));
    (
        event_evictions,
        event_evictions.saturating_add(import_trims),
    )
}

/// Effective retained limit for streaming dispatch: the import-side
/// intersection of the per-call cap and the stifle cap.
///
/// `import_trim_counts`/`enforce_max_len`/`push_entry` retain at most
/// `min(call_cap, stifle_cap)` entries (with `None` as infinity), so a
/// suffix of that size carries the full result and the omitted prefix is
/// restored through omit accounting. A finite effective limit selects the
/// suffix-streaming readers; `None` keeps the unbounded streaming path.
fn effective_retained_limit(call_cap: Option<usize>, stifle_cap: Option<usize>) -> Option<usize> {
    match (call_cap, stifle_cap) {
        (Some(call), Some(stifle)) => Some(call.min(stifle)),
        (Some(call), None) => Some(call),
        (None, Some(stifle)) => Some(stifle),
        (None, None) => None,
    }
}

#[cfg(any(unix, windows))]
struct AppendGuard {
    file: Option<fs::File>,
}

#[cfg(any(unix, windows))]
impl AppendGuard {
    fn acquire(file: fs::File) -> io::Result<Self> {
        file.lock()?;
        Ok(Self { file: Some(file) })
    }

    fn file_mut(&mut self) -> &mut fs::File {
        self.file.as_mut().expect("append guard holds a file")
    }

    fn close(mut self) -> io::Result<()> {
        let file = self.file.take().expect("append guard holds a file");
        let _ = file.unlock();
        close_file(file)
    }
}

#[cfg(any(unix, windows))]
impl Drop for AppendGuard {
    fn drop(&mut self) {
        if let Some(file) = self.file.as_ref() {
            let _ = file.unlock();
        }
    }
}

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

fn read_default_file_from_environment(
    get: impl Fn(&str) -> Option<OsString>,
    windows: bool,
    policy: HistoryHomeUnsetPolicy,
    options: HistoryReadOptions,
) -> io::Result<History> {
    match default_file_path_from_environment_with_home_unset_policy(get, windows, policy) {
        Some(path) => History::read_file_with_options(path, options),
        None => Ok(History::new()),
    }
}

fn load_default_file_from_environment(
    history: &mut History,
    get: impl Fn(&str) -> Option<OsString>,
    windows: bool,
    policy: HistoryHomeUnsetPolicy,
    max_entries: Option<usize>,
    options: HistoryReadOptions,
) -> io::Result<()> {
    if let Some(path) =
        default_file_path_from_environment_with_home_unset_policy(get, windows, policy)
    {
        history.load_file_with_options(path, max_entries, options)?;
    }
    Ok(())
}

impl History {
    /// Post-transition counter for a read/load: the pre-read counter plus one
    /// when the write-timestamps knob is set and the file leads with a
    /// timestamp record, otherwise unchanged. Callers assign this on success.
    fn transitioned_counter(&self, write_timestamps: bool, leading: bool) -> i64 {
        if write_timestamps && leading {
            self.multiline_entries.wrapping_add(1)
        } else {
            self.multiline_entries
        }
    }

    /// Return the default history file path.
    ///
    /// A present `HOME` yields `$HOME/.history`, including the relative
    /// `.history` path when `HOME` is empty. If `HOME` is unset on Windows,
    /// `USERPROFILE` is used, then the `HOMEDRIVE`/`HOMEPATH` pair; otherwise
    /// the path is relative `./.history`. On Unix, non-UTF-8 `HOME` bytes are
    /// preserved. This path helper keeps the current-directory fallback; use
    /// [`Self::read_default_file_with_home_unset_policy`] or
    /// [`Self::load_default_file_with_home_unset_policy`] to choose the
    /// no-home policy, or their `*_with_options_and_home_unset_policy`
    /// variants to combine it with parser options.
    pub fn default_file_path() -> PathBuf {
        default_file_path_from_environment(|name| std::env::var_os(name), cfg!(windows))
    }

    /// Read the default history file using the existing current-directory
    /// fallback when no home directory is configured.
    pub fn read_default_file() -> io::Result<Self> {
        Self::read_default_file_with_home_unset_policy(HistoryHomeUnsetPolicy::CurrentDirectory)
    }

    /// Read the default history file with an explicit policy for an unset home.
    /// `NoFile` returns an empty history without opening `./.history`; on Unix,
    /// this matches only the pinned GNU Readline 8.3-p6 `read_history(NULL)`
    /// fixture. A present but empty `HOME` still selects `.history`.
    pub fn read_default_file_with_home_unset_policy(
        policy: HistoryHomeUnsetPolicy,
    ) -> io::Result<Self> {
        match default_file_path_from_environment_with_home_unset_policy(
            |name| std::env::var_os(name),
            cfg!(windows),
            policy,
        ) {
            Some(path) => Self::read_file(path),
            None => Ok(Self::new()),
        }
    }

    /// Read the default history file with explicit parser options and unset-home policy.
    ///
    /// This composes the default-file path resolution used by
    /// [`Self::read_default_file_with_home_unset_policy`] with the parser used
    /// by [`Self::read_file_with_options`]. A present but empty `HOME` still
    /// selects `.history`; `NoFile` applies only when no home source is set.
    pub fn read_default_file_with_options_and_home_unset_policy(
        options: HistoryReadOptions,
        policy: HistoryHomeUnsetPolicy,
    ) -> io::Result<Self> {
        read_default_file_from_environment(
            |name| std::env::var_os(name),
            cfg!(windows),
            policy,
            options,
        )
    }

    /// Read file.
    ///
    /// Fresh defaults carry `write_timestamps=false` and start at
    /// [`Self::multiline_entries`] zero, so this always groups
    /// [`HistoryMultiline::PerLine`] and never flips, matching GNU
    /// `history_write_timestamps = 0` (pinned s3). Use
    /// [`Self::load_file`] with stored [`Self::write_timestamps`] or
    /// [`Self::read_file_with_options`] with
    /// [`HistoryReadOptions::write_timestamps`] to flip and join
    /// leading-stamped files.
    pub fn read_file(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = fs::File::open(path)?;
        let mut history = Self::new();
        // A fresh default carries wt=false and ml=0, so the post-transition
        // counter is 0 (PerLine) and never flips; no leading peek is needed.
        let _ = history.import_per_line_file(file, HistoryNulPolicy::Preserve, None)?;
        history.file_loaded_len = history.entries.len();
        Ok(history)
    }

    /// Read file with a multiline policy.
    ///
    /// The caller `multiline` decides grouping unchanged; with the default
    /// `write_timestamps=false` this never flips
    /// [`Self::multiline_entries`]. With the implicit `#` marker
    /// (`None`/`Some(0)`), the first physical line selects timestamped-file
    /// format and later `#` records delimit entries only in that format. An
    /// explicitly selected marker (`Some(b'#')` or another nonzero marker) is
    /// recognized throughout the file, including after an initial command
    /// line, matching the guarded GNU 8.3-p6 `!` and explicit-`#` fixtures for
    /// `plain-first\n<marker>1700000000\n<later>\n`. The options-taking
    /// readers then assign a generated `<marker><current Unix seconds>`
    /// timestamp to entries without an explicit record; see
    /// [`HistoryReadOptions::timestamp_marker`]. Use
    /// [`Self::read_file_with_options`] with `write_timestamps=true` to flip
    /// on a leading marker.
    pub fn read_file_with_multiline(
        path: impl AsRef<Path>,
        multiline: HistoryMultiline,
    ) -> io::Result<Self> {
        Self::read_file_with_options(
            path,
            HistoryReadOptions {
                multiline,
                ..Default::default()
            },
        )
    }

    /// Read a file with explicit grouping and NUL policies.
    ///
    /// Format selection follows [`Self::read_file_with_multiline`], after the
    /// NUL policy is applied to each completed physical line. When
    /// [`HistoryReadOptions::write_timestamps`] is set and the first physical
    /// line of the file is a marker-plus-digits record for
    /// [`HistoryReadOptions::timestamp_marker`], the fresh counter flips to 1
    /// before grouping; otherwise it stays 0. Grouping still follows the
    /// caller `multiline` unchanged. The range policy is ignored for
    /// full-file reads and loads; `timestamp_marker` controls which record
    /// prefix is recognized and, for an explicitly selected marker
    /// (`Some(b'#')` or another nonzero marker), which generated
    /// `<marker><current Unix seconds>` timestamps fill entries without an
    /// explicit record.
    pub fn read_file_with_options(
        path: impl AsRef<Path>,
        options: HistoryReadOptions,
    ) -> io::Result<Self> {
        let mut file = fs::File::open(path)?;
        let leading = peek_leading_timestamped(&mut file, options.timestamp_marker)?;
        file.seek(SeekFrom::Start(0))?;
        let ml_after = i64::from(options.write_timestamps && leading);
        let mut history = Self::new();
        if options.multiline == HistoryMultiline::PerLine {
            let _ =
                history.import_per_line_file(file, options.nul_policy, options.timestamp_marker)?;
        } else {
            let (records, _) = read_history_records(file, options)?;
            history.import_records(records, None);
        };
        history.multiline_entries = ml_after;
        history.file_loaded_len = history.entries.len();
        Ok(history)
    }

    /// Read file range.
    ///
    /// Fresh defaults carry `write_timestamps=false`, so this always groups
    /// [`HistoryMultiline::PerLine`] and never flips. FROM/TO
    /// bounds count physical command lines, including blank lines that carry
    /// no entry; timestamp records are metadata and do not count. This
    /// counting is pinned against GNU History 8.3 patch level 6 for the
    /// tested FROM<TO cases (see the paired range fixtures in
    /// `history/tests/history.rs`).
    ///
    /// FROM below TO makes TO exclusive. Equal and reversed bounds follow the
    /// pinned GNU History 8.3 patch-level-6 edge fixtures: they select at most
    /// one command position, stopping at a timestamp boundary at FROM, which
    /// may be blank and produce no entry. Forward ranges and explicit suffixes
    /// (`None`) are unchanged. Select `HistoryRangePolicy::Sushline` explicitly
    /// to keep the previous Sushline rule (equal bounds select the physical
    /// position at FROM; TO below FROM retains entries through EOF). This read
    /// does not change the file; pass `None` for an explicit suffix. The paired
    /// edge fixtures are in `history/tests/history.rs`.
    pub fn read_file_range(
        path: impl AsRef<Path>,
        from: usize,
        to: Option<usize>,
    ) -> io::Result<Self> {
        let file = fs::File::open(path)?;
        let mut history = Self::new();
        // A fresh default carries wt=false and ml=0, so grouping is always
        // PerLine and the counter never flips.
        let range_policy = HistoryRangePolicy::GnuReadline83;
        let gnu_edge =
            range_policy == HistoryRangePolicy::GnuReadline83 && to.is_some_and(|to| to <= from);
        let count = if gnu_edge { 1 } else { range_count(from, to) };
        let limit = to
            .filter(|to| gnu_edge || *to >= from)
            .map(|_| from.saturating_add(count));
        // Stream the range without materializing physical blocks; retention is
        // unbounded here (no cap), so the selected entries are held once.
        let (records, _, _) = read_history_range_per_line_stream(
            file,
            from,
            count,
            limit,
            None,
            HistoryNulPolicy::Preserve,
            None,
            gnu_edge,
        )?;
        history.import_records(records, None);
        history.file_loaded_len = history.entries.len();
        Ok(history)
    }

    /// Read file range with a multiline policy.
    ///
    /// Bounds, including equal/reversed cases and `None`, follow
    /// [`Self::read_file_range`]. The selected lines are grouped with
    /// `multiline`; a joined range can end with a partial block, and blank
    /// lines may contribute to that block.
    pub fn read_file_range_with_multiline(
        path: impl AsRef<Path>,
        from: usize,
        to: Option<usize>,
        multiline: HistoryMultiline,
    ) -> io::Result<Self> {
        Self::read_file_range_with_options(
            path,
            from,
            to,
            HistoryReadOptions {
                multiline,
                ..Default::default()
            },
        )
    }

    /// Read a range with explicit grouping, NUL and range-selection policies.
    ///
    /// Bounds and grouping follow [`Self::read_file_range`]; the default
    /// `HistoryRangePolicy::GnuReadline83` matches the pinned GNU 8.3
    /// patch-level-6 edge fixtures, while `HistoryRangePolicy::Sushline`
    /// keeps the previous equal-position and reversed-through-EOF selection.
    /// Lines made blank by NUL truncation still count toward the bounds.
    pub fn read_file_range_with_options(
        path: impl AsRef<Path>,
        from: usize,
        to: Option<usize>,
        options: HistoryReadOptions,
    ) -> io::Result<Self> {
        let mut file = fs::File::open(path)?;
        let leading = peek_leading_timestamped(&mut file, options.timestamp_marker)?;
        file.seek(SeekFrom::Start(0))?;
        let ml_after = i64::from(options.write_timestamps && leading);
        let mut history = Self::new();
        let (records, _) = read_history_range_records(file, from, to, options)?;
        history.import_records(records, None);
        history.multiline_entries = ml_after;
        history.file_loaded_len = history.entries.len();
        Ok(history)
    }

    /// Load the default history file using the existing current-directory
    /// fallback when no home directory is configured.
    pub fn load_default_file(&mut self, max_entries: Option<usize>) -> io::Result<()> {
        self.load_default_file_with_home_unset_policy(
            max_entries,
            HistoryHomeUnsetPolicy::CurrentDirectory,
        )
    }

    /// Load the default history file with an explicit policy for an unset home.
    /// `NoFile` leaves this history unchanged without opening `./.history`; on
    /// Unix, this matches only the pinned GNU Readline 8.3-p6
    /// `read_history(NULL)` fixture. A present but empty `HOME` still selects
    /// `.history`.
    pub fn load_default_file_with_home_unset_policy(
        &mut self,
        max_entries: Option<usize>,
        policy: HistoryHomeUnsetPolicy,
    ) -> io::Result<()> {
        if let Some(path) = default_file_path_from_environment_with_home_unset_policy(
            |name| std::env::var_os(name),
            cfg!(windows),
            policy,
        ) {
            let file = fs::File::open(path)?;
            self.load_blocks_default(file, max_entries)?;
        }
        Ok(())
    }

    /// Load the default history file with explicit parser options and unset-home policy.
    ///
    /// This composes default-file resolution with the parser used by
    /// [`Self::load_file_with_options`]. `NoFile` leaves this history unchanged
    /// without opening a path when no home source is set. A present but empty
    /// `HOME` still selects `.history`.
    pub fn load_default_file_with_options_and_home_unset_policy(
        &mut self,
        max_entries: Option<usize>,
        options: HistoryReadOptions,
        policy: HistoryHomeUnsetPolicy,
    ) -> io::Result<()> {
        load_default_file_from_environment(
            self,
            |name| std::env::var_os(name),
            cfg!(windows),
            policy,
            max_entries,
            options,
        )
    }

    /// Load file.
    ///
    /// When the stored [`Self::write_timestamps`] knob is set and the first
    /// physical line of the file is a marker-plus-digits record for the
    /// effective marker ([`Self::comment_char`]: `0`/`b'#'` keep the implicit
    /// `#`, any other byte selects that explicit marker), a successful load
    /// increments [`Self::multiline_entries`] by one before grouping,
    /// including capped loads and timestamp-only files; otherwise the counter
    /// is unchanged. The same read then groups as
    /// [`HistoryMultiline::Joined`] when the post-transition counter is
    /// nonzero, otherwise [`HistoryMultiline::PerLine`]. A leading unmarked
    /// Joined segment continues the resident last entry instead of starting a
    /// new entry.
    pub fn load_file(
        &mut self,
        path: impl AsRef<Path>,
        max_entries: Option<usize>,
    ) -> io::Result<()> {
        let file = fs::File::open(path)?;
        self.load_blocks_default(file, max_entries)
    }

    /// Load file with a multiline policy.
    ///
    /// The caller `multiline` decides grouping unchanged with
    /// `write_timestamps=false`, so this never flips
    /// [`Self::multiline_entries`]; the effective marker comes from the
    /// stored [`Self::comment_char`]. This imports entries into `self`;
    /// `max_entries` is applied after grouping. Use
    /// [`Self::load_file_with_options`] with `write_timestamps=true` to flip
    /// on a leading marker.
    pub fn load_file_with_multiline(
        &mut self,
        path: impl AsRef<Path>,
        max_entries: Option<usize>,
        multiline: HistoryMultiline,
    ) -> io::Result<()> {
        let marker = self.effective_read_marker();
        self.load_file_with_options(
            path,
            max_entries,
            HistoryReadOptions {
                multiline,
                timestamp_marker: marker,
                ..Default::default()
            },
        )
    }

    /// Load a file with explicit grouping and NUL policies, retaining at most
    /// `max_entries` entries after import. When
    /// [`HistoryReadOptions::write_timestamps`] is set and the first physical
    /// line of the file is a marker-plus-digits record for
    /// [`HistoryReadOptions::timestamp_marker`], the counter flips by one
    /// before grouping (peek at file start, so capped loads keep streaming
    /// retention); grouping still follows the caller `multiline`, and the
    /// counter is assigned the post-transition value on success. Format
    /// selection follows [`Self::read_file_with_options`]; the cap applies
    /// after grouping.
    pub fn load_file_with_options(
        &mut self,
        path: impl AsRef<Path>,
        max_entries: Option<usize>,
        options: HistoryReadOptions,
    ) -> io::Result<()> {
        let mut file = fs::File::open(path)?;
        let leading = peek_leading_timestamped(&mut file, options.timestamp_marker)?;
        file.seek(SeekFrom::Start(0))?;
        let ml_after = self.transitioned_counter(options.write_timestamps, leading);
        if options.multiline == HistoryMultiline::PerLine {
            let (records, total_records, _) =
                match effective_retained_limit(max_entries, self.max_entries) {
                    Some(limit) => read_history_suffix(
                        file,
                        limit,
                        options.nul_policy,
                        options.timestamp_marker,
                    )?,
                    None => {
                        let (records, _) = read_history_records(file, options)?;
                        let total_records = records.len();
                        (records, total_records, false)
                    }
                };
            let initial_len = self.entries.len();
            let full_import =
                import_trim_counts(initial_len, total_records, self.max_entries, max_entries);
            let suffix_import =
                import_trim_counts(initial_len, records.len(), self.max_entries, max_entries);
            let omitted_event_evictions = full_import.0.saturating_sub(suffix_import.0);
            let omitted_front_trims = full_import.1.saturating_sub(suffix_import.1);
            self.import_records(records, max_entries);
            self.event_base_offset = self
                .event_base_offset
                .saturating_add(omitted_event_evictions);
            self.front_trims = self.front_trims.saturating_add(omitted_front_trims);
            self.multiline_entries = ml_after;
            self.file_loaded_len = self.entries.len();
            return Ok(());
        }
        if let Some(limit) = effective_retained_limit(max_entries, self.max_entries) {
            // Capped explicit Joined: peek already done above, so stream the
            // suffix without a second transition check. The suffix bound is
            // the effective retained limit (call cap intersect stifle), while
            // `max_entries` stays the call cap for omit accounting and the
            // final trim.
            let (records, total, _, first_full_unmarked) = read_history_joined_suffix_capped(
                file,
                limit,
                options.nul_policy,
                options.timestamp_marker,
            )?;
            let leading_unmarked = first_full_unmarked && total <= limit;
            let initial_len = self.entries.len();
            let full_merge = first_full_unmarked && initial_len > 0 && total > 0;
            let suffix_merge = leading_unmarked && initial_len > 0 && !records.is_empty();
            let total_new = total.saturating_sub(usize::from(full_merge));
            let suffix_new = records.len().saturating_sub(usize::from(suffix_merge));
            let full_import =
                import_trim_counts(initial_len, total_new, self.max_entries, max_entries);
            let suffix_import =
                import_trim_counts(initial_len, suffix_new, self.max_entries, max_entries);
            let omitted_event_evictions = full_import.0.saturating_sub(suffix_import.0);
            let omitted_front_trims = full_import.1.saturating_sub(suffix_import.1);
            self.import_joined_records(records, leading_unmarked, max_entries);
            self.event_base_offset = self
                .event_base_offset
                .saturating_add(omitted_event_evictions);
            self.front_trims = self.front_trims.saturating_add(omitted_front_trims);
            self.multiline_entries = ml_after;
            self.file_loaded_len = self.entries.len();
            return Ok(());
        }
        // Uncapped explicit Joined loads stream grouping without retaining
        // physical blocks alongside the grouped entries.
        let (records, _, _, leading_unmarked) =
            read_history_joined_unbounded(file, options.nul_policy, options.timestamp_marker)?;
        self.import_joined_records(records, leading_unmarked, max_entries);
        self.multiline_entries = ml_after;
        self.file_loaded_len = self.entries.len();
        Ok(())
    }

    /// Load file range.
    ///
    /// Uses the post-transition grouping of [`Self::load_file`] (Joined when
    /// the post-transition counter is nonzero, otherwise PerLine; the
    /// file-leading peek applies regardless of `from`) and bound semantics of
    /// [`Self::read_file_range`], including the pinned GNU 8.3 patch-level-6
    /// edge selection by default. This imports selected entries into `self`;
    /// `max_entries` is applied after grouping.
    pub fn load_file_range(
        &mut self,
        path: impl AsRef<Path>,
        from: usize,
        to: Option<usize>,
        max_entries: Option<usize>,
    ) -> io::Result<()> {
        let file = fs::File::open(path)?;
        self.load_range_blocks_default(file, from, to, max_entries)
    }

    /// Load file range with a multiline policy.
    ///
    /// Bounds and edge cases follow [`Self::read_file_range`]. The selected
    /// lines are grouped with `multiline` (never flips; `write_timestamps`
    /// stays false), so a joined range can end with a partial block. This
    /// imports selected entries into `self`; `max_entries` is applied after
    /// grouping.
    pub fn load_file_range_with_multiline(
        &mut self,
        path: impl AsRef<Path>,
        from: usize,
        to: Option<usize>,
        max_entries: Option<usize>,
        multiline: HistoryMultiline,
    ) -> io::Result<()> {
        let marker = self.effective_read_marker();
        self.load_file_range_with_options(
            path,
            from,
            to,
            max_entries,
            HistoryReadOptions {
                multiline,
                timestamp_marker: marker,
                ..Default::default()
            },
        )
    }

    /// Load a range with explicit grouping, NUL and range policies, retaining at most
    /// `max_entries` entries after import. When
    /// [`HistoryReadOptions::write_timestamps`] is set and the first physical
    /// line of the file is a marker-plus-digits record for
    /// [`HistoryReadOptions::timestamp_marker`], the counter flips by one
    /// before grouping (peek at file line 1 regardless of `from`); grouping
    /// still follows the caller `multiline`, and the counter is assigned the
    /// post-transition value on success. Bounds and grouping follow
    /// [`Self::read_file_range_with_options`], including the GNU 8.3
    /// patch-level-6 edge default and the explicit `HistoryRangePolicy::Sushline`
    /// opt-out; the cap applies after grouping.
    pub fn load_file_range_with_options(
        &mut self,
        path: impl AsRef<Path>,
        from: usize,
        to: Option<usize>,
        max_entries: Option<usize>,
        options: HistoryReadOptions,
    ) -> io::Result<()> {
        let mut file = fs::File::open(path)?;
        let leading = peek_leading_timestamped(&mut file, options.timestamp_marker)?;
        file.seek(SeekFrom::Start(0))?;
        let ml_after = self.transitioned_counter(options.write_timestamps, leading);
        let gnu_edge = options.range_policy == HistoryRangePolicy::GnuReadline83
            && to.is_some_and(|to| to <= from);
        let count = if gnu_edge { 1 } else { range_count(from, to) };
        let limit = to
            .filter(|to| gnu_edge || *to >= from)
            .map(|_| from.saturating_add(count));
        if options.multiline != HistoryMultiline::Joined {
            if let Some(effective) = effective_retained_limit(max_entries, self.max_entries) {
                let (retained, total, _) = read_history_range_per_line_stream(
                    file,
                    from,
                    count,
                    limit,
                    Some(effective),
                    options.nul_policy,
                    options.timestamp_marker,
                    gnu_edge,
                )?;
                let initial_len = self.entries.len();
                let full_import =
                    import_trim_counts(initial_len, total, self.max_entries, max_entries);
                let suffix_import =
                    import_trim_counts(initial_len, retained.len(), self.max_entries, max_entries);
                let omitted_event_evictions = full_import.0.saturating_sub(suffix_import.0);
                let omitted_front_trims = full_import.1.saturating_sub(suffix_import.1);
                self.import_records(retained, max_entries);
                self.event_base_offset = self
                    .event_base_offset
                    .saturating_add(omitted_event_evictions);
                self.front_trims = self.front_trims.saturating_add(omitted_front_trims);
                self.multiline_entries = ml_after;
                self.file_loaded_len = self.entries.len();
                return Ok(());
            }
            let (records, _, _) = read_history_range_per_line_stream(
                file,
                from,
                count,
                limit,
                None,
                options.nul_policy,
                options.timestamp_marker,
                gnu_edge,
            )?;
            self.import_records(records, max_entries);
            self.multiline_entries = ml_after;
            self.file_loaded_len = self.entries.len();
            return Ok(());
        }
        if let Some(effective) = effective_retained_limit(max_entries, self.max_entries) {
            let (retained, total, _, first_unmarked) = read_history_range_joined_stream(
                file,
                from,
                count,
                limit,
                Some(effective),
                options.nul_policy,
                options.timestamp_marker,
                gnu_edge,
            )?;
            let leading_suffix = first_unmarked && total <= effective;
            let initial_len = self.entries.len();
            let full_merge = first_unmarked && initial_len > 0 && total > 0;
            let suffix_merge = leading_suffix && initial_len > 0 && !retained.is_empty();
            let total_new = total.saturating_sub(usize::from(full_merge));
            let suffix_new = retained.len().saturating_sub(usize::from(suffix_merge));
            let full_import =
                import_trim_counts(initial_len, total_new, self.max_entries, max_entries);
            let suffix_import =
                import_trim_counts(initial_len, suffix_new, self.max_entries, max_entries);
            let omitted_event_evictions = full_import.0.saturating_sub(suffix_import.0);
            let omitted_front_trims = full_import.1.saturating_sub(suffix_import.1);
            self.import_joined_records(retained, leading_suffix, max_entries);
            self.event_base_offset = self
                .event_base_offset
                .saturating_add(omitted_event_evictions);
            self.front_trims = self.front_trims.saturating_add(omitted_front_trims);
            self.multiline_entries = ml_after;
            self.file_loaded_len = self.entries.len();
            return Ok(());
        }
        let (records, _, _, leading_unmarked) = read_history_range_joined_stream(
            file,
            from,
            count,
            limit,
            None,
            options.nul_policy,
            options.timestamp_marker,
            gnu_edge,
        )?;
        self.import_joined_records(records, leading_unmarked, max_entries);
        self.multiline_entries = ml_after;
        self.file_loaded_len = self.entries.len();
        Ok(())
    }

    /// Write default file using the default [`HistoryWriteOptions`] (100 attempts).
    pub fn write_default_file(&self) -> io::Result<()> {
        self.write_default_file_with_options(HistoryWriteOptions::default())
    }

    /// Write the default file with explicit replacement policy.
    ///
    /// Replacement semantics default to [`Self::write_file`]; permission policy and
    /// collision exhaustion follow [`HistoryWriteOptions`].
    pub fn write_default_file_with_options(&self, options: HistoryWriteOptions) -> io::Result<()> {
        self.write_file_with_options(Self::default_file_path(), options)
    }

    /// Write file using the default [`HistoryWriteOptions`] (100 attempts).
    ///
    /// On Unix, with umask 022, full writes create missing destinations with
    /// mode `0o600` and replace existing mode-0644 destinations with mode `0o600`.
    /// On Unix, if `path` is a symlink (or a relative symlink chain) to an
    /// existing regular file, the write replaces that file while leaving the
    /// symlink(s) in place.
    pub fn write_file(&self, path: impl AsRef<Path>) -> io::Result<()> {
        self.write_file_with_options(path, HistoryWriteOptions::default())
    }

    /// Write a file with explicit replacement policy.
    ///
    /// Replacement semantics default to [`Self::write_file`]; permission policy and
    /// collision exhaustion follow [`HistoryWriteOptions`].
    pub fn write_file_with_options(
        &self,
        path: impl AsRef<Path>,
        options: HistoryWriteOptions,
    ) -> io::Result<()> {
        self.write_file_with_timestamps_and_options(path, false, options)
    }

    /// Write file with timestamps using the default [`HistoryWriteOptions`]
    /// (100 attempts).
    ///
    /// When enabled, writes stored timestamp bytes including any NUL suffix;
    /// unstamped entries stay bare. Stored stamps re-emit verbatim regardless
    /// of [`Self::comment_char`]; `false` strips all stamps. Entries gain
    /// their timestamps at [`Self::push`] creation time, never at write time.
    /// On Unix, with umask 022, full writes create missing destinations with
    /// mode `0o600` and replace existing mode-0644 destinations with mode `0o600`.
    /// On Unix, if `path` is a symlink (or a relative symlink chain) to an
    /// existing regular file, the write replaces that file while leaving the
    /// symlink(s) in place.
    pub fn write_file_with_timestamps(
        &self,
        path: impl AsRef<Path>,
        write_timestamps: bool,
    ) -> io::Result<()> {
        write_atomic(path.as_ref(), HistoryWriteOptions::default(), |file| {
            self.write_entries(file, write_timestamps)
        })
    }

    /// Write a file with timestamp selection and explicit replacement policy.
    ///
    /// Timestamp and replacement semantics follow
    /// [`Self::write_file_with_timestamps`], with permission policy and collision
    /// exhaustion controlled by [`HistoryWriteOptions`].
    pub fn write_file_with_timestamps_and_options(
        &self,
        path: impl AsRef<Path>,
        write_timestamps: bool,
        options: HistoryWriteOptions,
    ) -> io::Result<()> {
        write_atomic(path.as_ref(), options, |file| {
            self.write_entries(file, write_timestamps)
        })
    }

    /// Append to the default file, creating it if missing.
    pub fn append_default_file(&self, from: usize) -> io::Result<()> {
        self.append_default_file_with_options(from, HistoryAppendOptions::default())
    }

    /// Append to the default file with explicit missing-destination policy.
    pub fn append_default_file_with_options(
        &self,
        from: usize,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        self.append_file_with_options(Self::default_file_path(), from, options)
    }

    /// Append file, creating a missing destination even if no entries are selected.
    ///
    /// See [`Self::append_file_with_options`] for locking and creation policy.
    pub fn append_file(&self, path: impl AsRef<Path>, from: usize) -> io::Result<()> {
        self.append_file_with_options(path, from, HistoryAppendOptions::default())
    }

    /// Append a file with explicit missing-destination policy.
    ///
    /// Selection starts at the zero-based `from` entry. Existing files retain
    /// their mode; symlinks are followed. New files use mode `0o600` on Unix.
    /// On Unix and Windows, concurrent Sushline appends to the same opened
    /// file are serialized across threads and processes. This coordinates
    /// Sushline append calls, not unrelated writers. On Windows the file is
    /// opened for write (not append) so the lock handle carries data access,
    /// then positioned at the end under the held lock. Appends are not
    /// crash-atomic; by default they do not request file synchronization.
    /// When [`HistoryAppendOptions::sync_data`] is set,
    /// [`std::fs::File::sync_data`] is called after writes and before the
    /// lock is released (before close on targets without that lock); sync
    /// errors propagate, file metadata may remain unsynchronized, and the
    /// parent directory is not synced. This does not make a new path crash-
    /// durable. Write errors propagate; on Unix and Windows, close errors are
    /// reported after successful writes and any requested sync.
    /// See [`HistoryAppendOptions`] for the fixture-scoped GNU missing-path
    /// compatibility opt-out.
    pub fn append_file_with_options(
        &self,
        path: impl AsRef<Path>,
        from: usize,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        self.append_file_with_timestamps_and_options(path, from, false, options)
    }

    /// Append the last `nelements` entries, creating the file if missing.
    pub fn append_last_to_file(&self, path: impl AsRef<Path>, nelements: usize) -> io::Result<()> {
        self.append_last_to_file_with_options(path, nelements, HistoryAppendOptions::default())
    }

    /// Append the last `nelements` entries with explicit missing-destination policy.
    pub fn append_last_to_file_with_options(
        &self,
        path: impl AsRef<Path>,
        nelements: usize,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        let from = self.entries.len().saturating_sub(nelements);
        self.append_file_with_options(path, from, options)
    }

    /// Append file with timestamps, creating a missing destination even if no
    /// entries are selected.
    ///
    /// When enabled, writes stored timestamp bytes including any NUL suffix;
    /// unstamped entries stay bare. Stored stamps re-emit verbatim regardless
    /// of [`Self::comment_char`]; `false` strips all stamps.
    /// File semantics follow [`Self::append_file_with_options`].
    pub fn append_file_with_timestamps(
        &self,
        path: impl AsRef<Path>,
        from: usize,
        write_timestamps: bool,
    ) -> io::Result<()> {
        self.append_file_default_with_timestamps(path, from, write_timestamps)
    }

    /// Append with timestamp selection and explicit missing-destination policy.
    ///
    /// Timestamp semantics follow [`Self::append_file_with_timestamps`]; file
    /// semantics follow [`Self::append_file_with_options`].
    pub fn append_file_with_timestamps_and_options(
        &self,
        path: impl AsRef<Path>,
        from: usize,
        write_timestamps: bool,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        let path = path.as_ref();
        #[cfg(unix)]
        let existed = fs::metadata(path).is_ok();
        let mut append_opts = OpenOptions::new();
        append_opts.create(options.create_missing);
        #[cfg(unix)]
        append_opts.append(true);
        #[cfg(windows)]
        {
            // LockFileEx requires GENERIC_READ or GENERIC_WRITE; an
            // append-only handle (FILE_APPEND_DATA) fails with
            // ERROR_ACCESS_DENIED, and `write(true)` is a no-op when
            // `append(true)` is set. Open for write and seek under the lock.
            append_opts.write(true);
        }
        #[cfg(not(any(unix, windows)))]
        append_opts.append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            append_opts.mode(0o600);
        }
        let file = append_opts.open(path)?;
        #[cfg(unix)]
        if options.create_missing && !existed {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        }
        // Report close errors; file synchronization is only requested when
        // `options.sync_data` is set.
        #[cfg(any(unix, windows))]
        {
            let mut guard = AppendGuard::acquire(file)?;
            #[cfg(windows)]
            guard.file_mut().seek(io::SeekFrom::End(0))?;
            for entry in self.entries.iter().skip(from) {
                write_entry(guard.file_mut(), entry, write_timestamps)?;
            }
            if options.sync_data {
                sync_append_file_data(guard.file_mut())?;
            }
            guard.close()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let mut file = file;
            for entry in self.entries.iter().skip(from) {
                write_entry(&mut file, entry, write_timestamps)?;
            }
            if options.sync_data {
                sync_append_file_data(&file)?;
            }
            close_file(file)
        }
    }

    /// Append new entries to the default file, creating it if missing.
    pub fn append_new_to_default_file(&mut self) -> io::Result<()> {
        self.append_new_to_default_file_with_options(HistoryAppendOptions::default())
    }

    /// Append new entries to the default file with explicit missing-destination policy.
    pub fn append_new_to_default_file_with_options(
        &mut self,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        self.append_new_to_file_with_options(Self::default_file_path(), options)
    }

    /// Append new entries to the default file with timestamps, creating it if missing.
    pub fn append_new_to_default_file_with_timestamps(
        &mut self,
        write_timestamps: bool,
    ) -> io::Result<()> {
        self.append_new_to_file_with_timestamps(Self::default_file_path(), write_timestamps)
    }

    /// Append new entries to the default file with timestamp selection and
    /// explicit missing-destination policy.
    pub fn append_new_to_default_file_with_timestamps_and_options(
        &mut self,
        write_timestamps: bool,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        self.append_new_to_file_with_timestamps_and_options(
            Self::default_file_path(),
            write_timestamps,
            options,
        )
    }

    /// Append new entries to a file, creating it if missing.
    pub fn append_new_to_file(&mut self, path: impl AsRef<Path>) -> io::Result<()> {
        self.append_new_to_file_with_options(path, HistoryAppendOptions::default())
    }

    /// Append new entries with explicit missing-destination policy.
    ///
    /// The loaded-entry boundary advances only after a successful append,
    /// including close. File semantics follow [`Self::append_file_with_options`].
    pub fn append_new_to_file_with_options(
        &mut self,
        path: impl AsRef<Path>,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        self.append_new_to_file_with_timestamps_and_options(path, false, options)
    }

    /// Append new entries with timestamps, creating the file if missing.
    pub fn append_new_to_file_with_timestamps(
        &mut self,
        path: impl AsRef<Path>,
        write_timestamps: bool,
    ) -> io::Result<()> {
        self.append_file_default_with_timestamps(path, self.file_loaded_len, write_timestamps)?;
        self.file_loaded_len = self.entries.len();
        Ok(())
    }

    /// Append new entries with timestamp selection and explicit missing-destination
    /// policy. The loaded-entry boundary advances only after success, including close.
    ///
    /// Timestamp and file semantics follow
    /// [`Self::append_file_with_timestamps_and_options`].
    pub fn append_new_to_file_with_timestamps_and_options(
        &mut self,
        path: impl AsRef<Path>,
        write_timestamps: bool,
        options: HistoryAppendOptions,
    ) -> io::Result<()> {
        self.append_file_with_timestamps_and_options(
            path,
            self.file_loaded_len,
            write_timestamps,
            options,
        )?;
        self.file_loaded_len = self.entries.len();
        Ok(())
    }

    /// Truncate a file to a suffix selected by its physical LF bytes.
    ///
    /// For a nonzero limit, if the number of LF bytes is at most `max_len`,
    /// the exact bytes and existing file mode are preserved. Otherwise, a
    /// rewrite uses mode `0600` on Unix for history privacy. A zero limit
    /// empties every nonempty file, including one with no LF bytes; an already
    /// empty file is preserved. A nonzero limit keeps the bytes after the first
    /// (LF count - `max_len`) LF bytes, including any unterminated tail.
    /// Timestamp records and blank lines count as physical lines. The byte
    /// results match the tested GNU History 8.3 fixtures.
    ///
    /// Uses the default [`HistoryWriteOptions`] (100 attempts).
    pub fn truncate_file(path: impl AsRef<Path>, max_len: usize) -> io::Result<()> {
        Self::truncate_file_with_options(path, max_len, HistoryWriteOptions::default())
    }

    /// Truncate a file with explicit replacement policy.
    ///
    /// Suffix selection follows [`Self::truncate_file`]; permission policy and
    /// collision exhaustion follow [`HistoryWriteOptions`].
    pub fn truncate_file_with_options(
        path: impl AsRef<Path>,
        max_len: usize,
        options: HistoryWriteOptions,
    ) -> io::Result<()> {
        let path = path.as_ref();
        let dest = effective_write_path(path, options.maximum_symlink_hops.get())?;
        if dest_is_non_regular(&dest) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "history truncate requires a regular file",
            ));
        }
        let mut source = fs::File::open(&dest)?;
        let max_len = max_len as u64;
        if max_len == 0 {
            if source.metadata()?.len() == 0 {
                return Ok(());
            }
            return write_atomic(path, options, |_| Ok(()));
        }
        let Some(needed_lf) = max_len.checked_add(1) else {
            return Ok(());
        };
        let Some(start) = find_truncate_start(&mut source, needed_lf)? else {
            return Ok(());
        };
        source.seek(SeekFrom::Start(start))?;
        write_atomic(path, options, |file| {
            io::copy(&mut source, file).map(|_| ())
        })
    }

    fn write_entries(&self, file: &mut fs::File, write_timestamps: bool) -> io::Result<()> {
        for entry in &self.entries {
            write_entry(file, entry, write_timestamps)?;
        }
        Ok(())
    }

    fn append_file_default_with_timestamps(
        &self,
        path: impl AsRef<Path>,
        from: usize,
        write_timestamps: bool,
    ) -> io::Result<()> {
        let path = path.as_ref();
        #[cfg(unix)]
        let existed = fs::metadata(path).is_ok();
        let mut append_opts = OpenOptions::new();
        append_opts.create(true);
        #[cfg(unix)]
        append_opts.append(true);
        #[cfg(windows)]
        {
            append_opts.write(true);
        }
        #[cfg(not(any(unix, windows)))]
        append_opts.append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            append_opts.mode(0o600);
        }
        let file = append_opts.open(path)?;
        #[cfg(unix)]
        if !existed {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        }
        #[cfg(any(unix, windows))]
        {
            let mut guard = AppendGuard::acquire(file)?;
            #[cfg(windows)]
            guard.file_mut().seek(io::SeekFrom::End(0))?;
            for entry in self.entries.iter().skip(from) {
                write_entry(guard.file_mut(), entry, write_timestamps)?;
            }
            guard.close()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let mut file = file;
            for entry in self.entries.iter().skip(from) {
                write_entry(&mut file, entry, write_timestamps)?;
            }
            close_file(file)
        }
    }

    fn import_records(&mut self, records: Vec<HistoryFileRecord>, max_entries: Option<usize>) {
        let position = self.where_history();
        for (line, timestamp) in records {
            self.push_entry(line, timestamp, false);
        }
        self.enforce_max_len(max_entries);
        self.restore_offset(position);
    }

    /// Import Joined records, appending a leading unmarked continuation to the
    /// resident last entry instead of starting a new entry.
    ///
    /// `leading_unmarked` reports whether the first record came from an
    /// undelimited leading block (no preceding timestamp record). When the
    /// history already has entries, that segment continues the resident last
    /// entry with `\n` joins and keeps the resident timestamp; delimited
    /// segments still start new entries. Empty histories keep the existing
    /// single-entry behavior.
    fn import_joined_records(
        &mut self,
        records: Vec<HistoryFileRecord>,
        leading_unmarked: bool,
        max_entries: Option<usize>,
    ) {
        let position = self.where_history();
        let mut records = records.into_iter();
        if let Some((first_line, first_timestamp)) = records.next() {
            if leading_unmarked && !self.entries.is_empty() {
                let _ = first_timestamp;
                if let Some(last) = self.entries.last_mut() {
                    last.line_bytes.push(b'\n');
                    last.line_bytes.extend_from_slice(&first_line);
                }
                if let (Some(last), Some(mask)) =
                    (self.entries.last(), self.search_masks.last_mut())
                {
                    *mask = super::byte_bigram_mask(&last.line_bytes);
                }
                for (line, timestamp) in records {
                    self.push_entry(line, timestamp, false);
                }
            } else {
                self.push_entry(first_line, first_timestamp, false);
                for (line, timestamp) in records {
                    self.push_entry(line, timestamp, false);
                }
            }
        }
        self.enforce_max_len(max_entries);
        self.restore_offset(position);
    }

    fn import_per_line_file(
        &mut self,
        file: fs::File,
        nul_policy: HistoryNulPolicy,
        timestamp_marker: Option<u8>,
    ) -> io::Result<bool> {
        let position = self.where_history();
        let saw_timestamped =
            scan_per_line_records(file, nul_policy, timestamp_marker, |line, timestamp| {
                self.push_entry(line, timestamp, false);
            })?;
        fill_missing_history_timestamps(self, timestamp_marker);
        self.restore_offset(position);
        Ok(saw_timestamped)
    }

    /// Stream a capped Joined load, retaining only the last `limit` grouped entries.
    ///
    /// The retained suffix, totals, detection and merge flags match the
    /// full-parse Joined load below; only memory is bounded. `max_entries` is
    /// the caller's cap, reused for omit accounting and the final trim.
    /// Stream a capped Joined suffix without touching the multiline counter.
    ///
    /// Callers peek the file-leading marker first and assign the
    /// post-transition counter on success, so the streaming retention here
    /// stays untouched by the transition.
    fn load_joined_suffix_capped(
        &mut self,
        file: fs::File,
        limit: usize,
        nul_policy: HistoryNulPolicy,
        timestamp_marker: Option<u8>,
        max_entries: Option<usize>,
    ) -> io::Result<()> {
        let (records, total, _, first_full_unmarked) =
            read_history_joined_suffix_capped(file, limit, nul_policy, timestamp_marker)?;
        // Only the overall first entry can come from the undelimited leading
        // block, so a truncated suffix never starts with one.
        let leading_unmarked = first_full_unmarked && total <= limit;
        let initial_len = self.entries.len();
        let full_merge = first_full_unmarked && initial_len > 0 && total > 0;
        let suffix_merge = leading_unmarked && initial_len > 0 && !records.is_empty();
        let total_new = total.saturating_sub(usize::from(full_merge));
        let suffix_new = records.len().saturating_sub(usize::from(suffix_merge));
        let full_import = import_trim_counts(initial_len, total_new, self.max_entries, max_entries);
        let suffix_import =
            import_trim_counts(initial_len, suffix_new, self.max_entries, max_entries);
        let omitted_event_evictions = full_import.0.saturating_sub(suffix_import.0);
        let omitted_front_trims = full_import.1.saturating_sub(suffix_import.1);
        self.import_joined_records(records, leading_unmarked, max_entries);
        self.event_base_offset = self
            .event_base_offset
            .saturating_add(omitted_event_evictions);
        self.front_trims = self.front_trims.saturating_add(omitted_front_trims);
        self.file_loaded_len = self.entries.len();
        Ok(())
    }

    /// Capped default load without materializing the file.
    ///
    /// The post-transition counter selects the streaming reader: Joined when
    /// nonzero, otherwise PerLine. The file-leading peek runs before either
    /// reader, so the transition never breaks streaming retention; the
    /// counter is assigned the post-transition value on success.
    fn load_blocks_default_capped(
        &mut self,
        file: fs::File,
        limit: usize,
        max_entries: Option<usize>,
    ) -> io::Result<()> {
        let marker = self.effective_read_marker();
        let mut file = file;
        let leading = peek_leading_timestamped(&mut file, marker)?;
        file.seek(SeekFrom::Start(0))?;
        let ml_after = self.transitioned_counter(self.write_timestamps, leading);
        if ml_after != 0 {
            self.load_joined_suffix_capped(
                file,
                limit,
                HistoryNulPolicy::Preserve,
                marker,
                max_entries,
            )?;
            self.multiline_entries = ml_after;
            return Ok(());
        }
        let (records, total_records, _) =
            read_history_suffix(file, limit, HistoryNulPolicy::Preserve, marker)?;
        let initial_len = self.entries.len();
        let full_import =
            import_trim_counts(initial_len, total_records, self.max_entries, max_entries);
        let suffix_import =
            import_trim_counts(initial_len, records.len(), self.max_entries, max_entries);
        let omitted_event_evictions = full_import.0.saturating_sub(suffix_import.0);
        let omitted_front_trims = full_import.1.saturating_sub(suffix_import.1);
        self.import_records(records, max_entries);
        self.event_base_offset = self
            .event_base_offset
            .saturating_add(omitted_event_evictions);
        self.front_trims = self.front_trims.saturating_add(omitted_front_trims);
        self.multiline_entries = ml_after;
        self.file_loaded_len = self.entries.len();
        Ok(())
    }

    fn load_blocks_default(
        &mut self,
        file: fs::File,
        max_entries: Option<usize>,
    ) -> io::Result<()> {
        if let Some(limit) = effective_retained_limit(max_entries, self.max_entries) {
            return self.load_blocks_default_capped(file, limit, max_entries);
        }
        // Uncapped default loads stream without materializing physical blocks:
        // the post-transition counter selects the streaming reader up front.
        let marker = self.effective_read_marker();
        let mut file = file;
        let leading = peek_leading_timestamped(&mut file, marker)?;
        file.seek(SeekFrom::Start(0))?;
        let ml_after = self.transitioned_counter(self.write_timestamps, leading);
        if ml_after != 0 {
            let (records, _, _, first_full_unmarked) =
                read_history_joined_unbounded(file, HistoryNulPolicy::Preserve, marker)?;
            self.import_joined_records(records, first_full_unmarked, max_entries);
            self.multiline_entries = ml_after;
            self.file_loaded_len = self.entries.len();
            return Ok(());
        }
        let _ = self.import_per_line_file(file, HistoryNulPolicy::Preserve, marker)?;
        self.multiline_entries = ml_after;
        self.file_loaded_len = self.entries.len();
        Ok(())
    }

    fn load_range_blocks_default(
        &mut self,
        file: fs::File,
        from: usize,
        to: Option<usize>,
        max_entries: Option<usize>,
    ) -> io::Result<()> {
        let range_policy = HistoryRangePolicy::GnuReadline83;
        let gnu_edge =
            range_policy == HistoryRangePolicy::GnuReadline83 && to.is_some_and(|to| to <= from);
        let count = if gnu_edge { 1 } else { range_count(from, to) };
        let limit = to
            .filter(|to| gnu_edge || *to >= from)
            .map(|_| from.saturating_add(count));
        let marker = self.effective_read_marker();
        let mut file = file;
        // Range-from>0 still peeks at file line 1 for the transition.
        let leading = peek_leading_timestamped(&mut file, marker)?;
        file.seek(SeekFrom::Start(0))?;
        let ml_after = self.transitioned_counter(self.write_timestamps, leading);
        let multiline = if ml_after != 0 {
            HistoryMultiline::Joined
        } else {
            HistoryMultiline::PerLine
        };
        // Stream the selected entries through the same bounded
        // retention/accounting as full imports: only the effective-limit
        // suffix is held, the omitted prefix restored via omit accounting.
        if let Some(effective) = effective_retained_limit(max_entries, self.max_entries) {
            if multiline == HistoryMultiline::Joined {
                let (retained, total, _, first_unmarked) = read_history_range_joined_stream(
                    file,
                    from,
                    count,
                    limit,
                    Some(effective),
                    HistoryNulPolicy::Preserve,
                    marker,
                    gnu_edge,
                )?;
                // A truncated suffix never starts with the overall first
                // undelimited entry, so it never merges.
                let leading_suffix = first_unmarked && total <= effective;
                let initial_len = self.entries.len();
                let full_merge = first_unmarked && initial_len > 0 && total > 0;
                let suffix_merge = leading_suffix && initial_len > 0 && !retained.is_empty();
                let total_new = total.saturating_sub(usize::from(full_merge));
                let suffix_new = retained.len().saturating_sub(usize::from(suffix_merge));
                let full_import =
                    import_trim_counts(initial_len, total_new, self.max_entries, max_entries);
                let suffix_import =
                    import_trim_counts(initial_len, suffix_new, self.max_entries, max_entries);
                let omitted_event_evictions = full_import.0.saturating_sub(suffix_import.0);
                let omitted_front_trims = full_import.1.saturating_sub(suffix_import.1);
                self.import_joined_records(retained, leading_suffix, max_entries);
                self.event_base_offset = self
                    .event_base_offset
                    .saturating_add(omitted_event_evictions);
                self.front_trims = self.front_trims.saturating_add(omitted_front_trims);
                self.multiline_entries = ml_after;
                self.file_loaded_len = self.entries.len();
                return Ok(());
            }
            let (retained, total, _) = read_history_range_per_line_stream(
                file,
                from,
                count,
                limit,
                Some(effective),
                HistoryNulPolicy::Preserve,
                marker,
                gnu_edge,
            )?;
            let initial_len = self.entries.len();
            let full_import = import_trim_counts(initial_len, total, self.max_entries, max_entries);
            let suffix_import =
                import_trim_counts(initial_len, retained.len(), self.max_entries, max_entries);
            let omitted_event_evictions = full_import.0.saturating_sub(suffix_import.0);
            let omitted_front_trims = full_import.1.saturating_sub(suffix_import.1);
            self.import_records(retained, max_entries);
            self.event_base_offset = self
                .event_base_offset
                .saturating_add(omitted_event_evictions);
            self.front_trims = self.front_trims.saturating_add(omitted_front_trims);
            self.multiline_entries = ml_after;
            self.file_loaded_len = self.entries.len();
            return Ok(());
        }
        if multiline == HistoryMultiline::Joined {
            let (records, _, _, leading_unmarked) = read_history_range_joined_stream(
                file,
                from,
                count,
                limit,
                None,
                HistoryNulPolicy::Preserve,
                marker,
                gnu_edge,
            )?;
            self.import_joined_records(records, leading_unmarked, max_entries);
        } else {
            let (records, _, _) = read_history_range_per_line_stream(
                file,
                from,
                count,
                limit,
                None,
                HistoryNulPolicy::Preserve,
                marker,
                gnu_edge,
            )?;
            self.import_records(records, max_entries);
        }
        self.multiline_entries = ml_after;
        self.file_loaded_len = self.entries.len();
        Ok(())
    }
}

fn read_history_range_records(
    file: fs::File,
    from: usize,
    to: Option<usize>,
    options: HistoryReadOptions,
) -> io::Result<(Vec<HistoryFileRecord>, bool)> {
    let gnu_edge = options.range_policy == HistoryRangePolicy::GnuReadline83
        && to.is_some_and(|to| to <= from);
    let count = if gnu_edge { 1 } else { range_count(from, to) };
    let limit = to
        .filter(|to| gnu_edge || *to >= from)
        .map(|_| from.saturating_add(count));
    // Stream without materializing blocks; unbounded retention holds the
    // selected entries once for the fresh-read callers.
    if options.multiline == HistoryMultiline::Joined {
        let (records, _, saw, _) = read_history_range_joined_stream(
            file,
            from,
            count,
            limit,
            None,
            options.nul_policy,
            options.timestamp_marker,
            gnu_edge,
        )?;
        Ok((records, saw))
    } else {
        let (records, _, saw) = read_history_range_per_line_stream(
            file,
            from,
            count,
            limit,
            None,
            options.nul_policy,
            options.timestamp_marker,
            gnu_edge,
        )?;
        Ok((records, saw))
    }
}

fn range_count(from: usize, to: Option<usize>) -> usize {
    match to {
        None => usize::MAX,
        Some(to) if to < from => usize::MAX,
        Some(to) => to.saturating_sub(from).max(1),
    }
}

// With a nonzero limit, the `(max_len + 1)`th LF from the end is the cut
// point; backward scanning avoids reading the discarded prefix for short suffixes.
fn find_truncate_start(file: &mut fs::File, needed_lf: u64) -> io::Result<Option<u64>> {
    let mut end = file.metadata()?.len();
    let mut remaining = needed_lf;
    let mut buffer = vec![0; HISTORY_TRUNCATE_BUFFER_SIZE];
    while end > 0 {
        let start = end.saturating_sub(buffer.len() as u64);
        let len = (end - start) as usize;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buffer[..len])?;
        for offset in (0..len).rev() {
            if buffer[offset] == b'\n' {
                remaining -= 1;
                if remaining == 0 {
                    return Ok(Some(start + offset as u64 + 1));
                }
            }
        }
        end = start;
    }
    Ok(None)
}

fn write_atomic(
    path: &Path,
    options: HistoryWriteOptions,
    write_tmp: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let dest = effective_write_path(path, options.maximum_symlink_hops.get())?;
    #[cfg(unix)]
    let preserved_permissions = if options.preserve_symlink_target_mode {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() => match fs::metadata(&dest) {
                Ok(target) if target.is_file() => Some(target.permissions()),
                Ok(_) => None,
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(error),
            },
            Ok(_) => None,
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    if dest_is_non_regular(&dest) {
        return write_in_place(path, write_tmp);
    }
    let base = history_tmp_path(&dest);
    for _ in 0..options.temporary_file_attempts.get() {
        let nonce = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        let nonce = tests::TMP_NONCE.with(|next| {
            next.get()
                .inspect(|nonce| next.set(Some(nonce.wrapping_add(1))))
                .unwrap_or(nonce)
        });
        let tmp = unique_tmp_path(&base, nonce);
        let mut tmp_opts = OpenOptions::new();
        tmp_opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            tmp_opts.mode(0o600);
        }
        let file = match tmp_opts.open(&tmp) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        let result = (|| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
            }
            let mut file = file;
            write_tmp(&mut file)?;
            // Publish only after a successful close; no fsync is requested.
            close_file(file)?;
            #[cfg(unix)]
            if let Some(permissions) = preserved_permissions {
                fs::set_permissions(&tmp, permissions)?;
            }
            fs::rename(&tmp, &dest)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        return result;
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not create unique history tmp file",
    ))
}

fn dest_is_non_regular(dest: &Path) -> bool {
    fs::metadata(dest)
        .map(|metadata| !metadata.file_type().is_file())
        .unwrap_or(false)
}

fn write_in_place(
    path: &Path,
    write_tmp: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    write_tmp(&mut file)?;
    // Report close errors without requesting fsync or crash durability.
    close_file(file)
}

fn sync_append_file_data(file: &fs::File) -> io::Result<()> {
    #[cfg(test)]
    {
        tests::SYNC_DATA_CALLS.with(|calls| calls.set(calls.get() + 1));
        if tests::FAIL_SYNC_DATA.with(|fail| fail.replace(false)) {
            return Err(io::Error::other("injected sync_data error"));
        }
    }
    file.sync_data()
}

// Consume ownership before closing: a failed close must never be retried, even
// on EINTR, because the descriptor/handle may already have been released.
fn close_file(file: fs::File) -> io::Result<()> {
    close_file_os(file)?;
    #[cfg(test)]
    if tests::FAIL_CLOSE.with(|fail| fail.replace(false)) {
        return Err(io::Error::other("injected close error"));
    }
    Ok(())
}

#[cfg(unix)]
fn close_file_os(file: fs::File) -> io::Result<()> {
    use std::os::fd::IntoRawFd;

    // SAFETY: into_raw_fd transfers sole ownership; close is called exactly once.
    if unsafe { libc::close(file.into_raw_fd()) } == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn close_file_os(file: fs::File) -> io::Result<()> {
    use std::os::windows::io::IntoRawHandle;

    // SAFETY: into_raw_handle transfers sole ownership of this file handle;
    // CloseHandle is called exactly once and the handle is never reused here.
    if unsafe { windows_sys::Win32::Foundation::CloseHandle(file.into_raw_handle()) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(any(unix, windows)))]
fn close_file_os(file: fs::File) -> io::Result<()> {
    // No checked close binding on these targets: retain drop-only behavior.
    drop(file);
    Ok(())
}

fn effective_write_path(path: &Path, maximum_hops: usize) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    let mut hops = 0;
    loop {
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(current),
            Err(error) => return Err(error),
        };
        if !metadata.file_type().is_symlink() {
            return Ok(current);
        }
        if hops == maximum_hops {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "too many symbolic links in history path",
            ));
        }
        hops += 1;

        let target = fs::read_link(&current)?;
        current = if target.is_absolute() {
            target
        } else {
            current
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .join(target)
        };
    }
}

fn unique_tmp_path(base: &Path, nonce: u64) -> PathBuf {
    let mut name = base.as_os_str().to_owned();
    name.push(format!(".{}-{nonce}", std::process::id()));
    PathBuf::from(name)
}

fn is_timestamp_record(line: &[u8], marker: u8) -> bool {
    line.len() >= 2 && line[0] == marker && line[1].is_ascii_digit()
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

/// Assign a generated `<marker><current Unix seconds>` record to every entry
/// without an explicit timestamp when a marker was explicitly selected
/// (`Some(b'#')` or another nonzero marker). Implicit `None`/`Some(0)` keeps
/// `None`.
fn fill_missing_timestamps(records: &mut [HistoryFileRecord], timestamp_marker: Option<u8>) {
    fill_missing_timestamp_values(
        records.iter_mut().map(|(_, timestamp)| timestamp),
        timestamp_marker,
    );
}

fn fill_missing_history_timestamps(history: &mut History, timestamp_marker: Option<u8>) {
    fill_missing_timestamp_values(
        history.entries.iter_mut().map(|entry| &mut entry.timestamp),
        timestamp_marker,
    );
}

fn fill_missing_timestamp_values<'a>(
    timestamps: impl IntoIterator<Item = &'a mut Option<Vec<u8>>>,
    timestamp_marker: Option<u8>,
) {
    let Some(marker) = explicit_timestamp_marker(timestamp_marker) else {
        return;
    };
    let mut generated = None;
    for timestamp in timestamps {
        if timestamp.is_none() {
            let record = generated
                .get_or_insert_with(|| generated_timestamp_record(marker, current_unix_seconds()))
                .clone();
            *timestamp = Some(record);
        }
    }
}

fn write_entry(
    file: &mut fs::File,
    entry: &HistoryEntry,
    write_timestamps: bool,
) -> io::Result<()> {
    if write_timestamps && let Some(timestamp) = &entry.timestamp {
        file.write_all(timestamp)?;
        file.write_all(b"\n")?;
    }
    file.write_all(&entry.line_bytes)?;
    file.write_all(b"\n")
}

fn read_history_records(
    file: fs::File,
    options: HistoryReadOptions,
) -> io::Result<(Vec<HistoryFileRecord>, bool)> {
    if options.multiline == HistoryMultiline::PerLine {
        return read_history_per_line_records(file, options.nul_policy, options.timestamp_marker);
    }
    let (records, _, saw_timestamped, _) =
        read_history_joined_unbounded(file, options.nul_policy, options.timestamp_marker)?;
    Ok((records, saw_timestamped))
}

/// Shared PerLine scan without intermediate blocks: each timestamp record
/// attaches to the first following nonblank command, blanks are filtered, and
/// trailing or blank-only timestamps are dropped, matching
/// `read_history_blocks` plus `group_history_blocks` with no selection.
fn scan_per_line_records(
    file: fs::File,
    nul_policy: HistoryNulPolicy,
    timestamp_marker: Option<u8>,
    mut emit: impl FnMut(Vec<u8>, Option<Vec<u8>>),
) -> io::Result<bool> {
    let mut pending: Option<Vec<u8>> = None;
    scan_history_lines(file, nul_policy, timestamp_marker, |line| {
        match line {
            HistoryLine::Timestamp(timestamp) => {
                pending = Some(timestamp);
            }
            HistoryLine::Command(line) if !line.is_empty() => {
                emit(std::mem::take(line), pending.take());
            }
            HistoryLine::Command(_) => {}
        }
        true
    })
}

fn read_history_per_line_records(
    file: fs::File,
    nul_policy: HistoryNulPolicy,
    timestamp_marker: Option<u8>,
) -> io::Result<(Vec<HistoryFileRecord>, bool)> {
    let mut records = Vec::new();
    let saw_timestamped =
        scan_per_line_records(file, nul_policy, timestamp_marker, |line, timestamp| {
            records.push((line, timestamp));
        })?;
    fill_missing_timestamps(&mut records, timestamp_marker);
    Ok((records, saw_timestamped))
}

/// The physical lines a timestamp record opens, or the lines that precede
/// the first timestamp record.
#[cfg(test)]
struct HistoryBlock {
    /// The raw timestamp record bytes that opened the block; None for the lines
    /// before the first timestamp record.
    timestamp: Option<Vec<u8>>,
    /// A nonblank command before the retained range already carried the timestamp.
    carrier_skipped: bool,
    /// The retained physical lines of the block.
    lines: Vec<Vec<u8>>,
}

enum HistoryLine<'a> {
    Timestamp(Vec<u8>),
    Command(&'a mut Vec<u8>),
}

/// Scan completed physical lines, sharing format selection and decoding across
/// full, ranged and capped readers. Returning false stops at a finite range bound.
/// Returns whether any marker-plus-digits record was selected as a timestamp
/// under the effective marker selection, even with zero command entries.
fn scan_history_lines(
    file: fs::File,
    nul_policy: HistoryNulPolicy,
    timestamp_marker: Option<u8>,
    mut visit: impl FnMut(HistoryLine<'_>) -> bool,
) -> io::Result<bool> {
    // Match GNU read_history_range rejecting non-regular descriptors after
    // open (EINVAL): /dev/null and similar specials error instead of loading
    // as empty, while symlinks resolve to their target descriptor.
    if !file.metadata()?.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "history read requires a regular file",
        ));
    }
    let mut reader = io::BufReader::new(file);
    let mut line = Vec::new();
    let mut first_line = true;
    let mut saw_timestamped = false;
    let explicit_marker = timestamp_marker.is_some_and(|marker| marker != 0);
    let timestamp_marker = timestamp_marker
        .filter(|&marker| marker != 0)
        .unwrap_or(super::DEFAULT_TIMESTAMP_MARKER);
    loop {
        #[cfg(test)]
        tests::check_read_error()?;
        if reader.read_until(b'\n', &mut line)? == 0 || !line.ends_with(b"\n") {
            // GNU ingests a physical line only when the scan hits LF, so a
            // trailing EOF fragment without a terminator is ignored.
            break;
        }
        line.pop();
        if line.ends_with(b"\r") {
            line.pop();
        }
        if nul_policy == HistoryNulPolicy::TruncateAtNul
            && let Some(index) = line.iter().position(|&byte| byte == 0)
        {
            line.truncate(index);
        }
        // The implicit `#` marker (`None`/`Some(0)`) selects timestamped
        // format from the first physical line. The guarded p6 `!` and
        // explicit-`#` fixtures recognize an explicitly selected marker later
        // in a plain-first file as well. Invalid UTF-8 in timestamp metadata
        // must not turn a delimiter into command text.
        let keep_scanning = if (first_line || explicit_marker || saw_timestamped)
            && is_timestamp_record(&line, timestamp_marker)
        {
            saw_timestamped = true;
            visit(HistoryLine::Timestamp(line.clone()))
        } else {
            visit(HistoryLine::Command(&mut line))
        };
        first_line = false;
        if !keep_scanning {
            break;
        }
        line.clear();
    }
    Ok(saw_timestamped)
}

#[cfg(test)]
fn read_history_blocks(
    file: fs::File,
    command_start: usize,
    command_limit: Option<usize>,
    nul_policy: HistoryNulPolicy,
    timestamp_marker: Option<u8>,
    stop_at_start_timestamp: bool,
) -> io::Result<(Vec<HistoryBlock>, bool)> {
    let mut blocks: Vec<HistoryBlock> = Vec::new();
    let mut command_lines = 0usize;
    let saw_timestamped = scan_history_lines(file, nul_policy, timestamp_marker, |line| {
        let line = match line {
            HistoryLine::Timestamp(timestamp) => {
                // In the pinned GNU edge fixtures, a delimiter at FROM ends
                // selection before its command; an interior position can
                // still select one line (including a blank).
                if stop_at_start_timestamp && command_lines == command_start {
                    return false;
                }
                if command_start > 0 && command_lines <= command_start {
                    blocks.clear();
                }
                blocks.push(HistoryBlock {
                    timestamp: Some(timestamp),
                    carrier_skipped: false,
                    lines: Vec::new(),
                });
                return true;
            }
            HistoryLine::Command(line) => line,
        };
        if blocks.is_empty() {
            // The lines before the first timestamp record carry no
            // timestamp of their own.
            blocks.push(HistoryBlock {
                timestamp: None,
                carrier_skipped: false,
                lines: Vec::new(),
            });
        }
        let block = blocks.last_mut().expect("a block was just pushed");
        if command_lines < command_start {
            // Keep the block timestamp distinct from carrier eligibility:
            // Joined grouping still follows timestamped rules after a cut.
            block.carrier_skipped |= !line.is_empty();
        } else {
            block.lines.push(std::mem::take(line));
        }
        // Only command lines (including blanks) advance the finite bound.
        command_lines += 1;
        command_limit != Some(command_lines)
    })?;
    Ok((blocks, saw_timestamped))
}

/// Retain entries rather than physical lines: blanks do not consume a slot or
/// timestamp carrier eligibility. Allocate only as commands arrive, even when
/// the caller supplies a very large limit. Mutation still happens via import.
fn read_history_suffix(
    file: fs::File,
    limit: usize,
    nul_policy: HistoryNulPolicy,
    timestamp_marker: Option<u8>,
) -> io::Result<(Vec<HistoryFileRecord>, usize, bool)> {
    let mut suffix = VecDeque::new();
    let mut total_records = 0usize;
    let mut pending_timestamp = None;
    let saw_timestamped = scan_history_lines(file, nul_policy, timestamp_marker, |line| {
        match line {
            HistoryLine::Timestamp(timestamp) => {
                pending_timestamp = Some(if limit == 0 { Vec::new() } else { timestamp });
            }
            HistoryLine::Command(line) if !line.is_empty() => {
                total_records = total_records.saturating_add(1);
                retain_history_suffix(&mut suffix, line, pending_timestamp.take(), limit);
            }
            HistoryLine::Command(_) => {}
        }
        true
    })?;
    let mut records: Vec<HistoryFileRecord> = suffix.into_iter().collect();
    fill_missing_timestamps(&mut records, timestamp_marker);
    Ok((records, total_records, saw_timestamped))
}

/// Keep only the capped suffix and one incrementally joined block. A plain
/// block may start with an empty line; timestamped blocks need a carrier first.
// A buffer fits when it holds at most four times the record it would carry,
// with a 1 KiB floor so tiny records still recycle their small scan
// allocations without churn. A 1 MiB record keeps its ~2 MiB scan buffer
// (the reader's growth), but a 1-byte tail never pins megabytes.
fn buffer_fits(capacity: usize, len: usize) -> bool {
    capacity <= len.saturating_mul(4).max(1024)
}

// Recycle buffers only while they fit the incoming record; otherwise shrink
// the stored entry and drop the oversized scratch so a shrunken tail cannot
// retain megabytes in either place.
fn retain_history_suffix(
    suffix: &mut VecDeque<HistoryFileRecord>,
    line: &mut Vec<u8>,
    timestamp: Option<Vec<u8>>,
    limit: usize,
) {
    if limit == 0 {
        return;
    }
    let new_len = line.len();
    let mut entry = std::mem::take(line);
    if !buffer_fits(entry.capacity(), new_len) {
        entry.shrink_to_fit();
    }
    if suffix.len() == limit
        && let Some((evicted, _)) = suffix.pop_front()
        && buffer_fits(evicted.capacity(), new_len)
    {
        *line = evicted;
        line.clear();
    }
    // Otherwise the evicted buffer (if any) drops; `line` stays empty and the
    // next scan allocates a small buffer.
    suffix.push_back((entry, timestamp));
}

/// Map an optional marker to its effective byte: `None`/`Some(0)` keep the
/// implicit `#`, any other byte selects that explicit marker.
fn effective_marker_byte(marker: Option<u8>) -> u8 {
    match marker {
        Some(byte) if byte != 0 => byte,
        _ => super::DEFAULT_TIMESTAMP_MARKER,
    }
}

/// Whether the first completed physical line is a marker-plus-digits record.
///
/// The peek is always at file line 1 regardless of range or cap, mirroring
/// the decoding of [`scan_history_lines`] with
/// [`HistoryNulPolicy::Preserve`]: a trailing fragment without LF is ignored
/// and a trailing CR is stripped. The caller rewinds before the grouped scan.
/// An implicit marker (`None`/`Some(0)`) counts a leading `#` line (even when
/// the stored comment character is `0`); an explicit marker counts only its
/// own leading line, so a leading `#` line does not count for `Some(b'!')`
/// (pinned s8b) while a leading `!` line counts only for `Some(b'!')`.
fn peek_leading_timestamped(file: &mut fs::File, marker: Option<u8>) -> io::Result<bool> {
    if !file.metadata()?.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "history read requires a regular file",
        ));
    }
    let mut reader = io::BufReader::new(&mut *file);
    let mut line = Vec::new();
    if reader.read_until(b'\n', &mut line)? == 0 || !line.ends_with(b"\n") {
        return Ok(false);
    }
    line.pop();
    if line.ends_with(b"\r") {
        line.pop();
    }
    Ok(is_timestamp_record(&line, effective_marker_byte(marker)))
}

/// Stream a capped Joined load, retaining only the last `limit` grouped entries.
///
/// Each timestamp record opens a new entry; the physical lines that follow make
/// one entry with leading blanks dropped and interior blanks (including
/// trailing ones) preserved, while lines before the first record join into a
/// single undelimited leading entry. This mirrors
/// [`group_history_blocks_tagged`] with no selection, including the rule that
/// a timestamped block without a command line carries no entry. Only the
/// retained suffix plus one in-progress entry is held; completed entries
/// recycle their buffers through [`retain_history_suffix`].
///
/// Returns the retained records, the total grouped entry count for omit
/// accounting, whether any marker-plus-digits record was selected, and whether
/// the first grouped entry overall came from the undelimited leading block
/// (for continuation-merge accounting). A zero `limit` still scans to EOF for
/// totals and detection without retaining payloads.
fn read_history_joined_suffix_capped(
    file: fs::File,
    limit: usize,
    nul_policy: HistoryNulPolicy,
    timestamp_marker: Option<u8>,
) -> io::Result<(Vec<HistoryFileRecord>, usize, bool, bool)> {
    let mut suffix: VecDeque<HistoryFileRecord> = VecDeque::new();
    let mut total_records = 0usize;
    let mut first_full_unmarked = false;
    let mut joined: Vec<u8> = Vec::new();
    let mut pending: Option<Vec<u8>> = None;
    // Byte length alone cannot distinguish one plain blank line from no lines.
    let mut started = false;
    let saw_timestamped = scan_history_lines(file, nul_policy, timestamp_marker, |line| {
        match line {
            HistoryLine::Timestamp(next) => {
                if started {
                    total_records = total_records.saturating_add(1);
                    if total_records == 1 {
                        first_full_unmarked = pending.is_none();
                    }
                    retain_history_suffix(&mut suffix, &mut joined, pending.take(), limit);
                    started = false;
                }
                // With nothing retained the record bytes are dropped as well.
                pending = Some(if limit == 0 { Vec::new() } else { next });
            }
            HistoryLine::Command(line) => {
                // Leading blanks of a timestamped block carry no entry; plain
                // leading blanks still start the undelimited entry.
                if !started && pending.is_some() && line.is_empty() {
                    return true;
                }
                if limit > 0 {
                    if started {
                        joined.push(b'\n');
                    }
                    joined.extend_from_slice(line);
                }
                started = true;
            }
        }
        true
    })?;
    if started {
        total_records = total_records.saturating_add(1);
        if total_records == 1 {
            first_full_unmarked = pending.is_none();
        }
        retain_history_suffix(&mut suffix, &mut joined, pending.take(), limit);
    }
    let mut records: Vec<HistoryFileRecord> = suffix.into_iter().collect();
    fill_missing_timestamps(&mut records, timestamp_marker);
    Ok((records, total_records, saw_timestamped, first_full_unmarked))
}

/// Collect a full Joined load without materializing physical blocks.
///
/// This streams the same grouping as [`read_history_joined_suffix_capped`]
/// with unbounded retention: each completed joined entry is moved into the
/// returned records while only one in-progress `joined` buffer is held.
/// Physical lines are never retained alongside the grouped entries; the
/// grouped entries themselves are inherently retained.
fn read_history_joined_unbounded(
    file: fs::File,
    nul_policy: HistoryNulPolicy,
    timestamp_marker: Option<u8>,
) -> io::Result<(Vec<HistoryFileRecord>, usize, bool, bool)> {
    let mut records: Vec<HistoryFileRecord> = Vec::new();
    let mut total_records = 0usize;
    let mut first_full_unmarked = false;
    let mut joined: Vec<u8> = Vec::new();
    let mut pending: Option<Vec<u8>> = None;
    let mut started = false;
    let saw_timestamped = scan_history_lines(file, nul_policy, timestamp_marker, |line| {
        match line {
            HistoryLine::Timestamp(next) => {
                if started {
                    total_records = total_records.saturating_add(1);
                    if total_records == 1 {
                        first_full_unmarked = pending.is_none();
                    }
                    records.push((std::mem::take(&mut joined), pending.take()));
                    started = false;
                }
                pending = Some(next);
            }
            HistoryLine::Command(line) => {
                // Leading blanks of a timestamped block carry no entry; plain
                // leading blanks still start the undelimited entry.
                if !started && pending.is_some() && line.is_empty() {
                    return true;
                }
                if started {
                    joined.push(b'\n');
                }
                joined.extend_from_slice(line);
                started = true;
            }
        }
        true
    })?;
    if started {
        total_records = total_records.saturating_add(1);
        if total_records == 1 {
            first_full_unmarked = pending.is_none();
        }
        records.push((std::mem::take(&mut joined), pending.take()));
    }
    fill_missing_timestamps(&mut records, timestamp_marker);
    Ok((records, total_records, saw_timestamped, first_full_unmarked))
}

/// Stream a PerLine range without materializing physical blocks.
///
/// `from`/`count`/`range_end` carry the same range selection as
/// `read_history_blocks` (`range_end` is `from + count` when the range is
/// bounded, `None` for an explicit suffix); `stop_at_start` is the GNU edge
/// stop. `retain` is the effective retained limit (`Some` for capped suffix
/// retention, `None` for unbounded). Only the retained suffix plus one scan
/// line is held; `total` counts all selected entries for omit accounting.
#[allow(clippy::too_many_arguments)]
fn read_history_range_per_line_stream(
    file: fs::File,
    from: usize,
    _count: usize,
    range_end: Option<usize>,
    retain: Option<usize>,
    nul_policy: HistoryNulPolicy,
    timestamp_marker: Option<u8>,
    stop_at_start: bool,
) -> io::Result<(Vec<HistoryFileRecord>, usize, bool)> {
    let mut suffix: VecDeque<HistoryFileRecord> = VecDeque::new();
    let mut unbounded: Vec<HistoryFileRecord> = Vec::new();
    let mut total = 0usize;
    let mut commands = 0usize;
    let mut current_timestamp: Option<Vec<u8>> = None;
    let mut carrier_skipped = false;
    let mut carrier_done = false;
    let saw_timestamped =
        scan_history_lines(file, nul_policy, timestamp_marker, |line| match line {
            HistoryLine::Timestamp(timestamp) => {
                if stop_at_start && commands == from {
                    return false;
                }
                current_timestamp = Some(timestamp);
                carrier_skipped = false;
                carrier_done = false;
                true
            }
            HistoryLine::Command(line) => {
                if commands < from {
                    if current_timestamp.is_some() && !line.is_empty() {
                        carrier_skipped = true;
                    }
                    commands = commands.saturating_add(1);
                    return true;
                }
                if range_end.is_some_and(|end| commands >= end) {
                    return false;
                }
                if line.is_empty() {
                    commands = commands.saturating_add(1);
                    if range_end.is_some_and(|end| commands >= end) {
                        return false;
                    }
                    return true;
                }
                let attached = if current_timestamp.is_some() && !carrier_skipped && !carrier_done {
                    current_timestamp.clone()
                } else {
                    None
                };
                if current_timestamp.is_some() && !carrier_skipped && !carrier_done {
                    carrier_done = true;
                }
                if let Some(limit) = retain {
                    if limit == 0 {
                        total = total.saturating_add(1);
                    } else {
                        total = total.saturating_add(1);
                        retain_history_suffix(&mut suffix, line, attached, limit);
                    }
                } else {
                    total = total.saturating_add(1);
                    unbounded.push((std::mem::take(line), attached));
                }
                commands = commands.saturating_add(1);
                if range_end.is_some_and(|end| commands >= end) {
                    return false;
                }
                true
            }
        })?;
    let mut records: Vec<HistoryFileRecord> = if retain.is_some() {
        suffix.into_iter().collect()
    } else {
        unbounded
    };
    fill_missing_timestamps(&mut records, timestamp_marker);
    Ok((records, total, saw_timestamped))
}

/// Flush one Joined range block into the retained suffix or unbounded output.
///
/// `cur_timestamp.is_none()` identifies the leading undelimited block (its
/// flag is true); timestamped blocks carry flag false. `range_count` (1 for
/// the GNU single-position edge) enables the blank-only empty entry; trailing
/// blanks in timestamped blocks are dropped by discarding the pending count.
#[allow(clippy::too_many_arguments)]
fn flush_range_joined_block(
    cur_timestamp: &Option<Vec<u8>>,
    cur_skipped: bool,
    cur_joined: &mut Vec<u8>,
    cur_started: bool,
    cur_in_range: usize,
    range_count: usize,
    retain: Option<usize>,
    total: &mut usize,
    first_unmarked: &mut bool,
    suffix: &mut VecDeque<HistoryFileRecord>,
    unbounded: &mut Vec<HistoryFileRecord>,
) {
    let is_first = *total == 0;
    if cur_timestamp.is_none() {
        if !cur_started {
            return;
        }
        *total = total.saturating_add(1);
        if is_first {
            *first_unmarked = true;
        }
        if let Some(limit) = retain {
            if limit == 0 {
                cur_joined.clear();
            } else {
                retain_history_suffix(suffix, cur_joined, None, limit);
            }
        } else {
            unbounded.push((std::mem::take(cur_joined), None));
        }
        return;
    }
    if cur_started {
        *total = total.saturating_add(1);
        if let Some(limit) = retain {
            if limit == 0 {
                cur_joined.clear();
            } else {
                let timestamp = if !cur_skipped {
                    cur_timestamp.clone()
                } else {
                    None
                };
                retain_history_suffix(suffix, cur_joined, timestamp, limit);
            }
        } else {
            let timestamp = if !cur_skipped {
                cur_timestamp.clone()
            } else {
                None
            };
            unbounded.push((std::mem::take(cur_joined), timestamp));
        }
        return;
    }
    if range_count == 1 && cur_in_range == 1 {
        *total = total.saturating_add(1);
        if let Some(limit) = retain {
            if limit == 0 {
                cur_joined.clear();
            } else {
                retain_history_suffix(suffix, cur_joined, None, limit);
            }
        } else {
            unbounded.push((Vec::new(), None));
        }
    }
}

/// Stream a Joined range without materializing physical blocks.
///
/// The selection and retention parameters mirror
/// `read_history_range_per_line_stream`, with `first_unmarked` reporting
/// whether the first grouped entry overall came from the undelimited leading
/// block (for continuation-merge accounting). Only the retained suffix plus
/// one in-progress joined block is held.
#[allow(clippy::too_many_arguments)]
fn read_history_range_joined_stream(
    file: fs::File,
    from: usize,
    count: usize,
    range_end: Option<usize>,
    retain: Option<usize>,
    nul_policy: HistoryNulPolicy,
    timestamp_marker: Option<u8>,
    stop_at_start: bool,
) -> io::Result<(Vec<HistoryFileRecord>, usize, bool, bool)> {
    let mut suffix: VecDeque<HistoryFileRecord> = VecDeque::new();
    let mut unbounded: Vec<HistoryFileRecord> = Vec::new();
    let mut total = 0usize;
    let mut first_unmarked = false;
    let mut commands = 0usize;
    let mut cur_timestamp: Option<Vec<u8>> = None;
    let mut cur_skipped = false;
    let mut cur_joined: Vec<u8> = Vec::new();
    let mut cur_started = false;
    let mut cur_pending = 0usize;
    let mut cur_in_range = 0usize;
    let saw_timestamped =
        scan_history_lines(file, nul_policy, timestamp_marker, |line| match line {
            HistoryLine::Timestamp(timestamp) => {
                flush_range_joined_block(
                    &cur_timestamp,
                    cur_skipped,
                    &mut cur_joined,
                    cur_started,
                    cur_in_range,
                    count,
                    retain,
                    &mut total,
                    &mut first_unmarked,
                    &mut suffix,
                    &mut unbounded,
                );
                cur_joined.clear();
                cur_started = false;
                cur_pending = 0;
                cur_in_range = 0;
                if stop_at_start && commands == from {
                    cur_timestamp = None;
                    cur_skipped = false;
                    return false;
                }
                cur_timestamp = Some(timestamp);
                cur_skipped = false;
                true
            }
            HistoryLine::Command(line) => {
                if commands < from {
                    if cur_timestamp.is_some() && !line.is_empty() {
                        cur_skipped = true;
                    }
                    commands = commands.saturating_add(1);
                    return true;
                }
                if range_end.is_some_and(|end| commands >= end) {
                    return false;
                }
                cur_in_range = cur_in_range.saturating_add(1);
                if cur_timestamp.is_none() {
                    if retain == Some(0) {
                        cur_started = true;
                    } else if !cur_started {
                        cur_joined = std::mem::take(line);
                        cur_started = true;
                    } else {
                        cur_joined.push(b'\n');
                        cur_joined.extend_from_slice(line);
                    }
                } else if line.is_empty() {
                    if cur_started && retain != Some(0) {
                        cur_pending = cur_pending.saturating_add(1);
                    }
                } else if retain == Some(0) {
                    cur_started = true;
                } else if !cur_started {
                    cur_joined = std::mem::take(line);
                    cur_started = true;
                } else {
                    cur_joined.resize(cur_joined.len().saturating_add(cur_pending), b'\n');
                    cur_pending = 0;
                    cur_joined.push(b'\n');
                    cur_joined.extend_from_slice(line);
                }
                commands = commands.saturating_add(1);
                if range_end.is_some_and(|end| commands >= end) {
                    return false;
                }
                true
            }
        })?;
    flush_range_joined_block(
        &cur_timestamp,
        cur_skipped,
        &mut cur_joined,
        cur_started,
        cur_in_range,
        count,
        retain,
        &mut total,
        &mut first_unmarked,
        &mut suffix,
        &mut unbounded,
    );
    let mut records: Vec<HistoryFileRecord> = if retain.is_some() {
        suffix.into_iter().collect()
    } else {
        unbounded
    };
    fill_missing_timestamps(&mut records, timestamp_marker);
    Ok((records, total, saw_timestamped, first_unmarked))
}

/// Group the blocks' physical lines into entries.
///
/// The selection bounds the grouping to a run of physical command lines,
/// including blank lines; timestamp records are not part of the indexed
/// command lines. Without selection, every block is grouped.
#[cfg(test)]
fn group_history_blocks_tagged(
    blocks: &[HistoryBlock],
    multiline: HistoryMultiline,
    selection: Option<(usize, usize)>,
) -> Vec<(HistoryFileRecord, bool)> {
    let mut records = Vec::new();
    let mut range_index = 0usize;
    for block in blocks {
        // A plain file has one undelimited block; retain every selected line.
        if multiline == HistoryMultiline::Joined && block.timestamp.is_none() {
            let (start, end) = match selection {
                None => (0, block.lines.len()),
                Some((from, count)) => (
                    from.saturating_sub(range_index).min(block.lines.len()),
                    from.saturating_add(count)
                        .saturating_sub(range_index)
                        .min(block.lines.len()),
                ),
            };
            range_index += block.lines.len();
            if start < end {
                records.push(((block.lines[start..end].join(&b'\n'), None), true));
            }
            continue;
        }
        // Nonblank command lines normally carry entries; blanks still
        // advance range bounds and may form a blank-only joined range.
        let command_lines: Vec<usize> = block
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| !line.is_empty())
            .map(|(index, _)| index)
            .collect();
        let block_start = range_index;
        range_index += block.lines.len();

        let selected: Vec<usize> = match selection {
            None => command_lines.clone(),
            Some((from, count)) => {
                let end = from.saturating_add(count);
                command_lines
                    .iter()
                    .filter_map(|line| {
                        let index = block_start + *line;
                        (index >= from && index < end).then_some(*line)
                    })
                    .collect()
            }
        };
        if selected.is_empty() {
            if multiline == HistoryMultiline::Joined
                && block.timestamp.is_some()
                && let Some((from, 1)) = selection
                && from >= block_start
                && from < range_index
                && block.lines[from - block_start].is_empty()
            {
                records.push(((Vec::new(), None), false));
            }
            continue;
        }
        // The timestamp record applies to the first command line of its
        // block; a range that starts inside the block selects no timestamp.
        let carrier = if block.carrier_skipped {
            None
        } else {
            command_lines.first().copied()
        };
        let (start, end) = match selection {
            // The whole block, so that a joined entry keeps the blank lines
            // that follow its last command line.
            None => (0, block.lines.len().saturating_sub(1)),
            Some(_) => (
                selected[0],
                *selected.last().expect("the selection is not empty"),
            ),
        };

        if multiline == HistoryMultiline::Joined && block.timestamp.is_some() {
            // The physical lines that follow the timestamp record make one
            // entry; leading blank lines are dropped and interior blanks are
            // preserved.
            let Some(first) = block.lines[start..=end]
                .iter()
                .position(|line| !line.is_empty())
            else {
                continue;
            };
            let joined = block.lines[start + first..=end].join(&b'\n');
            let timestamp = match carrier {
                Some(carrier) if carrier >= start && carrier <= end => block.timestamp.clone(),
                _ => None,
            };
            records.push(((joined, timestamp), false));
        } else {
            // One entry per physical command line.
            let undelimited = block.timestamp.is_none();
            for line in selected {
                let timestamp = match carrier {
                    Some(carrier) if carrier == line => block.timestamp.clone(),
                    _ => None,
                };
                records.push(((block.lines[line].clone(), timestamp), undelimited));
            }
        }
    }
    records
}

/// Group the blocks' physical lines into entries, dropping the undelimited
/// leading-block flag used for Joined continuation imports.
#[cfg(test)]
fn group_history_blocks(
    blocks: &[HistoryBlock],
    multiline: HistoryMultiline,
    selection: Option<(usize, usize)>,
) -> Vec<HistoryFileRecord> {
    group_history_blocks_tagged(blocks, multiline, selection)
        .into_iter()
        .map(|(record, _)| record)
        .collect()
}

fn history_tmp_path(path: &Path) -> std::path::PathBuf {
    path.with_extension(format!(
        "{}tmp",
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| format!("{ext}."))
            .unwrap_or_default()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expansion::{HistoryChars, HistoryExpansionPolicy, expand_history};
    use std::cell::Cell;

    // Thread-local, one-shot failure after the actual close: parallel tests
    // cannot interfere and injected failures never leak an open file handle.
    thread_local! {
        pub(super) static FAIL_CLOSE: Cell<bool> = const { Cell::new(false) };
        pub(super) static FAIL_SYNC_DATA: Cell<bool> = const { Cell::new(false) };
        pub(super) static SYNC_DATA_CALLS: Cell<usize> = const { Cell::new(0) };
        pub(super) static TMP_NONCE: Cell<Option<u64>> = const { Cell::new(None) };
        static FAIL_READ_AFTER_LINES: Cell<Option<usize>> = const { Cell::new(None) };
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
            HistoryHomeUnsetPolicy::NoFile,
            HistoryReadOptions::default(),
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
            HistoryHomeUnsetPolicy::NoFile,
            options,
        )
        .unwrap();
        let mut loaded = History::new();
        load_default_file_from_environment(
            &mut loaded,
            |name| (name == "HOME").then(|| home.clone()),
            false,
            HistoryHomeUnsetPolicy::NoFile,
            None,
            options,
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
            HistoryHomeUnsetPolicy::NoFile,
            options,
        )
        .unwrap();
        assert!(read.is_empty());

        let mut loaded = History::new();
        loaded.push("existing");
        load_default_file_from_environment(
            &mut loaded,
            |_| None,
            false,
            HistoryHomeUnsetPolicy::NoFile,
            None,
            options,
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
    fn capped_suffix_recycles_evicted_buffer() {
        let mut suffix = VecDeque::new();
        let mut line = b"long first command".to_vec();
        let first_buffer = line.as_ptr();
        let first_capacity = line.capacity();
        retain_history_suffix(&mut suffix, &mut line, Some(b"#1".to_vec()), 1);
        assert!(line.is_empty());
        assert_eq!(
            suffix[0],
            (b"long first command".to_vec(), Some(b"#1".to_vec()))
        );

        line.extend_from_slice(b"x");
        let second_buffer = line.as_ptr();
        retain_history_suffix(&mut suffix, &mut line, Some(b"#2".to_vec()), 1);
        assert_eq!(suffix.len(), 1);
        assert_eq!(suffix[0], (b"x".to_vec(), Some(b"#2".to_vec())));
        assert_eq!(suffix[0].0.as_ptr(), second_buffer);
        assert!(line.is_empty());
        assert_eq!(line.as_ptr(), first_buffer);
        assert_eq!(line.capacity(), first_capacity);

        line.extend_from_slice(b"last");
        retain_history_suffix(&mut suffix, &mut line, None, 1);
        assert_eq!(suffix[0], (b"last".to_vec(), None));
        assert_eq!(suffix[0].0.as_ptr(), first_buffer);
        assert!(line.is_empty());
        assert_eq!(line.as_ptr(), second_buffer);

        let mut empty = VecDeque::new();
        line.extend_from_slice(b"discarded");
        retain_history_suffix(&mut empty, &mut line, Some(b"#3".to_vec()), 0);
        assert!(empty.is_empty());
    }

    #[test]
    fn capped_suffix_drops_oversized_buffers() {
        // Large-to-small through the shared policy: three 1 MiB records then
        // six 1-byte records at cap 3. Disproportionate capacity must be
        // neither stored in the tiny retained entries nor kept as the scratch
        // Vec, while ordinary same-sized buffers still recycle (see the test
        // above).
        let mut suffix = VecDeque::new();
        let mut line = Vec::new();
        for index in 0..3usize {
            line = vec![b'A' + index as u8; 1024 * 1024];
            retain_history_suffix(
                &mut suffix,
                &mut line,
                Some(format!("#{}", 1000 + index).into_bytes()),
                3,
            );
            assert!(line.is_empty());
        }
        assert_eq!(suffix.len(), 3);
        for (index, command) in b"xyzabc".iter().enumerate() {
            line.extend_from_slice(&[*command]);
            retain_history_suffix(
                &mut suffix,
                &mut line,
                Some(format!("#{}", 2000 + index).into_bytes()),
                3,
            );
            assert!(line.is_empty());
        }
        assert_eq!(suffix.len(), 3);
        let expected: [(&[u8], &[u8]); 3] = [(b"a", b"#2003"), (b"b", b"#2004"), (b"c", b"#2005")];
        for ((bytes, timestamp), (expected_bytes, expected_timestamp)) in
            suffix.iter().zip(expected.iter())
        {
            assert_eq!(bytes.as_slice(), *expected_bytes);
            assert_eq!(timestamp.as_deref(), Some(*expected_timestamp));
            // A 1-byte tail must not retain megabytes; 4 KiB is far above the
            // small-scan allocation but far below the 1 MiB prefix.
            assert!(
                bytes.capacity() <= 4096,
                "retained capacity {} for len {}",
                bytes.capacity(),
                bytes.len()
            );
        }
        assert!(
            line.capacity() <= 4096,
            "scratch capacity {}",
            line.capacity()
        );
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
        // (full-parse parity is pinned by
        // `capped_load_matches_full_parse_and_import`); no timing is asserted.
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
    fn capped_default_load_matches_full_parse_and_import() {
        // The streaming capped default load (`load_file` with a cap) must
        // import exactly what the full-parse default load would: the oracle
        // below repeats the pre-streaming block/group/trim/account sequence.
        let fixtures: &[&[u8]] = &[
            b"alpha\nbravo\ncharlie\ndelta\n",
            b"",
            b"\n",
            b"first\n\n#123\nlast\n\n#456",
            b"#1\n\n \t\n\nlast\n\n#2\n\n\n#3\n#4\n",
            b"#1\n#2\n\n#3\n",
            b"\n#1\n\n#2\nplain\n\n",
            b"unterminated",
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        for fixture in fixtures {
            fs::write(&path, fixture).unwrap();
            for cap in [0, 1, 2, 10] {
                let mut initial = vec![History::new()];
                let mut empty_stifled = History::new();
                empty_stifled.stifle(2);
                initial.push(empty_stifled);
                // A preset flag forces the Joined streaming branch; without
                // it the peek selects PerLine or Joined from the file.
                let mut flagged = History::new();
                flagged.set_multiline_entries(1);
                initial.push(flagged);
                for stifle in [None, Some(0), Some(1), Some(2), Some(3), Some(32)] {
                    for position in [0, 2, 4, 7] {
                        initial.push(seeded_history(stifle, position));
                    }
                }
                for mut actual in initial {
                    let mut expected = actual.clone();
                    let marker = expected.effective_read_marker();
                    let mut peek_file = fs::File::open(&path).unwrap();
                    let leading = peek_leading_timestamped(&mut peek_file, marker).unwrap();
                    let ml_after =
                        expected.transitioned_counter(expected.write_timestamps, leading);
                    let multiline = if ml_after != 0 {
                        HistoryMultiline::Joined
                    } else {
                        HistoryMultiline::PerLine
                    };
                    let (blocks, _) = read_history_blocks(
                        fs::File::open(&path).unwrap(),
                        0,
                        None,
                        HistoryNulPolicy::Preserve,
                        marker,
                        false,
                    )
                    .unwrap();
                    let tagged = group_history_blocks_tagged(&blocks, multiline, None);
                    let total = tagged.len();
                    let first_full_unmarked =
                        tagged.first().map(|(_, flag)| *flag).unwrap_or(false);
                    let suffix_tagged: Vec<(HistoryFileRecord, bool)> = {
                        let start = total.saturating_sub(cap);
                        tagged.into_iter().skip(start).collect()
                    };
                    let leading_unmarked = suffix_tagged
                        .first()
                        .map(|(_, flag)| *flag)
                        .unwrap_or(false);
                    let mut records: Vec<HistoryFileRecord> = suffix_tagged
                        .into_iter()
                        .map(|(record, _)| record)
                        .collect();
                    fill_missing_timestamps(&mut records, marker);
                    let initial_len = expected.entries.len();
                    if multiline == HistoryMultiline::Joined {
                        let full_merge = first_full_unmarked && initial_len > 0 && total > 0;
                        let suffix_merge =
                            leading_unmarked && initial_len > 0 && !records.is_empty();
                        let total_new = total.saturating_sub(usize::from(full_merge));
                        let suffix_new = records.len().saturating_sub(usize::from(suffix_merge));
                        let full_import = import_trim_counts(
                            initial_len,
                            total_new,
                            expected.max_entries,
                            Some(cap),
                        );
                        let suffix_import = import_trim_counts(
                            initial_len,
                            suffix_new,
                            expected.max_entries,
                            Some(cap),
                        );
                        let omitted_event_evictions = full_import.0.saturating_sub(suffix_import.0);
                        let omitted_front_trims = full_import.1.saturating_sub(suffix_import.1);
                        expected.import_joined_records(records, leading_unmarked, Some(cap));
                        expected.event_base_offset = expected
                            .event_base_offset
                            .saturating_add(omitted_event_evictions);
                        expected.front_trims =
                            expected.front_trims.saturating_add(omitted_front_trims);
                    } else {
                        let full_import =
                            import_trim_counts(initial_len, total, expected.max_entries, Some(cap));
                        let suffix_import = import_trim_counts(
                            initial_len,
                            records.len(),
                            expected.max_entries,
                            Some(cap),
                        );
                        let omitted_event_evictions = full_import.0.saturating_sub(suffix_import.0);
                        let omitted_front_trims = full_import.1.saturating_sub(suffix_import.1);
                        expected.import_records(records, Some(cap));
                        expected.event_base_offset = expected
                            .event_base_offset
                            .saturating_add(omitted_event_evictions);
                        expected.front_trims =
                            expected.front_trims.saturating_add(omitted_front_trims);
                    }
                    expected.multiline_entries = ml_after;
                    expected.file_loaded_len = expected.entries.len();
                    actual.load_file(&path, Some(cap)).unwrap();
                    assert_same_history(&actual, &expected);
                }
            }
        }
    }

    #[test]
    fn capped_load_matches_full_parse_and_import() {
        let fixtures: &[&[u8]] = &[
            b"alpha\nbravo\ncharlie\ndelta\n",
            b"",
            b"\n",
            b"\n\r\n\n",
            b"\n \t\n\nlast\n\n \n",
            b"#1\n\n \t\n\nlast\n\n#2\n\n\n#3\n#4\n",
            b"unterminated",
            b"\0hidden\nnext\0tail\n",
            b"#1\0suffix\n\0hidden\nalpha\0tail\n\0blank\n#2\nlast\n",
            b"#123",
            b"#1\n#2\n\n#3\n",
            b"\n#1\n\n#2\nplain\n\n",
            b"first\n\n#123\nlast\n\n#456",
            b"\r\nfirst\r\n\r\n#1\xff\0suffix\r\nlast\r\n\r\nignored\r",
            b"#1\n\n#2\n\nfirst\n\nsecond\n\n#3\n#4\n\nthird\n\n#5",
            b"#1\xff\0suffix\r\n\r\nraw\xff\0command\r\n\r\nsecond\r\n#2\0tail\r\n\r\nlast\r\nignored",
            // Both exceed cap=10; the timestamp carrier is outside that suffix.
            b"\n0\n1\n\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n\nignored",
            b"#1\n\n0\n1\n\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n\n#2",
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        // More than ten real blocks, interleaved with empty/no-carrier blocks:
        // those blocks must not evict real entries from the suffix.
        let many_blocks = (0..14)
            .flat_map(|i| {
                // Alternating sizes exercise reuse without leaking an old tail,
                // including records crossing the scanner's read buffer boundary.
                let command = "x".repeat(if i % 2 == 0 { 9000 } else { i + 1 });
                format!(
                    "#{}\n\n{command}\nraw\n\n#{}\n\n#{}\n",
                    i * 3,
                    i * 3 + 1,
                    i * 3 + 2
                )
                .into_bytes()
            })
            .collect::<Vec<_>>();
        for fixture in fixtures.iter().copied().chain([many_blocks.as_slice()]) {
            fs::write(&path, fixture).unwrap();
            for (multiline, nul_policy) in [HistoryMultiline::PerLine, HistoryMultiline::Joined]
                .into_iter()
                .flat_map(|multiline| {
                    [HistoryNulPolicy::Preserve, HistoryNulPolicy::TruncateAtNul]
                        .map(|nul_policy| (multiline, nul_policy))
                })
            {
                let options = HistoryReadOptions {
                    multiline,
                    nul_policy,
                    ..Default::default()
                };
                let (full, _) =
                    read_history_records(fs::File::open(&path).unwrap(), options).unwrap();
                // For Joined, the leading unmarked continuation merges into a
                // non-empty history (GNU s2b); the expected full import must
                // use the same continuation rule to stay comparable.
                let leading_full = if multiline == HistoryMultiline::Joined {
                    let (blocks, _) = read_history_blocks(
                        fs::File::open(&path).unwrap(),
                        0,
                        None,
                        nul_policy,
                        None,
                        false,
                    )
                    .unwrap();
                    // The default marker is implicit here (None), matching the
                    // options used for this matrix (timestamp_marker is None).
                    let tagged = group_history_blocks_tagged(&blocks, multiline, None);
                    tagged.first().map(|(_, flag)| *flag).unwrap_or(false)
                } else {
                    false
                };
                for cap in [0, 1, 2, 10, 100, usize::MAX] {
                    let mut initial = vec![History::new()];
                    let mut empty_stifled = History::new();
                    empty_stifled.stifle(2);
                    initial.push(empty_stifled);
                    for stifle in [None, Some(0), Some(1), Some(2), Some(3), Some(32)] {
                        for position in [0, 2, 4, 7] {
                            initial.push(seeded_history(stifle, position));
                        }
                    }
                    for mut actual in initial {
                        let mut expected = actual.clone();
                        if multiline == HistoryMultiline::Joined {
                            expected.import_joined_records(full.clone(), leading_full, Some(cap));
                        } else {
                            expected.import_records(full.clone(), Some(cap));
                        }
                        expected.file_loaded_len = expected.entries.len();
                        actual
                            .load_file_with_options(&path, Some(cap), options)
                            .unwrap();
                        assert_same_history(&actual, &expected);
                    }
                }
            }
        }
    }

    #[test]
    fn per_line_direct_path_matches_block_grouping() {
        fn legacy_per_line_records(
            file: fs::File,
            nul_policy: HistoryNulPolicy,
            timestamp_marker: Option<u8>,
        ) -> io::Result<Vec<HistoryFileRecord>> {
            let (blocks, _) =
                read_history_blocks(file, 0, None, nul_policy, timestamp_marker, false)?;
            let mut records = group_history_blocks(&blocks, HistoryMultiline::PerLine, None);
            fill_missing_timestamps(&mut records, timestamp_marker);
            Ok(records)
        }

        fn assert_records_match(
            direct: &[HistoryFileRecord],
            legacy: &[HistoryFileRecord],
            timestamp_marker: Option<u8>,
        ) {
            assert_eq!(direct.len(), legacy.len(), "record count");
            for ((direct_line, direct_ts), (legacy_line, legacy_ts)) in
                direct.iter().zip(legacy.iter())
            {
                assert_eq!(direct_line, legacy_line, "command bytes");
                assert!(!direct_line.is_empty(), "blanks are filtered");
                if direct_ts == legacy_ts {
                    continue;
                }
                // Generated `<marker><seconds>` stamps may straddle a second
                // boundary between the two parses; only their shape is pinned.
                let marker = explicit_timestamp_marker(timestamp_marker)
                    .expect("only generated timestamps may drift");
                for timestamp in [direct_ts, legacy_ts] {
                    let timestamp = timestamp.as_ref().expect("generated stamp is Some");
                    assert_eq!(timestamp[0], marker, "generated marker");
                    assert!(
                        timestamp.len() > 1
                            && timestamp[1..].iter().all(|byte| byte.is_ascii_digit()),
                        "generated stamp is marker plus digits: {timestamp:?}"
                    );
                }
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let cases: &[(&[u8], Option<u8>, HistoryNulPolicy)] = &[
            (b"alpha\nbeta\n", None, HistoryNulPolicy::Preserve),
            (b"alpha\n\nbeta\n\n", None, HistoryNulPolicy::Preserve),
            (
                b"#1700000000\nalpha\nbeta\n#1700000001\n\ngamma\n",
                None,
                HistoryNulPolicy::Preserve,
            ),
            (
                b"#1700000000\n#1700000001\nalpha\n#1700000002\n",
                None,
                HistoryNulPolicy::Preserve,
            ),
            (
                b"#1700000000\n\n\n#1700000001\n\nbeta\n",
                None,
                HistoryNulPolicy::Preserve,
            ),
            (
                b"plain-first\n#1700000000\nlater\n",
                None,
                HistoryNulPolicy::Preserve,
            ),
            (
                b"plain-first\n#1700000000\nlater\n",
                Some(b'#'),
                HistoryNulPolicy::Preserve,
            ),
            (
                b"plain-first\n!1700000000\nlater\n",
                Some(b'!'),
                HistoryNulPolicy::Preserve,
            ),
            (
                b"!1700000000\nalpha\0hidden\nbeta\n",
                Some(b'!'),
                HistoryNulPolicy::Preserve,
            ),
            (
                b"!1700000000\nalpha\0hidden\nbeta\n",
                Some(b'!'),
                HistoryNulPolicy::TruncateAtNul,
            ),
            (
                b"#1700000000\n\0hidden\nnext\n",
                None,
                HistoryNulPolicy::TruncateAtNul,
            ),
        ];
        for (contents, timestamp_marker, nul_policy) in cases.iter().copied() {
            fs::write(&path, contents).unwrap();
            let options = HistoryReadOptions {
                multiline: HistoryMultiline::PerLine,
                nul_policy,
                timestamp_marker,
                ..Default::default()
            };
            let (direct, _) =
                read_history_records(fs::File::open(&path).unwrap(), options).unwrap();
            let legacy = legacy_per_line_records(
                fs::File::open(&path).unwrap(),
                nul_policy,
                timestamp_marker,
            )
            .unwrap();
            assert_records_match(&direct, &legacy, timestamp_marker);
            // Explicit markers fill blanks-free commands without explicit
            // records; implicit markers keep them untimestamped.
            if explicit_timestamp_marker(timestamp_marker).is_some() {
                assert!(
                    direct.iter().all(|(_, ts)| ts.is_some()),
                    "filled: {contents:?}"
                );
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
                            1 => {
                                history.write_file_with_timestamps_and_options(&path, true, options)
                            }
                            limit => History::truncate_file_with_options(&path, limit - 2, options),
                        }
                    } else {
                        match operation {
                            0 => history.write_file(&path),
                            1 => history.write_file_with_timestamps(&path, true),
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

    #[test]
    fn append_close_failure_does_not_advance_loaded_watermark() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        fs::write(&path, b"loaded\n").unwrap();
        let mut history = History::read_file(&path).unwrap();
        history.push("new");
        history.add_time("#123");
        let loaded = history.file_loaded_len;
        with_close_error(|| history.append_new_to_file_with_timestamps(&path, true));
        assert_eq!(history.file_loaded_len, loaded);
        // Append is not transactional: bytes may already have been written.
        assert_eq!(fs::read(&path).unwrap(), b"loaded\n#123\nnew\n");
        history
            .append_new_to_file_with_timestamps(&path, true)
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
