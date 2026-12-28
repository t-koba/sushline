use crate::buffer::LineBuffer;
use history::HistoryUndoEntry;

use super::EditorState;

const MAX_INSERT_UNDO_BYTES: usize = 20;

#[derive(Debug, Clone, Copy)]
pub(super) enum PendingInsert {
    Active(usize),
    // Motion allows resuming a single-byte insertion at the old end only.
    Paused(usize),
    // A vi change keeps its deletion pending for the first typed replacement.
    ViChange,
}

/// Only one-byte vi puts can merge with the next put or dot replay.
#[derive(Debug, Clone)]
struct ViPutUndo {
    depth: usize,
    point: usize,
}

/// The line state before the pending undo group.
#[derive(Debug, Clone)]
enum PendingUndo {
    /// A contiguous write. `base_len` excludes the bytes it replaced.
    Write {
        start: usize,
        base_len: usize,
        deleted: Vec<u8>,
    },
    /// Any other run, which may have replaced bytes: the whole pre-run line.
    Snapshot(LineBuffer),
}

impl PendingUndo {
    /// Whether committing the pending run would omit an unchanged edit.
    fn matches_buffer(&self, buffer: &LineBuffer) -> bool {
        match self {
            // A write already records its exact inverse, even for identical bytes.
            Self::Write { base_len, .. } => buffer.as_bytes().len() == *base_len,
            Self::Snapshot(before) => before.as_bytes() == buffer.as_bytes(),
        }
    }

