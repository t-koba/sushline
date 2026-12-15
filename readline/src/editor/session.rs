use super::{
    Editor, EditorOutcome, EditorState, Hooks, PendingEvent, PendingInput, Prompt, ReadlineError,
    ReadlineResult,
};
use crate::ActiveReadConfiguration;
use crate::Edit;
use crate::EditingMode;
use crate::KeyMapName;
use crate::TimeoutEvent;
use crate::UndoRecord;
use crate::completion::display::CompletionDisplay;
use crate::hooks::{CompletionContinuation, HookFrame, HookStage};
use crate::prompt::SavedPrompt;
use crate::state::ByteCountLimit;
use crate::terminal::{TerminalEvent, TerminalIo, TerminalSize, is_sigint_signal};
use history::{History, HistoryBackend, HistoryCursorState};
use std::collections::VecDeque;
use std::io;
use std::num::NonZeroUsize;
use std::ops::ControlFlow;
use std::task::Poll;
use std::time::{Duration, Instant};

struct HookBatch {
    frame: HookFrame,
    accept: bool,
    input: Vec<Vec<u8>>,
    history_before: Option<(usize, Option<usize>)>,
}

/// An active line read driven by a host event loop.
///
/// Create it with [`Editor::start_read_line`] or
/// [`Editor::start_read_line_already_prompted`]. It borrows the editor and owns
/// redisplay and terminal modes until it completes, fails, or is dropped.
/// It never calls [`TerminalIo::read_event`]; the host produces the events.
/// Terminal output and hooks still run synchronously. Dropping a pending session
/// leaves the cursor below its rendered display before restoring the terminal.
/// This is not a `Future` and does not register a waker.
#[must_use = "dropping an active session cancels the read"]
pub struct ReadLineSession<'a, T: TerminalIo, H: HistoryBackend = History> {
    active: Option<ActiveRead<'a, T, H>>,
}

/// An outer event-loop read temporarily suspended for a nested prompt.
///
/// Start a nested session with [`Self::start_nested_read_line`] or
/// [`Self::start_nested_read_line_already_prompted`], drive it to
/// completion (or drop it to cancel), then call [`Self::resume`] to redraw and
/// continue the outer read with its keymap and editing-mode setting restored.
/// Dropping this value cancels the outer read and
/// restores its queued input, macro replay, and events to the editor.
#[must_use = "resume the suspended read or drop it to cancel the outer read"]
pub struct SuspendedReadLine<'a, T: TerminalIo, H: HistoryBackend = History> {
    active: Option<ActiveRead<'a, T, H>>,
    current_keymap: crate::keymap::KeyMapName,
    editing_mode: Option<String>,
    pending_input: Option<PendingInput>,
    pending_events: Option<VecDeque<PendingEvent>>,
    pending_macro_replay: Option<Vec<u8>>,
    pending_initial_line: Option<Vec<u8>>,
    history_cursor: Option<HistoryCursorState>,
}

/// Read-only view of an active line read.
///
/// `line` contains the raw editing bytes, which need not be valid UTF-8.
/// `point` and `mark` are byte indexes into that line. `editing_mode` reports
/// the effective Emacs-or-vi mode for this read; `keymap` names the active
/// binding map and distinguishes vi insert from vi command mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadLineSnapshot<'a> {
    /// Current line contents as raw bytes.
    pub line: &'a [u8],
    /// Editing point as a byte index.
    pub point: usize,
    /// Mark as a byte index, if set.
    pub mark: Option<usize>,
    /// Committed undo records, oldest first and next to undo last.
    /// Pending coalesced edits may be absent.
    pub undo_list: &'a [UndoRecord],
    /// Effective Emacs or vi editing mode for this read.
    pub editing_mode: EditingMode,
    /// Currently active keymap, including a registered custom keymap.
    pub keymap: &'a KeyMapName,
    /// Raw bytes of the most recently dispatched binding, empty before the
    /// first dispatch of each read. Waiting for more input or changing the
    /// active map does not replace it. If a binding changes the map, `keymap`
    /// reports the new map while this still reports the dispatched key.
    /// Macro expansions and keyboard-macro replay report their own dispatches
    /// in execution order, leaving the last one visible after replay.
    pub executing_key_sequence: &'a [u8],
    /// Raw bytes of a keymap prefix or incomplete character waiting for more
    /// input, empty otherwise. Buffered bytes are not a dispatch. Neither
    /// sequence is decoded as UTF-8 or shows synthetic Meta lookup bytes.
    pub pending_key_sequence: &'a [u8],
    /// Application-relevant editor states after the latest input event.
    pub runtime_flags: ReadLineRuntimeFlags,
}

impl<'a> ReadLineSnapshot<'a> {
    pub(crate) fn new(
        state: &'a EditorState,
        editing_mode: EditingMode,
        keymap: &'a KeyMapName,
    ) -> Self {
        Self {
            line: state.buffer.as_bytes(),
            point: state.buffer.byte_point(),
            mark: state.mark,
            undo_list: &state.undo.undo_stack,
            editing_mode,
            keymap,
            executing_key_sequence: &state.input.executing_key_sequence,
            pending_key_sequence: state.input.pending_key_sequence(),
            runtime_flags: ReadLineRuntimeFlags {
                numeric_argument_pending: state.numeric_arg.is_some(),
                keyboard_macro_definition_active: state.macro_state.keyboard_macro.is_some(),
                overwrite_mode: state.overwrite_mode,
                vi_motion_pending: state.vi.vi_operator.is_some(),
                vi_character_search_pending: state.vi.pending_char_search.is_some(),
                search_mode: if state.search.reverse_search.is_some() {
                    ReadLineSearchMode::Incremental
                } else if state.search.non_incremental_search.is_some() {
                    ReadLineSearchMode::NonIncremental
                } else {
                    ReadLineSearchMode::None
                },
                completion_prompt: match state.completion.display.as_ref() {
                    Some(CompletionDisplay::Confirm { .. }) => {
                        ReadLineCompletionPrompt::Confirmation
                    }
                    Some(CompletionDisplay::More { .. }) => ReadLineCompletionPrompt::Pager,
                    None => ReadLineCompletionPrompt::None,
                },
            },
        }
    }
}

/// Active search operation visible between input events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReadLineSearchMode {
    /// No history search is active.
    #[default]
    None,
    /// An incremental history-search prompt is active.
    Incremental,
    /// A non-incremental history-search prompt is active.
    NonIncremental,
}

/// Completion prompt currently waiting for an application-provided event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReadLineCompletionPrompt {
    /// No completion prompt is active.
    #[default]
    None,
    /// Readline is asking whether to display all matches.
    Confirmation,
    /// Readline is waiting at a completion pager prompt.
    Pager,
}

/// Typed view of the Readline runtime state that applications can act on.
///
/// This is not a copy of GNU Readline's C bitmask. It describes states that
/// remain meaningful between calls to [`ReadLineSession::feed`] or
/// [`ReadLineSession::poll`]; synchronous dispatch, terminal, and signal
/// bookkeeping remains owned by the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReadLineRuntimeFlags {
    /// A numeric argument is waiting for the next command.
    pub numeric_argument_pending: bool,
    /// A keyboard macro is currently being defined.
    pub keyboard_macro_definition_active: bool,
    /// Editor overwrite mode is active.
    pub overwrite_mode: bool,
    /// A vi operator is waiting for its motion command.
    pub vi_motion_pending: bool,
    /// A vi character-search command is waiting for its target character.
    pub vi_character_search_pending: bool,
    /// A history-search operation is active, if any.
    pub search_mode: ReadLineSearchMode,
    /// A completion confirmation or pager prompt is awaiting input, if any.
    pub completion_prompt: ReadLineCompletionPrompt,
}

/// Opaque, single-use checkpoint of an active host-driven read.
///
/// Capture it with [`ReadLineSession::save_state`] and restore it with
/// [`ReadLineSession::restore_state`]. The token owns a clone of the read's
/// full semantic editor state plus the active keymap, the effective
/// `editing-mode` setting, and the history cursor. It is tied to the
/// originating [`Editor`] and active read generation, including across
/// [`ReadLineSession::suspend`] and [`SuspendedReadLine::resume`]: restoring
/// on another editor, another read, or after the read ended fails before
/// mutating any editor state. The token is single-use and cannot be cloned;
/// restoring consumes it.
///
/// Restoring replaces the saved editor state, keymap/mode, and history cursor,
/// adjusting saved indexes if older entries were removed. It syncs the
/// editor's persistent kill, macro, and search memories from the restored
/// state, erases the currently rendered frame using its current geometry,
/// and redraws editor-owned output. It leaves host input and event
/// queues, macro replay, deadlines, terminal modes, and screen geometry to
/// their owners: [`SuspendedReadLine`] remains the sole owner of pending
/// input, pending events, macro replay, the initial line, deadlines, terminal
/// modes, and screen-size state, so a checkpoint composes with suspend/resume
/// without replaying or dropping nested input.
pub struct SavedReadLineState {
    state: super::EditorState,
    keymap: crate::keymap::KeyMapName,
    editing_mode: Option<String>,
    history_cursor: HistoryCursorState,
    editor_id: u64,
    read_id: u64,
}

impl<T: TerminalIo, H: HistoryBackend> Editor<T, H> {
    /// Read a line, waiting for events from the terminal backend.
    pub fn read_line(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
    ) -> Result<ReadlineResult, ReadlineError> {
        self.read_line_with_clock(prompt, hooks, Instant::now)
    }

    /// Read a line when the caller has already displayed the nonempty prompt.
    ///
    /// Display `prompt.visible_bytes()` (or `prompt.visible()` for UTF-8 prompts) before the call and pass that same prompt.
    /// The editor skips its initial prompt-only render and retains the prompt
    /// and its geometry for later redisplay; all subsequent terminal output
    /// remains editor-owned.
    pub fn read_line_already_prompted(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
    ) -> Result<ReadlineResult, ReadlineError> {
        self.read_line_with_clock_and_options(prompt, hooks, None, None, true, Instant::now)
    }

