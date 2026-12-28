use crate::buffer::LineBuffer;
use crate::prompt::Prompt;
use history::HistoryUndoEntry;
use std::num::NonZeroUsize;
use std::time::Duration;

mod completion;
mod display;
mod input;
mod kill;
mod macros;
mod paste;
mod repeat;
mod search;
mod undo;
mod units;
mod vi;

pub(crate) use completion::*;
pub(crate) use display::*;
pub(crate) use input::*;
pub(crate) use kill::*;
pub(crate) use macros::*;
pub(crate) use paste::*;
pub(crate) use repeat::*;
pub(crate) use search::*;
pub use undo::UndoRecord;
use undo::{PendingInsert, UndoState};
pub(crate) use vi::*;

/// Per-read automatic-acceptance limit.
///
/// A limit is one-shot for the read that starts with it or sets it mid-read;
/// reaching it accepts the line and leaves any unconsumed input for the next
/// read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadLimit {
    /// Accept once the raw line buffer holds at least this many bytes.
    ///
    /// Checked after a completed key dispatch or command operation. A
    /// multibyte self-insert or other command may overshoot the count, but
    /// never splits a multibyte character or key dispatch.
    AfterDispatch(NonZeroUsize),
    /// Accept once the raw line buffer holds at least this many bytes,
    /// checking default self-inserts one input byte at a time.
    ///
    /// A default multibyte self-insert dispatches bytewise before acceptance
    /// is checked, so the limit can stop inside a UTF-8 scalar and leave the
    /// rest of the character queued for the next read.
    PerInputByte(NonZeroUsize),
    /// Accept once the line buffer holds at least this many characters.
    ///
    /// Each valid UTF-8 scalar counts as one, each invalid byte counts as
    /// one, and an incomplete trailing sequence counts as one character. A
    /// command may insert more than the count.
    Characters(NonZeroUsize),
}

impl ReadLimit {
    fn is_per_input_byte(self) -> bool {
        matches!(self, Self::PerInputByte(_))
    }
}

/// Options for one read.
///
/// Pass these to [`crate::Editor::read_line_with`],
/// [`crate::Editor::start_read_line_with`], or
/// [`crate::SuspendedReadLine::start_nested_read_line_with`]. Defaults read
/// normally, with no limit and no per-read timeout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReadOptions {
    /// The caller has already displayed the nonempty prompt.
    ///
    /// Display `prompt.visible_bytes()` (or `prompt.visible()` for UTF-8
    /// prompts) before starting the read and pass the same prompt. The
    /// editor skips its initial prompt-only render and retains the prompt
    /// and its geometry for later redisplay; all subsequent terminal output
    /// remains editor-owned.
    pub already_prompted: bool,
    /// Automatic-acceptance limit for this read.
    pub limit: Option<ReadLimit>,
    /// Relative timeout for this read, overriding any persistent timeout.
    pub timeout: Option<Duration>,
}

impl ReadOptions {
    /// Set the automatic-acceptance limit for this read.
    pub fn with_limit(mut self, limit: ReadLimit) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Set the relative timeout for this read.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Mark that the caller has already displayed the read's prompt.
    pub fn already_prompted(mut self) -> Self {
        self.already_prompted = true;
        self
    }
}

#[derive(Debug, Clone)]
pub(crate) struct OverwriteStep {
    pub(crate) start: usize,
    pub(crate) replaced: Vec<u8>,
    inserted_len: usize,
    units: usize,
}

/// Original state of a history entry whose edit was committed during traversal.
#[derive(Debug, Clone)]
pub(crate) struct CommittedHistoryEdit {
    pub(crate) index: usize,
    pub(crate) line_bytes: Vec<u8>,
    pub(crate) undo_list: Vec<HistoryUndoEntry>,
    pub(crate) modified: bool,
}

