use crate::bind::BindApi;
use crate::completion::{
    CompletionCandidate, CompletionContext, CompletionDisplayContext, CompletionPickerContext,
    CompletionQuoteState, CompletionRequest, CompletionResponse, CompletionType,
    CompletionWordScope, MenuCompletionEntryResult,
};
use crate::config::{Config, EditingMode, InputrcPath};
use crate::inputrc::{InputrcDiagnostic, InputrcParser};
use crate::keymap::{KeyMap, KeyMapError, KeyMapName};
use crate::prompt::{Prompt, SavedPrompt};
use crate::redisplay::{RedisplayCallback, RedisplayContext, RedisplayFrame, RedisplayIo};
use crate::state::{UndoRecord, shifted_history_index};
use crate::terminal::TerminalSize;
use crate::variables::Variables;
use history::HistoryBackend;
use history::expansion::{
    HistoryChars, HistoryExpansion, HistoryExpansionPolicy, HistoryExpansionState,
    expand_history_with_status_with_state,
};
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Mutex;
use std::{fmt, io, time::Duration};

/// One application-selected SGR style applied to a raw byte range in the edit line.
///
/// Ranges are half-open byte offsets. The renderer expands an endpoint that
/// falls inside a valid UTF-8 scalar to the scalar's boundary, so it never
/// splits encoded text. Raw invalid bytes remain individually addressable.
/// `sgr` must be a single ANSI SGR sequence such as `"\x1b[31m"`; the editor
/// emits `"\x1b[0m"` at the end of the span. Spans must be sorted and
/// non-overlapping. An invalid span set is ignored for that redraw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightSpan {
    /// Inclusive start byte offset.
    pub start: usize,
    /// Exclusive end byte offset.
    pub end: usize,
    /// ANSI SGR sequence used to style the span.
    pub sgr: String,
}

impl HighlightSpan {
    /// Create one half-open byte range with an ANSI SGR style sequence.
    pub fn new(start: usize, end: usize, sgr: impl Into<String>) -> Self {
        Self {
            start,
            end,
            sgr: sgr.into(),
        }
    }
}

/// A display-only suffix for a line, styled with a single ANSI SGR sequence.
///
/// The suffix uses the usual edit-line rendering rules, including for invalid
/// UTF-8. It is not part of the input unless an application command calls
/// [`crate::CommandEditor::accept_line_hint`]. An empty suffix or invalid SGR
/// style is ignored. Sushline emits the style and resets it after the suffix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineHint {
    /// Raw bytes to display after the edit line.
    pub suffix: Vec<u8>,
    /// A single ANSI SGR sequence, such as `"\x1b[2m"`.
    pub sgr: String,
}

impl LineHint {
    /// Create a hint from raw suffix bytes and an ANSI SGR style.
    pub fn new(suffix: impl Into<Vec<u8>>, sgr: impl Into<String>) -> Self {
        Self {
            suffix: suffix.into(),
            sgr: sgr.into(),
        }
    }
}

pub(crate) fn is_valid_sgr(sgr: &str) -> bool {
    let bytes = sgr.as_bytes();
    bytes.len() >= 3
        && bytes.starts_with(b"\x1b[")
        && bytes.last() == Some(&b'm')
        && bytes[2..bytes.len() - 1]
            .iter()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b';' | b':'))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
/// A partial update to the editing buffer. Hooks and sessions ignore edits
/// with all fields absent, even inside a group. Explicit values count as
/// edits even when they match the current state.
pub struct Edit {
    /// Replacement line bytes.
    pub line: Option<Vec<u8>>,
    /// Byte offset of the cursor.
    pub point: Option<usize>,
    /// Byte offset of the mark, or `Some(None)` to clear it.
    pub mark: Option<Option<usize>>,
}

impl Edit {
    pub(crate) fn is_explicit(&self) -> bool {
        self.line.is_some() || self.point.is_some() || self.mark.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Read-only snapshot of the editing state at an application command callback.
pub struct CommandContext<'a> {
    /// Command.
    pub command: &'a str,
    /// Line.
    pub line: &'a [u8],
    /// Point.
    pub point: usize,
    /// Mark.
    pub mark: Option<usize>,
    /// Committed undo records, oldest first and next to undo last.
    /// Pending coalesced edits may be absent.
    pub undo_list: &'a [UndoRecord],
    /// Numeric argument from the invoking key sequence, if any. `None`
    /// means no explicit argument was given. An explicit prefix typed
    /// before `execute-named-command` is preserved through the name prompt,
    /// so `M-x <name>` reports `None` while `M-1 M-x <name>` reports
    /// `Some(1)`. Commands run via
    /// [`CommandEditor::invoke_application_command`] and extra-key
    /// callbacks receive `None`.
    pub argument: Option<i32>,
    /// Raw key bytes associated with this invocation. A key-bound command
    /// receives its binding sequence; an application command submitted by the
    /// default `M-x` binding receives `b"x"`, matching GNU Readline 8.3-p6's
    /// measured key value 120, rather than the full `ESC x` sequence. Commands
    /// run via [`CommandEditor::invoke_application_command`] and extra-key
    /// callbacks receive an empty slice.
    pub key: &'a [u8],
    /// Effective Emacs or vi editing mode. The keymap separately identifies
    /// the active binding map, including vi insert or command mode.
    pub editing_mode: EditingMode,
    /// Active keymap, including a registered custom keymap.
    pub keymap: KeyMapName,
}

/// Queues editor operations for one [`Hooks::on_command`] or
/// [`Hooks::on_command_key`] call.
///
/// The editor applies operations in order after the hook returns, up to and
/// including the first acceptance. An invoked application command runs at its
/// position in that order, and its operations finish before the caller's next
/// operation. The hook receives neither the full editor nor terminal access;
/// its [`CommandContext`] describes the line at callback entry.
///
/// The coincident hook operations live once on [`HookAccess`] and this editor
/// implements that trait: queued edits, undo, bell, named-command invocation,
/// and the synchronous configuration accessors. They act on the editor
/// runtime configuration while the hook runs; the normal post-command
/// redisplay observes them. Timeout changes only affect later reads; the
/// active read keeps its sampled deadline. Queued edit and output operations
/// keep their existing order.
pub struct CommandEditor<'a> {
    pub(crate) operations: Vec<CommandOperation>,
    pub(crate) invocation_key: &'a [u8],
    pub(crate) event_interval: Option<Option<Duration>>,
    pub(crate) runtime: ActiveReadConfiguration<'a>,
    pub(crate) saved_prompt: SavedPrompt,
    pub(crate) screen_size: TerminalSize,
}

/// Safe configuration access for an active read, without exposing its editor
/// or terminal.
///
/// Obtain this value from [`CommandEditor`] inside a blocking-read hook or use
/// [`ReadLineSession::with_configuration`](crate::ReadLineSession::with_configuration)
/// for a host-driven session. Persistent timeout changes apply only to later
/// reads. Other configuration changes apply to the current read; the owner
/// reports inputrc diagnostics and preserves active history state afterward.
pub struct ActiveReadConfiguration<'a> {
    pub(crate) read_deadline: Option<std::time::Instant>,
    pub(crate) persistent_timeout: &'a mut Option<Duration>,
    pub(crate) keymap: &'a mut KeyMap,
    pub(crate) variables: &'a mut Variables,
    pub(crate) history: &'a mut dyn HistoryBackend,
    pub(crate) persistent_match_index: &'a mut Option<usize>,
    pub(crate) config: &'a mut Config,
    pub(crate) redisplay: &'a mut Option<Mutex<Box<RedisplayCallback>>>,
    pub(crate) diagnostics: &'a mut Vec<InputrcDiagnostic>,
    pub(crate) diagnostics_pending: &'a mut bool,
}

#[derive(Debug, Clone)]
pub(crate) enum CommandOperation {
    QueueInput(Vec<u8>),
    Message(String),
    SetMessage(String),
    ClearMessage,
    ListCompletions(Vec<u8>),
    AcceptLine,
    AcceptLineHint,
    RequestKey,
    Display(DisplayOperation),
    Shared(HookOperation),
    SetPrompt(Prompt),
    SetExactByteCountLimit(NonZeroUsize),
    SetExactCharCountLimit(NonZeroUsize),
    SetScreenSize(TerminalSize),
    InvokeApplicationCommand(String),
}

impl CommandEditor<'_> {
    /// Queue possible completions for the line at this point in the operation sequence.
    ///
    /// The editor runs the normal completion hooks and formats candidates through its
    /// configured display path. A configured pager suspends later operations until dismissed.
    /// Listing does not ask for confirmation before displaying a large candidate set.
    pub fn list_completions(&mut self) {
        self.operations.push(CommandOperation::ListCompletions(
            self.invocation_key.to_vec(),
        ));
    }

    /// Accept the current line as with Enter, ignoring any later operations.
    pub fn accept_line(&mut self) {
        self.operations.push(CommandOperation::AcceptLine);
    }

    /// Append the last rendered [`LineHint`] as one undoable edit and move
    /// point to its end, without accepting the line itself.
    ///
    /// This operation does nothing unless the current line bytes and byte
    /// point still match the hint's source when the operation runs. It does
    /// not call the hinter. No key invokes this operation by default.
    pub fn accept_line_hint(&mut self) {
        self.operations.push(CommandOperation::AcceptLineHint);
    }

    /// Request one raw input byte (or EOF) at this point in the operation sequence.
    /// The editor suspends later operations until [`Hooks::on_command_key`]
    /// runs and its operations finish. The hook does not read the terminal.
    /// Hooks are responsible for terminating chains of requests.
    pub fn request_key(&mut self) {
        self.operations.push(CommandOperation::RequestKey);
    }

    /// Invoke another application command by name at this point in the operation
    /// sequence. Its hook sees the then-current line, point, mark, and keymap; its
    /// context has no numeric argument and an empty invocation key. The invoked
    /// hook's operations run before later operations queued by this hook.
    ///
    /// Hooks are responsible for terminating chains of invocations, just as they
    /// are responsible for terminating their own callbacks.
    pub fn invoke_application_command(&mut self, name: &str) {
        self.operations
            .push(CommandOperation::InvokeApplicationCommand(name.to_owned()));
    }
}

