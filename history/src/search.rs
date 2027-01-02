use super::*;

impl History {
    /// Search prefix backward bytes.
    pub fn search_prefix_backward_bytes(
        &mut self,
        prefix: &[u8],
        current: Vec<u8>,
    ) -> Option<Vec<u8>> {
        self.search_prefix_backward_bytes_with_case(prefix, current, false)
    }

    /// Search prefix backward bytes with optional ASCII-only case-insensitive matching.
    pub fn search_prefix_backward_bytes_with_case(
        &mut self,
        prefix: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        self.search_backward_matching(current, Some(prefix), |line| {
            starts_with_bytes(line, prefix, ignore_case)
        })
    }

    /// Search backward from the cursor for an entry matching `matches`.
    ///
    /// The positioned entry is excluded. Starting at the unsaved line saves
    /// `current` as the draft, and the cursor moves only on a match.
    fn search_backward_matching(
        &mut self,
        current: Vec<u8>,
        prefilter: Option<&[u8]>,
        matches: impl Fn(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        if self.offset_beyond_end() || self.entries.is_empty() {
            return None;
        }
        if self.cursor.is_none() {
            self.current_edit = current;
        }
        let start = self.cursor.unwrap_or(self.entries.len());
        let prefilter_mask = prefilter
            .filter(|needle| needle.len() > 1)
            .map(byte_bigram_mask);
        let found = self
            .entries
            .range(..start)
            .enumerate()
            .rposition(|(index, entry)| {
                prefilter_mask.is_none_or(|mask| self.search_masks[index] & mask == mask)
                    && matches(&entry.line_bytes)
            })?;
        self.cursor = Some(found);
        Some(self.entries[found].line_bytes.clone())
    }

    /// Search prefix forward bytes.
    pub fn search_prefix_forward_bytes(&mut self, prefix: &[u8]) -> Option<Vec<u8>> {
        self.search_prefix_forward_bytes_with_case(prefix, false)
    }

    /// Search prefix forward bytes with optional ASCII-only case-insensitive matching.
    pub fn search_prefix_forward_bytes_with_case(
        &mut self,
        prefix: &[u8],
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        if self.offset_beyond_end() {
            return None;
        }
        let cursor = self.cursor?;
        let start = cursor + 1;
        let prefilter = prefix.len() > 1;
        let prefix_mask = if prefilter {
            byte_bigram_mask(prefix)
        } else {
            0
        };

        let found = self
            .entries
            .range(start..)
            .enumerate()
            .find_map(|(offset, entry)| {
                let index = start + offset;
                if prefilter && self.search_masks[index] & prefix_mask != prefix_mask {
                    return None;
                }
                starts_with_bytes(&entry.line_bytes, prefix, ignore_case).then_some(index)
            });
        if let Some(found) = found {
            self.cursor = Some(found);
            return Some(self.entries[found].line_bytes.clone());
        }

        // A failed forward search from the newest entry returns to the saved
        // current edit (Bash 5.3 PTY: `alp` backward to `alpha two`, forward
        // past the newest match restores `alp`); from an older entry it
        // preserves the current line (cross-case fixtures stay at the typed
        // prefix instead of reverting to a stale saved edit).
        if start >= self.entries.len() {
            self.cursor = None;
            return Some(self.current_edit.clone());
        }
        None
    }

    /// Search containing backward index bytes.
    pub fn search_containing_backward_index_bytes(
        &self,
        needle: &[u8],
        before: Option<usize>,
    ) -> Option<(usize, Vec<u8>)> {
        if needle.is_empty() {
            return None;
        }
        let end = before.unwrap_or(self.entries.len()).min(self.entries.len());
        let prefilter = needle.len() > 1;
        let needle_mask = if prefilter {
            byte_bigram_mask(needle)
        } else {
            0
        };
        self.entries
            .range(..end)
            .enumerate()
            .rev()
            .find_map(|(index, entry)| {
                if prefilter && self.search_masks[index] & needle_mask != needle_mask {
                    return None;
                }
                find_bytes(&entry.line_bytes, needle).map(|_| (index, entry.line_bytes.clone()))
            })
    }

    /// Search forward for a containing byte substring, exclusive of `after`.
    /// `None` starts at index zero; indexes at or beyond the last entry yield
    /// no match.
    pub fn search_containing_forward_index_bytes(
        &self,
        needle: &[u8],
        after: Option<usize>,
    ) -> Option<(usize, Vec<u8>)> {
        if needle.is_empty() {
            return None;
        }
        let start = after
            .map(|idx| idx.saturating_add(1))
            .unwrap_or(0)
            .min(self.entries.len());
        let prefilter = needle.len() > 1;
        let needle_mask = if prefilter {
            byte_bigram_mask(needle)
        } else {
            0
        };
        self.entries
            .range(start..)
            .enumerate()
            .find_map(|(offset, entry)| {
                let index = start + offset;
                if prefilter && self.search_masks[index] & needle_mask != needle_mask {
                    return None;
                }
                find_bytes(&entry.line_bytes, needle).map(|_| (index, entry.line_bytes.clone()))
            })
    }

    /// Search history using the complete byte-slice needle.
    ///
    /// Embedded NUL bytes are ordinary needle bytes, not string terminators.
    /// For the pinned GNU History 8.3 `alpha\0suffix` fixture, GNU searches
    /// the prefix `alpha`. Callers needing that observed C-string behavior can
    /// pass `needle.split(|byte| *byte == 0).next().unwrap_or(needle)` as the
    /// query. This is fixture-scoped; the Rust API remains byte-slice based.
    pub fn history_search_bytes(
        &mut self,
        needle: &[u8],
        direction: HistoryDirection,
    ) -> Option<HistorySearchMatch> {
        self.history_search_bytes_with_case(needle, direction, false)
    }

    /// Search history using the complete byte-slice needle, optionally matching
    /// ASCII case-insensitively. Embedded NUL bytes are ordinary needle bytes,
    /// not string terminators. See [`Self::history_search_bytes`] for the
    /// pinned GNU C-string query fixture and its caller-side prefix workaround.
    ///
    /// Like GNU `history_search`, the positioned entry is included in both
    /// directions; repeat commands express their step-past policy at their
    /// own call sites instead.
    pub fn history_search_bytes_with_case(
        &mut self,
        needle: &[u8],
        direction: HistoryDirection,
        ignore_case: bool,
    ) -> Option<HistorySearchMatch> {
        if self.offset_beyond_end() {
            return None;
        }
        let start = self.where_history();
        let found =
            self.search_from_pos_bytes_with_case(needle, direction, start, false, ignore_case)?;
        self.cursor = Some(found.entry_index);
        Some(found)
    }

    /// History search prefix.
    pub fn history_search_prefix(
        &mut self,
        prefix: &str,
        direction: HistoryDirection,
    ) -> Option<HistorySearchMatch> {
        self.history_search_prefix_bytes(prefix.as_bytes(), direction)
    }

    /// Search history by a byte prefix.
    ///
    /// This is the byte-oriented form of [`Self::history_search_prefix`]; the
    /// prefix may contain invalid UTF-8. Matching and cursor behavior are
    /// otherwise identical.
    pub fn history_search_prefix_bytes(
        &mut self,
        prefix: &[u8],
        direction: HistoryDirection,
    ) -> Option<HistorySearchMatch> {
        if self.offset_beyond_end() {
            return None;
        }
        let start = self.where_history();
        let found = self.search_from_pos_bytes(prefix, direction, start, true)?;
        self.cursor = Some(found.entry_index);
        Some(found)
    }

    /// Search from a zero-based history position, including that entry, without
    /// moving the current cursor. A one-past-end position searches backward
    /// from the newest entry and has no forward entries. Positions beyond the
    /// history end fall back to the current cursor, matching GNU History. If
    /// that cursor is beyond the end, the fallback returns `None`.
    pub fn history_search_pos(
        &self,
        needle: &str,
        direction: HistoryDirection,
        pos: usize,
    ) -> Option<HistorySearchMatch> {
        self.history_search_pos_bytes(needle.as_bytes(), direction, pos)
    }

    /// Search from a zero-based history position using a byte needle.
    ///
    /// This is the byte-oriented form of [`Self::history_search_pos`]; the
    /// needle may contain invalid UTF-8. The search still includes the entry at
    /// `pos` and does not move the cursor.
    pub fn history_search_pos_bytes(
        &self,
        needle: &[u8],
        direction: HistoryDirection,
        pos: usize,
    ) -> Option<HistorySearchMatch> {
        let start = if pos > self.entries.len() {
            if self.offset_beyond_end() {
                return None;
            }
            self.where_history()
        } else {
            pos
        };
        self.search_from_pos_bytes(needle, direction, start, false)
    }

    pub(super) fn search_from_pos_bytes(
        &self,
        needle: &[u8],
        direction: HistoryDirection,
        pos: usize,
        anchored: bool,
    ) -> Option<HistorySearchMatch> {
        self.search_from_pos_bytes_with_case(needle, direction, pos, anchored, false)
    }

    pub(super) fn search_from_pos_bytes_with_case(
        &self,
        needle: &[u8],
        direction: HistoryDirection,
        pos: usize,
        anchored: bool,
        ignore_case: bool,
    ) -> Option<HistorySearchMatch> {
        if needle.is_empty() || self.entries.is_empty() {
            return None;
        }
        let prefilter = !anchored && needle.len() > 1;
        let needle_mask = if prefilter {
            byte_bigram_mask(needle)
        } else {
            0
        };
        match direction {
            HistoryDirection::Previous => {
                let end = pos.min(self.entries.len().saturating_sub(1));
                let finder = memchr::memmem::FinderRev::new(needle);
                self.entries
                    .range(..=end)
                    .enumerate()
                    .rev()
                    .find_map(|(idx, entry)| {
                        if prefilter && self.search_masks[idx] & needle_mask != needle_mask {
                            return None;
                        }
                        let byte_offset = if anchored {
                            starts_with_bytes(&entry.line_bytes, needle, ignore_case).then_some(0)
                        } else if ignore_case {
                            rfind_bytes_with_case(&entry.line_bytes, needle, ignore_case)
                        } else {
                            // GNU scans backwards from the end of the line,
                            // so the offset is the last occurrence.
                            finder.rfind(&entry.line_bytes)
                        }?;
                        Some(HistorySearchMatch {
                            entry_index: idx,
                            byte_offset,
                            line_bytes: entry.line_bytes.clone(),
                        })
                    })
            }
            HistoryDirection::Next => {
                let start = pos.min(self.entries.len());
                self.entries
                    .range(start..)
                    .enumerate()
                    .find_map(|(offset, entry)| {
                        let index = start + offset;
                        if prefilter && self.search_masks[index] & needle_mask != needle_mask {
                            return None;
                        }
                        let byte_offset = if anchored {
                            starts_with_bytes(&entry.line_bytes, needle, ignore_case).then_some(0)
                        } else {
                            find_bytes_with_case(&entry.line_bytes, needle, ignore_case)
                        }?;
                        Some(HistorySearchMatch {
                            entry_index: index,
                            byte_offset,
                            line_bytes: entry.line_bytes.clone(),
                        })
                    })
            }
        }
    }

    /// Search containing forward from cursor bytes without wrapping at history end.
    pub fn search_containing_forward_from_cursor_bytes(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
    ) -> Option<Vec<u8>> {
        self.search_containing_forward_from_cursor_bytes_with_case(needle, current, false)
    }

    /// Search containing forward from cursor bytes with optional ASCII-only case-insensitive matching.
    pub fn search_containing_forward_from_cursor_bytes_with_case(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        if self.offset_beyond_end() {
            return None;
        }
        if self.entries.is_empty() {
            return None;
        }
        if self.cursor.is_none() {
            self.current_edit = current;
            return None;
        }
        let start = self.cursor?;
        let current_matches =
            find_bytes_with_case(&self.entries[start].line_bytes, needle, ignore_case).is_some();
        let first = start + usize::from(current_matches);
        let prefilter = needle.len() > 1;
        let needle_mask = if prefilter {
            byte_bigram_mask(needle)
        } else {
            0
        };
        let found = self
            .entries
            .range(first..)
            .enumerate()
            .find_map(|(offset, entry)| {
                let index = first + offset;
                if prefilter && self.search_masks[index] & needle_mask != needle_mask {
                    return None;
                }
                find_bytes_with_case(&entry.line_bytes, needle, ignore_case).map(|_| index)
            })?;
        self.cursor = Some(found);
        Some(self.entries[found].line_bytes.clone())
    }

    /// Search containing backward from cursor bytes.
    pub fn search_containing_backward_from_cursor_bytes(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
    ) -> Option<Vec<u8>> {
        self.search_containing_backward_from_cursor_bytes_with_case(needle, current, false)
    }

    /// Search containing backward from cursor bytes with optional ASCII-only case-insensitive matching.
    pub fn search_containing_backward_from_cursor_bytes_with_case(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        self.search_backward_matching(current, Some(needle), |line| {
            find_bytes_with_case(line, needle, ignore_case).is_some()
        })
    }
}
