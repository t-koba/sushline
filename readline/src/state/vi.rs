use std::collections::BTreeMap;
use std::sync::Arc;

use super::EditorState;

/// Dot replays the command and exit keys, never the inserted bytes as keys.
#[derive(Debug, Clone, Default)]
pub(crate) struct ViChange {
    pub(crate) keys: Vec<u8>,
    pub(crate) text: Vec<u8>,
    /// Disjoint inserted byte ranges in buffer coordinates. Their text is
    /// kept in buffer order so correction removes the matching inserted bytes.
    text_ranges: Vec<InsertedRange>,
    pub(crate) exit: Vec<u8>,
    /// Printable replace steps, excluding quoted insertions and paste.
    pub(crate) overwrite_units: usize,
    /// Added and restored units keyed by the undo entry that changed them.
    /// Popping that entry reverses its contribution to the replay span.
    pub(crate) overwrite_deltas: Vec<(usize, usize, usize)>,
    /// Undo-stack depth when this insert change began. The repeated text is
    /// derived at finish by folding the entries committed since this depth,
    /// the same source the initial-insert path folds.
    pub(crate) undo_depth: usize,
    /// `(undo entry index, buffer start, len)` spans a replace-mode
    /// backspace restored to pre-session bytes. Folding excludes those
    /// inserted bytes: they are originals coming back, not session text.
    /// A pending operator deletion joins the first typed entry at
    /// `undo_depth`, so begin must not commit it away.
    pub(crate) restored: Vec<(usize, usize, usize)>,
}

#[derive(Debug, Clone)]
struct InsertedRange {
    start: usize,
    len: usize,
}

impl ViChange {
    pub(crate) fn initial_insert(text: Vec<u8>) -> Self {
        Self {
            keys: vec![b'i'],
            text,
            ..Self::default()
        }
    }

    /// Add bytes at their current buffer offset, keeping repeated text in
    /// buffer order even when one insert session edits disjoint line regions.
    pub(crate) fn insert_text(&mut self, start: usize, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let len = bytes.len();
        let index = self
            .text_ranges
            .partition_point(|range| range.start + range.len <= start);
        let inside = self
            .text_ranges
            .get(index)
            .is_some_and(|range| range.start < start && start < range.start + range.len);
        let text_index = self.text_ranges[..index]
            .iter()
            .map(|range| range.len)
            .sum::<usize>()
            + if inside {
                start - self.text_ranges[index].start
            } else {
                0
            };

        if inside {
            self.text_ranges[index].len += len;
        } else {
            self.text_ranges.insert(index, InsertedRange { start, len });
        }
        for range in self.text_ranges.iter_mut().skip(index + 1) {
            range.start += len;
        }
        self.text
            .splice(text_index..text_index, bytes.iter().copied());
        self.merge_adjacent_ranges();
    }

    /// Remove the deleted buffer span from every inserted range it overlaps,
    /// shifting later ranges and preserving disjoint ranges on either side.
    pub(crate) fn remove_text(&mut self, start: usize, len: usize) {
        if len == 0 {
            return;
        }
        let deleted_end = start.saturating_add(len);
        let mut next_text = Vec::with_capacity(self.text.len());
        let mut next_ranges = Vec::with_capacity(self.text_ranges.len());
        let mut text_offset = 0;
        for range in &self.text_ranges {
            let range_end = range.start + range.len;
            if range_end <= start {
                Self::push_range(
                    &mut next_ranges,
                    &mut next_text,
                    range.start,
                    &self.text[text_offset..text_offset + range.len],
                );
            } else if range.start >= deleted_end {
                Self::push_range(
                    &mut next_ranges,
                    &mut next_text,
                    range.start - len,
                    &self.text[text_offset..text_offset + range.len],
                );
            } else {
                let prefix_len = start.saturating_sub(range.start).min(range.len);
                if prefix_len != 0 {
                    Self::push_range(
                        &mut next_ranges,
                        &mut next_text,
                        range.start,
                        &self.text[text_offset..text_offset + prefix_len],
                    );
                }
                let suffix_start = deleted_end.max(range.start).min(range_end);
                let suffix_len = range_end - suffix_start;
                if suffix_len != 0 {
                    let from = text_offset + suffix_start - range.start;
                    Self::push_range(
                        &mut next_ranges,
                        &mut next_text,
                        suffix_start - len,
                        &self.text[from..from + suffix_len],
                    );
                }
            }
            text_offset += range.len;
        }
        self.text = next_text;
        self.text_ranges = next_ranges;
    }

