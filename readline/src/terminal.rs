//! Terminal I/O boundary.
//!
//! Terminfo-provided capabilities remain terminfo-backed where sushline
//! already used them. Cursor movement and clear-to-end operations use fixed
//! ANSI escape sequences. Parameterized terminfo expansion for those helpers is
//! intentionally not part of the terminal backend.
//!
//! The built-in backend supports Unix terminals and modern Windows consoles
//! with VT output. Windows uses native Unicode key records (Ctrl-C is input,
//! not a POSIX signal), and requires console stdin plus the selected display
//! stream rather than pipes. On Unix, a non-terminal standard input (a pipe or
//! a regular file) is read without raw mode or signal handlers, and display
//! output is discarded when neither standard input nor the selected display
//! stream is a terminal. Other targets return `Unsupported` for live terminal
//! operations.

#[cfg(not(windows))]
use std::io::IsTerminal;
#[cfg(not(windows))]
use std::io::Stdout;
use std::io::{self, Write};
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

pub(crate) mod escape;
mod terminfo;
#[cfg(windows)]
mod windows;
#[cfg(unix)]
use terminfo::terminfo_meta_key_sequence;
pub(crate) use terminfo::{DefaultCapabilities, default_capabilities};
use terminfo::{terminfo_keypad_sequence, terminfo_sequence};

/// A terminal's raw dimensions, measured in character cells.
///
/// A backend can report zero for either dimension. The editor normalizes zero
/// columns and rows independently for layout; see [`TerminalIo::size`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalSize {
    /// Number of character-cell columns reported by the backend.
    pub columns: u16,
    /// Number of character-cell rows reported by the backend.
    pub rows: u16,
}

/// Standard stream used for the built-in terminal's display output.
///
/// The display stream receives prompts, redisplay, and terminal control bytes.
/// Diagnostic messages continue to use standard error. [`Terminal::new`]
/// defaults to [`Self::Stdout`]; choose [`Self::Stderr`] to keep interactive
/// display output separate from command data written to standard output.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum DisplayStream {
    /// Write display output to standard output (the default).
    #[default]
    Stdout,
    /// Write display output to standard error.
    Stderr,
}

#[cfg(not(windows))]
fn display_stream_is_terminal(stream: DisplayStream) -> bool {
    match stream {
        DisplayStream::Stdout => io::stdout().is_terminal(),
        DisplayStream::Stderr => io::stderr().is_terminal(),
    }
}

/// An input or terminal-state event reported by a [`TerminalIo`] backend.
///
/// This enum is non-exhaustive: backends and embedders should include a
/// wildcard arm when matching so later event kinds remain compatible.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TerminalEvent {
    /// Input bytes read from the terminal.
    Bytes(Vec<u8>),
    /// End of the input stream. An empty `Bytes` event is not EOF.
    Eof,
    /// A resize notification carrying the backend's current raw dimensions.
    ///
    /// This is an ordinary resize: it never invokes [`crate::Hooks::signal_event_hook`].
    /// Hosts feed this for ordinary resizes.
    Resize(TerminalSize),
    /// A resize caused by a caught process signal, carrying the signal number
    /// and the backend's current raw dimensions.
    ///
    /// The built-in Unix backend reports caught `SIGWINCH` this way instead of
    /// [`TerminalEvent::Resize`], so the editor can invoke
    /// [`crate::Hooks::signal_event_hook`] before applying the resize. Other
    /// backends may use this variant when they have observed the signal that
    /// caused the resize. Ordinary resizes, including Windows console buffer-size
    /// notifications, use [`TerminalEvent::Resize`].
    SignalResize {
        /// Caught signal number (the built-in Unix backend reports `SIGWINCH`).
        signal: i32,
        /// Backend dimensions at the time the signal was observed.
        size: TerminalSize,
    },
    /// A process signal represented by its platform signal number. The built-in
    /// Unix backend reports caught signals this way, except `SIGWINCH`, which
    /// includes resize dimensions in [`TerminalEvent::SignalResize`]. It retains
    /// distinct pending signal kinds across temporary terminal restoration,
    /// though repeated instances of one signal may coalesce. On targets without
    /// Unix or Windows signal constants, the editor cannot identify a `Signal`
    /// as SIGINT; use input
    /// byte `0x03` for the portable SIGINT policy.
    Signal(i32),
    /// The requested finite wait expired without another event. This prompts
    /// the editor to check its timers; it does not itself expire a deadline.
    Timeout,
    /// The backend yielded so the editor can recheck external conditions
    /// without implying a timer expired.
    Wakeup,
}

/// Whether a platform signal number identifies SIGINT on this target.
///
/// Targets without Unix or Windows signal constants have no portable signal
/// number to classify; Ctrl-C input bytes remain handled by the editor.
pub(crate) const fn is_sigint_signal(signal: i32) -> bool {
    #[cfg(any(unix, windows))]
    {
        signal == libc::SIGINT
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = signal;
        false
    }
}

/// How an editor handles SIGINT and unquoted Ctrl-C input bytes.
///
/// This policy selects the read result, not OS signal disposition. On Unix,
/// before applying it, the built-in [`Terminal`] re-delivers a caught SIGINT
/// to the saved disposition after restoring terminal and signal state. With saved
/// `SIG_DFL`, redelivery terminates the process by default, before either policy
/// can produce a result. Use `Terminal::set_reraise_sigint_default(false)`
/// to opt out of fatal redelivery and apply this policy instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SigintPolicy {
    /// After any caller-installed SIGINT handler returns, keep the partial
    /// line and continue the same read with queued input.
    Continue,
    /// After any caller-installed SIGINT handler returns, end the read with
    /// [`crate::ReadlineResult::Interrupted`]. Queued suffix bytes remain
    /// available to the next read.
    Interrupted,
}

/// Terminal input, output, and mode operations used by the editor.
///
/// Implement this trait to connect an editor to a custom terminal backend;
/// [`Terminal`] provides the built-in backend.
pub trait TerminalIo {
    /// Default SIGINT policy for editors constructed with this backend.
    ///
    /// Custom backends retain the `Interrupted` default unless they opt in.
    /// The Unix built-in [`Terminal`] defaults to `Continue`; its Windows
    /// console defaults to `Interrupted` because Ctrl-C arrives as input. An
    /// editor can override either default with [`crate::Editor::set_sigint_policy`].
    /// Fatal redelivery of a genuinely caught Unix signal prevents either policy
    /// from returning.
    fn sigint_policy(&self) -> SigintPolicy {
        SigintPolicy::Interrupted
    }

    /// Whether `read_event` returns UTF-8 bytes and `write_bytes` accepts UTF-8,
    /// independent of the process locale. The editor uses this for matching
    /// Unicode and Meta-key defaults; custom backends may opt in.
    fn uses_utf8_io(&self) -> bool {
        false
    }

    /// Whether the backend defers wrapping until the next printable cell.
    ///
    /// Custom backends default to deferred wrapping: their geometry must not
    /// depend on the process's ambient `TERM`. The built-in [`Terminal`] uses
    /// its terminfo `am`/`xenl` capabilities.
    fn auto_wrap(&self) -> bool {
        true
    }

    /// Interval between regular tab stops used for terminal-output geometry.
    /// The default is eight columns, matching common terminal tab stops; custom
    /// backends may override it. Measurement clamps a stop beyond the right
    /// margin to the last visible column. Expand tabs in a prompt to visible
    /// spaces when the backend uses irregular stops.
    fn tab_stop_interval(&self) -> u16 {
        8
    }