impl ActiveReadConfiguration<'_> {
    pub(crate) fn timeout_remaining(&self) -> Option<Duration> {
        self.read_deadline
            .map(|deadline| deadline.saturating_duration_since(std::time::Instant::now()))
    }

    /// Borrow the active keymap and variables through the Readline binding API.
    pub fn bind_api(&mut self) -> BindApi<'_> {
        BindApi::with_history(
            &mut *self.keymap,
            &mut *self.variables,
            &*self.config,
            &mut *self.history,
            &mut *self.persistent_match_index,
        )
    }

    /// Borrow the bindings for `map` without selecting it.
    pub fn bind_api_for_keymap(&mut self, map: &KeyMapName) -> Result<BindApi<'_>, KeyMapError> {
        self.keymap.validate(map)?;
        Ok(self.bind_api().with_target(map.clone()))
    }

    /// Read-only runtime variables for the active read.
    pub fn variables(&self) -> &Variables {
        self.variables
    }

    /// Mutable runtime variables for the active read.
    pub fn variables_mut(&mut self) -> &mut Variables {
        self.variables
    }

    /// Read-only access to the resident history backend as it stands when
    /// this hook runs. Queued history operations apply after the hook
    /// returns, so they are not visible here.
    pub fn history(&self) -> &dyn HistoryBackend {
        self.history
    }

    /// The application identity used by subsequent inputrc conditions.
    pub fn application_name(&self) -> &str {
        &self.config.application_name
    }

    /// Replace the application identity used by subsequent inputrc loads.
    pub fn set_application_name(&mut self, name: impl Into<String>) {
        self.config.application_name = name.into();
    }

    /// Load inputrc text into the active read's keymap and variables.
    pub fn load_inputrc_str(&mut self, source: &str) -> Result<(), crate::editor::ReadlineError> {
        let diagnostics = InputrcParser::new()
            .parse_str(source, self.config, self.keymap, self.variables)
            .map_err(|e| {
                crate::editor::ReadlineError::Inputrc(format!("line {}: {}", e.line, e.message))
            })?;
        *self.diagnostics = diagnostics;
        *self.diagnostics_pending = !self.diagnostics.is_empty();
        self.enforce_history_limit();
        Ok(())
    }

    /// Load an inputrc file into the active read's keymap and variables.
    pub fn load_inputrc_file(&mut self, path: &Path) -> Result<(), crate::editor::ReadlineError> {
        let diagnostics = InputrcParser::new()
            .parse_file(path, self.config, self.keymap, self.variables)
            .map_err(|e| {
                crate::editor::ReadlineError::Inputrc(format!("line {}: {}", e.line, e.message))
            })?;
        *self.diagnostics = diagnostics;
        *self.diagnostics_pending = !self.diagnostics.is_empty();
        self.config.inputrc_path = InputrcPath::Path(path.to_path_buf());
        self.enforce_history_limit();
        Ok(())
    }

    /// Select the active keymap for dispatch.
    ///
    /// This is the `rl_set_keymap` outcome: it changes dispatch, unlike
    /// [`Self::bind_api_for_keymap`], which only borrows another map for
    /// binding without selecting it. In configured Emacs mode the selection
    /// remains current for later reads, as in GNU Readline; vi mode starts
    /// each read in the insertion map.
    pub fn select_keymap(&mut self, map: &KeyMapName) -> Result<(), KeyMapError> {
        self.keymap.validate(map)?;
        self.keymap.set_current(map.clone());
        Ok(())
    }

    /// Install a per-editor redisplay replacement for the current read.
    pub fn set_redisplay_callback(
        &mut self,
        callback: impl FnMut(RedisplayContext<'_>, RedisplayIo<'_>) -> io::Result<RedisplayFrame>
        + Send
        + 'static,
    ) {
        *self.redisplay = Some(Mutex::new(Box::new(callback)));
    }

    /// Clear the per-editor redisplay replacement for the current read.
    pub fn clear_redisplay_callback(&mut self) {
        *self.redisplay = None;
    }

    /// Persistent relative read timeout used by later reads, if any.
    pub fn read_timeout(&self) -> Option<Duration> {
        *self.persistent_timeout
    }

    /// Set the persistent relative read timeout for subsequent reads.
    ///
    /// When called through [`crate::CommandEditor`], [`crate::HookEditor`]
    /// (hence [`crate::StartupEditor`] and [`crate::EventEditor`]), or
    /// [`crate::ReadLineSession::with_configuration`], the active read keeps
    /// its sampled deadline; only later reads inherit the new budget. This
    /// matches the measured GNU Readline 8.3-p6 `rl_set_timeout` behavior.
    pub fn set_read_timeout(&mut self, timeout: Duration) {
        *self.persistent_timeout = Some(timeout);
    }

    /// Clear the persistent relative read timeout.
    ///
    /// Later reads are unlimited unless an explicit per-read timeout is
    /// supplied. The active read keeps its deadline, matching the measured
    /// GNU `rl_clear_timeout` behavior.
    pub fn clear_read_timeout(&mut self) {
        *self.persistent_timeout = None;
    }

    fn enforce_history_limit(&mut self) {
        let before = self.history.len();
        self.history
            .enforce_max_len_preserving_position(self.variables.history_size_limit());
        let removed = before.saturating_sub(self.history.len());
        if removed != 0 {
            *self.persistent_match_index =
                shifted_history_index(*self.persistent_match_index, removed);
        }
    }
}