    /// Read a line and automatically accept it when its raw buffer reaches
    /// `byte_count` bytes. The limit is per read and counts raw bytes, not
    /// Unicode characters; a command that inserts multiple bytes may exceed it.
    /// A prefilled line already at the threshold is accepted before input is read.
    pub fn read_line_with_byte_count(
        &mut self,
        prompt: Prompt,
        byte_count: NonZeroUsize,
        hooks: &mut impl Hooks,
    ) -> Result<ReadlineResult, ReadlineError> {
        self.read_line_with_clock_and_options(
            prompt,
            hooks,
            Some(ByteCountLimit::Threshold(byte_count)),
            None,
            false,
            Instant::now,
        )
    }

    /// Read a line and automatically accept it when its line buffer reaches
    /// `char_count` characters. The limit is per read and counts characters of
    /// the line buffer, not raw bytes: each valid UTF-8 scalar counts as one,
    /// each invalid byte counts as one, and an incomplete trailing sequence
    /// counts as one character; a command that inserts multiple characters may
    /// exceed it. A prefilled line already at the threshold is accepted before
    /// input is read.
    pub fn read_line_with_char_count(
        &mut self,
        prompt: Prompt,
        char_count: NonZeroUsize,
        hooks: &mut impl Hooks,
    ) -> Result<ReadlineResult, ReadlineError> {
        self.read_line_with_clock_and_options(
            prompt,
            hooks,
            Some(ByteCountLimit::Characterwise(char_count)),
            None,
            false,
            Instant::now,
        )
    }

    /// Read a line and accept when its raw line buffer reaches `byte_count`
    /// bytes, dispatching default multibyte self-inserts one byte at a time.
    /// This can accept a partial UTF-8 scalar, matching the measured raw-byte
    /// boundary of GNU Readline 8.3-p6. The count is line-buffer bytes: control
    /// keys that do not insert text do not count, and commands that insert
    /// multiple bytes may pass the threshold. A prefilled line already at the
    /// threshold is accepted before input; input after the accepted byte remains
    /// queued for the next read.
    pub fn read_line_with_exact_byte_count(
        &mut self,
        prompt: Prompt,
        byte_count: NonZeroUsize,
        hooks: &mut impl Hooks,
    ) -> Result<ReadlineResult, ReadlineError> {
        self.read_line_with_clock_and_options(
            prompt,
            hooks,
            Some(ByteCountLimit::Bytewise(byte_count)),
            None,
            false,
            Instant::now,
        )
    }

    /// Read a line until it is accepted or `timeout` expires.
    ///
    /// The relative timeout includes startup hooks and initial prompt
    /// rendering. If already expired after startup, leading bytes queued by
    /// [`Editor::queue_input`] or startup hooks can still accept the line.
    /// This stops at older input, deferred terminal events or macro replay
    /// and excludes input added while dispatching those bytes.
    /// Otherwise expiration returns [`ReadlineResult::TimedOut`] without
    /// accepting the line or adding it to history. The display is finalized
    /// on a clean row before terminal modes are restored. The default
    /// [`Editor::read_line`] remains unlimited. An
    /// event returned by the backend after expiration is preserved for the next
    /// read. Returns an `InvalidInput` I/O error if the platform clock cannot
    /// represent the requested deadline.
    pub fn read_line_with_timeout(
        &mut self,
        prompt: Prompt,
        timeout: Duration,
        hooks: &mut impl Hooks,
    ) -> Result<ReadlineResult, ReadlineError> {
        self.read_line_with_timeout_and_clock(prompt, timeout, hooks, Instant::now)
    }

    pub(super) fn read_line_with_timeout_and_clock(
        &mut self,
        prompt: Prompt,
        timeout: Duration,
        hooks: &mut impl Hooks,
        now: impl FnMut() -> Instant,
    ) -> Result<ReadlineResult, ReadlineError> {
        self.read_line_with_clock_and_options(prompt, hooks, None, Some(timeout), false, now)
    }

    pub(super) fn read_line_with_clock(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
        now: impl FnMut() -> Instant,
    ) -> Result<ReadlineResult, ReadlineError> {
        self.read_line_with_clock_and_options(prompt, hooks, None, None, false, now)
    }

    fn read_line_with_clock_and_options(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
        byte_count: Option<ByteCountLimit>,
        timeout: Option<Duration>,
        already_prompted: bool,
        mut now: impl FnMut() -> Instant,
    ) -> Result<ReadlineResult, ReadlineError> {
        let mut read = self.begin_read(
            prompt,
            hooks,
            byte_count,
            already_prompted,
            timeout,
            &mut now,
        )?;
        // Snapshot the budget before dispatch: hooks and commands can refill it.
        let editor = &*read.cleanup.editor;
        let batches =
            editor.pending_events.len() + usize::from(editor.pending_input.stuffed_prefix != 0);
        if batches != 0 && read.deadline_due(&mut now) {
            for _ in 0..batches {
                let editor = &mut *read.cleanup.editor;
                if !editor.pending_macro_replay.is_empty() {
                    break;
                }
                let (bytes, tail) = if editor.pending_input.stuffed_prefix != 0 {
                    let mut pending = std::mem::take(&mut editor.pending_input);
                    let tail = pending.bytes.split_off(pending.stuffed_prefix);
                    (pending.bytes, tail)
                } else if editor.pending_input.bytes.is_empty() {
                    let Some(PendingEvent::Stuffed(bytes)) = editor.pending_events.front_mut()
                    else {
                        break;
                    };
                    let bytes = std::mem::take(bytes);
                    editor.pending_events.pop_front();
                    (bytes, Vec::new())
                } else {
                    break;
                };
                let result = read.process(Ok(TerminalEvent::Bytes(bytes)), hooks, &mut now);
                {
                    // The whole batch was stuffed and hook/command refills land
                    // in `pending_events`, so every unconsumed byte left in
                    // `pending_input` is still stuffed. The terminal tail keeps
                    // its place after that remainder in FIFO order.
                    let pending = &mut read.cleanup.editor.pending_input;
                    pending.stuffed_prefix = pending.bytes.len();
                    pending.bytes.extend(tail);
                }
                if let Poll::Ready(result) = result? {
                    return read.finish(result, hooks);
                }
            }
        }
        let mut idle = false;
        let result = loop {
            let timeout = match read.prepare(hooks, &mut now)? {
                ControlFlow::Break(result) => break result,
                ControlFlow::Continue(timeout) => timeout,
            };
            // A zero-duration wait checks for ready terminal events before
            // running a due idle hook. Only a timeout indicates no ready event.
            if idle {
                match read.run_event_hook_if_due(hooks, &mut now)? {
                    ControlFlow::Break(result) => break result,
                    ControlFlow::Continue(true) => {
                        idle = false;
                        continue;
                    }
                    ControlFlow::Continue(false) => {}
                }
            }
            let timeout = earlier_timeout(timeout, read.remaining_event_timeout(&mut now));
            let event = read.cleanup.editor.terminal.read_event(timeout);
            match event {
                Ok(event) if read.deadline_due(&mut now) => {
                    if !matches!(event, TerminalEvent::Timeout | TerminalEvent::Wakeup) {
                        read.cleanup
                            .editor
                            .pending_events
                            .push_back(PendingEvent::Deferred(event));
                    }
                    break ReadlineResult::TimedOut;
                }
                event => {
                    idle = matches!(event, Ok(TerminalEvent::Timeout));
                    if let Poll::Ready(result) = read.process(event, hooks, &mut now)? {
                        break result;
                    }
                }
            }
        };
        read.finish(result, hooks)
    }

