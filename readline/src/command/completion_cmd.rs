use super::*;
use crate::completion::display::common_prefix_bytes;
use crate::completion::quoting::completion_quote_state;
use crate::completion::{CompletionCandidate, CompletionContext, CompletionType};
use crate::hooks::HookEditor;
use history::expansion::{HistoryExpansionPolicy, command_words};

#[derive(Clone, Copy)]
pub(super) struct CompletionCommand {
    pub(super) completion_type: CompletionType,
    pub(super) record_undo: bool,
}

const NAMED_COMPLETION_COMMANDS: &[(&str, CompletionCommand)] = &[
    (
        "bash-vi-complete",
        CompletionCommand {
            completion_type: CompletionType::ViComplete,
            record_undo: true,
        },
    ),
    (
        "complete-command",
        CompletionCommand {
            completion_type: CompletionType::Command,
            record_undo: true,
        },
    ),
    (
        "complete-filename",
        CompletionCommand {
            completion_type: CompletionType::Filename,
            record_undo: true,
        },
    ),
    (
        "complete-hostname",
        CompletionCommand {
            completion_type: CompletionType::Hostname,
            record_undo: true,
        },
    ),
    (
        "complete-username",
        CompletionCommand {
            completion_type: CompletionType::Username,
            record_undo: true,
        },
    ),
    (
        "complete-variable",
        CompletionCommand {
            completion_type: CompletionType::Variable,
            record_undo: true,
        },
    ),
    (
        "glob-complete-word",
        CompletionCommand {
            completion_type: CompletionType::GlobCompleteWord,
            record_undo: true,
        },
    ),
    (
        "glob-expand-word",
        CompletionCommand {
            completion_type: CompletionType::GlobExpandWord,
            record_undo: true,
        },
    ),
    (
        "glob-list-expansions",
        CompletionCommand {
            completion_type: CompletionType::GlobListExpansions,
            record_undo: false,
        },
    ),
    (
        "insert-completions",
        CompletionCommand {
            completion_type: CompletionType::InsertCompletions,
            record_undo: true,
        },
    ),
    (
        "menu-complete",
        CompletionCommand {
            completion_type: CompletionType::MenuComplete,
            record_undo: true,
        },
    ),
    (
        "old-menu-complete",
        CompletionCommand {
            completion_type: CompletionType::MenuComplete,
            record_undo: true,
        },
    ),
    (
        "menu-complete-backward",
        CompletionCommand {
            completion_type: CompletionType::MenuCompleteBackward,
            record_undo: true,
        },
    ),
    (
        "possible-command-completions",
        CompletionCommand {
            completion_type: CompletionType::PossibleCommandCompletions,
            record_undo: false,
        },
    ),
    (
        "possible-completions",
        CompletionCommand {
            completion_type: CompletionType::PossibleCompletions,
            record_undo: false,
        },
    ),
    (
        "possible-filename-completions",
        CompletionCommand {
            completion_type: CompletionType::PossibleFilenameCompletions,
            record_undo: false,
        },
    ),
    (
        "possible-hostname-completions",
        CompletionCommand {
            completion_type: CompletionType::PossibleHostnameCompletions,
            record_undo: false,
        },
    ),
    (
        "possible-username-completions",
        CompletionCommand {
            completion_type: CompletionType::PossibleUsernameCompletions,
            record_undo: false,
        },
    ),
    (
        "possible-variable-completions",
        CompletionCommand {
            completion_type: CompletionType::PossibleVariableCompletions,
            record_undo: false,
        },
    ),
    (
        "vi-complete",
        CompletionCommand {
            completion_type: CompletionType::ViComplete,
            record_undo: true,
        },
    ),
];

