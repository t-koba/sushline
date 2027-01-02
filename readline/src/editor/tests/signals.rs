use super::*;
use crate::HookAccess;
use crate::HookEditor;
use std::time::Instant;

#[test]
fn interrupted_readline_cleans_up_terminal_modes() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Signal(libc::SIGINT)]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set enable-bracketed-paste on")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Interrupted);
    assert!(line.terminal.out.contains("> ^C\r\n"));
    assert!(line.terminal.out.contains("\x1b[?2004h"));
    assert!(line.terminal.out.contains("\x1b[?2004l"));
}

#[test]
fn interrupt_keeps_the_input_that_arrived_with_it() {
    // Custom backends retain Interrupted by default; the suffix remains
    // available to the next read rather than being dropped.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"abc\x03X\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());

    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Interrupted);
    assert!(line.terminal.out.contains("^C\r\n"));

    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"X".to_vec()));
}

#[test]
fn interrupted_readline_marks_current_input_line() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Signal(libc::SIGINT),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());

    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(result, ReadlineResult::Interrupted);
    assert!(line.terminal.out.contains("> ^C\r\n"));
    assert!(line.terminal.cleared_screen > 0);
}

struct OnceSignalHook {
    signal: Option<i32>,
}

impl crate::hooks::Hooks for OnceSignalHook {
    fn check_signals(&mut self, _editor: &mut HookEditor<'_>) -> Option<i32> {
        self.signal.take()
    }
}

#[test]
fn hook_sigint_takes_same_interrupt_path_as_terminal_signal() {
    // `check_signals` SIGINT must echo `^C` and interrupt exactly like a
    // terminal SIGINT event after the shared restore/echo path.
    let terminal = MemoryTerminal::default();
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = OnceSignalHook {
        signal: Some(libc::SIGINT),
    };
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Interrupted);
    assert!(line.terminal.out.contains("> ^C\r\n"));
}

struct SignalEventHook {
    signals: Vec<i32>,
}

impl Hooks for SignalEventHook {
    fn signal_event_hook(&mut self, signal: i32, editor: &mut crate::HookEditor<'_>) {
        editor.insert_text(b"!");
        assert!(editor.snapshot().line.is_empty());
        self.signals.push(signal);
    }
}

#[test]
fn terminal_sigint_does_not_invoke_signal_event_hook() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Signal(libc::SIGINT)]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = SignalEventHook {
        signals: Vec::new(),
    };

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Interrupted
    );
    assert!(line.terminal.out.contains("> ^C\r\n"));
    assert!(
        hooks.signals.is_empty(),
        "SIGINT follows its interrupt path without a signal-event notification"
    );
}

#[cfg(unix)]
#[test]
fn signal_origin_resize_invokes_signal_event_hook_once() {
    // A signal-origin resize notifies once before applying its dimensions. The
    // pinned Readline 8.3-p6 probe recorded one hook call for one controlled
    // SIGWINCH; the read continues after the resize.
    // MemoryTerminal starts at 80 columns, so the plain 45-column prompt fits
    // on one row before the resize and wraps to two rows at 40 columns; the
    // redraw must move the cursor up one row.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::SignalResize {
            signal: libc::SIGWINCH,
            size: TerminalSize {
                columns: 40,
                rows: 10,
            },
        },
        TerminalEvent::Bytes(b"hi\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = SignalEventHook {
        signals: Vec::new(),
    };
    let result = line
        .read_line(Prompt::new("x".repeat(45)), &mut hooks)
        .unwrap();
    assert_eq!(result, ReadlineResult::Line(b"!hi".to_vec()));
    assert_eq!(hooks.signals, vec![libc::SIGWINCH]);
    assert!(
        line.terminal.moved_up.contains(&1),
        "the 45-column prompt wrapping at 40 columns must move up one row: {:?}",
        line.terminal.moved_up
    );
}

