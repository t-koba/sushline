use std::sync::Arc;

use super::EditorState;

#[derive(Debug, Clone, Default)]
pub(crate) struct KillRingState {
    pub(crate) kill_ring: Vec<Arc<Vec<u8>>>,
    pub(crate) last_was_kill: bool,
    pub(crate) last_yank: Option<YankState>,
    pub(crate) last_was_vi_put: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct YankState {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) kill_index: usize,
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
            && let Some(last) = self.kill.kill_ring.last_mut()
        {
            let last = Arc::make_mut(last);
            match direction {
                KillDirection::Forward => last.extend_from_slice(&text),
                KillDirection::Backward => {
                    last.splice(0..0, text.iter().copied());
                }
            }
        } else {
            if self.kill.kill_ring.len() >= MAX_KILLS {
                self.kill.kill_ring.remove(0);
            }
            self.kill.kill_ring.push(Arc::new(text));
        }
        self.kill.last_was_kill = true;
    }

    pub(crate) fn yank(&mut self) -> bool {
        self.commit_pending_undo();
        self.kill.last_was_kill = false;
        self.kill.last_was_vi_put = false;
        let Some(index) = self.kill.kill_ring.len().checked_sub(1) else {
            self.kill.last_yank = None;
            return false;
        };
        let start = self.buffer.point();
        self.buffer.insert_bytes(&self.kill.kill_ring[index]);
        self.record_insertion(start);
        self.kill.last_yank = Some(YankState {
            start,
            end: self.buffer.point(),
            kill_index: index,
        });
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
        let Some(last_yank) = self.kill.last_yank else {
            return false;
        };
        if self.kill.kill_ring.is_empty() {
            self.kill.last_yank = None;
            return false;
        }

        let next_index = if last_yank.kill_index == 0 {
            self.kill.kill_ring.len() - 1
        } else {
            last_yank.kill_index - 1
        };
        let text = self.kill.kill_ring[next_index].clone();
        self.buffer
            .replace_range_bytes(last_yank.start, last_yank.end, &text);
        self.kill.last_yank = Some(YankState {
            start: last_yank.start,
            end: last_yank.start + text.len(),
            kill_index: next_index,
        });
        self.note_history_edit();
        true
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
            .or_else(|| self.kill.kill_ring.last().map(Arc::as_ref))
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