    /// Enters raw terminal mode.
    ///
    /// The built-in Unix [`Terminal`] does nothing when standard input is not
    /// a terminal: there is no line discipline to change and no
    /// terminal-generated signals to catch, and the input bytes are read as
    /// they arrive.
    fn enter_raw_mode(&mut self) -> io::Result<()>;
    /// Restores the previous terminal mode.
    ///
    /// The built-in Unix [`Terminal`] can keep its process-wide lease after
    /// restoration while caught signal events remain pending or in flight, so
    /// another terminal may return `WouldBlock` until the owner completes cleanup.
    fn restore_mode(&mut self) -> io::Result<()>;
    /// Re-delivers a caught SIGINT after [`Self::restore_mode`].
    ///
    /// The editor calls this before applying [`SigintPolicy`]. The default is
    /// a no-op, leaving custom backends' signal ownership unchanged. On Unix,
    /// the built-in [`Terminal`] re-delivers once to the saved caller handler
    /// or, by default, `SIG_DFL`, only for a signal it actually caught, not an input byte or a
    /// signal reported solely by an embedder hook. Fatal redelivery prevents
    /// either policy result; `Terminal::set_reraise_sigint_default(false)`
    /// opts out for `SIG_DFL` only. `SIG_IGN` stays ignored.
    fn reraise_caught_sigint(&mut self) -> io::Result<()> {
        Ok(())
    }
    /// Keeps an owned signal event with this terminal until its saved action runs.
    ///
    /// The editor calls this before restoring terminal mode and re-delivering a
    /// non-SIGINT signal reported by a hook or by `read_event`. The default is
    /// a no-op for backends that do not own process-wide signal dispositions.
    fn prepare_signal_redelivery(&mut self, _signal: i32) {}
    /// Discards a duplicate caught event after handling that signal.
    ///
    /// The editor calls this after restoring terminal mode and invoking the
    /// saved action. A backend that retained the same event during restoration
    /// can acknowledge it here; unrelated pending events must remain available.
    /// Acknowledgement alone does not hand off terminal ownership: a continuing
    /// read may re-enter raw mode, while a read that ends calls
    /// [`Self::redeliver_pending_signals`].
    fn acknowledge_signal(&mut self, _signal: i32) {}
    /// Re-delivers caught signals that remain when terminal ownership ends.
    ///
    /// The editor calls this after successful mode restoration at read cleanup
    /// or suspension. The built-in Unix [`Terminal`] also releases its
    /// process-wide lease here, including when every signal was already
    /// acknowledged and none remain to be re-delivered. A continuing read
    /// re-enters raw mode instead of calling this handoff. The default is a
    /// no-op for backends that do not retain caught signals. Implementations
    /// must not re-deliver while raw mode is active.
    fn redeliver_pending_signals(&mut self) -> io::Result<()> {
        Ok(())
    }
    /// Reads the next terminal event, waiting up to `timeout` for one.
    ///
    /// `Some(Duration::ZERO)` requests an immediate check. A finite timeout
    /// returns [`TerminalEvent::Timeout`] only after its deadline expires;
    /// `None` requests no deadline. A backend that yields early so the editor
    /// can recheck external conditions such as signals returns
    /// [`TerminalEvent::Wakeup`] instead, which does not expire pending keys.
    /// A finite input stream can report [`TerminalEvent::Eof`] or an
    /// [`io::ErrorKind::UnexpectedEof`] error when exhausted.
    fn read_event(&mut self, timeout: Option<Duration>) -> io::Result<TerminalEvent>;
    /// Writes UTF-8 text to the terminal.
    fn write(&mut self, text: &str) -> io::Result<()>;
    /// Writes a diagnostic message, like GNU Readline's inputrc diagnostics.
    ///
    /// The default writes to the terminal output stream, so a custom backend
    /// keeps the diagnostics where it writes its output. The built-in
    /// terminal writes them to standard error, like GNU Readline.
    fn write_diagnostic(&mut self, text: &str) -> io::Result<()> {
        self.write(text)
    }
    /// Writes diagnostic bytes without changing them, even when they are not
    /// valid UTF-8.
    ///
    /// The default delegates to [`Self::write_diagnostic`] with a lossy UTF-8
    /// view, so custom backends may keep their text-only behavior. The
    /// built-in [`Terminal`] writes the bytes unchanged to the same sink.
    fn write_diagnostic_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.write_diagnostic(&String::from_utf8_lossy(bytes))
    }
    /// Reports whether the diagnostic sink writes to the terminal's own
    /// screen.
    ///
    /// The editor redraws the rendered line in place and tracks the
    /// terminal's cursor rows, so it must know whether a diagnostic
    /// consumed terminal rows. The default is `true`, matching the default
    /// [`Self::write_diagnostic`], which writes to the terminal output
    /// stream. A backend whose diagnostic sink is a different stream must
    /// report `false`; the editor then leaves the display untouched by the
    /// diagnostic instead of redrawing it at the wrong row.
    fn diagnostics_use_terminal(&self) -> bool {
        true
    }
    /// Writes bytes to the terminal.
    /// The built-in Windows console substitutes one U+FFFD cell per invalid
    /// UTF-8 byte instead of failing the write. The built-in Unix terminal
    /// discards display bytes when neither standard input nor the selected
    /// display stream is a terminal, since there is no screen to render them
    /// on; diagnostics keep their own sink.
    fn write_bytes(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// Flushes pending terminal output.
    fn flush(&mut self) -> io::Result<()>;
    /// Returns the backend's current terminal dimensions in character cells.
    ///
    /// The editor uses 80 columns and 24 rows if this returns an error, and
    /// substitutes each zero dimension independently with the same default.
    fn size(&self) -> io::Result<TerminalSize>;
    /// Clears from the cursor to the end of the line.
    fn clear_after_cursor(&mut self) -> io::Result<()>;
    /// Clears from the cursor to the end of the screen.
    fn clear_to_screen_end(&mut self) -> io::Result<()> {
        self.clear_after_cursor()
    }
    /// Clears the display from the first column.
    fn clear_display(&mut self) -> io::Result<()> {
        self.write("\r")?;
        self.write(escape::CLEAR_TO_SCREEN_END)
    }
    /// Moves the cursor to a zero-based terminal column.
    fn move_to_column(&mut self, column: u16) -> io::Result<()>;
    /// Moves the cursor up by `rows` terminal rows.
    fn move_up(&mut self, _rows: u16) -> io::Result<()> {
        Ok(())
    }
    /// Moves the cursor down by `rows` terminal rows without scrolling.
    ///
    /// The default emits ANSI CSI cursor-down; backends with a different
    /// terminal protocol can override it.
    fn move_down(&mut self, rows: u16) -> io::Result<()> {
        self.write_bytes(escape::move_down(rows).as_bytes())
    }
    /// Emits a visible bell.
    fn visible_bell(&mut self) -> io::Result<()> {
        self.write(escape::VISIBLE_BELL)
    }
    /// Notifies the backend that Readline meta-key handling is enabled or disabled.
    ///
    /// The built-in Unix [`Terminal`] requires the active terminfo entry's `km` flag
    /// and both `smm`/`rmm` strings; an incomplete capability set is a no-op.
    /// Custom backends may implement their own terminal policy.
    fn set_meta_key_enabled(&mut self, _enabled: bool) -> io::Result<()> {
        Ok(())
    }
    /// Notifies the backend of Readline's input-meta flag before raw-mode entry.
    ///
    /// The Unix built-in terminal uses it to prepare eight-bit input for CS7;
    /// custom backends may apply their own input policy. Other built-in targets
    /// do not need the setting.
    fn set_input_meta_enabled(&mut self, _enabled: bool) -> io::Result<()> {
        Ok(())
    }
    /// Enables or disables application keypad mode.
    fn set_application_keypad_enabled(&mut self, _enabled: bool) -> io::Result<()> {
        Ok(())
    }
    /// Returns bindings for tty special characters.
    fn tty_special_bindings(&self) -> Vec<(u8, &'static str)> {
        Vec::new()
    }
}

/// Built-in stdin terminal backend with selectable display output.
///
/// Only one built-in `Terminal` may hold raw mode or pending signal delivery
/// at a time because console modes and Unix signal dispositions are process-wide;
/// a second entry returns `WouldBlock` until the owner finishes cleanup. On Unix,
/// input terminal state is sampled at construction and
/// the selected display stream is sampled when created or changed: non-terminal
/// input is read without raw mode, and display output is discarded only when
/// neither input nor that stream is a terminal.
pub struct Terminal {
    display_stream: DisplayStream,
    #[cfg(not(windows))]
    stdout: Stdout,
    #[cfg(windows)]
    console: windows::Console,
    raw: bool,
    /// The process-wide Unix lease can outlive raw mode while caught signals
    /// still need to be consumed or re-delivered by this terminal.
    #[cfg(unix)]
    lease_held: bool,
    /// Whether standard input is a terminal, sampled at construction.
    ///
    /// A non-terminal input stream has no line discipline to put into raw
    /// mode; its bytes are still processed by the editor.
    #[cfg(unix)]
    input_is_terminal: bool,
    /// Whether display output has no terminal to appear on: neither standard
    /// input nor the selected display stream is a terminal.
    #[cfg(not(windows))]
    suppress_display: bool,
    #[cfg(unix)]
    catch_signals: bool,
    #[cfg(unix)]
    catch_sigwinch: bool,
    #[cfg(unix)]
    reraise_sigint_default: bool,
    #[cfg(unix)]
    input_meta_enabled: bool,
    #[cfg(unix)]
    meta_key_mode_enabled: bool,
    /// Input that was read before a signal was noticed.
    ///
    /// The signal is reported before the data, like GNU Readline, which
    /// reads one character at a time and sees the signal first. The data
    /// waits here for the next read.
    #[cfg(unix)]
    pending: Vec<u8>,
    /// Signals collected when this terminal temporarily releases raw mode.
    #[cfg(unix)]
    pending_signals: [bool; READLINE_SIGNALS.len()],
    /// Signal deliveries that must retain ownership until the saved action is
    /// invoked and the editor acknowledges the event.
    #[cfg(unix)]
    in_flight_signals: [bool; READLINE_SIGNALS.len()],
    /// A resize caught before temporary restoration belongs to this terminal.
    #[cfg(unix)]
    pending_sigwinch: bool,
    /// A hook-reported SIGWINCH is awaiting the editor's saved-action raise.
    #[cfg(unix)]
    in_flight_sigwinch: bool,
    #[cfg(unix)]
    saved_termios: Option<libc::termios>,
    #[cfg(unix)]
    caught_sigint: bool,
    #[cfg(unix)]
    caller_sigint_handler: bool,
}