    /// Enter raw mode, run [`Hooks::pre_prompt`], draw the
    /// prompt, then run [`Hooks::pre_input`] once. Both receive a `StartupEditor`. Use
    /// [`Editor::start_read_line_already_prompted`] when the caller has already
    /// displayed the prompt.
    ///
    /// Call [`ReadLineSession::poll`] before waiting for external input: a
    /// previous read may have left queued bytes or a macro that can finish
    /// the new read immediately. Use the same application hooks throughout
    /// the read. Drop the session to cancel it and restore the terminal.
    pub fn start_read_line(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
    ) -> Result<ReadLineSession<'_, T, H>, ReadlineError> {
        self.start_read_line_with_byte_count_option(prompt, hooks, None, false)
    }

    /// Start a host-driven read when the caller has already displayed the prompt.
    ///
    /// Display `prompt.visible_bytes()` (or `prompt.visible()` for UTF-8 prompts) before the call and pass that same prompt.
    /// The editor skips its initial prompt-only render and retains the prompt
    /// for geometry and later redisplay, using any configured screen-size
    /// override; a literal HT uses the backend's tab stop interval for the
    /// host-prompt handoff. Subsequent terminal output
    /// remains editor-owned, and startup hooks run in their usual order.
    pub fn start_read_line_already_prompted(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
    ) -> Result<ReadLineSession<'_, T, H>, ReadlineError> {
        self.start_read_line_with_byte_count_option(prompt, hooks, None, true)
    }

    /// Start an event-loop read that automatically accepts when the raw line
    /// buffer reaches `byte_count` bytes. The count is per read and measured in
    /// raw bytes, not Unicode characters; a command may insert more than the
    /// count. A prefilled line already at the threshold is accepted before input.
    pub fn start_read_line_with_byte_count(
        &mut self,
        prompt: Prompt,
        byte_count: NonZeroUsize,
        hooks: &mut impl Hooks,
    ) -> Result<ReadLineSession<'_, T, H>, ReadlineError> {
        self.start_read_line_with_byte_count_option(
            prompt,
            hooks,
            Some(ByteCountLimit::Threshold(byte_count)),
            false,
        )
    }

    /// Start an event-loop read that automatically accepts when the line
    /// buffer reaches `char_count` characters. The count is per read and
    /// measured in characters of the line buffer, not raw bytes: each valid
    /// UTF-8 scalar counts as one, each invalid byte counts as one, and an
    /// incomplete trailing sequence counts as one character; a command may
    /// insert more than the count. A prefilled line already at the threshold
    /// is accepted before input.
    pub fn start_read_line_with_char_count(
        &mut self,
        prompt: Prompt,
        char_count: NonZeroUsize,
        hooks: &mut impl Hooks,
    ) -> Result<ReadLineSession<'_, T, H>, ReadlineError> {
        self.start_read_line_with_byte_count_option(
            prompt,
            hooks,
            Some(ByteCountLimit::Characterwise(char_count)),
            false,
        )
    }

    /// Start an event-loop read with the bytewise raw-buffer cutoff; see
    /// [`Editor::read_line_with_exact_byte_count`] for its semantics.
    pub fn start_read_line_with_exact_byte_count(
        &mut self,
        prompt: Prompt,
        byte_count: NonZeroUsize,
        hooks: &mut impl Hooks,
    ) -> Result<ReadLineSession<'_, T, H>, ReadlineError> {
        self.start_read_line_with_byte_count_option(
            prompt,
            hooks,
            Some(ByteCountLimit::Bytewise(byte_count)),
            false,
        )
    }

    fn start_read_line_with_byte_count_option(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
        byte_count: Option<ByteCountLimit>,
        already_prompted: bool,
    ) -> Result<ReadLineSession<'_, T, H>, ReadlineError> {
        Ok(ReadLineSession {
            active: Some(self.begin_read(
                prompt,
                hooks,
                byte_count,
                already_prompted,
                None,
                Instant::now,
            )?),
        })
    }

    fn run_editor_hook<A: Hooks>(
        &mut self,
        state: &mut EditorState,
        stage: HookStage,
        hooks: &mut A,
        invoke: impl FnOnce(&mut A, &mut crate::EventEditor<'_>),
    ) -> Result<(), ReadlineError> {
        let (batch, ()) = self.collect_editor_hook(state, stage, |editor| invoke(hooks, editor));
        self.replay_editor_hook(state, batch, hooks).map(drop)
    }

    pub(crate) fn completion_hook<A: Hooks, R>(
        &mut self,
        state: &mut EditorState,
        hooks: &mut A,
        invoke: impl FnOnce(&mut A, &mut crate::HookEditor<'_>) -> R,
    ) -> Result<(R, bool), ReadlineError> {
        let (batch, result) =
            self.collect_editor_hook(state, HookStage::Completion, |editor| invoke(hooks, editor));
        let edited = self.replay_editor_hook(state, batch, hooks)?;
        Ok((result, edited))
    }

    fn collect_editor_hook<R>(
        &mut self,
        state: &mut EditorState,
        stage: HookStage,
        invoke: impl FnOnce(&mut crate::EventEditor<'_>) -> R,
    ) -> (HookBatch, R) {
        let screen_size = self.current_read_screen_size(state);
        let mut context = crate::EventEditor {
            startup: crate::StartupEditor {
                shared: crate::HookEditor {
                    event_interval: state.event_interval,
                    state,
                    editing_mode: self.effective_editing_mode(),
                    original_map: None,
                    operations: Vec::new(),
                    input: Vec::new(),
                    history_before: None,
                    runtime: self.active_read_configuration(state),
                    screen_size,
                },
            },
            accept: false,
        };
        let result = invoke(&mut context);
        let shared = context.startup.shared;
        let interval = shared.event_interval;
        let batch = HookBatch {
            frame: HookFrame {
                stage,
                operations: shared.operations.into_iter(),
                message: None,
                render: false,
            },
            accept: context.accept,
            input: shared.input,
            history_before: shared.history_before,
        };
        state.event_interval = interval;
        (batch, result)
    }

    fn replay_editor_hook(
        &mut self,
        state: &mut EditorState,
        batch: HookBatch,
        hooks: &mut impl Hooks,
    ) -> Result<bool, ReadlineError> {
        if let Some(before) = batch.history_before {
            self.finish_active_configuration(state, before)?;
        }
        // Answers must be available even if a listing suspends this hook.
        for bytes in batch.input {
            self.queue_input_after_buffered(bytes);
        }
        self.run_hook_frame(state, batch.frame, hooks)
    }

    pub(crate) fn run_hook_frame(
        &mut self,
        state: &mut EditorState,
        mut frame: HookFrame,
        hooks: &mut impl Hooks,
    ) -> Result<bool, ReadlineError> {
        use crate::hooks::{DisplayOperation, StartupOperation};
        let mut edited = false;
        let mut posted_message = false;
        while let Some(operation) = frame.operations.next() {
            match operation {
                StartupOperation::ListCompletions => {
                    if state.completion.display.is_some()
                        || state.input.command_key.is_some()
                        || state.input.completion_continuation.is_some()
                    {
                        continue;
                    }
                    self.list_completions(state, None, hooks)?;
                    posted_message = posted_message && !Self::frame_redrawn_before_message(state);
                    frame.render = true;
                    if state.completion.display.is_some() {
                        state.input.defer_byte_count_auto_accept = true;
                        state.input.completion_continuation =
                            Some(CompletionContinuation::Hook(frame));
                        return Ok(edited);
                    }
                }
                StartupOperation::Prompt(prompt) => {
                    state.prompt = prompt;
                    frame.render |= !matches!(frame.stage, HookStage::PreInput);
                }
                StartupOperation::Message(next) => frame.message = Some(next),
                StartupOperation::Display(operation) => {
                    if let DisplayOperation::Message(ref text) = operation {
                        // Mirror the command-frame message path: move below
                        // the rendered line once per frame, then write each
                        // queued message on its own line. Display controls
                        // have no effect while a completion dialog owns the
                        // screen.
                        if state.completion.display.is_none() {
                            if !posted_message {
                                self.move_below_rendered_line(state)?;
                                posted_message = true;
                            }
                            self.write_tracked(state, text)?;
                            self.write_tracked_newline(state)?;
                            frame.render = true;
                        }
                        continue;
                    }
                    if matches!(operation, DisplayOperation::ForceDisplayUpdate) {
                        if let Some(next) = frame.message.take() {
                            state.display.message = next;
                        }
                        frame.render = false;
                    }
                    let invalidated = matches!(
                        operation,
                        DisplayOperation::ClearVisibleLine | DisplayOperation::OnNewLine
                    );
                    self.apply_display_operation(state, operation)?;
                    // Clearing the visible rows or forgetting the rendered
                    // frame leaves the prompt and draft invisible until the
                    // next redraw. Request it on the active (idle/event) path
                    // unless a completion dialog owns the display, where
                    // controls stay ineffective. Startup and pre-input
                    // invalidations only erase or forget the frame: GNU
                    // repaints at the next idle tick, not before first input,
                    // so they must not re-emit the initial prompt here.
                    // Explicit forced updates still render at every stage.
                    if invalidated
                        && !matches!(
                            frame.stage,
                            HookStage::PrePrompt { .. } | HookStage::PreInput
                        )
                        && state.completion.display.is_none()
                    {
                        frame.render = true;
                    }
                    // If the operation rendered the frame again, the next
                    // message must move below the line again.
                    posted_message = posted_message && !Self::frame_redrawn_before_message(state);
                }
                StartupOperation::SetExactByteCountLimit(limit) => {
                    state.set_exact_byte_count_limit(limit);
                }
                StartupOperation::SetExactCharCountLimit(limit) => {
                    state.set_exact_char_count_limit(limit);
                }
                StartupOperation::SetScreenSize(size) => {
                    if let Some(next) = frame.message.take() {
                        state.display.message = next;
                    }
                    // Pre-display startup stages have no rendered frame yet:
                    // record the geometry without painting so the stage's
                    // normal first display renders once at the new size.
                    // This mirrors the display-invalidation suppression
                    // below; later stages keep the immediate repaint.
                    if matches!(
                        frame.stage,
                        HookStage::PrePrompt { .. } | HookStage::PreInput
                    ) {
                        self.screen_size_override = Some(size);
                        state.display.last_terminal_size = Some(size);
                    } else {
                        self.update_read_screen_size(state, Some(size))?;
                        posted_message =
                            posted_message && !Self::frame_redrawn_before_message(state);
                    }
                }
                StartupOperation::Shared(operation) => {
                    // A dispatched named command owns its follow-on state
                    // (kill.last_yank, completion.last_yank_arg) exactly as
                    // keyed dispatch does; only genuine external edits
                    // invalidate that state.
                    let dispatched = matches!(
                        operation,
                        crate::hooks::HookOperation::InvokeNamedCommand { .. }
                    );
                    if self.apply_hook_operation(state, operation, hooks)? {
                        if !dispatched {
                            state.after_external_edit();
                        }
                        edited = true;
                        frame.render = true;
                    }
                }
            }
        }
        if let Some(next) = frame.message
            && next != state.display.message
        {
            state.display.message = next;
            frame.render |= state.application_prompt_active();
        }
        if let HookStage::PrePrompt { initial_render } = frame.stage {
            if initial_render || frame.render || !state.buffer.as_bytes().is_empty() {
                self.render(state)?;
            }
            self.run_editor_hook(state, HookStage::PreInput, hooks, |h, e| h.pre_input(e))?;
        } else if frame.render && !matches!(frame.stage, HookStage::Completion) {
            // Completion output owns the following redraw, even before the first prompt.
            self.render(state)?;
        }
        Ok(edited)
    }

    fn begin_read(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
        byte_count: Option<ByteCountLimit>,
        already_prompted: bool,
        timeout: Option<Duration>,
        mut now: impl FnMut() -> Instant,
    ) -> Result<ActiveRead<'_, T, H>, ReadlineError> {
        let persistent = self.read_timeout;
        self.bind_tty_special_chars();
        let cleanup = ReadCleanup {
            editor: self,
            armed: true,
        };
        let editor = &mut *cleanup.editor;
        editor.read_seq = editor.read_seq.wrapping_add(1);
        let read_id = editor.read_seq;
        editor.reset_after_signal()?;
        editor.reset_runtime_keymap_for_new_line();
        // Ordinary initialization like GNU readline(): a new read starts at the
        // unsaved end regardless of where the previous read left the cursor or
        // any between-read placement. Suspended/nested outer reads separately
        // save and restore their cursor through suspend/resume.
        editor.history.reset_cursor();
        // Persistent editor timeout applies unless an explicit per-read
        // timeout overrides it, matching GNU `rl_set_timeout` persistence.
        // The sampled deadline is fixed for this read: later in-read changes
        // to the persistent setting only affect subsequent reads.
        let effective = timeout.or(persistent);
        let deadline = effective
            .map(|timeout| {
                now().checked_add(timeout).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "read timeout exceeds the platform clock range",
                    )
                })
            })
            .transpose()?;
        let mut state = EditorState::new(prompt, editor.pending_initial_line.take());
        state.read_deadline = deadline;
        state.byte_count_limit = byte_count;
        state.display.initial_column = editor.pending_initial_column.take().unwrap_or(0);
        editor.restore_persistent_state(&mut state);
        let diagnostics_on_terminal = if already_prompted {
            editor.note_prompt_already_displayed(&mut state);
            let diagnostics_on_terminal = editor.report_inputrc_diagnostics(Some(&mut state))?;
            if diagnostics_on_terminal {
                Self::reset_display_frame(&mut state);
            }
            diagnostics_on_terminal
        } else {
            editor.report_inputrc_diagnostics(None)?;
            false
        };
        editor.run_editor_hook(
            &mut state,
            HookStage::PrePrompt {
                initial_render: !already_prompted || diagnostics_on_terminal,
            },
            hooks,
            |h, e| h.pre_prompt(e),
        )?;
        let mut read = ActiveRead {
            cleanup,
            state,
            pre_input_due: false,
            pending_key_timeout: None,
            event_tick: None,
            read_id,
        };
        read.state
            .event_interval
            .get_or_insert(hooks.event_hook_interval());
        read.schedule_event(now);
        Ok(read)
    }
}