#[test]
fn prompt_wrap_is_recomputed_after_terminal_widens() {
    // The 45-column prompt wraps at 40 columns, then fits on one row at 80.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Resize(TerminalSize {
            columns: 40,
            rows: 10,
        }),
        TerminalEvent::Resize(TerminalSize {
            columns: 80,
            rows: 10,
        }),
        TerminalEvent::Bytes(b"hi\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line
        .read_line(Prompt::new("x".repeat(45)), &mut ())
        .unwrap();

    assert_eq!(result, ReadlineResult::Line(b"hi".to_vec()));
    assert_eq!(line.terminal.moved_up, vec![1]);
}

#[test]
fn prompt_cursor_repositions_after_widening_with_multiple_hidden_spans() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Resize(TerminalSize {
            columns: 80,
            rows: 10,
        }),
        TerminalEvent::Bytes(b"x\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.terminal.columns = 40;
    // At 40 columns, the closing hidden span lies after the wrap point.
    let text = format!(r"\[\e[31m\]{}\[\e[0m\]{}", "a".repeat(45), "b".repeat(5));
    let prompt = Prompt::with_escapes(text, crate::PromptEscapes::Shell);
    assert_eq!(prompt.width(), 50);

    assert_eq!(
        line.read_line(prompt, &mut ()).unwrap(),
        ReadlineResult::Line(b"x".to_vec())
    );
    assert_eq!(line.terminal.moved_columns.last(), Some(&51));
}

#[cfg(unix)]
#[test]
fn ordinary_resize_does_not_invoke_signal_event_hook() {
    // Ordinary host-supplied resizes (and Windows console resizes, which also
    // report `Resize`) must never invoke signal hooks.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Resize(TerminalSize {
            columns: 40,
            rows: 10,
        }),
        TerminalEvent::Bytes(b"hi\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = SignalEventHook {
        signals: Vec::new(),
    };
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"hi".to_vec()));
    assert!(
        hooks.signals.is_empty(),
        "ordinary resizes must not invoke signal hooks"
    );
}

#[cfg(unix)]
#[test]
fn session_signal_resize_notifies_once_while_ordinary_resize_does_not() {
    // Host-driven sessions share the blocking-read dispatch: a signal-origin
    // resize notifies once, an ordinary resize never does, and neither ends
    // the read.
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.set_redisplay_callback(|ctx, mut io| {
        if ctx.line == b"!" {
            io.write(&format!("[{}]", ctx.terminal_size.columns))?;
        }
        Ok(crate::RedisplayFrame::single_line())
    });
    let mut hooks = SignalEventHook {
        signals: Vec::new(),
    };
    let mut session = line.start_read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        session
            .feed(
                TerminalEvent::SignalResize {
                    signal: libc::SIGWINCH,
                    size: TerminalSize {
                        columns: 40,
                        rows: 10,
                    },
                },
                &mut hooks,
            )
            .unwrap(),
        std::task::Poll::Pending
    );
    assert_eq!(hooks.signals, vec![libc::SIGWINCH]);
    assert_eq!(
        session
            .feed(
                TerminalEvent::Resize(TerminalSize {
                    columns: 50,
                    rows: 12,
                }),
                &mut hooks,
            )
            .unwrap(),
        std::task::Poll::Pending
    );
    assert_eq!(
        hooks.signals,
        vec![libc::SIGWINCH],
        "ordinary resizes must not invoke signal hooks"
    );
    assert_eq!(
        session
            .feed(TerminalEvent::Bytes(b"hi\r".to_vec()), &mut hooks)
            .unwrap(),
        std::task::Poll::Ready(ReadlineResult::Line(b"!hi".to_vec()))
    );
    assert_eq!(hooks.signals, vec![libc::SIGWINCH]);
    drop(session);
    // The edit redraw precedes application of the signal-origin dimensions.
    let (_, resized) = line.terminal.out.split_once("[80]").unwrap();
    assert!(resized.contains("[40]"));
}