/// One reusable capability shape for the hook operations that coincide across moments.
///
/// [`CommandEditor`] and [`HookEditor`] implement this trait, so a single helper
/// function bounded by it compiles and runs unchanged in startup
/// ([`Hooks::pre_prompt`]), pre-input ([`Hooks::pre_input`]), idle/event
/// ([`Hooks::event_hook`]), completion-adjacent, and command
/// ([`Hooks::on_command`]/[`Hooks::on_command_key`]) hooks. [`StartupEditor`]
/// and [`EventEditor`] forward to the shared [`HookEditor`] state, so they
/// satisfy the same bound:
///
/// ```rust,ignore
/// use sushline::readline::{HookAccess, Hooks};
///
/// fn shared<'a, E: HookAccess<'a>>(editor: &mut E, tag: &[u8]) {
///     editor
///         .variables_mut()
///         .insert("bell-style".to_owned(), "none".to_owned());
///     editor.undo();
///     editor.set_application_name("shared-shape");
///     editor.insert_text(tag);
///     editor.set_prompt(sushline::readline::Prompt::new("shared> "));
/// }
/// ```
///
/// The coincident operations exist once here as defaults:
/// queued draft edits and undo registration (replayed in [`HookOperation`]
/// order), the bell, named-command invocation, the synchronous
/// [`ActiveReadConfiguration`] accessors, and the prompt, message/feedback,
/// display, geometry, input, cutoff, and idle-interval operations that both
/// [`CommandEditor`] and [`HookEditor`] expose with the same signatures and
/// semantics: [`HookAccess::set_prompt`], [`HookAccess::save_prompt`],
/// [`HookAccess::restore_prompt`], [`HookAccess::set_message`],
/// [`HookAccess::clear_message`], [`HookAccess::message`],
/// [`HookAccess::clear_visible_line`], [`HookAccess::on_new_line`],
/// [`HookAccess::force_display_update`], [`HookAccess::crlf`],
/// [`HookAccess::screen_size`], [`HookAccess::set_screen_size`],
/// [`HookAccess::queue_input`], [`HookAccess::set_exact_byte_count_limit`],
/// [`HookAccess::set_exact_char_count_limit`],
/// [`HookAccess::event_hook_interval`], and
/// [`HookAccess::set_event_hook_interval`].
/// Each editor replays them through its existing staged queues and
/// configuration state, so the genuine moment distinctions stay exactly where
/// they are: the per-type sealed staging preserves each stage's replay
/// timing and backing (command dispatch redraws through the active
/// host-session path while startup stages defer the first render, record
/// screen sizes before first display, hold messages with completion/search
/// precedence, and route queued input through the staged input queue).
/// Callers use one bound and never duplicate helpers per moment.
/// Moment-only operations stay on their editors: `snapshot` on [`HookEditor`]
/// (visible on [`StartupEditor`]/[`EventEditor`] via dereference),
/// accept/request-key/application-command invocation and keyed listing on
/// [`CommandEditor`], keyless listing on [`StartupEditor`] (likewise visible
/// on [`EventEditor`]), and acceptance on [`EventEditor`].
///
/// Configuration-only helpers can instead take `&mut ActiveReadConfiguration`
/// directly and run through [`HookAccess::configuration_mut`] in any hook, or
/// through
/// [`ReadLineSession::with_configuration`](crate::ReadLineSession::with_configuration)
/// in a host-driven session.
pub trait HookAccess<'a>: sealed::Sealed {
    /// Synchronous configuration for the active read, without exposing its
    /// editor or terminal.
    ///
    /// Reads observe the configuration as it stands when the hook runs;
    /// queued edits and output are not visible here.
    fn configuration(&self) -> &ActiveReadConfiguration<'a>;

    /// Mutable synchronous configuration for the active read.
    ///
    /// Mutations take effect before the next stage of the read, with the same
    /// history-size and inputrc-diagnostic reconciliation as [`Self::bind_api`].
    /// Persistent timeout changes affect only later reads.
    fn configuration_mut(&mut self) -> &mut ActiveReadConfiguration<'a>;

    /// Time left on the line deadline at this call, zero if expired or
    /// `None` if unlimited. Excludes key-sequence and idle timers.
    fn timeout_remaining(&self) -> Option<Duration> {
        self.configuration().timeout_remaining()
    }

    /// Insert bytes at the current point and advance it past them.
    /// In Emacs mode a single byte inserted or typed at the end of a pending
    /// insertion joins its undo step if the run holds fewer than 20 bytes.
    /// Does nothing for an empty slice.
    /// Returns the number of bytes queued for insertion (`0` for empty),
    /// mirroring `rl_insert_text`.
    fn insert_text(&mut self, text: &[u8]) -> usize {
        if !text.is_empty() {
            sealed::Sealed::push_insert(self, text.to_vec());
        }
        text.len()
    }

    /// Queue a line, point or mark change as one undo group. Edits apply
    /// when the hook returns, before redisplay. Queuing an explicit edit
    /// cancels active history searches and ends yank-pop and
    /// history argument cycling. Pending keys and completion prompts remain.
    fn apply_edit(&mut self, edit: Edit) {
        if edit.is_explicit() {
            sealed::Sealed::push_apply(self, edit);
        }
    }

    /// Queue edits in order with the same effects as [`Self::apply_edit`].
    /// One undo reverses the group's net line change. An unchanged line adds
    /// no undo record. Empty and all-default groups do nothing.
    fn apply_edit_group(&mut self, edits: impl IntoIterator<Item = Edit>) {
        let edits: Vec<Edit> = edits.into_iter().filter(Edit::is_explicit).collect();
        if !edits.is_empty() {
            sealed::Sealed::push_group(self, edits);
        }
    }

    /// Queue an inverse edit in order with edits and undo. `removed` must
    /// match the line at byte offset `start` when the operation runs.
    /// Invalid ranges, mismatches and two empty slices are ignored. Otherwise
    /// the next undo replaces `removed` with `restored`. Registration alone
    /// does not edit the draft, request redisplay or interrupt an idle search.
    fn register_undo_edit(&mut self, start: usize, removed: &[u8], restored: &[u8]) {
        sealed::Sealed::push_register(self, start, removed.to_vec(), restored.to_vec());
    }

    /// Queue one undo in order with single edits and groups. A successful undo
    /// has the same redisplay and idle-state effects as an edit. If nothing
    /// can be undone, only the configured bell rings.
    fn undo(&mut self) {
        sealed::Sealed::push_undo(self);
    }

    /// Queue a bell in order with edits, using the effective `bell-style` and
    /// `prefer-visible-bell` settings when the hook returns. Ringing does not
    /// change the draft, interrupt a search or request redisplay.
    fn ring_bell(&mut self) {
        sealed::Sealed::push_ring(self);
    }

    /// Invoke a built-in command by name with an explicit count at this
    /// point in the operation sequence.
    ///
    /// `count` is the command's numeric argument (`2` behaves like `M-2`);
    /// negative counts reverse motions that support reversal and zero
    /// follows each command's existing prefix handling. Resolution reuses
    /// named-command dispatch without consulting keymap bindings, so an
    /// unbound name still runs; application commands never dispatch here.
    /// The replay keeps the command's draft, display and undo effects in
    /// order and normalizes acceptance and macro control outcomes to
    /// continuation (`StartupEditor` has no accept operation; `EventEditor`
    /// accepts through [`EventEditor::accept_line`]). A resolved invocation
    /// counts as an explicit draft edit only when it actually changes the
    /// draft line bytes, point, or mark; a no-op replay (for example
    /// `forward-char` at end of line) reports unedited.
    ///
    /// Returns true when `name` resolved to a built-in command and the
    /// invocation was queued. Unknown names, including application-command
    /// names and `vi-set-register` while `sushline-vi-registers` is off,
    /// return false and queue nothing. At the `ReadDeadline` timeout moment
    /// invoked completion commands still dispatch and generate, but their
    /// synchronous display hooks and listings that fit without paging still
    /// run; confirmation and pager continuations do not start. Export and
    /// single-match insertion still apply.
    ///
    /// Hooks are responsible for terminating chains of invocations, just as
    /// they are for terminating their own callbacks.
    fn invoke_named_command(&mut self, name: &str, count: i32) -> bool {
        if !crate::command::is_hook_invokable_named_command(name, self.configuration().variables())
        {
            return false;
        }
        sealed::Sealed::push_invoke(self, name.to_owned(), count);
        true
    }

    /// Borrow the active keymap and variables through the Readline binding API.
    fn bind_api(&mut self) -> BindApi<'_>;

    /// Borrow the bindings for `map` without selecting it.
    ///
    /// This only chooses where later bindings land and never changes dispatch;
    /// use [`HookAccess::select_keymap`] for the `rl_set_keymap` dispatch outcome.
    fn bind_api_for_keymap(&mut self, map: &KeyMapName) -> Result<BindApi<'_>, KeyMapError>;

    /// Read-only runtime variables for the active read.
    fn variables(&self) -> &Variables;

    /// Mutable runtime variables for the active read.
    fn variables_mut(&mut self) -> &mut Variables;

    /// Read-only access to the resident history backend as it stands when
    /// this hook runs. Queued history operations apply after the hook
    /// returns, so they are not visible here.
    fn history(&self) -> &dyn HistoryBackend;

    /// The application identity used by subsequent inputrc conditions.
    fn application_name(&self) -> &str;

    /// Replace the application identity used by subsequent inputrc loads.
    fn set_application_name(&mut self, name: impl Into<String>) {
        self.configuration_mut().set_application_name(name);
    }

    /// Load inputrc text into the active read's keymap and variables.
    fn load_inputrc_str(&mut self, source: &str) -> Result<(), crate::editor::ReadlineError> {
        self.configuration_mut().load_inputrc_str(source)
    }

    /// Load an inputrc file into the active read's keymap and variables.
    fn load_inputrc_file(&mut self, path: &Path) -> Result<(), crate::editor::ReadlineError> {
        self.configuration_mut().load_inputrc_file(path)
    }

    /// Select the active keymap for dispatch.
    ///
    /// This is the `rl_set_keymap` outcome: it changes which map dispatches
    /// the next key. In configured Emacs mode the selection remains current
    /// for later reads, as in GNU Readline; vi mode starts each read in the
    /// insertion map. It differs from keymap-targeted binding APIs, which
    /// only choose where later bindings are written without changing
    /// dispatch.
    fn select_keymap(&mut self, map: &KeyMapName) -> Result<(), KeyMapError> {
        self.configuration_mut().select_keymap(map)
    }

    /// Install a per-editor redisplay replacement for the current read.
    fn set_redisplay_callback(
        &mut self,
        callback: impl FnMut(RedisplayContext<'_>, RedisplayIo<'_>) -> io::Result<RedisplayFrame>
        + Send
        + 'static,
    ) {
        self.configuration_mut().set_redisplay_callback(callback);
    }

    /// Clear the per-editor redisplay replacement for the current read.
    fn clear_redisplay_callback(&mut self) {
        self.configuration_mut().clear_redisplay_callback();
    }

    /// Persistent relative read timeout used by later reads, if any.
    ///
    /// This reports the editor's configured timeout, not the active read's
    /// remaining budget (see [`HookAccess::timeout_remaining`]).
    fn read_timeout(&self) -> Option<Duration> {
        self.configuration().read_timeout()
    }

    /// Set the persistent relative read timeout for subsequent reads.
    ///
    /// The active read keeps the deadline sampled when it started, matching
    /// the measured GNU Readline 8.3-p6 behavior where setting the timeout
    /// from a hook leaves the active read live and only later reads expire.
    fn set_read_timeout(&mut self, timeout: Duration) {
        self.configuration_mut().set_read_timeout(timeout);
    }

    /// Clear the persistent relative read timeout.
    ///
    /// Later reads are unlimited unless an explicit per-read timeout is
    /// supplied. The active read keeps its deadline, matching the measured
    /// GNU `rl_clear_timeout` behavior.
    fn clear_read_timeout(&mut self) {
        self.configuration_mut().clear_read_timeout();
    }

    /// Current idle interval for this read, or `None` when disabled.
    ///
    /// This is the `rl_event_hook` interval outcome: `None` disables ticks and
    /// zero polls without sleeping. Startup editors report the staged value
    /// (still `None` before the first interval is sampled); command editors
    /// report the value at command entry overlaid with sizes queued so far.
    fn event_hook_interval(&self) -> Option<Duration> {
        self.event_interval_value().flatten()
    }

    /// Replace this read's idle interval and return its previous value.
    ///
    /// `None` disables ticks and zero polls without sleeping. Startup calls
    /// override the initial [`Hooks::event_hook_interval`], even when
    /// explicitly disabling ticks; during an idle callback the new interval
    /// starts on return, while other changes take effect when the driver next
    /// schedules idle work. Command-dispatch changes are visible before queued
    /// operations run, including to nested commands and key continuations.
    /// This is the `rl_set_keyboard_input_timeout` outcome.
    fn set_event_hook_interval(&mut self, interval: Option<Duration>) -> Option<Duration> {
        self.set_event_interval_value(interval)
    }

    /// Queue raw input bytes at this point in the operation sequence.
    ///
    /// The editor processes them as ordinary input, after already-buffered
    /// bytes (including the rest of the current batch) and before requesting
    /// more terminal input. Bytes still queued when the line is accepted are
    /// available to the next read. A completion dialog can consume answers
    /// before startup finishes. An empty slice does nothing.
    /// This is the `rl_stuff_char` outcome.
    fn queue_input(&mut self, bytes: &[u8]) {
        if !bytes.is_empty() {
            sealed::Sealed::push_queue_input(self, bytes.to_vec());
        }
    }

    /// Display a temporary application message in place of the prompt.
    ///
    /// The edit buffer remains unchanged. The command replay sets the
    /// application message until [`HookAccess::clear_message`] is queued; the
    /// startup replay holds it as the staged message with completion/search
    /// precedence, where only the final change since the last forced redraw
    /// requests redisplay. This is the `rl_message` overlay outcome.
    fn set_message(&mut self, text: &str) {
        sealed::Sealed::push_set_message(self, text.to_owned());
    }

    /// Clear a temporary application message and redisplay the current prompt.
    ///
    /// Clearing an absent message does not request redisplay on the startup
    /// path. This is the `rl_clear_message` outcome.
    fn clear_message(&mut self) {
        sealed::Sealed::push_clear_message(self);
    }

    /// Write a message below the rendered line and let the editor redisplay the line.
    ///
    /// The editor appends a newline; use `\r\n` for internal line breaks and omit
    /// cursor-moving controls and the final newline. While a completion
    /// confirmation or paging owns the screen the message is not written.
    /// This is the `rl_show_char`-style feedback outcome.
    fn message(&mut self, text: &str) {
        sealed::Sealed::push_message(self, text.to_owned());
    }

    /// Clear the visible rows occupied by the prompt and edit line without changing the buffer.
    ///
    /// The editor may draw the line again during its normal post-command redisplay;
    /// the startup path requests the next redraw unless a completion dialog
    /// owns the screen. This is the `rl_clear_visible_line` outcome.
    fn clear_visible_line(&mut self) {
        sealed::Sealed::push_clear_visible(self);
    }

    /// Tell the editor that application output has moved the cursor to a new empty line.
    ///
    /// This updates display geometry without writing terminal output. Use it after output
    /// outside the hook has advanced the terminal; the editor owns subsequent redraws.
    /// This is the `rl_on_new_line` outcome.
    fn on_new_line(&mut self) {
        sealed::Sealed::push_on_new_line(self);
    }

    /// Redraw the current prompt and line through the editor's renderer.
    ///
    /// The command replay redraws immediately through the terminal backend and
    /// the normal post-command redisplay may draw again; the startup replay
    /// queues a redraw at this point in the operation sequence, and later
    /// changes plus the stage's normal render can draw again. Completion
    /// confirmation and paging retain the display. This is the
    /// `rl_forced_update_display` outcome.
    fn force_display_update(&mut self) {
        sealed::Sealed::push_force_display(self);
    }

    /// Write CRLF and start a fresh editor display frame.
    ///
    /// This is the `rl_crlf` outcome.
    fn crlf(&mut self) {
        sealed::Sealed::push_crlf(self);
    }

    /// Raw screen dimensions governing the active read, in backend cells.
    ///
    /// This is the size at hook entry overlaid with sizes queued through
    /// [`HookAccess::set_screen_size`] so far in this hook, so a resize reads back
    /// immediately. Rendering normalizes zero dimensions and the wrap policy
    /// internally. This is the `rl_get_screen_size` outcome.
    fn screen_size(&self) -> TerminalSize {
        self.screen_size_value()
    }

    /// Queue a screen-size change for the active read, applied in order with
    /// the other queued operations.
    ///
    /// Before the first display the replay only records the raw size so the
    /// stage's normal first display renders once at the new geometry; later
    /// stages (including command dispatch) clear the current frame, record the
    /// size, and redraw at the new geometry. Later rendering (including a
    /// queued [`HookAccess::force_display_update`] and continued typing) uses
    /// the new size for this read and later reads. This is the
    /// `rl_set_screen_size` outcome.
    fn set_screen_size(&mut self, size: TerminalSize) {
        sealed::Sealed::push_screen_size(self, size);
    }

    /// Replace the active prompt.
    ///
    /// The command replay swaps the read's application prompt and redraws
    /// through the editor-owned renderer without consuming input or changing
    /// line bytes, point, mark, undo, or acceptance. The startup replay
    /// replaces the prompt for the next render in `pre_prompt`; in `pre_input`
    /// the replacement appears with an edit or message change or on the next
    /// normal redraw, while input, idle, timeout, and signal replacements
    /// request redisplay immediately. This is the `rl_set_prompt` outcome.
    fn set_prompt(&mut self, prompt: Prompt) {
        sealed::Sealed::push_prompt(self, prompt);
    }

    /// Save the active application prompt seen at hook entry.
    ///
    /// The snapshot is taken when the hook starts, so a prompt queued with
    /// [`HookAccess::set_prompt`] earlier in the same hook does not affect it. The
    /// token is owned and can be stored across input. This is the
    /// `rl_save_prompt` outcome.
    fn save_prompt(&self) -> SavedPrompt {
        self.saved_prompt_value()
    }

    /// Queue restoration of a prompt saved with [`HookAccess::save_prompt`].
    ///
    /// The replay replaces only the read's application prompt with the same
    /// timing as [`HookAccess::set_prompt`], leaving an active message overlay
    /// visible until cleared and preserving line bytes, point, mark, undo, and
    /// acceptance. This is the `rl_restore_prompt` outcome.
    fn restore_prompt(&mut self, prompt: SavedPrompt) {
        self.set_prompt(prompt.into_prompt());
    }

    /// Set or replace the active per-read raw-byte cutoff with bytewise semantics.
    ///
    /// The editor applies this in operation order with the existing `Bytewise`
    /// behavior: default multibyte self-inserts dispatch one byte at a time so
    /// the count can stop inside a character, matching the
    /// `*_with_exact_byte_count` start-of-read APIs. The new limit is checked
    /// after the queued operations finish, including requested-key or paged
    /// completion continuations; a lowered limit already reached by
    /// the current line is observed before new host input is consumed.
    fn set_exact_byte_count_limit(&mut self, byte_count: NonZeroUsize) {
        sealed::Sealed::push_byte_limit(self, byte_count);
    }

    /// Set or replace the active per-read character cutoff with whole-character semantics.
    ///
    /// The editor applies this in operation order with the existing
    /// `Characterwise` behavior: default multibyte self-inserts dispatch as
    /// whole characters, matching the `*_with_char_count` start-of-read APIs.
    /// The counting unit is characters of the line buffer: each valid UTF-8
    /// scalar counts as one, each invalid byte counts as one, and an
    /// incomplete trailing sequence counts as one character. The new limit is
    /// checked after the queued operations finish, including requested-key or
    /// paged completion continuations; a lowered limit already reached by
    /// the current line is observed before new host input is consumed.
    fn set_exact_char_count_limit(&mut self, char_count: NonZeroUsize) {
        sealed::Sealed::push_char_limit(self, char_count);
    }
}

