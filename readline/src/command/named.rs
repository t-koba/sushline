use super::*;
use crate::keymap::is_bindable_function_name_with_registers;
use crate::variables::Variables;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NamedCommandGroup {
    HistoryNav,
    Movement,
    Kill,
    Editing,
    Completion,
    Vi,
    Misc,
}

fn named_command_group(command: &str) -> NamedCommandGroup {
    match command {
        "alias-expand-line" => NamedCommandGroup::HistoryNav,
        "fetch-history" | "vi-fetch-history" => NamedCommandGroup::HistoryNav,
        "forward-search-history" => NamedCommandGroup::HistoryNav,
        "history-and-alias-expand-line" | "history-expand-line" => NamedCommandGroup::HistoryNav,
        "history-substring-search-backward" => NamedCommandGroup::HistoryNav,
        "history-substring-search-forward" => NamedCommandGroup::HistoryNav,
        "magic-space" => NamedCommandGroup::HistoryNav,
        "non-incremental-forward-search-history"
        | "non-incremental-forward-search-history-again" => NamedCommandGroup::HistoryNav,
        "non-incremental-reverse-search-history"
        | "non-incremental-reverse-search-history-again" => NamedCommandGroup::HistoryNav,
        "operate-and-get-next" => NamedCommandGroup::HistoryNav,
        "backward-byte" => NamedCommandGroup::Movement,
        "forward-byte" => NamedCommandGroup::Movement,
        "next-screen-line" => NamedCommandGroup::Movement,
        "previous-screen-line" => NamedCommandGroup::Movement,
        "shell-backward-word" => NamedCommandGroup::Movement,
        "shell-forward-word" => NamedCommandGroup::Movement,
        "copy-backward-word" => NamedCommandGroup::Kill,
        "copy-forward-word" => NamedCommandGroup::Kill,
        "insert-last-argument" | "yank-last-arg" => NamedCommandGroup::Kill,
        "shell-backward-kill-word" => NamedCommandGroup::Kill,
        "shell-kill-word" => NamedCommandGroup::Kill,
        "unix-filename-rubout" | "vi-unix-word-rubout" => NamedCommandGroup::Kill,
        "yank-nth-arg" | "vi-yank-arg" => NamedCommandGroup::Kill,
        "bracketed-paste-begin" => NamedCommandGroup::Editing,
        "delete-char-or-list" => NamedCommandGroup::Editing,
        "forward-backward-delete-char" => NamedCommandGroup::Editing,
        "insert-comment" => NamedCommandGroup::Editing,
        "overwrite-mode" | "vi-overstrike" => NamedCommandGroup::Editing,
        "shell-expand-line" => NamedCommandGroup::Editing,
        "shell-transpose-words" => NamedCommandGroup::Editing,
        "spell-correct-word" => NamedCommandGroup::Editing,
        "tab-insert" => NamedCommandGroup::Editing,
        "tilde-expand" | "vi-tilde-expand" => NamedCommandGroup::Editing,
        "complete-into-braces" => NamedCommandGroup::Completion,
        "dabbrev-expand" | "dynamic-complete-history" => NamedCommandGroup::Completion,
        "export-completions" => NamedCommandGroup::Completion,
        "character-search" | "character-search-backward" | "vi-char-search" => {
            NamedCommandGroup::Vi
        }
        "edit-and-execute-command" | "vi-edit-and-execute-command" => NamedCommandGroup::Vi,
        "vi-arg-digit" => NamedCommandGroup::Vi,
        "vi-bWord" | "vi-backward-bigword" => NamedCommandGroup::Vi,
        "vi-back-to-indent" | "vi-first-print" => NamedCommandGroup::Vi,
        "vi-backward-word" | "vi-bword" | "vi-prev-word" => NamedCommandGroup::Vi,
        "vi-change-case" => NamedCommandGroup::Vi,
        "vi-change-char" | "vi-replace" => NamedCommandGroup::Vi,
        "vi-change-to" => NamedCommandGroup::Vi,
        "vi-column" => NamedCommandGroup::Vi,
        "vi-delete" => NamedCommandGroup::Vi,
        "vi-delete-to" => NamedCommandGroup::Vi,
        "vi-eWord" | "vi-end-bigword" => NamedCommandGroup::Vi,
        "vi-editing-mode" => NamedCommandGroup::Vi,
        "vi-end-word" | "vi-eword" => NamedCommandGroup::Vi,
        "vi-eof-maybe" => NamedCommandGroup::Vi,
        "vi-fWord" | "vi-forward-bigword" => NamedCommandGroup::Vi,
        "vi-forward-word" | "vi-fword" | "vi-next-word" => NamedCommandGroup::Vi,
        "vi-goto-mark" => NamedCommandGroup::Vi,
        "vi-match" => NamedCommandGroup::Vi,
        "vi-overstrike-delete" | "vi-rubout" => NamedCommandGroup::Vi,
        "vi-put" => NamedCommandGroup::Vi,
        "vi-redo" => NamedCommandGroup::Vi,
        "vi-search" => NamedCommandGroup::Vi,
        "vi-search-again" => NamedCommandGroup::Vi,
        "vi-set-mark" => NamedCommandGroup::Vi,
        "vi-set-register" => NamedCommandGroup::Vi,
        "vi-subst" => NamedCommandGroup::Vi,
        "vi-undo" => NamedCommandGroup::Vi,
        "vi-yank-pop" => NamedCommandGroup::Vi,
        "vi-yank-to" => NamedCommandGroup::Vi,
        _ => NamedCommandGroup::Misc,
    }
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(crate) fn apply_named_command(
        &mut self,
        state: &mut EditorState,
        command: &str,
        key: &[u8],
        application_key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        // A named command is a command, so it redraws like the binding
        // that runs one.
        state.input.applied_command = true;
        if self.vi_operator_blocks_command(state, key) {
            self.cancel_vi_operator(state);
            return Ok(EditorOutcome::Continue);
        }
        if command == "vi-set-register" && !self.variables.is_on("sushline-vi-registers") {
            return self.apply_named_misc_command(state, command, key, application_key, hooks);
        }
        if let Some(command) = EditCommand::parse(command) {
            return self.apply_command(state, command, key, hooks);
        }
        if !matches!(
            command,
            "menu-complete" | "menu-complete-backward" | "old-menu-complete"
        ) {
            state.completion.menu_completion = None;
        }

        if !matches!(
            command,
            "insert-last-argument" | "yank-last-arg" | "yank-nth-arg" | "vi-yank-arg"
        ) {
            state.completion.last_yank_arg = None;
        }

        if let Some(entry) = named_completion_command(command) {
            if entry.record_undo {
                state.record_undo();
            }
            self.complete(
                state,
                key,
                entry.completion_type,
                command == "old-menu-complete",
                hooks,
            )?;
            state.after_non_kill_command();
            state.consume_numeric_arg_unless_prefix();
            return Ok(EditorOutcome::Continue);
        }

        // `vi-arg-digit` builds the pending argument like DigitArgument.
        let builds_arg = command == "vi-arg-digit";
        let outcome = match named_command_group(command) {
            NamedCommandGroup::HistoryNav => {
                self.apply_named_history_nav_command(state, command, key, hooks)
            }
            NamedCommandGroup::Movement => {
                self.apply_named_movement_command(state, command, key, hooks)
            }
            NamedCommandGroup::Kill => self.apply_named_kill_command(state, command, key, hooks),
            NamedCommandGroup::Editing => {
                self.apply_named_editing_command(state, command, key, hooks)
            }
            NamedCommandGroup::Completion => {
                self.apply_named_completion_command(state, command, key, hooks)
            }
            NamedCommandGroup::Vi => self.apply_vi_named_command(state, command, key, hooks),
            NamedCommandGroup::Misc => {
                self.apply_named_misc_command(state, command, key, application_key, hooks)
            }
        };
        if !builds_arg {
            state.consume_numeric_arg_unless_prefix();
        }
        outcome
    }
}