#[cfg(unix)]
#[test]
fn signal_hook_replay_error_still_reenters_raw_mode_after_redelivery() {
    // SIGCHLD is ignored by default; no process-wide handler changes needed.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Signal(libc::SIGCHLD)]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.set_redisplay_callback(|ctx, _| {
        if ctx.line == b"!" {
            return Err(std::io::Error::other("signal redraw"));
        }
        Ok(crate::RedisplayFrame::single_line())
    });
    let mut hooks = SignalEventHook {
        signals: Vec::new(),
    };
    let error = line.read_line(Prompt::new("> "), &mut hooks).unwrap_err();
    assert!(error.to_string().contains("signal redraw"));
    assert_eq!(hooks.signals, vec![libc::SIGCHLD]);
    assert_eq!(line.terminal.input_meta_on_raw_entry.len(), 2);
}

#[cfg(unix)]
#[test]
fn check_signals_replay_error_still_dispatches_reported_signal() {
    // Mirrors `signal_hook_replay_error_still_reenters_raw_mode_after_redelivery`
    // but drives the signal through `check_signals` polling instead of a
    // terminal event. SIGCHLD is ignored by default; no process-wide handler
    // changes needed.
    struct CheckSignalsHook {
        pending: bool,
        signals: Vec<i32>,
    }

    impl Hooks for CheckSignalsHook {
        fn check_signals(&mut self, editor: &mut HookEditor<'_>) -> Option<i32> {
            if !self.pending {
                return None;
            }
            self.pending = false;
            editor.insert_text(b"!");
            Some(libc::SIGCHLD)
        }

        fn signal_event_hook(&mut self, signal: i32, _editor: &mut HookEditor<'_>) {
            self.signals.push(signal);
        }
    }

    let terminal = MemoryTerminal::default();
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.set_redisplay_callback(|ctx, _| {
        if ctx.line == b"!" {
            return Err(std::io::Error::other("signal redraw"));
        }
        Ok(crate::RedisplayFrame::single_line())
    });
    let mut hooks = CheckSignalsHook {
        pending: true,
        signals: Vec::new(),
    };
    let error = line.read_line(Prompt::new("> "), &mut hooks).unwrap_err();
    assert!(error.to_string().contains("signal redraw"));
    assert_eq!(hooks.signals, vec![libc::SIGCHLD]);
    assert_eq!(line.terminal.input_meta_on_raw_entry.len(), 2);
}

#[test]
fn check_signals_replay_meeting_byte_cutoff_accepts_without_new_input() {
    // A signal-free `check_signals` replay that reaches a newly queued exact
    // byte-count cutoff must accept on the same poll without waiting for new
    // terminal input.
    struct CutoffHook {
        pending: bool,
    }

    impl Hooks for CutoffHook {
        fn check_signals(&mut self, editor: &mut HookEditor<'_>) -> Option<i32> {
            if !self.pending {
                return None;
            }
            self.pending = false;
            editor.set_limit(Some(ReadLimit::PerInputByte(
                std::num::NonZeroUsize::new(1).unwrap(),
            )));
            editor.insert_text(b"x");
            None
        }
    }

    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let mut hooks = CutoffHook { pending: true };
    let mut session = line.start_read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        session.poll(&mut hooks).unwrap(),
        std::task::Poll::Ready(ReadlineResult::Line(b"x".to_vec()))
    );
}