impl<'a, T: TerminalIo, H: HistoryBackend> ReadLineSession<'a, T, H> {
    /// Suspend this read while the host performs terminal work.
    ///
    /// The terminal is restored while suspended. The returned value owns the
    /// outer editing state and saved input queues; it can start a nested
    /// event-loop read on the same editor, or let the host run another
    /// terminal interaction such as an external program. If a nested read is
    /// started, finish or drop it before calling [`SuspendedReadLine::resume`];
    /// otherwise resume after the host action completes. Editor-level
    /// persistent memories are saved before a nested session starts so both
    /// reads share them. The outer key and line deadlines and idle interval
    /// continue to elapse while suspended, but no outer hooks run until the
    /// read is driven again after resuming. Dropping the suspended value
    /// cancels the outer read.
    pub fn suspend(mut self) -> Result<SuspendedReadLine<'a, T, H>, ReadlineError> {
        let mut active = self.take_active()?;
        active.cleanup.suspend()?;
        active
            .cleanup
            .editor
            .move_below_rendered_line(&mut active.state)?;
        active.cleanup.editor.terminal.flush()?;
        active.cleanup.editor.save_persistent_state(&active.state);
        let editor = &mut *active.cleanup.editor;
        let current_keymap = editor.keymap.current().clone();
        let editing_mode = editor.variables.get("editing-mode").cloned();
        let pending_input = Some(std::mem::take(&mut editor.pending_input));
        let pending_events = Some(std::mem::take(&mut editor.pending_events));
        let pending_macro_replay = Some(std::mem::take(&mut editor.pending_macro_replay));
        let pending_initial_line = editor.pending_initial_line.take();
        let history_cursor = Some(editor.history.cursor_state());
        Ok(SuspendedReadLine {
            active: Some(active),
            current_keymap,
            editing_mode,
            pending_input,
            pending_events,
            pending_macro_replay,
            pending_initial_line,
            history_cursor,
        })
    }

    /// Inspect the current line, editing state, and raw key sequences without
    /// changing the read.
    ///
    /// The snapshot reflects the current state after startup, processed input,
    /// and successful host edits. Taking a snapshot does not poll the session.
    /// It is `None` after the read ends.
    pub fn snapshot(&self) -> Option<ReadLineSnapshot<'_>> {
        let read = self.active.as_ref()?;
        let editor = &read.cleanup.editor;
        Some(ReadLineSnapshot::new(
            &read.state,
            editor.effective_editing_mode(),
            editor.keymap.current(),
        ))
    }

    /// Checkpoint the active read without consuming it.
    ///
    /// The returned token owns a clone of the read's full semantic editor
    /// state plus the active keymap, the effective `editing-mode` setting, and
    /// the history cursor. It is tied to this editor and this active read
    /// generation, including across [`Self::suspend`] and
    /// [`SuspendedReadLine::resume`]: the generation travels with the
    /// suspended read, so a token saved before suspension still matches after
    /// resuming. Saving does not consume input, run hooks, or change the
    /// display; it fails only if the read has already ended.
    ///
    /// The checkpoint deliberately excludes host input and event queues,
    /// macro replay, the pending initial line, active deadlines, terminal
    /// modes, and screen geometry. [`SuspendedReadLine`] remains the sole
    /// owner of those: suspend saves and resume restores the queued bytes,
    /// events, replay, and initial line while deadlines keep elapsing and
    /// terminal and screen state stay with the suspended read.
    pub fn save_state(&self) -> Result<SavedReadLineState, ReadlineError> {
        let read = self
            .active
            .as_ref()
            .ok_or_else(|| io::Error::other("line read session has ended"))?;
        let editor = &read.cleanup.editor;
        Ok(SavedReadLineState {
            state: read.state.clone(),
            keymap: editor.keymap.current().clone(),
            editing_mode: editor.variables.get("editing-mode").cloned(),
            history_cursor: editor.history.cursor_state(),
            editor_id: editor.editor_id,
            read_id: read.read_id,
        })
    }

    /// Restore a checkpoint saved from this editor and active read.
    ///
    /// The token is single-use and is consumed whether restoration succeeds or
    /// fails. A token from another editor or read, or any call after this read
    /// ended, fails before mutating editor state and leaves the session
    /// active (or ended, if it already was). On success this replaces the
    /// saved editor state, keymap and `editing-mode` setting, and history
    /// cursor (adjusting saved indexes if older history entries were removed),
    /// syncs the editor's persistent kill, macro, and search memories from the
    /// restored state, erases the current display frame using its rendered
    /// geometry, and redraws editor-owned output. It preserves the current host
    /// queues, deadlines, terminal modes, and screen-size state: pending
    /// input/events, macro replay, the initial line, key/line deadlines,
    /// raw-mode ownership, `screen_size_override`, and the cached terminal
    /// size stay with the active read, so a
    /// `save` → `suspend` → nested read → `resume` → `restore` sequence keeps
    /// suspension's queued order while the token restores the outer line.
    /// A terminal I/O failure while clearing or redrawing ends the session and
    /// existing cleanup restores terminal state, as with other display methods.
    pub fn restore_state(&mut self, token: SavedReadLineState) -> Result<(), ReadlineError> {
        let (editor_id, read_id) = match self.active.as_ref() {
            Some(read) => (read.cleanup.editor.editor_id, read.read_id),
            None => return Err(io::Error::other("line read session has ended").into()),
        };
        if token.editor_id != editor_id || token.read_id != read_id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "saved readline state does not match this read",
            )
            .into());
        }
        let mut read = self.take_active()?;
        let preserved_terminal_size = read.state.display.last_terminal_size;
        read.cleanup
            .editor
            .clear_current_display_frame(&mut read.state)?;
        read.state = EditorState {
            event_interval: read.state.event_interval,
            read_deadline: read.state.read_deadline,
            ..token.state
        };
        read.state.display.rendered_rows = 0;
        read.state.display.rendered_cursor_row = 0;
        read.state.display.has_rendered_frame = false;
        read.state.display.last_terminal_size = preserved_terminal_size;
        read.cleanup.editor.keymap.set_current(token.keymap);
        if let Some(editing_mode) = token.editing_mode {
            read.cleanup
                .editor
                .variables
                .insert("editing-mode".to_owned(), editing_mode);
        } else {
            read.cleanup.editor.variables.remove("editing-mode");
        }
        let removed = read
            .cleanup
            .editor
            .history
            .restore_cursor_state(token.history_cursor);
        read.state.shift_history_indices(removed);
        read.cleanup.editor.save_persistent_state(&read.state);
        read.cleanup.editor.render_session_frame(&mut read.state)?;
        self.active = Some(read);
        Ok(())
    }

    /// Apply runtime configuration changes to this active read and redraw it.
    ///
    /// This does not expose the full editor or terminal. The closure can change
    /// bindings, variables, inputrc, the application name, active keymap,
    /// persistent read timeout, and redisplay callback; history-size changes
    /// preserve the current history selection. Persistent timeout changes only
    /// affect later reads; the active read keeps its deadline (use
    /// [`Self::set_deadline`] to change it). Pending input and the edit line
    /// remain intact. Any inputrc diagnostics are reported before the redraw.
    /// An I/O error ends the read.
    ///
    /// The closure's return value is returned unchanged inside the outer
    /// `Result`, which reports an ended session or terminal error.
    pub fn with_configuration<R>(
        &mut self,
        configure: impl FnOnce(&mut ActiveReadConfiguration<'_>) -> R,
    ) -> Result<R, ReadlineError> {
        let mut read = self.take_active()?;
        let history_before = (
            read.cleanup.editor.history.len(),
            read.cleanup.editor.variables.history_size_limit(),
        );
        let result = {
            let mut configuration = read.cleanup.editor.active_read_configuration(&read.state);
            configure(&mut configuration)
        };
        read.cleanup
            .editor
            .finish_active_configuration(&mut read.state, history_before)?;
        read.cleanup.editor.render_session_frame(&mut read.state)?;
        self.active = Some(read);
        Ok(result)
    }

    /// Replace the prompt for this active read and redraw it through the editor.
    ///
    /// This does not consume host input or run hooks. It preserves the line,
    /// point, mark, undo and history state, partial input and its deadline,
    /// completion state, and queued events. Transient editor prompts, such as a
    /// completion question, remain visible until dismissed; subsequent normal
    /// redisplay uses the replacement prompt. The existing [`Prompt`] marker
    /// and escape rules apply to the supplied value.
    ///
    /// Success leaves the session active. An I/O error ends the session and
    /// triggers terminal cleanup. Calls after the read ends fail without output.
    pub fn set_prompt(&mut self, prompt: Prompt) -> Result<(), ReadlineError> {
        let mut read = self.take_active()?;
        read.state.prompt = prompt;
        read.cleanup.editor.render(&mut read.state)?;
        self.active = Some(read);
        Ok(())
    }

    /// Save an owned copy of this read's application prompt.
    ///
    /// The returned token does not borrow the session, so the host can keep it
    /// while suspending this read or running a nested interaction. It captures
    /// only the prompt, not transient messages or other editor state.
    pub fn save_prompt(&self) -> Result<SavedPrompt, ReadlineError> {
        let read = self
            .active
            .as_ref()
            .ok_or_else(|| io::Error::other("line read session has ended"))?;
        Ok(SavedPrompt::capture(&read.state.prompt))
    }

    /// Restore an owned prompt snapshot and redraw the active read.
    ///
    /// Any application message remains visible until [`Self::clear_message`].
    pub fn restore_prompt(&mut self, prompt: SavedPrompt) -> Result<(), ReadlineError> {
        self.set_prompt(prompt.into_prompt())
    }

    /// Display a temporary UTF-8 application message in place of the prompt.
    /// The edit line and byte point remain unchanged; call
    /// [`Self::clear_message`] to reveal the current application prompt again.
    pub fn set_message(&mut self, text: &str) -> Result<(), ReadlineError> {
        let mut read = self.take_active()?;
        read.cleanup
            .editor
            .set_application_message(&mut read.state, text)?;
        self.active = Some(read);
        Ok(())
    }

    /// Clear the temporary application message, if any, and redraw the current prompt.
    pub fn clear_message(&mut self) -> Result<(), ReadlineError> {
        let mut read = self.take_active()?;
        read.cleanup
            .editor
            .clear_application_message(&mut read.state)?;
        self.active = Some(read);
        Ok(())
    }

    /// Set the raw line bytes, byte point, and/or mark, and redraw synchronously.
    /// A change to the line is a separate undo group. See [`Self::apply_edit_group`]
    /// for effects on pending input and display. An all-default edit does nothing.
    pub fn apply_edit(&mut self, edit: Edit) -> Result<(), ReadlineError> {
        self.apply_edit_group([edit])
    }

    /// Ignore all-default edits, then apply the rest in order and redraw
    /// synchronously. One undo reverses the
    /// group's net line change, separately from other edits. An empty group
    /// does nothing; a group with no text diff adds no undo record.
    /// A nonempty group ends yank-pop and history argument cycling.
    ///
    /// This does not consume host input or run hooks. It dismisses completion
    /// confirmation as `n` or a pager as `q`, discards saved completion state,
    /// and cancels partial key sequences and searches. It clears vi replace
    /// backspace history tied to the previous buffer, while preserving replace
    /// mode. An application command waiting for a key sees the edited state
    /// when it resumes; an operation chain suspended by completion paging is
    /// canceled. If this interrupts [`Hooks::pre_prompt`], the next poll or
    /// feed runs [`Hooks::pre_input`] once on the edited draft before checking
    /// the byte cutoff, processing input or running an idle hook.
    /// An in-progress bracketed paste keeps its buffered bytes and
    /// finishes at the edited point.
    ///
    /// Success leaves the session active. An I/O error ends the session and
    /// triggers terminal cleanup. Calls after the read ends fail without output.
    pub fn apply_edit_group(
        &mut self,
        edits: impl IntoIterator<Item = Edit>,
    ) -> Result<(), ReadlineError> {
        let mut read = self.take_active()?;
        let mut edits = edits.into_iter().filter(Edit::is_explicit).peekable();
        if edits.peek().is_none() {
            self.active = Some(read);
            return Ok(());
        }
        let editor = &mut *read.cleanup.editor;
        let state = &mut read.state;
        editor.dismiss_pending_completion(state)?;
        // Drop the suspended operations, not the next startup stage.
        read.pre_input_due |= matches!(
            state.input.completion_continuation,
            Some(CompletionContinuation::Hook(HookFrame {
                stage: HookStage::PrePrompt { .. },
                ..
            }))
        );
        state.cancel_pending_command();
        read.pending_key_timeout = None;

        crate::command::apply_edit_group(state, edits);
        state.after_external_edit();
        editor.render(state)?;
        self.active = Some(read);
        Ok(())
    }

    /// Register one validated, editor-owned inverse edit for the next undo.
    ///
    /// `removed` must match the current line at `start`; the call validates
    /// immediately, leaves the line, point, and terminal output unchanged,
    /// commits pending undo, and appends one undo boundary on success. The
    /// next undo replaces the matched `removed` bytes with `restored` using
    /// the existing point behavior and consumes exactly one record. Returns
    /// `Ok(true)` on success and `Ok(false)` when the range is out of
    /// bounds, `removed` mismatches the line, or both slices are empty;
    /// rejection changes no undo state. Calls after the read ends fail.
    pub fn register_undo_edit(
        &mut self,
        start: usize,
        removed: &[u8],
        restored: &[u8],
    ) -> Result<bool, ReadlineError> {
        let mut read = self.take_active()?;
        let registered = read.state.register_undo_edit(start, removed, restored);
        self.active = Some(read);
        Ok(registered)
    }

    /// Set the dimensions used by this active read and subsequent reads.
    /// This changes editor layout only; it does not resize the host terminal.
    /// Zero dimensions are normalized independently to editor defaults.
    pub fn set_screen_size(&mut self, size: TerminalSize) -> Result<TerminalSize, ReadlineError> {
        let mut read = self.take_active()?;
        let usable = read
            .cleanup
            .editor
            .update_read_screen_size(&mut read.state, Some(size))?;
        self.active = Some(read);
        Ok(usable)
    }

    /// Remeasure the terminal backend, clear an application size override,
    /// and redraw the active read. Returns the usable dimensions after the
    /// editor's zero-size and wrap-policy normalization. If the backend cannot
    /// report its size, the editor uses 80 columns by 24 rows.
    pub fn resize_terminal(&mut self) -> Result<TerminalSize, ReadlineError> {
        let mut read = self.take_active()?;
        let usable = read
            .cleanup
            .editor
            .update_read_screen_size(&mut read.state, None)?;
        self.active = Some(read);
        Ok(usable)
    }

    /// Clear every visible row occupied by the prompt and edit line without
    /// changing the buffer. The active read remains pending, so the host can
    /// write its own terminal output before requesting a redraw.
    ///
    /// An I/O error ends the session and triggers terminal cleanup. Calls
    /// after the read ends fail without output.
    pub fn clear_visible_line(&mut self) -> Result<(), ReadlineError> {
        let mut read = self.take_active()?;
        read.cleanup.editor.erase_rendered_line(&mut read.state)?;
        self.active = Some(read);
        Ok(())
    }

    /// Reset display geometry after host output has advanced the terminal to
    /// a new empty line. This emits no output; use it after writing outside the
    /// editor and before a subsequent redraw.
    pub fn on_new_line(&mut self) -> Result<(), ReadlineError> {
        let mut read = self.take_active()?;
        Editor::<T>::reset_display_frame(&mut read.state);
        self.active = Some(read);
        Ok(())
    }

    /// Redraw the current prompt and edit line through the configured backend.
    /// This also restores any completion confirmation or the current page and
    /// pager prompt, without changing the line buffer or input state.
    ///
    /// An I/O error ends the session and triggers terminal cleanup. Calls
    /// after the read ends fail without output.
    pub fn force_display_update(&mut self) -> Result<(), ReadlineError> {
        let mut read = self.take_active()?;
        read.cleanup.editor.render_session_frame(&mut read.state)?;
        self.active = Some(read);
        Ok(())
    }

    /// Emit CRLF and start a fresh display frame without changing the edit
    /// buffer. This is useful before host output that should begin on a new row.
    ///
    /// An I/O error ends the session and triggers terminal cleanup. Calls
    /// after the read ends fail without output.
    pub fn crlf(&mut self) -> Result<(), ReadlineError> {
        let mut read = self.take_active()?;
        read.cleanup.editor.end_display_output(&mut read.state)?;
        self.active = Some(read);
        Ok(())
    }

    /// Synchronously post UTF-8 text below the rendered line, append `\r\n`,
    /// and redraw the prompt and buffer at the same editing position.
    /// Use `\r\n` for internal line breaks and omit cursor-moving controls
    /// and the final newline. While completion awaits an answer, its question
    /// or pager prompt is restored as the active display.
    ///
    /// This does not advance input or change history, mark, or key deadlines.
    /// An I/O error ends the session and triggers terminal cleanup. Calling
    /// this method after the session ends returns an error without writing.
    pub fn write_message(&mut self, text: &str) -> Result<(), ReadlineError> {
        let mut read = self.take_active()?;
        read.cleanup
            .editor
            .write_session_message(&mut read.state, text)?;
        self.active = Some(read);
        Ok(())
    }

    /// Advance the read with one host-supplied event, without waiting for input.
    ///
    /// Checks queued work and hook signals first. If that completes the read,
    /// input bytes, resize, signal, or EOF from `event` are kept for the next
    /// read; wakeups and expired timers are session-local. Feeding
    /// [`TerminalEvent::Timeout`] or [`TerminalEvent::Wakeup`] is equivalent
    /// to polling: neither expires a timer before its deadline. Feed ready
    /// input and signals before polling for the idle callback.
    ///
    /// `Ready` or an error ends the session and restores terminal modes. A
    /// subsequent call to `feed` or `poll` returns an error.
    pub fn feed(
        &mut self,
        event: TerminalEvent,
        hooks: &mut impl Hooks,
    ) -> Result<Poll<ReadlineResult>, ReadlineError> {
        self.advance(Some(event), hooks)
    }

    /// Check hook signals, queued input, and deadlines without asking the
    /// terminal backend for input. If still pending, run the idle callback
    /// only if due. See [`Self::feed`] for result and cleanup semantics.
    pub fn poll(&mut self, hooks: &mut impl Hooks) -> Result<Poll<ReadlineResult>, ReadlineError> {
        self.advance(None, hooks)
    }

    /// Accept the current buffer as raw bytes without dispatching a key.
    ///
    /// Unlike [`Self::feed`] or [`Self::poll`], this does not run hooks, check
    /// deadlines, or process queued input. Queued input and events remain for
    /// the next read. Normal acceptance dismisses any pending completion prompt,
    /// finalizes the display, and applies the editor's history policy. A pending
    /// interruption takes precedence and returns [`ReadlineResult::Interrupted`].
    ///
    /// This ends the session and restores terminal modes, including on a
    /// terminal I/O failure. Calling it after the session ends returns an error.
    pub fn accept_line(&mut self) -> Result<ReadlineResult, ReadlineError> {
        let mut read = self.take_active()?;
        let result = read.accept_line()?;
        read.finish(result, &mut ())
    }

    /// Name of the application command waiting for one raw byte or EOF, if any.
    /// Feed the usual input events; no separate terminal read is needed.
    pub fn pending_command_key_request(&self) -> Option<&str> {
        let request = self.active.as_ref()?.state.input.command_key.as_ref()?;
        Some(&request.command)
    }

    /// Time until the earliest key-sequence, line, or idle callback deadline.
    ///
    /// Schedule a call to [`Self::poll`] when this expires (`Duration::ZERO`
    /// means it is already due), then recompute the wait. A line deadline
    /// returns [`ReadlineResult::TimedOut`]; a key-sequence deadline dispatches
    /// fallback; an idle deadline calls [`Hooks::event_hook`], which can accept. Returns
    /// zero for deferred pre-input, macro replay, input or events, and `None` when nothing is due
    /// and no timer is active.
    pub fn next_timeout(&self) -> Option<Duration> {
        let read = self.active.as_ref()?;
        let editor = &read.cleanup.editor;
        if read.pre_input_due
            || !editor.pending_macro_replay.is_empty()
            || !editor.pending_input.bytes.is_empty()
            || !editor.pending_events.is_empty()
        {
            return Some(Duration::ZERO);
        }
        let now = Instant::now();
        let key_timeout = read.remaining_key_timeout(now);
        let line_timeout = read
            .state
            .read_deadline
            .map(|deadline| deadline.saturating_duration_since(now));
        earlier_timeout(
            earlier_timeout(key_timeout, line_timeout),
            read.remaining_event_timeout(|| now),
        )
    }

    /// Set or clear this active read's absolute deadline.
    ///
    /// The deadline does not move as input arrives. When it is due, the next
    /// call to [`Self::poll`] or [`Self::feed`] returns
    /// [`ReadlineResult::TimedOut`] before processing a supplied input event.
    /// The session ends on a clean row below the rendered display without
    /// accepting the line or adding it to history; non-advisory events supplied
    /// with that call are kept for the next read.
    /// Use [`Self::next_timeout`] to schedule the poll. This is separate from
    /// the partial-key timeout and applies to host-driven sessions. For a
    /// blocking read, use [`Editor::read_line_with_timeout`] with a relative
    /// timeout. Passing `None` clears this session's deadline.
    pub fn set_deadline(&mut self, deadline: Option<Instant>) -> Result<(), ReadlineError> {
        let mut read = self.take_active()?;
        read.state.read_deadline = deadline;
        self.active = Some(read);
        Ok(())
    }

    /// Set or replace the active per-read raw-byte cutoff with bytewise semantics.
    ///
    /// This is the host-session counterpart to
    /// [`crate::CommandEditor::set_exact_byte_count_limit`]: it sets the same
    /// `Bytewise` limit used by `start_read_line_with_exact_byte_count`, so
    /// default multibyte self-inserts dispatch one byte at a time and the count
    /// can stop inside a character. If no application-command operations are
    /// suspended, a lowered limit already reached by the current line is
    /// checked before new host input: the next `poll` or `feed` checks the
    /// cutoff before dispatching queued or supplied events, keeping a supplied
    /// event for the next read. If a command is suspended on a requested key or
    /// paged completion, a host update defers automatic acceptance until that
    /// continuation and its queued operations finish; the new cutoff is checked
    /// afterward. This does not change
    /// `*_with_byte_count` threshold semantics for reads that never update the
    /// limit.
    pub fn set_exact_byte_count_limit(
        &mut self,
        byte_count: NonZeroUsize,
    ) -> Result<(), ReadlineError> {
        let mut read = self.take_active()?;
        read.state.set_exact_byte_count_limit(byte_count);
        self.active = Some(read);
        Ok(())
    }

    /// Set or replace the active per-read character cutoff with whole-character semantics.
    ///
    /// This is the host-session counterpart to
    /// [`crate::CommandEditor::set_exact_char_count_limit`]: it sets the same
    /// `Characterwise` limit used by `start_read_line_with_char_count`, so
    /// default multibyte self-inserts dispatch as whole characters. The
    /// counting unit is characters of the line buffer: each valid UTF-8 scalar
    /// counts as one, each invalid byte counts as one, and an incomplete
    /// trailing sequence counts as one character. If no application-command
    /// operations are suspended, a lowered limit already reached by the current
    /// line is checked before new host input: the next `poll` or `feed` checks
    /// the cutoff before dispatching queued or supplied events, keeping a supplied
    /// event for the next read. If a command is suspended on a requested key or
    /// paged completion, a host update defers automatic acceptance until that
    /// continuation and its queued operations finish; the new cutoff is checked
    /// afterward. This does not change
    /// `*_with_byte_count` threshold semantics for reads that never update the
    /// limit.
    pub fn set_exact_char_count_limit(
        &mut self,
        char_count: NonZeroUsize,
    ) -> Result<(), ReadlineError> {
        let mut read = self.take_active()?;
        read.state.set_exact_char_count_limit(char_count);
        self.active = Some(read);
        Ok(())
    }

    fn take_active(&mut self) -> Result<ActiveRead<'a, T, H>, ReadlineError> {
        // Own the guard during calls into the backend and hooks so cleanup
        // also runs if a caller catches an unwind and keeps the session.
        self.active
            .take()
            .ok_or_else(|| io::Error::other("line read session has ended").into())
    }

    fn advance(
        &mut self,
        event: Option<TerminalEvent>,
        hooks: &mut impl Hooks,
    ) -> Result<Poll<ReadlineResult>, ReadlineError> {
        let mut read = self.take_active()?;
        let event =
            event.filter(|event| !matches!(event, TerminalEvent::Timeout | TerminalEvent::Wakeup));
        let result = match read.prepare(hooks, &mut Instant::now)? {
            ControlFlow::Break(result) => {
                if let Some(event) = event {
                    read.cleanup
                        .editor
                        .pending_events
                        .push_back(PendingEvent::Deferred(event));
                }
                Some(result)
            }
            ControlFlow::Continue(_) => match event {
                None => match read.run_event_hook_if_due(hooks, &mut Instant::now)? {
                    ControlFlow::Break(result) => Some(result),
                    // Drain idle input without running another tick in this poll.
                    ControlFlow::Continue(true)
                        if !read.cleanup.editor.pending_events.is_empty() =>
                    {
                        read.prepare(hooks, &mut Instant::now)?.break_value()
                    }
                    ControlFlow::Continue(_) => None,
                },
                Some(event) => match read.process(Ok(event), hooks, &mut Instant::now)? {
                    Poll::Ready(result) => Some(result),
                    Poll::Pending => read.finish_if_auto_accept_ready()?,
                },
            },
        };
        if let Some(result) = result {
            read.finish(result, hooks).map(Poll::Ready)
        } else {
            read.schedule_event(Instant::now);
            self.active = Some(read);
            Ok(Poll::Pending)
        }
    }
}

