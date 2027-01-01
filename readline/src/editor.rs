use crate::bind::BindApi;
use crate::buffer::LineBuffer;
use crate::completion::ReadlineCompletionMetadata;
use crate::config::{Config, InputrcPath};
use crate::hooks::{
    ActiveReadConfiguration, HighlightSpan, HistoryExpansionContext, Hooks, LineHint,
};
use crate::inputrc::{InputrcDiagnostic, InputrcParser, inputrc_path_for_reload};
use crate::keymap::{EditCommand, KeyBinding, KeyMap, KeyMapError, KeyMapName, KeySequence};
use crate::prompt::Prompt;
use crate::redisplay::{RedisplayCallback, RedisplayContext, RedisplayFrame, RedisplayIo};
use crate::state::*;
use crate::terminal::{SigintPolicy, TerminalEvent, TerminalIo, TerminalSize, escape};
use crate::variables::{BellKind, BoolVariable, Variables};
use history::expansion::{
    HistoryChars, HistoryExpansionPolicy, HistoryExpansionState, HistoryExpansionStatus,
};
use history::{History, HistoryBackend};
use std::collections::VecDeque;
use std::fmt;
use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

mod session;
pub use session::{
    ReadLineCompletionPrompt, ReadLineRuntimeFlags, ReadLineSearchMode, ReadLineSession,
    ReadLineSnapshot, SavedReadLineState, SuspendedReadLine,
};

/// Outcome of one blocking read or [`ReadLineSession`].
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
    /// The active read's line deadline expired before acceptance.
    ///
    /// Returned by [`ReadLineSession::poll`] or [`ReadLineSession::feed`] when
    /// the host sets a deadline with [`ReadLineSession::set_deadline`], or by
    /// [`Editor::read_line_with`] when its [`ReadOptions::timeout`] expires.
    /// The line is not accepted or added to history.
    TimedOut,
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

fn next_editor_id() -> u64 {
    static NEXT_EDITOR_ID: AtomicU64 = AtomicU64::new(1);
    // Wrapping is harmless: ids only need to differ for live editors.
    NEXT_EDITOR_ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) type LineHighlighter = dyn FnMut(&[u8], usize) -> Vec<HighlightSpan> + Send;

pub(crate) type LineHinter<H> = dyn FnMut(&[u8], usize, &H) -> Option<LineHint> + Send;

#[derive(Default)]
struct PendingInput {
    bytes: VecDeque<u8>,
    // A nested read can leave a terminal tail after the outer stuffed bytes.
    stuffed_prefix: usize,
}

impl PendingInput {
    fn stuffed(bytes: Vec<u8>) -> Self {
        Self {
            stuffed_prefix: bytes.len(),
            bytes: bytes.into(),
        }
    }
}

enum PendingEvent {
    Stuffed(Vec<u8>),
    Deferred(TerminalEvent),
}

