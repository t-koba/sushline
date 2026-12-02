use crate::bind::BindApi;
use crate::buffer::LineBuffer;
use crate::config::{Config, InputrcPath};
use crate::hooks::{HistoryExpansionContext, Hooks};
use crate::inputrc::{InputrcDiagnostic, InputrcParser, discover_inputrc_path};
use crate::keymap::{EditCommand, KeyBinding, KeyMap, KeyMapName};
use crate::prompt::Prompt;
use crate::state::*;
use crate::terminal::{SigintPolicy, TerminalEvent, TerminalIo, escape};
use crate::variables::{BellKind, BoolVariable, Variables};
use history::History;
use history::expansion::{
    HistoryChars, HistoryExpansion, HistoryExpansionPolicy, HistoryExpansionState,
    HistoryExpansionStatus,
};
use std::fmt;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

/// Outcome of one [`Editor::read_line`] call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadlineResult {
    /// The accepted, edited line contents as bytes.
    ///
    /// No UTF-8 decoding is applied, so the bytes are not guaranteed to be
    /// valid UTF-8; callers choose whether and how to decode them as text.
    Line(Vec<u8>),
    /// The active read was interrupted before accepting a line, such as by Ctrl-C.
    ///
    /// Selected by [`SigintPolicy::Interrupted`]; the built-in terminal's read
    /// policy is instead `Continue` by default. Before applying either policy,
    /// it restores terminal and signal state and re-delivers a genuinely caught
    /// SIGINT once to the saved caller handler or, by default, `SIG_DFL`. Fatal
    /// redelivery prevents either policy result. Use
    /// `Terminal::set_reraise_sigint_default(false)` to opt out for `SIG_DFL`;
    /// hook-only reports and literal Ctrl-C bytes never trigger redelivery.
    /// The embedder decides whether to retry an interrupted result.
    Interrupted,
    /// End-of-file was reached before a line was accepted.
    Eof,
}

#[derive(Debug)]
/// ReadlineError.
pub enum ReadlineError {
    /// Io.
    Io(io::Error),
    /// Inputrc.
    Inputrc(String),
}

impl fmt::Display for ReadlineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "{err}"),
            Self::Inputrc(err) => f.write_str(err),
        }
    }
}

impl std::error::Error for ReadlineError {}

impl From<io::Error> for ReadlineError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

/// Format an inputrc diagnostic like GNU Readline's startup message.
fn format_inputrc_diagnostic(diagnostic: &InputrcDiagnostic) -> String {
    let mut text = String::from("readline: ");
    if let Some(path) = &diagnostic.path {
        text.push_str(&path.display().to_string());
        text.push_str(": ");
    }
    let detail = if diagnostic.directive_message {
        diagnostic.message.clone()
    } else {
        format!("{}: {}", diagnostic.variable, diagnostic.message)
    };
    text.push_str(&format!("line {}: {detail}", diagnostic.line));
    text
}

/// Editor.
pub struct Editor<T>
where
    T: TerminalIo,
{
    config: Config,
    pub(crate) terminal: T,
    pub(crate) sigint_policy: SigintPolicy,
    /// Whether the terminal defers wrapping after its rightmost column.
    pub(crate) auto_wrap: bool,
    pub(crate) history: History,
    pub(crate) keymap: KeyMap,
    pub(crate) variables: Variables,
    pub(crate) pending_initial_line: Option<Vec<u8>>,
    pub(crate) history_expansion_state: HistoryExpansionState,
    pub(crate) kill_ring: Vec<Vec<u8>>,
    pub(crate) last_keyboard_macro: Option<Vec<u8>>,
    pub(crate) keyboard_macro_recording: Option<Vec<u8>>,
    pub(crate) pending_macro_replay: Vec<u8>,
    pub(crate) last_incremental_search: Option<Vec<u8>>,
    pub(crate) last_incremental_search_direction: Option<SearchDirection>,
    pub(crate) last_non_incremental_search: Option<Vec<u8>>,
    pub(crate) last_non_incremental_search_direction: Option<SearchDirection>,
    pub(crate) last_non_incremental_search_match_index: Option<usize>,
    pub(crate) last_char_search: Option<(CharSearchMode, char)>,
    pub(crate) last_vi_change: Option<Vec<u8>>,
    pub(crate) last_change_is_cancelled_operator: bool,
    pub(crate) last_change_is_initial_insert: bool,
    initial_inputrc_error: Option<String>,
    inputrc_diagnostics: Vec<InputrcDiagnostic>,
    inputrc_report_pending: bool,
    /// Input that was read but not consumed yet.
    ///
    /// The bytes that follow an accepted line stay here, like GNU
    /// Readline's input stream, so the next read continues with them.
    pending_input: Vec<u8>,
}

