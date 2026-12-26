use super::*;

/// Event-number advances and front trims an import would perform with the
/// full set of records, without considering their payloads. A zero cap skips
/// new records instead of assigning and then evicting their event numbers.
fn import_trim_counts(
    initial_len: usize,
    imported: usize,
    stifle_cap: Option<usize>,
    import_cap: Option<usize>,
) -> (usize, usize) {
    if imported == 0 || stifle_cap == Some(0) || import_cap == Some(0) {
        return (0, initial_len);
    }
    let appended_len = initial_len.saturating_add(imported);
    let (stifle_trims, resident_len) = match stifle_cap {
        Some(cap) => {
            let trims = appended_len.saturating_sub(cap);
            (trims, appended_len.min(cap))
        }
        None => (0, appended_len),
    };
    let import_trims = import_cap.map_or(0, |cap| resident_len.saturating_sub(cap));
    let trims = stifle_trims.saturating_add(import_trims);
    (trims, trims)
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

pub(super) fn read_default_file_from_environment(
    get: impl Fn(&str) -> Option<OsString>,
    windows: bool,
    options: HistoryReadOptions,
) -> io::Result<History> {
    match default_file_path_from_environment_with_home_unset_policy(
        get,
        windows,
        options.home_unset_policy,
    ) {
        Some(path) => History::read_file_with_options(path, options),
        None => Ok(History::new()),
    }
}

pub(super) fn load_default_file_from_environment(
    history: &mut History,
    get: impl Fn(&str) -> Option<OsString>,
    windows: bool,
    max_entries: Option<usize>,
    options: HistoryReadOptions,
) -> io::Result<()> {
    if let Some(path) = default_file_path_from_environment_with_home_unset_policy(
        get,
        windows,
        options.home_unset_policy,
    ) {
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

    /// Read the default history file using the existing current-directory
    /// fallback when no home directory is configured.
    pub fn read_default_file() -> io::Result<Self> {
        match default_file_path_from_environment_with_home_unset_policy(
            |name| std::env::var_os(name),
            cfg!(windows),
            HistoryHomeUnsetPolicy::CurrentDirectory,
        ) {
            Some(path) => Self::read_file(path),
            None => Ok(Self::new()),
        }
    }

    /// Read the default history file with explicit parser options.
    ///
    /// The path resolves like [`Self::read_default_file`], with
    /// [`HistoryReadOptions::home_unset_policy`] deciding what an unset home
    /// does: `NoFile` returns an empty history without opening `./.history`
    /// (on Unix this matches only the pinned GNU Readline 8.3-p6
    /// `read_history(NULL)` fixture), while a present but empty `HOME` still
    /// selects `.history`. Parsing follows [`Self::read_file_with_options`].
    pub fn read_default_file_with_options(options: HistoryReadOptions) -> io::Result<Self> {
        read_default_file_from_environment(|name| std::env::var_os(name), cfg!(windows), options)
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
        Self::read_file_with_options(path, HistoryReadOptions::default())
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
        let lines = HistoryLines::new(fs::File::open(path)?, options)?;
        let mut history = Self::new();
        history.multiline_entries = i64::from(options.write_timestamps && lines.leading_timestamp);
        if options.multiline == HistoryMultiline::PerLine {
            history.import_per_line_file(lines)?;
        } else {
            let (records, _, _) = read_history_joined(lines, Selection::default(), None)?;
            history.import_records(records, None);
        }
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
        Self::read_file_range_with_options(path, from, to, HistoryReadOptions::default())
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
        let mut history = Self::new();
        history.load_file_range_with_options(path, from, to, None, options)?;
        Ok(history)
    }

    /// Load the default history file using the existing current-directory
    /// fallback when no home directory is configured.
    pub fn load_default_file(&mut self, max_entries: Option<usize>) -> io::Result<()> {
        if let Some(path) = default_file_path_from_environment_with_home_unset_policy(
            |name| std::env::var_os(name),
            cfg!(windows),
            HistoryHomeUnsetPolicy::CurrentDirectory,
        ) {
            let file = fs::File::open(path)?;
            self.load_selection(file, None, max_entries, None)?;
        }
        Ok(())
    }

    /// Load the default history file with explicit parser options.
    ///
    /// The path resolves like [`Self::load_default_file`], with
    /// [`HistoryReadOptions::home_unset_policy`] deciding what an unset home
    /// does: `NoFile` leaves this history unchanged without opening a path,
    /// while a present but empty `HOME` still selects `.history`. Parsing
    /// follows [`Self::load_file_with_options`].
    pub fn load_default_file_with_options(
        &mut self,
        max_entries: Option<usize>,
        options: HistoryReadOptions,
    ) -> io::Result<()> {
        load_default_file_from_environment(
            self,
            |name| std::env::var_os(name),
            cfg!(windows),
            max_entries,
            options,
        )
    }

    /// Import a history file. A read error leaves the history unchanged.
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
        self.load_selection(file, None, max_entries, None)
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
        self.load_selection(fs::File::open(path)?, None, max_entries, Some(options))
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
        self.load_selection(fs::File::open(path)?, Some((from, to)), max_entries, None)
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
        self.load_selection(
            fs::File::open(path)?,
            Some((from, to)),
            max_entries,
            Some(options),
        )
    }

    // Stage the retained records before mutating resident history. Joined
    // full-file and range scans differ in how they handle blank lines.
    fn load_selection(
        &mut self,
        file: fs::File,
        range: Option<(usize, Option<usize>)>,
        max_entries: Option<usize>,
        explicit: Option<HistoryReadOptions>,
    ) -> io::Result<()> {
        let mut options = explicit.unwrap_or_else(|| HistoryReadOptions {
            timestamp_marker: self.effective_read_marker(),
            write_timestamps: self.write_timestamps,
            ..HistoryReadOptions::default()
        });
        // Even a suffix can switch the default grouping based on file line one.
        let lines = HistoryLines::new(file, options)?;
        let ml_after = self.transitioned_counter(options.write_timestamps, lines.leading_timestamp);
        let selection = Selection::new(range, options.range_policy);
        if explicit.is_none() && ml_after != 0 {
            options.multiline = HistoryMultiline::Joined;
        }
        let retain = effective_retained_limit(max_entries, self.max_entries);
        match options.multiline {
            HistoryMultiline::Joined => {
                let (records, total, first_unmarked) =
                    read_history_joined(lines, selection, retain)?;
                if let Some(cap) = retain {
                    self.import_joined_suffix(records, total, first_unmarked, cap, max_entries);
                } else {
                    self.import_joined_records(records, first_unmarked, max_entries);
                }
            }
            HistoryMultiline::PerLine => {
                let (records, total) = read_history_per_line_stream(lines, selection, retain)?;
                if total > records.len() {
                    self.account_omitted_import(
                        self.entries.len(),
                        total,
                        records.len(),
                        max_entries,
                    );
                }
                self.import_records(records, max_entries);
            }
        }
        self.multiline_entries = ml_after;
        Ok(())
    }
}

impl History {
    pub(super) fn import_records(
        &mut self,
        records: Vec<HistoryFileRecord>,
        max_entries: Option<usize>,
    ) {
        let position = self.where_history();
        for (line, timestamp) in records {
            self.push_file_entry(line, timestamp, false);
        }
        self.enforce_max_len(max_entries);
        self.restore_offset(position);
    }

    /// Account for entries a full import would have evicted or trimmed but a
    /// retained-suffix import does not: restore the omitted counts on the
    /// event base and front-trim position so offsets match the full import.
    fn account_omitted_import(
        &mut self,
        initial_len: usize,
        total: usize,
        retained: usize,
        max_entries: Option<usize>,
    ) {
        let full_import = import_trim_counts(initial_len, total, self.max_entries, max_entries);
        let suffix_import =
            import_trim_counts(initial_len, retained, self.max_entries, max_entries);
        self.event_base_offset = self
            .event_base_offset
            .saturating_add(full_import.0.saturating_sub(suffix_import.0));
        self.front_trims = self
            .front_trims
            .saturating_add(full_import.1.saturating_sub(suffix_import.1));
    }

    /// Import a retained Joined suffix with merge accounting: restore the
    /// omitted counts as for the full import, and merge a leading undelimited
    /// segment into the resident last entry only when the whole result is
    /// retained. Only the overall first entry can be undelimited, so a
    /// truncated suffix never merges.
    fn import_joined_suffix(
        &mut self,
        records: Vec<HistoryFileRecord>,
        total: usize,
        first_unmarked: bool,
        retained_limit: usize,
        max_entries: Option<usize>,
    ) {
        let leading_merge = first_unmarked && total <= retained_limit;
        let initial_len = self.entries.len();
        let full_merge = first_unmarked && initial_len > 0 && total > 0;
        let suffix_merge = leading_merge && initial_len > 0 && !records.is_empty();
        let total_new = total.saturating_sub(usize::from(full_merge));
        let suffix_new = records.len().saturating_sub(usize::from(suffix_merge));
        self.account_omitted_import(initial_len, total_new, suffix_new, max_entries);
        self.import_joined_records(records, leading_merge, max_entries);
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
    pub(super) fn import_joined_records(
        &mut self,
        records: Vec<HistoryFileRecord>,
        leading_unmarked: bool,
        max_entries: Option<usize>,
    ) {
        let position = self.where_history();
        let mut records = records.into_iter();
        if let Some((first_line, first_timestamp)) = records.next() {
            if leading_unmarked && !self.entries.is_empty() {
                let index = self.entries.len() - 1;
                let line = &mut self.entries[index].line_bytes;
                let start = line.len();
                line.push(b'\n');
                line.extend_from_slice(&first_line);
                self.search_masks[index] = crate::byte_bigram_mask(line);
                if let Some((ordinal, suffix)) = self.file_pending.back_mut()
                    && *ordinal == self.file_entry_base + index
                {
                    // A changed continuation is part of the local replacement.
                    if !line[..start].ends_with(suffix) {
                        suffix.clear();
                    }
                    suffix.extend_from_slice(&line[start..]);
                }
            } else {
                self.push_file_entry(first_line, first_timestamp, false);
            }
            for (line, timestamp) in records {
                self.push_file_entry(line, timestamp, false);
            }
        }
        self.enforce_max_len(max_entries);
        self.restore_offset(position);
    }

    fn import_per_line_file(&mut self, lines: HistoryLines) -> io::Result<()> {
        let position = self.where_history();
        let marker = lines.marker;
        let mut generated = None;
        scan_per_line_records(lines, |line, mut timestamp| {
            fill_missing_timestamp_value(&mut timestamp, &mut generated, marker);
            self.push_file_entry(line, timestamp, false);
        })?;
        self.restore_offset(position);
        Ok(())
    }
}

/// Physical command-line bounds. An explicit suffix still uses range
/// semantics for trailing blanks, unlike a full-file import.
#[derive(Default)]
pub(super) struct Selection {
    from: usize,
    end: Option<usize>,
    stop_at_start: bool,
    ranged: bool,
}

impl Selection {
    fn new(range: Option<(usize, Option<usize>)>, policy: HistoryRangePolicy) -> Self {
        let Some((from, to)) = range else {
            return Self::default();
        };
        let stop_at_start =
            policy == HistoryRangePolicy::GnuReadline83 && to.is_some_and(|end| end <= from);
        let end = to
            .filter(|&end| stop_at_start || end >= from)
            .map(|end| end.max(from.saturating_add(1)));
        Self {
            from,
            end,
            stop_at_start,
            ranged: true,
        }
    }

    fn includes_more(&self, commands: usize) -> bool {
        self.end.is_none_or(|end| commands < end)
    }
}

fn is_timestamp_record(line: &[u8], marker: u8) -> bool {
    line.len() >= 2 && line[0] == marker && line[1].is_ascii_digit()
}

/// Assign a generated `<marker><current Unix seconds>` record to every entry
/// without an explicit timestamp when a marker was explicitly selected
/// (`Some(b'#')` or another nonzero marker). Implicit `None`/`Some(0)` keeps
/// `None`.
fn fill_missing_timestamps(records: &mut [HistoryFileRecord], marker: Option<u8>) {
    let mut generated = None;
    for (_, timestamp) in records {
        fill_missing_timestamp_value(timestamp, &mut generated, marker);
    }
}

fn fill_missing_timestamp_value(
    timestamp: &mut Option<Vec<u8>>,
    generated: &mut Option<Vec<u8>>,
    marker: Option<u8>,
) {
    if timestamp.is_none()
        && let Some(marker) = marker
    {
        let record = generated
            .get_or_insert_with(|| generated_timestamp_record(marker, current_unix_seconds()))
            .clone();
        *timestamp = Some(record);
    }
}

/// Shared PerLine scan without intermediate blocks: each timestamp record
/// attaches to the first following nonblank command, blanks are filtered, and
/// trailing or blank-only timestamps are dropped.
fn scan_per_line_records(
    lines: HistoryLines,
    mut emit: impl FnMut(Vec<u8>, Option<Vec<u8>>),
) -> io::Result<()> {
    let mut pending: Option<Vec<u8>> = None;
    lines.scan(|line| {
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

#[cfg(test)]
pub(super) fn read_history_per_line_records(
    lines: HistoryLines,
) -> io::Result<Vec<HistoryFileRecord>> {
    let marker = lines.marker;
    let mut records = Vec::new();
    scan_per_line_records(lines, |line, timestamp| records.push((line, timestamp)))?;
    fill_missing_timestamps(&mut records, marker);
    Ok(records)
}

enum HistoryLine<'a> {
    Timestamp(Vec<u8>),
    Command(&'a mut Vec<u8>),
}

/// Read the first physical line once. Even a suffix import needs it to
/// select grouping and the implicit timestamp format before scanning.
pub(super) struct HistoryLines {
    reader: io::BufReader<fs::File>,
    line: Vec<u8>,
    nul_policy: HistoryNulPolicy,
    marker: Option<u8>,
    leading_timestamp: bool,
}

impl HistoryLines {
    pub(super) fn new(file: fs::File, options: HistoryReadOptions) -> io::Result<Self> {
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "history read requires a regular file",
            ));
        }
        let mut lines = Self {
            reader: io::BufReader::new(file),
            line: Vec::new(),
            nul_policy: options.nul_policy,
            marker: options.timestamp_marker.filter(|&byte| byte != 0),
            leading_timestamp: false,
        };
        lines.advance()?;
        lines.leading_timestamp = lines.line.ends_with(b"\n") && lines.is_timestamp();
        Ok(lines)
    }

    fn is_timestamp(&self) -> bool {
        is_timestamp_record(
            &self.line,
            self.marker.unwrap_or(crate::DEFAULT_TIMESTAMP_MARKER),
        )
    }

    fn advance(&mut self) -> io::Result<()> {
        #[cfg(test)]
        tests::check_read_error()?;
        self.line.clear();
        self.reader.read_until(b'\n', &mut self.line)?;
        Ok(())
    }

    fn scan(mut self, mut visit: impl FnMut(HistoryLine<'_>) -> bool) -> io::Result<()> {
        // Explicit markers also delimit records in a plain-first file.
        let timestamped = self.marker.is_some() || self.leading_timestamp;
        while self.line.ends_with(b"\n") {
            self.line.pop();
            if self.line.ends_with(b"\r") {
                self.line.pop();
            }
            if self.nul_policy == HistoryNulPolicy::TruncateAtNul
                && let Some(index) = self.line.iter().position(|&byte| byte == 0)
            {
                self.line.truncate(index);
            }
            let item = if timestamped && self.is_timestamp() {
                HistoryLine::Timestamp(self.line.clone())
            } else {
                HistoryLine::Command(&mut self.line)
            };
            if !visit(item) {
                break;
            }
            self.advance()?;
        }
        Ok(())
    }
}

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

/// One block between timestamp records. A selected plain blank starts a
/// block, so the byte length alone cannot tell us whether to emit it.
#[derive(Default)]
struct JoinedBlock {
    timestamp: Option<Vec<u8>>,
    skipped: bool,
    bytes: Vec<u8>,
    started: bool,
    pending_blanks: usize,
}

/// Count all selected groups even when retaining only a suffix. Report
/// whether the first group continues a resident entry (no leading stamp).
pub(super) fn read_history_joined(
    lines: HistoryLines,
    selection: Selection,
    retain: Option<usize>,
) -> io::Result<(Vec<HistoryFileRecord>, usize, bool)> {
    let limit = retain.unwrap_or(usize::MAX);
    let mut suffix = VecDeque::new();
    let mut total = 0usize;
    let mut first_unmarked = false;
    let mut block = JoinedBlock::default();
    let mut commands = 0usize;
    let marker = lines.marker;
    let single = selection.end.is_some_and(|end| end - selection.from == 1);
    let mut flush = |block: &mut JoinedBlock| {
        // A one-position range selecting a timestamped blank emits one
        // empty entry without the stamp, not a plain continuation.
        if block.started || (single && block.pending_blanks != 0) {
            if total == 0 {
                first_unmarked = block.timestamp.is_none();
            }
            total = total.saturating_add(1);
            let stamp = block
                .timestamp
                .take()
                .filter(|_| block.started && !block.skipped);
            retain_history_suffix(&mut suffix, &mut block.bytes, stamp, limit);
        }
    };
    lines.scan(|line| match line {
        HistoryLine::Timestamp(timestamp) => {
            flush(&mut block);
            block = JoinedBlock {
                timestamp: Some(if limit == 0 { Vec::new() } else { timestamp }),
                bytes: std::mem::take(&mut block.bytes),
                ..Default::default()
            };
            !(selection.stop_at_start && commands == selection.from)
        }
        HistoryLine::Command(line) => {
            if commands < selection.from {
                block.skipped |= !line.is_empty();
            } else if block.timestamp.is_some()
                && line.is_empty()
                && (!block.started || selection.ranged)
            {
                // Ranges keep only interior blanks in timestamped groups.
                // Full reads keep trailing blanks too. Both skip leading ones.
                block.pending_blanks = block.pending_blanks.saturating_add(1);
            } else {
                if limit != 0 {
                    if block.started {
                        block.bytes.resize(
                            block.bytes.len().saturating_add(block.pending_blanks),
                            b'\n',
                        );
                        block.bytes.push(b'\n');
                    }
                    if block.bytes.capacity() == 0 {
                        std::mem::swap(&mut block.bytes, line);
                    } else {
                        block.bytes.extend_from_slice(line);
                    }
                }
                block.started = true;
                block.pending_blanks = 0;
            }
            commands = commands.saturating_add(1);
            selection.includes_more(commands)
        }
    })?;
    flush(&mut block);
    let mut records = Vec::from(suffix);
    fill_missing_timestamps(&mut records, marker);
    Ok((records, total, first_unmarked))
}

fn read_history_per_line_stream(
    lines: HistoryLines,
    selection: Selection,
    retain: Option<usize>,
) -> io::Result<(Vec<HistoryFileRecord>, usize)> {
    let mut suffix = VecDeque::new();
    let mut total = 0usize;
    let mut commands = 0usize;
    let mut current_timestamp = None;
    let marker = lines.marker;
    lines.scan(|line| match line {
        HistoryLine::Timestamp(timestamp) => {
            current_timestamp = Some(timestamp);
            !(selection.stop_at_start && commands == selection.from)
        }
        HistoryLine::Command(line) => {
            if !line.is_empty() {
                // The first nonblank command consumes the stamp even before FROM.
                let attached = current_timestamp.take();
                if commands >= selection.from {
                    total = total.saturating_add(1);
                    retain_history_suffix(
                        &mut suffix,
                        line,
                        attached,
                        retain.unwrap_or(usize::MAX),
                    );
                }
            }
            commands = commands.saturating_add(1);
            selection.includes_more(commands)
        }
    })?;
    let mut records = Vec::from(suffix);
    fill_missing_timestamps(&mut records, marker);
    Ok((records, total))
}