impl Terminal {
    /// On Unix, creates a built-in terminal with both signal-catching groups
    /// and fatal SIGINT redelivery to a saved `SIG_DFL` disposition enabled.
    /// The display stream defaults to standard output. See
    /// [`Self::set_reraise_sigint_default`] for the nonfatal opt-out.
    pub fn new() -> Self {
        Self {
            display_stream: DisplayStream::Stdout,
            #[cfg(not(windows))]
            stdout: io::stdout(),
            #[cfg(windows)]
            console: windows::Console::default(),
            raw: false,
            #[cfg(unix)]
            lease_held: false,
            #[cfg(unix)]
            input_is_terminal: io::stdin().is_terminal(),
            #[cfg(not(windows))]
            suppress_display: !(io::stdin().is_terminal()
                || display_stream_is_terminal(DisplayStream::Stdout)),
            #[cfg(unix)]
            catch_signals: true,
            #[cfg(unix)]
            catch_sigwinch: true,
            #[cfg(unix)]
            reraise_sigint_default: true,
            #[cfg(unix)]
            input_meta_enabled: false,
            #[cfg(unix)]
            meta_key_mode_enabled: false,
            #[cfg(unix)]
            pending: Vec::new(),
            #[cfg(unix)]
            pending_signals: [false; READLINE_SIGNALS.len()],
            #[cfg(unix)]
            in_flight_signals: [false; READLINE_SIGNALS.len()],
            #[cfg(unix)]
            pending_sigwinch: false,
            #[cfg(unix)]
            in_flight_sigwinch: false,
            #[cfg(unix)]
            saved_termios: None,
            #[cfg(unix)]
            caught_sigint: false,
            #[cfg(unix)]
            caller_sigint_handler: false,
        }
    }

    /// Selects the standard stream used for prompts and terminal display.
    ///
    /// The default is [`DisplayStream::Stdout`]. Choose
    /// [`DisplayStream::Stderr`] when command output on standard output must
    /// stay free of prompts and terminal-control bytes. Diagnostics continue
    /// to use standard error. Configure this before raw-mode entry; on Windows
    /// the selected stream must refer to a console.
    pub fn set_display_stream(&mut self, stream: DisplayStream) {
        self.display_stream = stream;
        #[cfg(not(windows))]
        {
            #[cfg(unix)]
            let input_is_terminal = self.input_is_terminal;
            #[cfg(not(unix))]
            let input_is_terminal = io::stdin().is_terminal();
            self.suppress_display = !(input_is_terminal || display_stream_is_terminal(stream));
        }
    }

    /// Sets whether a caught SIGINT is re-delivered to a restored `SIG_DFL`
    /// disposition on Unix. This can terminate the process after terminal and
    /// signal cleanup. The default is `true`, matching termination in the tested
    /// GNU Readline 8.3 direct-library controlling-PTY fixture. Set `false` to
    /// opt out of fatal redelivery and leave the read to [`SigintPolicy`].
    ///
    /// Configure before raw-mode entry. This does not enable signal catching,
    /// change caller-handler redelivery or `SIG_IGN`, or re-deliver hook-only
    /// reports or literal Ctrl-C bytes. If redelivery terminates the process,
    /// neither `Continue` nor `Interrupted` can produce a read result.
    pub fn set_reraise_sigint_default(&mut self, enabled: bool) {
        #[cfg(unix)]
        {
            self.reraise_sigint_default = enabled;
        }
        #[cfg(not(unix))]
        let _ = enabled;
    }

    /// Sets whether the built-in terminal catches SIGINT, SIGQUIT, SIGTERM,
    /// SIGHUP, SIGALRM, SIGTSTP, SIGTTIN, and SIGTTOU on Unix.
    ///
    /// Defaults to `true`, independently of [`Self::set_catch_sigwinch`].
    /// Configure this before `Editor::read_line` or raw-mode entry; changes
    /// take effect on the next raw-mode entry, not during an active read.
    /// An inherited `SIG_IGN` is preserved for every selected signal.
    /// Disabling it leaves these process-wide dispositions to the embedder,
    /// which can report pending signals through `Hooks::check_signals`.
    /// This is built-in `Terminal` policy, not policy for custom [`TerminalIo`]
    /// implementations. After restoring terminal mode and signal dispositions,
    /// the built-in terminal re-delivers a caught `SIGINT` once to the saved
    /// caller handler or, by default, `SIG_DFL`. Other caught signals still
    /// pending at final cleanup are re-delivered to their saved dispositions.
    /// Fatal SIGINT redelivery prevents either [`SigintPolicy`] result;
    /// `set_reraise_sigint_default(false)` opts
    /// out for `SIG_DFL`. Otherwise the read follows the editor's policy
    /// (continuation by default). With a simple caller handler, the measured
    /// direct GNU Readline 8.3 fixture invokes that handler once and continues
    /// `abc` + Ctrl-C + `X` as `abcX`; this is not a claim about Bash.
    pub fn set_catch_signals(&mut self, catch: bool) {
        #[cfg(unix)]
        {
            self.catch_signals = catch;
        }
        #[cfg(not(unix))]
        let _ = catch;
    }

    /// Sets whether the built-in terminal catches SIGWINCH on Unix.
    ///
    /// Defaults to `true`, independently of [`Self::set_catch_signals`].
    /// Configure this before `Editor::read_line` or raw-mode entry; changes
    /// take effect on the next raw-mode entry, not during an active read.
    /// When enabled, an inherited `SIG_IGN` is preserved; otherwise the saved
    /// handler is chained with its explicit signal mask in effect during the
    /// callback, and resize events are reported. Disabling it leaves
    /// the process-wide disposition to the embedder. This option does not
    /// affect custom [`TerminalIo`] implementations.
    pub fn set_catch_sigwinch(&mut self, catch: bool) {
        #[cfg(unix)]
        {
            self.catch_sigwinch = catch;
        }
        #[cfg(not(unix))]
        let _ = catch;
    }
}

impl Default for Terminal {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            let _ = self.set_meta_key_enabled(false);
            let restored = if self.raw {
                // A live owner can retry a failed restore, but destruction cannot.
                // Release the process-global lease and handlers even when the
                // terminal itself could not be restored.
                if self.restore_mode().is_err() {
                    self.release_raw_lease(false);
                    false
                } else {
                    true
                }
            } else {
                true
            };
            if restored {
                let _ = self.redeliver_pending_signals();
            }
        }
        #[cfg(not(unix))]
        {
            let _ = self.restore_mode();
        }
    }
}

impl Terminal {
    #[cfg(unix)]
    fn take_pending_signal(&mut self) -> Option<libc::c_int> {
        for (index, signal) in READLINE_SIGNALS.iter().copied().enumerate() {
            if !self.in_flight_signals[index] && std::mem::take(&mut self.pending_signals[index]) {
                self.in_flight_signals[index] = true;
                return Some(signal);
            }
        }
        None
    }

    #[cfg(unix)]
    fn release_raw_lease(&mut self, preserve_pending: bool) {
        if !self.lease_held {
            return;
        }
        restore_signal_handlers();
        // Keep every distinct signal with this terminal before deciding
        // whether the process-wide lease can be released. A continuing read
        // can report them after re-entry; final cleanup can re-deliver them.
        for (pending, received) in self
            .pending_signals
            .iter_mut()
            .zip(READLINE_SIGNALS_RECEIVED.iter())
        {
            *pending |= received.swap(false, Ordering::SeqCst);
        }
        self.pending_sigwinch |= SIGWINCH_RECEIVED.swap(false, Ordering::SeqCst);
        self.raw = false;
        let has_pending_signal = self.caught_sigint
            || self.pending_signals.iter().any(|pending| *pending)
            || self.in_flight_signals.iter().any(|in_flight| *in_flight)
            || self.in_flight_sigwinch;
        if !preserve_pending || !has_pending_signal {
            self.lease_held = false;
            RAW_TERMINAL_ACTIVE.store(false, Ordering::SeqCst);
        }
    }
}