#[test]
fn blocking_timeout_preserves_an_event_returned_after_expiration() {
    let start = Instant::now();
    let mut times = [start, start, start, start, start + Duration::from_secs(1)].into_iter();
    let clock = move || times.next().unwrap_or(start + Duration::from_secs(1));
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"late\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());

    assert_eq!(
        line.read_line_with_duration_and_clock(
            Prompt::new("timed> "),
            Duration::from_millis(10),
            &mut (),
            clock,
        )
        .unwrap(),
        ReadlineResult::TimedOut
    );
    assert!(line.terminal.out.ends_with("\r\n"));
    assert!(matches!(
        line.terminal.read_timeouts.as_slice(),
        [Some(timeout)] if *timeout <= Duration::from_millis(10)
    ));
    assert_eq!(
        line.read_line(Prompt::new("next> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"late".to_vec())
    );
}

#[test]
fn queued_input_follows_an_event_buffered_after_timeout_expiration() {
    let start = Instant::now();
    let mut times = [start, start, start, start, start + Duration::from_secs(1)].into_iter();
    let clock = move || times.next().unwrap_or(start + Duration::from_secs(1));
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"late-".to_vec()),
        TerminalEvent::Eof,
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());

    assert_eq!(
        line.read_line_with_duration_and_clock(
            Prompt::new("timed> "),
            Duration::from_millis(10),
            &mut (),
            clock,
        )
        .unwrap(),
        ReadlineResult::TimedOut
    );
    assert!(line.terminal.out.ends_with("\r\n"));
    line.queue_input(b"queued\r");
    assert_eq!(
        line.read_line_with(
            Prompt::new(""),
            ReadOptions::default().with_timeout(Duration::ZERO),
            &mut (),
        )
        .unwrap(),
        ReadlineResult::TimedOut
    );
    assert_eq!(
        line.read_line(Prompt::new("next> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"late-queued".to_vec())
    );
}

#[test]
fn blocking_timeout_includes_startup_but_allows_one_stuffed_batch() {
    use crate::{
        CommandContext, CommandEditor, HookAccess, HookEditor, StartupEditor, TimeoutEvent,
    };
    use std::cell::Cell;

    struct Startup<'a> {
        now: &'a Cell<Instant>,
        stuffed: &'a [u8],
        prepared: bool,
        expired: bool,
        commands: usize,
    }
    impl Hooks for Startup<'_> {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            assert!(editor.timeout_remaining().is_some());
            self.now.set(self.now.get() + Duration::from_millis(90));
            editor.queue_input(self.stuffed);
        }
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            assert_eq!(editor.timeout_remaining(), Some(Duration::ZERO));
            self.prepared = true;
        }
        fn input_available_hook(&mut self, editor: &mut HookEditor<'_>) {
            assert_eq!(editor.timeout_remaining(), Some(Duration::ZERO));
            editor.queue_input(b"later\n");
        }
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(editor.timeout_remaining(), Some(Duration::ZERO));
            self.commands += 1;
            assert_eq!(self.commands, 1);
            editor.queue_input(b"!");
        }
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::ReadDeadline);
            assert!(editor.snapshot().line.is_empty());
            self.expired = true;
        }
    }
    for (before, stuffed) in [
        (b"".as_slice(), b"".as_slice()),
        (b"", b"x\n"),
        (b"x\n", b""),
        (b"x", b"\n"),
        (b"!", b""),
        (b"", b"!"),
    ] {
        // End the simulated startup at real now so live hook queries also
        // see an expired deadline without sleeping.
        let now = Cell::new(Instant::now() - Duration::from_millis(90));
        let mut hooks = Startup {
            now: &now,
            stuffed,
            prepared: false,
            expired: false,
            commands: 0,
        };
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"x\n".to_vec())]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.bind_api()
            .bind_application_command(r#""!""#, "refill")
            .unwrap();
        line.queue_input(before);
        let result = line
            .read_line_with_duration_and_clock(
                Prompt::new("timed> "),
                Duration::from_millis(50),
                &mut hooks,
                || now.get(),
            )
            .unwrap();
        assert!(hooks.prepared);
        assert_eq!(
            hooks.commands,
            usize::from(before == b"!" || stuffed == b"!")
        );
        assert_eq!(
            hooks.expired,
            !before.ends_with(b"\n") && !stuffed.ends_with(b"\n")
        );
        if hooks.expired {
            assert_eq!(result, ReadlineResult::TimedOut);
            assert!(line.history().entries().is_empty());
        } else {
            assert_eq!(result, ReadlineResult::Line(b"x".to_vec()));
        }
        assert!(line.terminal.out.contains("timed> "));
        assert!(line.terminal.out.ends_with("\r\n"));
        assert_eq!(line.terminal.events.len(), 1);
        if !before.is_empty() || !stuffed.is_empty() {
            assert_eq!(
                line.read_line(Prompt::new(""), &mut ()).unwrap(),
                ReadlineResult::Line(b"later".to_vec())
            );
        }
    }
}