#[derive(Clone)]
pub(crate) struct EditorState {
    // Outer None until startup sets an override or the read samples Hooks.
    pub(crate) event_interval: Option<Option<std::time::Duration>>,
    pub(crate) read_deadline: Option<std::time::Instant>,
    pub(crate) prompt: Prompt,
    pub(crate) buffer: LineBuffer,
    pub(crate) input: InputState,
    pub(crate) kill: KillRingState,
    pub(crate) undo: UndoState,
    /// Undo companion to the history cursor’s saved current edit.
    pub(crate) draft_undo: Option<Box<UndoState>>,
    pub(crate) search: SearchState,
    pub(crate) completion: CompletionState,
    pub(crate) vi: ViModeState,
    pub(crate) macro_state: MacroState,
    pub(crate) paste: BracketedPasteState,
    pub(crate) display: DisplayState,
    pub(crate) numeric_arg: Option<i32>,
    pub(crate) numeric_arg_sign_only: bool,
    /// A Meta-prefixed digit has contributed to the pending argument since the last sign.
    pub(crate) numeric_arg_meta_digit: bool,
    /// Sign retained when the numeric argument is zero or sign-only.
    pub(crate) numeric_arg_negative: bool,
    /// The pending count is an implicit universal-argument multiplier.
    pub(crate) numeric_arg_universal: bool,
    /// Automatically accept once the raw line buffer reaches this byte or character count.
    pub(crate) limit: Option<ReadLimit>,
    /// The current line was accepted through the normal `accept-line` command.
    pub(crate) accepted_by_newline: bool,
    pub(crate) mark: Option<usize>,
    pub(crate) overwrite_mode: bool,
    /// Whether typing in overwrite mode is being tracked for backspace.
    pub(crate) overwrite_tracking: bool,
    /// Each typed unit in vi replace mode, for backspace to undo in reverse.
    pub(crate) overwrite_steps: Vec<OverwriteStep>,
    pub(crate) original_line: Vec<u8>,
    /// History entry represented by the buffer; a search overlay can differ from the cursor.
    pub(crate) history_entry_index: Option<usize>,
    /// Whether the buffer has been edited since that history entry was recalled.
    /// Manual erases keep this set even when the bytes match again; undo and
    /// revert-line clear it when they restore the recalled text.
    pub(crate) history_modified: bool,
    /// Entries committed while `revert-all-at-newline` was on, to restore on accept.
    pub(crate) committed_history_edits: Vec<CommittedHistoryEdit>,
}

/// Translate a stored history entry index after `removed` oldest entries were
/// dropped from the front. References to entries that no longer exist are
/// dropped instead of being clamped onto a surviving entry.
pub(crate) fn shifted_history_index(index: Option<usize>, removed: usize) -> Option<usize> {
    index.and_then(|index| index.checked_sub(removed))
}

impl EditorState {
    pub(crate) fn application_prompt_active(&self) -> bool {
        !self.line_is_hidden() && self.search.reverse_search.is_none() && self.numeric_arg.is_none()
    }

    pub(crate) fn line_is_hidden(&self) -> bool {
        self.search.non_incremental_search.is_some() || self.input.named_command.is_some()
    }

    pub(crate) fn new(prompt: Prompt, initial_line: Option<Vec<u8>>) -> Self {
        let original_line = initial_line.unwrap_or_default();
        Self {
            prompt,
            buffer: LineBuffer::from_bytes(original_line.clone()),
            input: InputState::default(),
            kill: KillRingState::default(),
            undo: UndoState::default(),
            draft_undo: None,
            search: SearchState::default(),
            completion: CompletionState::default(),
            vi: ViModeState::default(),
            macro_state: MacroState::default(),
            paste: BracketedPasteState::default(),
            display: DisplayState::default(),
            numeric_arg: None,
            numeric_arg_sign_only: false,
            numeric_arg_meta_digit: false,
            numeric_arg_negative: false,
            numeric_arg_universal: false,
            event_interval: None,
            read_deadline: None,
            limit: None,
            accepted_by_newline: false,
            mark: None,
            overwrite_mode: false,
            overwrite_tracking: false,
            overwrite_steps: Vec::new(),
            original_line,
            history_entry_index: None,
            history_modified: false,
            committed_history_edits: Vec::new(),
        }
    }