/// Line editor with a synchronous history backend (in-memory [`History`] by default).
///
/// Pass a custom [`HistoryBackend`] to [`Self::new`] or [`Self::try_new`].
/// [`Self::history`] and [`Self::history_mut`] expose the concrete backend;
/// the host, not the editor, decides how and when to persist it.
pub struct Editor<T, H: HistoryBackend = History>
where
    T: TerminalIo,
{
    config: Config,
    pub(crate) terminal: T,
    pub(crate) sigint_policy: SigintPolicy,
    /// Whether the terminal defers wrapping after its rightmost column.
    pub(crate) auto_wrap: bool,
    /// Whether this read requested terminal meta mode, retained for cleanup
    /// even if an in-read hook changes the mutable `enable-meta-key` value.
    meta_key_mode_requested: bool,
    keypad_mode_requested: bool,
    bracketed_paste_mode_requested: bool,
    pub(crate) screen_size_override: Option<TerminalSize>,
    pub(crate) history: H,
    pub(crate) keymap: KeyMap,
    default_keymap: Option<KeyMapName>,
    pub(crate) variables: Variables,
    // Accessed only through `get_mut`; these mutexes keep Send-only callbacks Sync.
    pub(crate) line_highlighter: Option<Mutex<Box<LineHighlighter>>>,
    pub(crate) line_hinter: Option<Mutex<Box<LineHinter<H>>>>,
    pub(crate) redisplay_callback: Option<Mutex<Box<RedisplayCallback>>>,
    pub(crate) pending_initial_line: Option<Vec<u8>>,
    /// Host-supplied starting column for the next read (one-shot, default 0).
    pub(crate) pending_initial_column: Option<usize>,
    pub(crate) history_expansion_state: HistoryExpansionState,
    pub(crate) kill_ring: KillRing,
    pub(crate) last_keyboard_macro: Option<std::sync::Arc<MacroInput>>,
    pub(crate) keyboard_macro_recording: Option<MacroInput>,
    pub(crate) pending_macro_replay: Vec<MacroReplay>,
    pub(crate) search_memory: SearchMemory,
    pub(crate) last_char_search: Option<(CharSearchMode, char)>,
    pub(crate) last_vi_change: Option<std::sync::Arc<ViChange>>,
    /// Readline-compatible completion globals retained across line reads.
    pub(crate) readline_completion: ReadlineCompletionMetadata,
    pub(crate) last_change_is_cancelled_operator: bool,
    pub(crate) last_change_is_initial_insert: bool,
    initial_inputrc_error: Option<String>,
    inputrc_diagnostics: Vec<InputrcDiagnostic>,
    inputrc_report_pending: bool,
    /// Unconsumed input bytes, including the remainder after an accepted line.
    pending_input: PendingInput,
    /// Events drained after `pending_input` and before new terminal reads.
    /// Advisory wakeups and expired timers are session-local and are not kept.
    pending_events: VecDeque<PendingEvent>,
    /// Unique identity for checkpoint tokens; assigned once per editor.
    editor_id: u64,
    /// Monotonic per-read generation; each `begin_read` increments it.
    read_seq: u64,
    /// Persistent relative read timeout for subsequent reads, if set.
    ///
    /// `None` (the default) leaves reads unlimited unless an explicit
    /// per-read timeout is supplied. Set with [`Self::set_read_timeout`] and
    /// cleared with [`Self::clear_read_timeout`].
    pub(crate) read_timeout: Option<Duration>,
    /// Test-only override of platform eligibility for the shared portable
    /// search-mapper selector.
    #[cfg(test)]
    force_portable_search_lowercase: bool,
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    /// Create an editor with the supplied terminal and history backend.
    pub fn new(config: Config, terminal: T, history: H) -> Self {
        let mut line = Self::new_without_inputrc(config, terminal, history);
        if let Err(err) = line.reload_inputrc() {
            line.initial_inputrc_error = Some(err.to_string());
        }
        line
    }

    /// Create an editor, returning an error if loading inputrc fails.
    pub fn try_new(config: Config, terminal: T, history: H) -> Result<Self, ReadlineError> {
        let mut line = Self::new_without_inputrc(config, terminal, history);
        line.reload_inputrc()?;
        Ok(line)
    }

    fn new_without_inputrc(config: Config, terminal: T, history: H) -> Self {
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
            meta_key_mode_requested: false,
            keypad_mode_requested: false,
            bracketed_paste_mode_requested: false,
            screen_size_override: None,
            terminal,
            history,
            keymap,
            default_keymap: None,
            variables,
            line_highlighter: None,
            line_hinter: None,
            redisplay_callback: None,
            pending_initial_line: None,
            pending_initial_column: None,
            history_expansion_state: HistoryExpansionState::new(),
            kill_ring: KillRing::default(),
            last_keyboard_macro: None,
            keyboard_macro_recording: None,
            pending_macro_replay: Vec::new(),
            search_memory: SearchMemory::default(),
            last_char_search: None,
            last_vi_change: None,
            readline_completion: ReadlineCompletionMetadata::default(),
            last_change_is_cancelled_operator: false,
            last_change_is_initial_insert: false,
            initial_inputrc_error: None,
            inputrc_diagnostics: Vec::new(),
            inputrc_report_pending: false,
            pending_input: PendingInput::default(),
            pending_events: VecDeque::new(),
            editor_id: next_editor_id(),
            read_seq: 0,
            read_timeout: None,
            #[cfg(test)]
            force_portable_search_lowercase: false,
        }
    }

    /// Set the dimensions used by future reads without resizing the host terminal.
    ///
    /// Zero columns or rows are normalized independently to the editor defaults.
    /// The override persists across reads until [`Self::resize_terminal`] or a
    /// backend resize event supplies current dimensions. Use
    /// [`ReadLineSession::set_screen_size`] to update an active host-driven read.
    pub fn set_screen_size(&mut self, size: TerminalSize) {
        self.screen_size_override = Some(size);
    }

    /// Clear a screen-size override and query the terminal backend.
    ///
    /// This affects subsequent reads; use [`ReadLineSession::resize_terminal`]
    /// to remeasure and redraw an active host-driven read. Returns the usable
    /// dimensions after zero-size and wrap-policy normalization. If the
    /// backend cannot report its size, the editor uses 80 columns by 24 rows.
    pub fn resize_terminal(&mut self) -> TerminalSize {
        self.screen_size_override = None;
        self.usable_terminal_size()
    }

    /// Set the host-observed, zero-based starting column for the next read.
    ///
    /// Use this before starting a read if the host has written unterminated
    /// output on the current row. The edit-line frame starts at `column`;
    /// output below it starts at column zero. This value is one-shot: the
    /// next read consumes it, and later reads default to zero. The editor
    /// never queries the cursor. Values at or beyond the terminal width are
    /// clamped to the last column when the read starts.
    pub fn set_initial_column(&mut self, column: usize) {
        self.pending_initial_column = Some(column);
    }

    /// Set an opt-in byte-oriented line highlighter.
    ///
    /// The callback receives the unchanged raw edit-line bytes and the current
    /// byte point whenever the editor redraws them. It returns sorted,
    /// non-overlapping [`HighlightSpan`]s.
    /// It supplies only SGR style sequences; Sushline writes all terminal output
    /// and keeps highlighting out of cursor and mark calculations. The callback
    /// is owned by this editor, may run repeatedly during redraw, and must not
    /// write to the terminal. It is `Send`, preserving `Editor`'s `Send` and
    /// `Sync` auto-traits when its terminal backend supports them. Clear it
    /// with [`Self::clear_line_highlighter`].
    pub fn set_line_highlighter(
        &mut self,
        highlighter: impl FnMut(&[u8], usize) -> Vec<HighlightSpan> + Send + 'static,
    ) {
        self.line_highlighter = Some(Mutex::new(Box::new(highlighter)));
    }

    /// Clear the optional edit-line highlighter.
    pub fn clear_line_highlighter(&mut self) {
        self.line_highlighter = None;
    }

    /// Set an opt-in callback that supplies a display-only suffix for the edit line.
    ///
    /// The callback receives the raw line bytes, byte point, and read-only
    /// access to the concrete history backend. It may run repeatedly during
    /// redraw and must not write to the terminal. It is not called while a
    /// non-incremental search or named-command prompt hides the edit line.
    /// Return `None` to display no hint. Sushline renders and styles the suffix
    /// without changing the edit line, selection, undo, or history.
    /// Applications can explicitly append it with
    /// [`CommandEditor::accept_line_hint`](crate::CommandEditor::accept_line_hint).
    ///
    /// The callback is owned by the editor and must be `Send + 'static`.
    /// The callback does not affect whether `Editor` is `Send` or `Sync`.
    pub fn set_line_hinter(
        &mut self,
        hinter: impl FnMut(&[u8], usize, &H) -> Option<LineHint> + Send + 'static,
    ) {
        self.line_hinter = Some(Mutex::new(Box::new(hinter)));
    }

    /// Clear the optional edit-line hinter.
    pub fn clear_line_hinter(&mut self) {
        self.line_hinter = None;
    }

    /// Set a per-editor callback that replaces built-in prompt/line rendering.
    ///
    /// The editor owns redisplay, terminal lifecycle, editing, and acceptance.
    /// Blocking reads keep the editor's event loop; host-driven sessions keep
    /// the caller's event loop and event feeding. In either path, the editor
    /// clears the previous frame, invokes the callback with
    /// the raw line bytes and byte point (including cursor-only moves), the
    /// mark, the effective prompt text/bytes and width, a `line_is_hidden` flag for
    /// search and named-command overlays, and the usable terminal dimensions,
    /// then records the returned [`RedisplayFrame`] and flushes. There is no
    /// process-global state.
    ///
    /// The callback draws only through [`RedisplayIo`]; it cannot read events
    /// or change terminal modes. A frame whose cursor row lies beyond its last
    /// row is reported as an I/O error, never a panic. Completion listings,
    /// session messages, and diagnostics retain their existing output handling;
    /// the callback replaces only the edit frame and does not render those
    /// outputs. Echo-area messages appear through the effective prompt. The
    /// replacement bypasses the configured line highlighter and hinter
    /// for the replaced redraw, without changing the accepted bytes.
    ///
    /// The callback is owned by this editor, may run repeatedly during redraw,
    /// and must be `Send + 'static`. It is stored behind a mutex like the
    /// line highlighter, preserving `Editor`'s `Send` and `Sync` traits when
    /// the terminal backend supports them. Clear it with
    /// [`Self::clear_redisplay_callback`].
    pub fn set_redisplay_callback(
        &mut self,
        callback: impl FnMut(RedisplayContext<'_>, RedisplayIo<'_>) -> std::io::Result<RedisplayFrame>
        + Send
        + 'static,
    ) {
        self.redisplay_callback = Some(Mutex::new(Box::new(callback)));
    }

    /// Clear the optional redisplay replacement and restore built-in rendering.
    pub fn clear_redisplay_callback(&mut self) {
        self.redisplay_callback = None;
    }

    pub(crate) fn has_redisplay_callback(&self) -> bool {
        self.redisplay_callback.is_some()
    }

    /// Set the pause for `blink-matching-paren` and return its previous value.
    ///
    /// Built-in redisplay skips the pause during macro playback and when
    /// input is already buffered. Otherwise it waits synchronously, even in
    /// a host-driven session, for at most the remaining read budget.
    /// `Duration::ZERO` skips the wait, not the cursor moves.
    pub fn set_paren_blink_timeout(&mut self, timeout: Duration) -> Duration {
        std::mem::replace(&mut self.config.paren_blink_timeout, timeout)
    }

    fn has_queued_input(&self) -> bool {
        !self.pending_macro_replay.is_empty()
            || !self.pending_input.bytes.is_empty()
            || !self.pending_events.is_empty()
    }

    pub(crate) fn pause_for_blink(&self, state: &EditorState) {
        if state.input.typeahead || self.has_queued_input() {
            return;
        }
        let mut pause = self.config.paren_blink_timeout;
        if let Some(deadline) = state.read_deadline {
            pause = pause.min(deadline.saturating_duration_since(std::time::Instant::now()));
        }
        if !pause.is_zero() {
            std::thread::sleep(pause);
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

    /// Persistent relative read timeout for subsequent reads.
    ///
    /// This is the `rl_set_timeout` outcome: the next blocking
    /// [`Editor::read_line`] or host-driven [`Editor::start_read_line`] (and
    /// nested reads started from a suspended session) expire with
    /// [`ReadlineResult::TimedOut`] after `timeout` unless an explicit
    /// per-read timeout overrides it. The default is `None` (no timeout).
    /// Changing the setting during a read only affects later reads; the
    /// active read keeps the deadline sampled when it started, matching the
    /// measured GNU Readline 8.3-p6 behavior where `rl_set_timeout` and
    /// `rl_clear_timeout` from a bound command leave the active `readline`
    /// live. An explicit timeout in [`Editor::read_line_with`] or
    /// [`Editor::start_read_line_with`] wins for that read without changing
    /// this setting. Use
    /// [`ReadLineSession::set_deadline`] to change the active host-driven
    /// deadline.
    pub fn read_timeout(&self) -> Option<Duration> {
        self.read_timeout
    }

    /// Set the persistent relative read timeout for subsequent reads.
    ///
    /// See [`Self::read_timeout`] for inheritance and precedence. A zero
    /// duration expires the next read immediately once startup input is
    /// drained, like an already-expired explicit timeout.
    pub fn set_read_timeout(&mut self, timeout: Duration) {
        self.read_timeout = Some(timeout);
    }

    /// Clear the persistent relative read timeout.
    ///
    /// Later reads are unlimited unless an explicit per-read timeout is
    /// supplied. Clearing during a read leaves the active deadline in place;
    /// it still expires, matching the measured GNU `rl_clear_timeout`
    /// behavior.
    pub fn clear_read_timeout(&mut self) {
        self.read_timeout = None;
    }

    /// Initial inputrc error.
    pub fn initial_inputrc_error(&self) -> Option<&str> {
        self.initial_inputrc_error.as_deref()
    }

    /// Bind the current runtime map. Use [`Self::bind_api_for_keymap`] to bind
    /// a different map without waiting for a read to activate it.
    pub fn bind_api(&mut self) -> BindApi<'_> {
        BindApi::with_history(
            &mut self.keymap,
            &mut self.variables,
            &self.config,
            &mut self.history,
            &mut self.search_memory.match_index,
        )
    }

    /// Register an empty Emacs-style keymap without selecting it.
    /// Names are case-sensitive, exclude whitespace and control characters,
    /// and must not be empty or match a built-in name or alias.
    pub fn create_keymap(&mut self, name: impl Into<String>) -> Result<KeyMapName, KeyMapError> {
        self.keymap.register(name.into(), None)
    }

    /// Snapshot a built-in or registered custom map under a new custom name.
    /// Bindings and explicit overrides (including unbinds) are copied. Emacs
    /// submaps are copied as independent maps with prefix-relative keys.
    pub fn copy_keymap(
        &mut self,
        source: &KeyMapName,
        name: impl Into<String>,
    ) -> Result<KeyMapName, KeyMapError> {
        self.keymap.register(name.into(), Some(source))
    }

    /// Remove a registered custom map and release its bindings.
    ///
    /// Its name can be registered again after removal. If the map is selected
    /// for later reads or is the retained runtime map, that reference falls
    /// back to the built-in map the custom map was based on. Built-in and
    /// unknown maps cannot be removed.
    pub fn remove_keymap(&mut self, map: &KeyMapName) -> Result<(), KeyMapError> {
        let fallback = self.keymap.remove_custom(map)?;
        if self.default_keymap.as_ref() == Some(map) {
            self.default_keymap = Some(fallback);
        }
        Ok(())
    }

    /// Start subsequent reads in this built-in or registered custom map.
    /// In-read mode switches still use the built-in maps and do not change
    /// this default. The selection persists until replaced on this editor.
    pub fn select_keymap(&mut self, map: &KeyMapName) -> Result<(), KeyMapError> {
        self.keymap.validate(map)?;
        self.default_keymap = Some(map.clone().canonical());
        Ok(())
    }

    /// Bind or inspect a built-in or registered custom map without selecting it.
    pub fn bind_api_for_keymap(&mut self, map: &KeyMapName) -> Result<BindApi<'_>, KeyMapError> {
        self.keymap.validate(map)?;
        Ok(self.bind_api().with_target(map.clone()))
    }

    /// Terminal.
    pub fn terminal(&self) -> &T {
        &self.terminal
    }

    /// Terminal mut.
    pub fn terminal_mut(&mut self) -> &mut T {
        &mut self.terminal
    }

    /// Queue raw input bytes on this editor between reads.
    /// A later read processes them as ordinary input, after buffered input and
    /// before requesting more terminal input. An empty slice does nothing.
    /// This method performs no terminal I/O. In hooks, use
    /// [`crate::HookAccess::queue_input`].
    pub fn queue_input(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if self.pending_events.is_empty() {
            let pending = &mut self.pending_input;
            if pending.stuffed_prefix == pending.bytes.len() {
                pending.stuffed_prefix += bytes.len();
            }
            pending.bytes.extend(bytes);
        } else {
            self.queue_input_after_buffered(bytes.to_vec());
        }
    }

    pub(crate) fn queue_input_after_buffered(&mut self, bytes: Vec<u8>) {
        self.pending_events.push_back(PendingEvent::Stuffed(bytes));
    }

    /// Borrow this editor's concrete history backend.
    pub fn history(&self) -> &H {
        &self.history
    }

    /// Mutably borrow this editor's concrete history backend.
    pub fn history_mut(&mut self) -> &mut H {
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
    pub(crate) fn report_inputrc_diagnostics(
        &mut self,
        mut state: Option<&mut EditorState>,
    ) -> Result<bool, ReadlineError> {
        if !self.inputrc_report_pending {
            return Ok(false);
        }
        let diagnostics_on_terminal = state.is_some() && self.terminal.diagnostics_use_terminal();
        self.inputrc_report_pending = false;
        let diagnostics = self
            .inputrc_diagnostics
            .iter()
            .map(format_inputrc_diagnostic)
            .collect::<Vec<_>>();
        for diagnostic in diagnostics {
            if let Some(state) = state.as_deref_mut() {
                self.write_diagnostic_below_rendered_line(state, &diagnostic)?;
            } else {
                self.terminal.write_diagnostic(&diagnostic)?;
                self.terminal.write_diagnostic("\n")?;
            }
        }
        self.terminal.flush()?;
        Ok(diagnostics_on_terminal)
    }

    /// Reload inputrc.
    pub fn reload_inputrc(&mut self) -> Result<(), ReadlineError> {
        self.reload_inputrc_with_state(None)
    }

    pub(crate) fn reload_inputrc_with_state(
        &mut self,
        state: Option<&mut EditorState>,
    ) -> Result<(), ReadlineError> {
        let Some(path) = inputrc_path_for_reload(&self.config.inputrc_path) else {
            return Ok(());
        };
        self.load_inputrc_file_with_state(&path, state)
    }

    /// Restores terminal modes and re-delivers any caught signals left pending
    /// when a read ends or suspends terminal ownership.
    pub fn cleanup_after_signal(&mut self) -> Result<(), ReadlineError> {
        let _ = self.set_bracketed_paste_mode_requested(false);
        if self.meta_key_mode_requested {
            // Hooks can change the live variable after setup; cleanup follows
            // the mode request made for this read rather than that new value.
            let _ = self.set_meta_key_mode_requested(false);
            let _ = self.terminal.flush();
        }
        if self.keypad_mode_requested {
            let _ = self.set_keypad_mode_requested(false);
            let _ = self.terminal.flush();
        }
        self.terminal.restore_mode().map_err(ReadlineError::Io)?;
        self.terminal
            .redeliver_pending_signals()
            .map_err(ReadlineError::Io)
    }

    fn set_meta_key_mode_requested(&mut self, enabled: bool) -> io::Result<()> {
        if enabled {
            // Record first so cleanup is attempted even if a backend reports
            // an error after partially applying the terminal mode.
            self.meta_key_mode_requested = true;
        }
        self.terminal.set_meta_key_enabled(enabled)?;
        if !enabled {
            self.meta_key_mode_requested = false;
        }
        Ok(())
    }

    fn set_keypad_mode_requested(&mut self, enabled: bool) -> io::Result<()> {
        if !enabled && !self.keypad_mode_requested {
            return Ok(());
        }
        if enabled {
            self.keypad_mode_requested = true;
        }
        self.terminal.set_application_keypad_enabled(enabled)?;
        if !enabled {
            self.keypad_mode_requested = false;
        }
        Ok(())
    }

    fn set_bracketed_paste_mode_requested(&mut self, enabled: bool) -> io::Result<()> {
        if !enabled && !self.bracketed_paste_mode_requested {
            return Ok(());
        }
        if enabled {
            self.bracketed_paste_mode_requested = true;
        }
        self.terminal.write(if enabled {
            escape::BRACKETED_PASTE_ON
        } else {
            escape::BRACKETED_PASTE_OFF
        })?;
        self.terminal.flush()?;
        if !enabled {
            self.bracketed_paste_mode_requested = false;
        }
        Ok(())
    }

    /// Reset after signal.
    pub fn reset_after_signal(&mut self) -> Result<(), ReadlineError> {
        self.terminal
            .set_input_meta_enabled(self.flag(BoolVariable::InputMeta))?;
        self.terminal.enter_raw_mode()?;
        self.set_meta_key_mode_requested(self.flag(BoolVariable::EnableMetaKey))?;
        self.set_keypad_mode_requested(self.flag(BoolVariable::EnableKeypad))?;
        self.set_bracketed_paste_mode_requested(self.flag(BoolVariable::EnableBracketedPaste))?;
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
        state.kill.ring = self.kill_ring.clone();
        state.macro_state.last_keyboard_macro = self.last_keyboard_macro.clone();
        state.macro_state.keyboard_macro = self.keyboard_macro_recording.clone();
        state.search.memory = self.search_memory.clone();
        state.vi.last_char_search = self.last_char_search;
        state.vi.last_vi_change = self.last_vi_change.clone();
        state.vi.last_change_is_cancelled_operator = self.last_change_is_cancelled_operator;
        state.vi.last_change_is_initial_insert = self.last_change_is_initial_insert;
    }

    fn save_persistent_state(&mut self, state: &EditorState) {
        self.kill_ring = state.kill.ring.clone();
        self.last_keyboard_macro = state.macro_state.last_keyboard_macro.clone();
        self.keyboard_macro_recording = state.macro_state.keyboard_macro.clone();
        self.search_memory = state.search.memory.clone();
        self.last_char_search = state.vi.last_char_search;
        self.last_vi_change = state.vi.last_vi_change.clone();
        self.last_change_is_cancelled_operator = state.vi.last_change_is_cancelled_operator;
        self.last_change_is_initial_insert = state.vi.last_change_is_initial_insert;
    }

    pub(crate) fn echo_signal_interrupt(
        &mut self,
        state: &mut EditorState,
    ) -> Result<(), ReadlineError> {
        // A replacement owns prompt rendering, so never reprint the built-in
        // prompt here; clear the custom frame and echo the interrupt instead.
        // The continuing read redraws through the callback afterwards.
        // Only the visible `^C` follows `echo-control-characters`: clearing,
        // prompt restoration, and the terminating newline stay unchanged.
        let interrupt_echo = if self.flag(BoolVariable::EchoControlCharacters) {
            "^C\r\n"
        } else {
            "\r\n"
        };
        let origin = self.origin_column(state) as u16;
        if state.display.rendered_cursor_row > 0 {
            self.terminal.move_up(state.display.rendered_cursor_row)?;
        }
        self.terminal.move_to_column(origin)?;
        self.terminal.clear_to_screen_end()?;
        if !self.has_redisplay_callback() {
            let (prompt, _) = self.effective_prompt(state);
            self.terminal
                .write_bytes(&crate::buffer::rendered_string_to_bytes(&prompt))?;
        }
        self.terminal.write(interrupt_echo)?;
        self.terminal.flush()?;
        Self::reset_display_frame(state);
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
            EditorOutcome::Accepted => {
                // Completion output is already below the edit line.
                if state.completion.display.is_some() {
                    self.dismiss_pending_completion(state)?;
                } else if state.buffer.is_empty()
                    && state.accepted_by_newline
                    && self.flag(BoolVariable::EraseEmptyLine)
                {
                    self.erase_rendered_line(state)?;
                } else {
                    if state.display.line_hint.is_some() {
                        self.render_line_without_hint(state)?;
                    }
                    self.move_below_rendered_line(state)?;
                }
                self.terminal.flush()?;
                let revert_all = self.flag(BoolVariable::RevertAllAtNewline);
                let accepted_entry = state.history_entry_index;
                if !revert_all
                    && let Some(index) = accepted_entry
                    && state
                        .committed_history_edits
                        .iter()
                        .any(|edit| edit.index == index && edit.restore_if_displaced)
                {
                    self.commit_history_edit(state, index, false);
                }
                for edit in state.committed_history_edits.drain(..) {
                    if revert_all
                        || (edit.restore_if_displaced && Some(edit.index) != accepted_entry)
                    {
                        self.history.restore_line_and_undo(
                            edit.index,
                            edit.line_bytes,
                            edit.undo_list,
                            edit.modified,
                        );
                    }
                }
                if revert_all {
                    self.history.reset_cursor();
                }
                let bytes = std::mem::take(&mut state.buffer).into_bytes();
                // Explicit History insertions allow empty entries; automatic
                // editor history keeps its separate empty-line suppression.
                if self.config.auto_add_history {
                    // Do not assign an event number to an entry a zero cap discards.
                    if !bytes.is_empty() && self.variables.history_size_limit() != Some(0) {
                        self.history.push_bytes(bytes.clone());
                    }
                    self.history.reset_cursor();
                    self.enforce_history_size_limit(Some(state));
                }
                Ok(ReadlineResult::Line(bytes))
            }
            EditorOutcome::Eof => {
                if state.display.line_hint.is_some() {
                    self.render_line_without_hint(state)?;
                }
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
        let default = self.read_keymap();
        let vi = matches!(
            self.keymap.builtin_map(&default),
            KeyMapName::ViInsert | KeyMapName::ViCommand
        );
        let mut maps = if vi {
            vec![KeyMapName::ViInsert, KeyMapName::ViCommand]
        } else {
            vec![KeyMapName::EmacsStandard]
        };
        if !maps.contains(&default) {
            maps.push(default);
        }
        for (byte, command_name) in self.terminal.tty_special_bindings() {
            let binding = if command_name == "end-of-file" {
                if vi {
                    KeyBinding::NamedCommand("vi-eof-maybe".to_string())
                } else {
                    KeyBinding::Command(EditCommand::DeleteChar)
                }
            } else if let Some(command) = EditCommand::parse(command_name) {
                KeyBinding::Command(command)
            } else {
                continue;
            };
            let sequence = KeySequence::new(vec![byte]);
            for map in &maps {
                if !self.keymap.is_user_binding(map, &sequence) {
                    self.keymap.bind(map, sequence.clone(), binding.clone());
                }
            }
        }
    }

    fn reset_runtime_keymap_for_new_line(&mut self) {
        // GNU Readline starts each vi read in the insertion map, but keeps
        // the active map from the previous read in emacs mode. A host-chosen
        // default remains authoritative for every read.
        if self.configured_editing_mode_is_vi() || self.default_keymap.is_some() {
            self.keymap.set_current(self.read_keymap());
        }
    }

    fn read_keymap(&self) -> KeyMapName {
        self.default_keymap.clone().unwrap_or_else(|| {
            if self.configured_editing_mode_is_vi() {
                KeyMapName::ViInsert
            } else {
                KeyMapName::EmacsStandard
            }
        })
    }

    fn configured_editing_mode_is_vi(&self) -> bool {
        self.variables
            .get("editing-mode")
            .map(String::as_str)
            .unwrap_or(match self.config.editing_mode {
                crate::config::EditingMode::Emacs => "emacs",
                crate::config::EditingMode::Vi => "vi",
            })
            == "vi"
    }

    pub(crate) fn effective_editing_mode_is_vi(&self) -> bool {
        if self.default_keymap.is_some() {
            matches!(
                self.keymap.current_builtin(),
                KeyMapName::ViInsert | KeyMapName::ViCommand
            )
        } else {
            self.configured_editing_mode_is_vi()
        }
    }

    pub(crate) fn effective_editing_mode(&self) -> crate::EditingMode {
        if self.effective_editing_mode_is_vi() {
            crate::EditingMode::Vi
        } else {
            crate::EditingMode::Emacs
        }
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

    #[cfg(test)]
    pub(crate) fn force_portable_search_lowercase_for_test(&mut self) {
        self.force_portable_search_lowercase = true;
    }

    pub(crate) fn search_locale_lowercase(
        &self,
        ignore_case: bool,
    ) -> Option<crate::locale::LocaleLowercase> {
        if !ignore_case || !self.variables.utf8_locale() {
            return None;
        }
        if let Some(name) = self.variables.lc_ctype() {
            // Explicit locale names, including C/non-UTF-8, stay on the
            // existing fallback path with validation; never bypassed.
            return crate::locale::LocaleLowercase::new(name);
        }
        #[cfg(any(
            test,
            not(any(
                target_os = "linux",
                target_os = "android",
                target_os = "macos",
                target_os = "ios",
                target_os = "freebsd",
                target_os = "dragonfly",
                target_os = "netbsd",
                target_os = "openbsd",
                target_os = "windows"
            ))
        ))]
        {
            let platform_requires_portable = !cfg!(any(
                target_os = "linux",
                target_os = "android",
                target_os = "macos",
                target_os = "ios",
                target_os = "freebsd",
                target_os = "dragonfly",
                target_os = "netbsd",
                target_os = "openbsd",
                target_os = "windows"
            ));
            #[cfg(test)]
            let platform_requires_portable =
                platform_requires_portable || self.force_portable_search_lowercase;
            // Tests vary only platform eligibility; this selector and the
            // terminal UTF-8 check remain the production path.
            if self.terminal.uses_utf8_io() && platform_requires_portable {
                return crate::locale::LocaleLowercase::unicode_default();
            }
        }
        None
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

    pub(crate) fn try_expand_history(
        &mut self,
        state: &mut EditorState,
        line: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<Option<Vec<u8>>, ReadlineError> {
        let histchars = self.histchars();
        let policy = self.history_expansion_policy();
        // The expansion state must reach the hook while the editor is
        // borrowed by the hook collection, so it travels as a taken
        // local and is restored after replay; the resident history
        // itself reaches the hook live through the editor. Substitution
        // memory persists across expansions and reads while history
        // stays shared.
        let mut expansion_state = std::mem::take(&mut self.history_expansion_state);
        let outcome = self.completion_hook(state, hooks, |hooks, editor| {
            hooks.expand_history(
                HistoryExpansionContext {
                    line,
                    histchars,
                    policy: &policy,
                    expansion_state: &mut expansion_state,
                },
                editor,
            )
        });
        self.history_expansion_state = expansion_state;
        let (result, edited) = outcome?;
        if edited {
            return Ok(None);
        }
        match result {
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

    pub(crate) fn active_read_configuration(
        &mut self,
        state: &EditorState,
    ) -> ActiveReadConfiguration<'_> {
        ActiveReadConfiguration {
            read_deadline: state.read_deadline,
            persistent_timeout: &mut self.read_timeout,
            keymap: &mut self.keymap,
            variables: &mut self.variables,
            history: &mut self.history,
            persistent_match_index: &mut self.search_memory.match_index,
            config: &mut self.config,
            redisplay: &mut self.redisplay_callback,
            diagnostics: &mut self.inputrc_diagnostics,
            diagnostics_pending: &mut self.inputrc_report_pending,
        }
    }

    /// Apply the current `history-size` to history that already exists.
    ///
    /// `History` keeps its own cursor and pending edit behavior. The editor's
    /// references to entries follow the survivors of a front trim instead.
    pub(crate) fn enforce_history_size_limit(&mut self, state: Option<&mut EditorState>) {
        let before = self.history.len();
        self.history
            .enforce_max_len_preserving_position(self.variables.history_size_limit());
        let removed = before.saturating_sub(self.history.len());
        if removed == 0 {
            return;
        }
        self.search_memory.match_index =
            shifted_history_index(self.search_memory.match_index, removed);
        if let Some(state) = state {
            state.shift_history_indices(removed);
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

    /// Persist the displayed line into its history entry, recording its
    /// original state for revert-all or a history-search edit that is later
    /// displaced by accepting another line.
    fn commit_history_edit(
        &mut self,
        state: &mut EditorState,
        index: usize,
        track_search_edit: bool,
    ) {
        state.commit_pending_undo();
        let Some(entry) = self.history.get(index) else {
            return;
        };
        let line_changed = entry.line_bytes != state.buffer.as_bytes();
        let undo_changed = !state.undo_matches_history(&entry.undo_list);
        // Browsing alone must not grow or scan the list of edits to revert.
        if !line_changed && !undo_changed {
            return;
        }
        let revert_all = self.flag(BoolVariable::RevertAllAtNewline);
        let restore_if_displaced = track_search_edit;
        if revert_all || track_search_edit {
            if let Some(edit) = state
                .committed_history_edits
                .iter_mut()
                .find(|edit| edit.index == index)
            {
                edit.restore_if_displaced |= restore_if_displaced;
            } else {
                state.committed_history_edits.push(CommittedHistoryEdit {
                    index,
                    line_bytes: entry.line_bytes.clone(),
                    undo_list: entry.undo_list.clone(),
                    modified: entry.modified,
                    restore_if_displaced,
                });
            }
        }
        if line_changed {
            self.history
                .set_line_bytes(index, state.buffer.as_bytes().to_vec());
        }
        if line_changed || undo_changed {
            self.history
                .set_undo_list(index, state.undo_snapshot_lines());
        }
    }

    /// Restore search-origin history edits when a read ends without accepting a line.
    pub(crate) fn restore_search_history_edits(&mut self, state: &mut EditorState) {
        for edit in state.committed_history_edits.drain(..) {
            if edit.restore_if_displaced {
                self.history.restore_line_and_undo(
                    edit.index,
                    edit.line_bytes,
                    edit.undo_list,
                    edit.modified,
                );
            }
        }
    }

    /// A direct recall bypasses navigation, so save the live draft before
    /// switching entries. Search may already have moved the backend cursor;
    /// the displayed entry determines whether we are leaving the draft.
    pub(crate) fn recall_history_entry(
        &mut self,
        state: &mut EditorState,
        index: usize,
        line: Vec<u8>,
    ) {
        if state.history_entry_index.is_none() {
            self.leave_history_draft(index, state.buffer.as_bytes().to_vec());
        } else {
            self.history.set_pos(index);
        }
        self.replace_from_history(state, line);
    }

    /// Jump from the draft to a stored entry without stepping through history.
    /// The caller saves the corresponding undo state from the live edit or
    /// the search origin, depending on whether a preview is active.
    pub(crate) fn leave_history_draft(&mut self, index: usize, draft: Vec<u8>) {
        let mut cursor = self.history.cursor_state();
        cursor.position = index;
        cursor.pending_edit_restore = false;
        cursor.current_edit = draft;
        self.history.restore_cursor_state(cursor);
    }

    /// Replace the buffer with a history line, preserving the edit left behind.
    ///
    /// The current history cursor normally identifies the entry represented by
    /// `line`. Search overlays may display another entry without moving that
    /// cursor, so callers with an overlay use `replace_from_history_at`.
    pub(crate) fn replace_from_history(&mut self, state: &mut EditorState, line: Vec<u8>) {
        self.replace_from_history_with_policy(state, line, false);
    }

    /// A history-navigation search keeps the recalled edit available while
    /// navigating, but restores it if a different line is accepted.
    pub(crate) fn replace_from_history_search(&mut self, state: &mut EditorState, line: Vec<u8>) {
        self.replace_from_history_with_policy(state, line, true);
    }

    fn replace_from_history_with_policy(
        &mut self,
        state: &mut EditorState,
        line: Vec<u8>,
        track_search_edit: bool,
    ) {
        let target = self.history.current_index();
        if state.history_entry_index.is_none() && target.is_some() {
            state.commit_pending_undo();
            state.draft_undo = Some(Box::new(std::mem::take(&mut state.undo)));
        }
        self.replace_from_history_at_with_policy(state, target, line, track_search_edit);
        if target.is_none()
            && let Some(undo) = state.draft_undo.take()
        {
            state.undo = *undo;
        }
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
        line: impl Into<Vec<u8>>,
    ) {
        self.replace_from_history_at_with_policy(state, target, line, false);
    }

    fn replace_from_history_at_with_policy(
        &mut self,
        state: &mut EditorState,
        target: Option<usize>,
        line: impl Into<Vec<u8>>,
        track_search_edit: bool,
    ) {
        let target = target.filter(|index| self.history.get(*index).is_some());
        if let Some(index) = state.history_entry_index {
            if Some(index) == target {
                // No departure: the live line and its undo belong together.
                // Writing just the undo would attach it to older stored bytes.
                state.commit_pending_undo();
                return;
            }
            self.commit_history_edit(state, index, track_search_edit);
        }

        let point = state.buffer.point();
        let line = line.into();
        state.original_line = line.clone();
        state.buffer = LineBuffer::from_bytes(line);
        state.history_entry_index = target;
        state.history_modified = false;
        state.clear_undo();
        if let Some(index) = target
            && let Some(entry) = self.history.get(index)
        {
            state.restore_undo_snapshot_lines(&entry.undo_list);
        }
        if self.flag(BoolVariable::HistoryPreservePoint) {
            state.buffer.set_point(point);
        }
        // Vi command-mode recall starts at the first byte so an immediate
        // motion or edit applies to the recalled line. This placement wins
        // over a preserved point from the line that was left behind.
        if self.keymap.current_builtin() == KeyMapName::ViCommand {
            state.buffer.set_point(0);
        }
    }

    /// GNU's `_rl_isearch_init` discards the undo list of a recalled entry
    /// where the search starts; aborting or accepting it keeps that loss. The
    /// saved draft keeps its own undo list.
    pub(crate) fn discard_recalled_entry_undo(&mut self, state: &mut EditorState) {
        let Some(index) = state.history_entry_index else {
            return;
        };
        state.commit_pending_undo();
        self.history.set_undo_list(index, Vec::new());
        state.clear_undo();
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
        self.commit_history_edit(state, index, false);
        true
    }

    pub(crate) fn multibyte_isearch(&self) -> bool {
        self.variables.utf8_locale() && !self.variables.is_on("byte-oriented")
    }

    pub(crate) fn is_isearch_terminator(&self, bytes: &[u8]) -> bool {
        // Bytewise search recognizes the terminating NUL of even the
        // default terminator string. Multibyte search ignores it instead.
        if bytes == [0] {
            return !self.multibyte_isearch();
        }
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
    /// Finish with the live buffer after final redisplay.
    Accepted,
    /// Eof.
    Eof,
    /// Macro nesting limit reached; unwinds active macro suffixes.
    MacroOverflow,
    /// Abort inside a macro; unwinds active macro suffixes.
    MacroAborted,
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::MemoryTerminal;
