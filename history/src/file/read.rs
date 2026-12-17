use super::*;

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

pub(super) fn read_default_file_from_environment(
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

pub(super) fn load_default_file_from_environment(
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
        let leading = probe_leading_timestamped(
            &mut file,
            options.write_timestamps,
            options.timestamp_marker,
        )?;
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
        let leading = probe_leading_timestamped(
            &mut file,
            options.write_timestamps,
            options.timestamp_marker,
        )?;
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
        let leading = probe_leading_timestamped(
            &mut file,
            options.write_timestamps,
            options.timestamp_marker,
        )?;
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
            let (records, total, _, first_full_unmarked) = read_history_joined(
                file,
                Some(limit),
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
            read_history_joined(file, None, options.nul_policy, options.timestamp_marker)?;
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
        let leading = probe_leading_timestamped(
            &mut file,
            options.write_timestamps,
            options.timestamp_marker,
        )?;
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
}

impl History {
    pub(super) fn import_records(
        &mut self,
        records: Vec<HistoryFileRecord>,
        max_entries: Option<usize>,
    ) {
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
                let _ = first_timestamp;
                if let Some(last) = self.entries.back_mut() {
                    last.line_bytes.push(b'\n');
                    last.line_bytes.extend_from_slice(&first_line);
                }
                if let (Some(last), Some(mask)) =
                    (self.entries.back(), self.search_masks.back_mut())
                {
                    *mask = crate::byte_bigram_mask(&last.line_bytes);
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
        let marker = explicit_timestamp_marker(timestamp_marker);
        let mut generated = None;
        let saw_timestamped =
            scan_per_line_records(file, nul_policy, timestamp_marker, |line, mut timestamp| {
                fill_missing_timestamp_value(&mut timestamp, &mut generated, marker);
                self.push_entry(line, timestamp, false);
            })?;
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
            read_history_joined(file, Some(limit), nul_policy, timestamp_marker)?;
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
        let leading = probe_leading_timestamped(&mut file, self.write_timestamps, marker)?;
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
        let leading = probe_leading_timestamped(&mut file, self.write_timestamps, marker)?;
        let ml_after = self.transitioned_counter(self.write_timestamps, leading);
        if ml_after != 0 {
            let (records, _, _, first_full_unmarked) =
                read_history_joined(file, None, HistoryNulPolicy::Preserve, marker)?;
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
        // Range-from>0 still peeks at file line 1 when timestamps can flip.
        let leading = probe_leading_timestamped(&mut file, self.write_timestamps, marker)?;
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

fn is_timestamp_record(line: &[u8], marker: u8) -> bool {
    line.len() >= 2 && line[0] == marker && line[1].is_ascii_digit()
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

fn fill_missing_timestamp_values<'a>(
    timestamps: impl IntoIterator<Item = &'a mut Option<Vec<u8>>>,
    timestamp_marker: Option<u8>,
) {
    let marker = explicit_timestamp_marker(timestamp_marker);
    let mut generated = None;
    for timestamp in timestamps {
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

pub(super) fn read_history_records(
    file: fs::File,
    options: HistoryReadOptions,
) -> io::Result<(Vec<HistoryFileRecord>, bool)> {
    if options.multiline == HistoryMultiline::PerLine {
        return read_history_per_line_records(file, options.nul_policy, options.timestamp_marker);
    }
    let (records, _, saw_timestamped, _) =
        read_history_joined(file, None, options.nul_policy, options.timestamp_marker)?;
    Ok((records, saw_timestamped))
}

/// Shared PerLine scan without intermediate blocks: each timestamp record
/// attaches to the first following nonblank command, blanks are filtered, and
/// trailing or blank-only timestamps are dropped.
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

pub(super) fn read_history_per_line_records(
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
        .unwrap_or(crate::DEFAULT_TIMESTAMP_MARKER);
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
        _ => crate::DEFAULT_TIMESTAMP_MARKER,
    }
}

/// Probe the first line only when the timestamp option can change the counter.
/// An enabled probe always rewinds before the grouped scan; otherwise a newly
/// opened file is already positioned at its first byte.
fn probe_leading_timestamped(
    file: &mut fs::File,
    write_timestamps: bool,
    marker: Option<u8>,
) -> io::Result<bool> {
    if !write_timestamps {
        return Ok(false);
    }
    let leading = peek_leading_timestamped(file, marker)?;
    file.seek(SeekFrom::Start(0))?;
    Ok(leading)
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

/// Store one completed Joined entry using the caller's retention policy.
///
/// A capped load recycles buffers through [`retain_history_suffix`]; an
/// unbounded load moves each completed entry directly into its result.
fn retain_joined_entry(
    records: &mut Vec<HistoryFileRecord>,
    suffix: &mut VecDeque<HistoryFileRecord>,
    joined: &mut Vec<u8>,
    timestamp: Option<Vec<u8>>,
    retain_limit: Option<usize>,
) {
    if let Some(limit) = retain_limit {
        retain_history_suffix(suffix, joined, timestamp, limit);
    } else {
        records.push((std::mem::take(joined), timestamp));
    }
}

/// Stream Joined history grouping with either unbounded retention or a capped
/// suffix. Timestamp records open entries; following physical lines form one
/// entry with leading timestamped blanks dropped and interior blanks preserved,
/// while leading undelimited lines form one plain entry. Timestamp-only blocks
/// carry no entry.
///
/// A zero retention limit still scans through EOF for totals and timestamp
/// detection but retains no payload. Capped reads retain only the requested
/// suffix plus one in-progress entry and recycle fitting buffers; unbounded
/// reads move completed entries into the result without retaining physical
/// blocks alongside them.
///
/// Returns retained records, total grouped entries for omit accounting, whether
/// a marker-plus-digits record was seen, and whether the first grouped entry
/// came from the undelimited leading block for continuation-merge accounting.
pub(super) fn read_history_joined(
    file: fs::File,
    retain_limit: Option<usize>,
    nul_policy: HistoryNulPolicy,
    timestamp_marker: Option<u8>,
) -> io::Result<(Vec<HistoryFileRecord>, usize, bool, bool)> {
    let mut records: Vec<HistoryFileRecord> = Vec::new();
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
                    retain_joined_entry(
                        &mut records,
                        &mut suffix,
                        &mut joined,
                        pending.take(),
                        retain_limit,
                    );
                    started = false;
                }
                // With no retained payload the marker still identifies a
                // timestamped block without keeping its bytes alive.
                pending = Some(if retain_limit == Some(0) {
                    Vec::new()
                } else {
                    next
                });
            }
            HistoryLine::Command(line) => {
                // Leading blanks of a timestamped block carry no entry; plain
                // leading blanks still start the undelimited entry.
                if !started && pending.is_some() && line.is_empty() {
                    return true;
                }
                if retain_limit != Some(0) {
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
        retain_joined_entry(
            &mut records,
            &mut suffix,
            &mut joined,
            pending.take(),
            retain_limit,
        );
    }
    if retain_limit.is_some() {
        records = suffix.into_iter().collect();
    }
    fill_missing_timestamps(&mut records, timestamp_marker);
    Ok((records, total_records, saw_timestamped, first_full_unmarked))
}

/// Stream a PerLine range without materializing physical blocks.
///
/// `from`/`count`/`range_end` carry the requested physical command-line
/// bounds (`range_end` is `from + count` when bounded, `None` for an explicit
/// suffix); `stop_at_start` is the GNU edge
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
                !range_end.is_some_and(|end| commands >= end)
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
                !range_end.is_some_and(|end| commands >= end)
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