mod sealed {
    /// Staged queue behind [`super::HookAccess`].
    ///
    /// Routing the shared queued operations through this crate-private trait
    /// keeps the staged [`super::HookOperation`] queues out of the public trait
    /// while letting the coincident operations exist once as
    /// [`super::HookAccess`] defaults. Each editor wraps the queued operation
    /// in its own staged operation type, preserving its replay order and
    /// timing. Every payload uses a public type so the sharing adds no new
    /// public surface.
    pub trait Sealed {
        fn push_insert(&mut self, text: Vec<u8>);
        fn push_apply(&mut self, edit: super::Edit);
        fn push_group(&mut self, edits: Vec<super::Edit>);
        fn push_register(&mut self, start: usize, removed: Vec<u8>, restored: Vec<u8>);
        fn push_undo(&mut self);
        fn push_ring(&mut self);
        fn push_invoke(&mut self, name: String, count: i32);
        fn push_queue_input(&mut self, bytes: Vec<u8>);
        fn push_set_message(&mut self, text: String);
        fn push_clear_message(&mut self);
        fn push_message(&mut self, text: String);
        fn push_clear_visible(&mut self);
        fn push_on_new_line(&mut self);
        fn push_force_display(&mut self);
        fn push_crlf(&mut self);
        fn push_prompt(&mut self, prompt: crate::prompt::Prompt);
        fn push_screen_size(&mut self, size: crate::terminal::TerminalSize);
        fn push_byte_limit(&mut self, limit: std::num::NonZeroUsize);
        fn push_char_limit(&mut self, limit: std::num::NonZeroUsize);
        fn event_interval_value(&self) -> Option<Option<std::time::Duration>>;
        fn set_event_interval_value(
            &mut self,
            interval: Option<std::time::Duration>,
        ) -> Option<std::time::Duration>;
        fn screen_size_value(&self) -> crate::terminal::TerminalSize;
        fn saved_prompt_value(&self) -> crate::prompt::SavedPrompt;
    }
}

impl sealed::Sealed for CommandEditor<'_> {
    fn push_insert(&mut self, text: Vec<u8>) {
        self.operations
            .push(CommandOperation::Shared(HookOperation::InsertText(text)));
    }

    fn push_apply(&mut self, edit: Edit) {
        self.operations
            .push(CommandOperation::Shared(HookOperation::Apply(edit)));
    }

    fn push_group(&mut self, edits: Vec<Edit>) {
        self.operations
            .push(CommandOperation::Shared(HookOperation::Group(edits)));
    }

    fn push_register(&mut self, start: usize, removed: Vec<u8>, restored: Vec<u8>) {
        self.operations
            .push(CommandOperation::Shared(HookOperation::RegisterUndoEdit {
                start,
                removed,
                restored,
            }));
    }

    fn push_undo(&mut self) {
        self.operations
            .push(CommandOperation::Shared(HookOperation::Undo));
    }

    fn push_ring(&mut self) {
        self.operations
            .push(CommandOperation::Shared(HookOperation::RingBell));
    }

    fn push_invoke(&mut self, name: String, count: i32) {
        self.operations.push(CommandOperation::Shared(
            HookOperation::InvokeNamedCommand { name, count },
        ));
    }

    fn push_queue_input(&mut self, bytes: Vec<u8>) {
        self.operations.push(CommandOperation::QueueInput(bytes));
    }

    fn push_set_message(&mut self, text: String) {
        self.operations.push(CommandOperation::SetMessage(text));
    }

    fn push_clear_message(&mut self) {
        self.operations.push(CommandOperation::ClearMessage);
    }

    fn push_message(&mut self, text: String) {
        self.operations.push(CommandOperation::Message(text));
    }

    fn push_clear_visible(&mut self) {
        self.operations.push(CommandOperation::Display(
            DisplayOperation::ClearVisibleLine,
        ));
    }

    fn push_on_new_line(&mut self) {
        self.operations
            .push(CommandOperation::Display(DisplayOperation::OnNewLine));
    }

    fn push_force_display(&mut self) {
        self.operations.push(CommandOperation::Display(
            DisplayOperation::ForceDisplayUpdate,
        ));
    }

    fn push_crlf(&mut self) {
        self.operations
            .push(CommandOperation::Display(DisplayOperation::Crlf));
    }

    fn push_prompt(&mut self, prompt: Prompt) {
        self.operations.push(CommandOperation::SetPrompt(prompt));
    }

    fn push_screen_size(&mut self, size: TerminalSize) {
        self.screen_size = size;
        self.operations.push(CommandOperation::SetScreenSize(size));
    }

    fn push_byte_limit(&mut self, limit: NonZeroUsize) {
        self.operations
            .push(CommandOperation::SetExactByteCountLimit(limit));
    }

    fn push_char_limit(&mut self, limit: NonZeroUsize) {
        self.operations
            .push(CommandOperation::SetExactCharCountLimit(limit));
    }

    fn event_interval_value(&self) -> Option<Option<Duration>> {
        self.event_interval
    }

    fn set_event_interval_value(&mut self, interval: Option<Duration>) -> Option<Duration> {
        self.event_interval.replace(interval).flatten()
    }

    fn screen_size_value(&self) -> TerminalSize {
        self.screen_size
    }

    fn saved_prompt_value(&self) -> SavedPrompt {
        self.saved_prompt.clone()
    }
}

impl<'a> HookAccess<'a> for CommandEditor<'a> {
    fn configuration(&self) -> &ActiveReadConfiguration<'a> {
        &self.runtime
    }

    fn configuration_mut(&mut self) -> &mut ActiveReadConfiguration<'a> {
        &mut self.runtime
    }

    fn bind_api(&mut self) -> BindApi<'_> {
        self.runtime.bind_api()
    }

    fn bind_api_for_keymap(&mut self, map: &KeyMapName) -> Result<BindApi<'_>, KeyMapError> {
        self.runtime.bind_api_for_keymap(map)
    }

    fn variables(&self) -> &Variables {
        self.runtime.variables()
    }

    fn variables_mut(&mut self) -> &mut Variables {
        self.runtime.variables_mut()
    }

    fn history(&self) -> &dyn HistoryBackend {
        self.runtime.history()
    }

    fn application_name(&self) -> &str {
        self.runtime.application_name()
    }
}

impl sealed::Sealed for HookEditor<'_> {
    fn push_insert(&mut self, text: Vec<u8>) {
        self.operations
            .push(StartupOperation::Shared(HookOperation::InsertText(text)));
    }

    fn push_apply(&mut self, edit: Edit) {
        self.operations
            .push(StartupOperation::Shared(HookOperation::Apply(edit)));
    }

    fn push_group(&mut self, edits: Vec<Edit>) {
        self.operations
            .push(StartupOperation::Shared(HookOperation::Group(edits)));
    }

    fn push_register(&mut self, start: usize, removed: Vec<u8>, restored: Vec<u8>) {
        self.operations
            .push(StartupOperation::Shared(HookOperation::RegisterUndoEdit {
                start,
                removed,
                restored,
            }));
    }

    fn push_undo(&mut self) {
        self.operations
            .push(StartupOperation::Shared(HookOperation::Undo));
    }

    fn push_ring(&mut self) {
        self.operations
            .push(StartupOperation::Shared(HookOperation::RingBell));
    }

    fn push_invoke(&mut self, name: String, count: i32) {
        self.operations.push(StartupOperation::Shared(
            HookOperation::InvokeNamedCommand { name, count },
        ));
    }

    fn push_queue_input(&mut self, bytes: Vec<u8>) {
        self.input.push(bytes);
    }

    fn push_set_message(&mut self, text: String) {
        self.operations
            .push(StartupOperation::Message(Some(Prompt::new(text))));
    }

    fn push_clear_message(&mut self) {
        self.operations.push(StartupOperation::Message(None));
    }

    fn push_message(&mut self, text: String) {
        self.operations
            .push(StartupOperation::Display(DisplayOperation::Message(text)));
    }

    fn push_clear_visible(&mut self) {
        self.operations.push(StartupOperation::Display(
            DisplayOperation::ClearVisibleLine,
        ));
    }

    fn push_on_new_line(&mut self) {
        self.operations
            .push(StartupOperation::Display(DisplayOperation::OnNewLine));
    }

    fn push_force_display(&mut self) {
        self.operations.push(StartupOperation::Display(
            DisplayOperation::ForceDisplayUpdate,
        ));
    }

    fn push_crlf(&mut self) {
        self.operations
            .push(StartupOperation::Display(DisplayOperation::Crlf));
    }

    fn push_prompt(&mut self, prompt: Prompt) {
        self.operations.push(StartupOperation::Prompt(prompt));
    }

    fn push_screen_size(&mut self, size: TerminalSize) {
        self.screen_size = size;
        self.operations.push(StartupOperation::SetScreenSize(size));
    }

    fn push_byte_limit(&mut self, limit: NonZeroUsize) {
        self.operations
            .push(StartupOperation::SetExactByteCountLimit(limit));
    }

    fn push_char_limit(&mut self, limit: NonZeroUsize) {
        self.operations
            .push(StartupOperation::SetExactCharCountLimit(limit));
    }

    fn event_interval_value(&self) -> Option<Option<Duration>> {
        self.event_interval
    }

    fn set_event_interval_value(&mut self, interval: Option<Duration>) -> Option<Duration> {
        self.event_interval.replace(interval).flatten()
    }

    fn screen_size_value(&self) -> TerminalSize {
        self.screen_size
    }

    fn saved_prompt_value(&self) -> SavedPrompt {
        SavedPrompt::capture(&self.state.prompt)
    }
}

impl<'a> HookAccess<'a> for HookEditor<'a> {
    fn configuration(&self) -> &ActiveReadConfiguration<'a> {
        &self.runtime
    }

    fn configuration_mut(&mut self) -> &mut ActiveReadConfiguration<'a> {
        self.configuration_access()
    }

    fn bind_api(&mut self) -> BindApi<'_> {
        self.configuration_access().bind_api()
    }

    fn bind_api_for_keymap(&mut self, map: &KeyMapName) -> Result<BindApi<'_>, KeyMapError> {
        self.configuration_access().bind_api_for_keymap(map)
    }

    fn variables(&self) -> &Variables {
        self.runtime.variables()
    }

    fn variables_mut(&mut self) -> &mut Variables {
        self.configuration_access().variables_mut()
    }

    fn history(&self) -> &dyn HistoryBackend {
        self.runtime.history()
    }

    fn application_name(&self) -> &str {
        self.runtime.application_name()
    }
}

impl sealed::Sealed for StartupEditor<'_> {
    fn push_insert(&mut self, text: Vec<u8>) {
        self.shared.push_insert(text);
    }

    fn push_apply(&mut self, edit: Edit) {
        self.shared.push_apply(edit);
    }

    fn push_group(&mut self, edits: Vec<Edit>) {
        self.shared.push_group(edits);
    }

    fn push_register(&mut self, start: usize, removed: Vec<u8>, restored: Vec<u8>) {
        self.shared.push_register(start, removed, restored);
    }

    fn push_undo(&mut self) {
        self.shared.push_undo();
    }

    fn push_ring(&mut self) {
        self.shared.push_ring();
    }

    fn push_invoke(&mut self, name: String, count: i32) {
        self.shared.push_invoke(name, count);
    }

    fn push_queue_input(&mut self, bytes: Vec<u8>) {
        self.shared.push_queue_input(bytes);
    }

    fn push_set_message(&mut self, text: String) {
        self.shared.push_set_message(text);
    }

    fn push_clear_message(&mut self) {
        self.shared.push_clear_message();
    }

    fn push_message(&mut self, text: String) {
        self.shared.push_message(text);
    }

    fn push_clear_visible(&mut self) {
        self.shared.push_clear_visible();
    }

    fn push_on_new_line(&mut self) {
        self.shared.push_on_new_line();
    }

    fn push_force_display(&mut self) {
        self.shared.push_force_display();
    }

    fn push_crlf(&mut self) {
        self.shared.push_crlf();
    }

    fn push_prompt(&mut self, prompt: Prompt) {
        self.shared.push_prompt(prompt);
    }

    fn push_screen_size(&mut self, size: TerminalSize) {
        self.shared.push_screen_size(size);
    }

    fn push_byte_limit(&mut self, limit: NonZeroUsize) {
        self.shared.push_byte_limit(limit);
    }

    fn push_char_limit(&mut self, limit: NonZeroUsize) {
        self.shared.push_char_limit(limit);
    }

    fn event_interval_value(&self) -> Option<Option<Duration>> {
        self.shared.event_interval_value()
    }

    fn set_event_interval_value(&mut self, interval: Option<Duration>) -> Option<Duration> {
        self.shared.set_event_interval_value(interval)
    }

    fn screen_size_value(&self) -> TerminalSize {
        self.shared.screen_size_value()
    }

    fn saved_prompt_value(&self) -> SavedPrompt {
        self.shared.saved_prompt_value()
    }
}