    pub(crate) fn set_limit(&mut self, limit: Option<ReadLimit>) {
        self.limit = limit;
        self.defer_cutoff_during_continuation();
    }

    // An edit can reach the limit just as lowering the limit can reach the
    // draft. Neither should preempt a requested key or completion answer.
    fn defer_cutoff_during_continuation(&mut self) {
        if self.input.command_key.is_some() || self.input.completion_continuation.is_some() {
            self.input.defer_byte_count_auto_accept = true;
        }
    }

    pub(crate) fn limit_reached(&self) -> bool {
        match self.limit {
            None => false,
            Some(ReadLimit::AfterDispatch(count) | ReadLimit::PerInputByte(count)) => {
                self.buffer.as_bytes().len() >= count.get()
            }
            Some(ReadLimit::Characters(count)) => self.buffer.len_chars() >= count.get(),
        }
    }

    pub(crate) fn auto_accept_ready(&self) -> bool {
        if self.input.idle_accept {
            return self.completion.display.is_none()
                && self.input.completion_continuation.is_none()
                && self.input.command_key.is_none();
        }
        self.limit_reached() && !self.input.defer_byte_count_auto_accept
    }

    pub(crate) fn limit_is_per_input_byte(&self) -> bool {
        self.limit.is_some_and(ReadLimit::is_per_input_byte)
    }

    /// Translate every entry index held by an active read after a front trim.
    ///
    /// `History` keeps its own cursor and pending edit behavior; the editor's
    /// stored references to entries have to follow the survivors so a later
    /// write-back or reversion cannot land on an unrelated entry.
    pub(crate) fn shift_history_indices(&mut self, removed: usize) {
        if removed == 0 {
            return;
        }
        self.history_entry_index = shifted_history_index(self.history_entry_index, removed);
        self.committed_history_edits.retain_mut(|edit| {
            let Some(index) = shifted_history_index(Some(edit.index), removed) else {
                return false;
            };
            edit.index = index;
            true
        });
        self.search.memory.match_index =
            shifted_history_index(self.search.memory.match_index, removed);
        if let Some(search) = &mut self.search.reverse_search {
            if let Some(SearchLocation::History(index)) = search.selection.location {
                search.selection.location =
                    shifted_history_index(Some(index), removed).map(SearchLocation::History);
            }
            search.origin.history_pos = search.origin.history_pos.saturating_sub(removed);
            search.origin.history_entry_index =
                shifted_history_index(search.origin.history_entry_index, removed);
        }
        if let Some(search) = &mut self.search.non_incremental_search {
            search.original_history_pos = search.original_history_pos.saturating_sub(removed);
            search.original_history_entry_index =
                shifted_history_index(search.original_history_entry_index, removed);
        }
    }

    /// Begin vi replace mode with an empty backspace history.
    pub(crate) fn begin_vi_overwrite(&mut self) {
        self.overwrite_steps.clear();
        self.overwrite_tracking = true;
        self.overwrite_mode = true;
    }

    /// Leave vi replace mode; a later backspace keeps its insert-mode behavior.
    pub(crate) fn end_vi_overwrite(&mut self) {
        self.overwrite_tracking = false;
        self.overwrite_steps.clear();
        self.overwrite_mode = false;
    }

    fn adjust_vi_overwrite_units(&mut self, units: usize, added: bool) {
        if units == 0 {
            return;
        }
        let stack_index = self.undo.undo_stack.len();
        let Some(change) = &mut self.vi.vi_insert_change else {
            return;
        };
        if let Some((_, additions, removals)) = change
            .overwrite_deltas
            .iter_mut()
            .find(|(index, _, _)| *index == stack_index)
        {
            if added {
                *additions += units;
            } else {
                *removals += units;
            }
        } else {
            change.overwrite_deltas.push((
                stack_index,
                if added { units } else { 0 },
                if added { 0 } else { units },
            ));
        }
        if added {
            change.overwrite_units += units;
        } else {
            change.overwrite_units = change.overwrite_units.saturating_sub(units);
        }
    }

