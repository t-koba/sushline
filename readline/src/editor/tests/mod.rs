use super::*;
use crate::completion::builtin::{complete_commands_with_hooks_bytes, glob_complete_bytes};
use crate::completion::display::{
    CompletionDisplayItems, color_completion_prefix, common_prefix_bytes,
};
#[cfg(target_os = "linux")]
use crate::completion::filename::filename_visible_stats_marker;
use crate::completion::filename::{
    FilenameOptions, complete_directories_bytes, complete_filenames_bytes, glob_match,
    glob_match_bytes, ls_color_code_from_spec,
};
use crate::completion::{CompletionContext, CompletionRequest, CompletionResponse, CompletionType};
use crate::terminal::{TerminalEvent, TerminalSize};
use ::history::expansion::{
    HistoryChars, HistoryExpansion, HistoryExpansionError, HistoryExpansionPolicy, expand_history,
};
use std::collections::VecDeque;

mod completion;
mod display;
mod history;
mod lifecycle;
mod signals;

const NAMED_READLINE_COMMAND_DISPATCH: &[&str] = &[
    "alias-expand-line",
    "arrow-key-prefix",
    "backward-byte",
    "bash-vi-complete",
    "bracketed-paste-begin",
    "character-search",
    "character-search-backward",
    "clear-display",
    "complete-command",
    "complete-filename",
    "complete-hostname",
    "complete-into-braces",
    "complete-username",
    "complete-variable",
    "copy-backward-word",
    "copy-forward-word",
    "dabbrev-expand",
    "delete-char-or-list",
    "display-shell-version",
    "do-lowercase-version",
    "dump-functions",
    "dump-macros",
    "dump-variables",
    "dynamic-complete-history",
    "edit-and-execute-command",
    "emacs-editing-mode",
    "execute-named-command",
    "export-completions",
    "fetch-history",
    "forward-backward-delete-char",
    "forward-byte",
    "forward-search-history",
    "glob-complete-word",
    "glob-expand-word",
    "glob-list-expansions",
    "history-and-alias-expand-line",
    "history-expand-line",
    "history-substring-search-backward",
    "history-substring-search-forward",
    "insert-comment",
    "insert-completions",
    "insert-last-argument",
    "magic-space",
    "menu-complete",
    "menu-complete-backward",
    "next-screen-line",
    "non-incremental-forward-search-history",
    "non-incremental-forward-search-history-again",
    "non-incremental-reverse-search-history",
    "non-incremental-reverse-search-history-again",
    "old-menu-complete",
    "operate-and-get-next",
    "overwrite-mode",
    "possible-command-completions",
    "possible-completions",
    "possible-filename-completions",
    "possible-hostname-completions",
    "possible-username-completions",
    "possible-variable-completions",
    "previous-screen-line",
    "re-read-init-file",
    "redraw-current-line",
    "shell-backward-kill-word",
    "shell-backward-word",
    "shell-expand-line",
    "shell-forward-word",
    "shell-kill-word",
    "shell-transpose-words",
    "skip-csi-sequence",
    "spell-correct-word",
    "tab-insert",
    "tilde-expand",
    "tty-status",
    "unix-filename-rubout",
    "vi-arg-digit",
    "vi-bWord",
    "vi-back-to-indent",
    "vi-backward-bigword",
    "vi-backward-word",
    "vi-bword",
    "vi-change-case",
    "vi-change-char",
    "vi-change-to",
    "vi-char-search",
    "vi-column",
    "vi-complete",
    "vi-delete",
    "vi-delete-to",
    "vi-eWord",
    "vi-edit-and-execute-command",
    "vi-editing-mode",
    "vi-end-bigword",
    "vi-end-word",
    "vi-eof-maybe",
    "vi-eword",
    "vi-fWord",
    "vi-fetch-history",
    "vi-first-print",
    "vi-forward-bigword",
    "vi-forward-word",
    "vi-fword",
    "vi-goto-mark",
    "vi-match",
    "vi-next-word",
    "vi-overstrike",
    "vi-overstrike-delete",
    "vi-prev-word",
    "vi-put",
    "vi-redo",
    "vi-replace",
    "vi-rubout",
    "vi-search",
    "vi-search-again",
    "vi-set-mark",
    "vi-set-register",
    "vi-subst",
    "vi-tilde-expand",
    "vi-undo",
    "vi-unix-word-rubout",
    "vi-yank-arg",
    "vi-yank-pop",
    "vi-yank-to",
    "yank-last-arg",
    "yank-nth-arg",
];