impl<'a> HookAccess<'a> for StartupEditor<'a> {
    fn configuration(&self) -> &ActiveReadConfiguration<'a> {
        self.shared.configuration()
    }

    fn configuration_mut(&mut self) -> &mut ActiveReadConfiguration<'a> {
        self.shared.configuration_mut()
    }

    fn bind_api(&mut self) -> BindApi<'_> {
        self.shared.bind_api()
    }

    fn bind_api_for_keymap(&mut self, map: &KeyMapName) -> Result<BindApi<'_>, KeyMapError> {
        self.shared.bind_api_for_keymap(map)
    }

    fn variables(&self) -> &Variables {
        self.shared.variables()
    }

    fn variables_mut(&mut self) -> &mut Variables {
        self.shared.variables_mut()
    }

    fn history(&self) -> &dyn HistoryBackend {
        self.shared.history()
    }

    fn application_name(&self) -> &str {
        self.shared.application_name()
    }
}

impl sealed::Sealed for EventEditor<'_> {
    fn push_insert(&mut self, text: Vec<u8>) {
        self.startup.push_insert(text);
    }

    fn push_apply(&mut self, edit: Edit) {
        self.startup.push_apply(edit);
    }

    fn push_group(&mut self, edits: Vec<Edit>) {
        self.startup.push_group(edits);
    }

    fn push_register(&mut self, start: usize, removed: Vec<u8>, restored: Vec<u8>) {
        self.startup.push_register(start, removed, restored);
    }

    fn push_undo(&mut self) {
        self.startup.push_undo();
    }

    fn push_ring(&mut self) {
        self.startup.push_ring();
    }

    fn push_invoke(&mut self, name: String, count: i32) {
        self.startup.push_invoke(name, count);
    }

    fn push_queue_input(&mut self, bytes: Vec<u8>) {
        self.startup.push_queue_input(bytes);
    }

    fn push_set_message(&mut self, text: String) {
        self.startup.push_set_message(text);
    }

    fn push_clear_message(&mut self) {
        self.startup.push_clear_message();
    }

    fn push_message(&mut self, text: String) {
        self.startup.push_message(text);
    }

    fn push_clear_visible(&mut self) {
        self.startup.push_clear_visible();
    }

    fn push_on_new_line(&mut self) {
        self.startup.push_on_new_line();
    }

    fn push_force_display(&mut self) {
        self.startup.push_force_display();
    }

    fn push_crlf(&mut self) {
        self.startup.push_crlf();
    }

    fn push_prompt(&mut self, prompt: Prompt) {
        self.startup.push_prompt(prompt);
    }

    fn push_screen_size(&mut self, size: TerminalSize) {
        self.startup.push_screen_size(size);
    }

    fn push_byte_limit(&mut self, limit: NonZeroUsize) {
        self.startup.push_byte_limit(limit);
    }

    fn push_char_limit(&mut self, limit: NonZeroUsize) {
        self.startup.push_char_limit(limit);
    }

    fn event_interval_value(&self) -> Option<Option<Duration>> {
        self.startup.event_interval_value()
    }

    fn set_event_interval_value(&mut self, interval: Option<Duration>) -> Option<Duration> {
        self.startup.set_event_interval_value(interval)
    }

    fn screen_size_value(&self) -> TerminalSize {
        self.startup.screen_size_value()
    }

    fn saved_prompt_value(&self) -> SavedPrompt {
        self.startup.saved_prompt_value()
    }
}

impl<'a> HookAccess<'a> for EventEditor<'a> {
    fn configuration(&self) -> &ActiveReadConfiguration<'a> {
        self.startup.configuration()
    }

    fn configuration_mut(&mut self) -> &mut ActiveReadConfiguration<'a> {
        self.startup.configuration_mut()
    }

    fn bind_api(&mut self) -> BindApi<'_> {
        self.startup.bind_api()
    }

    fn bind_api_for_keymap(&mut self, map: &KeyMapName) -> Result<BindApi<'_>, KeyMapError> {
        self.startup.bind_api_for_keymap(map)
    }

    fn variables(&self) -> &Variables {
        self.startup.variables()
    }

    fn variables_mut(&mut self) -> &mut Variables {
        self.startup.variables_mut()
    }

    fn history(&self) -> &dyn HistoryBackend {
        self.startup.history()
    }

    fn application_name(&self) -> &str {
        self.startup.application_name()
    }
}

#[derive(Debug, Clone)]
pub(crate) enum DisplayOperation {
    ClearVisibleLine,
    OnNewLine,
    ForceDisplayUpdate,
    Crlf,
    Message(String),
}

#[derive(Debug, Clone)]
pub(crate) enum HookOperation {
    InsertText(Vec<u8>),
    Apply(Edit),
    Group(Vec<Edit>),
    InvokeNamedCommand {
        name: String,
        count: i32,
    },
    RegisterUndoEdit {
        start: usize,
        removed: Vec<u8>,
        restored: Vec<u8>,
    },
    Undo,
    RingBell,
}

impl HookOperation {
    /// Whether replay counts this operation as an explicit draft edit.
    ///
    /// Mirrors [`crate::command::Editor::apply_hook_operation`]: insert,
    /// explicit apply, group, undo and a named invocation count as explicit
    /// before replay, while undo-history registration and the bell do not.
    /// Live reads decide from the replay outcome, since a queued undo on an
    /// empty undo list — or a named invocation with no draft or point
    /// change — reports unedited; retained for detached/test probes.
    #[allow(dead_code)]
    pub(crate) fn is_explicit_edit(&self) -> bool {
        match self {
            Self::InsertText(_) | Self::Group(_) | Self::Undo | Self::InvokeNamedCommand { .. } => {
                true
            }
            Self::Apply(edit) => edit.is_explicit(),
            Self::RegisterUndoEdit { .. } | Self::RingBell => false,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum CompletionContinuation {
    Command(Vec<crate::command::CommandFrame>),
    Hook(HookFrame),
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum HookStage {
    PrePrompt { initial_render: bool },
    PreInput,
    Active,
    Completion,
}

#[derive(Debug, Clone)]
pub(crate) struct HookFrame {
    pub stage: HookStage,
    pub operations: std::vec::IntoIter<StartupOperation>,
    pub message: Option<Option<Prompt>>,
    pub render: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum StartupOperation {
    ListCompletions,
    Display(DisplayOperation),
    Shared(HookOperation),
    Prompt(Prompt),
    Message(Option<Prompt>),
    SetExactByteCountLimit(NonZeroUsize),
    SetExactCharCountLimit(NonZeroUsize),
    SetScreenSize(TerminalSize),
}

/// Non-suspending operations shared by input delivery, timeout, signal, startup, idle,
/// completion dequote, application word rewrite, provider, filter, picker and display hooks.
/// Configuration takes effect before the next stage of the read. No hook
/// exposes the terminal or the full editor. While completion confirmation or
/// paging owns the screen, explicit display controls have no effect.
/// The coincident operations are shared with [`CommandEditor`] through
/// [`HookAccess`].
pub struct HookEditor<'a> {
    pub(crate) event_interval: Option<Option<Duration>>,
    pub(crate) state: &'a crate::state::EditorState,
    pub(crate) editing_mode: EditingMode,
    pub(crate) original_map: Option<KeyMapName>,
    pub(crate) operations: Vec<StartupOperation>,
    pub(crate) input: Vec<Vec<u8>>,
    pub(crate) history_before: Option<(usize, Option<usize>)>,
    pub(crate) runtime: ActiveReadConfiguration<'a>,
    pub(crate) screen_size: TerminalSize,
}

impl<'a> HookEditor<'a> {
    /// Borrow the draft and dispatch state as they were on entry to this hook.
    /// Queued edits are not visible until the hook returns: [`Hooks::pre_input`]
    /// sees edits made by [`Hooks::pre_prompt`]. The line is raw bytes, not
    /// necessarily UTF-8. Point and mark are byte offsets.
    pub fn snapshot(&self) -> crate::ReadLineSnapshot<'_> {
        crate::ReadLineSnapshot::new(
            self.state,
            self.editing_mode,
            self.original_map
                .as_ref()
                .unwrap_or_else(|| self.runtime.keymap.current()),
        )
    }

    // Preserve custom names only when configuration could change the active map.
    fn runtime_mut(&mut self) -> &mut ActiveReadConfiguration<'a> {
        self.original_map
            .get_or_insert_with(|| self.runtime.keymap.current().clone());
        &mut self.runtime
    }

    /// Record resident history state, then borrow the runtime configuration.
    /// Mutating configuration through this helper has the same history-size
    /// and inputrc-diagnostic reconciliation as [`HookAccess::bind_api`].
    fn configuration_access(&mut self) -> &mut ActiveReadConfiguration<'a> {
        self.history_before.get_or_insert_with(|| {
            (
                self.runtime.history.len(),
                self.runtime.variables.history_size_limit(),
            )
        });
        self.runtime_mut()
    }

    /// Whether this hook invocation has queued an explicit draft edit.
    ///
    /// Live reads run one hook batch per step and decide from the replay
    /// outcome instead of this pre-replay predicate, since a queued no-op
    /// (such as an undo with an empty undo list) replays as unedited.
    /// Retained for detached/test editors without a replay. Queued edits
    /// are applied only when the hook returns.
    #[allow(dead_code)]
    pub(crate) fn has_queued_explicit_edit(&self) -> bool {
        self.operations.iter().any(|operation| {
            matches!(operation, StartupOperation::Shared(operation) if operation.is_explicit_edit())
        })
    }
}

/// Startup access: all [`HookEditor`] operations plus completion listing.
pub struct StartupEditor<'a> {
    pub(crate) shared: HookEditor<'a>,
}

impl<'a> std::ops::Deref for StartupEditor<'a> {
    type Target = HookEditor<'a>;

    fn deref(&self) -> &Self::Target {
        &self.shared
    }
}

impl std::ops::DerefMut for StartupEditor<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.shared
    }
}

impl StartupEditor<'_> {
    /// List possible completions at the point reached by earlier operations.
    /// Uses an empty invocation key and never picks or inserts a candidate.
    /// Confirmation and paging suspend later operations, not queued answers.
    /// Ignored while another completion dialog or command key request is pending.
    pub fn list_completions(&mut self) {
        self.operations.push(StartupOperation::ListCompletions);
    }
}

/// Idle callback access: all [`StartupEditor`] operations plus acceptance.
pub struct EventEditor<'a> {
    pub(crate) startup: StartupEditor<'a>,
    pub(crate) accept: bool,
}

impl<'a> std::ops::Deref for EventEditor<'a> {
    type Target = StartupEditor<'a>;

    fn deref(&self) -> &Self::Target {
        &self.startup
    }
}

impl std::ops::DerefMut for EventEditor<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.startup
    }
}

impl EventEditor<'_> {
    /// Accept after this tick’s edits and any pending completion listing,
    /// including its remaining operations and startup hooks, before trailing input.
    pub fn accept_line(&mut self) {
        self.accept = true;
    }
}