    pub(crate) fn overwrite_character(&mut self, bytes: &[u8]) {
        let end = self
            .buffer
            .next_boundary(self.buffer.point())
            .unwrap_or(self.buffer.len_bytes());
        self.overwrite_step(end, bytes);
    }

    pub(crate) fn overwrite_raw(&mut self, bytes: &[u8]) {
        let end = (self.buffer.point() + bytes.len()).min(self.buffer.len_bytes());
        self.overwrite_step(end, bytes);
    }

    /// Save the replaced range for vi Backspace or ordinary overwrite undo.
    pub(crate) fn overwrite_step(&mut self, end: usize, inserted: &[u8]) {
        let start = self.buffer.point();
        if self.overwrite_tracking {
            self.overwrite_steps.push(OverwriteStep {
                start,
                replaced: self.buffer.as_bytes()[start..end].to_vec(),
                inserted_len: inserted.len(),
                units: 1,
            });
            self.adjust_vi_overwrite_units(1, true);
        } else {
            self.remember_overwritten_bytes(end);
        }
        if start == end {
            self.buffer.insert_bytes(inserted);
        } else {
            self.buffer.replace_range_bytes(start, end, inserted);
        }
    }

    /// Record control bytes inserted during vi replace mode.
    ///
    /// GNU only lets backspace reach such an insertion once a printable
    /// replace step exists. The first two printable steps share one undo
    /// range, while later steps stay individual; a lone printable step keeps
    /// the inserted control bytes in its own range.
    pub(crate) fn record_inserted_overwrite_bytes(&mut self, start: usize, inserted: &[u8]) {
        if !self.overwrite_tracking || self.overwrite_steps.is_empty() {
            return;
        }
        let steps = &mut self.overwrite_steps;
        if let Some(last) = steps.last_mut()
            && last.units == 0
            && last.start + last.inserted_len == start
        {
            last.inserted_len += inserted.len();
            return;
        }
        if steps.len() == 1 {
            steps[0].inserted_len += inserted.len();
            return;
        }
        if steps[0].units != 0 && steps[1].units != 0 {
            let second = steps.remove(1);
            steps[0].replaced.extend(second.replaced);
            steps[0].inserted_len += second.inserted_len;
            steps[0].units += second.units;
        }
        steps.push(OverwriteStep {
            start,
            replaced: Vec::new(),
            inserted_len: inserted.len(),
            units: 0,
        });
    }

    /// Undo the last typed unit in vi replace mode.
    pub(crate) fn undo_overwrite_step(&mut self) -> bool {
        let Some(step) = self.overwrite_steps.pop() else {
            return false;
        };
        if !step.replaced.is_empty()
            && let Some(change) = &mut self.vi.vi_insert_change
        {
            // The caller snapshot the line just before this restore, so its
            // undo entry lands at the current stack depth when committed.
            change
                .restored
                .push((self.undo.undo_stack.len(), step.start, step.replaced.len()));
        }
        self.adjust_vi_overwrite_units(step.units, false);
        self.buffer
            .replace_range_bytes(step.start, step.start + step.inserted_len, &step.replaced);
        self.buffer.set_point(step.start);
        true
    }

