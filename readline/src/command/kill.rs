use super::*;

fn record_kill_undo(state: &mut EditorState) {
    state.commit_pending_undo();
    state.record_undo();
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(super) fn apply_kill_command(
        &mut self,
        state: &mut EditorState,
        command: EditCommand,
        _key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        match command {
            EditCommand::BackwardKillLine => {
                record_kill_undo(state);
                let negative = state.take_numeric_arg().unwrap_or(1) < 0;
                let (killed, direction) = if negative {
                    (state.buffer.kill_to_end(), KillDirection::Forward)
                } else {
                    (state.buffer.kill_to_start(), KillDirection::Backward)
                };
                if killed.is_empty() && !negative {
                    self.ding()?;
                }
                if negative || !killed.is_empty() {
                    state.mark = Some(state.buffer.point());
                }
                state.push_kill(killed, direction, self.kill_append_allowed());
                Ok(EditorOutcome::Continue)
            }
            EditCommand::UnixWordRubout => {
                record_kill_undo(state);
                let count = state.take_numeric_arg().unwrap_or(1).max(1) as u32;
                let killed = state
                    .buffer
                    .delete_by_motion(count, LineBuffer::backward_unix_word);
                if killed.is_empty() {
                    self.ding()?;
                }
                state.push_kill(killed, KillDirection::Backward, self.kill_append_allowed());
                Ok(EditorOutcome::Continue)
            }
            EditCommand::BackwardKillWord | EditCommand::KillWord => {
                record_kill_undo(state);
                let Some(word_breaks) = self.editing_word_breaks(state, hooks)? else {
                    return Ok(EditorOutcome::Continue);
                };
                let unicode = !self.char_motion_is_bytewise();
                let arg = state.take_numeric_arg().unwrap_or(1);
                let backward = (command == EditCommand::BackwardKillWord) != arg.is_negative();
                let direction = if backward {
                    KillDirection::Backward
                } else {
                    KillDirection::Forward
                };
                let killed = state.buffer.delete_by_motion(arg.unsigned_abs(), |line| {
                    if backward {
                        line.backward_word(word_breaks.as_deref(), unicode)
                    } else {
                        line.forward_word(word_breaks.as_deref(), unicode)
                    }
                });
                // GNU word kills leave the Emacs mark at point after the kill.
                state.mark = Some(state.buffer.point());
                state.push_kill(killed, direction, self.kill_append_allowed());
                Ok(EditorOutcome::Continue)
            }
            EditCommand::CopyRegionAsKill => {
                if let Some((start, end)) = state.region_bounds() {
                    state.push_kill(
                        state.buffer.range_bytes(start, end),
                        KillDirection::Forward,
                        self.kill_append_allowed(),
                    );
                } else {
                    state.after_non_kill_command();
                }
                Ok(EditorOutcome::Continue)
            }
            EditCommand::KillLine => {
                record_kill_undo(state);
                if state.take_numeric_arg().unwrap_or(1) < 0 {
                    let killed = state.buffer.kill_to_start();
                    if killed.is_empty() {
                        self.ding()?;
                    }
                    state.push_kill(killed, KillDirection::Backward, self.kill_append_allowed());
                } else {
                    let killed = state.buffer.kill_to_end();
                    state.push_kill(killed, KillDirection::Forward, self.kill_append_allowed());
                }
                state.mark = Some(state.buffer.point());
                Ok(EditorOutcome::Continue)
            }
            EditCommand::KillRegion => {
                if let Some((start, end)) = state.region_bounds() {
                    record_kill_undo(state);
                    let killed = state.buffer.delete_range_bytes(start, end);
                    state.mark = None;
                    state.push_kill(killed, KillDirection::Forward, self.kill_append_allowed());
                } else {
                    state.after_non_kill_command();
                }
                Ok(EditorOutcome::Continue)
            }
            EditCommand::KillWholeLine => {
                record_kill_undo(state);
                let killed = state.buffer.kill_whole_line();
                state.push_kill(killed, KillDirection::Forward, self.kill_append_allowed());
                Ok(EditorOutcome::Continue)
            }
            EditCommand::UnixLineDiscard => {
                record_kill_undo(state);
                let killed = state.buffer.kill_to_start();
                if killed.is_empty() {
                    self.ding()?;
                } else {
                    state.mark = Some(state.buffer.point());
                }
                state.push_kill(killed, KillDirection::Backward, self.kill_append_allowed());
                Ok(EditorOutcome::Continue)
            }
            EditCommand::Yank => {
                record_kill_undo(state);
                if !state.yank() {
                    self.ding()?;
                }
                Ok(EditorOutcome::Continue)
            }
            EditCommand::YankPop => {
                // GNU's yank-pop only follows the plain `yank` command. Vi
                // insertion mode's C-y/yank-pop sequence does not cycle the
                // kill ring, and the failed pop is silent there.
                if self.keymap.current_builtin() == KeyMapName::ViInsert
                    && state.kill.last_yank.is_some()
                {
                    return Ok(EditorOutcome::Continue);
                }
                record_kill_undo(state);
                if !state.yank_pop() {
                    self.ding()?;
                }
                Ok(EditorOutcome::Continue)
            }
            _ => unreachable!("command group mismatch"),
        }
    }
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(super) fn apply_named_kill_command(
        &mut self,
        state: &mut EditorState,
        command: &str,
        _key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        match command {
            "copy-backward-word" | "copy-forward-word" => {
                let argument = state.take_numeric_arg().unwrap_or(1);
                let count = argument.unsigned_abs();
                let backward = (command == "copy-backward-word") != argument.is_negative();
                let Some(word_breaks) = self.editing_word_breaks(state, hooks)? else {
                    return Ok(EditorOutcome::Continue);
                };
                let unicode = !self.char_motion_is_bytewise();
                let (text, direction) = if backward {
                    (
                        state.buffer.copy_backward_words_by_count(
                            count,
                            word_breaks.as_deref(),
                            unicode,
                        ),
                        KillDirection::Backward,
                    )
                } else {
                    (
                        state.buffer.copy_forward_words_by_count(
                            count,
                            word_breaks.as_deref(),
                            unicode,
                        ),
                        KillDirection::Forward,
                    )
                };
                state.push_kill(text, direction, self.kill_append_allowed());
            }
            "insert-last-argument" | "yank-last-arg" => {
                record_kill_undo(state);
                let arg = state.take_numeric_arg();
                self.yank_history_arg(state, arg, hooks, true)?;
                state.after_non_kill_command();
            }
            "yank-nth-arg" => {
                record_kill_undo(state);
                let n = state.take_numeric_arg().unwrap_or(1);
                self.yank_history_arg(state, Some(n), hooks, false)?;
                state.after_non_kill_command();
            }
            "vi-yank-arg" => {
                record_kill_undo(state);
                let n = state
                    .numeric_arg
                    .take()
                    .map(|arg| if arg > 0 { arg - 1 } else { arg });
                self.yank_history_arg(state, n, hooks, false)?;
                state.after_non_kill_command();
            }
            "shell-backward-kill-word" | "shell-kill-word" => {
                record_kill_undo(state);
                let arg = state.take_numeric_arg().unwrap_or(1);
                let backward = (command == "shell-backward-kill-word") != arg.is_negative();
                let direction = if backward {
                    KillDirection::Backward
                } else {
                    KillDirection::Forward
                };
                let mut killed = Vec::new();
                for _ in 0..arg.unsigned_abs() {
                    let (spans, edited) =
                        self.completion_hook(state, hooks, shell_words::hook_token_spans)?;
                    if edited {
                        if killed.is_empty() {
                            return Ok(EditorOutcome::Continue);
                        }
                        break;
                    }
                    let point = state.buffer.point();
                    if !shell_words::move_shell_word(&mut state.buffer, spans.as_deref(), !backward)
                    {
                        break;
                    }
                    let next = state.buffer.point();
                    let (start, end) = (point.min(next), point.max(next));
                    let part = &state.buffer.as_bytes()[start..end];
                    if backward {
                        killed.extend(part.iter().rev().copied());
                    } else {
                        killed.extend_from_slice(part);
                    }
                    state.buffer.replace_range_bytes(start, end, b"");
                }
                if backward {
                    killed.reverse();
                }
                state.push_kill(killed, direction, self.kill_append_allowed());
            }
            "unix-filename-rubout" => {
                record_kill_undo(state);
                let count = state.take_numeric_arg().unwrap_or(1).max(1) as u32;
                let killed = state
                    .buffer
                    .delete_by_motion(count, LineBuffer::backward_filename_word);
                state.push_kill(killed, KillDirection::Backward, self.kill_append_allowed());
            }
            "vi-unix-word-rubout" => {
                record_kill_undo(state);
                let killed = state.buffer.vi_unix_word_rubout();
                state.push_kill(killed, KillDirection::Backward, self.kill_append_allowed());
            }
            _ => unreachable!("named command group mismatch"),
        }
        Ok(EditorOutcome::Continue)
    }
}
