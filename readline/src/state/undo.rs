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

/// One vi put/dot undo group: the buffer it started from, the point after
/// its most recent put and the yank length that decides whether GNU merges it.
#[derive(Debug, Clone)]
struct ViPutUndo {
    before: LineBuffer,
    point: usize,
    yank_len: usize,
}

/// The line state before the pending undo group.
#[derive(Debug, Clone)]
pub(crate) enum PendingUndo {
    /// A run that only appended bytes at `start`: the line before the run is
    /// the current one truncated to `base_len`, so it is not kept in full.
    Insert { start: usize, base_len: usize },
    /// Any other run, which may have replaced bytes: the whole pre-run line.
    Snapshot(LineBuffer),
}

impl PendingUndo {
    /// Length of the line before the pending run.
    fn base_len(&self) -> usize {
        match self {
            Self::Insert { base_len, .. } => *base_len,
            Self::Snapshot(before) => before.as_bytes().len(),
        }
    }

    /// Whether the pending run has left the line bytes unchanged.
    fn matches_buffer(&self, buffer: &LineBuffer) -> bool {
        match self {
            // An append changes the length with every byte it writes.
            Self::Insert { base_len, .. } => buffer.as_bytes().len() == *base_len,
            Self::Snapshot(before) => before.as_bytes() == buffer.as_bytes(),
        }
    }

