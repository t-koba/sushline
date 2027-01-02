//! Unix terminal mode, signal and input backend.
//!
//! Process-wide signal ownership and raw-mode state live here; `terminal.rs`
//! owns the public backend and dispatches Unix operations to this module.

use super::terminfo::terminfo_meta_key_sequence;
use super::{DisplayStream, Terminal, TerminalEvent, TerminalIo, TerminalSize};
use std::io;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub(super) fn drop_terminal(terminal: &mut Terminal) {
    let _ = terminal.set_meta_key_enabled(false);
    let restored = if terminal.raw {
        // A live owner can retry a failed restore, but destruction cannot.
        // Release the process-global lease and handlers even when the
        // terminal itself could not be restored.
        if terminal.restore_mode().is_err() {
            terminal.release_raw_lease(false);
            false
        } else {
            true
        }
    } else {
        true
    };
    if restored {
        let _ = terminal.redeliver_pending_signals();
    }
}

pub(super) fn enter_raw_mode(terminal: &mut Terminal) -> io::Result<()> {
    // A non-terminal input stream has no line discipline to change and
    // delivers no terminal-generated signals. Read its bytes as they come
    // and let the editor's normal key processing decide their meaning, as
    // GNU Readline does when its input stream is not a tty.
    if !terminal.input_is_terminal {
        return Ok(());
    }
    let acquired_lease = if terminal.lease_held {
        false
    } else if RAW_TERMINAL_ACTIVE
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        terminal.lease_held = true;
        true
    } else {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "another built-in terminal already holds raw mode or pending signals",
        ));
    };
    // Acquire terminal state before installing process-global handlers so a
    // failed first entry releases its lease. A terminal that retains pending
    // signals keeps its existing lease across a failed re-entry until cleanup.
    if let Err(error) = enable_readline_mode(
        &mut terminal.saved_termios,
        terminal.input_meta_enabled,
        terminal.catch_signals || terminal.catch_sigwinch,
    ) {
        if acquired_lease {
            terminal.lease_held = false;
            RAW_TERMINAL_ACTIVE.store(false, Ordering::SeqCst);
        }
        return Err(error);
    }
    if acquired_lease {
        terminal.caught_sigint = false;
    }
    terminal.caller_sigint_handler =
        install_signal_handlers(terminal.catch_signals, terminal.catch_sigwinch);
    terminal.raw = true;
    Ok(())
}

pub(super) fn restore_mode(terminal: &mut Terminal) -> io::Result<()> {
    if !terminal.raw {
        return Ok(());
    }
    let result = restore_readline_mode(&mut terminal.saved_termios);
    if result.is_ok() {
        terminal.release_raw_lease(true);
    }
    result
}

pub(super) fn reraise_caught_sigint(terminal: &mut Terminal) -> io::Result<()> {
    terminal.caught_sigint |= std::mem::take(&mut terminal.pending_signals[SIGINT_SIGNAL_INDEX]);
    if !std::mem::take(&mut terminal.caught_sigint) {
        return Ok(());
    }
    terminal.in_flight_signals[SIGINT_SIGNAL_INDEX] = false;
    let mut redeliver = terminal.caller_sigint_handler;
    if terminal.reraise_sigint_default && !redeliver {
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
    Ok(())
}

pub(super) fn prepare_signal_redelivery(terminal: &mut Terminal, signal: i32) {
    if let Some(index) = READLINE_SIGNALS
        .iter()
        .position(|&handled| handled == signal)
    {
        terminal.in_flight_signals[index] = true;
    } else if signal == libc::SIGWINCH {
        terminal.in_flight_sigwinch = true;
    }
}

pub(super) fn acknowledge_signal(terminal: &mut Terminal, signal: i32) {
    if let Some(index) = READLINE_SIGNALS
        .iter()
        .position(|&handled| handled == signal)
    {
        terminal.pending_signals[index] = false;
        terminal.in_flight_signals[index] = false;
    } else if signal == libc::SIGWINCH {
        terminal.in_flight_sigwinch = false;
    }
}

pub(super) fn redeliver_pending_signals(terminal: &mut Terminal) -> io::Result<()> {
    if terminal.raw {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "cannot re-deliver signals while terminal mode is active",
        ));
    }
    let mut first_error = reraise_caught_sigint(terminal).err();
    terminal.pending_sigwinch = false;
    let redeliver_sigwinch = std::mem::take(&mut terminal.in_flight_sigwinch);
    for (index, signal) in READLINE_SIGNALS.iter().copied().enumerate() {
        if index == SIGINT_SIGNAL_INDEX {
            continue;
        }
        let pending = std::mem::take(&mut terminal.pending_signals[index]);
        let in_flight = std::mem::take(&mut terminal.in_flight_signals[index]);
        if !pending && !in_flight {
            continue;
        }
        if unsafe { libc::raise(signal) } != 0 && first_error.is_none() {
            first_error = Some(io::Error::last_os_error());
        }
    }
    if redeliver_sigwinch && unsafe { libc::raise(libc::SIGWINCH) } != 0 && first_error.is_none() {
        first_error = Some(io::Error::last_os_error());
    }
    if terminal.lease_held {
        terminal.lease_held = false;
        RAW_TERMINAL_ACTIVE.store(false, Ordering::SeqCst);
    }
    first_error.map_or(Ok(()), Err)
}