#[test]
fn unconsumed_stuffed_input_keeps_startup_grace_for_next_read() {
    use crate::{HookEditor, TimeoutEvent};

    struct NoDeadlineExpiry {
        expiries: usize,
    }

    impl Hooks for NoDeadlineExpiry {
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::ReadDeadline);
            assert!(editor.snapshot().line.is_empty());
            self.expiries += 1;
        }
    }

    let start = Instant::now();
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.queue_input(b"x\ny\n");
    let mut hooks = NoDeadlineExpiry { expiries: 0 };
    // Both deadlines are already due, yet each stuffed line still accepts in
    // order instead of timing out.
    for expected in [b"x".as_slice(), b"y".as_slice()] {
        assert_eq!(
            line.read_line_with_duration_and_clock(
                Prompt::new(""),
                Duration::ZERO,
                &mut hooks,
                || start,
            )
            .unwrap(),
            ReadlineResult::Line(expected.to_vec())
        );
    }
    assert_eq!(
        hooks.expiries, 0,
        "stuffed lines accept before the read deadline can expire"
    );
}

#[test]
fn blocking_grace_preserves_nested_tail_and_host_deadline_order() {
    use std::task::Poll;

    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.queue_input(b"x\n");
    let outer = line.start_read_line(Prompt::new(""), &mut ()).unwrap();
    let mut suspended = outer.suspend().unwrap();
    let mut nested = suspended
        .start_nested_read_line(Prompt::new(""), &mut ())
        .unwrap();
    assert_eq!(
        nested
            .feed(TerminalEvent::Bytes(b"n\ntail-".to_vec()), &mut ())
            .unwrap(),
        Poll::Ready(ReadlineResult::Line(b"n".to_vec()))
    );
    drop(nested);
    let mut outer = suspended.resume().unwrap();
    outer.set_deadline(Some(Instant::now())).unwrap();
    assert_eq!(
        outer
            .feed(TerminalEvent::Bytes(b"host-".to_vec()), &mut ())
            .unwrap(),
        Poll::Ready(ReadlineResult::TimedOut)
    );
    drop(outer);
    line.queue_input(b"last\n");
    for expected in [
        ReadlineResult::Line(b"x".to_vec()),
        ReadlineResult::TimedOut,
    ] {
        assert_eq!(
            line.read_line_with(
                Prompt::new(""),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut (),
            )
            .unwrap(),
            expected
        );
    }
    assert_eq!(
        line.read_line(Prompt::new(""), &mut ()).unwrap(),
        ReadlineResult::Line(b"tail-host-last".to_vec())
    );
}

#[test]
fn timeout_rechecks_embedder_signal_hook() {
    struct AfterTimeoutHook {
        checks: usize,
    }

    impl Hooks for AfterTimeoutHook {
        fn check_signals(&mut self, _editor: &mut HookEditor<'_>) -> Option<i32> {
            self.checks += 1;
            (self.checks == 2).then_some(libc::SIGINT)
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Timeout]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = AfterTimeoutHook { checks: 0 };
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Interrupted
    );
    assert_eq!(hooks.checks, 2);
    assert!(line.terminal.out.contains("^C\r\n"));
}