impl TerminalIo for Terminal {
    fn sigint_policy(&self) -> SigintPolicy {
        #[cfg(unix)]
        {
            SigintPolicy::Continue
        }
        #[cfg(not(unix))]
        {
            SigintPolicy::Interrupted
        }
    }

    fn uses_utf8_io(&self) -> bool {
        cfg!(windows)
    }

    fn auto_wrap(&self) -> bool {
        default_capabilities().auto_wrap
    }

    fn set_input_meta_enabled(&mut self, enabled: bool) -> io::Result<()> {
        #[cfg(unix)]
        {
            self.input_meta_enabled = enabled;
        }
        #[cfg(not(unix))]
        let _ = enabled;
        Ok(())
    }

    fn enter_raw_mode(&mut self) -> io::Result<()> {
        if self.raw {
            #[cfg(windows)]
            return self.console.enter(self.display_stream);
            #[cfg(not(windows))]
            return Ok(());
        }
        #[cfg(unix)]
        {
            // A non-terminal input stream has no line discipline to change and
            // delivers no terminal-generated signals. Read its bytes as they
            // come and let the editor's normal key processing decide their
            // meaning, as GNU Readline does when its input stream is not a tty.
            if !self.input_is_terminal {
                return Ok(());
            }
            let acquired_lease = if self.lease_held {
                false
            } else if RAW_TERMINAL_ACTIVE
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                self.lease_held = true;
                true
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "another built-in terminal already holds raw mode or pending signals",
                ));
            };
            // Acquire terminal state before installing process-global handlers
            // so a failed first entry (for example ENOTTY on non-TTY stdin)
            // releases its lease. A terminal that retains pending signals keeps
            // its existing lease across a failed re-entry until cleanup drains it.
            if let Err(error) = enable_readline_mode(
                &mut self.saved_termios,
                self.input_meta_enabled,
                self.catch_signals || self.catch_sigwinch,
            ) {
                if acquired_lease {
                    self.lease_held = false;
                    RAW_TERMINAL_ACTIVE.store(false, Ordering::SeqCst);
                }
                return Err(error);
            }
            if acquired_lease {
                self.caught_sigint = false;
            }
            self.caller_sigint_handler =
                install_signal_handlers(self.catch_signals, self.catch_sigwinch);
            self.raw = true;
            Ok(())
        }
        #[cfg(windows)]
        {
            let result = self.console.enter(self.display_stream);
            self.raw = self.console.active();
            result
        }
        #[cfg(not(any(unix, windows)))]
        {
            Err(unsupported_terminal_io())
        }
    }

    fn restore_mode(&mut self) -> io::Result<()> {
        if self.raw {
            #[cfg(unix)]
            {
                let result = restore_readline_mode(&mut self.saved_termios);
                if result.is_ok() {
                    self.release_raw_lease(true);
                }
                return result;
            }
            #[cfg(windows)]
            {
                let result = self.console.restore();
                self.raw = self.console.active();
                result?;
            }
            #[cfg(not(any(unix, windows)))]
            {
                return Err(unsupported_terminal_io());
            }
        }
        Ok(())
    }

    fn reraise_caught_sigint(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        if !self.raw {
            self.caught_sigint |= std::mem::take(&mut self.pending_signals[SIGINT_SIGNAL_INDEX]);
            if !std::mem::take(&mut self.caught_sigint) {
                return Ok(());
            }
            self.in_flight_signals[SIGINT_SIGNAL_INDEX] = false;
            let mut redeliver = self.caller_sigint_handler;
            if self.reraise_sigint_default && !redeliver {
                let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
                if unsafe { libc::sigaction(libc::SIGINT, std::ptr::null(), &mut action) } != 0 {
                    return Err(io::Error::last_os_error());
                }
                redeliver = action.sa_sigaction == libc::SIG_DFL;
            }
            // Raise only after terminal mode and dispositions have been restored,
            // never from handle_readline_signal itself.
            if redeliver && unsafe { libc::raise(libc::SIGINT) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    fn prepare_signal_redelivery(&mut self, signal: i32) {
        #[cfg(unix)]
        {
            if let Some(index) = READLINE_SIGNALS
                .iter()
                .position(|&handled| handled == signal)
            {
                self.in_flight_signals[index] = true;
            } else if signal == libc::SIGWINCH {
                self.in_flight_sigwinch = true;
            }
        }
        #[cfg(not(unix))]
        let _ = signal;
    }

    fn acknowledge_signal(&mut self, signal: i32) {
        #[cfg(unix)]
        if let Some(index) = READLINE_SIGNALS
            .iter()
            .position(|&handled| handled == signal)
        {
            self.pending_signals[index] = false;
            self.in_flight_signals[index] = false;
        } else if signal == libc::SIGWINCH {
            self.in_flight_sigwinch = false;
        }
        #[cfg(not(unix))]
        let _ = signal;
    }

    fn redeliver_pending_signals(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        {
            if self.raw {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "cannot re-deliver signals while terminal mode is active",
                ));
            }
            let mut first_error = self.reraise_caught_sigint().err();
            self.pending_sigwinch = false;
            let redeliver_sigwinch = std::mem::take(&mut self.in_flight_sigwinch);
            for (index, signal) in READLINE_SIGNALS.iter().copied().enumerate() {
                if index == SIGINT_SIGNAL_INDEX {
                    continue;
                }
                let pending = std::mem::take(&mut self.pending_signals[index]);
                let in_flight = std::mem::take(&mut self.in_flight_signals[index]);
                if !pending && !in_flight {
                    continue;
                }
                if unsafe { libc::raise(signal) } != 0 && first_error.is_none() {
                    first_error = Some(io::Error::last_os_error());
                }
            }
            if redeliver_sigwinch
                && unsafe { libc::raise(libc::SIGWINCH) } != 0
                && first_error.is_none()
            {
                first_error = Some(io::Error::last_os_error());
            }
            if self.lease_held {
                self.lease_held = false;
                RAW_TERMINAL_ACTIVE.store(false, Ordering::SeqCst);
            }
            first_error.map_or(Ok(()), Err)
        }
        #[cfg(not(unix))]
        {
            Ok(())
        }
    }

    fn read_event(&mut self, timeout: Option<Duration>) -> io::Result<TerminalEvent> {
        #[cfg(unix)]
        {
            if std::mem::take(&mut self.pending_sigwinch) {
                return current_resize_event(self.display_stream);
            }
            if let Some(signal) = self.take_pending_signal() {
                if signal == libc::SIGINT {
                    self.caught_sigint = true;
                }
                return Ok(TerminalEvent::Signal(signal));
            }
            if !self.pending.is_empty() {
                return Ok(TerminalEvent::Bytes(std::mem::take(&mut self.pending)));
            }
            let event = read_raw_event(
                timeout,
                &mut self.pending,
                self.display_stream,
                self.raw,
                &self.in_flight_signals,
            )?;
            if let TerminalEvent::Signal(signal) = event {
                if let Some(index) = READLINE_SIGNALS
                    .iter()
                    .position(|&handled| handled == signal)
                {
                    self.in_flight_signals[index] = true;
                }
                if signal == libc::SIGINT {
                    self.caught_sigint = true;
                }
            }
            Ok(event)
        }

        #[cfg(windows)]
        {
            self.console.read_event(timeout, self.display_stream)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = timeout;
            Err(unsupported_terminal_io())
        }
    }

    fn write(&mut self, text: &str) -> io::Result<()> {
        self.write_bytes(text.as_bytes())
    }

    fn write_diagnostic(&mut self, text: &str) -> io::Result<()> {
        self.write_diagnostic_bytes(text.as_bytes())
    }

    fn write_diagnostic_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        #[cfg(windows)]
        if windows::is_console(windows::stderr()) {
            // A console renders UTF-16, so arbitrary bytes cannot be shown.
            let text = match std::str::from_utf8(bytes) {
                Ok(text) => text.into(),
                Err(_) => String::from_utf8_lossy(bytes).into_owned(),
            };
            return windows::write(windows::stderr(), text.as_bytes());
        }
        let mut stderr = io::stderr().lock();
        stderr.write_all(bytes)?;
        stderr.flush()
    }

    fn diagnostics_use_terminal(&self) -> bool {
        // The built-in terminal writes diagnostics to standard error, so
        // they share its screen exactly when the selected display stream is
        // the same device.
        #[cfg(unix)]
        {
            let display_fd = match self.display_stream {
                DisplayStream::Stdout => libc::STDOUT_FILENO,
                DisplayStream::Stderr => libc::STDERR_FILENO,
            };
            same_device(display_fd, libc::STDERR_FILENO)
        }
        #[cfg(windows)]
        {
            windows::diagnostics_use_terminal(self.display_stream)
        }
        #[cfg(not(any(unix, windows)))]
        {
            true
        }
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        #[cfg(windows)]
        {
            self.console.write(self.display_stream, bytes)
        }
        #[cfg(not(windows))]
        {
            // With no terminal on input or the selected display stream there
            // is no screen for display output, so keep a piped byte stream
            // clean. Diagnostics use their own sink.
            if self.suppress_display {
                return Ok(());
            }
            match self.display_stream {
                DisplayStream::Stdout => self.stdout.write_all(bytes),
                DisplayStream::Stderr => io::stderr().lock().write_all(bytes),
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        #[cfg(windows)]
        {
            // WriteConsoleW is synchronous; validate the sink, with no buffer to drain.
            self.console.write(self.display_stream, &[])
        }
        #[cfg(not(windows))]
        match self.display_stream {
            DisplayStream::Stdout => self.stdout.flush(),
            DisplayStream::Stderr => io::stderr().flush(),
        }
    }

    fn size(&self) -> io::Result<TerminalSize> {
        #[cfg(windows)]
        {
            self.console.size(self.display_stream)
        }
        #[cfg(not(windows))]
        query_terminal_size(self.display_stream)
    }

    fn clear_after_cursor(&mut self) -> io::Result<()> {
        self.write_bytes(escape::CLEAR_TO_LINE_END.as_bytes())?;
        self.flush()
    }

    fn clear_to_screen_end(&mut self) -> io::Result<()> {
        self.write_bytes(escape::CLEAR_TO_SCREEN_END.as_bytes())?;
        self.flush()
    }

    fn clear_display(&mut self) -> io::Result<()> {
        if let Some(sequence) = terminfo_sequence("clear") {
            self.write_bytes(&sequence)?;
        } else {
            self.write_bytes(escape::CLEAR_ALL.as_bytes())?;
        }
        if let Some(sequence) = terminfo_sequence("E3") {
            self.write_bytes(&sequence)
        } else {
            self.write_bytes(escape::ERASE_SCROLLBACK.as_bytes())
        }
    }

    fn move_to_column(&mut self, column: u16) -> io::Result<()> {
        self.write_bytes(escape::move_to_column(column).as_bytes())
    }

    fn move_up(&mut self, rows: u16) -> io::Result<()> {
        self.write_bytes(escape::move_up(rows).as_bytes())
    }

    fn visible_bell(&mut self) -> io::Result<()> {
        if let Some(sequence) = terminfo_sequence("flash") {
            self.write_bytes(&sequence)
        } else {
            self.write_bytes(escape::VISIBLE_BELL.as_bytes())
        }
    }

    fn set_meta_key_enabled(&mut self, enabled: bool) -> io::Result<()> {
        #[cfg(unix)]
        if let Some(sequence) = terminfo_meta_key_sequence(self.meta_key_mode_enabled, enabled) {
            self.write_bytes(&sequence)?;
            self.meta_key_mode_enabled = enabled;
        }
        #[cfg(not(unix))]
        let _ = enabled;
        Ok(())
    }

    fn set_application_keypad_enabled(&mut self, enabled: bool) -> io::Result<()> {
        if let Some(sequence) = terminfo_keypad_sequence(enabled) {
            self.write_bytes(&sequence)
        } else {
            Ok(())
        }
    }

    #[cfg(unix)]
    fn tty_special_bindings(&self) -> Vec<(u8, &'static str)> {
        tty_special_bindings()
    }
}

/// Reports whether two file descriptors name the same device and inode.
///
/// Two descriptors for the same terminal share its screen, so a diagnostic
/// written through one of them moves the cursor the other one tracks.
#[cfg(unix)]
fn same_device(left: libc::c_int, right: libc::c_int) -> bool {
    let mut left_stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    let mut right_stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `fstat` fills the buffer it is given on success, and both
    // pointers come from initialized `MaybeUninit` storage.
    let described = unsafe {
        libc::fstat(left, left_stat.as_mut_ptr()) == 0
            && libc::fstat(right, right_stat.as_mut_ptr()) == 0
    };
    if !described {
        return false;
    }
    // SAFETY: both `fstat` calls reported success, so both buffers hold a
    // `stat` value.
    let (left_stat, right_stat) = unsafe { (left_stat.assume_init(), right_stat.assume_init()) };
    left_stat.st_dev == right_stat.st_dev && left_stat.st_ino == right_stat.st_ino
}

#[cfg(unix)]
fn prepare_readline_termios(readline: &mut libc::termios, input_meta_enabled: bool) {
    // Preserve configured software flow control. When enabled, the line
    // discipline consumes VSTOP/VSTART instead of dispatching them as editor
    // keys, matching the tested Bash PTY behavior.
    // Match GNU prepare_terminal_settings for the translation bits that need
    // no policy knob: CR/NL translation off unconditionally so RET (CR) stays
    // distinct from C-J (LF) for isearch dispatch.
    readline.c_iflag &= !(libc::ICRNL | libc::INLCR);
    // Match GNU `rltty.c:prepare_terminal_settings` eight-bit preparation:
    // CS8 always clears inherited strip/parity checking, and CS7 does so when
    // input-meta is enabled so the kernel cannot strip high bits before the
    // editor decodes them.
    let character_size = readline.c_cflag & libc::CSIZE;
    if character_size == libc::CS8 || (input_meta_enabled && character_size == libc::CS7) {
        readline.c_iflag &= !(libc::ISTRIP | libc::INPCK);
    }
}

#[cfg(unix)]
fn enable_readline_mode(
    saved: &mut Option<libc::termios>,
    input_meta_enabled: bool,
    catch_any_signal: bool,
) -> io::Result<()> {
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    let rc = unsafe { libc::tcgetattr(libc::STDIN_FILENO, termios.as_mut_ptr()) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }

    if catch_any_signal {
        ensure_signal_wake_pipe()?;
    }
    let original = unsafe { termios.assume_init() };
    if saved.is_none() {
        *saved = Some(original);
    }

    let mut readline = original;
    prepare_readline_termios(&mut readline, input_meta_enabled);

    readline.c_lflag &= !(libc::ICANON | libc::ECHO | libc::IEXTEN);
    readline.c_cc[libc::VMIN] = 1;
    readline.c_cc[libc::VTIME] = 0;

    let rc = unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &readline) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn restore_readline_mode(saved: &mut Option<libc::termios>) -> io::Result<()> {
    let Some(termios) = saved.as_ref() else {
        return Ok(());
    };
    // Retain the saved snapshot when the restore fails so a later retry can
    // still restore the original mode instead of falsely succeeding.
    let rc = unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, termios) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    *saved = None;
    Ok(())
}