/// Inputs and per-session state for a history expansion hook.
pub struct HistoryExpansionContext<'a> {
    /// Line.
    pub line: &'a [u8],
    /// The resident history is read through the paired
    /// [`HookAccess::history`] accessor, which reflects queued history
    /// operations only after the hook returns and they are replayed.
    /// Histchars.
    pub histchars: HistoryChars,
    /// Policy.
    pub policy: &'a HistoryExpansionPolicy,
    /// Expansion state.
    ///
    /// Rust-owned per-session substitution plus search and matched-word memory
    /// (`&` and empty-old reuse, `!??` reuse, `%`, empty-old search fallback).
    /// The default `expand_history` implementation reads and updates it so
    /// successive editor expansions share GNU History-library memory. Custom
    /// implementations that delegate to the built-in expander should forward
    /// it via `expand_history_with_status_with_state`; implementations that
    /// ignore it stay single-call.
    pub expansion_state: &'a mut HistoryExpansionState,
}

impl fmt::Debug for HistoryExpansionContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryExpansionContext")
            .field("line", &self.line)
            .field("histchars", &self.histchars)
            .field("policy", &self.policy)
            .field("expansion_state", &self.expansion_state)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// LineExpansionContext.
pub struct LineExpansionContext<'a> {
    /// Line.
    pub line: &'a [u8],
    /// Point.
    pub point: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// SpellCorrectionContext.
pub struct SpellCorrectionContext<'a> {
    /// Line.
    pub line: &'a [u8],
    /// Point.
    pub point: usize,
    /// Word start.
    pub word_start: usize,
    /// Word end.
    pub word_end: usize,
    /// Word.
    pub word: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// QuoteContext.
pub struct QuoteContext<'a> {
    /// Value.
    pub value: &'a [u8],
    /// Line.
    pub line: &'a [u8],
    /// Point.
    pub point: usize,
    /// Start of the replacement range in the line, as a byte offset.
    pub word_start: usize,
    /// End of the replacement range in the line, as an exclusive byte offset.
    pub word_end: usize,
    /// The completion word, including any retained boundary byte.
    pub word: &'a [u8],
    /// Quote.
    pub quote: Option<char>,
    /// Completion type.
    pub completion_type: CompletionType,
    /// True when the completion has more than one match, like GNU Readline's
    /// `MULT_MATCH`; false for a single match, like `SINGLE_MATCH`.
    pub multiple_matches: bool,
    /// Quote filename.
    pub quote_filename: bool,
}

/// The editor deadline that expired during an active read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeoutEvent {
    /// A finite wait for more key-sequence bytes expired, before fallback dispatch.
    KeySequence,
    /// The overall line deadline expired, ending the read with
    /// [`crate::ReadlineResult::TimedOut`].
    ReadDeadline,
}

/// Application callbacks run synchronously by the editor.
pub trait Hooks {
    /// Checks for pending application signals while the active read is being
    /// prepared, before the editor waits for terminal input or handles the next
    /// event. A reported signal goes through [`Self::signal_event_hook`] and the
    /// normal signal handling path.
    /// Called while polling for signals during a read; queued edits are
    /// replayed before the returned signal is handled.
    fn check_signals(&mut self, _editor: &mut HookEditor<'_>) -> Option<i32> {
        None
    }

    /// Returns the idle callback interval for this read. Sampled once when
    /// startup finishes or pauses for completion input, even for nested reads.
    /// `None` (the default) adds no wakeups. Zero polls without sleeping.
    /// [`HookAccess::set_event_hook_interval`] overrides this initial value.
    fn event_hook_interval(&self) -> Option<Duration> {
        None
    }

