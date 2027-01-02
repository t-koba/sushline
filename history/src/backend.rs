use crate::{
    History, HistoryCursorState, HistoryDirection, HistoryEntry, HistorySearchMatch,
    HistoryUndoEntry,
};

/// Synchronous, byte-oriented history operations used by the line editor.
///
/// Resident indexes run from `0` (oldest) to `len() - 1` (newest), independent
/// of absolute event numbers used by expansion. Entries need not be contiguous
/// in memory: [`Self::get`] borrows a single entry, without materializing a copy.
/// Lines, drafts, search queries and undo records retain their bytes, including
/// invalid UTF-8 and embedded NULs. Search offsets are byte indexes, and
/// `ignore_case` on backend searches means ASCII-only case folding; the editor
/// handles locale-dependent matching separately.
///
/// The editor uses the same backend across reads, including nested reads. The
/// backend owns the navigation cursor and the saved draft. Implementations
/// intended to preserve Sushline history behavior should follow the operations'
/// documented semantics; [`History`] is the reference implementation.
/// Persistence and terminal I/O are not part of this contract; hosts decide if,
/// when and how to persist their history.
pub trait HistoryBackend {
    /// Number of resident entries.
    fn len(&self) -> usize;

    /// Whether there are no resident entries.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Borrow a resident entry by zero-based index, or `None` out of range.
    fn get(&self, index: usize) -> Option<&HistoryEntry>;

    /// Borrow an entry by absolute event number (as in `!42`), or `None` if
    /// absent. For Sushline-compatible expansion, numbering starts at 1; a
    /// capped append that evicts entries or a front trim from
    /// [`Self::enforce_max_len_preserving_position`] advances the event base,
    /// preserving the numbers of surviving entries. An explicit removal, if
    /// exposed by an implementation, does not advance the base. Clearing
    /// starts again at 1. [`History`] is the reference behavior.
    fn get_event_entry(&self, event: usize) -> Option<&HistoryEntry>;

    /// Current base for absolute event numbers, or `None` if it cannot be
    /// represented. Resident entries can be labeled by checked-adding their
    /// zero-based ordinal to this value.
    fn event_base(&self) -> Option<usize>;

    /// Append a line, including empty and duplicate lines. Preserve the
    /// numeric cursor position; a backend with an append cap may evict the
    /// oldest entry.
    fn push_bytes(&mut self, line: Vec<u8>);

    /// Drop oldest entries above the limit; `None` is a no-op. Advance the
    /// absolute event base by the number dropped so surviving event numbers
    /// remain stable. Leave the position and draft untouched if no entries are
    /// removed. If trimmed during navigation, leave the cursor at the end but
    /// preserve the draft:
    /// a backward step selects the newest survivor without overwriting it and
    /// the first forward step reaching the end restores it.
    fn enforce_max_len_preserving_position(&mut self, max_len: Option<usize>);

    /// Numeric cursor position (`len()` at the unsaved line). A backend can
    /// retain a position past `len()` after trimming; cursor-relative
    /// navigation and searches then fail until the position is recovered.
    fn where_history(&self) -> usize;

    /// Resident cursor index, or `None` when the cursor is at or past the end.
    fn current_index(&self) -> Option<usize> {
        let pos = self.where_history();
        (pos < self.len()).then_some(pos)
    }

    /// Set the position without changing the draft. Positions up to and
    /// including `len()` succeed and clear the pending-draft marker; a larger
    /// position fails without moving.
    fn set_pos(&mut self, pos: usize) -> bool;

    /// Move to the unsaved line and discard the saved draft.
    fn reset_cursor(&mut self);

    /// Save navigation state, including the draft, without copying entries.
    fn cursor_state(&self) -> HistoryCursorState;

    /// Restore the saved position and draft without reverting entries. Account
    /// for front trims and return their count since the snapshot so the editor
    /// can translate its cached indexes. A saved end position, any explicit
    /// entry removal, or a clear restores to the current end.
    fn restore_cursor_state(&mut self, state: HistoryCursorState) -> usize;

    /// Move one entry backward or forward. Leaving the unsaved line backward
    /// saves `current` as the draft (unless a trimmed draft is pending).
    /// Moving forward past the newest entry restores the draft; backward at
    /// the oldest entry returns that entry without moving.
    fn navigate_bytes(&mut self, direction: HistoryDirection, current: Vec<u8>) -> Option<Vec<u8>>;

    /// Select the oldest entry, saving `current` as the draft if the cursor
    /// was at the unsaved line. Return `None` when there are no entries.
    fn beginning_bytes(&mut self, current: Vec<u8>) -> Option<Vec<u8>>;

    /// Move a positioned cursor to the end and return the saved draft. Return
    /// `None` if already at the unsaved line.
    fn end_bytes(&mut self) -> Option<Vec<u8>>;

    /// Search for a nonempty substring, including the positioned entry in
    /// either direction. Move the cursor only on a match, returning its index,
    /// byte offset and line bytes. Backward starts at the newest entry from
    /// the unsaved line and returns the last occurrence within a matching line.
    fn history_search_bytes_with_case(
        &mut self,
        needle: &[u8],
        direction: HistoryDirection,
        ignore_case: bool,
    ) -> Option<HistorySearchMatch>;