    fn push_range(ranges: &mut Vec<InsertedRange>, text: &mut Vec<u8>, start: usize, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Some(last) = ranges.last_mut()
            && last.start + last.len == start
        {
            last.len += bytes.len();
        } else {
            ranges.push(InsertedRange {
                start,
                len: bytes.len(),
            });
        }
        text.extend_from_slice(bytes);
    }

    fn merge_adjacent_ranges(&mut self) {
        let mut index = 0;
        while index + 1 < self.text_ranges.len() {
            let end = self.text_ranges[index].start + self.text_ranges[index].len;
            if end == self.text_ranges[index + 1].start {
                let next = self.text_ranges.remove(index + 1);
                self.text_ranges[index].len += next.len;
            } else {
                index += 1;
            }
        }
    }
}

impl From<Vec<u8>> for ViChange {
    fn from(keys: Vec<u8>) -> Self {
        Self {
            keys,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ViModeState {
    pub(crate) pending_char_search: Option<CharSearchMode>,
    /// Numeric count for both named character-search commands and vi
    /// `f`/`F`/`t`/`T`; absent means a single search without a count.
    pub(crate) pending_char_search_count: Option<i32>,
    pub(crate) pending_char_search_operator: Option<(ViOperator, usize, Vec<u8>)>,
    pub(crate) last_char_search: Option<(CharSearchMode, char)>,
    pub(crate) vi_operator: Option<ViOperator>,
    pub(crate) vi_operator_key: Option<Vec<u8>>,
    pub(crate) vi_count_keys: Vec<u8>,
    pub(crate) last_vi_change: Option<Arc<ViChange>>,
    /// GNU records a cancelled vi operator as a redo that appends a blank at
    /// the end of the line and rings, replacing the previous change.
    pub(crate) last_change_is_cancelled_operator: bool,
    /// Whether the redo change was synthesized from an uninterrupted initial
    /// insertion rather than recorded from an explicit vi command.
    pub(crate) last_change_is_initial_insert: bool,
    pub(crate) vi_insert_change: Option<ViChange>,
    /// True while `replay_vi_change` feeds a recorded command back in; new
    /// changes recorded during replay must not reset the replay counter.
    pub(crate) replaying_vi_change: bool,
    /// Number of zero-width redo replays since the original change; GNU adds
    /// an invisible undo step from the second replay onward.
    pub(crate) zero_width_redo_replays: u32,
    pub(crate) pending_vi_mark: Option<ViMarkAction>,
    pub(crate) pending_mark_operator: Option<(ViOperator, usize, Vec<u8>)>,
    pub(crate) vi_marks: BTreeMap<char, usize>,
    pub(crate) command_mode_entered: bool,
    pub(crate) defer_undo_commit: bool,
    pub(crate) pending_vi_register: bool,
    pub(crate) active_vi_register: Option<char>,
    pub(crate) vi_registers: BTreeMap<char, Vec<u8>>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum ViMarkAction {
    Set,
    Goto,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum CharSearchMode {
    Forward,
    Backward,
    TillForward,
    TillBackward,
}

impl CharSearchMode {
    pub(crate) fn reversed(self) -> Self {
        match self {
            Self::Forward => Self::Backward,
            Self::Backward => Self::Forward,
            Self::TillForward => Self::TillBackward,
            Self::TillBackward => Self::TillForward,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViOperator {
    Change,
    Delete,
    Yank,
}

impl EditorState {
    fn note_new_vi_change(&mut self) {
        if !self.vi.replaying_vi_change {
            self.vi.zero_width_redo_replays = 0;
        }
    }

    pub(crate) fn set_vi_redo(&mut self, change: impl Into<ViChange>) {
        self.restore_vi_redo(Arc::new(change.into()));
    }

    pub(crate) fn restore_vi_redo(&mut self, change: Arc<ViChange>) {
        self.note_new_vi_change();
        self.vi.last_vi_change = Some(change);
        self.vi.last_change_is_cancelled_operator = false;
        self.vi.last_change_is_initial_insert = false;
    }

    pub(crate) fn set_initial_insert_vi_redo(&mut self, change: ViChange) {
        self.vi.last_vi_change = Some(change.into());
        self.vi.last_change_is_cancelled_operator = false;
        self.vi.last_change_is_initial_insert = true;
    }

    pub(crate) fn mark_vi_redo_cancelled_operator(&mut self) {
        self.vi.last_vi_change = Some(Arc::default());
        self.vi.last_change_is_cancelled_operator = true;
        self.vi.last_change_is_initial_insert = false;
    }

    pub(crate) fn begin_vi_insert_change(&mut self, key: &[u8]) {
        self.note_new_vi_change();
        let undo_depth = self.undo.undo_stack.len();
        let mut change = std::mem::take(&mut self.vi.vi_count_keys);
        change.extend_from_slice(key);
        let mut change: ViChange = change.into();
        change.undo_depth = undo_depth;
        self.vi.vi_insert_change = Some(change);
    }

    pub(crate) fn finish_vi_insert_change(&mut self, key: &[u8]) {
        if let Some(mut change) = self.vi.vi_insert_change.take() {
            // Derive the repeated text from the session's committed edits,
            // so undo and completion inside the session are reflected.
            self.commit_pending_undo();
            let derived = self.fold_undo_entries(change.undo_depth, &change.restored);
            change.text = derived.text;
            change.text_ranges = derived.text_ranges;
            change.exit.extend_from_slice(key);
            self.set_vi_redo(change);
        }
    }

    /// Replace the count recorded in a vi change sequence. GNU keeps an
    /// explicit count typed before `.` and remembers it for later replays.
    pub(crate) fn vi_change_with_count(change: &[u8], count: i32) -> Vec<u8> {
        let mut digits = change;
        if digits.first() == Some(&b'-') {
            digits = &digits[1..];
        }
        let digit_len = digits
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        let prefix_len = change.len() - digits.len() + digit_len;
        let mut result = count.to_string().into_bytes();
        result.extend_from_slice(&change[prefix_len..]);
        result
    }

    pub(crate) fn vi_key_sequence_for_change(&mut self, key: &[u8]) -> Vec<u8> {
        let mut change = std::mem::take(&mut self.vi.vi_count_keys);
        change.extend_from_slice(key);
        change
    }

    pub(crate) fn finish_vi_operator_change(&mut self, op: ViOperator, change: Vec<u8>) {
        if matches!(op, ViOperator::Change) {
            let undo_depth = self.undo.undo_stack.len();
            let mut insert_change: ViChange = change.clone().into();
            insert_change.undo_depth = undo_depth;
            self.vi.vi_insert_change = Some(insert_change);
        }
        self.note_new_vi_change();
        self.set_vi_redo(change);
    }

    pub(crate) fn set_vi_operator(&mut self, op: ViOperator, key: &[u8]) {
        self.vi.vi_operator = Some(op);
        let mut change = std::mem::take(&mut self.vi.vi_count_keys);
        change.extend_from_slice(key);
        self.vi.vi_operator_key = Some(change);
    }

    pub(crate) fn take_vi_operator(&mut self) -> Option<(ViOperator, usize, Vec<u8>)> {
        let op = self.vi.vi_operator.take()?;
        let key = self.vi.vi_operator_key.take().unwrap_or_default();
        Some((op, self.buffer.point(), key))
    }

    pub(crate) fn vi_operator_prompt(&self) -> Option<&'static str> {
        match self.vi.vi_operator? {
            ViOperator::Change => Some("c"),
            ViOperator::Delete => Some("d"),
            ViOperator::Yank => Some("y"),
        }
    }

    pub(crate) fn store_active_vi_register(&mut self, text: &[u8]) {
        let Some(register) = self.vi.active_vi_register.take() else {
            return;
        };
        if matches!(register, '_' | ':' | '.' | '%' | '#') {
            return;
        }
        let key = register.to_ascii_lowercase();
        if register.is_ascii_uppercase() {
            self.vi
                .vi_registers
                .entry(key)
                .or_default()
                .extend_from_slice(text);
        } else {
            self.vi.vi_registers.insert(key, text.to_vec());
        }
    }
}