    /// Runs when the idle interval is due, after ready input, signals, and
    /// expired editor deadlines have been handled. It can run without input.
    /// Blocking reads wake for it; hosts use [`crate::ReadLineSession::next_timeout`]
    /// and [`crate::ReadLineSession::poll`]. The first interval starts after
    /// initialization and the next starts on callback return; missed ticks
    /// are not replayed. No callback runs while suspended or after the read
    /// ends. This hook is for application work, not direct terminal output.
    /// Edits and prompt changes request redisplay before more input; a pending
    /// completion prompt stays in front. [`EventEditor::accept_line`] finishes
    /// the read after queued operations and pending listings finish.
    fn event_hook(&mut self, _editor: &mut EventEditor<'_>) {}

    /// Observes input already delivered to the editor. Runs once just before
    /// dispatching each nonempty [`crate::TerminalEvent::Bytes`] event,
    /// including host-fed and previously queued input, but not macro or
    /// replay bytes. This hook cannot consume or replace the input and must
    /// not perform direct terminal I/O. Unlike GNU's readiness query, this
    /// callback returns no availability decision. Configuration and queued
    /// edits take effect before dispatch. Input queued here follows buffered
    /// input and triggers another callback when delivered.
    fn input_available_hook(&mut self, _editor: &mut HookEditor<'_>) {}

    /// Runs before final display cleanup on a read deadline, or before
    /// Sushline's key-sequence fallback with the prefix still in the snapshot.
    /// Changes replay on return. They cannot suspend or accept the read:
    /// a read deadline still returns [`crate::ReadlineResult::TimedOut`].
    /// At `ReadDeadline` invoked completion commands still dispatch and
    /// generate; synchronous display hooks and built-in listings that fit
    /// without paging still run, but confirmation and pager continuations do
    /// not start. Export and single-match insertion still apply. At
    /// `KeySequence` they dispatch and list normally. Idle ticks, signal polling waits, and early terminal wakeups
    /// are not expirations.
    fn timeout_event_hook(&mut self, _kind: TimeoutEvent, _editor: &mut HookEditor<'_>) {}

    /// Observes a [`crate::TerminalEvent::Signal`] or a signal returned by
    /// [`Self::check_signals`] before handling, except that `SIGINT` follows the
    /// interrupt path without invoking this hook. For a caught `SIGWINCH`, the
    /// built-in Unix backend reports [`crate::TerminalEvent::SignalResize`] after
    /// chaining the saved OS action; the editor calls this hook once before
    /// applying the new dimensions. Queued operations replay synchronously
    /// before handling. Even a replay error cannot suppress cleanup or
    /// redelivery. An ordinary [`crate::TerminalEvent::Resize`] (including host-fed
    /// resizes and Windows console resizes) never invokes this hook.
    fn signal_event_hook(&mut self, _signal: i32, _editor: &mut HookEditor<'_>) {}

    /// Returns the embedding application's version string when the bound
    /// `display-shell-version` command runs during command dispatch.
    /// Called during command dispatch inside a read; explicit draft edits
    /// cancel the returned value's effect; feedback and configuration do not.
    fn version(&mut self, _editor: &mut HookEditor<'_>) -> Option<String> {
        None
    }

    /// Returns tty status text when the bound `tty-status` command runs during
    /// command dispatch.
    /// Called during command dispatch inside a read; explicit draft edits
    /// cancel the surrounding command; feedback and configuration do not.
    fn tty_status(&mut self, _editor: &mut HookEditor<'_>) -> Option<String> {
        None
    }

    /// Returns application-selected text when the bound `print-last-kbd-macro`
    /// command displays a completed keyboard macro during command dispatch.
    ///
    /// The editor writes the text below the current line and appends its normal
    /// newline. Returning `None` uses the inputrc-escaped macro representation.
    /// Called during command dispatch inside a read; explicit draft edits
    /// cancel the returned value's effect; feedback and configuration do not.
    fn display_keyboard_macro(
        &mut self,
        _macro_bytes: &[u8],
        _editor: &mut HookEditor<'_>,
    ) -> Option<String> {
        None
    }

    /// Runs a bound application command or an application command invoked by name.
    /// The default queues no operations.
    fn on_command(&mut self, _context: CommandContext<'_>, _editor: &mut CommandEditor<'_>) {}

    /// Resumes the command that requested input with [`CommandEditor::request_key`].
    /// `key` is one raw byte before keymap dispatch, or `None` for EOF. That EOF
    /// answers only the request, not the line read. The context uses the
    /// requesting command's name, the current editing state, no numeric
    /// argument, and an empty invocation key. The default queues no operations.
    fn on_command_key(
        &mut self,
        _context: CommandContext<'_>,
        _key: Option<u8>,
        _editor: &mut CommandEditor<'_>,
    ) {
    }

    /// Runs once after state initialization. The normal initial render includes
    /// all replacements and edits. Explicit forced redraws can precede it.
    /// In already-prompted mode the caller has already displayed that prompt.
    fn pre_prompt(&mut self, _editor: &mut StartupEditor<'_>) {}

    /// Runs after the prompt is shown, before ordinary key dispatch.
    /// Edits and message changes trigger redisplay; replacing only the
    /// application prompt does not.
    fn pre_input(&mut self, _editor: &mut StartupEditor<'_>) {}

    /// Performs application-owned whole-line expansion when `shell-expand-line`
    /// reaches its expansion stage during command dispatch.
    ///
    /// Returning `None` means the embedding program has no expansion result;
    /// sushline must not invent application semantics on its behalf.
    /// Called during command dispatch inside a read; explicit draft edits
    /// cancel the returned value's effect; feedback and configuration do not.
    fn expand_line(
        &mut self,
        _context: LineExpansionContext<'_>,
        _editor: &mut HookEditor<'_>,
    ) -> Option<Edit> {
        None
    }

    /// Expands aliases when `alias-expand-line` runs, or after successful
    /// history expansion for `history-and-alias-expand-line`, during command
    /// dispatch.
    /// Called during command dispatch inside a read; explicit draft edits
    /// cancel the returned value's effect; feedback and configuration do not.
    fn expand_aliases(&mut self, _line: &[u8], _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
        None
    }

    /// Supplies replacement text when `edit-and-execute-command` or its vi
    /// variant runs during command dispatch. The editor accepts the returned
    /// line; opening or running an external editor remains application-owned.
    /// Called during command dispatch inside a read; explicit draft edits
    /// cancel the returned value's effect; feedback and configuration do not.
    fn edit_and_execute(&mut self, _line: &[u8], _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
        None
    }

    /// Returns a corrected spelling when `spell-correct-word` runs during
    /// command dispatch, before the editor replaces the word at point.
    /// Called during command dispatch inside a read; explicit draft edits
    /// cancel the surrounding command; feedback and configuration do not.
    fn spell_correct(
        &mut self,
        _context: SpellCorrectionContext<'_>,
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        None
    }

    /// Expands history references when `history-expand-line`,
    /// `history-and-alias-expand-line`, or `magic-space` runs during command
    /// dispatch.
    /// Called during command dispatch inside a read; explicit draft edits
    /// cancel the returned value's effect; feedback and configuration do not.
    fn expand_history(
        &mut self,
        context: HistoryExpansionContext<'_>,
        editor: &mut HookEditor<'_>,
    ) -> Result<HistoryExpansion, String> {
        expand_history_with_status_with_state(
            context.line,
            editor.history(),
            context.histchars,
            context.policy,
            context.expansion_state,
            |_| false,
        )
        .map_err(|err| err.message())
    }

    /// Supplies semantic completion bytes for application syntax.
    ///
    /// Called for the complete Bash-dequoted application word with
    /// [`CompletionWordScope::Application`] on each newly generated regular
    /// completion, before [`Self::rewrite_completion_word`]. Built-in filename
    /// fallback reuses the application result only when the full pre-hook
    /// filename and application [`CompletionContext`]s compare equal, including
    /// their `word` bytes. Equal byte offsets (`word_start` and `word_end`)
    /// alone are insufficient. Otherwise, this hook is called with
    /// [`CompletionWordScope::Filename`] when built-in filesystem lookup is
    /// selected, independently of [`Self::rewrite_completion_word`]. For
    /// example, Windows-native filename dequoting can preserve the backslash
    /// in `dir\mat` that Bash dequoting removes from the application word
    /// (`dirmat`), so equal-offset contexts can receive `Application` then
    /// `Filename` calls. `None` keeps the corresponding Bash-dequoted or
    /// platform-native word unchanged.
    ///
    /// The application result feeds providers and candidate filtering, subject
    /// to the later application-only rewrite. The filename result feeds
    /// built-in file and directory lookup before any
    /// [`Self::rewrite_filename_lookup_word`] result. Neither changes the raw
    /// line, offsets, quote metadata, candidate spelling, or insertion policy.
    /// Saved menu cycles and dynamic-history completion do not call this hook.
    ///
    /// In either scope, queued operations replay on return. An explicit draft
    /// edit supersedes the result and stops this request, including any pending
    /// candidate export. Feedback and configuration alone allow it to proceed.
    fn dequote_completion_word(
        &mut self,
        _context: &CompletionContext,
        _scope: CompletionWordScope,
        _: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        None
    }

    /// Rewrites the word seen by application completion providers and the candidate filter.
    ///
    /// Called once for each newly generated regular completion request, after
    /// [`Self::dequote_completion_word`] and before [`Self::complete`] or
    /// [`Self::default_complete`]. Return `None` to keep the word as received.
    /// Operations replay before lookup. An explicit draft edit consumes the
    /// request instead of calling providers. Feedback and configuration alone
    /// preserve the rewrite.
    ///
    /// Only the byte-oriented `word` field changes; the raw line, range, and
    /// other context fields stay intact.
    /// Built-in matching, candidate spellings, quoting, and editing do not use
    /// this rewrite. For built-in filesystem lookup, see
    /// [`Self::rewrite_filename_lookup_word`].
    fn rewrite_completion_word(
        &mut self,
        _context: &CompletionContext,
        _: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        None
    }

    /// Performs programmable completion. Return `None` to try the default paths.
    /// Operations replay before the response is used. An explicit draft edit
    /// (including a point move) consumes the request, skipping fallback,
    /// filtering and candidate use. Feedback and configuration do not.
    fn complete(
        &mut self,
        _request: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        None
    }

    /// Supplies entries for menu completion when application completion and
    /// application-owned default completion decline. `text` is the current
    /// completion word after application dequoting and rewriting; `state`
    /// starts at zero and advances for each subsequent entry request. Return
    /// [`MenuCompletionEntryResult::Entry`] for a candidate,
    /// then [`MenuCompletionEntryResult::End`] when exhausted. Return
    /// [`MenuCompletionEntryResult::FilenameEntry`] for a candidate that
    /// requests measured GNU filename treatment for the whole generated
    /// response, mirroring `rl_filename_completion_desired` set inside
    /// `rl_menu_completion_entry_function`; any such entry at state zero or
    /// a later state marks the response as filenames (with `noquote`) for
    /// prune observation and directory-slash menu insertion without quoting
    /// the inserted bytes. `UseDefault` at
    /// state zero continues through ordinary completion; after entries have
    /// started it ends the generated list. Saved menu cycles do not call this
    /// hook again. Operations replay before each result is used; an explicit
    /// draft edit consumes the operation.
    fn menu_completion_entry(
        &mut self,
        _text: &[u8],
        _state: usize,
        _: &mut HookEditor<'_>,
    ) -> MenuCompletionEntryResult {
        MenuCompletionEntryResult::UseDefault
    }

    /// Performs application-owned default completion, including
    /// `bashdefault` fallback and command-position completion. As in
    /// [`Self::complete`], an explicit edit supersedes the return value
    /// and stops further fallback.
    fn default_complete(
        &mut self,
        _request: &CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        None
    }

    /// Filters the candidates for a completion request, including built-in matches.
    ///
    /// In the regular completion pipeline, called once for each unconsumed response
    /// (even if empty), with the same context as the application providers,
    /// including any [`Self::dequote_completion_word`] and
    /// [`Self::rewrite_completion_word`] results. This runs after
    /// fallbacks and completion-option rewriting but before sorting,
    /// deduplication, or use of the candidates. Cycling a saved menu does not
    /// call it again.
    ///
    /// `dynamic-complete-history` and `dabbrev-expand` call this hook for a
    /// nonempty word prefix with [`crate::CompletionType::DynamicHistory`] and
    /// deduplicated candidates in reverse history order. They do not call
    /// [`Self::complete`], [`Self::dequote_completion_word`], or
    /// [`Self::rewrite_completion_word`]. The editor
    /// inserts only a common extension of the typed prefix; an empty filtered
    /// list is treated as no match.
    ///
    /// Editor operations replay before candidate use. An explicit draft edit
    /// (even moving point) discards the matches, including for export and
    /// dynamic history. Feedback and configuration alone keep them active.
    /// The default leaves candidates unchanged; response options, quoting, and
    /// insertion remain under editor control.
    fn filter_completion_candidates(
        &mut self,
        _context: &CompletionContext,
        _candidates: &mut Vec<CompletionCandidate>,
        _editor: &mut HookEditor<'_>,
    ) {
    }

    /// Prunes finalized completion candidates. This is the counterpart of
    /// GNU's `rl_ignore_some_completions_function` with a broader scope:
    /// GNU invokes that callback only for responses whose generator
    /// requested filename completion (the pinned GNU Readline 8.3-p6 probe
    /// in `COMPATIBILITY.md` records the boundary), while this hook runs
    /// for every newly generated response.
    ///
    /// Called once per newly generated completion response AFTER the editor
    /// applies response options (sorting unless `nosort`, duplicate removal
    /// unless `preserve_duplicates`) and after
    /// [`Self::filter_completion_candidates`]; it receives the finalized
    /// candidates the editor will list, insert, or export. It is intended for
    /// removing
    /// entries (the `Vec` is passed mutably like the filter hook) and sees the
    /// same `CompletionContext` the providers and filter saw (post
    /// dequote/rewrite). Editor operations replay before candidate use; an
    /// explicit draft edit through the editor discards the response (same
    /// replay rule as the filter). Removing every candidate yields no match.
    /// Saved menu cycles do not call it again; dynamic-history/`dabbrev`
    /// paths do not call it. The default leaves candidates unchanged.
    fn prune_completion_candidates(
        &mut self,
        _context: &CompletionContext,
        _candidates: &mut Vec<CompletionCandidate>,
        _editor: &mut HookEditor<'_>,
    ) {
    }

    /// Supplies replacement text when the editor lists completion matches.
    ///
    /// Receives finalized candidates before any built-in large-list confirmation.
    /// Returning `None` (the default) keeps the editor's normal confirmation,
    /// layout, and pagination. For `Some(text)`, the editor skips those steps,
    /// writes the text below the editing line as returned, appends its normal
    /// newline, and redisplays the line. Use `\r\n` for internal line breaks
    /// and omit cursor-moving controls and the final newline.
    /// `editor.snapshot()` sees the draft at listing time. Queued operations
    /// run before either display path. Edits leave the listed candidates intact
    /// but cancel pending menu insertion and invalidate saved completion state.
    /// The editor cannot accept the line or recursively request another listing.
    fn display_completion_matches(
        &mut self,
        _context: CompletionDisplayContext<'_>,
        _editor: &mut HookEditor<'_>,
    ) -> Option<String> {
        None
    }

    /// Selects one finalized candidate for insertion or edits the draft directly.
    ///
    /// Receives the finalized candidates after the response's
    /// [`CompletionOptions`](crate::completion::CompletionOptions) are applied.
    /// By default, candidates are sorted and duplicate replacements are
    /// removed; `nosort` preserves post-filter order and
    /// `preserve_duplicates` retains duplicates. The context includes the
    /// original line, point, matched word, and requested completion type.
    /// Return `None` (the default) to keep the normal common-prefix or list
    /// behavior, including any [`Self::display_completion_matches`] override.
    /// A valid `Some` index uses the normal completion insertion and quoting
    /// path: the editor clones the response with only that candidate and
    /// preserves its options and filename metadata, so quoting and
    /// [`Self::quote_completion`] still run. For list operations the editor
    /// maps `Possible*` and `GlobListExpansions` types to the corresponding
    /// normal insertion type. The hook is skipped for `DisplayOnly` responses
    /// and menu cycling; an out-of-range index rings the bell and falls back
    /// to the normal list or complete behavior.
    ///
    /// Operations replay before interpreting the index. Feedback and configuration
    /// allow selection. An edit, even a point move, cancels selection and default
    /// insertion or listing and clears retry and menu state.
    fn select_completion_candidate(
        &mut self,
        _context: CompletionPickerContext<'_>,
        _editor: &mut HookEditor<'_>,
    ) -> Option<usize> {
        None
    }

    /// Rewrites the filename word used for built-in filesystem lookup, with
    /// the selected quote delimiter when there is one. The input is the
    /// platform's dequoted filename word unless [`Self::dequote_completion_word`]
    /// supplied bytes for the filename context.
    ///
    /// Called only when built-in filename or directory lookup is selected
    /// after any applicable programmable or application-default provider
    /// declines. `quote_character` is `None` for an unquoted word or a lookup without
    /// quote context; otherwise it is the delimiter selected by the parser. The returned bytes
    /// affect path and prefix matching only; the original line, completion
    /// context, source range, quote metadata, and inserted directory spelling
    /// are unchanged. Return `None` to use the input word (the default).
    ///
    /// `plusdirs` skips this rewrite when supplementing application matches.
    /// After [`Self::glob_expand`] declines a non-pattern, lookup uses the
    /// original word with no quote context. Configuration applies before
    /// matching; an explicit draft edit cancels generation and export.
    fn rewrite_filename_lookup_word(
        &mut self,
        _word: &[u8],
        _quote_character: Option<char>,
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        None
    }

    /// Rewrites the directory enumerated by built-in filename completion, like
    /// GNU Readline's `rl_directory_rewrite_hook`.
    ///
    /// Receives the lookup directory after lookup-word rewriting, tilde
    /// handling, and platform path splitting (`.` for a bare basename). Paths
    /// are raw bytes on Unix and UTF-8 on Windows. Return `None` to enumerate
    /// the original directory (the default). An alternate that cannot be opened
    /// yields no matches. It does not change the basename prefix, the directory
    /// spelling in candidates, or the spelling passed to the stat-path hook.
    /// Application-provided candidates bypass this hook. Called during completion
    /// inside a read; explicit draft edits cancel the surrounding completion
    /// operation; feedback and configuration do not.
    fn rewrite_filename_directory(
        &mut self,
        _directory: &[u8],
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        None
    }

    /// Rewrites the directory prefix of built-in filename candidates, not the
    /// directory searched by the editor.
    ///
    /// Receives the directory prefix split from the original dequoted word
    /// after display-side tilde handling, including any trailing separator
    /// (empty for a bare basename). Return `None` to retain it (the default).
    /// A returned prefix is used verbatim before the basename, so include any
    /// desired separator. Paths are raw bytes on Unix and UTF-8 on Windows.
    /// Lookup, matching, and discovered file kinds are unchanged. The
    /// [stat-path hook](Self::rewrite_filename_stat_path) sees the resolved
    /// candidate spelling, including the new prefix. Application-provided
    /// candidates bypass this hook. Called during completion inside a read;
    /// explicit draft edits cancel the surrounding completion operation;
    /// feedback and configuration do not.
    fn rewrite_filename_display_directory(
        &mut self,
        _directory: &[u8],
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        None
    }

    /// Rewrites the dequoted filename component before built-in filesystem
    /// prefix matching, like GNU Readline's `rl_completion_rewrite_hook`.
    ///
    /// Return `None` to match the original component (the default). The
    /// directory being searched and candidate spellings are unchanged by this
    /// hook. It receives the basename after lookup-word rewriting and path
    /// splitting. Called during completion inside a read; explicit draft edits
    /// cancel the surrounding completion operation; feedback and configuration
    /// do not.
    fn rewrite_filename_prefix(
        &mut self,
        _filename: &[u8],
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        None
    }

    /// Rewrites one raw basename during built-in filesystem completion, like
    /// GNU Readline's `rl_filename_rewrite_hook`.
    ///
    /// The returned basename is used for hidden-file checks, comparison against
    /// the (possibly rewritten) typed prefix, and the candidate spelling.
    /// Directory insertion, listing slashes, and `visible-stats` classify a
    /// rewritten basename (alias) from the visible spelling by default, so a
    /// missing alias is a non-directory; an unrewritten basename keeps its
    /// cached filesystem kind. [`Self::rewrite_filename_stat_path`] can supply
    /// an alternate path that overrides either case. This also sees `.` and
    /// `..`; entry order is unspecified. Application-provided candidates
    /// bypass the hook. Return `None` to keep the original basename
    /// (the default). Called during completion inside a read; explicit draft
    /// edits cancel the surrounding completion operation; feedback and
    /// configuration do not.
    fn rewrite_filename_entry(
        &mut self,
        _name: &[u8],
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        None
    }

    /// Rewrites the resolved pathname bytes used to classify a filename
    /// candidate for directory insertion, listing slashes, and `visible-stats`
    /// (including exported suffixes).
    ///
    /// The path is resolved from the current candidate spelling, including any
    /// alias, using the usual tilde and directory resolution. Paths use raw
    /// bytes on Unix and UTF-8 on Windows; an unrepresentable path skips the
    /// hook. Return `None` (the default) to keep the normal classification:
    /// the visible spelling for a rewritten basename (alias) and the cached
    /// filesystem kind otherwise. The alternate path is not used
    /// for matching, candidate spelling, labels, or quoting. A slash already
    /// in a display label is not removed. Explicit file kinds, filename
    /// discovery, and `LS_COLORS` coloring bypass this hook. Called during
    /// completion inside a read; explicit draft edits cancel the surrounding
    /// completion operation; feedback and configuration do not.
    fn rewrite_filename_stat_path(
        &mut self,
        _path: &[u8],
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        None
    }

    /// Quotes a completion candidate for insertion.
    ///
    /// Returned bytes supply the replacement spelling. During ANSI-C filename
    /// candidate insertion, an open spelling reuses any existing closing delimiter;
    /// an appended completion separator follows that delimiter. The context's
    /// [`QuoteContext::multiple_matches`] distinguishes an ambiguous completion
    /// from a single selected match. Called during completion inside a read;
    /// explicit draft edits cancel the surrounding completion operation;
    /// feedback and configuration do not.
    fn quote_completion(
        &mut self,
        _context: QuoteContext<'_>,
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        None
    }

    /// Supplies candidate paths for `GlobCompleteWord`, `GlobExpandWord`, or
    /// `GlobListExpansions` requests during completion, before built-in glob
    /// matching. Called during completion inside a read; explicit draft edits
    /// cancel the surrounding completion operation; feedback and configuration
    /// do not.
    fn glob_expand(
        &mut self,
        _pattern: &[u8],
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<Vec<u8>>> {
        None
    }

    /// Returns application command names when command-name completion builds
    /// candidates for a new completion request.
    /// Called during completion inside a read; explicit draft edits cancel
    /// the surrounding completion operation; feedback and configuration do not.
    fn command_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
        Vec::new()
    }

    /// Returns embedder-owned command function names for completion in the
    /// `execute-named-command` prompt and when the user submits that prompt to
    /// resolve an application name. Submitting an exact match executes it
    /// through `Hooks::on_command`, like an application-command binding.
    /// Built-in names take precedence and unknown names still ring. Called
    /// during completion or command-name resolution inside a read; explicit
    /// draft edits cancel the surrounding operation; feedback and
    /// configuration do not.
    fn named_command_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
        Vec::new()
    }

    /// Returns user names when username completion builds candidates for a new
    /// completion request.
    /// Called during completion inside a read; explicit draft edits cancel
    /// the surrounding completion operation; feedback and configuration do not.
    fn user_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
        Vec::new()
    }

    /// Returns host names when hostname completion builds candidates for a new
    /// completion request.
    /// Called during completion inside a read; explicit draft edits cancel
    /// the surrounding completion operation; feedback and configuration do not.
    fn host_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
        Vec::new()
    }

    /// Returns variable names when variable completion builds candidates for a
    /// new completion request.
    /// Called during completion inside a read; explicit draft edits cancel
    /// the surrounding completion operation; feedback and configuration do not.
    fn variable_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
        Vec::new()
    }

    /// Returns completion word-break bytes while building a regular or
    /// dynamic-history completion word, or the word for `spell-correct-word`.
    /// `None` uses space, tab, and newline. Called inside a read; explicit
    /// draft edits cancel the surrounding completion or command; feedback
    /// and configuration do not.
    fn completion_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
        None
    }

    /// Supplies application-owned quote positions and metadata for completion.
    ///
    /// Called before selecting the completion word for generated completion
    /// operations (not saved-menu cycling). `line` is the raw editor line and
    /// `point` is its byte offset. Ranges use absolute byte offsets into `line`
    /// and must be sorted, nonempty, non-overlapping, and within the line; an
    /// invalid state is ignored in full. An empty range list is valid and
    /// treats every position as unquoted by this state. When valid, its ranges
    /// determine whether configured word-break bytes are quoted, taking
    /// precedence over [`Self::completion_word_break_is_quoted`] when the
    /// scanner consults that predicate. The existing quote-delimiter scan and
    /// backslash rules remain active; [`Self::completion_quote_characters`]
    /// configures its delimiters. The `quote_character` and `found_quote` fields
    /// are copied into the resulting
    /// [`CompletionContext`]. `None` keeps the built-in parser and the existing
    /// quoted-break callback. The state does not dequote bytes:
    /// [`Self::dequote_completion_word`] remains the opt-in way to supply decoded
    /// words. This hook is not used by dynamic-history completion,
    /// spell-correction prefixes, or editing word commands.
    /// Called during completion inside a read; explicit draft edits cancel
    /// the surrounding completion operation; feedback and configuration do not.
    fn completion_quote_state(
        &mut self,
        _line: &[u8],
        _point: usize,
        _editor: &mut HookEditor<'_>,
    ) -> Option<CompletionQuoteState> {
        None
    }

    /// Returns raw quote delimiter bytes for completion word-boundary selection.
    /// `None` uses the built-in apostrophe and double quote; `Some` replaces
    /// that set, and an empty set disables boundary quote delimiters. A delimiter
    /// protects breaks until it closes. This does not change shell dequoting or
    /// the rules for [`CompletionContext::quote_character`] and
    /// [`CompletionContext::found_quote`]; use [`Self::completion_quote_state`]
    /// to supply application-owned byte positions or metadata.
    /// Called during completion inside a read; explicit draft edits cancel
    /// the surrounding completion operation; feedback and configuration do not.
    fn completion_quote_characters(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
        None
    }

    /// Returns raw bytes eligible for retention at the start of the completion
    /// word. `None` retains no bytes. Only the single byte that actually split
    /// the word is eligible, and it must also be in the completion word-break
    /// set. It is added to the replacement range and prepended unchanged to
    /// the shell-dequoted word. Editing and shell-word boundaries are unchanged.
    /// Called during completion inside a read; explicit draft edits cancel
    /// the surrounding completion operation; feedback and configuration do not.
    fn completion_special_prefixes(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
        None
    }

    /// Returns additional bytes to backslash-escape when the built-in unquoted
    /// filename fallback escapes a candidate. `None` adds no bytes to the
    /// normal shell escaping rules. Applies whenever filename-style quoting is
    /// desired, including [`CompletionOptions::fullquote`](crate::completion::CompletionOptions::fullquote)
    /// for non-filename candidates, but not to quoted spellings or replacements
    /// supplied by [`Hooks::quote_completion`].
    /// Called during completion inside a read; explicit draft edits cancel
    /// the surrounding completion operation; feedback and configuration do not.
    fn filename_quote_characters(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
        None
    }

    /// Returns whether a configured completion word-break byte is quoted by
    /// application syntax and therefore should not split the completion word.
    /// `byte_index` is an absolute byte offset into the raw `line`; the callback
    /// is used only for configured break bytes. Sushline's shell and
    /// platform-specific filename escape rules remain in force during
    /// completion; dynamic-history and spell-correction prefixes stay raw. It
    /// may be queried more than once for one position; return a stable
    /// answer for the same line and index. This changes boundaries only and
    /// does not dequote the word. The default `false` preserves ordinary break
    /// behavior. A valid [`Self::completion_quote_state`] replaces these
    /// answers for ordinary completion word selection; this callback remains
    /// active for dynamic-history and other paths that do not request that state.
    /// Called inside a read; explicit draft edits cancel the surrounding
    /// completion or command; feedback and configuration do not.
    fn completion_word_break_is_quoted(
        &mut self,
        _line: &[u8],
        _byte_index: usize,
        _editor: &mut HookEditor<'_>,
    ) -> bool {
        false
    }

    /// Returns editing word-break bytes when an editing word command determines
    /// the word around point; it does not affect completion boundaries.
    /// Called during command dispatch inside a read; explicit draft edits
    /// cancel the surrounding command; feedback and configuration do not.
    fn editing_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
        None
    }

