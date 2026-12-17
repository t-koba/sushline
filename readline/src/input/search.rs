use super::*;
use history::HistoryDirection;

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(super) fn handle_reverse_search(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        if bytes.len() > 1 {
            return self.handle_reverse_search_batched(state, bytes, hooks);
        }
        if state.search.quoted_pending || !self.multibyte_isearch() {
            return self.handle_reverse_search_single(state, KeyBytes::new(bytes), hooks);
        }
        // In a UTF-8 locale the query extends one whole character at a time.
        // Dispatching an incomplete prefix would search with invalid bytes
        // and ring before the character arrives; buffer it like a vi key.
        let pending = state.input.pending_char_bytes.clone();
        let Some((first, rest)) = take_pending_character(state, bytes, false) else {
            return Ok(EditorOutcome::Continue);
        };
        if !pending.is_empty() && !rest.is_empty() {
            return self.append_invalid_search_prefix(state, &pending, bytes[0], hooks);
        }
        let outcome = self.handle_reverse_search_single(state, KeyBytes::new(&first), hooks)?;
        if !matches!(outcome, EditorOutcome::Continue) || rest.is_empty() {
            return Ok(outcome);
        }
        // An invalid prefix can end on a fresh byte that is not its
        // continuation. `first` is the stale prefix; dispatch `rest` too so
        // the following key is not lost.
        self.handle_reverse_search(state, &rest, hooks)
    }

    fn handle_reverse_search_batched(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        // Fragmentation-invariant: a batched chunk mixing query bytes with
        // search controls must agree with split reads. Dispatch per byte,
        // keeping multi-byte non-SelfInsert bindings atomic so batched
        // escape sequences still terminate-and-execute as one unit.
        let mut pos = 0;
        while pos < bytes.len() {
            if state.search.reverse_search.is_none() {
                return self.handle_bytes(state, &bytes[pos..], hooks);
            }
            if state.search.quoted_pending {
                let single = [bytes[pos]];
                let outcome =
                    self.handle_reverse_search_single(state, KeyBytes::new(&single), hooks)?;
                if !matches!(outcome, EditorOutcome::Continue) {
                    return Ok(outcome);
                }
                pos += 1;
                continue;
            }
            let suffix = &bytes[pos..];
            if self.multibyte_isearch() && first_unit_len(suffix) > 1 {
                // Match split reads: a UTF-8 query byte group is one
                // extension, not several failing invalid-byte queries.
                let pending = state.input.pending_char_bytes.clone();
                let Some((first, _)) = take_pending_character(state, suffix, false) else {
                    return Ok(EditorOutcome::Continue);
                };
                if !pending.is_empty() && std::str::from_utf8(&first).is_err() {
                    // The buffered prefix cannot be completed by this byte;
                    // consume only that byte from the batch. The rest of the
                    // batch remains a fresh sequence of search keys.
                    let outcome =
                        self.append_invalid_search_prefix(state, &pending, suffix[0], hooks)?;
                    if !matches!(outcome, EditorOutcome::Continue) {
                        return Ok(outcome);
                    }
                    pos += 1;
                    continue;
                }
                let len = first.len() - pending.len();
                let outcome =
                    self.handle_reverse_search_single(state, KeyBytes::new(&first), hooks)?;
                if !matches!(outcome, EditorOutcome::Continue) {
                    return Ok(outcome);
                }
                pos += len;
                continue;
            }
            if let Some((len, binding)) = self
                .keymap
                .longest_matching_prefix(self.keymap.current(), suffix)
                .map(|(len, binding)| (len, binding.clone()))
            {
                let first_is_search_control =
                    matches!(suffix[0], b'\r' | b'\n' | 0x07 | 0x12 | 0x13 | 0x7f)
                        || self.is_isearch_terminator(&suffix[0..1]);
                if len > 1
                    && !first_is_search_control
                    && !matches!(binding, KeyBinding::Command(EditCommand::SelfInsert))
                {
                    let chunk = suffix[..len].to_vec();
                    let outcome =
                        self.handle_reverse_search_single(state, KeyBytes::new(&chunk), hooks)?;
                    if !matches!(outcome, EditorOutcome::Continue) {
                        return Ok(outcome);
                    }
                    pos += len;
                    continue;
                }
            } else if self.keymap.has_prefix(self.keymap.current(), suffix) {
                return self.handle_reverse_search_single(state, KeyBytes::new(suffix), hooks);
            }
            let single = [bytes[pos]];
            let outcome =
                self.handle_reverse_search_single(state, KeyBytes::new(&single), hooks)?;
            if !matches!(outcome, EditorOutcome::Continue) {
                return Ok(outcome);
            }
            pos += 1;
        }
        Ok(EditorOutcome::Continue)
    }

    /// Refresh the displayed match and report whether the scan failed.
    fn refresh_reverse_search_match(
        &mut self,
        state: &mut EditorState,
        search: &mut ReverseSearchState,
        repeat: bool,
    ) -> bool {
        // A query edit or a re-search re-establishes the match, so a match
        // previously confirmed by a direction switch is no longer presumed
        // live in both directions.
        search.selection.survived_switch = false;
        let ignore_case = self.flag(BoolVariable::SearchIgnoreCase);
        let locale_lowercase = self.search_locale_lowercase(ignore_case);
        let displayed =
            search.selection.displayed_line.is_some() || search.feedback.retain_match_on_failure;
        // GNU's search is byte-oriented: a valid match survives an invalid
        // query extension, and a raw-byte match survives a valid query
        // extension. Only a query and displayed line that are both invalid
        // keep the older raw-byte behavior.
        let query_or_displayed_line_is_valid = std::str::from_utf8(&search.query).is_ok()
            || search
                .selection
                .displayed_line
                .as_ref()
                .is_some_and(|line| std::str::from_utf8(line).is_ok());
        let found = update_reverse_search_match(
            search,
            &self.history,
            repeat,
            ignore_case,
            locale_lowercase.as_ref(),
        );
        self.apply_search_match(state, search);
        let failed = if repeat {
            !found
        } else {
            self.search_query_failed(state, search, found)
        };
        if failed
            && matches!(search.direction, SearchDirection::Forward)
            && !search.query.is_empty()
        {
            self.exhaust_forward_scan(search, search.query.len());
        } else {
            search.scan.exhausted_draft_len = None;
        }
        search.feedback.prompt_failed = search.selection.displayed_line.is_none();
        // A failed query edit leaves the last displayed match in the buffer;
        // accept and termination keep it. The query prompt still reports the
        // failure, and Ctrl-G restores the original line independently.
        if !found && !repeat && displayed && query_or_displayed_line_is_valid {
            search.feedback.retain_failed_query_line = true;
        }
        // Once a query edit fails, later resolutions follow the ordinary
        // match rules; the edited-entry rule no longer applies.
        if !found {
            search.origin.edited_entry_at_start = false;
        }
        failed
    }

    /// A failed scan returns to the last selected history index, but leaves
    /// the byte cursor on the last scan line. A subsequent scan can enter newer lines
    /// afresh only if they fit the whole query.
    fn exhaust_forward_scan(&self, search: &mut ReverseSearchState, len: usize) {
        let end = |bytes: usize| bytes.saturating_sub(len - 1);
        if search.selection.is_draft()
            && let Some(line) = &search.scan.failed_line
        {
            search.scan.point = search.scan.point.max(end(line.len())).min(line.len());
            return;
        }
        let selected = if search.selection.is_draft() {
            self.history.len()
        } else {
            search
                .selection
                .history_index()
                .unwrap_or(search.origin.history_pos)
        };
        let draft = search.scan.exhausted_draft_len.unwrap_or_else(|| {
            if search.origin.history_entry_index.is_none() {
                search.origin.line.len()
            } else {
                self.history.cursor_state().current_edit.len()
            }
        });
        // The virtual entry at history.len() is the draft.
        let line_len = |i| {
            self.history
                .get(i)
                .map_or(draft, |entry| entry.line_bytes.len())
        };
        let newer = (selected.saturating_add(1)..=self.history.len())
            .rev()
            .map(line_len)
            .find(|&bytes| bytes >= len);
        // One past the last possible start. On the current line the scan
        // cannot retreat; entering another line starts it at byte zero.
        let point = if let Some(bytes) = newer {
            end(bytes)
        } else if search.scan.exhausted_draft_len.is_some() {
            search.scan.point.max(end(draft))
        } else {
            search
                .selection
                .last_offset
                .unwrap_or(search.origin.point)
                .max(end(line_len(selected)))
        };
        search.scan.exhausted_draft_len = Some(draft);
        // GNU resets an index beyond the final (skipped) line to zero.
        search.scan.point = if point <= draft { point } else { 0 };
    }

    /// Separators that make GNU retain an incremental-search query on Ctrl-W
    /// on the measured Readline 8.3 host: ASCII whitespace, `-`, `,`, `_`
    /// and `.`. These are the measured bytes, not a general word-rubout model.
    fn isearch_ctrl_w_separator(byte: u8) -> bool {
        byte.is_ascii_whitespace() || matches!(byte, b'-' | b',' | b'_' | b'.')
    }

    // Clearing a query leaves GNU's scan point on the displayed line. Save it
    // before the empty search fails and drops the match. An already empty
    // query (including a fresh search) does not move point.
    fn clear_isearch_query(&self, state: &mut EditorState, search: &mut ReverseSearchState) {
        if search.query.is_empty() {
            return;
        }
        let point = if search.selection.displayed_line.is_some() {
            search.selection.last_offset.unwrap_or(0)
        } else if matches!(search.direction, SearchDirection::Forward)
            && search.origin.history_pos >= self.history.len()
        {
            state.buffer.as_bytes().len()
        } else {
            0
        };
        state.buffer.set_point(point);
        search.query.clear();
    }

    /// Restore the selected line and scan position before running any
    /// command that leaves incremental search without accepting the line.
    pub(super) fn restore_isearch_line_for_editing(
        &mut self,
        state: &mut EditorState,
        search: &mut ReverseSearchState,
        keep_failed_display: bool,
    ) {
        let keep_match = search.query.is_empty() || keep_search_match(search, true);
        if !search.query.is_empty() {
            if !keep_match && !keep_failed_display {
                state.buffer = LineBuffer::from_bytes(search.origin.line.clone());
            }
            let point = if search.selection.is_draft()
                && (search.scan.exhausted_draft_len.is_some() || search.scan.failed_line.is_some())
            {
                search.scan.point
            } else if search.selection.displayed_line.is_some() {
                self.isearch_terminate_point(state.buffer.as_bytes(), search)
            } else if matches!(search.direction, SearchDirection::Forward)
                && search.origin.history_pos >= self.history.len()
            {
                search.origin.point.min(state.buffer.len_chars())
            } else {
                0
            };
            state.buffer.set_point(point);
        }
        // A retained display still owns the undo list loaded by apply_search_match,
        // even though the failed query no longer has a match index.
        if keep_match {
            self.commit_isearch_cursor(state, search);
        } else {
            state.history_entry_index = search.origin.history_entry_index;
            state.undo = std::mem::take(&mut search.origin.undo);
        }
        save_incremental_search(state, search);
        state.after_non_kill_command();
    }

    // Search previews leave navigation untouched until the user commits
    // the selection. The saved edit lives at the end, not in an entry.
    fn commit_isearch_cursor(&mut self, state: &mut EditorState, search: &mut ReverseSearchState) {
        if let Some(index) = state.history_entry_index {
            if search.origin.history_entry_index.is_none() {
                // Leaving the draft via search bypasses normal navigation.
                // Save both halves together for next-history or a later search.
                let mut cursor = self.history.cursor_state();
                cursor.position = index;
                cursor.pending_edit_restore = false;
                cursor.current_edit = std::mem::take(&mut search.origin.line);
                self.history.restore_cursor_state(cursor);
                state.draft_undo = Some(Box::new(std::mem::take(&mut search.origin.undo)));
            } else {
                self.history.set_pos(index);
            }
        } else if search.selection.is_draft() {
            self.history.set_pos(self.history.len());
            state.draft_undo = None;
        }
    }

    /// Where an accepted search line resumes editing. The recorded offset
    /// names the selected occurrence in the stored match line, so it applies
    /// only when accept established that exact line. A match on the buffer's
    /// own entry keeps its live edit instead; carry the selected occurrence's
    /// rank from the end into that text, falling back to its first occurrence.
    fn isearch_terminate_point(&self, line: &[u8], search: &ReverseSearchState) -> usize {
        let ignore_case = self.flag(BoolVariable::SearchIgnoreCase);
        let locale_lowercase = self.search_locale_lowercase(ignore_case);
        if matches!(search.direction, SearchDirection::Forward) {
            // GNU's forward scan starts at the search's point and advances
            // one occurrence per repeat. Rebase the stored occurrence rank
            // into the live line, then keep only starts the search could
            // actually reach from that point. A failed search has no stored
            // rank and falls back to the line's beginning, as GNU does.
            let rank = search
                .selection
                .displayed_line
                .as_deref()
                .zip(search.selection.last_offset)
                .and_then(|(match_line, match_offset)| {
                    let mut offsets = match_offsets_from_end(
                        match_line,
                        &search.query,
                        ignore_case,
                        locale_lowercase.as_ref(),
                    );
                    offsets.reverse();
                    offsets.iter().position(|&offset| offset == match_offset)
                })
                .unwrap_or(0);
            let mut offsets =
                match_offsets_from_end(line, &search.query, ignore_case, locale_lowercase.as_ref());
            offsets.reverse();
            // The start point belongs to the entry where the search began.
            // Readline 8.3 does not apply it to a match in a newer entry:
            // that occurrence keeps its stored rank (measured with `xaa`).
            return offsets
                .into_iter()
                .filter(|&offset| {
                    search.selection.history_index() != Some(search.origin.history_pos)
                        || offset >= search.origin.point
                })
                .nth(rank)
                .unwrap_or(0);
        }
        if search.selection.displayed_line.as_deref() == Some(line) {
            return search.selection.last_offset.unwrap_or(0);
        }
        // A search that began at or inside the first live occurrence selects
        // that occurrence; later ones were not searchable from that point.
        if let Some(first) = search_bytes_offset(
            line,
            &search.query,
            ignore_case,
            locale_lowercase.as_ref(),
            false,
        ) && search.origin.point < first.saturating_add(search.query.len())
        {
            // GNU's reverse byte scan walks back from the stored point, so
            // the last occurrence that starts at or before it wins. This
            // keeps an overlapping start at the point and falls back to the
            // first occurrence when the point is inside its extent.
            let point = search.origin.point.min(line.len());
            return match_offsets_from_end(
                line,
                &search.query,
                ignore_case,
                locale_lowercase.as_ref(),
            )
            .into_iter()
            .find(|&offset| offset <= point)
            .unwrap_or(first);
        }
        if let (Some(match_offset), Some(match_line)) = (
            search.selection.last_offset,
            search.selection.displayed_line.as_deref(),
        ) && let Some(rank) = match_rank_from_end(
            match_line,
            &search.query,
            match_offset,
            ignore_case,
            locale_lowercase.as_ref(),
        ) && let Some(rebased) = match_offset_at_rank_from_end(
            line,
            &search.query,
            rank,
            ignore_case,
            locale_lowercase.as_ref(),
        ) {
            return rebased;
        }
        search_bytes_offset(
            line,
            &search.query,
            ignore_case,
            locale_lowercase.as_ref(),
            false,
        )
        .unwrap_or(0)
    }

    /// GNU rings for a failing query extension. A forward search also scans
    /// the live line from its start point, so a history match alone is not
    /// enough to consider the extension successful.
    /// A failed query can have skipped a history line shorter than the query's
    /// first UTF-8 character even though the raw byte matcher folds onto it.
    /// GNU's Ctrl-Y then rings once from that candidate's end rather than
    /// taking the ordinary two-bell no-match path. This is limited to the
    /// measured cross-width fold shape.
    fn failed_query_has_short_fold_candidate(&self, search: &ReverseSearchState) -> bool {
        if search.query.is_empty() {
            return false;
        }
        let ignore_case = self.flag(BoolVariable::SearchIgnoreCase);
        let Some(locale_lowercase) = self.search_locale_lowercase(ignore_case) else {
            return false;
        };
        let Ok(query) = std::str::from_utf8(&search.query) else {
            return false;
        };
        let Some(first) = query.chars().next() else {
            return false;
        };
        (0..self.history.len())
            .filter_map(|index| self.history.get(index))
            .any(|entry| {
                entry.line_bytes.len() < first.len_utf8()
                    && search_bytes_offset(
                        &entry.line_bytes,
                        &search.query,
                        ignore_case,
                        Some(&locale_lowercase),
                        false,
                    )
                    .is_some()
            })
    }

    fn search_query_failed(
        &self,
        state: &EditorState,
        search: &ReverseSearchState,
        found: bool,
    ) -> bool {
        if search.query.is_empty() {
            return false;
        }
        if !found {
            return true;
        }
        if !matches!(search.direction, SearchDirection::Forward) {
            return false;
        }
        // The start point belongs to the entry the search began in. A
        // successful match in a different history entry has no relation to
        // that point, so it must stay silent.
        if search.selection.history_index() != Some(search.origin.history_pos) {
            return false;
        }
        let ignore_case = self.flag(BoolVariable::SearchIgnoreCase);
        let locale_lowercase = self.search_locale_lowercase(ignore_case);
        !match_offsets_from_end(
            search
                .selection
                .displayed_line
                .as_deref()
                .unwrap_or_else(|| state.buffer.as_bytes()),
            &search.query,
            ignore_case,
            locale_lowercase.as_ref(),
        )
        .into_iter()
        .any(|offset| offset >= search.origin.point)
    }

    /// Bell count for a search key that leaves the query and selected match
    /// untouched: two for a failed query, one when the match ends at the
    /// line's end, and none for an interior match.
    fn isearch_keep_query_bells(search: &ReverseSearchState) -> usize {
        match search.selection.displayed_line.as_deref() {
            None => 2,
            Some(line)
                if search.selection.last_offset.unwrap_or(0) + search.query.len() == line.len() =>
            {
                1
            }
            Some(_) => 0,
        }
    }

    /// Extend the active query with raw bytes, recomputing the match and
    /// bell just like a search-scoped quoted insert.
    fn append_search_query_bytes(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
    ) -> Result<EditorOutcome, ReadlineError> {
        let Some(mut search) = state.search.reverse_search.take() else {
            return Ok(EditorOutcome::Continue);
        };
        search.query.extend_from_slice(bytes);
        if self.refresh_reverse_search_match(state, &mut search, false) {
            self.ding()?;
        }
        state.search.reverse_search = Some(search);
        state.input.changed_display = true;
        Ok(EditorOutcome::Continue)
    }

    /// Keep a buffered UTF-8 prefix and the byte that cannot complete it in
    /// the query as raw bytes. Abort keys and ESC stay on their own paths
    /// without the stale byte, NUL is ignored, Ctrl-A keeps the
    /// stale bytes query-local, and Ctrl-W/Ctrl-Y discard the stale prefix
    /// while staying in the search; other controls join the query as raw
    /// bytes. This split is measured against Readline 8.3's
    /// incremental-search PTY output.
    fn append_invalid_search_prefix(
        &mut self,
        state: &mut EditorState,
        pending: &[u8],
        byte: u8,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        if matches!(byte, 0x07 | 0x03) {
            return self.handle_reverse_search_single(state, KeyBytes::new(&[byte]), hooks);
        }
        if byte == 0x1b && self.is_isearch_terminator(&[byte]) {
            // ESC ends the search; the stale prefix is not query text.
            // Appending it would poison a matched query and lose the match.
            return self.handle_reverse_search_single(state, KeyBytes::new(&[byte]), hooks);
        }
        if byte == 0x00 {
            return self.append_search_query_bytes(state, pending);
        }
        if byte == 0x01 {
            return self.append_search_query_bytes(state, pending);
        }
        if matches!(byte, 0x17 | 0x19) {
            let bells = state
                .search
                .reverse_search
                .as_ref()
                .map_or(0, Self::isearch_keep_query_bells);
            for _ in 0..bells {
                self.ding()?;
            }
            if bells > 0 {
                state.input.changed_display = true;
            }
            return Ok(EditorOutcome::Continue);
        }
        let mut raw = pending.to_vec();
        raw.push(byte);
        self.append_search_query_bytes(state, &raw)
    }

    fn handle_reverse_search_single(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let bytes = input.as_slice();
        // Search-scoped quoted-insert: a pending quote consumes the next
        // byte literally into the query, even controls/terminators.
        if state.search.quoted_pending {
            state.search.quoted_pending = false;
            // GNU per-keystroke bell (patch 0 Bash 5.3 PTY oracle): each
            // failing emacs incremental query extension rings once.
            // Vi `/`/`?` are non-incremental (separate state) and bell
            // once at execute instead.
            return self.append_search_query_bytes(state, bytes);
        }
        if let Some(translated) = self.translate_meta_input(input) {
            // Keep the Meta sequence atomic for terminator and binding lookup;
            // a pending quote above consumes the raw byte instead.
            return self.handle_reverse_search_single(state, translated.key(), hooks);
        }
        // Incremental searches allow anything bound to quoted-insert to
        // start a quote (CHANGES 8.3 2.i inside the patch 0 baseline).
        if self.is_quoted_insert_binding(bytes) {
            let Some(search) = state.search.reverse_search.take() else {
                return Ok(EditorOutcome::Continue);
            };
            state.search.reverse_search = Some(search);
            state.search.quoted_pending = true;
            return Ok(EditorOutcome::Continue);
        }
        let Some(mut search) = state.search.reverse_search.take() else {
            return Ok(EditorOutcome::Continue);
        };
        // GNU Readline redraws the search display for every key of an
        // incremental search, so the query and the match are drawn as
        // they change.
        state.input.changed_display = true;

        let outcome = match bytes {
            [0] if !self.is_isearch_terminator(bytes) => {
                // An unquoted NUL is ignored while the search stays active,
                // so later printable input extends the query normally.
                state.search.reverse_search = Some(search);
                EditorOutcome::Continue
            }
            bytes if self.is_isearch_terminator(bytes) => {
                state.search.quoted_pending = false;
                // GNU point after terminate-without-execute (patch 0 Bash 5.3
                // PTY oracle): a fresh search keeps the original point;
                // a match leaves point at the match start (`alpha` + C-J +
                // `!` yields `!alpha two`, `two` + C-J + `!` yields
                // `alpha !two`); a non-empty query with no match leaves
                // point at 0, except a forward search started at the end of
                // history keeps the original point (`draft` + C-s + `zzz` +
                // C-J + `!` yields `draft!`, while the same query from a
                // history line yields `!beta`). The history cursor stays on
                // the match so a later `n`/`N` steps past it.
                self.restore_isearch_line_for_editing(state, &mut search, false);
                // Emacs already belled per failed query keystroke.
                EditorOutcome::Continue
            }
            b"\r" | b"\n" => {
                state.search.quoted_pending = false;
                let accepted = accept_search_line(state, &search, true);
                state.buffer = LineBuffer::from_bytes(accepted.clone());
                if keep_search_match(&search, true) {
                    self.commit_isearch_cursor(state, &mut search);
                } else {
                    state.history_entry_index = search.origin.history_entry_index;
                    state.undo = search.origin.undo.clone();
                }
                save_incremental_search(state, &search);
                state.after_non_kill_command();
                EditorOutcome::Accepted(accepted)
            }
            &[0x07] => {
                state.search.quoted_pending = false;
                state.buffer = LineBuffer::from_bytes(search.origin.line.clone());
                state.buffer.set_point(search.origin.point);
                if search.origin.history_entry_index.is_some() {
                    state.original_line = search.origin.line.clone();
                }
                state.history_entry_index = search.origin.history_entry_index;
                state.undo = search.origin.undo.clone();
                state.after_non_kill_command();
                EditorOutcome::Continue
            }
            // Ctrl-W applies to the query, not to the line already selected
            // by the current match: it clears a query without a measured
            // separator (ringing once, and again with no match); with one of
            // those separators it retains the query, keeping the selected
            // line when a later extension fails. Ctrl-U instead ends the
            // search and applies its measured binding rule on the
            // established line. The bell counts below follow measured cases,
            // not a general rubout model.
            &[0x15] => {
                // Ctrl-U ends the search and establishes the selected line.
                // GNU honors a macro/string rebinding here, but a command or
                // named-command rebinding still performs unix-line-discard
                // from the match start; that command rings only when the
                // range is empty, which is the measured negative control.
                state.search.quoted_pending = false;
                self.restore_isearch_line_for_editing(state, &mut search, true);
                return match self.keymap.lookup(self.keymap.current(), bytes).cloned() {
                    Some(binding @ KeyBinding::Macro(_)) => {
                        self.apply_key_binding(state, binding, input, hooks)
                    }
                    _ => self.apply_key_binding(
                        state,
                        KeyBinding::Command(EditCommand::UnixLineDiscard),
                        input,
                        hooks,
                    ),
                };
            }
            &[0x17] => {
                let has_separator = search
                    .query
                    .iter()
                    .copied()
                    .any(Self::isearch_ctrl_w_separator);
                if !has_separator {
                    let no_match = search.selection.displayed_line.is_none();
                    self.clear_isearch_query(state, &mut search);
                    search.feedback.prompt_failed = false;
                    self.ding()?;
                    if no_match {
                        self.ding()?;
                    }
                } else {
                    // Even a retained query that never matched keeps the
                    // displayed line when a later query extension fails.
                    search.feedback.retain_match_on_failure = true;
                    let no_match = search.selection.displayed_line.is_none();
                    let without_trailing_whitespace = search.query.trim_ascii_end();
                    let silent = !no_match
                        && without_trailing_whitespace.len() != search.query.len()
                        && !without_trailing_whitespace
                            .iter()
                            .copied()
                            .any(Self::isearch_ctrl_w_separator);
                    if no_match {
                        // A failed retained query rings twice, the extra bell
                        // matching the single-word no-match case.
                        self.ding()?;
                        self.ding()?;
                    } else if !silent {
                        self.ding()?;
                    }
                }
                state.search.reverse_search = Some(search);
                EditorOutcome::Continue
            }
            // GNU dispatches a macro/string rebinding of Ctrl-Y during the
            // search; command and named-command rebindings keep the measured
            // query-extension path. Only a macro goes back to ordinary
            // binding dispatch here.
            bytes
                if bytes == [0x19]
                    && matches!(
                        self.keymap.lookup(self.keymap.current(), bytes),
                        Some(KeyBinding::Macro(_))
                    ) =>
            {
                state.search.reverse_search = Some(search.clone());
                return self.update_search_with_input(state, search, input, hooks);
            }
            // GNU's Ctrl-Y extends the query with the rest of the displayed
            // line after the last successful match; it does not yank from the
            // kill ring. Without a prior match it leaves the query alone and
            // rings twice. The extension is an ordinary query edit, so a
            // failed re-search rings once and keeps the displayed line.
            &[0x19] => {
                state.search.quoted_pending = false;
                let Some(offset) = search.selection.last_offset else {
                    let short_fold_candidate = self.failed_query_has_short_fold_candidate(&search);
                    state.search.reverse_search = Some(search);
                    self.ding()?;
                    if !short_fold_candidate {
                        self.ding()?;
                    }
                    state.input.changed_display = true;
                    return Ok(EditorOutcome::Continue);
                };
                let line = state.buffer.as_bytes();
                let wstart = offset.saturating_add(search.query.len());
                // A failed query edit that was followed by a restored match
                // still rings for the retained failed line on Ctrl-Y.
                if search.feedback.retain_failed_query_line
                    && search.selection.displayed_line.is_some()
                {
                    self.ding()?;
                }
                if wstart >= line.len() {
                    self.ding()?;
                    if search.query.is_empty() {
                        self.ding()?;
                    }
                } else {
                    let suffix = line[wstart..].to_vec();
                    search.query.extend_from_slice(&suffix);
                }
                if self.refresh_reverse_search_match(state, &mut search, false) {
                    self.ding()?;
                }
                state.search.reverse_search = Some(search);
                EditorOutcome::Continue
            }
            &[0x12] | &[0x13] => {
                let direction = if bytes == [0x12] {
                    SearchDirection::Backward
                } else {
                    SearchDirection::Forward
                };
                return self.repeat_reverse_search(state, search, direction);
            }
            // GNU treats Ctrl-H and DEL alike inside a search: both remove
            // the last query character and recompute the match. Neither
            // restores the original line when the shortened query has no
            // match; Enter keeps the displayed line. A failed deletion rings
            // once, with another bell when the shortened query is empty and
            // a third when the query was already empty.
            &[0x08] | &[0x7f] => {
                let was_empty = search.query.is_empty();
                let cut = last_search_query_character_start(&search.query);
                if cut == 0 {
                    self.clear_isearch_query(state, &mut search);
                } else {
                    search.query.truncate(cut);
                }
                // A deletion keeps the reached search position, like an
                // ordinary query extension: a shortened query that matches
                // the displayed entry must not jump back to the cursor entry.
                self.refresh_reverse_search_match(state, &mut search, false);
                if search.selection.displayed_line.is_none() {
                    self.ding()?;
                    if search.query.is_empty() {
                        self.ding()?;
                    }
                    if was_empty {
                        self.ding()?;
                    }
                }
                state.search.reverse_search = Some(search);
                EditorOutcome::Continue
            }
            _ => return self.update_search_with_input(state, search, input, hooks),
        };
        Ok(outcome)
    }

    fn update_search_with_input(
        &mut self,
        state: &mut EditorState,
        mut search: ReverseSearchState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let bytes = input.as_slice();
        // In a non-UTF-8 C/POSIX raw-meta configuration, a high-bit byte
        // leaves search and is dispatched as ordinary input, not added to
        // the query. An opted-in UTF-8 byte-I/O backend overrides the process
        // locale here. Pending quoted input was already consumed by
        // handle_reverse_search_single.
        let raw_meta = !self.variables.utf8_locale()
            && matches!(self.variables.lc_ctype(), Some("C" | "POSIX"))
            && !self.flag(BoolVariable::ConvertMeta)
            && self.flag(BoolVariable::InputMeta)
            && bytes.first().is_some_and(|byte| byte & 0x80 != 0);
        // GNU incremental search appends printable input to the query even
        // when the active keymap binds it: only controls/escape sequences
        // terminate and execute. Bypass the keymap for chunks without
        // ASCII controls.
        if !raw_meta && !bytes.is_empty() && !bytes.iter().any(|byte| byte.is_ascii_control()) {
            let input = bytes.to_vec();
            search.query.extend(input);
            if self.refresh_reverse_search_match(state, &mut search, false) {
                self.ding()?;
            }
            state.search.reverse_search = Some(search);
            return Ok(EditorOutcome::Continue);
        }
        let command_binding = self
            .keymap
            .lookup(self.keymap.current(), bytes)
            .filter(|binding| !matches!(binding, KeyBinding::Command(EditCommand::SelfInsert)))
            .cloned();
        // A key invoking a search command while a search is active repeats
        // (switching direction) instead of accepting and restarting.
        let repeat_direction = match &command_binding {
            Some(KeyBinding::Command(EditCommand::ReverseSearchHistory)) => {
                Some(SearchDirection::Backward)
            }
            Some(KeyBinding::NamedCommand(name)) if name == "forward-search-history" => {
                Some(SearchDirection::Forward)
            }
            _ => None,
        };
        if !raw_meta && let Some(direction) = repeat_direction {
            return self.repeat_reverse_search(state, search, direction);
        }
        if raw_meta
            || command_binding.is_some()
            || self.keymap.has_prefix(self.keymap.current(), bytes)
        {
            // The draft is already live. Like Ctrl-J, resume at the scan
            // point on exhaustion, not at the last successful occurrence.
            if search.query.is_empty() || search.selection.is_draft() {
                self.restore_isearch_line_for_editing(state, &mut search, false);
            } else {
                // On stored entries an ordinary command, unlike a
                // terminator, does not accept a retained failed query.
                let accepted = accept_search_line(state, &search, false);
                state.buffer = LineBuffer::from_bytes(accepted);
                if let Some(line) = &search.selection.displayed_line {
                    let point = search
                        .selection
                        .last_offset
                        .filter(|_| line == state.buffer.as_bytes())
                        .unwrap_or_else(|| {
                            self.isearch_terminate_point(state.buffer.as_bytes(), &search)
                        });
                    state.buffer.set_point(point);
                    self.commit_isearch_cursor(state, &mut search);
                } else {
                    state.history_entry_index = search.origin.history_entry_index;
                    state.undo = search.origin.undo.clone();
                }
                save_incremental_search(state, &search);
                state.after_non_kill_command();
            }
            if let Some(binding) = command_binding {
                return self.apply_key_binding(state, binding, input, hooks);
            }
            return self.handle_key_bytes(state, input, hooks);
        }
        // Fragmentation-invariant: keep ASCII non-controls even when the
        // chunk as a whole is invalid UTF-8, matching split reads.
        let input = bytes
            .iter()
            .copied()
            .filter(|byte| !byte.is_ascii_control())
            .collect::<Vec<_>>();
        if !input.is_empty() {
            search.query.extend(input);
            if self.refresh_reverse_search_match(state, &mut search, false) {
                self.ding()?;
            }
        }
        state.search.reverse_search = Some(search);
        Ok(EditorOutcome::Continue)
    }

    fn is_quoted_insert_binding(&self, bytes: &[u8]) -> bool {
        matches!(
            self.keymap.lookup(self.keymap.current(), bytes),
            Some(KeyBinding::Command(EditCommand::QuotedInsert))
        )
    }

    /// Repeat an active incremental search, switching direction.
    ///
    /// GNU repeats (rather than accepts and restarts) when the key invokes
    /// a search command while a search is active. A repeat with an empty
    /// query recalls the previous completed incremental search; with no match index the
    /// recalled query searches inclusively from the cursor like a fresh
    /// search, and a repeat with no further match keeps the line and bells.
    pub(crate) fn repeat_reverse_search(
        &mut self,
        state: &mut EditorState,
        mut search: ReverseSearchState,
        direction: SearchDirection,
    ) -> Result<EditorOutcome, ReadlineError> {
        // A repeat that switches direction keeps the current occurrence when
        // a match is displayed: GNU's case -2 only flips the direction and
        // re-checks the query at the unchanged sline_index, so a successful
        // match re-matches there and GNU stays silent without advancing in
        // line or stepping into history (Bash 5.3 PTY oracle and GNU 8.3
        // isearch.c). That holds for a match on the unsaved line and for a
        // stored history entry alike. A failed search (no displayed match,
        // failed_search_line set) instead re-searches and rings, handled below.
        let switched = !matches!(
            (&search.direction, &direction),
            (SearchDirection::Forward, SearchDirection::Forward)
                | (SearchDirection::Backward, SearchDirection::Backward)
        );
        // GNU's search loop fails immediately when the query is empty
        // (`search_string_index == 0`), so a direction switch that re-searches
        // rings exactly once (Bash 5.3 PTY oracle, GNU 8.3 `isearch.c`).
        if switched && search.query.is_empty() {
            self.ding()?;
        }
        let stale_draft = search.selection.is_draft()
            && search.origin.history_entry_index.is_some()
            && search.scan.failed_line.is_some();
        // A forward query edit can ring a bell per byte yet leave a
        // `match_line` displayed when the scan falls back to the cursor
        // entry: no occurrence starts at or after `original_point`, but no
        // newer entry matches either, so the cursor line stays shown. GNU
        // still treats that query as failed, and case -2 re-searches to an
        // older entry instead of keeping the displayed line. Measure this
        // on the pre-switch direction: search_query_failed only reports the
        // forward case. A genuine match (including one in a newer entry) is
        // silent and keeps the match (Bash 5.3 / Readline 8.3 PTY oracle).
        let forward_query_failed = self.search_query_failed(state, &search, true);
        // A failed backward repeat leaves GNU's `sline` on the matched entry
        // only when no older history line was examined, which happens exactly
        // when the match is the oldest entry. Case -2 then re-matches there and
        // keeps it. Once older lines were examined, `sline` is left on the
        // exhausted oldest line and the switch re-searches forward from there.
        let failed_repeat_at_oldest = search.scan.failed_line.is_some()
            && matches!(search.direction, SearchDirection::Backward)
            && search.selection.history_index() == Some(0);
        let has_live_match = search.selection.displayed_line.is_some()
            && (search.scan.failed_line.is_none()
                || search.selection.survived_switch
                || failed_repeat_at_oldest)
            && (search.selection.survived_switch || !forward_query_failed);
        search.direction = direction;
        if switched && !stale_draft && (search.selection.is_draft() || has_live_match) {
            search.selection.survived_switch = true;
            if search.query.is_empty()
                && let Some(previous) = state.search.last_incremental_search.clone()
            {
                search.query = previous;
            }
            self.apply_search_match(state, &search);
            state.search.reverse_search = Some(search);
            return Ok(EditorOutcome::Continue);
        }
        if switched && !stale_draft && search.selection.is_draft() {
            search.selection.location = None;
        }
        if search.query.is_empty()
            && let Some(previous) = state.search.last_incremental_search.clone()
        {
            search.query = previous;
        }
        // With no previous query to recall, a same-direction repeat is a
        // no-op: keep either the fresh prompt or the failure left by DEL.
        // A direction switch still searches and fails on the empty query.
        if !switched && search.query.is_empty() {
            state.search.reverse_search = Some(search);
            return Ok(EditorOutcome::Continue);
        }
        // A failed search leaves GNU's `sline` at the exhausted line with
        // `sline_index` clamped to its end. Repeating cannot advance that
        // index, so GNU rings before the re-search fails and rings again for
        // the failure. Capture this before the re-search clears the marker.
        let prior_failure = search
            .scan
            .failed_line
            .as_ref()
            .is_some_and(|line| !stale_draft || search.scan.point >= line.len());
        if self.refresh_reverse_search_match(state, &mut search, !(switched && stale_draft))
            && !search.query.is_empty()
        {
            self.ding()?;
            if matches!(search.direction, SearchDirection::Forward) {
                // A failed forward repeat from an unsaved current line rings
                // twice, unless the previous match was in that line and ran
                // out of in-line occurrences (Bash 5.3 PTY oracle). A repeat
                // after any failed search also cannot advance, so it rings
                // twice (GNU 8.3 PTY oracle). GNU's case -2 (a direction
                // switch) has no in-line advance check at all, so neither
                // extra bell applies there: only the failed re-search bell
                // rings, from a stored cursor or an unsaved line alike
                // (GNU 8.3 source and paired PTY oracle).
                let unsaved_line = search.origin.history_entry_index.is_none()
                    && search.origin.history_pos >= self.history.len()
                    && !search.selection.is_draft();
                if (unsaved_line || prior_failure) && !switched {
                    self.ding()?;
                }
            }
        }
        state.search.reverse_search = Some(search);
        Ok(EditorOutcome::Continue)
    }

    fn apply_search_match(&mut self, state: &mut EditorState, search: &ReverseSearchState) -> bool {
        if let Some(line) = &search.selection.displayed_line {
            if search.selection.is_draft()
                && state.history_entry_index.is_none()
                && state.buffer.as_bytes() == line
            {
                return true;
            }
            self.replace_from_history_at(state, search.selection.history_index(), line);
            if search.selection.is_draft() {
                state.undo = if search.origin.history_entry_index.is_none() {
                    search.origin.undo.clone()
                } else {
                    state.draft_undo.as_deref().cloned().unwrap_or_default()
                };
            }
            true
        } else {
            false
        }
    }

    pub(super) fn handle_non_incremental_search(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        if bytes.len() > 1 {
            let mut pos = 0;
            while pos < bytes.len() {
                if state.search.non_incremental_search.is_none() {
                    return self.handle_bytes(state, &bytes[pos..], hooks);
                }
                if state.search.quoted_pending {
                    let single = [bytes[pos]];
                    let outcome = self.handle_non_incremental_single(state, &single)?;
                    if !matches!(outcome, EditorOutcome::Continue) {
                        return Ok(outcome);
                    }
                    pos += 1;
                    continue;
                }
                let single = [bytes[pos]];
                let outcome = self.handle_non_incremental_single(state, &single)?;
                if !matches!(outcome, EditorOutcome::Continue) {
                    return Ok(outcome);
                }
                pos += 1;
            }
            return Ok(EditorOutcome::Continue);
        }
        self.handle_non_incremental_single(state, bytes)
    }

    fn handle_non_incremental_single(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
    ) -> Result<EditorOutcome, ReadlineError> {
        // Search-scoped quote: consume the next byte literally.
        if state.search.quoted_pending {
            state.search.quoted_pending = false;
            let Some(mut search) = state.search.non_incremental_search.take() else {
                return Ok(EditorOutcome::Continue);
            };
            search.query.extend_from_slice(bytes);
            state.search.non_incremental_search = Some(search);
            state.input.changed_display = true;
            return Ok(EditorOutcome::Continue);
        }
        // Non-incremental searches quote only ^V/^Q (CHANGES 8.3 2.i:
        // "in the former case" = incremental allows any binding).
        if matches!(bytes, [0x16] | [0x11]) {
            let Some(search) = state.search.non_incremental_search.take() else {
                return Ok(EditorOutcome::Continue);
            };
            state.search.non_incremental_search = Some(search);
            state.search.quoted_pending = true;
            return Ok(EditorOutcome::Continue);
        }
        let Some(search) = state.search.non_incremental_search.take() else {
            return Ok(EditorOutcome::Continue);
        };
        // The query is drawn in the search prompt, and the match replaces
        // the line when the search executes, so every key redraws.
        state.input.changed_display = true;
        match bytes {
            b"\r" | b"\n" => {
                state.search.quoted_pending = false;
                let query = if search.query.is_empty() {
                    state
                        .search
                        .last_non_incremental_search
                        .clone()
                        .unwrap_or_default()
                } else {
                    search.query.clone()
                };
                // GNU bells once on empty or failed execute (patch 0 Bash
                // 5.3 PTY oracle: `:`, `/`, `?` with `zzz` or empty all
                // bell and clear back to the original line).
                if query.is_empty() {
                    self.ding()?;
                    state.after_non_kill_command();
                    return Ok(EditorOutcome::Continue);
                }
                // GNU vi `/` and `?` searches remain case-sensitive even
                // when `search-ignore-case` is on (Bash 5.3 PTY oracle).
                let ignore_case = !search.vi && self.flag(BoolVariable::SearchIgnoreCase);
                // Vi skips the history cursor like the incremental
                // cursor-skip oracle: backward covers
                // entries[..original_pos] and forward covers
                // entries[original_pos + 1..], so a matching cursor finds
                // its neighbor. Emacs stays inclusive via the shared
                // history search in both directions.
                let found = if search.vi {
                    match search.direction {
                        SearchDirection::Backward => {
                            let end = search.original_history_pos.min(self.history.len());
                            search_history_backward(
                                &self.history,
                                &query,
                                Some(end),
                                ignore_case,
                                None,
                            )
                        }
                        SearchDirection::Forward => {
                            let start = search
                                .original_history_pos
                                .saturating_add(1)
                                .min(self.history.len());
                            search_history_forward_from(
                                &self.history,
                                &query,
                                start,
                                ignore_case,
                                None,
                            )
                        }
                    }
                } else {
                    let direction = match search.direction {
                        SearchDirection::Backward => HistoryDirection::Previous,
                        SearchDirection::Forward => HistoryDirection::Next,
                    };
                    let locale_lowercase = self.search_locale_lowercase(ignore_case);
                    history_search_with_locale(
                        &mut self.history,
                        &query,
                        direction,
                        ignore_case,
                        locale_lowercase.as_ref(),
                    )
                    .map(|found| (found.entry_index, found.line_bytes.clone()))
                };
                let found_index = found.as_ref().map(|(index, _)| *index);
                if let Some((index, line)) = found {
                    // GNU leaves the history cursor on the accepted match, so
                    // the next navigation starts from there.
                    self.history.set_pos(index);
                    self.replace_from_history_at(state, Some(index), &line);
                } else {
                    self.history.set_pos(search.original_history_pos);
                    self.ding()?;
                }
                state.search.last_non_incremental_search = Some(query);
                state.search.last_non_incremental_search_direction = Some(search.direction);
                state.search.last_non_incremental_search_match_index = found_index;
                state.after_non_kill_command();
                Ok(EditorOutcome::Continue)
            }
            &[0x07] => {
                state.search.quoted_pending = false;
                state.buffer = LineBuffer::from_bytes(search.original_line.clone());
                state.history_entry_index = search.original_history_entry_index;
                state.undo = search.original_undo.clone();
                self.history.set_pos(search.original_history_pos);
                // GNU rings on a non-incremental abort; incremental search
                // stays quiet.
                self.ding()?;
                state.after_non_kill_command();
                Ok(EditorOutcome::Continue)
            }
            &[0x1b] if search.vi => {
                // GNU vi non-incremental search treats ESC as query text, not
                // an abort key: a history entry containing ESC is matchable.
                let mut search = search;
                search.query.extend_from_slice(bytes);
                state.search.non_incremental_search = Some(search);
                state.input.changed_display = true;
                Ok(EditorOutcome::Continue)
            }
            &[0x1b] => {
                state.search.quoted_pending = false;
                state.buffer = LineBuffer::from_bytes(search.original_line.clone());
                state.history_entry_index = search.original_history_entry_index;
                state.undo = search.original_undo.clone();
                self.history.set_pos(search.original_history_pos);
                self.ding()?;
                state.after_non_kill_command();
                Ok(EditorOutcome::Continue)
            }
            &[0x08] | &[0x7f] => {
                let mut search = search;
                let cut = last_search_query_character_start(&search.query);
                search.query.truncate(cut);
                state.search.non_incremental_search = Some(search);
                Ok(EditorOutcome::Continue)
            }
            _ => {
                // Fragmentation-invariant: keep ASCII non-controls even for
                // invalid chunks, matching split reads.
                let mut search = search;
                search.query.extend(
                    bytes
                        .iter()
                        .copied()
                        .filter(|byte| !byte.is_ascii_control()),
                );
                state.search.non_incremental_search = Some(search);
                Ok(EditorOutcome::Continue)
            }
        }
    }
}

fn last_search_query_character_start(query: &[u8]) -> usize {
    std::str::from_utf8(query)
        .ok()
        .and_then(|query| query.char_indices().next_back().map(|(index, _)| index))
        .unwrap_or_else(|| query.len().saturating_sub(1))
}

fn keep_search_match(search: &ReverseSearchState, keep_failed_query: bool) -> bool {
    search.selection.displayed_line.is_some()
        || search.feedback.retain_match_on_failure
        || (keep_failed_query && search.feedback.retain_failed_query_line)
}

fn accept_search_line(
    state: &EditorState,
    search: &ReverseSearchState,
    keep_failed_query: bool,
) -> Vec<u8> {
    if keep_search_match(search, keep_failed_query) {
        // A match on the buffer's own entry preserves its live edit, which
        // may be newer than the line stored in the search result. A failed
        // query extension likewise keeps the displayed line on accept;
        // Ctrl-G still restores the original line.
        state.buffer.as_bytes().to_vec()
    } else {
        search.origin.line.clone()
    }
}

fn save_incremental_search(state: &mut EditorState, search: &ReverseSearchState) {
    state.search.last_incremental_search = (!search.query.is_empty()).then(|| search.query.clone());
    state.search.last_incremental_search_direction = Some(search.direction);
}
