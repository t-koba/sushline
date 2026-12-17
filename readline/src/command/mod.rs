use crate::buffer::LineBuffer;
use crate::editor::{Editor, EditorOutcome, ReadlineError};
use crate::hooks::{
    CommandContext, CommandEditor, CommandOperation, DisplayOperation, Edit, HookOperation, Hooks,
};
use crate::keymap::{EditCommand, KeyBinding, KeyMapName};
use crate::prompt::SavedPrompt;
use crate::state::*;
use crate::terminal::TerminalIo;
use history::{HistoryBackend, HistoryDirection};
use std::vec;

mod completion_cmd;
mod editing;
mod history_nav;
mod kill;
mod misc;
mod movement;
mod named;
mod shell_words;
mod typed;
mod vi;

#[derive(Clone, Copy)]
pub(crate) struct CharSearchBehavior {
    pub(crate) repeat: bool,
    pub(crate) keep_partial: bool,
}

use completion_cmd::named_completion_command;
pub(crate) use named::is_hook_invokable_named_command;

#[derive(Debug, Clone)]
pub(crate) struct CommandFrame {
    command: String,
    operations: vec::IntoIter<CommandOperation>,
}

#[derive(Debug, Clone)]
pub(crate) struct CommandKeyRequest {
    pub(crate) command: String,
    frames: Vec<CommandFrame>,
}

// Both callers skip empty groups before applying them.
pub(crate) fn apply_edit_group(state: &mut EditorState, edits: impl IntoIterator<Item = Edit>) {
    apply_edits(state, edits);
    let previous_len = state.undo.undo_stack.len();
    state.commit_pending_undo();
    if state.undo.undo_stack.len() != previous_len {
        // A later vi put must not coalesce with this explicit undo boundary.
        state.clear_vi_put_undo();
    }
}

fn apply_edits(state: &mut EditorState, edits: impl IntoIterator<Item = Edit>) {
    state.record_undo();
    for edit in edits {
        if let Some(line) = edit.line {
            state.buffer = LineBuffer::from_bytes(line);
        }
        if let Some(point) = edit.point {
            state.buffer.set_point(point);
        }
        if let Some(mark) = edit.mark {
            state.mark = mark;
        }
    }
}

