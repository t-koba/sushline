use std::sync::Arc;

use super::EditorState;

#[derive(Debug, Clone, Default)]
pub(crate) struct KillRingState {
    pub(crate) ring: KillRing,
    pub(crate) last_was_kill: bool,
    pub(crate) last_yank: Option<usize>,
    pub(crate) last_was_vi_put: bool,
}

/// Selection persists across reads; eligibility for yank-pop does not.
#[derive(Debug, Clone, Default)]
pub(crate) struct KillRing {
    entries: Vec<Arc<Vec<u8>>>,
    selected: usize,
}

impl KillRing {
    fn current(&self) -> Option<&Vec<u8>> {
        self.entries.get(self.selected).map(Arc::as_ref)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LastYankArgState {
    // One-based from the newest entry, stable when history-size trims the front.
    pub(crate) distance: usize,
    pub(crate) toward_newer: bool,
    pub(crate) arg: crate::HistoryWordIndex,
    pub(crate) range: Option<(usize, usize)>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum KillDirection {
    Forward,
    Backward,
}

/// Maximum kill-ring slots, matching GNU `DEFAULT_MAX_KILLS`.
pub(crate) const MAX_KILLS: usize = 10;

impl EditorState {
    /// Standalone kills leave point at the start of the deleted range.
    /// Copies and compound edits manage undo separately.
    pub(crate) fn push_deleted_kill(
        &mut self,
        text: Vec<u8>,
        direction: KillDirection,
        allow_append: bool,
    ) {
        self.record_deletion(text.clone());
        self.push_kill(text, direction, allow_append);
    }

    pub(crate) fn push_kill(
        &mut self,
        text: impl Into<Vec<u8>>,
        direction: KillDirection,
        allow_append: bool,
    ) {
        let text = text.into();
        self.note_history_edit();
        self.kill.last_yank = None;
        self.kill.last_was_vi_put = false;
        if text.is_empty() {
            self.kill.last_was_kill = true;
            return;
        }
        self.store_active_vi_register(&text);

        if allow_append
            && self.kill.last_was_kill
            && let Some(last) = self.kill.ring.entries.last_mut()
        {
            let last = Arc::make_mut(last);
            match direction {
                KillDirection::Forward => last.extend_from_slice(&text),
                KillDirection::Backward => {
                    last.splice(0..0, text.iter().copied());
                }
            }
        } else {
            if self.kill.ring.entries.len() >= MAX_KILLS {
                self.kill.ring.entries.remove(0);
            }
            self.kill.ring.entries.push(Arc::new(text));
        }
        self.kill.ring.selected = self.kill.ring.entries.len() - 1;
        self.kill.last_was_kill = true;
    }

    pub(crate) fn yank(&mut self) -> bool {
        self.commit_pending_undo();
        self.kill.last_was_kill = false;
        self.kill.last_was_vi_put = false;
        let Some(text) = self.kill.ring.current() else {
            return false;
        };
        let start = self.buffer.point();
        self.buffer.insert_bytes(text);
        self.record_insertion(start);
        self.kill.last_yank = Some(start);
        self.note_history_edit();
        // GNU's Emacs yank leaves the mark at the start of the inserted text,
        // so exchange-point-and-mark returns there. Vi put uses a separate
        // path and keeps its own point/mark behavior.
        self.mark = Some(start);
        true
    }

    pub(crate) fn yank_pop(&mut self) -> bool {
        self.kill.last_was_kill = false;
        self.kill.last_was_vi_put = false;
        let Some(start) = self.kill.last_yank.take() else {
            return false;
        };
        let end = self.buffer.point();
        let ring = &mut self.kill.ring;
        if !ring
            .current()
            .is_some_and(|text| self.buffer.as_bytes().get(start..end) == Some(text.as_slice()))
        {
            return false;
        }
        ring.selected = ring
            .selected
            .checked_sub(1)
            .unwrap_or(ring.entries.len() - 1);
        // GNU undoes the new yank and the removal of its predecessor separately.
        self.commit_pending_undo();
        let deleted = self.buffer.delete_range_bytes(start, end);
        self.record_deletion(deleted);
        self.yank()
    }

    /// Both a direct put and dot insert all copies at one position. In
    /// particular, repeating P must not insert inside the preceding copy.
    pub(crate) fn vi_put(
        &mut self,
        after: bool,
        count: u32,
        bytewise: bool,
    ) -> std::io::Result<bool> {
        self.commit_pending_undo();
        self.kill.last_was_kill = false;
        self.kill.last_yank = None;
        let point = self.buffer.point();
        if after {
            self.move_forward_unit(bytewise);
        }
        let Some(text) = self
            .vi
            .active_vi_register
            .take()
            .and_then(|register| self.vi.vi_registers.get(&register.to_ascii_lowercase()))
            .or_else(|| self.kill.ring.current())
        else {
            return Ok(false);
        };
        let yank_len = text.len();
        let start = self.buffer.point();
        self.buffer.insert_repeated_bytes(text, count)?;
        let end = self.buffer.point();
        if end > start {
            self.move_backward_unit(bytewise);
        }
        self.after_non_kill_command();
        self.record_vi_put(start, end, yank_len, after.then_some(point));
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prompt::Prompt;

    #[test]
    fn vi_kills_stay_separate_and_yank_pop_wraps_after_ten_slots() {
        let mut state = EditorState::new(Prompt::new(""), None);
        for byte in b'a'..=b'k' {
            state.push_kill(vec![byte], KillDirection::Forward, false);
        }
        assert!(state.yank());
        assert_eq!(state.buffer.as_bytes(), b"k");
        for &byte in b"jihgfedcbk" {
            assert!(state.yank_pop());
            assert_eq!(state.buffer.as_bytes(), &[byte]);
        }
    }
}