pub(super) fn read_event(
    terminal: &mut Terminal,
    timeout: Option<Duration>,
) -> io::Result<TerminalEvent> {
    if std::mem::take(&mut terminal.pending_sigwinch) {
        return current_resize_event(terminal.display_stream);
    }
    if let Some(signal) = terminal.take_pending_signal() {
        if signal == libc::SIGINT {
            terminal.caught_sigint = true;
        }
        return Ok(TerminalEvent::Signal(signal));
    }
    if !terminal.pending.is_empty() {
        return Ok(TerminalEvent::Bytes(std::mem::take(&mut terminal.pending)));
    }
    let event = read_raw_event(
        timeout,
        &mut terminal.pending,
        terminal.display_stream,
        terminal.raw,
        &terminal.in_flight_signals,
    )?;
    if let TerminalEvent::Signal(signal) = event {
        if let Some(index) = READLINE_SIGNALS
            .iter()
            .position(|&handled| handled == signal)
        {
            terminal.in_flight_signals[index] = true;
        }
        if signal == libc::SIGINT {
            terminal.caught_sigint = true;
        }
    }
    Ok(event)
}

pub(super) fn diagnostics_use_terminal(display_stream: DisplayStream) -> bool {
    let display_fd = match display_stream {
        DisplayStream::Stdout => libc::STDOUT_FILENO,
        DisplayStream::Stderr => libc::STDERR_FILENO,
    };
    same_device(display_fd, libc::STDERR_FILENO)
}

pub(super) fn set_meta_key_enabled(terminal: &mut Terminal, enabled: bool) -> io::Result<()> {
    if let Some(sequence) = terminfo_meta_key_sequence(terminal.meta_key_mode_enabled, enabled) {
        terminal.write_bytes(&sequence)?;
        terminal.meta_key_mode_enabled = enabled;
    }
    Ok(())
}

impl Terminal {
    fn take_pending_signal(&mut self) -> Option<libc::c_int> {
        for (index, signal) in READLINE_SIGNALS.iter().copied().enumerate() {
            if !self.in_flight_signals[index] && std::mem::take(&mut self.pending_signals[index]) {
                self.in_flight_signals[index] = true;
                return Some(signal);
            }
        }
        None
    }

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

/// Reports whether two file descriptors name the same device and inode.
///
/// Two descriptors for the same terminal share its screen, so a diagnostic
/// written through one of them moves the cursor the other one tracks.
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
pub(super) const READLINE_SIGNAL_COUNT: usize = READLINE_SIGNALS.len();
const SIGINT_SIGNAL_INDEX: usize = 0; // SIGINT is first in READLINE_SIGNALS.
static SIGWINCH_RECEIVED: AtomicBool = AtomicBool::new(false);
// One slot per signal coalesces repeats without losing distinct signal kinds.
static READLINE_SIGNALS_RECEIVED: [AtomicBool; READLINE_SIGNALS.len()] =
    [const { AtomicBool::new(false) }; READLINE_SIGNALS.len()];
static RAW_TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);
static SIGNAL_HANDLERS_INSTALLED: AtomicBool = AtomicBool::new(false);
static OLD_SIGWINCH_SAVED: AtomicBool = AtomicBool::new(false);
static OLD_SIGWINCH_ACTION_VERSION: AtomicUsize = AtomicUsize::new(0);
static OLD_SIGWINCH_HANDLER: AtomicUsize = AtomicUsize::new(0);
static OLD_SIGWINCH_FLAGS: AtomicI32 = AtomicI32::new(0);
static mut OLD_SIGWINCH_ACTION: std::mem::MaybeUninit<libc::sigaction> =
    std::mem::MaybeUninit::uninit();
