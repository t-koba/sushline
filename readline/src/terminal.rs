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
use std::time::Duration;

pub(crate) mod escape;
mod terminfo;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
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
    pending_signals: [bool; unix::READLINE_SIGNAL_COUNT],
    /// Signal deliveries that must retain ownership until the saved action is
    /// invoked and the editor acknowledges the event.
    #[cfg(unix)]
    in_flight_signals: [bool; unix::READLINE_SIGNAL_COUNT],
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
            pending_signals: [false; unix::READLINE_SIGNAL_COUNT],
            #[cfg(unix)]
            in_flight_signals: [false; unix::READLINE_SIGNAL_COUNT],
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
        unix::drop_terminal(self);
        #[cfg(not(unix))]
        {
            let _ = self.restore_mode();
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
            unix::enter_raw_mode(self)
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
        #[cfg(unix)]
        {
            unix::restore_mode(self)
        }
        #[cfg(windows)]
        {
            if self.raw {
                let result = self.console.restore();
                self.raw = self.console.active();
                result?;
            }
            Ok(())
        }
        #[cfg(not(any(unix, windows)))]
        {
            if self.raw {
                Err(unsupported_terminal_io())
            } else {
                Ok(())
            }
        }
    }

    fn reraise_caught_sigint(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        {
            unix::reraise_caught_sigint(self)
        }
        #[cfg(not(unix))]
        {
            Ok(())
        }
    }

    fn prepare_signal_redelivery(&mut self, signal: i32) {
        #[cfg(unix)]
        unix::prepare_signal_redelivery(self, signal);
        #[cfg(not(unix))]
        let _ = signal;
    }

    fn acknowledge_signal(&mut self, signal: i32) {
        #[cfg(unix)]
        unix::acknowledge_signal(self, signal);
        #[cfg(not(unix))]
        let _ = signal;
    }

    fn redeliver_pending_signals(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        {
            unix::redeliver_pending_signals(self)
        }
        #[cfg(not(unix))]
        {
            Ok(())
        }
    }

    fn read_event(&mut self, timeout: Option<Duration>) -> io::Result<TerminalEvent> {
        #[cfg(unix)]
        {
            unix::read_event(self, timeout)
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
        #[cfg(unix)]
        {
            unix::diagnostics_use_terminal(self.display_stream)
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
        #[cfg(unix)]
        {
            unix::query_terminal_size(self.display_stream)
        }
        #[cfg(not(any(unix, windows)))]
        {
            query_terminal_size(self.display_stream)
        }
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
        {
            unix::set_meta_key_enabled(self, enabled)
        }
        #[cfg(not(unix))]
        {
            let _ = enabled;
            Ok(())
        }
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
        unix::tty_special_bindings()
    }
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
