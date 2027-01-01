mod common;

use common::MemoryTerminal;
#[cfg(unix)]
use readline::ReadlineResult;
use readline::{Config, Editor, History, HookEditor, Hooks, Prompt};
#[cfg(unix)]
use std::cell::Cell;

#[cfg(unix)]
fn termios_equal(first: &libc::termios, second: &libc::termios) -> bool {
    first.c_iflag == second.c_iflag
        && first.c_oflag == second.c_oflag
        && first.c_cflag == second.c_cflag
        && first.c_lflag == second.c_lflag
        && first.c_cc == second.c_cc
}

#[test]
fn signal_cleanup_and_reset_restore_terminal_modes() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set enable-bracketed-paste on")
        .unwrap();
    line.reset_after_signal().unwrap();
    line.cleanup_after_signal().unwrap();
    assert!(line.terminal().out.contains("\x1b[?2004h"));
    assert!(line.terminal().out.contains("\x1b[?2004l"));
    assert_eq!(line.terminal().meta_enabled, vec![true, false]);
}

#[test]
fn hook_panic_restores_terminal_while_editor_remains_alive() {
    use readline::{TerminalEvent, TerminalIo, TerminalSize};
    use std::io;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::time::Duration;

    #[derive(Default)]
    struct TrackingTerminal {
        inner: MemoryTerminal,
        raw: bool,
        entries: usize,
        restores: usize,
        bracketed_paste: bool,
    }

    impl TerminalIo for TrackingTerminal {
        fn enter_raw_mode(&mut self) -> io::Result<()> {
            self.raw = true;
            self.entries += 1;
            Ok(())
        }

        fn restore_mode(&mut self) -> io::Result<()> {
            self.raw = false;
            self.restores += 1;
            Ok(())
        }

        fn read_event(&mut self, timeout: Option<Duration>) -> io::Result<TerminalEvent> {
            self.inner.read_event(timeout)
        }

        fn write(&mut self, text: &str) -> io::Result<()> {
            match text {
                "\x1b[?2004h" => self.bracketed_paste = true,
                "\x1b[?2004l" => self.bracketed_paste = false,
                _ => {}
            }
            self.inner.write(text)
        }

        fn write_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.inner.write_bytes(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.inner.flush()
        }

        fn size(&self) -> io::Result<TerminalSize> {
            self.inner.size()
        }

        fn clear_after_cursor(&mut self) -> io::Result<()> {
            self.inner.clear_after_cursor()
        }

        fn move_to_column(&mut self, column: u16) -> io::Result<()> {
            self.inner.move_to_column(column)
        }

        fn set_meta_key_enabled(&mut self, enabled: bool) -> io::Result<()> {
            self.inner.set_meta_key_enabled(enabled)
        }

        fn set_application_keypad_enabled(&mut self, enabled: bool) -> io::Result<()> {
            self.inner.set_application_keypad_enabled(enabled)
        }
    }

    struct PanickingHook;

    impl Hooks for PanickingHook {
        fn check_signals(&mut self, _editor: &mut HookEditor<'_>) -> Option<i32> {
            std::panic::panic_any("application hook panic");
        }
    }

    let terminal = TrackingTerminal {
        inner: MemoryTerminal::with_events(Vec::new()),
        ..TrackingTerminal::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str(
        "set enable-bracketed-paste on\nset enable-keypad on\nset enable-meta-key on",
    )
    .unwrap();

    let panic = catch_unwind(AssertUnwindSafe(|| {
        line.read_line(Prompt::new("> "), &mut PanickingHook)
    }))
    .expect_err("hook panic must propagate");
    assert_eq!(
        panic.downcast_ref::<&str>(),
        Some(&"application hook panic")
    );
    let terminal = line.terminal();
    assert_eq!(terminal.entries, 1);
    assert!(!terminal.raw);
    assert_eq!(terminal.restores, 1);
    assert!(terminal.inner.out.contains("\x1b[?2004h"));
    assert!(!terminal.bracketed_paste);
    assert_eq!(terminal.inner.keypad_enabled, [true, false]);
    assert_eq!(terminal.inner.meta_enabled, [true, false]);
}

#[cfg(unix)]
#[test]
fn hooks_can_report_pending_sigint() {
    struct SignalHook {
        pending: Cell<bool>,
    }

    impl Hooks for SignalHook {
        fn check_signals(&mut self, _editor: &mut HookEditor<'_>) -> Option<i32> {
            self.pending.replace(false).then_some(libc::SIGINT)
        }
    }

    let terminal = MemoryTerminal::with_events(Vec::new());
    let mut hooks = SignalHook {
        pending: Cell::new(true),
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Interrupted);
    assert!(line.terminal().out.contains("^C\r\n"));
}

#[cfg(unix)]
#[test]
fn failed_raw_entry_child_probe() {
    if std::env::var("SUSHLINE_FAILED_ENTRY_PROBE").as_deref() != Ok("1") {
        return;
    }
    use readline::{Terminal, TerminalIo};
    fn current_handler(signal: libc::c_int) -> usize {
        unsafe {
            let mut current: libc::sigaction = std::mem::zeroed();
            assert_eq!(
                libc::sigaction(signal, std::ptr::null(), &mut current),
                0,
                "query disposition"
            );
            current.sa_sigaction
        }
    }
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = libc::SIG_DFL;
        libc::sigemptyset(&mut action.sa_mask);
        action.sa_flags = 0;
        assert_eq!(
            libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut()),
            0,
            "set prior disposition"
        );
    }
    let before = current_handler(libc::SIGTERM);
    // Construct while stdin is still the terminal so raw-mode entry is
    // attempted, then hand the backend an unusable stream to make it fail.
    let mut terminal = Terminal::new();
    let pty_copy = unsafe { libc::dup(libc::STDIN_FILENO) };
    assert!(pty_copy >= 0, "dup PTY stdin");
    let null_fd = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDWR) };
    assert!(null_fd >= 0, "open /dev/null");
    assert_eq!(
        unsafe { libc::dup2(null_fd, libc::STDIN_FILENO) },
        libc::STDIN_FILENO,
        "redirect stdin to /dev/null"
    );
    unsafe { libc::close(null_fd) };
    assert!(
        terminal.enter_raw_mode().is_err(),
        "raw-mode entry on an unusable stream must fail"
    );
    assert_eq!(
        current_handler(libc::SIGTERM),
        before,
        "failed entry must not install handlers"
    );
    let _ = terminal.restore_mode();
    assert_eq!(
        current_handler(libc::SIGTERM),
        before,
        "restore after failed entry must preserve disposition"
    );
    drop(terminal);
    assert_eq!(
        current_handler(libc::SIGTERM),
        before,
        "Drop after failed entry must preserve disposition"
    );
    assert_eq!(
        unsafe { libc::dup2(pty_copy, libc::STDIN_FILENO) },
        libc::STDIN_FILENO,
        "restore PTY stdin"
    );
    unsafe { libc::close(pty_copy) };
    let mut retry = Terminal::new();
    retry
        .enter_raw_mode()
        .expect("failed entry must release the process-wide raw-mode lease");
    retry.restore_mode().unwrap();
}