    /// Search backward for a prefix, excluding the positioned entry. Save
    /// `current` as the draft if starting at the unsaved line with entries,
    /// including on a miss. Move the cursor only on a match.
    fn search_prefix_backward_bytes_with_case(
        &mut self,
        prefix: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>>;

    /// Search forward for a prefix, excluding the positioned entry. On a miss
    /// from the newest entry, move to the end and return the draft; otherwise
    /// a miss leaves the position unchanged and returns `None`.
    fn search_prefix_forward_bytes_with_case(
        &mut self,
        prefix: &[u8],
        ignore_case: bool,
    ) -> Option<Vec<u8>>;

    /// Search backward for a substring with the same cursor and draft rules
    /// as [`Self::search_prefix_backward_bytes_with_case`].
    fn search_containing_backward_from_cursor_bytes_with_case(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>>;

    /// Search forward for a substring without wrapping. From the unsaved line
    /// with entries, save `current` as the draft and return `None`. From a
    /// positioned entry, start there unless it already matches, in which case
    /// start at the next entry. Move the cursor only on a match.
    fn search_containing_forward_from_cursor_bytes_with_case(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>>;

    /// Update an entry's line, preserving its timestamp. Changed bytes clear
    /// stale undo metadata; callers can then install the matching edit chain
    /// through `set_undo_list`. Mark modified only when bytes change. Return
    /// `false` out of range.
    fn set_line_bytes(&mut self, index: usize, line: Vec<u8>) -> bool;

    /// Replace an entry's undo list (oldest record first) independently of
    /// the line, timestamp and modification flag. Return `false` out of range.
    fn set_undo_list(&mut self, index: usize, undo_list: Vec<HistoryUndoEntry>) -> bool;

    /// Restore an entry's line, undo list and modification flag together,
    /// preserving its timestamp. Return `false` out of range.
    fn restore_line_and_undo(
        &mut self,
        index: usize,
        line: Vec<u8>,
        undo_list: Vec<HistoryUndoEntry>,
        modified: bool,
    ) -> bool;
}

impl HistoryBackend for History {
    fn len(&self) -> usize {
        History::len(self)
    }

    fn get(&self, index: usize) -> Option<&HistoryEntry> {
        History::get(self, index)
    }

    fn get_event_entry(&self, event: usize) -> Option<&HistoryEntry> {
        History::get_event_entry(self, event)
    }

    fn event_base(&self) -> Option<usize> {
        History::event_base(self)
    }

    fn push_bytes(&mut self, line: Vec<u8>) {
        History::push_bytes(self, line)
    }

    fn enforce_max_len_preserving_position(&mut self, max_len: Option<usize>) {
        History::enforce_max_len_preserving_position(self, max_len)
    }

    fn where_history(&self) -> usize {
        History::where_history(self)
    }

    fn set_pos(&mut self, pos: usize) -> bool {
        History::set_pos(self, pos)
    }

    fn reset_cursor(&mut self) {
        History::reset_cursor(self)
    }

    fn cursor_state(&self) -> HistoryCursorState {
        History::cursor_state(self)
    }

    fn restore_cursor_state(&mut self, state: HistoryCursorState) -> usize {
        History::restore_cursor_state(self, state)
    }

    fn navigate_bytes(&mut self, direction: HistoryDirection, current: Vec<u8>) -> Option<Vec<u8>> {
        History::navigate_bytes(self, direction, current)
    }

    fn beginning_bytes(&mut self, current: Vec<u8>) -> Option<Vec<u8>> {
        History::beginning_bytes(self, current)
    }

    fn end_bytes(&mut self) -> Option<Vec<u8>> {
        History::end_bytes(self)
    }

    fn history_search_bytes_with_case(
        &mut self,
        needle: &[u8],
        direction: HistoryDirection,
        ignore_case: bool,
    ) -> Option<HistorySearchMatch> {
        History::history_search_bytes_with_case(self, needle, direction, ignore_case)
    }

    fn search_prefix_backward_bytes_with_case(
        &mut self,
        prefix: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        History::search_prefix_backward_bytes_with_case(self, prefix, current, ignore_case)
    }

    fn search_prefix_forward_bytes_with_case(
        &mut self,
        prefix: &[u8],
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        History::search_prefix_forward_bytes_with_case(self, prefix, ignore_case)
    }

    fn search_containing_backward_from_cursor_bytes_with_case(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        History::search_containing_backward_from_cursor_bytes_with_case(
            self,
            needle,
            current,
            ignore_case,
        )
    }

    fn search_containing_forward_from_cursor_bytes_with_case(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        History::search_containing_forward_from_cursor_bytes_with_case(
            self,
            needle,
            current,
            ignore_case,
        )
    }

    fn set_line_bytes(&mut self, index: usize, line: Vec<u8>) -> bool {
        History::set_line_bytes(self, index, line)
    }

    fn set_undo_list(&mut self, index: usize, undo_list: Vec<HistoryUndoEntry>) -> bool {
        History::set_undo_list(self, index, undo_list)
    }

    fn restore_line_and_undo(
        &mut self,
        index: usize,
        line: Vec<u8>,
        undo_list: Vec<HistoryUndoEntry>,
        modified: bool,
    ) -> bool {
        History::restore_line_and_undo(self, index, line, undo_list, modified)
    }
}