#[test]
fn wakeup_preserves_pending_key_sequence_and_rechecks_hook() {
    struct CountingHook(usize);

    impl Hooks for CountingHook {
        fn check_signals(&mut self, _editor: &mut HookEditor<'_>) -> Option<i32> {
            self.0 += 1;
            None
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Wakeup,
        TerminalEvent::Bytes(b"X".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\eX\": accept-line").unwrap();
    let mut hooks = CountingHook(0);

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(Vec::new())
    );
    assert_eq!(hooks.0, 3);
}

#[test]
fn wakeup_does_not_restart_pending_key_sequence_deadline() {
    let start = Instant::now();
    let mut times = [
        start,
        start + Duration::from_millis(5),
        start + Duration::from_millis(11),
    ]
    .into_iter();
    let clock = move || times.next().unwrap_or(start + Duration::from_millis(11));
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Wakeup,
        TerminalEvent::Bytes(b"X".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set keyseq-timeout 10\n\"\\eX\": accept-line")
        .unwrap();

    assert_eq!(
        line.read_line_with_clock(Prompt::new("> "), &mut (), clock)
            .unwrap(),
        ReadlineResult::Line(b"X".to_vec())
    );
}

#[test]
fn actual_timeout_still_resolves_a_pending_key_sequence() {
    let start = Instant::now();
    let mut times = [start, start, start + Duration::from_millis(10)].into_iter();
    let clock = move || times.next().unwrap_or(start + Duration::from_millis(10));
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Timeout,
        TerminalEvent::Bytes(b"X".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set keyseq-timeout 10\n\"\\eX\": accept-line")
        .unwrap();

    assert_eq!(
        line.read_line_with_clock(Prompt::new("> "), &mut (), clock)
            .unwrap(),
        ReadlineResult::Line(b"X".to_vec())
    );
}

#[test]
fn sigint_policy_defaults_are_backend_specific() {
    let builtin = Editor::new(Config::default(), crate::Terminal::new(), History::new());
    #[cfg(unix)]
    assert_eq!(builtin.sigint_policy(), SigintPolicy::Continue);
    #[cfg(not(unix))]
    assert_eq!(builtin.sigint_policy(), SigintPolicy::Interrupted);
    let custom = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    assert_eq!(custom.sigint_policy(), SigintPolicy::Interrupted);
}

#[test]
fn custom_terminal_keeps_locale_based_utf8_defaults() {
    let config = Config {
        inputrc_path: crate::InputrcPath::Disabled,
        ..Config::default()
    };
    let expected = crate::variables::Variables::default_for_config(&config);
    let custom = Editor::new(config, MemoryTerminal::default(), History::new());
    assert_eq!(custom.variables().utf8_locale(), expected.utf8_locale());
    for name in ["input-meta", "output-meta", "convert-meta"] {
        assert_eq!(
            custom.variables().is_on(name),
            expected.is_on(name),
            "{name}"
        );
    }
}

#[test]
fn sigint_policy_preserves_suffix_for_terminal_events_and_input_bytes() {
    for policy in [
        None,
        Some(SigintPolicy::Interrupted),
        Some(SigintPolicy::Continue),
    ] {
        for events in [
            vec![
                TerminalEvent::Bytes(b"abc".to_vec()),
                TerminalEvent::Signal(libc::SIGINT),
                TerminalEvent::Bytes(b"X\rnext\r".to_vec()),
            ],
            vec![TerminalEvent::Bytes(b"abc\x03X\rnext\r".to_vec())],
            b"abc\x03X\rnext\r"
                .iter()
                .map(|byte| TerminalEvent::Bytes(vec![*byte]))
                .collect(),
        ] {
            let terminal = MemoryTerminal::with_events(events);
            let mut line = Editor::new(Config::default(), terminal, History::new());
            if let Some(policy) = policy {
                line.set_sigint_policy(policy);
            }
            let first = line.read_line(Prompt::new("> "), &mut ()).unwrap();
            if policy == Some(SigintPolicy::Continue) {
                assert_eq!(first, ReadlineResult::Line(b"abcX".to_vec()));
            } else {
                assert_eq!(first, ReadlineResult::Interrupted);
                assert_eq!(
                    line.read_line(Prompt::new("> "), &mut ()).unwrap(),
                    ReadlineResult::Line(b"X".to_vec())
                );
            }
            assert!(line.terminal.out.contains("^C\r\n"));
            assert_eq!(
                line.read_line(Prompt::new("> "), &mut ()).unwrap(),
                ReadlineResult::Line(b"next".to_vec())
            );
        }
    }
}

#[test]
fn hook_sigint_policy_preserves_partial_line_and_queued_suffix() {
    struct AfterPrefixHook(usize);
    impl Hooks for AfterPrefixHook {
        fn check_signals(&mut self, _editor: &mut HookEditor<'_>) -> Option<i32> {
            self.0 += 1;
            (self.0 == 2).then_some(libc::SIGINT)
        }
    }
    for policy in [SigintPolicy::Continue, SigintPolicy::Interrupted] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"abc".to_vec()),
            TerminalEvent::Bytes(b"X\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.set_sigint_policy(policy);
        let first = line
            .read_line(Prompt::new("> "), &mut AfterPrefixHook(0))
            .unwrap();
        if policy == SigintPolicy::Continue {
            assert_eq!(first, ReadlineResult::Line(b"abcX".to_vec()));
            assert_eq!(line.terminal.input_meta_on_raw_entry.len(), 2);
        } else {
            assert_eq!(first, ReadlineResult::Interrupted);
            assert_eq!(
                line.read_line(Prompt::new("> "), &mut ()).unwrap(),
                ReadlineResult::Line(b"X".to_vec())
            );
        }
    }
}