#[cfg(unix)]
#[test]
fn failed_raw_entry_preserves_prior_disposition() {
    use std::os::fd::{FromRawFd, OwnedFd};

    if std::env::var("SUSHLINE_FAILED_ENTRY_PROBE").as_deref() == Ok("1") {
        return;
    }
    let mut master = -1;
    let mut slave = -1;
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
            )
        },
        0,
        "open PTY for isolated raw-entry probe"
    );
    let _master = unsafe { OwnedFd::from_raw_fd(master) };
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };
    let exe = std::env::current_exe().expect("current test exe");
    let output = std::process::Command::new(exe)
        .arg("failed_raw_entry_child_probe")
        .arg("--exact")
        .arg("--nocapture")
        .env("SUSHLINE_FAILED_ENTRY_PROBE", "1")
        .stdin(std::process::Stdio::from(slave))
        .output()
        .expect("spawn child probe");
    assert!(
        output.status.success(),
        "child probe failed: status {:?} stdout {:?} stderr {:?}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
mod terminal_signal_options {
    use super::termios_equal;
    use readline::{
        Config, Editor, History, HookEditor, Hooks, Prompt, ReadOptions, ReadlineResult,
        SigintPolicy, StartupEditor, Terminal, TerminalEvent, TerminalIo, TerminalSize,
    };
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    const PROBE_ENV: &str = "SUSHLINE_SIGNAL_OPTIONS_PROBE";
    const SIGINFO_PROBE_ENV: &str = "SUSHLINE_SIGWINCH_SIGINFO_PROBE";
    const RESIZE_SIZE_PROBE_ENV: &str = "SUSHLINE_SIGWINCH_SIZE_PROBE";
    const CONTROLLING_TTY_SIZE_PROBE_ENV: &str = "SUSHLINE_CONTROLLING_TTY_SIZE_PROBE";
    const DROP_RESTORE_PROBE_ENV: &str = "SUSHLINE_DROP_RESTORE_PROBE";
    const DISTINCT_SIGNAL_PROBE_ENV: &str = "SUSHLINE_DISTINCT_SIGNAL_PROBE";
    const PENDING_SIGNAL_OWNERSHIP_PROBE_ENV: &str = "SUSHLINE_PENDING_SIGNAL_OWNERSHIP_PROBE";
    const DELIVERED_SIGNAL_OWNERSHIP_PROBE_ENV: &str = "SUSHLINE_DELIVERED_SIGNAL_OWNERSHIP_PROBE";
    const RESIZE_OWNERSHIP_PROBE_ENV: &str = "SUSHLINE_RESIZE_OWNERSHIP_PROBE";
    const INTERRUPTED_PENDING_PROBE_ENV: &str = "SUSHLINE_INTERRUPTED_PENDING_PROBE";
    const RESIZE_TEST_ROWS: u16 = 31;
    const RESIZE_TEST_COLUMNS: u16 = 97;
    const SIGNALS: [i32; 9] = [
        libc::SIGINT,
        libc::SIGQUIT,
        libc::SIGTERM,
        libc::SIGHUP,
        libc::SIGALRM,
        libc::SIGTSTP,
        libc::SIGTTIN,
        libc::SIGTTOU,
        libc::SIGWINCH,
    ];
    static WINCH_CALLS: AtomicUsize = AtomicUsize::new(0);
    static WINCH_MASK_BLOCKED: AtomicBool = AtomicBool::new(false);
    static WINCH_SIGINFO_CALLS: AtomicUsize = AtomicUsize::new(0);
    static WINCH_SIGINFO_SIGNAL: AtomicUsize = AtomicUsize::new(0);
    static WINCH_SIGINFO_INFO_SIGNAL: AtomicUsize = AtomicUsize::new(0);
    static WINCH_SIGINFO_HAS_CONTEXT: AtomicBool = AtomicBool::new(false);
    static WINCH_SIGINFO_MASK_BLOCKED: AtomicBool = AtomicBool::new(false);
    static INTERRUPTED_SIGINT_CALLS: AtomicUsize = AtomicUsize::new(0);
    static INTERRUPTED_SIGTERM_CALLS: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn application_handler(signal: i32) {
        if signal == libc::SIGWINCH {
            let mut current: libc::sigset_t = unsafe { std::mem::zeroed() };
            let queried = unsafe {
                libc::sigprocmask(libc::SIG_SETMASK, std::ptr::null(), &mut current) == 0
            };
            let blocked = queried && unsafe { libc::sigismember(&current, libc::SIGUSR1) == 1 };
            WINCH_MASK_BLOCKED.store(blocked, Ordering::SeqCst);
            WINCH_CALLS.fetch_add(1, Ordering::SeqCst);
        }
    }

    extern "C" fn application_siginfo_handler(
        signal: i32,
        info: *mut libc::siginfo_t,
        context: *mut libc::c_void,
    ) {
        let info_signal = if info.is_null() {
            0
        } else {
            unsafe { (*info).si_signo as usize }
        };
        let mut current: libc::sigset_t = unsafe { std::mem::zeroed() };
        let queried =
            unsafe { libc::sigprocmask(libc::SIG_SETMASK, std::ptr::null(), &mut current) == 0 };
        let mask_blocked = queried && unsafe { libc::sigismember(&current, libc::SIGUSR1) == 1 };
        WINCH_SIGINFO_SIGNAL.store(signal as usize, Ordering::SeqCst);
        WINCH_SIGINFO_INFO_SIGNAL.store(info_signal, Ordering::SeqCst);
        WINCH_SIGINFO_HAS_CONTEXT.store(!context.is_null(), Ordering::SeqCst);
        WINCH_SIGINFO_MASK_BLOCKED.store(mask_blocked, Ordering::SeqCst);
        WINCH_SIGINFO_CALLS.fetch_add(1, Ordering::SeqCst);
    }

    extern "C" fn replacement_handler(_: i32) {}

    extern "C" fn interrupted_pending_handler(signal: i32) {
        match signal {
            libc::SIGINT => INTERRUPTED_SIGINT_CALLS.fetch_add(1, Ordering::SeqCst),
            libc::SIGTERM => INTERRUPTED_SIGTERM_CALLS.fetch_add(1, Ordering::SeqCst),
            _ => 0,
        };
    }

    fn current_action(signal: i32) -> libc::sigaction {
        unsafe {
            let mut action = std::mem::zeroed();
            assert_eq!(libc::sigaction(signal, std::ptr::null(), &mut action), 0);
            action
        }
    }

    fn set_action(signal: i32, handler: usize) {
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handler;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaddset(&mut action.sa_mask, libc::SIGUSR1);
            assert_eq!(libc::sigaction(signal, &action, std::ptr::null_mut()), 0);
        }
    }

    fn set_siginfo_action(signal: i32) {
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = application_siginfo_handler as *const () as usize;
            action.sa_flags = libc::SA_RESTART | libc::SA_SIGINFO;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaddset(&mut action.sa_mask, libc::SIGUSR1);
            assert_eq!(libc::sigaction(signal, &action, std::ptr::null_mut()), 0);
        }
    }

    fn assert_same_action(signal: i32, expected: &libc::sigaction) {
        let actual = current_action(signal);
        assert_eq!(
            actual.sa_sigaction, expected.sa_sigaction,
            "signal {signal}"
        );
        assert_eq!(actual.sa_flags, expected.sa_flags, "signal {signal} flags");
        // Compare members, not padding in the platform's sigset_t.
        for member in SIGNALS.into_iter().chain([libc::SIGUSR1, libc::SIGUSR2]) {
            unsafe {
                assert_eq!(
                    libc::sigismember(&actual.sa_mask, member),
                    libc::sigismember(&expected.sa_mask, member),
                    "signal {signal} mask member {member}"
                );
            }
        }
    }

    fn run_pty_probe(test_name: &str, probe_env: &str) -> std::process::Output {
        run_pty_probe_with_size(test_name, probe_env, 24, 80)
    }

    fn run_pty_probe_with_size(
        test_name: &str,
        probe_env: &str,
        rows: u16,
        columns: u16,
    ) -> std::process::Output {
        let mut master = -1;
        let mut slave = -1;
        let size = libc::winsize {
            ws_row: rows,
            ws_col: columns,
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
            "open PTY for isolated terminal probe"
        );
        let _master = unsafe { OwnedFd::from_raw_fd(master) };
        let slave = unsafe { OwnedFd::from_raw_fd(slave) };
        Command::new(std::env::current_exe().unwrap())
            .args([test_name, "--exact", "--nocapture"])
            .env(probe_env, "1")
            .stdin(Stdio::from(slave))
            .output()
            .expect("spawn isolated terminal probe")
    }

    #[test]
    fn terminal_drop_unwind_child_probe() {
        if std::env::var(DROP_RESTORE_PROBE_ENV).as_deref() != Ok("1") {
            return;
        }
        struct ExpectedUnwind;

        unsafe {
            let mut initial: libc::termios = std::mem::zeroed();
            assert_eq!(
                libc::tcgetattr(libc::STDIN_FILENO, &mut initial),
                0,
                "record initial termios"
            );
            let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut terminal = Terminal::new();
                terminal.enter_raw_mode().unwrap();
                let mut raw: libc::termios = std::mem::zeroed();
                assert_eq!(
                    libc::tcgetattr(libc::STDIN_FILENO, &mut raw),
                    0,
                    "record raw termios"
                );
                assert!(
                    !termios_equal(&initial, &raw),
                    "raw mode must change termios"
                );
                std::panic::panic_any(ExpectedUnwind);
            }));
            assert!(
                matches!(unwind, Err(payload) if payload.is::<ExpectedUnwind>()),
                "probe must reach the deliberate unwind while raw mode is active"
            );

            let mut current: libc::termios = std::mem::zeroed();
            assert_eq!(
                libc::tcgetattr(libc::STDIN_FILENO, &mut current),
                0,
                "record termios after unwind"
            );
            assert!(
                termios_equal(&initial, &current),
                "dropping Terminal during unwind must restore the original mode"
            );
        }
    }

    #[test]
    fn terminal_drop_restores_mode_when_unwinding() {
        let output = run_pty_probe(
            "terminal_signal_options::terminal_drop_unwind_child_probe",
            DROP_RESTORE_PROBE_ENV,
        );
        assert!(
            output.status.success(),
            "terminal drop unwind probe failed: {:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn child_probe() {
        if std::env::var(PROBE_ENV).as_deref() != Ok("1") {
            return;
        }
        // This child is the only test running in its process and has PTY
        // stdin. Ensure SIGUSR1 starts unblocked so the saved SIGWINCH action
        // is the reason it is blocked inside the chained callback.
        unsafe {
            let mut sigusr1: libc::sigset_t = std::mem::zeroed();
            assert_eq!(libc::sigemptyset(&mut sigusr1), 0);
            assert_eq!(libc::sigaddset(&mut sigusr1, libc::SIGUSR1), 0);
            assert_eq!(
                libc::sigprocmask(libc::SIG_UNBLOCK, &sigusr1, std::ptr::null_mut()),
                0
            );
        }
        // Exercise defaults and all four combinations in sequence to cover
        // resetting the shared installed state between the two groups.
        for ignore in [false, true] {
            for flags in [
                None,
                Some((false, false)),
                Some((true, false)),
                Some((false, true)),
                Some((true, true)),
            ] {
                for signal in SIGNALS {
                    let handler = if ignore
                        && [libc::SIGINT, libc::SIGALRM, libc::SIGQUIT, libc::SIGWINCH]
                            .contains(&signal)
                    {
                        libc::SIG_IGN
                    } else if signal == libc::SIGQUIT {
                        libc::SIG_DFL
                    } else {
                        application_handler as *const () as usize
                    };
                    set_action(signal, handler);
                }
                let mut expected: Vec<_> = SIGNALS.into_iter().map(current_action).collect();
                let mut terminal = Terminal::new();
                let (catch_signals, catch_sigwinch) = flags.unwrap_or((true, true));
                if flags.is_some() {
                    terminal.set_catch_signals(catch_signals);
                    terminal.set_catch_sigwinch(catch_sigwinch);
                }
                terminal.enter_raw_mode().unwrap();
                let changed: Vec<_> = SIGNALS
                    .iter()
                    .zip(&expected)
                    .map(|(&signal, action)| {
                        let selected = if signal == libc::SIGWINCH {
                            catch_sigwinch
                        } else {
                            catch_signals
                        };
                        let changed = selected && action.sa_sigaction != libc::SIG_IGN;
                        if changed {
                            assert_ne!(current_action(signal).sa_sigaction, action.sa_sigaction);
                        } else {
                            assert_same_action(signal, action);
                        }
                        changed
                    })
                    .collect();

                for signal in [libc::SIGINT, libc::SIGTERM] {
                    assert_eq!(unsafe { libc::raise(signal) }, 0);
                    assert_eq!(
                        terminal.read_event(Some(Duration::ZERO)).unwrap(),
                        if catch_signals && !(ignore && signal == libc::SIGINT) {
                            TerminalEvent::Signal(signal)
                        } else {
                            TerminalEvent::Timeout
                        }
                    );
                }
                let winch_calls = WINCH_CALLS.load(Ordering::SeqCst);
                WINCH_MASK_BLOCKED.store(false, Ordering::SeqCst);
                assert_eq!(unsafe { libc::raise(libc::SIGWINCH) }, 0);
                assert_eq!(
                    WINCH_CALLS.load(Ordering::SeqCst) - winch_calls,
                    usize::from(!ignore),
                    "saved SIGWINCH callback is chained only when not ignored"
                );
                if !ignore {
                    assert!(
                        WINCH_MASK_BLOCKED.load(Ordering::SeqCst),
                        "saved SIGWINCH action mask applies inside the callback"
                    );
                }
                let mut current_mask: libc::sigset_t = unsafe { std::mem::zeroed() };
                assert_eq!(
                    unsafe {
                        libc::sigprocmask(libc::SIG_SETMASK, std::ptr::null(), &mut current_mask)
                    },
                    0
                );
                assert_eq!(
                    unsafe { libc::sigismember(&current_mask, libc::SIGUSR1) },
                    0,
                    "saved callback mask is restored after SIGWINCH"
                );
                assert_eq!(
                    terminal.read_event(Some(Duration::ZERO)).unwrap(),
                    if catch_sigwinch && !ignore {
                        TerminalEvent::SignalResize {
                            signal: libc::SIGWINCH,
                            size: terminal.size().unwrap(),
                        }
                    } else {
                        TerminalEvent::Timeout
                    }
                );
                if ignore {
                    assert_eq!(unsafe { libc::raise(libc::SIGQUIT) }, 0);
                    assert_eq!(
                        terminal.read_event(Some(Duration::ZERO)).unwrap(),
                        TerminalEvent::Timeout,
                        "inherited SIG_IGN keeps SIGQUIT ignored"
                    );
                }

                // Setters do not change an active installation, nor do they
                // determine which saved actions restoration must restore.
                terminal.set_catch_signals(!catch_signals);
                terminal.set_catch_sigwinch(!catch_sigwinch);
                let active: Vec<_> = SIGNALS.into_iter().map(current_action).collect();
                terminal.enter_raw_mode().unwrap();
                for (&signal, action) in SIGNALS.iter().zip(&active) {
                    assert_same_action(signal, action);
                }
                // Sushline must not restore actions it never changed, even if
                // the embedder replaces a disabled action mid-read. Leave
                // SIG_IGN unchanged to verify it also survives restoration.
                for (idx, &signal) in SIGNALS.iter().enumerate() {
                    if !changed[idx] && expected[idx].sa_sigaction != libc::SIG_IGN {
                        set_action(signal, replacement_handler as *const () as usize);
                        expected[idx] = current_action(signal);
                    }
                }
                if catch_signals == catch_sigwinch {
                    terminal.restore_mode().unwrap();
                    terminal.restore_mode().unwrap();
                }
                // Also exercise Drop restoration for the independently
                // selected groups.
                drop(terminal);
                for (&signal, action) in SIGNALS.iter().zip(&expected) {
                    assert_same_action(signal, action);
                }
            }
        }

        // The process-wide lease prevents a second Terminal, even one opted
        // out of signal catching, from restoring handlers while the first is
        // still raw. Releasing the first allows a later entry.
        set_action(libc::SIGTERM, application_handler as *const () as usize);
        let original_term = current_action(libc::SIGTERM);
        let mut first = Terminal::new();
        first.enter_raw_mode().unwrap();
        assert_ne!(
            current_action(libc::SIGTERM).sa_sigaction,
            original_term.sa_sigaction
        );

        let mut second = Terminal::new();
        second.set_catch_signals(false);
        second.set_catch_sigwinch(false);
        let error = second.enter_raw_mode().unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
        second.restore_mode().unwrap();
        drop(second);
        assert_ne!(
            current_action(libc::SIGTERM).sa_sigaction,
            original_term.sa_sigaction
        );
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        assert_eq!(
            first.read_event(Some(Duration::ZERO)).unwrap(),
            TerminalEvent::Signal(libc::SIGTERM)
        );
        first.prepare_signal_redelivery(libc::SIGTERM);
        first.restore_mode().unwrap();
        assert_same_action(libc::SIGTERM, &original_term);
        first.redeliver_pending_signals().unwrap();

        let mut later = Terminal::new();
        later.set_catch_signals(false);
        later.set_catch_sigwinch(false);
        later.enter_raw_mode().unwrap();
        later.restore_mode().unwrap();
        assert_same_action(libc::SIGTERM, &original_term);
    }

    #[test]
    fn resize_size_child_probe() {
        if std::env::var(RESIZE_SIZE_PROBE_ENV).as_deref() != Ok("1") {
            return;
        }

        let mut terminal = Terminal::new();
        terminal.set_catch_signals(false);
        terminal.enter_raw_mode().unwrap();
        assert_eq!(unsafe { libc::raise(libc::SIGWINCH) }, 0);
        assert_eq!(
            terminal.read_event(Some(Duration::ZERO)).unwrap(),
            TerminalEvent::SignalResize {
                signal: libc::SIGWINCH,
                size: TerminalSize {
                    columns: RESIZE_TEST_COLUMNS,
                    rows: RESIZE_TEST_ROWS,
                },
            }
        );
        terminal.restore_mode().unwrap();
    }

    #[test]
    fn controlling_tty_size_child_probe() {
        if std::env::var(CONTROLLING_TTY_SIZE_PROBE_ENV).as_deref() != Ok("1") {
            return;
        }

        assert_eq!(unsafe { libc::isatty(libc::STDIN_FILENO) }, 0);
        assert_eq!(unsafe { libc::isatty(libc::STDOUT_FILENO) }, 0);
        let size = libc::winsize {
            ws_row: RESIZE_TEST_ROWS,
            ws_col: RESIZE_TEST_COLUMNS,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let mut master = -1;
        let mut slave = -1;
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
            "open controlling PTY",
        );
        let _master = unsafe { OwnedFd::from_raw_fd(master) };
        let slave = unsafe { OwnedFd::from_raw_fd(slave) };
        assert!(unsafe { libc::setsid() } >= 0, "create a session");
        unsafe { libc::signal(libc::SIGHUP, libc::SIG_IGN) };
        assert_eq!(
            unsafe { libc::ioctl(slave.as_raw_fd(), libc::TIOCSCTTY, 0) },
            0,
            "attach controlling PTY without connecting standard streams",
        );

        assert_eq!(
            Terminal::new().size().unwrap(),
            TerminalSize {
                columns: RESIZE_TEST_COLUMNS,
                rows: RESIZE_TEST_ROWS,
            }
        );
    }

    #[test]
    fn siginfo_child_probe() {
        if std::env::var(SIGINFO_PROBE_ENV).as_deref() != Ok("1") {
            return;
        }
        unsafe {
            let mut sigusr1: libc::sigset_t = std::mem::zeroed();
            assert_eq!(libc::sigemptyset(&mut sigusr1), 0);
            assert_eq!(libc::sigaddset(&mut sigusr1, libc::SIGUSR1), 0);
            assert_eq!(
                libc::sigprocmask(libc::SIG_UNBLOCK, &sigusr1, std::ptr::null_mut()),
                0
            );
        }

        set_siginfo_action(libc::SIGWINCH);
        let original = current_action(libc::SIGWINCH);
        let mut terminal = Terminal::new();
        terminal.set_catch_signals(false);
        terminal.enter_raw_mode().unwrap();
        assert_eq!(unsafe { libc::raise(libc::SIGWINCH) }, 0);
        assert!(matches!(
            terminal.read_event(Some(Duration::ZERO)).unwrap(),
            TerminalEvent::SignalResize {
                signal: libc::SIGWINCH,
                ..
            }
        ));

        assert_eq!(WINCH_SIGINFO_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(
            WINCH_SIGINFO_SIGNAL.load(Ordering::SeqCst),
            libc::SIGWINCH as usize
        );
        assert_eq!(
            WINCH_SIGINFO_INFO_SIGNAL.load(Ordering::SeqCst),
            libc::SIGWINCH as usize
        );
        assert!(WINCH_SIGINFO_HAS_CONTEXT.load(Ordering::SeqCst));
        assert!(WINCH_SIGINFO_MASK_BLOCKED.load(Ordering::SeqCst));
        let mut current_mask: libc::sigset_t = unsafe { std::mem::zeroed() };
        assert_eq!(
            unsafe { libc::sigprocmask(libc::SIG_SETMASK, std::ptr::null(), &mut current_mask) },
            0
        );
        assert_eq!(
            unsafe { libc::sigismember(&current_mask, libc::SIGUSR1) },
            0
        );

        terminal.restore_mode().unwrap();
        assert_same_action(libc::SIGWINCH, &original);
    }

    #[test]
    fn all_flag_combinations_restore_dispositions() {
        let output = run_pty_probe("terminal_signal_options::child_probe", PROBE_ENV);
        assert!(
            output.status.success(),
            "signal probe failed: {:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn siginfo_handler_is_chained_and_resize_event_is_reported() {
        let output = run_pty_probe(
            "terminal_signal_options::siginfo_child_probe",
            SIGINFO_PROBE_ENV,
        );
        assert!(
            output.status.success(),
            "SIGWINCH SA_SIGINFO probe failed: {:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn terminal_size_falls_back_to_controlling_tty_with_redirected_stdio() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "terminal_signal_options::controlling_tty_size_child_probe",
                "--exact",
                "--nocapture",
            ])
            .env(CONTROLLING_TTY_SIZE_PROBE_ENV, "1")
            .stdin(Stdio::null())
            .output()
            .expect("spawn controlling terminal size probe");
        assert!(
            output.status.success(),
            "controlling terminal size probe failed: {:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn sigwinch_resize_event_reports_pty_dimensions() {
        let output = run_pty_probe_with_size(
            "terminal_signal_options::resize_size_child_probe",
            RESIZE_SIZE_PROBE_ENV,
            RESIZE_TEST_ROWS,
            RESIZE_TEST_COLUMNS,
        );
        assert!(
            output.status.success(),
            "SIGWINCH size probe failed: {:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    const BACKGROUND_WAKE_PROBE_ENV: &str = "SUSHLINE_BACKGROUND_WAKE_PROBE";

    #[test]
    fn background_wake_child_probe() {
        if std::env::var(BACKGROUND_WAKE_PROBE_ENV).as_deref() != Ok("1") {
            return;
        }
        use readline::{Config, Editor, History, Hooks, Prompt, StartupEditor};

        struct Sender;
        impl Hooks for Sender {
            fn pre_input(&mut self, _: &mut StartupEditor<'_>) {
                // Only start once the editor has installed its handler. The
                // sender targets itself so it cannot interrupt the reader's poll.
                assert_ne!(current_action(libc::SIGTERM).sa_sigaction, libc::SIG_DFL);
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(200));
                    assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
                });
            }
        }

        set_action(libc::SIGTERM, libc::SIG_DFL);
        unsafe { libc::alarm(10) };
        let config = Config {
            keyseq_timeout_ms: 0,
            ..Config::default()
        };
        let mut editor = Editor::new(config, Terminal::new(), History::new());
        let result = editor.read_line(Prompt::new("term> "), &mut Sender);
        panic!("expected fatal SIGTERM redelivery, got {result:?}");
    }

    #[test]
    fn background_thread_sigterm_wakes_blocking_read() {
        use std::os::unix::process::ExitStatusExt;

        let start = std::time::Instant::now();
        let output = run_pty_probe(
            "terminal_signal_options::background_wake_child_probe",
            BACKGROUND_WAKE_PROBE_ENV,
        );
        assert!(
            output.status.signal() == Some(libc::SIGTERM)
                && start.elapsed() < Duration::from_secs(5),
            "background-thread SIGTERM wake probe failed after {:?}: {:?}\n{}\n{}",
            start.elapsed(),
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn interrupted_read_redelivers_other_pending_signals() {
        let output = run_pty_probe(
            "terminal_signal_options::interrupted_pending_signal_child_probe",
            INTERRUPTED_PENDING_PROBE_ENV,
        );
        assert!(
            output.status.success(),
            "interrupted pending-signal probe failed: {:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn interrupted_pending_signal_child_probe() {
        if std::env::var(INTERRUPTED_PENDING_PROBE_ENV).as_deref() != Ok("1") {
            return;
        }

        unsafe {
            let mut unblocked: libc::sigset_t = std::mem::zeroed();
            assert_eq!(libc::sigemptyset(&mut unblocked), 0);
            assert_eq!(libc::sigaddset(&mut unblocked, libc::SIGINT), 0);
            assert_eq!(libc::sigaddset(&mut unblocked, libc::SIGTERM), 0);
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_UNBLOCK, &unblocked, std::ptr::null_mut()),
                0
            );
        }
        let handler = interrupted_pending_handler as *const () as usize;
        set_action(libc::SIGINT, handler);
        set_action(libc::SIGTERM, handler);
        INTERRUPTED_SIGINT_CALLS.store(0, Ordering::SeqCst);
        INTERRUPTED_SIGTERM_CALLS.store(0, Ordering::SeqCst);

        struct SignalHook {
            reported: bool,
        }
        impl Hooks for SignalHook {
            fn pre_input(&mut self, _editor: &mut StartupEditor<'_>) {
                assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
                assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
            }

            fn check_signals(&mut self, _editor: &mut HookEditor<'_>) -> Option<i32> {
                (!std::mem::replace(&mut self.reported, true)).then_some(libc::SIGINT)
            }
        }

        let mut editor = Editor::new(Config::default(), Terminal::new(), History::new());
        editor.set_sigint_policy(SigintPolicy::Interrupted);
        let result = editor
            .read_line_with(
                Prompt::new("> "),
                ReadOptions::default().with_timeout(Duration::from_secs(3)),
                &mut SignalHook { reported: false },
            )
            .unwrap();
        assert_eq!(result, ReadlineResult::Interrupted);
        assert_eq!(INTERRUPTED_SIGINT_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(INTERRUPTED_SIGTERM_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(
            current_action(libc::SIGINT).sa_sigaction,
            handler,
            "SIGINT disposition must be restored"
        );
        assert_eq!(
            current_action(libc::SIGTERM).sa_sigaction,
            handler,
            "SIGTERM disposition must be restored"
        );
    }

    #[test]
    fn pending_signal_ownership_survives_restore_before_second_terminal_entry() {
        let output = run_pty_probe(
            "terminal_signal_options::pending_signal_ownership_child_probe",
            PENDING_SIGNAL_OWNERSHIP_PROBE_ENV,
        );
        assert!(
            output.status.success(),
            "pending-signal ownership probe failed: {:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn pending_signal_ownership_child_probe() {
        if std::env::var(PENDING_SIGNAL_OWNERSHIP_PROBE_ENV).as_deref() != Ok("1") {
            return;
        }
        unsafe {
            let mut unblocked: libc::sigset_t = std::mem::zeroed();
            assert_eq!(libc::sigemptyset(&mut unblocked), 0);
            assert_eq!(libc::sigaddset(&mut unblocked, libc::SIGTERM), 0);
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_UNBLOCK, &unblocked, std::ptr::null_mut()),
                0
            );
        }
        let handler = interrupted_pending_handler as *const () as usize;
        set_action(libc::SIGTERM, handler);
        INTERRUPTED_SIGTERM_CALLS.store(0, Ordering::SeqCst);

        let mut first = Terminal::new();
        first.enter_raw_mode().unwrap();
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        first.restore_mode().unwrap();
        assert_eq!(current_action(libc::SIGTERM).sa_sigaction, handler);

        let mut second = Terminal::new();
        match second.enter_raw_mode() {
            Err(error) => {
                assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
                drop(first);
                assert_eq!(
                    INTERRUPTED_SIGTERM_CALLS.load(Ordering::SeqCst),
                    1,
                    "the saved application action must receive the pending signal before another terminal enters"
                );
                second.enter_raw_mode().unwrap();
                assert_eq!(
                    second.read_event(Some(Duration::ZERO)).unwrap(),
                    TerminalEvent::Timeout,
                    "the first terminal's signal must not be captured by the next terminal"
                );
            }
            Ok(()) => {
                assert_eq!(
                    INTERRUPTED_SIGTERM_CALLS.load(Ordering::SeqCst),
                    1,
                    "a competing terminal entered before the restored terminal drained its pending signal"
                );
                drop(first);
                assert_eq!(
                    second.read_event(Some(Duration::ZERO)).unwrap(),
                    TerminalEvent::Timeout,
                    "the first terminal's signal must not be captured by the next terminal"
                );
            }
        }
        second.restore_mode().unwrap();
        assert_eq!(INTERRUPTED_SIGTERM_CALLS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn delivered_signal_handoff_releases_lease_without_reentry() {
        let output = run_pty_probe(
            "terminal_signal_options::delivered_signal_ownership_child_probe",
            DELIVERED_SIGNAL_OWNERSHIP_PROBE_ENV,
        );
        assert!(
            output.status.success(),
            "delivered-signal ownership probe failed: {:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn delivered_signal_ownership_child_probe() {
        if std::env::var(DELIVERED_SIGNAL_OWNERSHIP_PROBE_ENV).as_deref() != Ok("1") {
            return;
        }
        unsafe {
            let mut unblocked: libc::sigset_t = std::mem::zeroed();
            assert_eq!(libc::sigemptyset(&mut unblocked), 0);
            assert_eq!(libc::sigaddset(&mut unblocked, libc::SIGTERM), 0);
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_UNBLOCK, &unblocked, std::ptr::null_mut()),
                0
            );
        }
        let handler = interrupted_pending_handler as *const () as usize;
        set_action(libc::SIGTERM, handler);
        INTERRUPTED_SIGTERM_CALLS.store(0, Ordering::SeqCst);

        let mut first = Terminal::new();
        first.enter_raw_mode().unwrap();
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        let mut second = Terminal::new();
        assert_eq!(
            second.enter_raw_mode().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(
            second.read_event(Some(Duration::ZERO)).unwrap(),
            TerminalEvent::Timeout,
            "a terminal that failed entry must not drain the owner's signal channel"
        );
        assert_eq!(
            first.read_event(Some(Duration::ZERO)).unwrap(),
            TerminalEvent::Signal(libc::SIGTERM)
        );
        first.restore_mode().unwrap();
        assert_eq!(current_action(libc::SIGTERM).sa_sigaction, handler);
        assert_eq!(
            second.enter_raw_mode().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "the event remains owned until the editor invokes and acknowledges its saved action"
        );
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        assert_eq!(INTERRUPTED_SIGTERM_CALLS.load(Ordering::SeqCst), 1);
        first.acknowledge_signal(libc::SIGTERM);
        assert_eq!(
            second.enter_raw_mode().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "acknowledgement alone must not transfer ownership while a read may continue"
        );
        first.redeliver_pending_signals().unwrap();
        second.enter_raw_mode().unwrap();
        assert_eq!(
            second.read_event(Some(Duration::ZERO)).unwrap(),
            TerminalEvent::Timeout,
            "the acknowledged event must not leak into the next terminal"
        );
        second.restore_mode().unwrap();
        assert_eq!(INTERRUPTED_SIGTERM_CALLS.load(Ordering::SeqCst), 1);

        first.enter_raw_mode().unwrap();
        first.prepare_signal_redelivery(libc::SIGTERM);
        first.restore_mode().unwrap();
        assert_eq!(
            second.enter_raw_mode().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "a hook-reported signal must also retain the owning terminal lease"
        );
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        assert_eq!(INTERRUPTED_SIGTERM_CALLS.load(Ordering::SeqCst), 2);
        first.acknowledge_signal(libc::SIGTERM);
        assert_eq!(
            second.enter_raw_mode().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "acknowledgement alone must not transfer ownership while a read may continue"
        );
        first.redeliver_pending_signals().unwrap();
        second.enter_raw_mode().unwrap();
        second.restore_mode().unwrap();
        assert_eq!(INTERRUPTED_SIGTERM_CALLS.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn pending_sigwinch_stays_with_its_terminal_across_restore() {
        let output = run_pty_probe(
            "terminal_signal_options::resize_ownership_child_probe",
            RESIZE_OWNERSHIP_PROBE_ENV,
        );
        assert!(
            output.status.success(),
            "resize ownership probe failed: {:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn resize_ownership_child_probe() {
        if std::env::var(RESIZE_OWNERSHIP_PROBE_ENV).as_deref() != Ok("1") {
            return;
        }
        set_action(libc::SIGWINCH, application_handler as *const () as usize);
        WINCH_CALLS.store(0, Ordering::SeqCst);

        let mut first = Terminal::new();
        first.enter_raw_mode().unwrap();
        assert_eq!(unsafe { libc::raise(libc::SIGWINCH) }, 0);
        assert_eq!(WINCH_CALLS.load(Ordering::SeqCst), 1);
        first.restore_mode().unwrap();

        let mut second = Terminal::new();
        second.set_catch_signals(false);
        second.set_catch_sigwinch(false);
        second.enter_raw_mode().unwrap();
        assert_eq!(
            second.read_event(Some(Duration::ZERO)).unwrap(),
            TerminalEvent::Timeout,
            "a resize caught by the first terminal must not be delivered to the second"
        );
        second.restore_mode().unwrap();

        first.enter_raw_mode().unwrap();
        assert_eq!(
            first.read_event(Some(Duration::ZERO)).unwrap(),
            TerminalEvent::SignalResize {
                signal: libc::SIGWINCH,
                size: TerminalSize {
                    columns: 80,
                    rows: 24,
                },
            }
        );
        first.restore_mode().unwrap();
        assert_eq!(WINCH_CALLS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn distinct_pending_signals_survive_terminal_restore() {
        let output = run_pty_probe(
            "terminal_signal_options::distinct_signal_child_probe",
            DISTINCT_SIGNAL_PROBE_ENV,
        );
        assert!(
            output.status.success(),
            "distinct signal probe failed: {:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn distinct_signal_child_probe() {
        if std::env::var(DISTINCT_SIGNAL_PROBE_ENV).as_deref() != Ok("1") {
            return;
        }
        set_action(libc::SIGTERM, application_handler as *const () as usize);
        set_action(libc::SIGALRM, application_handler as *const () as usize);
        let mut terminal = Terminal::new();
        terminal.enter_raw_mode().unwrap();
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        assert_eq!(unsafe { libc::raise(libc::SIGALRM) }, 0);

        let first = match terminal.read_event(Some(Duration::ZERO)).unwrap() {
            TerminalEvent::Signal(signal) => signal,
            event => panic!("expected a pending signal, got {event:?}"),
        };
        let mut received = vec![first];
        terminal.restore_mode().unwrap();
        assert_eq!(unsafe { libc::raise(first) }, 0);
        terminal.acknowledge_signal(first);
        terminal.enter_raw_mode().unwrap();
        let second = match terminal.read_event(Some(Duration::ZERO)).unwrap() {
            TerminalEvent::Signal(signal) => signal,
            event => panic!("expected the other pending signal after re-entry, got {event:?}"),
        };
        received.push(second);
        terminal.restore_mode().unwrap();
        assert_eq!(unsafe { libc::raise(second) }, 0);
        terminal.acknowledge_signal(second);
        terminal.restore_mode().unwrap();

        received.sort_unstable();
        let mut expected = [libc::SIGTERM, libc::SIGALRM];
        expected.sort_unstable();
        assert_eq!(received, expected);
    }
}

#[cfg(unix)]
#[test]
fn failed_restore_retains_termios_child_probe() {
    if std::env::var("SUSHLINE_RESTORE_RETRY_PROBE").as_deref() != Ok("1") {
        return;
    }
    use readline::{Terminal, TerminalIo};

    unsafe {
        let mut initial: libc::termios = std::mem::zeroed();
        assert_eq!(
            libc::tcgetattr(libc::STDIN_FILENO, &mut initial),
            0,
            "record initial termios"
        );
        let mut terminal = Terminal::new();
        terminal.enter_raw_mode().unwrap();

        // Raw mode must change the observable mode so the retry check below
        // can distinguish a real restore from a discarded snapshot.
        let mut raw: libc::termios = std::mem::zeroed();
        assert_eq!(
            libc::tcgetattr(libc::STDIN_FILENO, &mut raw),
            0,
            "record raw termios"
        );
        assert!(
            !termios_equal(&initial, &raw),
            "raw mode must change termios"
        );

        let pty_copy = libc::dup(libc::STDIN_FILENO);
        assert!(pty_copy >= 0, "dup PTY stdin");
        let null_fd = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
        assert!(null_fd >= 0, "open /dev/null");
        assert_eq!(
            libc::dup2(null_fd, libc::STDIN_FILENO),
            libc::STDIN_FILENO,
            "redirect stdin to /dev/null"
        );
        libc::close(null_fd);

        assert!(
            terminal.restore_mode().is_err(),
            "restore on /dev/null must fail"
        );

        assert_eq!(
            libc::dup2(pty_copy, libc::STDIN_FILENO),
            libc::STDIN_FILENO,
            "restore PTY stdin"
        );
        libc::close(pty_copy);

        terminal.restore_mode().unwrap();

        let mut current: libc::termios = std::mem::zeroed();
        assert_eq!(
            libc::tcgetattr(libc::STDIN_FILENO, &mut current),
            0,
            "record restored termios"
        );
        assert!(
            termios_equal(&initial, &current),
            "failed restore must retain the snapshot so the retry restores the original mode"
        );
    }
}

#[cfg(unix)]
#[test]
fn failed_restore_can_be_retried() {
    use std::os::fd::{FromRawFd, OwnedFd};

    if std::env::var("SUSHLINE_RESTORE_RETRY_PROBE").as_deref() == Ok("1") {
        return;
    }
    let mut master = -1;
    let mut slave = -1;
    let size = libc::winsize {
        ws_row: 24,
        ws_col: 80,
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
        "open PTY for isolated restore probe"
    );
    let _master = unsafe { OwnedFd::from_raw_fd(master) };
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "failed_restore_retains_termios_child_probe",
            "--exact",
            "--nocapture",
        ])
        .env("SUSHLINE_RESTORE_RETRY_PROBE", "1")
        .stdin(std::process::Stdio::from(slave))
        .output()
        .expect("spawn isolated restore probe");
    assert!(
        output.status.success(),
        "restore probe failed: {:?}\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn failed_final_restore_child_probe() {
    if std::env::var("SUSHLINE_FINAL_RESTORE_PROBE").as_deref() != Ok("1") {
        return;
    }
    use readline::{Terminal, TerminalIo};

    let pty_copy = unsafe { libc::dup(libc::STDIN_FILENO) };
    assert!(pty_copy >= 0, "dup PTY stdin");
    {
        let mut terminal = Terminal::new();
        terminal.enter_raw_mode().unwrap();
        let null_fd = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDWR) };
        assert!(null_fd >= 0, "open /dev/null");
        assert_eq!(
            unsafe { libc::dup2(null_fd, libc::STDIN_FILENO) },
            libc::STDIN_FILENO,
            "redirect stdin to /dev/null"
        );
        unsafe { libc::close(null_fd) };
        assert!(
            terminal.restore_mode().is_err(),
            "restore on /dev/null must fail"
        );
    }

    assert_eq!(
        unsafe { libc::dup2(pty_copy, libc::STDIN_FILENO) },
        libc::STDIN_FILENO,
        "restore PTY stdin"
    );
    unsafe { libc::close(pty_copy) };
    let mut fresh = Terminal::new();
    fresh
        .enter_raw_mode()
        .expect("fresh terminal must acquire raw mode after failed final restore");
    fresh.restore_mode().unwrap();
}

#[cfg(unix)]
#[test]
fn failed_final_restore_releases_raw_mode_lease() {
    use std::os::fd::{FromRawFd, OwnedFd};

    if std::env::var("SUSHLINE_FINAL_RESTORE_PROBE").as_deref() == Ok("1") {
        return;
    }
    let mut master = -1;
    let mut slave = -1;
    let size = libc::winsize {
        ws_row: 24,
        ws_col: 80,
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
        "open PTY for isolated final-restore probe"
    );
    let _master = unsafe { OwnedFd::from_raw_fd(master) };
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["failed_final_restore_child_probe", "--exact", "--nocapture"])
        .env("SUSHLINE_FINAL_RESTORE_PROBE", "1")
        .stdin(std::process::Stdio::from(slave))
        .output()
        .expect("spawn isolated final-restore probe");
    assert!(
        output.status.success(),
        "final-restore probe failed: {:?}\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
mod builtin_sigint_policy {
    use super::*;
    use readline::{SigintPolicy, Terminal};
    use std::io::Write;
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    const PROBE_ENV: &str = "SUSHLINE_SIGINT_POLICY_PROBE";
    static HANDLER_CALLS: AtomicUsize = AtomicUsize::new(0);
    static HANDLER_SAW_CANONICAL_MODE: AtomicBool = AtomicBool::new(false);

    extern "C" fn caller_handler(_: i32) {
        HANDLER_CALLS.fetch_add(1, Ordering::SeqCst);
        let mut mode: libc::termios = unsafe { std::mem::zeroed() };
        let restored = unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut mode) } == 0
            && mode.c_lflag & libc::ICANON != 0;
        HANDLER_SAW_CANONICAL_MODE.store(restored, Ordering::SeqCst);
    }

    struct InputHook {
        master: std::fs::File,
        checks: usize,
        report_signal: bool,
        deliver_signal: bool,
        literal_ctrl_c: bool,
    }

    impl Hooks for InputHook {
        fn check_signals(&mut self, _editor: &mut HookEditor<'_>) -> Option<i32> {
            self.checks += 1;
            match self.checks {
                1 => {
                    if self.literal_ctrl_c {
                        // Pass Ctrl-C as data instead of asking the line
                        // discipline to generate a foreground-process signal.
                        let mut mode: libc::termios = unsafe { std::mem::zeroed() };
                        assert_eq!(unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut mode) }, 0);
                        mode.c_lflag &= !libc::ISIG;
                        assert_eq!(
                            unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &mode) },
                            0
                        );
                    }
                    self.master.write_all(b"abc").unwrap();
                }
                2 => {
                    // The prefix has been dispatched. Deliver SIGINT then
                    // queue X without timing-dependent writer threads.
                    if self.deliver_signal {
                        assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
                    }
                    if self.literal_ctrl_c {
                        self.master.write_all(b"\x03").unwrap();
                    }
                    self.master.write_all(b"X\r").unwrap();
                    if self.report_signal {
                        return Some(libc::SIGINT);
                    }
                }
                _ => {}
            }
            None
        }
    }

    #[test]
    fn child_probe() {
        if std::env::var(PROBE_ENV).as_deref() != Ok("1") {
            return;
        }
        // Bound the isolated probe even if a regression leaves read_line waiting.
        unsafe { libc::alarm(10) };
        let mut master = -1;
        let mut slave = -1;
        unsafe {
            assert_eq!(
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null()
                ),
                0
            );
        }
        let master = unsafe { std::fs::File::from_raw_fd(master) };
        let _slave = unsafe { OwnedFd::from_raw_fd(slave) };
        unsafe {
            assert!(libc::setsid() >= 0);
            // Closing the controlling PTY at child exit must not kill the test.
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
            assert_eq!(libc::ioctl(slave, libc::TIOCSCTTY, 0), 0);
            assert_eq!(libc::dup2(slave, libc::STDIN_FILENO), libc::STDIN_FILENO);
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = caller_handler as *const () as usize;
            libc::sigemptyset(&mut action.sa_mask);
            assert_eq!(
                libc::sigaction(libc::SIGINT, &action, std::ptr::null_mut()),
                0
            );
        }
        // Cover terminal events, caught signals reported early by a hook,
        // and caller-owned or hook-only reports without duplicate callbacks.
        for (catch_signals, report_signal, deliver_signal) in [
            (true, false, true),
            (true, true, true),
            (false, true, true),
            (true, true, false),
            (false, true, false),
        ] {
            for interrupted in [false, true] {
                let mut terminal = Terminal::new();
                terminal.set_catch_signals(catch_signals);
                let mut line = Editor::new(Config::default(), terminal, History::new());
                assert_eq!(line.sigint_policy(), SigintPolicy::Continue);
                if interrupted {
                    line.set_sigint_policy(SigintPolicy::Interrupted);
                }
                let mut hook = InputHook {
                    master: master.try_clone().unwrap(),
                    checks: 0,
                    report_signal,
                    deliver_signal,
                    literal_ctrl_c: false,
                };
                HANDLER_CALLS.store(0, Ordering::SeqCst);
                HANDLER_SAW_CANONICAL_MODE.store(false, Ordering::SeqCst);
                let first = line.read_line(Prompt::new("> "), &mut hook).unwrap();
                assert_eq!(
                    HANDLER_CALLS.load(Ordering::SeqCst),
                    usize::from(deliver_signal),
                    "caller handler count (catch={catch_signals}, hook={report_signal}, delivered={deliver_signal}, interrupted={interrupted})"
                );
                if catch_signals && deliver_signal {
                    assert!(
                        HANDLER_SAW_CANONICAL_MODE.load(Ordering::SeqCst),
                        "caught SIGINT must be re-delivered after termios restoration"
                    );
                }
                if interrupted {
                    assert_eq!(first, ReadlineResult::Interrupted);
                    assert_eq!(
                        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
                        ReadlineResult::Line(b"X".to_vec())
                    );
                } else {
                    assert_eq!(first, ReadlineResult::Line(b"abcX".to_vec()));
                }
                let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
                assert_eq!(
                    unsafe { libc::sigaction(libc::SIGINT, std::ptr::null(), &mut action) },
                    0
                );
                assert_eq!(action.sa_sigaction, caller_handler as *const () as usize);
                assert_eq!(
                    HANDLER_CALLS.load(Ordering::SeqCst),
                    usize::from(deliver_signal)
                );
            }
        }
        unsafe { libc::alarm(0) };
    }

    #[test]
    fn builtin_continues_by_default_and_can_return_interrupted() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "builtin_sigint_policy::child_probe",
                "--exact",
                "--nocapture",
            ])
            .env(PROBE_ENV, "1")
            .env("INPUTRC", "/dev/null")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "SIGINT policy probe failed: {:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    const DFL_PROBE_ENV: &str = "SUSHLINE_SIGINT_DFL_PROBE";
    const DFL_MARKER: &str = "SUSHLINE_SIGINT_DFL_INTERRUPTED";

    fn assert_sigint_dfl_and_canonical(context: &str) {
        let mut mode: libc::termios = unsafe { std::mem::zeroed() };
        assert_eq!(
            unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut mode) },
            0,
            "{context}: canonical termios query"
        );
        assert!(
            mode.c_lflag & libc::ICANON != 0,
            "{context}: termios must be canonical after SIGINT"
        );
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        assert_eq!(
            unsafe { libc::sigaction(libc::SIGINT, std::ptr::null(), &mut action) },
            0,
            "{context}: disposition query"
        );
        assert_eq!(
            action.sa_sigaction,
            libc::SIG_DFL,
            "{context}: SIGINT must be restored to SIG_DFL"
        );
    }

    #[test]
    fn sigint_dfl_child_probe() {
        if std::env::var(DFL_PROBE_ENV).as_deref() != Ok("1") {
            return;
        }
        // Bound the isolated probe even if a regression leaves read_line waiting.
        unsafe { libc::alarm(10) };
        let mut master = -1;
        let mut slave = -1;
        unsafe {
            assert_eq!(
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null()
                ),
                0
            );
        }
        let master = unsafe { std::fs::File::from_raw_fd(master) };
        let _slave = unsafe { OwnedFd::from_raw_fd(slave) };
        unsafe {
            assert!(libc::setsid() >= 0);
            // Closing the controlling PTY at child exit must not kill the test.
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
            assert_eq!(libc::ioctl(slave, libc::TIOCSCTTY, 0), 0);
            assert_eq!(libc::dup2(slave, libc::STDIN_FILENO), libc::STDIN_FILENO);
            let mut dfl: libc::sigaction = std::mem::zeroed();
            dfl.sa_sigaction = libc::SIG_DFL;
            libc::sigemptyset(&mut dfl.sa_mask);
            dfl.sa_flags = 0;
            assert_eq!(
                libc::sigaction(libc::SIGINT, &dfl, std::ptr::null_mut()),
                0,
                "install SIG_DFL"
            );
        }
        // The built-in terminal catches the real SIGINT while it is raw; the
        // nonfatal opt-out lets Interrupted end the read without terminating.
        let mut terminal = Terminal::new();
        terminal.set_reraise_sigint_default(false);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        assert_eq!(line.sigint_policy(), SigintPolicy::Continue);
        line.set_sigint_policy(SigintPolicy::Interrupted);
        let mut hook = InputHook {
            master: master.try_clone().unwrap(),
            checks: 0,
            report_signal: false,
            deliver_signal: true,
            literal_ctrl_c: false,
        };
        let first = line.read_line(Prompt::new("> "), &mut hook).unwrap();
        assert_eq!(first, ReadlineResult::Interrupted);
        assert_sigint_dfl_and_canonical("interrupted read");
        assert_eq!(
            line.read_line(Prompt::new("> "), &mut ()).unwrap(),
            ReadlineResult::Line(b"X".to_vec())
        );
        assert_sigint_dfl_and_canonical("suffix read");
        println!("{DFL_MARKER}");
        std::io::stdout().flush().unwrap();
        unsafe {
            libc::alarm(0);
        }
        // The embedding application decides what happens next; re-raising with
        // the restored SIG_DFL disposition must terminate the process.
        unsafe {
            libc::raise(libc::SIGINT);
        }
        panic!("SIGINT with SIG_DFL must terminate the child");
    }

    #[test]
    fn interrupted_with_sig_dfl_restores_and_embedder_reraise_terminates() {
        use std::os::unix::process::ExitStatusExt;
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "builtin_sigint_policy::sigint_dfl_child_probe",
                "--exact",
                "--nocapture",
            ])
            .env(DFL_PROBE_ENV, "1")
            .env("INPUTRC", "/dev/null")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("spawn SIG_DFL probe");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stdout.contains(DFL_MARKER),
            "child must report marker before embedder reraise: status {:?}\n{}\n{}",
            output.status,
            stdout,
            stderr
        );
        assert_eq!(
            output.status.signal(),
            Some(libc::SIGINT),
            "child must terminate by SIGINT after embedder reraise: status {:?}\n{}\n{}",
            output.status,
            stdout,
            stderr
        );
    }

    const RERAISE_PROBE_ENV: &str = "SUSHLINE_SIGINT_RERAISE_PROBE";
    const ACCEPTED_MARKER: &str = "SUSHLINE_SIGINT_ACCEPTED";

    #[test]
    fn reraise_default_child_probe() {
        let Ok(mode) = std::env::var(RERAISE_PROBE_ENV) else {
            return;
        };
        unsafe { libc::alarm(10) };
        // The parent retains the slave to inspect termios even if SIGINT
        // terminates this child before destructors or test cleanup can run.
        let master: i32 = std::env::var("SUSHLINE_SIGINT_MASTER_FD")
            .unwrap()
            .parse()
            .unwrap();
        let master = unsafe { std::fs::File::from_raw_fd(master) };
        let disposition = match mode.as_str() {
            "ignored" => libc::SIG_IGN,
            "handler" => caller_handler as *const () as usize,
            _ => libc::SIG_DFL,
        };
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = disposition;
            libc::sigemptyset(&mut action.sa_mask);
            assert_eq!(
                libc::sigaction(libc::SIGINT, &action, std::ptr::null_mut()),
                0
            );
        }
        let mut terminal = Terminal::new();
        // Exercise the fatal default without a setter; only opt out explicitly.
        if mode == "default-off" {
            terminal.set_reraise_sigint_default(false);
        }
        let mut line = Editor::new(Config::default(), terminal, History::new());
        let interrupted = std::env::var("SUSHLINE_SIGINT_INTERRUPTED").unwrap() == "true";
        if interrupted {
            line.set_sigint_policy(SigintPolicy::Interrupted);
        }
        let mut hook = InputHook {
            master,
            checks: 0,
            report_signal: matches!(mode.as_str(), "hook" | "early"),
            deliver_signal: !matches!(mode.as_str(), "hook" | "bytes"),
            literal_ctrl_c: mode == "bytes",
        };
        let first = line.read_line(Prompt::new("sigint> "), &mut hook).unwrap();
        // SIG_IGN is not a read interruption; the other nonterminating cases
        // must still honor the independently selected read-result policy.
        if interrupted && mode != "ignored" {
            assert_eq!(first, ReadlineResult::Interrupted);
            assert_eq!(
                line.read_line(Prompt::new("sigint> "), &mut ()).unwrap(),
                ReadlineResult::Line(b"X".to_vec())
            );
        } else {
            assert_eq!(first, ReadlineResult::Line(b"abcX".to_vec()));
        }
        if mode == "handler" {
            assert_eq!(HANDLER_CALLS.load(Ordering::SeqCst), 1);
            assert!(HANDLER_SAW_CANONICAL_MODE.load(Ordering::SeqCst));
        }
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        assert_eq!(
            unsafe { libc::sigaction(libc::SIGINT, std::ptr::null(), &mut action) },
            0
        );
        assert_eq!(action.sa_sigaction, disposition);
        println!("{ACCEPTED_MARKER}");
        std::io::stdout().flush().unwrap();
        unsafe { libc::alarm(0) };
    }

    #[test]
    fn default_disposition_redelivery_defaults_on_and_restores_termios() {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::ExitStatusExt;
        for mode in [
            "default-off",
            "default-on",
            "early",
            "hook",
            "bytes",
            "ignored",
            "handler",
        ] {
            for interrupted in [false, true] {
                let mut master = -1;
                let mut slave = -1;
                unsafe {
                    assert_eq!(
                        libc::openpty(
                            &mut master,
                            &mut slave,
                            std::ptr::null_mut(),
                            std::ptr::null(),
                            std::ptr::null()
                        ),
                        0
                    );
                }
                // openpty descriptors are inherited by the child. Only the
                // master is consumed there; the parent keeps both ends alive.
                let _master = unsafe { OwnedFd::from_raw_fd(master) };
                let slave = unsafe { std::fs::File::from_raw_fd(slave) };
                let mut before: libc::termios = unsafe { std::mem::zeroed() };
                assert_eq!(
                    unsafe { libc::tcgetattr(slave.as_raw_fd(), &mut before) },
                    0
                );
                assert_ne!(before.c_lflag & libc::ICANON, 0);
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "builtin_sigint_policy::reraise_default_child_probe",
                        "--exact",
                        "--nocapture",
                    ])
                    .env(RERAISE_PROBE_ENV, mode)
                    .env("SUSHLINE_SIGINT_MASTER_FD", master.to_string())
                    .env("SUSHLINE_SIGINT_INTERRUPTED", interrupted.to_string())
                    .env("INPUTRC", "/dev/null")
                    .stdin(slave.try_clone().unwrap())
                    .output()
                    .unwrap();
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                let context = format!(
                    "mode={mode}, interrupted={interrupted}: {:?}\n{stdout}\n{stderr}",
                    output.status
                );
                if matches!(mode, "default-on" | "early") {
                    assert_eq!(output.status.signal(), Some(libc::SIGINT), "{context}");
                    assert!(!stdout.contains(ACCEPTED_MARKER), "{context}");
                } else {
                    assert!(output.status.success(), "{context}");
                    assert!(stdout.contains(ACCEPTED_MARKER), "{context}");
                }
                let mut after: libc::termios = unsafe { std::mem::zeroed() };
                assert_eq!(unsafe { libc::tcgetattr(slave.as_raw_fd(), &mut after) }, 0);
                assert_eq!(before.c_iflag, after.c_iflag, "{context}");
                assert_eq!(before.c_oflag, after.c_oflag, "{context}");
                assert_eq!(before.c_cflag, after.c_cflag, "{context}");
                assert_eq!(before.c_lflag, after.c_lflag, "{context}");
                assert_eq!(before.c_cc, after.c_cc, "{context}");
                assert_eq!(
                    unsafe { libc::cfgetispeed(&before) },
                    unsafe { libc::cfgetispeed(&after) },
                    "{context}"
                );
                assert_eq!(
                    unsafe { libc::cfgetospeed(&before) },
                    unsafe { libc::cfgetospeed(&after) },
                    "{context}"
                );
            }
        }
    }
}
