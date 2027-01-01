use super::*;

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    /// A zero-width vi change is replayed without its trailing ESC: in vi
    /// command mode the ESC backs point onto the inserted text, but GNU
    /// leaves the redo point after it, so a later dot edits the next span.
    fn vi_change_replay_omits_escape(change: &ViChange) -> bool {
        let body = &change.keys;
        if change.exit != b"\x1b" {
            return false;
        }
        let motion = body
            .iter()
            .position(|byte| !byte.is_ascii_digit())
            .unwrap_or(body.len());
        body.get(motion) == Some(&b'c')
            && matches!(body.get(motion + 1), Some(b'0' | b'h' | b'b' | b'B' | b'^'))
    }

    pub(crate) fn replay_vi_change(
        &mut self,
        state: &mut EditorState,
        original_change: std::sync::Arc<ViChange>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        state.vi.replaying_vi_change = true;
        let result = self.run_vi_change(state, &original_change, hooks);
        state.restore_vi_redo(original_change);
        state.vi.replaying_vi_change = false;
        match result? {
            outcome @ (EditorOutcome::MacroOverflow | EditorOutcome::MacroAborted) => {
                self.unwind_replay(state, outcome)
            }
            outcome => Ok(outcome),
        }
    }

    fn run_vi_change(
        &mut self,
        state: &mut EditorState,
        original_change: &ViChange,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let omit_escape = Self::vi_change_replay_omits_escape(original_change);
        if omit_escape {
            state.vi.zero_width_redo_replays += 1;
        }
        let mut outcome = self.replay_vi_keys(state, &original_change.keys, hooks)?;
        if matches!(outcome, EditorOutcome::Continue) {
            // Pasted and quoted text can contain newlines, ESC or bound keys.
            // Dispatch only the recorded command and its exit as keystrokes.
            if !original_change.text.is_empty()
                && self.keymap.current_builtin() == KeyMapName::ViInsert
            {
                // R can mix replacement and insertion. Replace the recorded
                // span once; the byte length of the text says nothing about it.
                let start = state.buffer.point();
                let units = original_change.overwrite_units;
                self.begin_literal_insert(state, original_change.text.len() == 1, units != 0);
                let bytewise = self.char_motion_is_bytewise();
                for _ in 0..units {
                    if !state.move_forward_unit(bytewise) {
                        break;
                    }
                }
                state.buffer.replace_range_bytes(
                    start,
                    state.buffer.point(),
                    &original_change.text,
                );
                state.after_self_insert();
            }
            if omit_escape {
                state.finish_vi_insert_change(&[]);
                self.keymap.set_current(KeyMapName::ViCommand);
                state.after_non_kill_command();
                if state.vi.zero_width_redo_replays > 1 {
                    state.record_noop_undo();
                }
            } else if !original_change.exit.is_empty() {
                // The exit is one complete binding. Waiting for a longer ESC
                // sequence would finish this synthetic insertion on the next
                // real key, overwriting the restored redo with empty text.
                outcome =
                    self.handle_unbound(state, KeyBytes::new(&original_change.exit), hooks)?;
            }
        }
        Ok(outcome)
    }

    fn replay_vi_keys(
        &mut self,
        state: &mut EditorState,
        mut rest: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let valid_utf8 = std::str::from_utf8(rest).is_ok();
        while !rest.is_empty() {
            let (unit, tail) = if valid_utf8 {
                split_first_unit(rest)
            } else {
                split_first_byte(rest)
            };
            let outcome = self.handle_bytes(state, unit, hooks)?;
            if !matches!(outcome, EditorOutcome::Continue) {
                return Ok(outcome);
            }
            rest = tail;
        }
        Ok(EditorOutcome::Continue)
    }

    pub(super) fn handle_pending_vi_mark(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<Option<EditorOutcome>, ReadlineError> {
        let Some(action) = state.vi.pending_vi_mark.take() else {
            return Ok(None);
        };

        // GNU Readline's vi mark commands read one byte, so a multibyte
        // name is not a name: the byte rings and the rest of the character
        // arrives as ordinary input.
        // Fragmentation-invariant: only the first byte answers the pending
        // mark; trailing bytes are separate input like split reads.
        let (first, rest) = split_first_byte(input.as_slice());
        state.record_macro_raw_keys(first);
        let outcome = self.handle_pending_vi_mark_single(state, action, first)?;
        if !rest.is_empty() {
            let remainder_outcome = self.handle_key_bytes(state, input.suffix(1), hooks)?;
            return Ok(Some(remainder_outcome));
        }
        Ok(Some(outcome))
    }

    fn handle_pending_vi_mark_single(
        &mut self,
        state: &mut EditorState,
        action: ViMarkAction,
        bytes: &[u8],
    ) -> Result<EditorOutcome, ReadlineError> {
        let Ok(text) = std::str::from_utf8(bytes) else {
            self.ding()?;
            return Ok(EditorOutcome::Continue);
        };

        // GNU Readline names a vi mark by a lowercase ASCII letter, and
        // rings for any other name.
        if let Some(ch) = text.chars().find(|ch| ch.is_ascii_lowercase()) {
            match action {
                ViMarkAction::Set => {
                    state.vi.vi_marks.insert(ch, state.buffer.point());
                }
                ViMarkAction::Goto => {
                    let op_start = state.vi.pending_mark_operator.take();
                    if let Some(point) = state.vi.vi_marks.get(&ch).copied() {
                        state.buffer.set_point(point);
                        self.finish_vi_motion_operator(state, op_start, bytes, false, None);
                        state.input.changed_display = true;
                    } else {
                        state.cancel_pending_command();
                        self.ding()?;
                    }
                }
            }
            state.after_non_kill_command();
            state.consume_numeric_arg_unless_prefix();
        } else {
            self.ding()?;
            state.consume_numeric_arg_unless_prefix();
        }

        Ok(EditorOutcome::Continue)
    }

    pub(super) fn handle_pending_vi_register(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<Option<EditorOutcome>, ReadlineError> {
        if !state.vi.pending_vi_register {
            return Ok(None);
        }
        state.vi.pending_vi_register = false;

        // The register is named by one byte, like the vi mark commands:
        // a multibyte name is not a name and the rest of the character
        // arrives as ordinary input.
        // Fragmentation-invariant: only the first byte selects the register;
        // trailing bytes are separate input like split reads.
        let (first, rest) = split_first_byte(input.as_slice());
        state.record_macro_raw_keys(first);
        let outcome = self.handle_pending_vi_register_single(state, first)?;
        if !rest.is_empty() {
            let remainder_outcome = self.handle_key_bytes(state, input.suffix(1), hooks)?;
            return Ok(Some(remainder_outcome));
        }
        Ok(Some(outcome))
    }

    fn handle_pending_vi_register_single(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
    ) -> Result<EditorOutcome, ReadlineError> {
        let Ok(text) = std::str::from_utf8(bytes) else {
            self.ding()?;
            state.consume_numeric_arg_unless_prefix();
            return Ok(EditorOutcome::Continue);
        };

        if let Some(ch) = text.chars().find(|ch| !ch.is_control()) {
            state.vi.active_vi_register = Some(ch);
            state.after_non_kill_command();
            state.consume_numeric_arg_unless_prefix();
        } else {
            self.ding()?;
            state.consume_numeric_arg_unless_prefix();
        }

        Ok(EditorOutcome::Continue)
    }

    pub(super) fn handle_pending_char_search(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<Option<EditorOutcome>, ReadlineError> {
        if state.vi.pending_char_search.is_none() {
            return Ok(None);
        }
        // An ESC target is a literal search target here, unlike the vi
        // mark and register names: the search fails and rings, and any
        // following sequence tail dispatches ordinarily (see the bash
        // oracle fixtures for char search with an ESC target).
        let bytewise = self.variables.is_on("byte-oriented");
        let mut joined = Vec::new();
        let Some((first, rest)) =
            take_pending_character(state, input.as_slice(), bytewise, &mut joined)
        else {
            return Ok(Some(EditorOutcome::Continue));
        };
        let Some(search) = state.vi.pending_char_search.take() else {
            return Ok(None);
        };
        let count = state.vi.pending_char_search_count.take().unwrap_or(1);
        let search = if count < 0 { search.reversed() } else { search };
        let op_start = state.vi.pending_char_search_operator.take();

        // Fragmentation-invariant: only the first character is the search
        // key; trailing bytes are separate input like split reads.
        state.record_character_argument(first);
        if let Some(ch) = char_search_key(first) {
            let success = self.apply_char_search(
                state,
                search,
                ch,
                count.unsigned_abs() as usize,
                bytewise,
                crate::command::CharSearchBehavior {
                    repeat: false,
                    keep_partial: op_start.is_some(),
                },
            )?;
            // GNU remembers the target even when the first search fails:
            // `,` can then repeat it in the opposite direction.
            state.vi.last_char_search = Some((search, ch));
            if success {
                let widen = matches!(
                    search,
                    crate::state::CharSearchMode::Forward | crate::state::CharSearchMode::Backward
                );
                self.finish_vi_motion_operator(state, op_start, first, true, widen.then_some(ch));
                state.after_non_kill_command();
                state.consume_numeric_arg_unless_prefix();
                state.input.changed_display = true;
            } else {
                // GNU rings again when a pending operator loses its motion.
                if op_start.is_some() {
                    self.ding()?;
                }
                state.cancel_pending_command();
            }
        } else {
            state.cancel_pending_command();
            if op_start.is_some() {
                self.ding()?;
            }
            self.ding()?;
            if first == [0x1b] {
                // The failed search consumed ESC, but GNU still lets that ESC
                // start a fresh key sequence: a following CSI/SS3 arrow moves
                // the cursor. Re-inject it as a keymap prefix.
                self.handle_key_dispatch(state, input.slice(0..1), hooks)?;
            }
        }

        if !rest.is_empty() {
            let remainder_outcome = self.handle_character_suffix(state, input, rest, hooks)?;
            return Ok(Some(remainder_outcome));
        }
        Ok(Some(EditorOutcome::Continue))
    }
}