#[test]
fn continued_sigint_restores_editor_terminal_modes_before_reading_again() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Signal(libc::SIGINT),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.set_sigint_policy(SigintPolicy::Continue);
    line.load_inputrc_str("set enable-bracketed-paste on")
        .unwrap();

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(Vec::new())
    );
    assert_eq!(line.terminal.out.matches("\x1b[?2004h").count(), 2);
    assert_eq!(line.terminal.out.matches("\x1b[?2004l").count(), 1);
    assert_eq!(line.terminal.meta_enabled, [true, true, false]);
}

#[test]
fn sigint_aborts_reverse_search_before_the_next_key() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x12needle".to_vec()),
        TerminalEvent::Signal(libc::SIGINT),
        TerminalEvent::Bytes(b"X\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.set_sigint_policy(SigintPolicy::Continue);

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"X".to_vec())
    );
}

#[test]
fn ctrl_c_byte_aborts_reverse_search_before_the_next_key() {
    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x12needle\x03X\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.set_sigint_policy(SigintPolicy::Continue);

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"X".to_vec())
    );
}

#[test]
fn idle_interval_counts_completion_replay_but_not_callback_time() {
    use std::cell::Cell;

    const INITIAL: Duration = Duration::from_millis(20);
    const BACKOFF: Duration = Duration::from_millis(30);
    struct SlowListing<'a>(&'a Cell<Instant>);
    impl Hooks for SlowListing<'_> {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(INITIAL)
        }

        fn event_hook(&mut self, editor: &mut crate::EventEditor<'_>) {
            if editor.event_hook_interval() == Some(INITIAL) {
                assert_eq!(
                    editor.set_event_hook_interval(Some(Duration::ZERO)),
                    Some(INITIAL)
                );
                return;
            }
            assert_eq!(editor.snapshot().line, b"x");
            assert_eq!(
                editor.set_event_hook_interval(Some(BACKOFF)),
                Some(Duration::ZERO)
            );
            self.0.set(self.0.get() + Duration::from_millis(3));
            editor.list_completions();
        }

        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0.set(self.0.get() + Duration::from_millis(4));
            Some(CompletionResponse::default())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Timeout,
        TerminalEvent::Bytes(b"x".to_vec()),
        TerminalEvent::Timeout,
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let start = Instant::now();
    let now = Cell::new(start + INITIAL);
    let mut hooks = SlowListing(&now);
    let mut initial = Some(start);
    let clock = || initial.take().unwrap_or_else(|| now.get());
    line.read_line_with_clock(Prompt::new("> "), &mut hooks, clock)
        .unwrap();
    assert_eq!(
        &line.terminal.read_timeouts[1..],
        &[
            Some(Duration::ZERO),
            Some(Duration::ZERO),
            Some(Duration::from_millis(26))
        ]
    );
}