#[cfg(unix)]
const READLINE_SIGNALS: [libc::c_int; 8] = [
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGTERM,
    libc::SIGHUP,
    libc::SIGALRM,
    libc::SIGTSTP,
    libc::SIGTTIN,
    libc::SIGTTOU,
];
#[cfg(unix)]
const SIGINT_SIGNAL_INDEX: usize = 0; // SIGINT is first in READLINE_SIGNALS.
#[cfg(unix)]
static SIGWINCH_RECEIVED: AtomicBool = AtomicBool::new(false);
// One slot per signal coalesces repeats without losing distinct signal kinds.
#[cfg(unix)]
static READLINE_SIGNALS_RECEIVED: [AtomicBool; 8] = [
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
];
#[cfg(unix)]
static RAW_TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);
#[cfg(unix)]
static SIGNAL_HANDLERS_INSTALLED: AtomicBool = AtomicBool::new(false);
#[cfg(unix)]
static OLD_SIGWINCH_SAVED: AtomicBool = AtomicBool::new(false);
#[cfg(unix)]
static OLD_SIGWINCH_ACTION_VERSION: AtomicUsize = AtomicUsize::new(0);
#[cfg(unix)]
static OLD_SIGWINCH_HANDLER: AtomicUsize = AtomicUsize::new(0);
#[cfg(unix)]
static OLD_SIGWINCH_FLAGS: AtomicI32 = AtomicI32::new(0);
#[cfg(unix)]
static mut OLD_SIGWINCH_ACTION: std::mem::MaybeUninit<libc::sigaction> =
    std::mem::MaybeUninit::uninit();