pub(crate) fn undo_edits<T: TerminalIo, H: HistoryBackend>(
    editor: &mut Editor<T, H>,
    state: &mut EditorState,
    count: i32,
) -> Result<bool, ReadlineError> {
    let vi_active = editor.effective_editing_mode_is_vi();
    let bytewise = editor.char_motion_is_bytewise();
    let mut undone = false;
    for _ in 0..count {
        if !state.undo(vi_active, bytewise) {
            editor.ding()?;
            break;
        }
        undone = true;
    }
    Ok(undone)
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(crate) fn apply_display_operation(
        &mut self,
        state: &mut EditorState,
        operation: DisplayOperation,
    ) -> Result<(), ReadlineError> {
        // The completion dialog owns both the screen and its geometry.
        if state.completion.display.is_none() {
            match operation {
                DisplayOperation::ClearVisibleLine => self.erase_rendered_line(state)?,
                DisplayOperation::OnNewLine => Self::reset_display_frame(state),
                DisplayOperation::ForceDisplayUpdate => self.render(state)?,
                DisplayOperation::Crlf => self.end_display_output(state)?,
                DisplayOperation::Message(text) => {
                    self.move_below_rendered_line(state)?;
                    self.write_tracked(state, &text)?;
                    self.write_tracked_newline(state)?;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn apply_hook_operation(
        &mut self,
        state: &mut EditorState,
        operation: HookOperation,
        hooks: &mut impl Hooks,
    ) -> Result<bool, ReadlineError> {
        match operation {
            HookOperation::InvokeNamedCommand { name, count } => {
                return self.apply_invoked_named_command(state, &name, count, hooks);
            }
            HookOperation::InsertText(text) => {
                state.record_insert_undo(text.len() == 1, false, false);
                state.buffer.insert_bytes(&text);
                state.after_self_insert();
            }
            HookOperation::Apply(edit) => apply_edits(state, [edit]),
            HookOperation::Group(edits) => apply_edit_group(state, edits),
            HookOperation::RegisterUndoEdit {
                start,
                removed,
                restored,
            } => {
                state.register_undo_edit(start, &removed, &restored);
                return Ok(false); // Only undo history can change.
            }
            HookOperation::RingBell => {
                self.ding()?;
                return Ok(false);
            }
            HookOperation::Undo => return undo_edits(self, state, 1),
        }
        Ok(true)
    }

    pub(crate) fn apply_key_binding(
        &mut self,
        state: &mut EditorState,
        binding: KeyBinding,
        key: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        // Capture before execution: a macro may dispatch other bindings, and
        // the last of those (not the wrapper) must remain in the snapshot.
        state.input.executing_key_sequence.clear();
        state
            .input
            .executing_key_sequence
            .extend_from_slice(key.raw());
        self.apply_binding(state, binding, key.as_slice(), hooks)
    }

    pub(crate) fn apply_binding(
        &mut self,
        state: &mut EditorState,
        binding: KeyBinding,
        key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        // Prefixes and macro wrappers leave consecutive-command state to
        // the command they eventually dispatch, not individual input bytes.
        let (typed, named) = match &binding {
            KeyBinding::Command(command) => (Some(*command), None),
            KeyBinding::NamedCommand(name) => (None, Some(name.as_str())),
            KeyBinding::Macro(_) | KeyBinding::ApplicationCommand(_) => (None, None),
        };
        let prefix = matches!(binding, KeyBinding::Macro(_))
            || matches!(
                typed,
                Some(
                    EditCommand::DigitArgument
                        | EditCommand::UniversalArgument
                        | EditCommand::PrefixMeta
                )
            )
            || named == Some("vi-arg-digit");
        if !prefix {
            if !matches!(
                typed,
                Some(EditCommand::HistorySearchBackward | EditCommand::HistorySearchForward)
            ) && !matches!(
                named,
                Some("history-substring-search-backward" | "history-substring-search-forward")
            ) {
                state.search.history_navigation_needle = None;
            }
            if !matches!(
                named,
                Some("insert-last-argument" | "yank-last-arg" | "yank-nth-arg" | "vi-yank-arg")
            ) {
                state.completion.last_yank_arg = None;
            }
            if typed != Some(EditCommand::TabComplete)
                && !matches!(named, Some("complete" | "vi-complete" | "bash-vi-complete"))
            {
                state.completion.last_attempt = None;
            }
        }
        state.record_macro_binding(key, &binding);
        state.input.applied_command =
            !matches!(binding, KeyBinding::Command(EditCommand::SelfInsert));
        match binding {
            KeyBinding::Command(command) => self.apply_command(state, command, key, hooks),
            KeyBinding::NamedCommand(command) => {
                self.apply_named_command(state, &command, key, key, hooks)
            }
            KeyBinding::Macro(text) => {
                // Inputrc macro bindings ignore numeric arguments; clear the
                // prefix before any command in the expansion can consume it.
                state.take_numeric_arg();
                state.completion.menu_completion = None;
                if state.macro_state.inputrc_macro_depth >= MAX_INPUTRC_MACRO_DEPTH {
                    return Ok(EditorOutcome::MacroOverflow);
                }
                // Keyboard-macro recording captures nested inputrc expansions
                // in execution order: the outer trigger is already recorded
                // above, and the expansion below records nested triggers and
                // every insert byte (typed runs still coalesce outside the
                // expansion). Only keyboard-macro replay suppresses
                // recording; inputrc depth only bypasses that coalescing.
                state.macro_state.inputrc_macro_depth += 1;
                let result = self.dispatch_macro_bytes(state, &text, hooks);
                state.macro_state.inputrc_macro_depth -= 1;
                if !state.macro_state.replaying_macro {
                    state.macro_state.last_recorded_self_insert = false;
                }
                let outcome = result?;
                match outcome {
                    EditorOutcome::MacroOverflow => {
                        if state.macro_state.inputrc_macro_depth == 0 {
                            // Outermost inputrc macro frame: abort every
                            // active macro suffix, keep physical bytes queued
                            // by the caller, and report the limit once.
                            // Only the buffered key prefix can belong to the
                            // discarded macro suffix, so clear that pending
                            // dispatch state and leave other state intact.
                            state.input.pending_key.clear();
                            state.input.prefix_meta_command_len = 0;
                            self.write_diagnostic_below_rendered_line(
                                state,
                                "readline: maximum macro execution nesting level exceeded",
                            )?;
                            self.ding()?;
                            Ok(EditorOutcome::Continue)
                        } else {
                            Ok(EditorOutcome::MacroOverflow)
                        }
                    }
                    EditorOutcome::MacroAborted => {
                        if state.macro_state.inputrc_macro_depth == 0 {
                            // Abort already rang once; discard the remaining
                            // active macro suffixes without another bell or
                            // diagnostic and keep physical bytes queued by
                            // the caller. Only the buffered key prefix can
                            // belong to the discarded macro suffix.
                            state.input.pending_key.clear();
                            state.input.prefix_meta_command_len = 0;
                            Ok(EditorOutcome::Continue)
                        } else {
                            Ok(EditorOutcome::MacroAborted)
                        }
                    }
                    outcome => Ok(outcome),
                }
            }
            KeyBinding::ApplicationCommand(command) => {
                self.apply_application_command(state, &command, key, hooks)
            }
        }
    }

    /// Invoke an embedder-owned command with the same context and operation
    /// handling as a `KeyBinding::ApplicationCommand` binding.
    pub(crate) fn apply_application_command(
        &mut self,
        state: &mut EditorState,
        command: &str,
        key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        state.completion.menu_completion = None;
        let argument = state.take_numeric_arg();
        let frame =
            self.collect_command_frame(state, command.to_owned(), argument, key, |ctx, editor| {
                hooks.on_command(ctx, editor)
            })?;
        self.run_command_frames(state, vec![frame], hooks)
    }

    pub(crate) fn resume_application_command(
        &mut self,
        state: &mut EditorState,
        byte: Option<u8>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        if let Some(byte) = byte {
            state.record_macro_raw_key(byte);
        }
        let CommandKeyRequest {
            command,
            mut frames,
        } = state.input.command_key.take().expect("pending key request");
        let defer_byte_count_auto_accept =
            std::mem::take(&mut state.input.defer_byte_count_auto_accept);
        frames.push(
            self.collect_command_frame(state, command, None, &[], |ctx, editor| {
                hooks.on_command_key(ctx, byte, editor)
            })?,
        );
        state.input.defer_byte_count_auto_accept = defer_byte_count_auto_accept;
        self.run_command_frames(state, frames, hooks)
    }

    fn collect_command_frame(
        &mut self,
        state: &mut EditorState,
        command: String,
        argument: Option<i32>,
        key: &[u8],
        invoke: impl FnOnce(CommandContext<'_>, &mut CommandEditor<'_>),
    ) -> Result<CommandFrame, ReadlineError> {
        let context = CommandContext {
            command: &command,
            line: state.buffer.as_bytes(),
            point: state.buffer.point(),
            mark: state.mark,
            undo_list: &state.undo.undo_stack,
            argument,
            key,
            editing_mode: self.effective_editing_mode(),
            keymap: self.keymap.current().clone(),
        };
        let history_before = (self.history.len(), self.variables.history_size_limit());
        let screen_size = self.current_read_screen_size(state);
        let mut editor = CommandEditor {
            operations: Vec::new(),
            invocation_key: key,
            event_interval: state.event_interval,
            runtime: self.active_read_configuration(state),
            saved_prompt: SavedPrompt::capture(&state.prompt),
            screen_size,
        };
        invoke(context, &mut editor);
        state.event_interval = editor.event_interval;
        let operations = editor.operations.into_iter();
        self.finish_active_configuration(state, history_before)?;
        Ok(CommandFrame {
            command,
            operations,
        })
    }

    pub(crate) fn finish_active_configuration(
        &mut self,
        state: &mut EditorState,
        history_before: (usize, Option<usize>),
    ) -> Result<(), ReadlineError> {
        let removed = history_before.0.saturating_sub(self.history.len());
        if removed != 0 {
            state.shift_history_indices(removed);
        }
        if history_before.1 != self.variables.history_size_limit() {
            self.enforce_history_size_limit(Some(state));
        }
        self.report_inputrc_diagnostics(Some(state))?;
        Ok(())
    }

    pub(crate) fn resume_after_completion(
        &mut self,
        state: &mut EditorState,
        hooks: &mut impl Hooks,
    ) -> Result<Option<EditorOutcome>, ReadlineError> {
        use crate::hooks::CompletionContinuation;
        match state.input.completion_continuation.take() {
            Some(CompletionContinuation::Command(frames)) => {
                return self.run_command_frames(state, frames, hooks).map(Some);
            }
            Some(CompletionContinuation::Hook(frame)) => {
                state.input.defer_byte_count_auto_accept = false;
                self.run_hook_frame(state, frame, hooks)?;
            }
            None if !state.input.idle_accept => return Ok(None),
            None => {}
        }
        Ok(Some(if state.auto_accept_ready() {
            EditorOutcome::Accepted(state.buffer.as_bytes().to_vec())
        } else {
            EditorOutcome::Continue
        }))
    }

    fn run_command_frames(
        &mut self,
        state: &mut EditorState,
        mut frames: Vec<CommandFrame>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let mut posted_message = false;
        let mut accept = false;
        let mut defer_byte_count_auto_accept =
            std::mem::take(&mut state.input.defer_byte_count_auto_accept);
        while let Some(frame) = frames.last_mut() {
            let Some(operation) = frame.operations.next() else {
                frames.pop();
                continue;
            };
            match operation {
                CommandOperation::QueueInput(bytes) => self.queue_input_after_buffered(bytes),
                CommandOperation::AcceptLineHint => {
                    let suffix = state.display.take_matching_line_hint(&state.buffer);
                    if !state.line_is_hidden()
                        && let Some(suffix) = suffix
                    {
                        state.record_undo();
                        state.undo.pending_insert_undo_point = Some(state.buffer.point());
                        let end = state.buffer.as_bytes().len();
                        state.buffer.replace_range_bytes(end, end, &suffix);
                    }
                }
                CommandOperation::Message(text) => {
                    if !posted_message {
                        self.move_below_rendered_line(state)?;
                        posted_message = true;
                    }
                    self.write_tracked(state, &text)?;
                    self.write_tracked_newline(state)?;
                }
                CommandOperation::SetMessage(text) => self.set_application_message(state, &text)?,
                CommandOperation::ClearMessage => self.clear_application_message(state)?,
                CommandOperation::SetPrompt(prompt) => {
                    state.prompt = prompt;
                    self.render(state)?;
                    posted_message = posted_message && !Self::frame_redrawn_before_message(state);
                }
                CommandOperation::SetExactByteCountLimit(limit) => {
                    state.byte_count_limit = Some(ByteCountLimit::Bytewise(limit));
                    defer_byte_count_auto_accept = true;
                }
                CommandOperation::SetExactCharCountLimit(limit) => {
                    state.set_exact_char_count_limit(limit);
                    defer_byte_count_auto_accept = true;
                }
                CommandOperation::SetScreenSize(size) => {
                    // Hook-staged geometry never repaints: record the size
                    // (the hook already reads it back from its staged copy)
                    // and leave the frame alone. The normal post-command
                    // redisplay, an explicit forced update, or later typing
                    // draws at the new geometry. Only host-driven resizes
                    // repaint through the clear-and-redraw path.
                    self.screen_size_override = Some(size);
                    state.display.last_terminal_size = Some(size);
                }
                CommandOperation::ListCompletions(key) => {
                    self.list_completions(state, Some(&key), hooks)?;
                    posted_message = posted_message && !Self::frame_redrawn_before_message(state);
                    if state.completion.display.is_some() {
                        debug_assert!(state.input.completion_continuation.is_none());
                        state.input.completion_continuation =
                            Some(crate::hooks::CompletionContinuation::Command(frames));
                        break;
                    }
                }
                CommandOperation::AcceptLine => {
                    accept = true;
                    break;
                }
                CommandOperation::Display(operation) => {
                    self.apply_display_operation(state, operation)?;
                    posted_message = posted_message && !Self::frame_redrawn_before_message(state)
                }
                CommandOperation::Shared(operation) => {
                    self.apply_hook_operation(state, operation, hooks)?;
                }
                CommandOperation::RequestKey => {
                    let command = frame.command.clone();
                    if frame.operations.len() == 0 {
                        frames.pop();
                    }
                    state.input.command_key = Some(CommandKeyRequest { command, frames });
                    break;
                }
                CommandOperation::InvokeApplicationCommand(command) => {
                    if frame.operations.len() == 0 {
                        frames.pop();
                    }
                    frames.push(self.collect_command_frame(
                        state,
                        command,
                        None,
                        &[],
                        |ctx, editor| hooks.on_command(ctx, editor),
                    )?);
                }
            }
        }
        if posted_message {
            // Redraw from below the messages rather than clearing them with the old frame.
            state.display.rendered_rows = 0;
            state.display.rendered_cursor_row = 0;
            state.display.has_rendered_frame = false;
        }
        // Like motion, returning from a hook leaves an insert run resumable.
        state.after_cursor_motion();
        if state.input.command_key.is_some() || state.input.completion_continuation.is_some() {
            state.input.defer_byte_count_auto_accept = defer_byte_count_auto_accept;
        }
        if accept {
            // Accepted input skips the normal post-command redisplay.
            self.render(state)?;
            Ok(EditorOutcome::Accepted(state.buffer.as_bytes().to_vec()))
        } else if state.auto_accept_ready() {
            // A hook update to the per-read cutoff is checked after its queued
            // operations finish, including any suspended key or completion
            // continuation, so a lowered limit accepts here with the batch
            // tail left for the next read.
            Ok(EditorOutcome::Accepted(state.buffer.as_bytes().to_vec()))
        } else {
            Ok(EditorOutcome::Continue)
        }
    }
}