fn expand_history_for_test(line: &str, history: &History) -> String {
    String::from_utf8(
        expand_history(
            line.as_bytes(),
            history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
    )
    .unwrap()
}

fn expand_history_with_chars_for_test(
    line: &str,
    history: &History,
    histchars: HistoryChars,
) -> Result<String, HistoryExpansionError> {
    expand_history(
        line.as_bytes(),
        history,
        histchars,
        &HistoryExpansionPolicy::default(),
        |_| false,
    )
    .map(|bytes| String::from_utf8(bytes).unwrap())
}

struct TestHistoryHook;

impl Hooks for TestHistoryHook {
    fn expand_history(
        &mut self,
        context: crate::hooks::HistoryExpansionContext<'_>,
        editor: &mut crate::hooks::HookEditor<'_>,
    ) -> Result<HistoryExpansion, String> {
        crate::hooks::Hooks::expand_history(&mut (), context, editor)
    }
}

#[derive(Default)]
struct MemoryTerminal {
    events: VecDeque<TerminalEvent>,
    read_error: Option<io::Error>,
    out: String,
    diagnostics: String,
    /// Whether the diagnostic sink is the terminal's own screen.
    ///
    /// The diagnostics go to a separate buffer by default, so they do not
    /// reach the screen the display model tracks.
    diagnostics_on_screen: bool,
    columns: u16,
    read_timeouts: Vec<Option<Duration>>,
    size_error: bool,
    tty_special: Vec<(u8, &'static str)>,
    meta_enabled: Vec<bool>,
    input_meta: bool,
    input_meta_on_raw_entry: Vec<bool>,
    utf8_byte_io: bool,
    keypad_enabled: Vec<bool>,
    moved_columns: Vec<u16>,
    moved_up: Vec<u16>,
    cleared_screen: usize,
}

impl MemoryTerminal {
    fn with_events(events: Vec<TerminalEvent>) -> Self {
        Self {
            events: events.into(),
            read_error: None,
            out: String::new(),
            diagnostics: String::new(),
            diagnostics_on_screen: false,
            columns: 80,
            read_timeouts: Vec::new(),
            size_error: false,
            tty_special: Vec::new(),
            meta_enabled: Vec::new(),
            input_meta: false,
            input_meta_on_raw_entry: Vec::new(),
            utf8_byte_io: false,
            keypad_enabled: Vec::new(),
            moved_columns: Vec::new(),
            moved_up: Vec::new(),
            cleared_screen: 0,
        }
    }

    fn with_events_then_error(events: Vec<TerminalEvent>, error: io::Error) -> Self {
        let mut terminal = Self::with_events(events);
        terminal.read_error = Some(error);
        terminal
    }

    fn with_utf8_byte_io(mut self) -> Self {
        self.utf8_byte_io = true;
        self
    }
}

impl TerminalIo for MemoryTerminal {
    fn uses_utf8_io(&self) -> bool {
        self.utf8_byte_io
    }

    fn enter_raw_mode(&mut self) -> io::Result<()> {
        self.input_meta_on_raw_entry.push(self.input_meta);
        Ok(())
    }

    fn restore_mode(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn read_event(&mut self, timeout: Option<Duration>) -> io::Result<TerminalEvent> {
        self.read_timeouts.push(timeout);
        if let Some(event) = self.events.pop_front() {
            return Ok(event);
        }
        if let Some(error) = self.read_error.take() {
            return Err(error);
        }
        Ok(TerminalEvent::Timeout)
    }

    fn write(&mut self, text: &str) -> io::Result<()> {
        self.out.push_str(text);
        Ok(())
    }

    fn write_diagnostic(&mut self, text: &str) -> io::Result<()> {
        if self.diagnostics_on_screen {
            self.out.push_str(text);
        } else {
            self.diagnostics.push_str(text);
        }
        Ok(())
    }

    fn diagnostics_use_terminal(&self) -> bool {
        self.diagnostics_on_screen
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.out.push_str(&String::from_utf8_lossy(bytes));
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn size(&self) -> io::Result<TerminalSize> {
        if self.size_error {
            return Err(io::Error::other("test size failure"));
        }
        Ok(TerminalSize {
            columns: self.columns,
            rows: 24,
        })
    }

    fn clear_after_cursor(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn clear_to_screen_end(&mut self) -> io::Result<()> {
        self.cleared_screen += 1;
        Ok(())
    }

    fn clear_display(&mut self) -> io::Result<()> {
        self.cleared_screen += 1;
        self.out.push_str("\r\x1b[J");
        Ok(())
    }

    fn move_to_column(&mut self, column: u16) -> io::Result<()> {
        self.moved_columns.push(column);
        Ok(())
    }

    fn set_meta_key_enabled(&mut self, enabled: bool) -> io::Result<()> {
        self.meta_enabled.push(enabled);
        Ok(())
    }

    fn set_input_meta_enabled(&mut self, enabled: bool) -> io::Result<()> {
        self.input_meta = enabled;
        Ok(())
    }

    fn set_application_keypad_enabled(&mut self, enabled: bool) -> io::Result<()> {
        self.keypad_enabled.push(enabled);
        Ok(())
    }

    fn move_up(&mut self, rows: u16) -> io::Result<()> {
        self.moved_up.push(rows);
        Ok(())
    }

    fn tty_special_bindings(&self) -> Vec<(u8, &'static str)> {
        self.tty_special.clone()
    }
}

#[test]
fn custom_backend_defaults_to_deferred_wrap() {
    assert!(MemoryTerminal::default().auto_wrap());
}

#[test]
fn keyseq_timeout_uses_configuration_and_inputrc_values() {
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    assert_eq!(
        line.keyseq_timeout(),
        Some(std::time::Duration::from_millis(500))
    );

    line.load_inputrc_str("set keyseq-timeout 125").unwrap();
    assert_eq!(
        line.keyseq_timeout(),
        Some(std::time::Duration::from_millis(125))
    );

    line.load_inputrc_str("set keyseq-timeout 0").unwrap();
    assert_eq!(line.keyseq_timeout(), None);
}