static mut OLD_SIGNAL_ACTIONS: [std::mem::MaybeUninit<libc::sigaction>; READLINE_SIGNALS.len()] =
    [std::mem::MaybeUninit::uninit(); READLINE_SIGNALS.len()];
static OLD_SIGNAL_ACTION_SAVED: [AtomicBool; READLINE_SIGNALS.len()] =
    [const { AtomicBool::new(false) }; READLINE_SIGNALS.len()];
static SIGNAL_WAKE_READ_FD: AtomicI32 = AtomicI32::new(-1);
static SIGNAL_WAKE_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

/// The raw-mode lease serializes creation before any handler is installed.
/// Keep both ends for the process lifetime: a handler on another thread may
/// still be writing after restoration, so neither descriptor can be reused.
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

fn publish_sigwinch_action(action: &libc::sigaction) {
    // Only the callback pointer and flags are read by the asynchronous handler.
    // Publish those fields atomically; retain the full action for restoration
    // on the ordinary thread only.
    OLD_SIGWINCH_ACTION_VERSION.fetch_add(1, Ordering::SeqCst);
    OLD_SIGWINCH_HANDLER.store(action.sa_sigaction, Ordering::SeqCst);
    OLD_SIGWINCH_FLAGS.store(action.sa_flags, Ordering::SeqCst);
    OLD_SIGWINCH_ACTION_VERSION.fetch_add(1, Ordering::SeqCst);
}

fn load_sigwinch_handler() -> Option<(usize, libc::c_int)> {
    let before = OLD_SIGWINCH_ACTION_VERSION.load(Ordering::SeqCst);
    if before & 1 != 0 {
        return None;
    }
    let handler = OLD_SIGWINCH_HANDLER.load(Ordering::SeqCst);
    let flags = OLD_SIGWINCH_FLAGS.load(Ordering::SeqCst);
    (OLD_SIGWINCH_ACTION_VERSION.load(Ordering::SeqCst) == before).then_some((handler, flags))
}

fn same_sigwinch_callback_action(first: &libc::sigaction, second: &libc::sigaction) -> bool {
    first.sa_sigaction == second.sa_sigaction && first.sa_flags == second.sa_flags
}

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

extern "C" fn handle_readline_signal(signal: libc::c_int) {
    for (index, handled_signal) in READLINE_SIGNALS.iter().copied().enumerate() {
        if handled_signal == signal {
            READLINE_SIGNALS_RECEIVED[index].store(true, Ordering::SeqCst);
            break;
        }
    }
    notify_signal_wake();
}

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

pub(super) fn tty_special_bindings() -> Vec<(u8, &'static str)> {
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
fn poll_timeout_millis(timeout: Option<Duration>) -> i32 {
    timeout.map_or(-1, |duration| {
        let millis = duration.as_nanos().saturating_add(999_999) / 1_000_000;
        millis.min(i32::MAX as u128) as i32
    })
}

/// Polls until input is ready or the original finite deadline expires.
/// The injected clock and poll make capped-wait rechecks deterministic to test.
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
fn stdin_holds_input() -> bool {
    let mut pollfd = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe { libc::poll(&mut pollfd, 1, 0) > 0 }
}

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

fn current_resize_event(display_stream: DisplayStream) -> io::Result<TerminalEvent> {
    query_terminal_size(display_stream).map(|size| TerminalEvent::SignalResize {
        signal: libc::SIGWINCH,
        size,
    })
}

pub(super) fn query_terminal_size(display_stream: DisplayStream) -> io::Result<TerminalSize> {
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

fn push_tty_binding(
    bindings: &mut Vec<(u8, &'static str)>,
    value: libc::cc_t,
    command: &'static str,
) {
    if value != libc::_POSIX_VDISABLE as libc::cc_t {
        bindings.push((value, command));
    }
}

#[cfg(test)]
mod tests;
