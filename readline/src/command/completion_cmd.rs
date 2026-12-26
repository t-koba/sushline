use super::*;
use crate::completion::display::common_prefix_bytes;
use crate::completion::quoting::completion_quote_state;
use crate::completion::{CompletionCandidate, CompletionContext, CompletionType};
use history::expansion::{
    HistoryExpansionPolicy, HistoryWordIndex, command_words, history_arg_extract,
};
use std::collections::HashSet;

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
        // Fetch breaks in their own batch, then probe each break position in
        // its own batch: a replayed edit stops the scan immediately, while a
        // no-op replay keeps consulting the hook.
        let (word_breaks, breaks_edited) =
            self.completion_hook(state, hooks, |hooks, editor| {
                hooks
                    .completion_word_breaks(editor)
                    .unwrap_or_else(|| b" \t\n".to_vec())
            })?;
        if breaks_edited {
            return Ok(());
        }
        let Some(prefix) = self.word_before_point_batched(state, hooks, &word_breaks)? else {
            return Ok(());
        };
        if prefix.is_empty() {
            return Ok(());
        }
        let policy = HistoryExpansionPolicy::default();
        let mut matches = Vec::new();
        let mut seen = HashSet::new();
        let mut consider = |word: &[u8]| {
            if word.len() > prefix.len() && word.starts_with(&prefix) && !seen.contains(word) {
                seen.insert(word.to_vec());
                matches.push(CompletionCandidate::plain(word.to_vec()));
            }
        };
        // Count from the newest entry: a hook can trim the oldest entries by
        // reducing history-size. Skip discarded lines without revisiting others.
        for distance in 1..=self.history.len() {
            let Some(index) = self.history.len().checked_sub(distance) else {
                break;
            };
            let Some(entry) = self.history.get(index) else {
                continue;
            };
            let line = entry.line_bytes.clone();
            let (words, edited) = self.completion_hook(state, hooks, |hooks, editor| {
                hooks.shell_words(&line, editor)
            })?;
            if edited {
                return Ok(());
            }
            if let Some(words) = words {
                for word in words {
                    consider(&word);
                }
            } else {
                command_words(&line, &policy).for_each(&mut consider);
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
            readline: self.readline_completion,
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
            return self.ding();
        };
        let repeated = cycle_history
            .then(|| state.completion.last_yank_arg.clone())
            .flatten();
        let (history_index, selector) = if let Some(mut previous) = repeated {
            if let Some((start, end)) = previous.range {
                state.buffer.replace_range(start, end, "");
            }
            if previous.history_index == 0 && !matches!(arg, Some(n) if n < 0) {
                previous.range = None;
                state.completion.last_yank_arg = Some(previous);
                return self.ding();
            }
            match arg {
                Some(arg) if arg < 0 => (
                    (previous.history_index + 1).min(len.saturating_sub(1)),
                    previous.arg,
                ),
                _ => (previous.history_index.saturating_sub(1), previous.arg),
            }
        } else {
            // Only the default selects the last word, not an explicit negative.
            let selector = match arg {
                None => HistoryWordIndex::Last,
                Some(n) if n >= 0 => HistoryWordIndex::Index(n as usize),
                Some(_) => return self.ding(),
            };
            (len - 1, selector)
        };
        let Some(entry) = self.history.get(history_index) else {
            return self.ding();
        };
        let entry_line = entry.line_bytes.clone();
        let (words, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks.shell_words(&entry_line, editor)
        })?;
        if edited {
            return Ok(());
        }
        let word = match words {
            Some(mut words) => match selector {
                HistoryWordIndex::Last => words.pop(),
                HistoryWordIndex::Index(index) => words.into_iter().nth(index),
            },
            None => history_arg_extract(
                selector,
                selector,
                &entry_line,
                &HistoryExpansionPolicy::default(),
            ),
        };
        let Some(word) = word else {
            return self.ding();
        };
        let start = state.buffer.point();
        state.buffer.insert_bytes(&word);
        let end = state.buffer.point();
        if cycle_history {
            state.completion.last_yank_arg = Some(LastYankArgState {
                history_index,
                arg: selector,
                range: Some((start, end)),
            });
        } else {
            state.completion.last_yank_arg = None;
        }
        Ok(())
    }
}