    pub(crate) fn cancel_pending_command(&mut self) {
        self.input.pending_key.clear();
        self.input.completion_continuation = None;
        self.input.idle_accept = false;
        if self.input.command_key.is_none() {
            self.input.defer_byte_count_auto_accept = false;
        }
        self.input.pending_char_bytes.clear();
        self.input.prefix_meta_command_len = 0;
        self.input.quoted_insert = false;
        self.input.quoted_insert_remaining = 0;
        self.input.quoted_multibyte_tail = false;
        self.input.quoted_single_byte = false;
        self.input.skipping_csi = false;
        self.input.csi_sequence_started = false;
        self.input.csi_bare_introducer = None;
        self.input.csi_introducer_pending = false;
        self.input.arrow_key_prefix = false;
        self.take_numeric_arg();
        self.search.cancel();
        self.input.named_command = None;
        self.input.pending_replace = false;
        self.input.replace_escape = None;
        self.vi.pending_char_search = None;
        self.vi.pending_char_search_count = None;
        self.vi.pending_char_search_operator = None;
        self.vi.pending_vi_mark = None;
        self.vi.pending_mark_operator = None;
        self.vi.pending_vi_register = false;
        self.vi.vi_operator = None;
        self.vi.vi_operator_key = None;
        self.vi.vi_count_keys.clear();
        self.input.prefix_meta = false;
        self.after_non_kill_command();
    }

    /// Drop a pending numeric argument once a complete command has run.
    /// Prefix/pending input (meta/CSI/quote/replace/named/vi-search/mark/
    /// register/operator) keeps the argument for the command it prefixes.
    pub(crate) fn consume_numeric_arg_unless_prefix(&mut self) {
        if self.input.prefix_meta
            || self.input.skipping_csi
            || self.input.quoted_insert
            || self.input.pending_replace
            || self.input.named_command.is_some()
            || self.vi.pending_char_search.is_some()
            || self.vi.pending_vi_mark.is_some()
            || self.vi.pending_vi_register
            || self.vi.vi_operator.is_some()
        {
            return;
        }
        self.take_numeric_arg();
    }

    pub(crate) fn take_numeric_arg(&mut self) -> Option<i32> {
        let arg = self.numeric_arg.take();
        self.numeric_arg_sign_only = false;
        self.numeric_arg_meta_digit = false;
        self.numeric_arg_negative = false;
        self.numeric_arg_universal = false;
        self.macro_state.numeric_arg_recording_start = None;
        arg
    }

    pub(crate) fn note_history_edit(&mut self) {
        if self.history_entry_index.is_some()
            && self.buffer.as_bytes() != self.original_line.as_slice()
        {
            self.history_modified = true;
        }
    }

    // Discard positions tied to the old buffer, not partial input or a pager.
    pub(crate) fn after_external_edit(&mut self) {
        self.defer_cutoff_during_continuation();
        self.search.cancel();
        self.overwrite_steps.clear();
        self.after_buffer_edit();
        if self.paste.bracketed_paste {
            self.paste.bracketed_paste_start = Some(self.buffer.point());
        }
    }

    pub(crate) fn begin_quoted_insert(&mut self) {
        // GNU reads |count| consecutive raw bytes for a negative
        // quoted-insert count, inserting each one once. Positive
        // counts repeat a single quoted byte.
        if let Some(arg) = self.numeric_arg.filter(|arg| *arg < 0) {
            self.input.quoted_insert_remaining = arg.unsigned_abs();
            self.take_numeric_arg();
        }
        // The prefix is not an edit. The literal byte decides whether
        // to extend the pending insertion, just as for a paste.
        self.input.quoted_insert = true;
        self.finish_non_kill_command(false);
    }

    pub(crate) fn after_self_insert(&mut self) {
        // Coalesced typed input can bypass command dispatch.
        self.after_buffer_edit();
        self.search.reverse_search = None;
        self.undo.pending_insert = Some(PendingInsert::Active(self.buffer.point()));
    }

    pub(crate) fn after_typed_insert(&mut self, overwrites: bool) {
        self.after_self_insert();
        if overwrites && !self.overwrite_tracking {
            // GNU groups each Emacs overwrite command separately, even when
            // typing past the line end. A numeric repeat is still one command.
            self.commit_pending_undo();
        }
    }

    fn after_buffer_edit(&mut self) {
        self.note_history_edit();
        self.search.history_navigation_needle = None;
        self.kill.last_yank = None;
        self.completion.last_yank_arg = None;
        self.completion.last_attempt = None;
        self.completion.menu_completion = None;
    }