impl<T: TerminalIo, H: HistoryBackend> Drop for ReadLineSession<'_, T, H> {
    fn drop(&mut self) {
        let Some(active) = self.active.as_mut() else {
            return;
        };
        if active.cleanup.armed {
            let _ = active
                .cleanup
                .editor
                .move_below_rendered_line(&mut active.state);
            let _ = active.cleanup.editor.terminal.flush();
        }
    }
}

impl<'a, T: TerminalIo, H: HistoryBackend> SuspendedReadLine<'a, T, H> {
    /// Start a nested host-driven read on the same editor.
    ///
    /// Drop or complete the returned session before resuming the outer read.
    pub fn start_nested_read_line(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
    ) -> Result<ReadLineSession<'_, T, H>, ReadlineError> {
        let active = self
            .active
            .as_mut()
            .ok_or_else(|| io::Error::other("suspended read has ended"))?;
        active.cleanup.editor.start_read_line(prompt, hooks)
    }

    /// Start a nested read when the caller has already displayed the prompt.
    /// Display `prompt.visible_bytes()` (or `prompt.visible()` for UTF-8 prompts) before the call and pass that same prompt.
    /// The nested editor retains it for later redraw and owns subsequent output.
    pub fn start_nested_read_line_already_prompted(
        &mut self,
        prompt: Prompt,
        hooks: &mut impl Hooks,
    ) -> Result<ReadLineSession<'_, T, H>, ReadlineError> {
        let active = self
            .active
            .as_mut()
            .ok_or_else(|| io::Error::other("suspended read has ended"))?;
        active
            .cleanup
            .editor
            .start_read_line_already_prompted(prompt, hooks)
    }

    /// Start a nested event-loop read with the same per-read raw-byte count
    /// accepted by [`Editor::start_read_line_with_byte_count`].
    pub fn start_nested_read_line_with_byte_count(
        &mut self,
        prompt: Prompt,
        byte_count: NonZeroUsize,
        hooks: &mut impl Hooks,
    ) -> Result<ReadLineSession<'_, T, H>, ReadlineError> {
        let active = self
            .active
            .as_mut()
            .ok_or_else(|| io::Error::other("suspended read has ended"))?;
        active
            .cleanup
            .editor
            .start_read_line_with_byte_count(prompt, byte_count, hooks)
    }

    /// Start a nested read with the bytewise raw-buffer cutoff; see
    /// [`Editor::read_line_with_exact_byte_count`] for its semantics.
    pub fn start_nested_read_line_with_exact_byte_count(
        &mut self,
        prompt: Prompt,
        byte_count: NonZeroUsize,
        hooks: &mut impl Hooks,
    ) -> Result<ReadLineSession<'_, T, H>, ReadlineError> {
        let active = self
            .active
            .as_mut()
            .ok_or_else(|| io::Error::other("suspended read has ended"))?;
        active
            .cleanup
            .editor
            .start_read_line_with_exact_byte_count(prompt, byte_count, hooks)
    }

    /// Resume and redraw the outer read after the host-side action and any
    /// nested session end, including any active completion confirmation or
    /// pager prompt without advancing it.
    pub fn resume(mut self) -> Result<ReadLineSession<'a, T, H>, ReadlineError> {
        let active = self
            .active
            .as_mut()
            .ok_or_else(|| io::Error::other("suspended read has ended"))?;
        Self::restore_queued_state(
            active,
            &mut self.pending_input,
            &mut self.pending_events,
            &mut self.pending_macro_replay,
            &mut self.pending_initial_line,
        );
        {
            let editor = &mut *active.cleanup.editor;
            editor.keymap.set_current(self.current_keymap.clone());
            if let Some(editing_mode) = self.editing_mode.take() {
                editor
                    .variables
                    .insert("editing-mode".to_owned(), editing_mode);
            }
            if let Some(history_cursor) = self.history_cursor.take() {
                let removed = editor.history.restore_cursor_state(history_cursor);
                active.state.shift_history_indices(removed);
            }
            editor.restore_persistent_state(&mut active.state);
            active.state.display.rendered_rows = 0;
            active.state.display.rendered_cursor_row = 0;
            active.state.display.has_rendered_frame = false;
            active.state.display.last_terminal_size = None;
        }
        active.cleanup.resume()?;
        active
            .cleanup
            .editor
            .render_session_frame(&mut active.state)?;
        Ok(ReadLineSession {
            active: self.active.take(),
        })
    }

    fn restore_queued_state(
        active: &mut ActiveRead<'a, T, H>,
        pending_input: &mut Option<PendingInput>,
        pending_events: &mut Option<VecDeque<PendingEvent>>,
        pending_macro_replay: &mut Option<Vec<u8>>,
        pending_initial_line: &mut Option<Vec<u8>>,
    ) {
        let editor = &mut *active.cleanup.editor;
        if let Some(mut saved) = pending_input.take() {
            if saved.stuffed_prefix == saved.bytes.len() {
                // The outer queue was entirely stuffed, so nested stuffed
                // bytes stay a stuffed prefix after it in FIFO order.
                let nested = editor
                    .pending_input
                    .stuffed_prefix
                    .min(editor.pending_input.bytes.len());
                saved.bytes.append(&mut editor.pending_input.bytes);
                saved.stuffed_prefix += nested;
            } else {
                // A terminal tail splits the queues, so the flat prefix cannot
                // also cover nested stuffed bytes; keep the outer origin only.
                saved.bytes.append(&mut editor.pending_input.bytes);
            }
            editor.pending_input = saved;
        }
        if let Some(mut saved) = pending_events.take() {
            saved.append(&mut editor.pending_events);
            editor.pending_events = saved;
        }
        if let Some(mut saved) = pending_macro_replay.take() {
            saved.extend(std::mem::take(&mut editor.pending_macro_replay));
            editor.pending_macro_replay = saved;
        }
        if let Some(saved) = pending_initial_line.take() {
            editor.pending_initial_line = Some(saved);
        }
    }
}