pub(super) fn named_completion_command(command: &str) -> Option<CompletionCommand> {
    NAMED_COMPLETION_COMMANDS
        .iter()
        .find_map(|(name, entry)| (*name == command).then_some(*entry))
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(super) fn apply_completion_command(
        &mut self,
        state: &mut EditorState,
        command: EditCommand,
        key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        match command {
            EditCommand::TabComplete => {
                state.record_undo();
                self.complete(state, key, CompletionType::Complete, false, hooks)?;
                state.after_non_kill_command();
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
    pub(super) fn apply_named_completion_command(
        &mut self,
        state: &mut EditorState,
        command: &str,
        key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        match command {
            "complete-into-braces" => {
                state.record_undo();
                self.complete_into_braces(state, key, hooks)?;
                state.after_non_kill_command();
            }
            "dabbrev-expand" | "dynamic-complete-history" => {
                state.record_undo();
                self.dynamic_complete_history(state, key, hooks)?;
                state.after_non_kill_command();
            }
            "export-completions" => {
                self.export_completions(state, key, hooks)?;
                state.after_non_kill_command();
            }
            _ => unreachable!("named command group mismatch"),
        }
        Ok(EditorOutcome::Continue)
    }
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(crate) fn dynamic_complete_history(
        &mut self,
        state: &mut EditorState,
        key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        let (prefix, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            let word_breaks = hooks
                .completion_word_breaks(editor)
                .unwrap_or_else(|| b" \t\n".to_vec());
            let state_ref = editor.state;
            // A queued no-op replays as unedited, so keep consulting the
            // hook; only a replayed edit discards this prefix.
            let mut is_quoted = |line: &[u8], byte_index: usize| {
                hooks.completion_word_break_is_quoted(line, byte_index, editor)
            };
            state_ref
                .buffer
                .word_before_point_with_quoted_breaks(Some(&word_breaks), &mut is_quoted)
        })?;
        if edited {
            return Ok(());
        }
        if prefix.is_empty() {
            return Ok(());
        }
        let lines: Vec<Vec<u8>> = (0..self.history.len())
            .rev()
            .filter_map(|index| self.history.get(index))
            .map(|entry| entry.line_bytes.clone())
            .collect();
        // Extract words per history line in its own hook batch so a queued edit is
        // judged by its replay outcome: only a batch that actually edits the
        // draft stops the scan. A queued no-op (such as an undo with an empty
        // undo list) replays as unedited and keeps the remaining lines.
        let mut words = Vec::new();
        for line in &lines {
            let (line_words, line_edited) =
                self.completion_hook(state, hooks, |hooks, editor| {
                    Self::shell_words_at(line, hooks, editor)
                })?;
            if line_edited {
                return Ok(());
            }
            words.extend(line_words);
        }
        let mut matches: Vec<CompletionCandidate> = Vec::new();
        for word in words
            .into_iter()
            .filter(|word| word.starts_with(&prefix) && word.as_slice() != prefix.as_slice())
        {
            if !matches.iter().any(|seen| seen.replacement == word) {
                matches.push(CompletionCandidate::plain(word));
            }
        }
        let point = state.buffer.byte_point();
        let word_start = point - prefix.len();
        let (quote_character, found_quote) =
            completion_quote_state(&state.buffer.as_bytes()[word_start..point]);
        let context = CompletionContext {
            line: state.buffer.as_bytes().to_vec(),
            point,
            word_start,
            word_end: point,
            word: prefix,
            quote_character,
            found_quote,
            quoted_ranges: Vec::new(),
            key: key.to_vec(),
            completion_type: CompletionType::DynamicHistory,
        };
        if self.run_completion_filter(state, &context, &mut matches, hooks)? {
            return Ok(());
        }
        if matches.is_empty() {
            return self.ding();
        }
        if let Some(common) = common_prefix_bytes(&matches)
            && let Some(suffix) = common.strip_prefix(context.word.as_slice())
            && !suffix.is_empty()
        {
            state.buffer.insert_bytes(suffix);
        }
        if matches.len() > 1 {
            self.ding()?;
        }
        Ok(())
    }

    pub(crate) fn yank_history_arg(
        &mut self,
        state: &mut EditorState,
        arg: Option<i32>,
        hooks: &mut impl Hooks,
        cycle_history: bool,
    ) -> Result<(), ReadlineError> {
        let len = self.history.len();
        if len == 0 {
            self.ding()?;
            return Ok(());
        };
        let repeated = cycle_history
            .then(|| state.completion.last_yank_arg.clone())
            .flatten();
        let (history_index, n) = if let Some(mut previous) = repeated {
            if let Some((start, end)) = previous.range {
                state.buffer.replace_range(start, end, "");
            }
            if previous.history_index == 0 && !matches!(arg, Some(n) if n < 0) {
                previous.range = None;
                state.completion.last_yank_arg = Some(previous);
                self.ding()?;
                return Ok(());
            }
            match arg {
                Some(arg) if arg < 0 => (
                    (previous.history_index + 1).min(len.saturating_sub(1)),
                    previous.arg,
                ),
                _ => (previous.history_index.saturating_sub(1), previous.arg),
            }
        } else {
            // An explicitly negative word number rings like an out-of-range
            // one (tested M-- M-1 and M-- M-2 on yank-nth-arg, yank-last-arg
            // and vi-yank-arg); only the default (no argument) means the
            // last word.
            if matches!(arg, Some(n) if n < 0) {
                self.ding()?;
                return Ok(());
            }
            (len.saturating_sub(1), arg.unwrap_or(-1))
        };
        let Some(entry) = self.history.get(history_index) else {
            self.ding()?;
            return Ok(());
        };
        let entry_line = entry.line_bytes.clone();
        let (words, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            Self::shell_words_at(&entry_line, hooks, editor)
        })?;
        if edited {
            return Ok(());
        }
        if words.is_empty() {
            self.ding()?;
            return Ok(());
        }
        // GNU rings for a non-negative word number with no such word
        // (tested M-5 against a 3-word entry) instead of clamping to the
        // last word; a negative number still means the last word.
        if n >= 0 && (n as usize) >= words.len() {
            self.ding()?;
            return Ok(());
        }
        let idx = if n < 0 {
            words.len().saturating_sub(1)
        } else {
            n as usize
        };
        let start = state.buffer.point();
        state.buffer.insert_bytes(&words[idx]);
        let end = state.buffer.point();
        if cycle_history {
            state.completion.last_yank_arg = Some(LastYankArgState {
                history_index,
                arg: n,
                range: Some((start, end)),
            });
        } else {
            state.completion.last_yank_arg = None;
        }
        Ok(())
    }

    fn shell_words_at(
        line: &[u8],
        hooks: &mut impl Hooks,
        editor: &mut HookEditor<'_>,
    ) -> Vec<Vec<u8>> {
        hooks
            .shell_words(line, editor)
            .unwrap_or_else(|| command_words(line, &HistoryExpansionPolicy::default()))
    }
}