    /// The pre-run line, rebuilding it from a write span when needed.
    fn into_snapshot(self, buffer: &LineBuffer) -> LineBuffer {
        match self {
            Self::Snapshot(before) => before,
            Self::Write {
                start,
                base_len,
                deleted,
            } => {
                let mut before = buffer.clone();
                let inserted = buffer.as_bytes().len().saturating_sub(base_len);
                let end = start.saturating_add(inserted).min(before.as_bytes().len());
                if start <= end {
                    before.replace_range_bytes(start, end, &deleted);
                }
                before
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct UndoState {
    pub(crate) undo_stack: Vec<UndoRecord>,
    /// Bottom entries supplied by the history backend, not this live edit.
    history_depth: usize,
    pending_undo: Option<PendingUndo>,
    /// The pending insert run has written bytes identical to those it replaced.
    pub(crate) pending_noop_undo: bool,
    pub(super) pending_insert: Option<PendingInsert>,
    /// The vi put/dot group being merged, if any. GNU groups consecutive puts
    /// and dot replays, but a motion between puts splits the group.
    vi_put_undo: Option<ViPutUndo>,
    /// Point before a pending self-insert run. A pure insertion undoes back
    /// to where it began, even when the minimal diff places the inserted
    /// bytes after identical trailing text.
    pub(crate) pending_insert_undo_point: Option<usize>,
}

/// A committed, editor-owned undo diff. Offsets and text are in raw bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoRecord {
    start: usize,
    deleted: Vec<u8>,
    inserted: Vec<u8>,
    undo_point: Option<usize>,
}

impl EditorState {
    /// Discard all undo and pending-edit state. GNU frees the undo list on
    /// line reload, vi command entry and emacs revert-line; every call site
    /// must reset the same fields as new undo state is added.
    pub(crate) fn clear_undo(&mut self) {
        self.undo = UndoState::default();
        if let Some(change) = &mut self.vi.vi_insert_change {
            change.undo_depth = 0;
            change.overwrite_units = 0;
            change.overwrite_deltas.clear();
            change.restored.clear();
        }
    }

    /// Fold committed undo entries from `start` into one net insertion, in
    /// buffer order. This is the single source for vi dot text: undoing a
    /// session edit pops its entry, and completion lands as one entry.
    pub(crate) fn fold_undo_entries(
        &self,
        start: usize,
        restored: &[(usize, usize, usize)],
    ) -> crate::state::vi::ViChange {
        let start = start.min(self.undo.undo_stack.len());
        let mut change = crate::state::vi::ViChange::default();
        for (index, entry) in self.undo.undo_stack[start..].iter().enumerate() {
            if entry.deleted.is_empty() {
                change.insert_text(entry.start, &entry.inserted);
            } else if entry.inserted.is_empty() {
                change.remove_text(entry.start, entry.deleted.len());
            } else {
                change.remove_text(entry.start, entry.deleted.len());
                // Inserted segments except any a replace-mode backspace
                // restored: overlapping offsets in this entry are originals.
                let entry_index = start + index;
                let mut excluded: Vec<(usize, usize)> = restored
                    .iter()
                    .filter(|(at, _, _)| *at == entry_index)
                    .filter_map(|(_, span_start, span_len)| {
                        let (span_start, span_len) = (*span_start, *span_len);
                        let lo = span_start.max(entry.start);
                        let hi = (span_start + span_len).min(entry.start + entry.inserted.len());
                        (lo < hi).then(|| (lo - entry.start, hi - entry.start))
                    })
                    .collect();
                excluded.sort_unstable();
                let mut offset = 0;
                for (lo, hi) in excluded {
                    if offset < lo {
                        change.insert_text(entry.start + offset, &entry.inserted[offset..lo]);
                    }
                    offset = offset.max(hi);
                }
                if offset < entry.inserted.len() {
                    change.insert_text(entry.start + offset, &entry.inserted[offset..]);
                }
            }
        }
        change
    }

    /// First vi command entry discards undo but can reuse this read's
    /// insertion for dot. The repeated text is the net typed result, not
    /// GNU's last undo chunk: every live edit is folded in at its buffer
    /// position, so mid-text corrections stay accurate. A deletion (empty
    /// insertion) differs from no edits this read.
    pub(crate) fn take_initial_vi_insert(&mut self) -> Option<Vec<u8>> {
        self.commit_pending_undo();
        let start = self.undo.history_depth.min(self.undo.undo_stack.len());
        let had_live_edits = self.undo.undo_stack.len() > start;
        let change = self.fold_undo_entries(start, &[]);
        self.clear_undo();
        had_live_edits.then_some(change.text)
    }

    pub(crate) fn record_undo(&mut self) {
        // A non-insert edit closes the pending insert run, so each command
        // gets its own undo entry. Without this, an insert immediately undone
        // by a delete leaves no entry and GNU's per-command undo diverges.
        self.commit_pending_undo();
        self.undo
            .pending_undo
            .get_or_insert_with(|| PendingUndo::Snapshot(self.buffer.clone()));
    }

    /// Record the start of an insert run with GNU `rl_insert_text` grouping:
    /// only single-byte inserts extend the pending entry while it holds fewer
    /// than 20 inserted bytes; anything wider commits the run first. An
    /// overwrite cannot resume a paused run.
    pub(crate) fn record_insert_undo(
        &mut self,
        single_byte: bool,
        vi_insert_keymap: bool,
        overwrites: bool,
    ) {
        let resumes = match self.undo.pending_insert {
            Some(PendingInsert::Active(_)) => true,
            Some(PendingInsert::Paused(end)) => {
                single_byte && !overwrites && end == self.buffer.point()
            }
            Some(PendingInsert::ViChange) if vi_insert_keymap => return,
            _ => false,
        };
        // Command-entered vi insert/replace runs stay one entry regardless
        // of length or byte width, unlike the initial vi buffer.
        let vi_insert_run =
            vi_insert_keymap && self.vi.command_mode_entered && self.vi.vi_insert_change.is_some();
        let standalone = overwrites && !self.overwrite_tracking;
        let replaces_text = overwrites && self.buffer.point() < self.buffer.len_bytes();
        if standalone || !resumes || (!vi_insert_run && (!single_byte || self.insert_run_capped()))
        {
            if replaces_text && self.overwrite_tracking {
                self.record_undo();
            } else {
                // Ordinary insertion and Emacs overwrite advance contiguously.
                // Only vi replace can back up and restore earlier steps.
                self.commit_pending_undo();
                self.undo.pending_undo = Some(PendingUndo::Write {
                    start: self.buffer.point(),
                    base_len: self.buffer.as_bytes().len(),
                    deleted: Vec::new(),
                });
            }
            self.undo.pending_insert_undo_point = Some(self.buffer.point());
        } else if replaces_text && let Some(before) = self.undo.pending_undo.take() {
            self.undo.pending_undo =
                Some(PendingUndo::Snapshot(before.into_snapshot(&self.buffer)));
        }
    }

    pub(super) fn remember_overwritten_bytes(&mut self, end: usize) {
        if let Some(PendingUndo::Write {
            base_len, deleted, ..
        }) = &mut self.undo.pending_undo
        {
            let replaced = &self.buffer.as_bytes()[self.buffer.point()..end];
            deleted.extend_from_slice(replaced);
            *base_len -= replaced.len();
        }
    }

    fn insert_run_capped(&self) -> bool {
        match &self.undo.pending_undo {
            Some(PendingUndo::Write { base_len, .. }) => {
                self.buffer.len_bytes().saturating_sub(*base_len) >= MAX_INSERT_UNDO_BYTES
            }
            Some(PendingUndo::Snapshot(before)) => UndoRecord::from_buffers(before, &self.buffer)
                .is_some_and(|entry| entry.inserted.len() >= MAX_INSERT_UNDO_BYTES),
            None => false,
        }
    }

    /// An identical-byte overwrite leaves the buffer unchanged, so the usual
    /// pending-insert commit would drop the undo entry and the next `u` would
    /// ring. Mark the pending run so its commit keeps one empty entry.
    pub(crate) fn mark_noop_undo_if_unchanged(&mut self) {
        if self
            .undo
            .pending_undo
            .as_ref()
            .is_some_and(|before| before.matches_buffer(&self.buffer))
        {
            self.undo.pending_noop_undo = true;
        }
    }

    /// GNU pushes an undo entry even when a command such as a failed vi
    /// replace leaves the buffer unchanged, so the next undo consumes it
    /// silently instead of ringing on an empty list.
    pub(crate) fn record_noop_undo(&mut self) {
        self.commit_pending_undo();
        self.undo.undo_stack.push(UndoRecord {
            start: self.buffer.point(),
            deleted: Vec::new(),
            inserted: Vec::new(),
            undo_point: None,
        });
    }

    pub(crate) fn record_insertion(&mut self, start: usize) {
        let inserted = self.buffer.range_bytes(start, self.buffer.point());
        self.record_change(start, Vec::new(), inserted, None);
    }

    pub(super) fn record_deletion(&mut self, deleted: Vec<u8>) {
        // Point sits at the deleted span start, as `record_change` assumes.
        // The entry itself corrects any vi dot text derived at insert exit.
        self.record_change(self.buffer.point(), deleted, Vec::new(), None);
    }

    pub(crate) fn transpose(&mut self, edit: crate::buffer::Transposition) {
        self.commit_pending_undo();
        let deleted = self.buffer.range_bytes(edit.start, edit.end);
        edit.apply(&mut self.buffer);
        self.undo.undo_stack.push(UndoRecord {
            start: edit.start,
            deleted,
            inserted: self.buffer.range_bytes(edit.start, edit.end),
            undo_point: Some(edit.undo_point),
        });
    }

    /// Keep the whole command span, including unchanged bytes: undo
    /// restores point at its end even for an already-capitalized word.
    pub(crate) fn replace_span(&mut self, span: std::ops::Range<usize>, inserted: Vec<u8>) {
        self.replace_span_at(span, inserted, None);
    }

    pub(super) fn replace_span_at(
        &mut self,
        span: std::ops::Range<usize>,
        inserted: Vec<u8>,
        undo_point: Option<usize>,
    ) {
        self.commit_pending_undo();
        let deleted = self.buffer.range_bytes(span.start, span.end);
        self.buffer
            .replace_range_bytes(span.start, span.end, &inserted);
        self.record_change(span.start, deleted, inserted, undo_point);
    }

    /// Each cased character in a counted vi `~` has its own inverse,
    /// even when toggling the final character twice restores the line.
    pub(crate) fn vi_toggle_case(&mut self, bytewise: bool) -> bool {
        self.commit_pending_undo();
        self.buffer
            .toggle_case_with(bytewise, |start, deleted, inserted| {
                self.undo.undo_stack.push(UndoRecord {
                    start,
                    deleted: deleted.to_vec(),
                    inserted: inserted.to_vec(),
                    undo_point: None,
                });
            })
    }

    fn record_change(
        &mut self,
        start: usize,
        deleted: Vec<u8>,
        inserted: Vec<u8>,
        undo_point: Option<usize>,
    ) {
        if !deleted.is_empty() || !inserted.is_empty() {
            self.undo.undo_stack.push(UndoRecord {
                start,
                deleted,
                inserted,
                undo_point,
            });
        }
    }

    /// Record the actual insertion rather than diffing the line: equal
    /// trailing bytes would move the undo cursor beyond the put.
    pub(super) fn record_vi_put(
        &mut self,
        mut start: usize,
        end: usize,
        yank_len: usize,
        append_from: Option<usize>,
    ) {
        let prior = self.undo.vi_put_undo.take();
        if start == end {
            return;
        }
        let stack = &mut self.undo.undo_stack;
        let line = self.buffer.as_bytes();
        // Only an adjacent lowercase put can extend the top one-byte
        // group. A push changes depth; undo and reload clear the group.
        if yank_len == 1
            && let Some(group) = prior
            && append_from == Some(group.point)
            && group.depth == stack.len()
            && let Some(entry) = stack
                .pop_if(|entry| line.get(entry.start..start) == Some(entry.inserted.as_slice()))
        {
            start = entry.start;
        }
        // GNU caps one-byte runs but gives each wider yank its own undo.
        let size = if yank_len == 1 {
            MAX_INSERT_UNDO_BYTES
        } else {
            yank_len
        };
        stack.extend(
            line[start..end]
                .chunks(size)
                .enumerate()
                .map(|(i, chunk)| UndoRecord {
                    start: start + i * size,
                    deleted: Vec::new(),
                    inserted: chunk.to_vec(),
                    undo_point: None,
                }),
        );
        if yank_len == 1 {
            self.undo.vi_put_undo = Some(ViPutUndo {
                depth: stack.len(),
                point: self.buffer.point(),
            });
        }
    }

    // A history backend can retain undo records across a line replacement.
    // Earlier inverses depend on this one, so stop at the first mismatch.
    fn pop_undo(&mut self) -> Option<UndoRecord> {
        self.commit_pending_undo();
        let popped_index = self.undo.undo_stack.len().saturating_sub(1);
        let entry = self.undo.undo_stack.pop()?;
        // Undoing past an insert session's boundary moves the boundary with
        // the stack, so later session edits still fold from the right place.
        if let Some(change) = &mut self.vi.vi_insert_change {
            if popped_index < change.undo_depth {
                change.undo_depth = change.undo_depth.saturating_sub(1);
            }
            let mut added = 0;
            let mut removed = 0;
            change.overwrite_deltas.retain(|(index, plus, minus)| {
                if *index == popped_index {
                    added += *plus;
                    removed += *minus;
                    false
                } else {
                    true
                }
            });
            change.overwrite_units = change
                .overwrite_units
                .saturating_sub(added)
                .saturating_add(removed);
            change
                .restored
                .retain(|(index, _, _)| *index != popped_index);
        }
        self.undo.vi_put_undo = None;
        // Live undo is range-based: a registered inverse may intentionally
        // change the bytes covered by an older edit.
        if self.undo.undo_stack.len() < self.undo.history_depth {
            self.undo.history_depth = self.undo.undo_stack.len();
            if !self.matches_undo_span(entry.start, &entry.inserted) {
                self.clear_undo();
                return None;
            }
        }
        Some(entry)
    }

    fn matches_undo_span(&self, start: usize, removed: &[u8]) -> bool {
        self.buffer
            .as_bytes()
            .get(start..)
            .is_some_and(|tail| tail.starts_with(removed))
    }

    pub(crate) fn undo(&mut self, vi_active: bool, bytewise: bool) -> bool {
        let Some(entry) = self.pop_undo() else {
            return false;
        };
        entry.undo(&mut self.buffer);
        // GNU leaves vi point on the last character when an undo restores
        // text at the end of the line; the raw buffer edit lands just
        // past it, where the next vi command would be blocked. Emacs mode
        // keeps the end-of-line point and must not be clamped.
        if vi_active && self.vi.command_mode_entered {
            self.back_off_final_unit(bytewise);
        }
        // GNU keeps the modified marker until the whole edit sequence for
        // this history line has been undone. Byte equality alone clears it
        // too early when a partial undo happens to restore the original text
        // while earlier edits remain on the undo stack.
        if self.undo.undo_stack.is_empty() {
            self.history_modified = false;
        }
        self.after_non_kill_command();
        true
    }

    pub(crate) fn undo_matches_history(&self, saved: &[HistoryUndoEntry]) -> bool {
        let current = &self.undo.undo_stack;
        current.len() == saved.len()
            && current.iter().zip(saved).all(|(a, b)| {
                a.start == b.start
                    && a.undo_point == b.undo_point
                    && a.deleted == b.deleted
                    && a.inserted == b.inserted
            })
    }

    pub(crate) fn undo_snapshot_lines(&self) -> Vec<HistoryUndoEntry> {
        self.undo
            .undo_stack
            .iter()
            .map(|entry| HistoryUndoEntry {
                start: entry.start,
                deleted: entry.deleted.clone(),
                inserted: entry.inserted.clone(),
                undo_point: entry.undo_point,
            })
            .collect()
    }

    pub(crate) fn restore_undo_snapshot_lines(&mut self, lines: &[HistoryUndoEntry]) {
        if let Some(change) = &mut self.vi.vi_insert_change {
            change.undo_depth = lines.len();
            change.overwrite_units = 0;
            change.overwrite_deltas.clear();
            change.restored.clear();
        }
        self.undo.vi_put_undo = None;
        self.undo.history_depth = lines.len();
        self.undo.undo_stack = lines
            .iter()
            .map(|entry| UndoRecord {
                start: entry.start,
                deleted: entry.deleted.clone(),
                inserted: entry.inserted.clone(),
                undo_point: entry.undo_point,
            })
            .collect();
    }

    pub(crate) fn commit_pending_undo(&mut self) {
        self.undo.pending_insert = None;
        let Some(before) = self.undo.pending_undo.take() else {
            self.undo.pending_insert_undo_point = None;
            return;
        };
        let noop = std::mem::take(&mut self.undo.pending_noop_undo);
        let insert_point = self.undo.pending_insert_undo_point.take();
        let entry = match before {
            PendingUndo::Write {
                start,
                base_len,
                deleted,
            } => {
                let len = self.buffer.len_bytes().saturating_sub(base_len);
                (len > 0).then(|| UndoRecord {
                    start,
                    deleted,
                    inserted: self.buffer.range_bytes(start, start + len),
                    undo_point: Some(start),
                })
            }
            PendingUndo::Snapshot(before) => UndoRecord::from_buffers(&before, &self.buffer),
        };
        if let Some(mut entry) = entry {
            if entry.deleted.is_empty() {
                entry.undo_point = insert_point;
            }
            self.undo.undo_stack.push(entry);
        } else if noop {
            self.undo.undo_stack.push(UndoRecord {
                start: self.buffer.point(),
                deleted: Vec::new(),
                inserted: Vec::new(),
                undo_point: None,
            });
        }
    }

    /// Queue one validated, editor-owned inverse edit without touching the
    /// line or point. Undo replaces `removed` at `start` with `restored`.
    /// Returns false and changes nothing when the range is out of bounds,
    /// `removed` mismatches the line, or both slices are empty.
    pub(crate) fn register_undo_edit(
        &mut self,
        start: usize,
        removed: &[u8],
        restored: &[u8],
    ) -> bool {
        if (removed.is_empty() && restored.is_empty()) || !self.matches_undo_span(start, removed) {
            return false;
        }
        self.commit_pending_undo();
        self.record_change(start, restored.to_vec(), removed.to_vec(), None);
        true
    }
}

impl UndoRecord {
    /// Byte offset where undo replaces the removed bytes with the restored bytes.
    pub fn start(&self) -> usize {
        self.start
    }

    /// Bytes that undo restores at [`Self::start`].
    pub fn restored_bytes(&self) -> &[u8] {
        &self.deleted
    }

    /// Bytes that undo removes at [`Self::start`].
    pub fn removed_bytes(&self) -> &[u8] {
        &self.inserted
    }

    /// Explicit byte point to restore, if recorded. Otherwise undo places point
    /// just after the restored bytes. The editor's usual point clamping applies.
    pub fn restored_point(&self) -> Option<usize> {
        self.undo_point
    }

    fn from_buffers(before: &LineBuffer, after: &LineBuffer) -> Option<Self> {
        let before = before.as_bytes();
        let after = after.as_bytes();
        if before == after {
            return None;
        }
        let mut start = 0;
        let limit = before.len().min(after.len());
        while start < limit && before[start] == after[start] {
            start += 1;
        }
        let mut before_end = before.len();
        let mut after_end = after.len();
        while before_end > start
            && after_end > start
            && before[before_end - 1] == after[after_end - 1]
        {
            before_end -= 1;
            after_end -= 1;
        }
        Some(Self {
            start,
            deleted: before[start..before_end].to_vec(),
            inserted: after[start..after_end].to_vec(),
            undo_point: None,
        })
    }

    fn undo(self, buffer: &mut LineBuffer) {
        buffer.replace_range_bytes(self.start, self.start + self.inserted.len(), &self.deleted);
        if let Some(point) = self.undo_point {
            buffer.set_point(point.min(buffer.len_bytes()));
        }
    }
}