impl<T: TerminalIo, H: HistoryBackend> Drop for SuspendedReadLine<'_, T, H> {
    fn drop(&mut self) {
        if let Some(active) = self.active.as_mut() {
            Self::restore_queued_state(
                active,
                &mut self.pending_input,
                &mut self.pending_events,
                &mut self.pending_macro_replay,
                &mut self.pending_initial_line,
            );
        }
    }
}

struct ReadCleanup<'a, T: TerminalIo, H: HistoryBackend> {
    editor: &'a mut Editor<T, H>,
    armed: bool,
}

impl<T: TerminalIo, H: HistoryBackend> ReadCleanup<'_, T, H> {
    fn suspend(&mut self) -> Result<(), ReadlineError> {
        self.editor.cleanup_after_signal()?;
        self.armed = false;
        Ok(())
    }

    fn resume(&mut self) -> Result<(), ReadlineError> {
        self.armed = true;
        self.editor.reset_after_signal()?;
        Ok(())
    }

    fn finish(mut self) -> Result<(), ReadlineError> {
        self.armed = false;
        self.editor.cleanup_after_signal()
    }
}

impl<T: TerminalIo, H: HistoryBackend> Drop for ReadCleanup<'_, T, H> {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.editor.cleanup_after_signal();
        }
    }
}