#[cfg(unix)]
static mut OLD_SIGNAL_ACTIONS: [std::mem::MaybeUninit<libc::sigaction>; 8] =
    [std::mem::MaybeUninit::uninit(); 8];
#[cfg(unix)]
static OLD_SIGNAL_ACTION_SAVED: [AtomicBool; 8] = [
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
];
#[cfg(unix)]
static SIGNAL_WAKE_READ_FD: AtomicI32 = AtomicI32::new(-1);
#[cfg(unix)]
static SIGNAL_WAKE_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

/// The raw-mode lease serializes creation before any handler is installed.
/// Keep both ends for the process lifetime: a handler on another thread may
/// still be writing after restoration, so neither descriptor can be reused.
#[cfg(unix)]
fn ensure_signal_wake_pipe() -> io::Result<()> {
    use std::os::fd::{AsRawFd, IntoRawFd};

    if SIGNAL_WAKE_WRITE_FD.load(Ordering::SeqCst) >= 0 {
        return Ok(());
    }
    let (reader, writer) = io::pipe()?;
    for fd in [reader.as_raw_fd(), writer.as_raw_fd()] {
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags < 0
                || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0
                || libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0
            {
                return Err(io::Error::last_os_error());
            }
        }
    }
    SIGNAL_WAKE_READ_FD.store(reader.into_raw_fd(), Ordering::SeqCst);
    SIGNAL_WAKE_WRITE_FD.store(writer.into_raw_fd(), Ordering::SeqCst);
    Ok(())
}

/// Async-signal-safe wake notification for the installed handlers.
///
/// A full pipe already wakes the reader, so write errors are ignored. Only
/// `write` and atomic loads are used here.
#[cfg(unix)]
fn notify_signal_wake() {
    let fd = SIGNAL_WAKE_WRITE_FD.load(Ordering::SeqCst);
    if fd < 0 {
        return;
    }
    unsafe {
        let byte: u8 = 1;
        let _ = libc::write(fd, &byte as *const u8 as *const libc::c_void, 1);
    }
}

/// Drains stale wake bytes without blocking.
///
/// The pending-signal atomics remain the source of truth; the pipe only
/// wakes `poll`. Draining is safe at any point: a signal arriving around the
/// drain leaves its flag set for the next pending check.
#[cfg(unix)]
fn drain_signal_wake() {
    let fd = SIGNAL_WAKE_READ_FD.load(Ordering::SeqCst);
    if fd < 0 {
        return;
    }
    let mut buf = [0u8; 64];
    loop {
        let read = unsafe { libc::read(fd, buf.as_mut_ptr().cast::<libc::c_void>(), buf.len()) };
        if read <= 0 {
            break;
        }
    }
}

#[cfg(unix)]
fn publish_sigwinch_action(action: &libc::sigaction) {
    // Only the callback pointer and flags are read by the asynchronous handler.
    // Publish those fields atomically; retain the full action for restoration
    // on the ordinary thread only.
    OLD_SIGWINCH_ACTION_VERSION.fetch_add(1, Ordering::SeqCst);
    OLD_SIGWINCH_HANDLER.store(action.sa_sigaction, Ordering::SeqCst);
    OLD_SIGWINCH_FLAGS.store(action.sa_flags, Ordering::SeqCst);
    OLD_SIGWINCH_ACTION_VERSION.fetch_add(1, Ordering::SeqCst);
}

#[cfg(unix)]
fn load_sigwinch_handler() -> Option<(usize, libc::c_int)> {
    let before = OLD_SIGWINCH_ACTION_VERSION.load(Ordering::SeqCst);
    if before & 1 != 0 {
        return None;
    }
    let handler = OLD_SIGWINCH_HANDLER.load(Ordering::SeqCst);
    let flags = OLD_SIGWINCH_FLAGS.load(Ordering::SeqCst);
    (OLD_SIGWINCH_ACTION_VERSION.load(Ordering::SeqCst) == before).then_some((handler, flags))
}

#[cfg(unix)]
fn same_sigwinch_callback_action(first: &libc::sigaction, second: &libc::sigaction) -> bool {
    first.sa_sigaction == second.sa_sigaction && first.sa_flags == second.sa_flags
}

#[cfg(unix)]
extern "C" fn handle_sigwinch_siginfo(
    signal: libc::c_int,
    info: *mut libc::siginfo_t,
    context: *mut libc::c_void,
) {
    SIGWINCH_RECEIVED.store(true, Ordering::SeqCst);
    notify_signal_wake();
    if OLD_SIGWINCH_SAVED.load(Ordering::SeqCst)
        && let Some((handler, flags)) = load_sigwinch_handler()
    {
        unsafe { call_saved_signal_action(signal, handler, flags, info, context) };
    }
}

#[cfg(unix)]
unsafe fn call_saved_signal_action(
    signal: libc::c_int,
    handler: usize,
    flags: libc::c_int,
    info: *mut libc::siginfo_t,
    context: *mut libc::c_void,
) {
    if handler == libc::SIG_DFL || handler == libc::SIG_IGN || handler == 0 {
        return;
    }
    if flags & libc::SA_SIGINFO != 0 {
        let callback: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) =
            unsafe { std::mem::transmute(handler) };
        callback(signal, info, context);
    } else {
        let callback: extern "C" fn(libc::c_int) = unsafe { std::mem::transmute(handler) };
        callback(signal);
    }
}

#[cfg(unix)]
extern "C" fn handle_readline_signal(signal: libc::c_int) {
    for (index, handled_signal) in READLINE_SIGNALS.iter().copied().enumerate() {
        if handled_signal == signal {
            READLINE_SIGNALS_RECEIVED[index].store(true, Ordering::SeqCst);
            break;
        }
    }
    notify_signal_wake();
}

#[cfg(unix)]
fn install_signal_handlers(catch_signals: bool, catch_sigwinch: bool) -> bool {
    if !catch_signals && !catch_sigwinch {
        return false;
    }
    // One process-global install state covers both groups. Restoration uses
    // the saved-action flags, not policy that may have changed since entry.
    if SIGNAL_HANDLERS_INSTALLED.swap(true, Ordering::SeqCst) {
        return false;
    }
    let mut caller_sigint_handler = false;
    unsafe {
        if catch_sigwinch {
            let mut previous_action: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(libc::SIGWINCH, std::ptr::null(), &mut previous_action) == 0
                && previous_action.sa_sigaction != libc::SIG_IGN
            {
                // Publish before installing the wrapper, so a signal delivered
                // immediately after sigaction cannot observe an uninitialized
                // saved action.
                publish_sigwinch_action(&previous_action);
                OLD_SIGWINCH_SAVED.store(true, Ordering::SeqCst);
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = handle_sigwinch_siginfo as *const () as usize;
                // Let the kernel apply the saved handler's mask on entry, so
                // the chained callback needs no mutable mask snapshot.
                action.sa_mask = previous_action.sa_mask;
                action.sa_flags = libc::SA_SIGINFO;
                let mut old_action: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(libc::SIGWINCH, &action, &mut old_action) == 0 {
                    if old_action.sa_sigaction == libc::SIG_IGN {
                        // Preserve an embedder disposition changed concurrently
                        // with installation, including an ignored disposition.
                        libc::sigaction(libc::SIGWINCH, &old_action, std::ptr::null_mut());
                        OLD_SIGWINCH_SAVED.store(false, Ordering::SeqCst);
                    } else {
                        std::ptr::addr_of_mut!(OLD_SIGWINCH_ACTION)
                            .write(std::mem::MaybeUninit::new(old_action));
                        if !same_sigwinch_callback_action(&previous_action, &old_action) {
                            publish_sigwinch_action(&old_action);
                        }
                    }
                } else {
                    OLD_SIGWINCH_SAVED.store(false, Ordering::SeqCst);
                }
            }
        }
        if !catch_signals {
            return false;
        }
        for (idx, signal) in READLINE_SIGNALS.iter().copied().enumerate() {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handle_readline_signal as *const () as usize;
            libc::sigemptyset(&mut action.sa_mask);
            action.sa_flags = 0;
            let mut old_action: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(signal, &action, &mut old_action) == 0 {
                if old_action.sa_sigaction == libc::SIG_IGN {
                    libc::sigaction(signal, &old_action, std::ptr::null_mut());
                } else {
                    if signal == libc::SIGINT {
                        caller_sigint_handler = old_action.sa_sigaction != libc::SIG_DFL
                            && old_action.sa_sigaction != 0;
                    }
                    OLD_SIGNAL_ACTIONS[idx].write(old_action);
                    OLD_SIGNAL_ACTION_SAVED[idx].store(true, Ordering::SeqCst);
                }
            }
        }
    }
    caller_sigint_handler
}