// Restore promptly even when a hook unwinds while the caller retains the editor.
struct ReadLineCleanup<'a, T: TerminalIo> {
    editor: &'a mut Editor<T>,
    armed: bool,
}

impl<T: TerminalIo> ReadLineCleanup<'_, T> {
    fn finish(mut self) -> Result<(), ReadlineError> {
        self.armed = false;
        self.editor.cleanup_after_signal()
    }
}

impl<T: TerminalIo> Drop for ReadLineCleanup<'_, T> {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.editor.cleanup_after_signal();
        }
    }
}

impl<T> Editor<T>
where
    T: TerminalIo,
{
    /// New.
    pub fn new(config: Config, terminal: T, history: History) -> Self {
        let mut line = Self::new_without_inputrc(config, terminal, history);
        if let Err(err) = line.reload_inputrc() {
            line.initial_inputrc_error = Some(err.to_string());
        }
        line
    }

    /// Try new.
    pub fn try_new(config: Config, terminal: T, history: History) -> Result<Self, ReadlineError> {
        let mut line = Self::new_without_inputrc(config, terminal, history);
        line.reload_inputrc()?;
        Ok(line)
    }

    fn new_without_inputrc(config: Config, terminal: T, history: History) -> Self {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::default_for_config(&config);
        if terminal.uses_utf8_io() {
            variables.use_utf8_io_defaults();
        }
        keymap.set_current(match config.editing_mode {
            crate::config::EditingMode::Emacs => crate::keymap::KeyMapName::EmacsStandard,
            crate::config::EditingMode::Vi => crate::keymap::KeyMapName::ViInsert,
        });
        Self {
            config,
            sigint_policy: terminal.sigint_policy(),
            auto_wrap: terminal.auto_wrap(),
            terminal,
            history,
            keymap,
            variables,
            pending_initial_line: None,
            history_expansion_state: HistoryExpansionState::new(),
            kill_ring: Vec::new(),
            last_keyboard_macro: None,
            keyboard_macro_recording: None,
            pending_macro_replay: Vec::new(),
            last_incremental_search: None,
            last_incremental_search_direction: None,
            last_non_incremental_search: None,
            last_non_incremental_search_direction: None,
            last_non_incremental_search_match_index: None,
            last_char_search: None,
            last_vi_change: None,
            last_change_is_cancelled_operator: false,
            last_change_is_initial_insert: false,
            initial_inputrc_error: None,
            inputrc_diagnostics: Vec::new(),
            inputrc_report_pending: false,
            pending_input: Vec::new(),
        }
    }

    /// Returns the current SIGINT and unquoted Ctrl-C policy.
    pub fn sigint_policy(&self) -> SigintPolicy {
        self.sigint_policy
    }

    /// Sets the SIGINT and unquoted Ctrl-C policy for subsequent reads.
    ///
    /// The initial value comes from [`TerminalIo::sigint_policy`]: `Continue`
    /// for the Unix built-in terminal and `Interrupted` for Windows and custom
    /// backends unless they opt in. This does not change caller-owned OS signal
    /// dispositions or how non-SIGINT signals are handled.
    pub fn set_sigint_policy(&mut self, policy: SigintPolicy) {
        self.sigint_policy = policy;
    }

    /// Initial inputrc error.
    pub fn initial_inputrc_error(&self) -> Option<&str> {
        self.initial_inputrc_error.as_deref()
    }

    /// Bind api.
    pub fn bind_api(&mut self) -> BindApi<'_> {
        BindApi::with_history(
            &mut self.keymap,
            &mut self.variables,
            &self.config,
            &mut self.history,
            &mut self.last_non_incremental_search_match_index,
        )
    }

    /// Terminal.
    pub fn terminal(&self) -> &T {
        &self.terminal
    }

    /// Terminal mut.
    pub fn terminal_mut(&mut self) -> &mut T {
        &mut self.terminal
    }

    /// History.
    pub fn history(&self) -> &History {
        &self.history
    }

    /// History mut.
    pub fn history_mut(&mut self) -> &mut History {
        &mut self.history
    }

    /// Variables.
    pub fn variables(&self) -> &Variables {
        &self.variables
    }

    /// Variables mut.
    pub fn variables_mut(&mut self) -> &mut Variables {
        &mut self.variables
    }

    /// Load inputrc str.
    pub fn load_inputrc_str(&mut self, source: &str) -> Result<(), ReadlineError> {
        let diagnostics = InputrcParser::new()
            .parse_str(source, &self.config, &mut self.keymap, &mut self.variables)
            .map_err(|e| ReadlineError::Inputrc(format!("line {}: {}", e.line, e.message)))?;
        self.set_inputrc_diagnostics(diagnostics);
        self.enforce_history_size_limit(None);
        Ok(())
    }

    /// Load inputrc file.
    pub fn load_inputrc_file(&mut self, path: &Path) -> Result<(), ReadlineError> {
        self.load_inputrc_file_with_state(path, None)
    }

    fn load_inputrc_file_with_state(
        &mut self,
        path: &Path,
        state: Option<&mut EditorState>,
    ) -> Result<(), ReadlineError> {
        let diagnostics = InputrcParser::new()
            .parse_file(path, &self.config, &mut self.keymap, &mut self.variables)
            .map_err(|e| ReadlineError::Inputrc(format!("line {}: {}", e.line, e.message)))?;
        self.set_inputrc_diagnostics(diagnostics);
        self.config.inputrc_path = InputrcPath::Path(path.to_path_buf());
        self.enforce_history_size_limit(state);
        Ok(())
    }

    /// Inputrc diagnostics.
    ///
    /// The non-fatal problems of the last inputrc load, in the order GNU
    /// Readline reports them. The editor also prints them before the next
    /// prompt, like GNU Readline prints them while it starts up.
    pub fn inputrc_diagnostics(&self) -> &[InputrcDiagnostic] {
        &self.inputrc_diagnostics
    }

    fn set_inputrc_diagnostics(&mut self, diagnostics: Vec<InputrcDiagnostic>) {
        self.inputrc_report_pending = !diagnostics.is_empty();
        self.inputrc_diagnostics = diagnostics;
    }

    /// Print the pending inputrc diagnostics, like GNU Readline's startup
    /// messages, and keep them available through
    /// [`Self::inputrc_diagnostics`].
    fn report_inputrc_diagnostics(&mut self) -> Result<(), ReadlineError> {
        if !self.inputrc_report_pending {
            return Ok(());
        }
        self.inputrc_report_pending = false;
        for diagnostic in &self.inputrc_diagnostics {
            self.terminal
                .write_diagnostic(&format_inputrc_diagnostic(diagnostic))?;
            self.terminal.write_diagnostic("\n")?;
        }
        self.terminal.flush()?;
        Ok(())
    }

    /// Reload inputrc.
    pub fn reload_inputrc(&mut self) -> Result<(), ReadlineError> {
        self.reload_inputrc_with_state(None)
    }

    pub(crate) fn reload_inputrc_with_state(
        &mut self,
        state: Option<&mut EditorState>,
    ) -> Result<(), ReadlineError> {
        let path = match &self.config.inputrc_path {
            InputrcPath::Disabled => return Ok(()),
            InputrcPath::Path(path) => path.clone(),
            InputrcPath::Discover => discover_inputrc_path(),
        };
        match self.load_inputrc_file_with_state(&path, state) {
            Ok(()) => Ok(()),
            Err(ReadlineError::Io(err)) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        }
    }

    /// Cleanup after signal.
    pub fn cleanup_after_signal(&mut self) -> Result<(), ReadlineError> {
        if self.flag(BoolVariable::EnableBracketedPaste) {
            let _ = self.terminal.write(escape::BRACKETED_PASTE_OFF);
            let _ = self.terminal.flush();
        }
        if self.flag(BoolVariable::EnableMetaKey) {
            let _ = self.terminal.set_meta_key_enabled(false);
            let _ = self.terminal.flush();
        }
        if self.flag(BoolVariable::EnableKeypad) {
            let _ = self.terminal.set_application_keypad_enabled(false);
            let _ = self.terminal.flush();
        }
        self.terminal.restore_mode().map_err(ReadlineError::Io)
    }

    /// Reset after signal.
    pub fn reset_after_signal(&mut self) -> Result<(), ReadlineError> {
        self.terminal
            .set_input_meta_enabled(self.flag(BoolVariable::InputMeta))?;
        self.terminal.enter_raw_mode()?;
        self.terminal
            .set_meta_key_enabled(self.flag(BoolVariable::EnableMetaKey))?;
        if self.flag(BoolVariable::EnableKeypad) {
            self.terminal.set_application_keypad_enabled(true)?;
        }
        if self.flag(BoolVariable::EnableBracketedPaste) {
            self.terminal.write(escape::BRACKETED_PASTE_ON)?;
            self.terminal.flush()?;
        }
        Ok(())
    }

    fn restore_persistent_state(&self, state: &mut EditorState) {
        // Completed kill, macro, incremental/non-incremental search memories,
        // and vi state live on `Editor` across reads while active searches,
        // pending operators, counts,
        // marks, and insert recording stay per-line in the fresh state.
        // An unfinished keyboard-macro recording also lives on `Editor`:
        // GNU Readline keeps recording across prompts, so a definition
        // started in one read continues in the next.
        state.kill.kill_ring = self.kill_ring.clone();
        state.macro_state.last_keyboard_macro = self.last_keyboard_macro.clone();
        state.macro_state.keyboard_macro = self.keyboard_macro_recording.clone();
        state.search.last_incremental_search = self.last_incremental_search.clone();
        state.search.last_incremental_search_direction = self.last_incremental_search_direction;
        state.search.last_non_incremental_search = self.last_non_incremental_search.clone();
        state.search.last_non_incremental_search_direction =
            self.last_non_incremental_search_direction;
        state.search.last_non_incremental_search_match_index =
            self.last_non_incremental_search_match_index;
        state.vi.last_char_search = self.last_char_search;
        state.vi.last_vi_change = self.last_vi_change.clone();
        state.vi.last_change_is_cancelled_operator = self.last_change_is_cancelled_operator;
        state.vi.last_change_is_initial_insert = self.last_change_is_initial_insert;
    }

    fn save_persistent_state(&mut self, state: &EditorState) {
        self.kill_ring = state.kill.kill_ring.clone();
        self.last_keyboard_macro = state.macro_state.last_keyboard_macro.clone();
        self.keyboard_macro_recording = state.macro_state.keyboard_macro.clone();
        self.last_incremental_search = state.search.last_incremental_search.clone();
        self.last_incremental_search_direction = state.search.last_incremental_search_direction;
        self.last_non_incremental_search = state.search.last_non_incremental_search.clone();
        self.last_non_incremental_search_direction =
            state.search.last_non_incremental_search_direction;
        self.last_non_incremental_search_match_index =
            state.search.last_non_incremental_search_match_index;
        self.last_char_search = state.vi.last_char_search;
        self.last_vi_change = state.vi.last_vi_change.clone();
        self.last_change_is_cancelled_operator = state.vi.last_change_is_cancelled_operator;
        self.last_change_is_initial_insert = state.vi.last_change_is_initial_insert;
    }

    /// Read line.
    pub fn read_line(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
    ) -> Result<ReadlineResult, ReadlineError> {
        self.bind_tty_special_chars();
        if let Err(setup_err) = self.reset_after_signal() {
            let _ = self.cleanup_after_signal();
            return Err(setup_err);
        }
        let cleanup = ReadLineCleanup {
            editor: self,
            armed: true,
        };
        let result = cleanup.editor.read_line_raw(prompt, hooks);
        let restore_result = cleanup.finish();
        match (result, restore_result) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(err), _) => Err(err),
            (Ok(_), Err(err)) => Err(err),
        }
    }

    fn read_line_raw(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
    ) -> Result<ReadlineResult, ReadlineError> {
        self.read_line_raw_with_clock(prompt, hooks, Instant::now)
    }

    fn read_line_raw_with_clock(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
        mut now: impl FnMut() -> Instant,
    ) -> Result<ReadlineResult, ReadlineError> {
        self.reset_runtime_keymap_for_new_line();
        let mut state = EditorState::new(prompt, self.pending_initial_line.take());
        self.restore_persistent_state(&mut state);
        self.report_inputrc_diagnostics()?;
        self.render(&mut state)?;

        if let Some(edit) = hooks.pre_input() {
            crate::command::apply_edit(&mut state, edit);
            self.render(&mut state)?;
        }

        // A keyboard-macro replay that accepted a line continues in this
        // prompt, like GNU Readline, which keeps the macro bytes in the
        // input stream across the accept-line that ended the previous read.
        if !self.pending_macro_replay.is_empty() {
            let remaining = std::mem::take(&mut self.pending_macro_replay);
            let outcome = self.replay_macro_bytes(&mut state, &remaining, hooks)?;
            if !matches!(outcome, EditorOutcome::Continue) {
                return self.finish_outcome(&mut state, outcome);
            }
            self.render(&mut state)?;
        }

        let mut pending_key_timeout: Option<(Instant, Duration)> =
            if state.input.pending_key.is_empty() {
                None
            } else {
                self.keyseq_timeout().map(|timeout| (now(), timeout))
            };
        loop {
            if let Some(signal) = hooks.check_signals() {
                if let Some(result) = self.handle_checked_signal(&mut state, signal)? {
                    self.save_persistent_state(&state);
                    return Ok(result);
                }
                self.render(&mut state)?;
                continue;
            }

            let timeout = if state.input.pending_key.is_empty() {
                pending_key_timeout = None;
                self.keyseq_timeout()
            } else {
                let read_started = now();
                if pending_key_timeout.is_none() {
                    pending_key_timeout =
                        self.keyseq_timeout().map(|timeout| (read_started, timeout));
                }
                if pending_key_timeout.is_some_and(|(started, timeout)| {
                    read_started.saturating_duration_since(started) >= timeout
                }) {
                    let pending = std::mem::take(&mut state.input.pending_key);
                    pending_key_timeout = None;
                    let outcome = self.handle_unbound(&mut state, &pending, hooks)?;
                    if !matches!(outcome, EditorOutcome::Continue) {
                        return self.finish_outcome(&mut state, outcome);
                    }
                    self.render(&mut state)?;
                    continue;
                }
                pending_key_timeout.map(|(started, timeout)| {
                    timeout.saturating_sub(read_started.saturating_duration_since(started))
                })
            };
            let event = match self.read_input_event(timeout) {
                Ok(event) => event,
                Err(error)
                    if state.paste.bracketed_paste
                        && error.kind() != io::ErrorKind::Interrupted =>
                {
                    // The nested Readline paste read ends on a negative key, so
                    // expose its accumulated bytes before reporting a fatal error.
                    self.finish_bracketed_paste(&mut state);
                    self.render(&mut state)?;
                    if error.kind() == io::ErrorKind::UnexpectedEof {
                        continue;
                    }
                    return Err(error.into());
                }
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                    // GNU Readline 8.3 returns a buffered partial line when a
                    // finite input stream ends without a newline. Keep empty
                    // stream EOF distinct, and use bytes rather than a string
                    // conversion so the editor's byte-oriented buffer is intact.
                    let outcome = if state.buffer.as_bytes().is_empty() {
                        EditorOutcome::Eof
                    } else {
                        EditorOutcome::Accepted(state.buffer.as_bytes().to_vec())
                    };
                    return self.finish_outcome(&mut state, outcome);
                }
                Err(error) => return Err(error.into()),
            };

            match event {
                TerminalEvent::Wakeup => continue,
                TerminalEvent::Timeout => {
                    if timeout.is_some() && !state.input.pending_key.is_empty() {
                        let pending = std::mem::take(&mut state.input.pending_key);
                        pending_key_timeout = None;
                        let outcome = self.handle_unbound(&mut state, &pending, hooks)?;
                        if !matches!(outcome, EditorOutcome::Continue) {
                            return self.finish_outcome(&mut state, outcome);
                        }
                        self.render(&mut state)?;
                    }
                    continue;
                }
                TerminalEvent::Resize(size) => {
                    state.display.last_terminal_size = Some(size);
                    self.render(&mut state)?;
                    continue;
                }
                TerminalEvent::Signal(signal) => {
                    if let Some(result) = self.handle_terminal_signal(&mut state, signal)? {
                        self.save_persistent_state(&state);
                        return Ok(result);
                    }
                    self.render(&mut state)?;
                    continue;
                }
                TerminalEvent::Bytes(bytes) if bytes.is_empty() => continue,
                TerminalEvent::Bytes(bytes) => {
                    let (outcome, remainder, drawn) =
                        self.dispatch_input_bytes(&mut state, &bytes, hooks)?;
                    if !remainder.is_empty() {
                        // The bytes that follow an accepted line stay in
                        // the input stream, like GNU Readline, so the next
                        // read continues with them.
                        self.pending_input.extend(remainder);
                    }
                    if state.input.interrupted {
                        self.save_persistent_state(&state);
                        return Ok(ReadlineResult::Interrupted);
                    }
                    pending_key_timeout = if state.input.pending_key.is_empty() {
                        None
                    } else {
                        self.keyseq_timeout().map(|timeout| (now(), timeout))
                    };
                    if matches!(outcome, EditorOutcome::Continue) {
                        // The batch's text is drawn when the batch ends,
                        // unless a key already drew it.
                        if !drawn || state.display.pending_text {
                            self.render(&mut state)?;
                        }
                    } else {
                        return self.finish_outcome(&mut state, outcome);
                    }
                }
            }
        }
    }

    fn handle_checked_signal(
        &mut self,
        state: &mut EditorState,
        signal: i32,
    ) -> Result<Option<ReadlineResult>, ReadlineError> {
        // Hook-observed signals take the same restore/echo/reraise path as
        // terminal signals so `^C` output and raw-mode re-entry agree.
        self.handle_terminal_signal(state, signal)
    }

    pub(crate) fn echo_signal_interrupt(
        &mut self,
        state: &mut EditorState,
    ) -> Result<(), ReadlineError> {
        if state.display.rendered_cursor_row > 0 {
            self.terminal.move_up(state.display.rendered_cursor_row)?;
        }
        self.terminal.move_to_column(0)?;
        self.terminal.clear_to_screen_end()?;
        let (prompt, _) = self.effective_prompt(state);
        self.terminal
            .write_bytes(&crate::buffer::rendered_string_to_bytes(&prompt))?;
        self.terminal.write("^C\r\n")?;
        self.terminal.flush()?;
        state.display.rendered_rows = 0;
        state.display.rendered_cursor_row = 0;
        Ok(())
    }

    fn finish_outcome(
        &mut self,
        state: &mut EditorState,
        outcome: EditorOutcome,
    ) -> Result<ReadlineResult, ReadlineError> {
        self.save_persistent_state(state);
        match outcome {
            EditorOutcome::Continue
            | EditorOutcome::MacroOverflow
            | EditorOutcome::MacroAborted => {
                unreachable!("continue outcomes are handled in the read loop")
            }
            EditorOutcome::Accepted(bytes) => {
                self.move_below_rendered_line(state)?;
                self.terminal.flush()?;
                if self.flag(BoolVariable::RevertAllAtNewline) {
                    for edit in state.committed_history_edits.drain(..) {
                        self.history.restore_line_and_undo(
                            edit.index,
                            edit.line_bytes,
                            edit.undo_list,
                            edit.modified,
                        );
                    }
                    self.history.revert_current_edit();
                }
                // Explicit History insertions allow empty entries; automatic
                // editor history keeps its separate empty-line suppression.
                if self.config.auto_add_history {
                    if bytes.is_empty() {
                        self.history.reset_cursor();
                    } else {
                        self.history.push_bytes(bytes.clone());
                        self.history.reset_cursor();
                    }
                    self.enforce_history_size_limit(Some(state));
                }
                Ok(ReadlineResult::Line(bytes))
            }
            EditorOutcome::Eof => {
                self.move_below_rendered_line(state)?;
                self.terminal.flush()?;
                Ok(ReadlineResult::Eof)
            }
        }
    }

    fn bind_tty_special_chars(&mut self) {
        if !self.flag(BoolVariable::BindTtySpecialChars) {
            return;
        }
        for (byte, command_name) in self.terminal.tty_special_bindings() {
            let command = if command_name == "end-of-file" {
                EditCommand::DeleteChar
            } else if let Some(command) = EditCommand::parse(command_name) {
                command
            } else {
                continue;
            };
            let sequence = crate::keymap::KeySequence::new(vec![byte]);
            for map in self.tty_special_binding_maps() {
                if self.keymap.is_user_binding(map, &sequence) {
                    continue;
                }
                let binding = if command_name == "end-of-file"
                    && matches!(map, KeyMapName::ViCommand | KeyMapName::ViInsert)
                {
                    KeyBinding::NamedCommand("vi-eof-maybe".to_string())
                } else {
                    KeyBinding::Command(command)
                };
                self.keymap.bind(map, sequence.clone(), binding);
            }
        }
    }

    fn reset_runtime_keymap_for_new_line(&mut self) {
        let mode = self
            .variables
            .get("editing-mode")
            .map(String::as_str)
            .unwrap_or(match self.config.editing_mode {
                crate::config::EditingMode::Emacs => "emacs",
                crate::config::EditingMode::Vi => "vi",
            });
        self.keymap.set_current(match mode {
            "vi" => KeyMapName::ViInsert,
            _ => KeyMapName::EmacsStandard,
        });
    }

    fn tty_special_binding_maps(&self) -> Vec<KeyMapName> {
        if self
            .variables
            .get("editing-mode")
            .map(String::as_str)
            .unwrap_or(match self.config.editing_mode {
                crate::config::EditingMode::Emacs => "emacs",
                crate::config::EditingMode::Vi => "vi",
            })
            == "vi"
        {
            vec![KeyMapName::ViInsert, KeyMapName::ViCommand]
        } else {
            vec![KeyMapName::EmacsStandard]
        }
    }

    pub(crate) fn effective_editing_mode_is_vi(&self) -> bool {
        self.variables
            .get("editing-mode")
            .map(String::as_str)
            .unwrap_or(match self.config.editing_mode {
                crate::config::EditingMode::Emacs => "emacs",
                crate::config::EditingMode::Vi => "vi",
            })
            == "vi"
    }

    /// Whether consecutive kills may coalesce; GNU appends only outside vi mode.
    pub(crate) fn kill_append_allowed(&self) -> bool {
        !self.effective_editing_mode_is_vi()
    }

    pub(crate) fn variable_is_on(&self, name: &str) -> bool {
        self.variables.is_on(name)
    }

    pub(crate) fn flag(&self, variable: BoolVariable) -> bool {
        self.variables.flag(variable)
    }

    pub(crate) fn search_locale_lowercase(
        &self,
        ignore_case: bool,
    ) -> Option<crate::locale::LocaleLowercase> {
        if ignore_case && self.variables.utf8_locale() {
            self.variables
                .lc_ctype()
                .and_then(crate::locale::LocaleLowercase::new)
        } else {
            None
        }
    }

    fn histchars(&self) -> HistoryChars {
        // GNU has no `histchars` inputrc variable; the characters are fixed.
        HistoryChars::parse("!^#")
    }

    fn history_expansion_policy(&self) -> HistoryExpansionPolicy {
        // GNU has no inputrc variables for the remaining policy fields;
        // embedders configure them per call through `HistoryExpansionPolicy`.
        // The Readline editor keeps single-quote inhibition for the measured
        // Bash prompt path; the pure History API has a distinct direct-library
        // default that expands the pinned `echo '!!` input.
        HistoryExpansionPolicy {
            quick_substitution: false,
            quotes_inhibit_expansion: true,
            ..HistoryExpansionPolicy::default()
        }
    }

    pub(crate) fn ding(&mut self) -> Result<(), ReadlineError> {
        match self.variables.effective_bell() {
            BellKind::None => {}
            BellKind::Audible => {
                self.terminal.write("\x07")?;
                self.terminal.flush()?;
            }
            BellKind::Visible => {
                self.terminal.visible_bell()?;
                self.terminal.flush()?;
            }
        }
        Ok(())
    }

    /// GNU leaves the completion confirmation prompt silent when the
    /// effective bell is visible, while other completion prompts still flash.
    pub(crate) fn ding_for_completion_confirmation(&mut self) -> Result<(), ReadlineError> {
        if matches!(self.variables.effective_bell(), BellKind::Visible) {
            return Ok(());
        }
        self.ding()
    }

    pub(crate) fn expand_history_line(
        &mut self,
        line: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<HistoryExpansion, String> {
        let histchars = self.histchars();
        let policy = self.history_expansion_policy();
        // Split disjoint `Editor` fields so substitution memory persists
        // across expansions and reads while history stays shared.
        let Editor {
            history,
            history_expansion_state,
            ..
        } = self;
        hooks.expand_history(HistoryExpansionContext {
            line,
            history,
            histchars,
            policy: &policy,
            expansion_state: history_expansion_state,
        })
    }

    pub(crate) fn try_expand_history(
        &mut self,
        state: &mut EditorState,
        line: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<Option<Vec<u8>>, ReadlineError> {
        match self.expand_history_line(line, hooks) {
            Ok(expanded) if expanded.status == HistoryExpansionStatus::PrintOnly => {
                // The print-only result is not error text, but GNU writes it
                // to standard error as well, so it takes the same sink.
                self.report_history_expansion_bytes(state, &expanded.line)?;
                state.after_non_kill_command();
                Ok(None)
            }
            Ok(expanded) => Ok(Some(expanded.line)),
            Err(message) => {
                self.report_history_expansion_message(state, &message)?;
                state.after_non_kill_command();
                Ok(None)
            }
        }
    }

    /// Report a history expansion message.
    ///
    /// A failure is error text, so it goes to the diagnostic sink with the
    /// other error families. The print-only result is not error text, but
    /// GNU writes it to standard error as well, so it takes the same sink.
    pub(crate) fn report_history_expansion_message(
        &mut self,
        state: &mut EditorState,
        message: &str,
    ) -> Result<(), ReadlineError> {
        self.report_history_expansion_bytes(state, message.as_bytes())
    }

    pub(crate) fn report_history_expansion_bytes(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
    ) -> Result<(), ReadlineError> {
        self.write_diagnostic_bytes_below_rendered_line(state, bytes)?;
        self.terminal.flush()?;
        Ok(())
    }

    /// Apply the current `history-size` to history that already exists.
    ///
    /// `History` keeps its own cursor and pending edit behavior. The editor's
    /// references to entries follow the survivors of a front trim instead.
    fn enforce_history_size_limit(&mut self, state: Option<&mut EditorState>) {
        let before = self.history.len();
        self.history
            .enforce_max_len_preserving_position(self.variables.history_size_limit());
        let removed = before.saturating_sub(self.history.len());
        if removed == 0 {
            return;
        }
        self.last_non_incremental_search_match_index =
            shifted_history_index(self.last_non_incremental_search_match_index, removed);
        if let Some(state) = state {
            state.shift_history_indices(removed);
        }
    }

    pub(crate) fn read_input_event(
        &mut self,
        timeout: Option<Duration>,
    ) -> io::Result<TerminalEvent> {
        if !self.pending_input.is_empty() {
            return Ok(TerminalEvent::Bytes(std::mem::take(
                &mut self.pending_input,
            )));
        }
        self.terminal.read_event(timeout)
    }

    pub(crate) fn read_completion_response(
        &mut self,
        hooks: &mut impl Hooks,
    ) -> io::Result<TerminalEvent> {
        loop {
            if let Some(signal) = hooks.check_signals() {
                return Ok(TerminalEvent::Signal(signal));
            }
            match self.read_input_event(None)? {
                TerminalEvent::Wakeup | TerminalEvent::Timeout => continue,
                TerminalEvent::Bytes(bytes) if bytes.len() > 1 => {
                    let first = bytes[0];
                    self.pending_input.extend(bytes[1..].iter().copied());
                    return Ok(TerminalEvent::Bytes(vec![first]));
                }
                event => return Ok(event),
            }
        }
    }

    fn keyseq_timeout(&self) -> Option<Duration> {
        let timeout = self
            .variables
            .get("keyseq-timeout")
            .and_then(|value| value.parse::<isize>().ok())
            .unwrap_or(self.config.keyseq_timeout_ms as isize);
        (timeout > 0).then(|| Duration::from_millis(timeout as u64))
    }

    /// Persist the displayed line into its history entry, recording the
    /// entry's original state so accept-line can restore it when
    /// `revert-all-at-newline` is enabled.
    fn commit_history_edit(&mut self, state: &mut EditorState, index: usize) {
        state.commit_pending_undo();
        let original = if self.flag(BoolVariable::RevertAllAtNewline)
            && !state
                .committed_history_edits
                .iter()
                .any(|edit| edit.index == index)
        {
            self.history.get(index).map(|entry| {
                (
                    entry.line_bytes.clone(),
                    entry.undo_list.clone(),
                    entry.modified,
                )
            })
        } else {
            None
        };
        self.history
            .set_line_bytes(index, state.buffer.as_bytes().to_vec());
        self.history
            .set_undo_list(index, state.undo_snapshot_lines());
        if let Some((line_bytes, undo_list, modified)) = original {
            state.committed_history_edits.push(CommittedHistoryEdit {
                index,
                line_bytes,
                undo_list,
                modified,
            });
        }
    }

    /// Replace the buffer with a history line, preserving the edit left behind.
    ///
    /// The current history cursor normally identifies the entry represented by
    /// `line`. Search overlays may display another entry without moving that
    /// cursor, so callers with an overlay use `replace_from_history_at`.
    pub(crate) fn replace_from_history(&mut self, state: &mut EditorState, line: &[u8]) {
        let target = self.history.current_index();
        self.replace_from_history_at(state, target, line);
    }

    /// Replace the buffer with a line from an explicit history entry.
    ///
    /// Before changing the displayed entry, persist the current buffer and its
    /// undo state to the entry that owns it. This remains distinct from the
    /// history cursor when an incremental or non-incremental search overlays
    /// a match without moving the cursor.
    pub(crate) fn replace_from_history_at(
        &mut self,
        state: &mut EditorState,
        target: Option<usize>,
        line: &[u8],
    ) {
        let target = target.filter(|index| self.history.get(*index).is_some());
        let source = state.history_entry_index;
        let source_is_current = source.is_some_and(|index| self.history.get(index).is_some());
        let same_source = source_is_current && source == target;

        if source_is_current && let Some(index) = source {
            if same_source {
                state.commit_pending_undo();
                self.history
                    .set_undo_list(index, state.undo_snapshot_lines());
            } else {
                self.commit_history_edit(state, index);
            }
        }

        // A line already owned by this entry is a no-op even when the buffer
        // contains an edit newer than the stored line.
        if same_source {
            return;
        }

        let point = state.buffer.point();
        state.buffer = LineBuffer::from_bytes(line.to_vec());
        state.original_line = line.to_vec();
        state.history_entry_index = target;
        state.history_modified = false;
        state.clear_undo();
        if let Some(index) = target
            && let Some(undo_list) = self.history.undo_list(index)
        {
            state.restore_undo_snapshot_lines(undo_list);
        }
        if self.flag(BoolVariable::HistoryPreservePoint) {
            state.buffer.set_point(point);
        }
        // Vi command-mode recall starts at the first byte so an immediate
        // motion or edit applies to the recalled line. This placement wins
        // over a preserved point from the line that was left behind.
        if self.keymap.current() == KeyMapName::ViCommand {
            state.buffer.set_point(0);
        }
    }

    /// GNU's _rl_isearch_init calls _rl_maybe_replace_line before copying the
    /// history list. Commit an edited recalled entry with its undo state. The
    /// point-aware first match still belongs to the displayed line, which the
    /// caller records for the search state.
    pub(crate) fn commit_history_edit_before_search(&mut self, state: &mut EditorState) -> bool {
        let Some(index) = state.history_entry_index else {
            return false;
        };
        if self
            .history
            .get(index)
            .is_none_or(|entry| entry.line_bytes == state.buffer.as_bytes())
        {
            return false;
        }
        self.commit_history_edit(state, index);
        true
    }

    pub(crate) fn is_isearch_terminator(&self, bytes: &[u8]) -> bool {
        let terminators = self
            .variables
            .get_bytes("isearch-terminators")
            .map(Vec::as_slice)
            .unwrap_or(b"\x1b\n");
        bytes.len() == 1 && terminators.contains(&bytes[0])
    }
}

pub(crate) enum EditorOutcome {
    /// Continue.
    Continue,
    /// Accepted.
    Accepted(Vec<u8>),
    /// Eof.
    Eof,
    /// Inputrc macro nesting limit reached; unwinds active macro suffixes.
    MacroOverflow,
    /// Abort inside an inputrc macro; unwinds active macro suffixes.
    MacroAborted,
}

#[cfg(test)]
mod tests;