/// Whether a hook-queued invocation would start an interactive completion
/// continuation that must not run at the read deadline.
///
/// Covers the completion-dispatch table (`possible-completions`, the
/// `menu-complete` family, `complete-filename`, and the rest), the
/// `Completion` named-command group (`complete-into-braces`,
/// `dabbrev-expand`, and the rest), the `complete` alias for `TabComplete`,
/// which shares the same listing path through `EditCommand`, and
/// `delete-char-or-list` at end of line, whose listing branch is the only
/// completion entry point outside those families.
fn is_read_deadline_completion_command(state: &EditorState, name: &str) -> bool {
    if named_completion_command(name).is_some() {
        return true;
    }
    if named_command_group(name) == NamedCommandGroup::Completion {
        return true;
    }
    if matches!(
        crate::keymap::EditCommand::parse(name),
        Some(crate::keymap::EditCommand::TabComplete)
    ) {
        return true;
    }
    name == "delete-char-or-list" && state.buffer.point() >= state.buffer.len_chars()
}

/// Whether `name` resolves to a built-in command for hook invocation.
///
/// This reuses the bind/inputrc function table (including the gated
/// `vi-set-register`) instead of duplicating a name list, so hook
/// resolution stays in sync with `execute-named-command`'s built-in set.
/// Application-command names supplied through
/// [`crate::hooks::Hooks::named_command_names`] are not built-ins and
/// return false here.
pub(crate) fn is_hook_invokable_named_command(name: &str, variables: &Variables) -> bool {
    is_bindable_function_name_with_registers(name, variables.is_on("sushline-vi-registers"))
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    /// Replay a hook-queued built-in invocation: deliver `count` as the
    /// command's explicit numeric argument and dispatch without consulting
    /// keymap bindings. Returns whether the invocation visibly edited the
    /// draft.
    ///
    /// An invocation counts as an edit exactly when it changes the draft
    /// line bytes, the byte point, or the mark. The mark is included
    /// because mark-setting commands (`set-mark`,
    /// `exchange-point-and-mark`, and their vi counterparts) change
    /// dispatch state through `state.mark` just as cheaply as a point move,
    /// and `HookEditor::apply_edit` likewise treats a mark-only change as
    /// an edit. Everything else the dispatch may touch is ignored:
    /// undo-group registration without a byte change, kill-ring and yank
    /// state, the bell, numeric-argument consumption, display and
    /// completion bookkeeping, search state, and normalized
    /// acceptance/macro outcomes. A net no-op (for example `forward-char`
    /// at end of line, or `backward-char` with a zero count) therefore
    /// replays as unedited even when it rings the bell.
    pub(crate) fn apply_invoked_named_command(
        &mut self,
        state: &mut EditorState,
        command: &str,
        count: i32,
        hooks: &mut impl Hooks,
    ) -> Result<bool, ReadlineError> {
        // An explicit hook count replaces any pending prefix argument, like
        // a freshly typed M-count prefix for the invoked command.
        state.take_numeric_arg();
        state.numeric_arg = Some(count);
        if !is_hook_invokable_named_command(command, &self.variables) {
            // Queue-time validation keeps this rare (a toggled vi-register
            // gate after queueing); stay keymap- and application-hook-free
            // like the queue check instead of falling back to M-x dispatch.
            state.take_numeric_arg();
            self.ding()?;
            state.after_non_kill_command();
            return Ok(false);
        }
        if state.input.read_deadline_hook && is_read_deadline_completion_command(state, command) {
            // A read-deadline timeout ends the read right after this replay,
            // so an interactive completion continuation would be abandoned
            // with its confirmation prompt unanswered. Refuse like an
            // unknown name: bell, no dispatch, no numeric-argument leftovers.
            state.take_numeric_arg();
            self.ding()?;
            state.after_non_kill_command();
            return Ok(false);
        }
        // Control-flow outcomes stay with key dispatch: the replay keeps the
        // command's draft, display and undo effects in order and normalizes
        // acceptance and macro unwinding to continuation. Hooks that want
        // acceptance pair the invocation with their own accept operation.
        let before_bytes = state.buffer.as_bytes().to_vec();
        let before_point = state.buffer.point();
        let before_mark = state.mark;
        let _ = self.apply_named_command(state, command, b"", b"", hooks)?;
        Ok(state.buffer.as_bytes() != before_bytes.as_slice()
            || state.buffer.point() != before_point
            || state.mark != before_mark)
    }
}