    /// Returns shell/application word byte ranges for shell-word editing
    /// commands and, by default, history-word extraction and dynamic-history
    /// completion.
    ///
    /// Ranges must be non-empty, sorted, non-overlapping, and within `line`.
    /// Invalid ranges are ignored and Sushline falls back to its built-in
    /// command-word parser.
    /// Called during command dispatch inside a read; explicit draft edits
    /// cancel the surrounding command; feedback and configuration do not.
    fn shell_word_spans(
        &mut self,
        _line: &[u8],
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<(usize, usize)>> {
        None
    }

    /// Returns shell/application words when a history-word command, `yank-nth-arg`,
    /// or dynamic-history completion extracts words from a history entry.
    ///
    /// The default derives words from `shell_word_spans` when the embedder
    /// provides byte ranges.
    /// Called during command dispatch inside a read; explicit draft edits
    /// cancel the surrounding command; feedback and configuration do not.
    fn shell_words(&mut self, line: &[u8], editor: &mut HookEditor<'_>) -> Option<Vec<Vec<u8>>> {
        derive_words_from_spans(line, self.shell_word_spans(line, editor)?)
    }
}

/// Run a hook with a detached editor for paths without a live read.
///
/// The scratch state discards queued edits, input and configuration; hooks
/// that only return values or queue feedback behave as with a live editor.
#[cfg(test)]
pub(crate) fn with_detached_hook_editor<R>(invoke: impl FnOnce(&mut HookEditor<'_>) -> R) -> R {
    let state = crate::state::EditorState::new(Prompt::new(""), None);
    let mut keymap = KeyMap::default();
    let mut variables = Variables::new();
    let mut history = history::History::new();
    let mut persistent_match_index: Option<usize> = None;
    let mut config = Config::default();
    let mut redisplay: Option<std::sync::Mutex<Box<RedisplayCallback>>> = None;
    let mut diagnostics: Vec<InputrcDiagnostic> = Vec::new();
    let mut diagnostics_pending = false;
    let mut persistent_timeout: Option<Duration> = None;
    let runtime = ActiveReadConfiguration {
        read_deadline: None,
        persistent_timeout: &mut persistent_timeout,
        keymap: &mut keymap,
        variables: &mut variables,
        history: &mut history,
        persistent_match_index: &mut persistent_match_index,
        config: &mut config,
        redisplay: &mut redisplay,
        diagnostics: &mut diagnostics,
        diagnostics_pending: &mut diagnostics_pending,
    };
    let mut editor = HookEditor {
        event_interval: None,
        state: &state,
        editing_mode: EditingMode::Emacs,
        original_map: None,
        operations: Vec::new(),
        input: Vec::new(),
        history_before: None,
        runtime,
        screen_size: state.display.last_terminal_size.unwrap_or(TerminalSize {
            columns: 80,
            rows: 24,
        }),
    };
    invoke(&mut editor)
}

impl Hooks for () {}

pub(crate) fn validate_token_spans(line: &[u8], spans: &[(usize, usize)]) -> bool {
    let mut previous_end = 0;
    for &(start, end) in spans {
        if start >= end || end > line.len() || start < previous_end {
            return false;
        }
        previous_end = end;
    }
    true
}

pub(crate) fn derive_words_from_spans(
    line: &[u8],
    spans: Vec<(usize, usize)>,
) -> Option<Vec<Vec<u8>>> {
    if !validate_token_spans(line, &spans) {
        return None;
    }
    Some(
        spans
            .into_iter()
            .map(|(start, end)| line[start..end].to_vec())
            .collect(),
    )
}