#[cfg(unix)]
fn restore_signal_handlers() {
    if !SIGNAL_HANDLERS_INSTALLED.swap(false, Ordering::SeqCst) {
        return;
    }
    unsafe {
        if OLD_SIGWINCH_SAVED.swap(false, Ordering::SeqCst) {
            let old_action = std::ptr::addr_of!(OLD_SIGWINCH_ACTION).cast::<libc::sigaction>();
            libc::sigaction(libc::SIGWINCH, old_action, std::ptr::null_mut());
        }
        for (idx, signal) in READLINE_SIGNALS.iter().copied().enumerate() {
            if OLD_SIGNAL_ACTION_SAVED[idx].swap(false, Ordering::SeqCst) {
                let old_action = OLD_SIGNAL_ACTIONS[idx].as_ptr();
                libc::sigaction(signal, old_action, std::ptr::null_mut());
            }
        }
    }
}

#[cfg(unix)]
fn tty_special_bindings() -> Vec<(u8, &'static str)> {
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    let rc = unsafe { libc::tcgetattr(libc::STDIN_FILENO, termios.as_mut_ptr()) };
    if rc != 0 {
        return Vec::new();
    }
    let termios = unsafe { termios.assume_init() };
    let mut bindings = Vec::new();
    push_tty_binding(
        &mut bindings,
        termios.c_cc[libc::VERASE],
        "backward-delete-char",
    );
    push_tty_binding(
        &mut bindings,
        termios.c_cc[libc::VKILL],
        "unix-line-discard",
    );
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "linux"))]
    push_tty_binding(
        &mut bindings,
        termios.c_cc[libc::VWERASE],
        "unix-word-rubout",
    );
    push_tty_binding(&mut bindings, termios.c_cc[libc::VEOF], "end-of-file");
    push_tty_binding(&mut bindings, termios.c_cc[libc::VINTR], "abort");
    bindings
}

/// Rounds `poll`'s millisecond timeout up and caps its integer range. The
/// caller rechecks the original deadline after each capped wait.
#[cfg(unix)]
fn poll_timeout_millis(timeout: Option<Duration>) -> i32 {
    timeout.map_or(-1, |duration| {
        let millis = duration.as_nanos().saturating_add(999_999) / 1_000_000;
        millis.min(i32::MAX as u128) as i32
    })
}

/// Polls until input is ready or the original finite deadline expires.
/// The injected clock and poll make capped-wait rechecks deterministic to test.
#[cfg(unix)]
fn poll_for_input(
    timeout: Option<Duration>,
    mut elapsed: impl FnMut() -> Duration,
    mut poll: impl FnMut(i32) -> i32,
    mut pending_event: impl FnMut() -> io::Result<Option<TerminalEvent>>,
) -> io::Result<Option<TerminalEvent>> {
    loop {
        if let Some(event) = pending_event()? {
            return Ok(Some(event));
        }
        let remaining = timeout.map(|duration| duration.saturating_sub(elapsed()));
        let ready = poll(poll_timeout_millis(remaining));
        if ready < 0 {
            return Err(io::Error::last_os_error());
        }
        if ready == 0 {
            if timeout.is_some_and(|duration| elapsed() >= duration) {
                if let Some(event) = pending_event()? {
                    return Ok(Some(event));
                }
                return Ok(Some(TerminalEvent::Timeout));
            }
            continue;
        }
        return Ok(None);
    }
}

/// Reads the available input as one batch.
///
/// GNU Readline reads the input that is available, processes it character by
/// character, and redisplays once, so a pasted or piped line scrolls like
/// GNU's batch and not like bytewise input. The batch is the input the
/// terminal holds: the read continues while the terminal still has bytes, and
/// a short read ends the batch. The read never waits for input the terminal
/// does not hold.
///
/// A signal that arrives with the input is reported before the data, like
/// GNU Readline, which reads one character at a time and sees the signal
/// first. The data waits in `pending` for the next read.
#[cfg(unix)]
fn read_raw_event(
    timeout: Option<Duration>,
    pending: &mut Vec<u8>,
    display_stream: DisplayStream,
    watch_signals: bool,
    in_flight_signals: &[bool; READLINE_SIGNALS.len()],
) -> io::Result<TerminalEvent> {
    let started = Instant::now();
    // A terminal that does not own raw mode must not drain another terminal's
    // process-wide signal wake pipe or flags.
    let wake_fd = if watch_signals {
        SIGNAL_WAKE_READ_FD.load(Ordering::SeqCst)
    } else {
        -1
    };
    let mut fds = [libc::STDIN_FILENO, wake_fd].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    match poll_for_input(
        timeout,
        || started.elapsed(),
        |timeout_ms| {
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout_ms) };
            // Wake alone means recheck pending flags against the same deadline.
            if ready > 0 && fds[0].revents == 0 {
                0
            } else {
                ready
            }
        },
        || {
            if !watch_signals {
                return Ok(None);
            }
            drain_signal_wake();
            if SIGWINCH_RECEIVED.swap(false, Ordering::SeqCst) {
                return current_resize_event(display_stream).map(Some);
            }
            Ok(pending_signal_event(in_flight_signals))
        },
    ) {
        Ok(Some(event)) => return Ok(event),
        Ok(None) => {}
        Err(err) => {
            if watch_signals
                && err.kind() != io::ErrorKind::Interrupted
                && let Some(event) = pending_signal_event(in_flight_signals)
            {
                return Ok(event);
            }
            return read_error_event(err, display_stream, watch_signals, in_flight_signals);
        }
    }
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = unsafe {
            libc::read(
                libc::STDIN_FILENO,
                chunk.as_mut_ptr().cast::<libc::c_void>(),
                chunk.len(),
            )
        };
        if read < 0 {
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
            if watch_signals && let Some(event) = pending_signal_event(in_flight_signals) {
                *pending = buf;
                return Ok(event);
            }
            if buf.is_empty() {
                return read_error_event(err, display_stream, watch_signals, in_flight_signals);
            }
            // The interruption ended the batch; the data is delivered and
            // the next read reports the interruption.
            break;
        }
        if read == 0 {
            if buf.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "terminal input reached EOF",
                ));
            }
            break;
        }
        buf.extend_from_slice(&chunk[..read as usize]);
        if read < chunk.len() as isize {
            // The terminal holds no more input, so the batch is complete.
            break;
        }
        if !stdin_holds_input() {
            // The read filled the buffer and the terminal holds no more
            // input. The batch is the input the terminal already holds,
            // so the read does not wait for more.
            break;
        }
    }
    if watch_signals && let Some(event) = pending_signal_event(in_flight_signals) {
        *pending = buf;
        return Ok(event);
    }
    Ok(TerminalEvent::Bytes(buf))
}

/// Reports whether the terminal holds input that can be read now.
///
/// The batch is the input the terminal already holds, so a read that filled
/// its buffer ends the batch instead of waiting for more input.
#[cfg(unix)]
fn stdin_holds_input() -> bool {
    let mut pollfd = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe { libc::poll(&mut pollfd, 1, 0) > 0 }
}

#[cfg(unix)]
fn read_error_event(
    err: io::Error,
    display_stream: DisplayStream,
    watch_signals: bool,
    in_flight_signals: &[bool; READLINE_SIGNALS.len()],
) -> io::Result<TerminalEvent> {
    if err.kind() != io::ErrorKind::Interrupted {
        return Err(err);
    }
    if watch_signals && SIGWINCH_RECEIVED.swap(false, Ordering::SeqCst) {
        return current_resize_event(display_stream);
    }
    if watch_signals && let Some(event) = pending_signal_event(in_flight_signals) {
        return Ok(event);
    }
    // An embedder-owned handler may have interrupted poll/read without
    // setting our flags. Wake the editor so it rechecks Hooks::check_signals
    // without treating the interruption as a key-sequence timeout.
    Ok(TerminalEvent::Wakeup)
}

#[cfg(unix)]
fn pending_signal_event(
    in_flight_signals: &[bool; READLINE_SIGNALS.len()],
) -> Option<TerminalEvent> {
    READLINE_SIGNALS
        .iter()
        .zip(READLINE_SIGNALS_RECEIVED.iter())
        .zip(in_flight_signals)
        .find_map(|((&signal, pending), in_flight)| {
            (!in_flight)
                .then(|| pending.swap(false, Ordering::SeqCst))
                .filter(|received| *received)
                .map(|_| TerminalEvent::Signal(signal))
        })
}