fn apply_terminal_resize<T: TerminalIo, H: HistoryBackend>(
    editor: &mut Editor<T, H>,
    state: &mut EditorState,
    size: TerminalSize,
) -> Result<(), ReadlineError> {
    editor.screen_size_override = None;
    state.display.last_terminal_size = Some(size);
    Ok(editor.render(state)?)
}

fn earlier_timeout(first: Option<Duration>, second: Option<Duration>) -> Option<Duration> {
    match (first, second) {
        (Some(first), Some(second)) => Some(first.min(second)),
        (Some(timeout), None) | (None, Some(timeout)) => Some(timeout),
        (None, None) => None,
    }
}

struct ActiveRead<'a, T: TerminalIo, H: HistoryBackend> {
    cleanup: ReadCleanup<'a, T, H>,
    state: EditorState,
    pre_input_due: bool,
    pending_key_timeout: Option<(Instant, Duration)>,
    event_tick: Option<(Instant, Duration)>,
    read_id: u64,
}

impl<T: TerminalIo, H: HistoryBackend> ActiveRead<'_, T, H> {
    fn finish(
        mut self,
        result: ReadlineResult,
        hooks: &mut impl Hooks,
    ) -> Result<ReadlineResult, ReadlineError> {
        if result == ReadlineResult::TimedOut {
            // Suppress completion listing display for this replay only: a queued
            // listing would suspend for an answer the timed-out read never
            // collects. Invoked completion commands still dispatch and generate.
            self.state.input.read_deadline_hook = true;
            let hook_result = self.cleanup.editor.run_editor_hook(
                &mut self.state,
                HookStage::Active,
                hooks,
                |h, e| h.timeout_event_hook(TimeoutEvent::ReadDeadline, e),
            );
            self.state.input.read_deadline_hook = false;
            hook_result?;
            self.end_display()?;
        }
        self.cleanup.finish()?;
        Ok(result)
    }

    fn end_display(&mut self) -> Result<(), ReadlineError> {
        self.cleanup
            .editor
            .move_below_rendered_line(&mut self.state)?;
        self.cleanup.editor.terminal.flush()?;
        Ok(())
    }

    fn schedule_event(&mut self, now: impl FnOnce() -> Instant) {
        let interval = self.state.event_interval.flatten();
        if self.event_tick.map(|(_, duration)| duration) != interval {
            self.event_tick = interval.map(|duration| (now(), duration));
        }
    }

    fn remaining_event_timeout(&self, now: impl FnOnce() -> Instant) -> Option<Duration> {
        self.event_tick.map(|(started, interval)| {
            interval.saturating_sub(now().saturating_duration_since(started))
        })
    }

    fn run_event_hook_if_due(
        &mut self,
        hooks: &mut impl Hooks,
        now: &mut impl FnMut() -> Instant,
    ) -> Result<ControlFlow<ReadlineResult, bool>, ReadlineError> {
        if self.remaining_event_timeout(&mut *now) == Some(Duration::ZERO) {
            let editor = &mut *self.cleanup.editor;
            let (batch, ()) = editor
                .collect_editor_hook(&mut self.state, HookStage::Active, |e| hooks.event_hook(e));
            self.event_tick = self
                .state
                .event_interval
                .flatten()
                .map(|interval| (now(), interval));
            let accept = batch.accept;
            editor.replay_editor_hook(&mut self.state, batch, hooks)?;
            if accept && self.state.completion.display.is_some() {
                self.state.input.idle_accept = true;
            }
            if (accept && !self.state.input.idle_accept) || self.state.auto_accept_ready() {
                return self.accept_line().map(ControlFlow::Break);
            }
            return Ok(ControlFlow::Continue(true));
        }
        Ok(ControlFlow::Continue(false))
    }

    fn remaining_key_timeout(&self, now: Instant) -> Option<Duration> {
        if self.state.completion.display.is_some()
            || self.state.input.command_key.is_some()
            || self.state.input.pending_key.is_empty()
        {
            return None;
        }
        self.pending_key_timeout.map(|(started, timeout)| {
            timeout.saturating_sub(now.saturating_duration_since(started))
        })
    }

    fn reset_key_timeout(&mut self, now: &mut impl FnMut() -> Instant) {
        self.pending_key_timeout =
            if self.state.input.pending_key.is_empty() || self.state.input.command_key.is_some() {
                None
            } else {
                self.cleanup
                    .editor
                    .keyseq_timeout()
                    .map(|timeout| (now(), timeout))
            };
    }

    fn deadline_due(&self, now: &mut impl FnMut() -> Instant) -> bool {
        self.state
            .read_deadline
            .is_some_and(|deadline| now() >= deadline)
    }

    // Advance work that does not require new terminal input. The blocking
    // driver also uses the returned wait to periodically check signal hooks.
    fn prepare(
        &mut self,
        hooks: &mut impl Hooks,
        now: &mut impl FnMut() -> Instant,
    ) -> Result<ControlFlow<ReadlineResult, Option<Duration>>, ReadlineError> {
        if self.deadline_due(now) {
            return Ok(ControlFlow::Break(ReadlineResult::TimedOut));
        }
        if std::mem::take(&mut self.pre_input_due) {
            self.cleanup.editor.run_editor_hook(
                &mut self.state,
                HookStage::PreInput,
                hooks,
                |h, e| h.pre_input(e),
            )?;
        }
        if let Some(result) = self.finish_if_auto_accept_ready()? {
            return Ok(ControlFlow::Break(result));
        }
        let editor = &mut *self.cleanup.editor;
        if !editor.pending_macro_replay.is_empty() {
            let remaining = std::mem::take(&mut editor.pending_macro_replay);
            let outcome = editor.replay_macro_bytes(&mut self.state, &remaining, hooks)?;
            if let Poll::Ready(result) = self.finish_if_done(outcome)? {
                return Ok(ControlFlow::Break(result));
            }
            self.cleanup.editor.render(&mut self.state)?;
            self.reset_key_timeout(now);
        }
        loop {
            if self.deadline_due(now) {
                return Ok(ControlFlow::Break(ReadlineResult::TimedOut));
            }
            if let Some(result) = self.finish_if_auto_accept_ready()? {
                return Ok(ControlFlow::Break(result));
            }
            // Active-stage collection, like the signal-event hook: queued
            // edits redraw before the loop waits again or handles the
            // returned signal, unlike completion-owned frames. A replay
            // error is deferred until after the reported signal is handled
            // so it cannot suppress mode restoration or redelivery.
            let (batch, signal) = {
                let editor = &mut *self.cleanup.editor;
                editor.collect_editor_hook(&mut self.state, HookStage::Active, |e| {
                    hooks.check_signals(e)
                })
            };
            let replay = {
                let editor = &mut *self.cleanup.editor;
                editor.replay_editor_hook(&mut self.state, batch, hooks)
            };
            if let Some(signal) = signal {
                let outcome = self.process(Ok(TerminalEvent::Signal(signal)), hooks, now);
                let outcome = outcome?;
                replay?;
                if let Poll::Ready(result) = outcome {
                    return Ok(ControlFlow::Break(result));
                }
                continue;
            }
            replay?;
            if let Some(result) = self.finish_if_auto_accept_ready()? {
                return Ok(ControlFlow::Break(result));
            }

            let editor = &mut *self.cleanup.editor;
            let key_timeout = if self.state.completion.display.is_some() {
                None
            } else if self.state.input.pending_key.is_empty()
                || self.state.input.command_key.is_some()
            {
                self.pending_key_timeout = None;
                editor.keyseq_timeout()
            } else {
                let read_started = now();
                if self.pending_key_timeout.is_none() {
                    self.pending_key_timeout = editor
                        .keyseq_timeout()
                        .map(|timeout| (read_started, timeout));
                }
                self.remaining_key_timeout(read_started)
            };
            let line_timeout = self
                .state
                .read_deadline
                .map(|deadline| deadline.saturating_duration_since(now()));
            if line_timeout == Some(Duration::ZERO) {
                return Ok(ControlFlow::Break(ReadlineResult::TimedOut));
            }
            let timeout = earlier_timeout(key_timeout, line_timeout);
            if key_timeout == Some(Duration::ZERO) {
                if let Poll::Ready(result) = self.expire_key(hooks, now)? {
                    return Ok(ControlFlow::Break(result));
                }
                continue;
            }
            let taken = std::mem::take(&mut self.cleanup.editor.pending_input);
            if !taken.bytes.is_empty() {
                // The unconsumed bytes keep the stuffed origin of the leading
                // part of this batch that dispatch did not consume.
                let stuffed = taken.stuffed_prefix.min(taken.bytes.len());
                let batch = taken.bytes.len();
                let outcome = self.process(Ok(TerminalEvent::Bytes(taken.bytes)), hooks, now)?;
                let pending = &mut self.cleanup.editor.pending_input;
                let unconsumed = pending.bytes.len();
                pending.stuffed_prefix = stuffed.saturating_sub(batch.saturating_sub(unconsumed));
                if let Poll::Ready(result) = outcome {
                    return Ok(ControlFlow::Break(result));
                }
                continue;
            }
            if let Some(event) = self.cleanup.editor.pending_events.pop_front() {
                let (event, stuffed) = match event {
                    PendingEvent::Stuffed(bytes) => (TerminalEvent::Bytes(bytes), true),
                    PendingEvent::Deferred(event) => (event, false),
                };
                let outcome = self.process(Ok(event), hooks, now)?;
                if stuffed {
                    // The whole batch was stuffed and hook/command refills land
                    // in `pending_events`, so every unconsumed byte left in
                    // the drained `pending_input` is still stuffed.
                    let pending = &mut self.cleanup.editor.pending_input;
                    pending.stuffed_prefix = pending.bytes.len();
                }
                if let Poll::Ready(result) = outcome {
                    return Ok(ControlFlow::Break(result));
                }
                continue;
            }
            self.schedule_event(now);
            return Ok(ControlFlow::Continue(timeout));
        }
    }

    fn process(
        &mut self,
        event: io::Result<TerminalEvent>,
        hooks: &mut impl Hooks,
        now: &mut impl FnMut() -> Instant,
    ) -> Result<Poll<ReadlineResult>, ReadlineError> {
        let editor = &mut *self.cleanup.editor;
        let state = &mut self.state;
        let event = match event {
            Ok(event) => event,
            Err(error)
                if state.paste.bracketed_paste && error.kind() != io::ErrorKind::Interrupted =>
            {
                // End the nested paste read and draw the bytes gathered so far.
                editor.finish_bracketed_paste(state);
                editor.render(state)?;
                if error.kind() == io::ErrorKind::UnexpectedEof {
                    return Ok(Poll::Pending);
                }
                return Err(error.into());
            }
            Err(error)
                if error.kind() == io::ErrorKind::UnexpectedEof
                    && state.completion.display.is_none() =>
            {
                TerminalEvent::Eof
            }
            Err(error) => return Err(error.into()),
        };
        match event {
            TerminalEvent::Wakeup | TerminalEvent::Timeout => {}
            TerminalEvent::Resize(size) => apply_terminal_resize(editor, state, size)?,
            TerminalEvent::SignalResize { signal, size } => {
                // The pinned 8.3-p6 probe recorded one hook call for one controlled
                // SIGWINCH. The built-in backend has already chained the saved OS
                // action; notify here before applying the resize, without re-raising
                // the signal or invoking the saved handler a second time.
                let replay = editor.run_editor_hook(state, HookStage::Active, hooks, |h, e| {
                    h.signal_event_hook(signal, e)
                });
                apply_terminal_resize(editor, state, size)?;
                replay?;
            }
            TerminalEvent::Signal(signal) => {
                // The pinned Readline 8.3-p6 probe recorded zero calls during
                // its bounded five-idle-tick SIGINT observation; SIGINT follows
                // the interrupt path without this notification.
                let replay = if is_sigint_signal(signal) {
                    Ok(())
                } else {
                    editor.run_editor_hook(state, HookStage::Active, hooks, |h, e| {
                        h.signal_event_hook(signal, e)
                    })
                };
                // A failed hook redraw must not skip mode restoration or redelivery.
                state.completion.display = None;
                let result = editor.handle_terminal_signal(state, signal)?;
                replay?;
                if let Some(result) = result {
                    editor.save_persistent_state(state);
                    return Ok(Poll::Ready(result));
                }
                if let Some(outcome) = editor.resume_after_completion(state, hooks)? {
                    if state.input.interrupted {
                        editor.save_persistent_state(state);
                        return Ok(Poll::Ready(ReadlineResult::Interrupted));
                    }
                    if !matches!(outcome, EditorOutcome::Continue) {
                        return Ok(Poll::Ready(editor.finish_outcome(state, outcome)?));
                    }
                }
                editor.render(state)?;
            }
            TerminalEvent::Bytes(bytes) if bytes.is_empty() => {}
            TerminalEvent::Bytes(bytes) => {
                editor.run_editor_hook(state, HookStage::Active, hooks, |h, e| {
                    h.input_available_hook(e)
                })?;
                let (outcome, remainder, drawn) =
                    editor.dispatch_input_bytes(state, &bytes, hooks)?;
                // The dispatching context (startup grace or `prepare`) restores
                // the stuffed origin of these bytes from the dispatched batch's
                // leading stuffed portion; hook/command refills during dispatch
                // land in `pending_events`. The key remainder precedes the batch
                // tail, matching batch order.
                editor
                    .pending_input
                    .bytes
                    .append(&mut state.input.key_dispatch_remainder);
                editor.pending_input.bytes.extend(remainder);
                if let Poll::Ready(result) = self.finish_if_done(outcome)? {
                    return Ok(Poll::Ready(result));
                }
                self.reset_key_timeout(now);
                // Unless a key already drew the batch, draw its text now.
                if !drawn || self.state.display.pending_text {
                    self.cleanup.editor.render(&mut self.state)?;
                }
            }
            TerminalEvent::Eof if state.input.command_key.is_some() => {
                let outcome = editor.resume_application_command(state, None, hooks)?;
                let result = self.finish_if_done(outcome)?;
                if result.is_pending() {
                    self.cleanup.editor.render(&mut self.state)?;
                    self.reset_key_timeout(now);
                }
                return Ok(result);
            }
            TerminalEvent::Eof => {
                if state.completion.display.is_some() {
                    return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
                }
                if state.paste.bracketed_paste {
                    editor.finish_bracketed_paste(state);
                    editor.render(state)?;
                }
                // Keep empty stream EOF distinct from an unterminated line.
                let outcome = if state.buffer.as_bytes().is_empty() {
                    EditorOutcome::Eof
                } else {
                    EditorOutcome::Accepted(state.buffer.as_bytes().to_vec())
                };
                return self.finish_if_done(outcome);
            }
        }
        Ok(Poll::Pending)
    }

    fn expire_key(
        &mut self,
        hooks: &mut impl Hooks,
        now: &mut impl FnMut() -> Instant,
    ) -> Result<Poll<ReadlineResult>, ReadlineError> {
        self.pending_key_timeout = None;
        if self.state.input.pending_key.is_empty() {
            return Ok(Poll::Pending);
        }
        let editor = &mut *self.cleanup.editor;
        editor.run_editor_hook(&mut self.state, HookStage::Active, hooks, |h, e| {
            h.timeout_event_hook(TimeoutEvent::KeySequence, e)
        })?;
        let pending = std::mem::take(&mut self.state.input.pending_key);
        let outcome = editor.handle_unbound(&mut self.state, pending.key(), hooks)?;
        // The existing prefix is preserved: the rearmed key was already
        // consumed from an earlier batch without origin tracking, and the
        // deadline-due path never reaches this timeout, so no stuffed
        // adjustment applies here.
        editor
            .pending_input
            .bytes
            .append(&mut self.state.input.key_dispatch_remainder);
        let result = self.finish_if_done(outcome)?;
        if result.is_pending() {
            self.cleanup.editor.render(&mut self.state)?;
            self.reset_key_timeout(now);
        }
        Ok(result)
    }

    fn finish_if_done(
        &mut self,
        outcome: EditorOutcome,
    ) -> Result<Poll<ReadlineResult>, ReadlineError> {
        let editor = &mut *self.cleanup.editor;
        if self.state.input.interrupted {
            editor.save_persistent_state(&self.state);
            return Ok(Poll::Ready(ReadlineResult::Interrupted));
        }
        if self.state.byte_count_reached()
            && matches!(&outcome, EditorOutcome::Accepted(_))
            && (self.state.display.pending_text || self.state.input.changed_display)
        {
            editor.render(&mut self.state)?;
        }
        match outcome {
            EditorOutcome::Continue => Ok(Poll::Pending),
            outcome => editor
                .finish_outcome(&mut self.state, outcome)
                .map(Poll::Ready),
        }
    }

    fn accept_line(&mut self) -> Result<ReadlineResult, ReadlineError> {
        let outcome = EditorOutcome::Accepted(self.state.buffer.as_bytes().to_vec());
        let Poll::Ready(result) = self.finish_if_done(outcome)? else {
            unreachable!("an accepted outcome always finishes the read");
        };
        Ok(result)
    }

    fn finish_if_auto_accept_ready(&mut self) -> Result<Option<ReadlineResult>, ReadlineError> {
        if !self.state.auto_accept_ready() {
            return Ok(None);
        }
        self.accept_line().map(Some)
    }
}