    /// The pre-run line, rebuilding it from an insertion span when needed.
    fn into_snapshot(self, buffer: &LineBuffer) -> LineBuffer {
        match self {
            Self::Snapshot(before) => before,
            Self::Insert { start, base_len } => {
                let mut before = buffer.clone();
                let inserted = buffer.as_bytes().len().saturating_sub(base_len);
                let end = start.saturating_add(inserted).min(before.as_bytes().len());
                if start <= end {
                    before.replace_range_bytes(start, end, &[]);
                }
                before
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct UndoState {
    pub(crate) undo_stack: Vec<UndoRecord>,
    pub(crate) pending_undo: Option<PendingUndo>,
    /// The pending insert run has written bytes identical to those it replaced.
    pub(crate) pending_noop_undo: bool,
    pub(super) pending_insert: Option<PendingInsert>,
    /// Only contiguous self-inserts can use net growth as their inserted size.
    pure_insert: bool,
    /// The vi put/dot group being merged, if any. GNU groups consecutive puts
    /// and dot replays, but a motion between puts splits the group.
    vi_put_undo: Option<ViPutUndo>,
    /// Where undoing a counted vi replace restores point: after its first
    /// replaced unit, not after the last one.
    pub(crate) pending_replace_undo_point: Option<usize>,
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
        if !resumes || (!vi_insert_run && (!single_byte || self.insert_run_capped())) {
            if vi_insert_run || overwrites {
                self.record_undo();
            } else {
                // A pure append is described by its start and base length;
                // copying the whole line per 20-byte group would make a long
                // run quadratic in the line length.
                self.commit_pending_undo();
                self.undo.pending_undo = Some(PendingUndo::Insert {
                    start: self.buffer.point(),
                    base_len: self.buffer.as_bytes().len(),
                });
            }
            self.undo.pending_insert_undo_point = Some(self.buffer.point());
            self.undo.pure_insert = !overwrites;
        } else if overwrites {
            self.undo.pure_insert = false;
            if let Some(before) = self.undo.pending_undo.take() {
                self.undo.pending_undo =
                    Some(PendingUndo::Snapshot(before.into_snapshot(&self.buffer)));
            }
        }
    }

    fn insert_run_capped(&self) -> bool {
        self.undo.pending_undo.as_ref().is_some_and(|before| {
            // Identical trailing text can shift a pure insertion's minimal
            // diff but not its length. A prior overwrite invalidates this
            // shortcut even when subsequent bytes append past the end.
            if self.undo.pure_insert {
                self.buffer
                    .as_bytes()
                    .len()
                    .saturating_sub(before.base_len())
                    >= MAX_INSERT_UNDO_BYTES
            } else {
                match before {
                    PendingUndo::Snapshot(before) => UndoRecord::from_buffers(before, &self.buffer)
                        .is_some_and(|entry| entry.inserted.len() >= MAX_INSERT_UNDO_BYTES),
                    // An overwrite resume materializes the span before this.
                    PendingUndo::Insert { base_len, .. } => {
                        self.buffer.as_bytes().len().saturating_sub(*base_len)
                            >= MAX_INSERT_UNDO_BYTES
                    }
                }
            }
        })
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

    /// A vi replace that writes the same byte still gets an undo entry, but
    /// GNU restores the point after the replaced character rather than on it.
    pub(crate) fn finish_noop_replace_undo(&mut self) {
        if self
            .undo
            .pending_undo
            .as_ref()
            .is_some_and(|before| before.matches_buffer(&self.buffer))
        {
            self.undo.pending_undo = None;
            self.undo.pending_noop_undo = false;
            let point = self.buffer.point();
            let start = self
                .undo
                .pending_replace_undo_point
                .take()
                .unwrap_or_else(|| self.buffer.next_boundary(point).unwrap_or(point + 1));
            self.undo.undo_stack.push(UndoRecord {
                start,
                deleted: Vec::new(),
                inserted: Vec::new(),
                undo_point: None,
            });
        }
    }

    /// GNU pushes an undo entry even when a command such as a failed vi
    /// replace leaves the buffer unchanged, so the next undo consumes it
    /// silently instead of ringing on an empty list.
    pub(crate) fn record_noop_undo(&mut self) {
        self.commit_pending_undo();
        self.undo.pending_replace_undo_point = None;
        self.undo.undo_stack.push(UndoRecord {
            start: self.buffer.point(),
            deleted: Vec::new(),
            inserted: Vec::new(),
            undo_point: None,
        });
    }

    /// Split the last pure insertion into GNU-sized undo entries: every
    /// one-byte put is capped at MAX_INSERT_UNDO_BYTES, while a multi-byte yank
    /// makes one entry per put. Returns the buffer just before the final
    /// chunk, which anchors the next put/dot group.
    fn chunk_put_undo(&mut self, before: &LineBuffer, yank_len: usize) -> Option<LineBuffer> {
        // An empty yank has no repeat unit to split on. Put callers may still
        // fall back to the kill ring and insert text, so leave that insertion
        // as a single undo entry rather than looping on a zero-length chunk.
        if yank_len == 0 {
            return None;
        }
        let chunk_len = if yank_len == 1 {
            MAX_INSERT_UNDO_BYTES
        } else {
            yank_len
        };
        let entry = self.undo.undo_stack.last()?.clone();
        if !entry.deleted.is_empty() || entry.inserted.len() <= chunk_len {
            return None;
        }
        self.undo.undo_stack.pop();
        let mut remaining = entry.inserted.as_slice();
        let mut start = entry.start;
        let mut group_before = before.clone();
        while remaining.len() > chunk_len {
            let (chunk, tail) = remaining.split_at(chunk_len);
            self.undo.undo_stack.push(UndoRecord {
                start,
                deleted: Vec::new(),
                inserted: chunk.to_vec(),
                undo_point: None,
            });
            group_before.set_point(start);
            group_before.insert_bytes(chunk);
            start += chunk_len;
            remaining = tail;
        }
        self.undo.undo_stack.push(UndoRecord {
            start,
            deleted: Vec::new(),
            inserted: remaining.to_vec(),
            undo_point: None,
        });
        Some(group_before)
    }

    pub(crate) fn start_vi_put_undo(
        &mut self,
        before: &LineBuffer,
        after_point: usize,
        yank_len: usize,
    ) {
        let group_before = self
            .chunk_put_undo(before, yank_len)
            .unwrap_or_else(|| before.clone());
        self.undo.vi_put_undo = Some(ViPutUndo {
            before: group_before,
            point: after_point,
            yank_len,
        });
    }

    pub(crate) fn clear_vi_put_undo(&mut self) {
        self.undo.vi_put_undo = None;
    }

    /// Merge the just-committed put entry into the earlier put entry when
    /// both are part of the same uninterrupted put/dot sequence.
    pub(crate) fn extend_vi_put_undo(
        &mut self,
        before_edit: &LineBuffer,
        after_point: usize,
        yank_len: usize,
    ) -> bool {
        let Some(group) = self.undo.vi_put_undo.as_ref() else {
            return false;
        };
        let before = group.before.clone();
        if group.point != before_edit.point() || group.yank_len != 1 || yank_len != 1 {
            self.clear_vi_put_undo();
            return false;
        }
        let len = self.undo.undo_stack.len();
        if len < 2
            || UndoRecord::from_buffers(&before, before_edit).as_ref()
                != Some(&self.undo.undo_stack[len - 2])
            || UndoRecord::from_buffers(before_edit, &self.buffer).as_ref()
                != self.undo.undo_stack.last()
        {
            self.clear_vi_put_undo();
            return false;
        }
        let new_entry = self.undo.undo_stack[len - 1].clone();
        let prior_entry = self.undo.undo_stack[len - 2].clone();
        if !new_entry.deleted.is_empty() || !prior_entry.deleted.is_empty() {
            self.clear_vi_put_undo();
            return false;
        }
        self.undo
            .undo_stack
            .truncate(self.undo.undo_stack.len() - 2);
        let mut merged = prior_entry;
        merged.inserted.extend_from_slice(&new_entry.inserted);
        self.undo.undo_stack.push(merged);
        self.start_vi_put_undo(&before, after_point, yank_len);
        true
    }

    pub(crate) fn undo(&mut self, vi_active: bool, bytewise: bool) -> bool {
        self.commit_pending_undo();
        let Some(entry) = self.undo.undo_stack.pop() else {
            return false;
        };
        self.clear_vi_put_undo();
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
        self.clear_vi_put_undo();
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
        let pure_insert = std::mem::take(&mut self.undo.pure_insert);
        let Some(before) = self.undo.pending_undo.take() else {
            self.undo.pending_insert_undo_point = None;
            return;
        };
        let noop = std::mem::take(&mut self.undo.pending_noop_undo);
        let undo_point = self.undo.pending_replace_undo_point.take();
        let insert_point = self.undo.pending_insert_undo_point.take();
        let entry = if pure_insert {
            // A pure insert run only appends bytes at its start point, so its
            // diff is that span. Diffing the whole buffer per 20-byte undo
            // group would make a long paste quadratic in the line length.
            insert_point.and_then(|start| {
                let inserted = self
                    .buffer
                    .as_bytes()
                    .len()
                    .checked_sub(before.base_len())?;
                let end = start.checked_add(inserted)?;
                (inserted > 0 && end <= self.buffer.as_bytes().len()).then(|| UndoRecord {
                    start,
                    deleted: Vec::new(),
                    inserted: self.buffer.as_bytes()[start..end].to_vec(),
                    undo_point: None,
                })
            })
        } else {
            None
        };
        if let Some(mut entry) = entry.or_else(|| {
            let before = before.into_snapshot(&self.buffer);
            UndoRecord::from_buffers(&before, &self.buffer)
        }) {
            if undo_point.is_some() {
                entry.undo_point = undo_point;
            } else if entry.deleted.is_empty() {
                entry.undo_point = insert_point;
            }
            self.undo.undo_stack.push(entry);
        } else if noop {
            self.undo.undo_stack.push(UndoRecord {
                start: undo_point.unwrap_or_else(|| self.buffer.point()),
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
        if removed.is_empty() && restored.is_empty() {
            return false;
        }
        let line = self.buffer.as_bytes();
        let Some(end) = start.checked_add(removed.len()) else {
            return false;
        };
        if start > line.len() || end > line.len() {
            return false;
        }
        if &line[start..end] != removed {
            return false;
        }
        self.commit_pending_undo();
        self.undo.undo_stack.push(UndoRecord {
            start,
            deleted: restored.to_vec(),
            inserted: removed.to_vec(),
            undo_point: None,
        });
        // A later vi put must not coalesce across this boundary.
        self.clear_vi_put_undo();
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