    pub(crate) fn region_bounds(&self) -> Option<(usize, usize)> {
        // GNU treats an unset mark as line start for region commands (tested
        // kill-region and copy-region-as-kill with no mark set); a degenerate
        // empty region stays a silent no-op.
        let mark = self.mark.unwrap_or(0);
        let point = self.buffer.point();
        if mark == point {
            return None;
        }
        Some((mark.min(point), mark.max(point)))
    }

    /// A cursor motion leaves a pending insert run open: GNU keeps grouping
    /// inserts that resume at the end of the run after moving point.
    pub(crate) fn after_cursor_motion(&mut self) {
        if let Some(PendingInsert::Active(end)) = self.undo.pending_insert {
            self.undo.pending_insert = Some(PendingInsert::Paused(end));
        }
        self.finish_non_kill_command(!matches!(
            self.undo.pending_insert,
            Some(PendingInsert::Paused(_))
        ));
    }

    pub(crate) fn after_non_kill_command(&mut self) {
        self.finish_non_kill_command(true);
    }

    fn finish_non_kill_command(&mut self, commit_undo: bool) {
        self.note_history_edit();
        if self.vi.defer_undo_commit {
            self.vi.defer_undo_commit = false;
            self.undo.pending_insert = Some(PendingInsert::ViChange);
        } else if commit_undo {
            self.commit_pending_undo();
        }
        self.kill.last_was_kill = false;
        self.kill.last_yank = None;
        self.kill.last_was_vi_put = false;
        self.search.reverse_search = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shifted_history_index_follows_survivors_and_drops_removed_entries() {
        assert_eq!(shifted_history_index(None, 1), None);
        assert_eq!(shifted_history_index(Some(3), 0), Some(3));
        assert_eq!(shifted_history_index(Some(3), 1), Some(2));
        assert_eq!(shifted_history_index(Some(0), 1), None);
        assert_eq!(shifted_history_index(Some(1), 4), None);
    }

    #[test]
    fn shift_history_indices_translates_all_active_read_references() {
        let mut state = EditorState::new(Prompt::new("> "), None);
        state.history_entry_index = Some(3);
        state.committed_history_edits = [0, 2, 3]
            .into_iter()
            .map(|index| CommittedHistoryEdit {
                index,
                line_bytes: format!("entry {index}").into_bytes(),
                undo_list: Vec::new(),
                modified: false,
            })
            .collect();
        state.search.memory.match_index = Some(1);
        state.search.reverse_search = Some(ReverseSearchState {
            origin: SearchOrigin {
                history_pos: 3,
                history_entry_index: Some(2),
                ..Default::default()
            },
            selection: SearchSelection {
                location: Some(SearchLocation::History(3)),
                ..Default::default()
            },
            ..Default::default()
        });
        state.search.non_incremental_search = Some(NonIncrementalSearchState {
            query: b"entry".to_vec(),
            direction: SearchDirection::Backward,
            original_line: Vec::new(),
            original_history_pos: 3,
            original_history_entry_index: Some(0),
            original_undo: UndoState::default(),
            vi: false,
        });

        state.shift_history_indices(1);

        assert_eq!(state.history_entry_index, Some(2));
        assert_eq!(
            state
                .committed_history_edits
                .iter()
                .map(|edit| (edit.index, edit.line_bytes.as_slice()))
                .collect::<Vec<_>>(),
            [(1, b"entry 2".as_slice()), (2, b"entry 3".as_slice())]
        );
        assert_eq!(state.search.memory.match_index, Some(0));
        let reverse = state.search.reverse_search.as_ref().unwrap();
        assert_eq!(reverse.origin.history_pos, 2);
        assert_eq!(reverse.selection.history_index(), Some(2));
        assert_eq!(reverse.origin.history_entry_index, Some(1));
        let non_incremental = state.search.non_incremental_search.as_ref().unwrap();
        assert_eq!(non_incremental.original_history_pos, 2);
        assert_eq!(non_incremental.original_history_entry_index, None);
    }
}
