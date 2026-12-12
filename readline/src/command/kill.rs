use super::*;

fn record_kill_undo(state: &mut EditorState) {
    state.commit_pending_undo();
    state.record_undo();
}

/// GNU word kills leave the Emacs mark at point after the kill.
fn set_word_kill_mark(state: &mut EditorState) {
    state.mark = Some(state.buffer.point());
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
                let argument = state.take_numeric_arg().unwrap_or(1);
                let count = if argument > 0 { argument as u32 } else { 1 };
                let mut killed = Vec::new();
                for _ in 0..count {
                    let part = state.buffer.unix_word_rubout();
                    if part.is_empty() {
                        break;
                    }
                    killed.splice(0..0, part);
                }
                if killed.is_empty() {
                    self.ding()?;
                }
                state.push_kill(killed, KillDirection::Backward, self.kill_append_allowed());
                Ok(EditorOutcome::Continue)
            }
            EditCommand::BackwardKillWord => {
                record_kill_undo(state);
                let mut killed = Vec::new();
                let Some(word_breaks) = self.editing_word_breaks(state, hooks)? else {
                    return Ok(EditorOutcome::Continue);
                };
                let unicode = !self.char_motion_is_bytewise();
                let direction = repeat_signed_collect_bytes(
                    state,
                    |state| {
                        state
                            .buffer
                            .backward_kill_word(word_breaks.as_deref(), unicode)
                    },
                    |state| state.buffer.kill_word(word_breaks.as_deref(), unicode),
                    |part, out| {
                        out.splice(0..0, part);
                    },
                    |part, out| out.extend(part),
                    (KillDirection::Backward, KillDirection::Forward),
                    &mut killed,
                );
                set_word_kill_mark(state);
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
            EditCommand::KillWord => {
                record_kill_undo(state);
                let mut killed = Vec::new();
                let Some(word_breaks) = self.editing_word_breaks(state, hooks)? else {
                    return Ok(EditorOutcome::Continue);
                };
                let unicode = !self.char_motion_is_bytewise();
                let direction = repeat_signed_collect_bytes(
                    state,
                    |state| state.buffer.kill_word(word_breaks.as_deref(), unicode),
                    |state| {
                        state
                            .buffer
                            .backward_kill_word(word_breaks.as_deref(), unicode)
                    },
                    |part, out| out.extend(part),
                    |part, out| {
                        out.splice(0..0, part);
                    },
                    (KillDirection::Forward, KillDirection::Backward),
                    &mut killed,
                );
                set_word_kill_mark(state);
                state.push_kill(killed, direction, self.kill_append_allowed());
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
            "shell-backward-kill-word" => {
                record_kill_undo(state);
                let arg = state.take_numeric_arg().unwrap_or(1);
                let direction = if arg < 0 {
                    KillDirection::Forward
                } else {
                    KillDirection::Backward
                };
                let ((buffer, killed), edited) =
                    self.completion_hook(state, hooks, |hooks, editor| {
                        let mut buffer = editor.state.buffer.clone();
                        let mut killed = Vec::new();
                        if arg < 0 {
                            for _ in 0..arg.unsigned_abs() {
                                killed.extend(shell_words::kill_shell_forward_word(
                                    &mut buffer,
                                    hooks,
                                    editor,
                                ));
                                if editor.has_queued_explicit_edit() {
                                    break;
                                }
                            }
                        } else {
                            for _ in 0..arg.unsigned_abs() {
                                let part = shell_words::kill_shell_backward_word(
                                    &mut buffer,
                                    hooks,
                                    editor,
                                );
                                killed.splice(0..0, part);
                                if editor.has_queued_explicit_edit() {
                                    break;
                                }
                            }
                        }
                        (buffer, killed)
                    })?;
                if edited {
                    return Ok(EditorOutcome::Continue);
                }
                state.buffer = buffer;
                state.push_kill(killed, direction, self.kill_append_allowed());
            }
            "shell-kill-word" => {
                record_kill_undo(state);
                let arg = state.take_numeric_arg().unwrap_or(1);
                let direction = if arg < 0 {
                    KillDirection::Backward
                } else {
                    KillDirection::Forward
                };
                let ((buffer, killed), edited) =
                    self.completion_hook(state, hooks, |hooks, editor| {
                        let mut buffer = editor.state.buffer.clone();
                        let mut killed = Vec::new();
                        if arg < 0 {
                            for _ in 0..arg.unsigned_abs() {
                                let part = shell_words::kill_shell_backward_word(
                                    &mut buffer,
                                    hooks,
                                    editor,
                                );
                                killed.splice(0..0, part);
                                if editor.has_queued_explicit_edit() {
                                    break;
                                }
                            }
                        } else {
                            for _ in 0..arg.unsigned_abs() {
                                killed.extend(shell_words::kill_shell_forward_word(
                                    &mut buffer,
                                    hooks,
                                    editor,
                                ));
                                if editor.has_queued_explicit_edit() {
                                    break;
                                }
                            }
                        }
                        (buffer, killed)
                    })?;
                if edited {
                    return Ok(EditorOutcome::Continue);
                }
                state.buffer = buffer;
                state.push_kill(killed, direction, self.kill_append_allowed());
            }
            "unix-filename-rubout" => {
                record_kill_undo(state);
                let argument = state.take_numeric_arg().unwrap_or(1);
                let count = if argument > 0 { argument as u32 } else { 1 };
                let mut killed = Vec::new();
                for _ in 0..count {
                    let part = state.buffer.backward_kill_filename_word();
                    if part.is_empty() {
                        break;
                    }
                    killed.splice(0..0, part);
                }
                state.push_kill(killed, KillDirection::Backward, self.kill_append_allowed());
            }
            "vi-unix-word-rubout" => {
                record_kill_undo(state);
                let unicode = !self.char_motion_is_bytewise();
                let killed = state.buffer.backward_kill_word(None, unicode);
                state.push_kill(killed, KillDirection::Backward, self.kill_append_allowed());
            }
            _ => unreachable!("named command group mismatch"),
        }
        Ok(EditorOutcome::Continue)
    }
}
