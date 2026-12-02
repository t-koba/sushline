use crate::buffer::LineBuffer;
use crate::editor::{Editor, EditorOutcome, ReadlineError};
use crate::hooks::{CommandContext, Edit, Hooks};
use crate::keymap::{EditCommand, KeyBinding, KeyMapName};
use crate::state::*;
use crate::terminal::TerminalIo;
use history::HistoryDirection;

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

pub(crate) fn apply_edit(state: &mut EditorState, edit: Edit) {
    state.record_undo();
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

impl<T> Editor<T>
where
    T: TerminalIo,
{
    pub(crate) fn apply_binding(
        &mut self,
        state: &mut EditorState,
        binding: KeyBinding,
        key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        // Navigation searches keep the original needle until another command
        // runs. Argument/key prefixes and macro wrappers are not commands that
        // end the sequence; their eventual dispatched command decides that.
        let continues_history_search = match &binding {
            KeyBinding::Command(
                EditCommand::HistorySearchBackward
                | EditCommand::HistorySearchForward
                | EditCommand::DigitArgument
                | EditCommand::UniversalArgument
                | EditCommand::PrefixMeta,
            )
            | KeyBinding::Macro(_) => true,
            KeyBinding::NamedCommand(command) => matches!(
                command.as_str(),
                "history-substring-search-backward"
                    | "history-substring-search-forward"
                    | "vi-arg-digit"
            ),
            _ => false,
        };
        if !continues_history_search {
            state.search.history_navigation_needle = None;
        }
        // Only consecutive history-argument yanks share a replacement range.
        // Prefixes and macro wrappers leave that decision to their command.
        let continues_yank_arg = match &binding {
            KeyBinding::Command(
                EditCommand::DigitArgument
                | EditCommand::UniversalArgument
                | EditCommand::PrefixMeta,
            )
            | KeyBinding::Macro(_) => true,
            KeyBinding::NamedCommand(command) => matches!(
                command.as_str(),
                "insert-last-argument"
                    | "yank-last-arg"
                    | "yank-nth-arg"
                    | "vi-yank-arg"
                    | "vi-arg-digit"
            ),
            _ => false,
        };
        if !continues_yank_arg {
            state.completion.last_yank_arg = None;
        }
        state.record_macro_binding(key, &binding);
        state.input.applied_command =
            !matches!(binding, KeyBinding::Command(EditCommand::SelfInsert));
        match binding {
            KeyBinding::Command(command) => self.apply_command(state, command, key, hooks),
            KeyBinding::NamedCommand(command) => {
                self.apply_named_command(state, &command, key, hooks)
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
                let result = self.handle_bytes(state, &text, hooks);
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

    /// Invoke an embedder-owned command with the same context and edit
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
        let context = CommandContext {
            command,
            line: state.buffer.as_bytes(),
            point: state.buffer.point(),
            mark: state.mark,
            argument,
            key,
            keymap: self.keymap.current(),
        };
        if let Some(edit) = hooks.on_command(context) {
            apply_edit(state, edit);
        }
        state.after_non_kill_command();
        Ok(EditorOutcome::Continue)
    }
}
