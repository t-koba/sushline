use super::{EditorState, repeat};

#[derive(Debug, Clone, Default)]
pub(crate) struct KillRingState {
    pub(crate) kill_ring: Vec<Vec<u8>>,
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
    pub(crate) history_index: usize,
    pub(crate) arg: i32,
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
            self.kill.kill_ring.push(text);
        }
        self.kill.last_was_kill = true;
    }

    pub(crate) fn yank(&mut self) -> bool {
        self.kill.last_was_kill = false;
        self.kill.last_was_vi_put = false;
        let Some(index) = self.kill.kill_ring.len().checked_sub(1) else {
            self.kill.last_yank = None;
            return false;
        };
        let start = self.buffer.point();
        self.yank_from_index(index, false);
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

    pub(crate) fn yank_from_index(&mut self, index: usize, repeat_yank: bool) {
        let text = self.kill.kill_ring[index].clone();
        let start = self.buffer.point();
        if repeat_yank {
            repeat(self, |state| {
                state.buffer.insert_bytes(&text);
            });
        } else {
            self.buffer.insert_bytes(&text);
        }
        self.kill.last_yank = Some(YankState {
            start,
            end: self.buffer.point(),
            kill_index: index,
        });
        self.note_history_edit();
    }

    /// Length of the text the next vi put will yank, used to decide whether
    /// GNU keeps a put and its dot replay in one undo entry.
    pub(crate) fn vi_put_yank_len(&self) -> usize {
        if let Some(register) = self.vi.active_vi_register {
            self.vi
                .vi_registers
                .get(&register.to_ascii_lowercase())
                .map_or(0, Vec::len)
        } else {
            self.kill.kill_ring.last().map_or(0, Vec::len)
        }
    }

    /// GNU vi puts leave point on the last inserted character, like the
    /// position after typing the inserted text in insert mode.
    fn leave_point_on_put(&mut self, start: usize, bytewise: bool) {
        if self.buffer.point() > start {
            if bytewise {
                self.buffer.move_backward_byte();
            } else {
                self.buffer.move_backward();
            }
        }
    }

    pub(crate) fn vi_put(&mut self, bytewise: bool) -> bool {
        self.kill.last_was_kill = false;
        let start = self.buffer.point();
        if let Some(register) = self.vi.active_vi_register.take()
            && let Some(text) = self
                .vi
                .vi_registers
                .get(&register.to_ascii_lowercase())
                .cloned()
        {
            repeat(self, |state| {
                state.buffer.insert_bytes(&text);
            });
            self.kill.last_yank = None;
            self.leave_point_on_put(start, bytewise);
            self.note_history_edit();
            return true;
        }
        let yanked = self.put_from_kill_ring();
        if yanked {
            self.leave_point_on_put(start, bytewise);
        }
        yanked
    }

    pub(crate) fn vi_put_before(&mut self, bytewise: bool) -> bool {
        self.kill.last_was_kill = false;
        let start = self.buffer.point();
        if let Some(register) = self.vi.active_vi_register.take()
            && let Some(text) = self
                .vi
                .vi_registers
                .get(&register.to_ascii_lowercase())
                .cloned()
        {
            repeat(self, |state| {
                state.buffer.insert_bytes(&text);
            });
            self.kill.last_yank = None;
            self.leave_point_on_put(start, bytewise);
            self.note_history_edit();
            return true;
        }
        let yanked = self.put_from_kill_ring();
        if yanked {
            self.leave_point_on_put(start, bytewise);
        }
        yanked
    }

    fn put_from_kill_ring(&mut self) -> bool {
        let Some(index) = self.kill.kill_ring.len().checked_sub(1) else {
            self.kill.last_yank = None;
            return false;
        };
        self.yank_from_index(index, true);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prompt::Prompt;

    fn fresh_state() -> EditorState {
        EditorState::new(Prompt::new(""), None)
    }

    #[test]
    fn emacs_consecutive_kills_append() {
        let mut state = fresh_state();
        state.push_kill(b"foo".to_vec(), KillDirection::Forward, true);
        state.push_kill(b"bar".to_vec(), KillDirection::Forward, true);
        assert_eq!(state.kill.kill_ring.len(), 1);
        assert_eq!(state.kill.kill_ring[0], b"foobar".to_vec());
    }

    #[test]
    fn vi_consecutive_kills_stay_separate() {
        let mut state = fresh_state();
        state.push_kill(b"foo".to_vec(), KillDirection::Forward, false);
        // GNU vi mode never coalesces: second kill starts a new slot even
        // though the previous command was a kill.
        state.push_kill(b"bar".to_vec(), KillDirection::Forward, false);
        assert_eq!(state.kill.kill_ring.len(), 2);
        assert_eq!(state.kill.kill_ring[0], b"foo".to_vec());
        assert_eq!(state.kill.kill_ring[1], b"bar".to_vec());
    }

    #[test]
    fn ring_caps_at_ten_and_evicts_oldest() {
        let mut state = fresh_state();
        for i in 0..11 {
            state.kill.last_was_kill = false;
            state.push_kill(vec![b'a' + (i % 26) as u8], KillDirection::Forward, true);
        }
        assert_eq!(state.kill.kill_ring.len(), MAX_KILLS);
        // Oldest entry (`a`) evicted; newest ten remain.
        assert_eq!(state.kill.kill_ring[0], vec![b'b']);
        assert_eq!(state.kill.kill_ring[MAX_KILLS - 1], vec![b'k']);
    }
}