#[cfg(unix)]
fn current_resize_event(display_stream: DisplayStream) -> io::Result<TerminalEvent> {
    query_terminal_size(display_stream).map(|size| TerminalEvent::SignalResize {
        signal: libc::SIGWINCH,
        size,
    })
}

#[cfg(unix)]
fn query_terminal_size(display_stream: DisplayStream) -> io::Result<TerminalSize> {
    let display_fd = match display_stream {
        DisplayStream::Stdout => libc::STDOUT_FILENO,
        DisplayStream::Stderr => libc::STDERR_FILENO,
    };
    if let Ok(size) = query_terminal_size_fd(display_fd) {
        return Ok(size);
    }
    let stdin = io::stdin();
    if let Ok(size) = query_terminal_size_fd(stdin.as_raw_fd()) {
        return Ok(size);
    }
    let tty = std::fs::OpenOptions::new().read(true).open("/dev/tty")?;
    query_terminal_size_fd(tty.as_raw_fd())
}

#[cfg(unix)]
fn query_terminal_size_fd(fd: std::os::fd::RawFd) -> io::Result<TerminalSize> {
    let mut winsize = std::mem::MaybeUninit::<libc::winsize>::zeroed();
    let rc = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, winsize.as_mut_ptr()) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let winsize = unsafe { winsize.assume_init() };
    Ok(TerminalSize {
        columns: winsize.ws_col,
        rows: winsize.ws_row,
    })
}

#[cfg(not(any(unix, windows)))]
fn query_terminal_size(_display_stream: DisplayStream) -> io::Result<TerminalSize> {
    // Err.
    Err(unsupported_terminal_io())
}

#[cfg(not(any(unix, windows)))]
fn unsupported_terminal_io() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "terminal input is not supported on this platform",
    )
}
#[cfg(unix)]
fn push_tty_binding(
    bindings: &mut Vec<(u8, &'static str)>,
    value: libc::cc_t,
    command: &'static str,
) {
    if value != libc::_POSIX_VDISABLE as libc::cc_t {
        bindings.push((value, command));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::{
        DisplayStream, READLINE_SIGNALS, SIGWINCH_RECEIVED, TerminalEvent, TerminalSize,
        poll_for_input, poll_timeout_millis, prepare_readline_termios, read_error_event,
    };
    use std::time::Duration;

    const RESIZE_PROBE_ENV: &str = "SUSHLINE_READ_ERROR_RESIZE_PROBE";
    const RESIZE_ROWS: u16 = 29;
    const RESIZE_COLUMNS: u16 = 93;

    #[test]
    fn poll_timeout_rounds_up_and_caps() {
        assert_eq!(poll_timeout_millis(None), -1);
        assert_eq!(poll_timeout_millis(Some(Duration::ZERO)), 0);
        assert_eq!(poll_timeout_millis(Some(Duration::from_nanos(1))), 1);
        assert_eq!(poll_timeout_millis(Some(Duration::from_micros(999))), 1);
        assert_eq!(poll_timeout_millis(Some(Duration::from_millis(1))), 1);
        assert_eq!(poll_timeout_millis(Some(Duration::from_micros(1001))), 2);
        assert_eq!(
            poll_timeout_millis(Some(Duration::from_millis(i32::MAX as u64 + 1))),
            i32::MAX
        );
    }

    #[test]
    fn capped_poll_rechecks_the_original_deadline() {
        use std::cell::Cell;

        let timeout = Duration::from_secs(50 * 24 * 60 * 60);
        let capped_poll = Duration::from_millis(i32::MAX as u64);
        let elapsed = Cell::new(Duration::ZERO);
        let poll_count = Cell::new(0);
        let mut poll_timeouts = Vec::new();
        let event = poll_for_input(
            Some(timeout),
            || elapsed.get(),
            |poll_timeout| {
                poll_timeouts.push(poll_timeout);
                poll_count.set(poll_count.get() + 1);
                elapsed.set(if poll_count.get() == 1 {
                    capped_poll
                } else {
                    timeout
                });
                0
            },
            || Ok(None),
        )
        .unwrap();

        assert_eq!(event, Some(TerminalEvent::Timeout));
        assert_eq!(poll_count.get(), 2);
        assert_eq!(poll_timeouts, [i32::MAX, i32::MAX]);
    }

    #[test]
    fn interrupted_resize_child_probe() {
        if std::env::var(RESIZE_PROBE_ENV).as_deref() != Ok("1") {
            return;
        }
        SIGWINCH_RECEIVED.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            read_error_event(
                std::io::Error::from_raw_os_error(libc::EINTR),
                DisplayStream::Stdout,
                true,
                &[false; READLINE_SIGNALS.len()],
            )
            .unwrap(),
            TerminalEvent::SignalResize {
                signal: libc::SIGWINCH,
                size: TerminalSize {
                    columns: RESIZE_COLUMNS,
                    rows: RESIZE_ROWS,
                },
            }
        );
        assert_eq!(
            read_error_event(
                std::io::Error::from_raw_os_error(libc::EINTR),
                DisplayStream::Stdout,
                true,
                &[false; READLINE_SIGNALS.len()],
            )
            .unwrap(),
            TerminalEvent::Wakeup,
            "the pending resize is consumed once"
        );
    }

    #[test]
    fn interrupted_read_reports_pending_resize_from_pty() {
        use std::os::fd::{FromRawFd, OwnedFd};
        use std::process::{Command, Stdio};

        let mut master = -1;
        let mut slave = -1;
        let size = libc::winsize {
            ws_row: RESIZE_ROWS,
            ws_col: RESIZE_COLUMNS,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        assert_eq!(
            unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    &size,
                )
            },
            0,
            "open PTY for isolated resize-error probe"
        );
        let _master = unsafe { OwnedFd::from_raw_fd(master) };
        let slave = unsafe { OwnedFd::from_raw_fd(slave) };
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "terminal::tests::interrupted_resize_child_probe",
                "--exact",
                "--nocapture",
            ])
            .env(RESIZE_PROBE_ENV, "1")
            .stdin(Stdio::from(slave))
            .output()
            .expect("spawn isolated resize-error probe");
        assert!(
            output.status.success(),
            "resize-error probe failed: {:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn interrupted_poll_or_read_without_caught_event_yields_wakeup() {
        // Without a pending caught event, syscall EINTR yields an early wake;
        // the isolated child probe above covers pending SIGWINCH.
        assert_eq!(
            read_error_event(
                std::io::Error::from_raw_os_error(libc::EINTR),
                DisplayStream::Stdout,
                true,
                &[false; READLINE_SIGNALS.len()],
            )
            .unwrap(),
            TerminalEvent::Wakeup
        );
        assert_eq!(
            read_error_event(
                std::io::Error::from_raw_os_error(libc::EIO),
                DisplayStream::Stdout,
                false,
                &[false; READLINE_SIGNALS.len()],
            )
            .unwrap_err()
            .raw_os_error(),
            Some(libc::EIO),
            "other I/O errors must not become timeouts"
        );
    }

    #[test]
    fn synthetic_eight_bit_mode_prepares_strip_flags_by_character_size_and_meta() {
        unsafe {
            let mut cs8: libc::termios = std::mem::zeroed();
            cs8.c_cflag = libc::CS8;
            cs8.c_iflag = libc::ISTRIP | libc::INPCK | libc::IXON;
            prepare_readline_termios(&mut cs8, false);
            assert_eq!(cs8.c_iflag & libc::ISTRIP, 0, "CS8 must clear ISTRIP");
            assert_eq!(cs8.c_iflag & libc::INPCK, 0, "CS8 must clear INPCK");

            let mut cs7: libc::termios = std::mem::zeroed();
            cs7.c_cflag = libc::CS7;
            cs7.c_iflag = libc::ISTRIP | libc::INPCK;
            prepare_readline_termios(&mut cs7, false);
            assert_ne!(cs7.c_iflag & libc::ISTRIP, 0);
            assert_ne!(cs7.c_iflag & libc::INPCK, 0);

            prepare_readline_termios(&mut cs7, true);
            assert_eq!(cs7.c_iflag & libc::ISTRIP, 0, "CS7+meta must clear ISTRIP");
            assert_eq!(cs7.c_iflag & libc::INPCK, 0, "CS7+meta must clear INPCK");
        }
    }
}
