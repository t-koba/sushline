use super::*;

fn replace_externally(
    read: &mut readline::ReadLineSession<'_, MemoryTerminal>,
    hooks: &mut IdleEdit,
    idle: bool,
) {
    if idle {
        std::thread::sleep(read.next_timeout().unwrap());
        assert_eq!(read.poll(hooks).unwrap(), Poll::Pending);
    } else {
        read.apply_edit(Edit {
            line: Some(b"idle".to_vec()),
            point: Some(4),
            ..Edit::default()
        })
        .unwrap();
    }
}

#[test]
fn check_signals_edit_redraws_before_waiting_for_input() {
    struct EditingSignals {
        pending_edit: bool,
    }

    impl Hooks for EditingSignals {
        fn check_signals(&mut self, editor: &mut HookEditor<'_>) -> Option<i32> {
            if self.pending_edit {
                self.pending_edit = false;
                editor.insert_text(b"x");
            }
            None
        }
    }

    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = EditingSignals {
        pending_edit: false,
    };
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    output.lock().unwrap().clear();
    hooks.pending_edit = true;
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    let display = output.lock().unwrap().clone();
    assert!(
        display.contains("> x"),
        "the queued edit must redraw before the poll waits: {display:?}"
    );
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"x".to_vec()))
    );
}

#[test]
fn external_edits_cancel_history_search() {
    for idle in [false, true] {
        let mut editor = editor(24);
        editor.history_mut().push("previous needle");
        editor.history_mut().reset_cursor();
        let output = editor.terminal_mut().capture_output();
        let mut hooks = IdleEdit { accept: false };
        let mut read = editor
            .start_read_line(Prompt::new("event> "), &mut hooks)
            .unwrap();
        assert_eq!(
            read.feed(bytes(b"draft\x12need"), &mut hooks).unwrap(),
            Poll::Pending
        );
        assert!(output.lock().unwrap().contains("`need': previous needle"));
        output.lock().unwrap().clear();
        replace_externally(&mut read, &mut hooks, idle);
        let display = output.lock().unwrap().clone();
        let accepted = read.feed(bytes(b"\x07!\r"), &mut hooks).unwrap();
        assert_eq!(
            accepted,
            Poll::Ready(ReadlineResult::Line(b"idle!".to_vec())),
            "idle={idle}, display={display:?}"
        );
        assert!(
            display.contains("event> idle"),
            "idle={idle}, display={display:?}"
        );
    }
}

#[test]
fn external_edits_end_yank_cycles() {
    for idle in [false, true] {
        for (start, yanked, resume, expected) in [
            (b"\x1b.".as_slice(), b"new", b"\x1b.", b"idlenew".as_slice()),
            (b"cut\x01\x0b\x19", b"cut", b"\x1by", b"idle"),
        ] {
            let mut editor = editor(24);
            editor.history_mut().push("echo old");
            editor.history_mut().push("echo new");
            editor.history_mut().reset_cursor();
            let mut hooks = IdleEdit { accept: false };
            let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
            assert_eq!(read.feed(bytes(start), &mut hooks).unwrap(), Poll::Pending);
            assert_eq!(read.snapshot().unwrap().line, yanked);
            replace_externally(&mut read, &mut hooks, idle);
            assert_eq!(read.feed(bytes(resume), &mut hooks).unwrap(), Poll::Pending);
            assert_eq!(read.snapshot().unwrap().line, expected, "idle={idle}");
        }
    }
}

#[test]
fn hook_register_undo_edit_validates_in_queue_order() {
    struct Order;
    impl Hooks for Order {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            let line = |text: &[u8]| Edit {
                line: Some(text.to_vec()),
                point: Some(text.len()),
                ..Edit::default()
            };
            editor.apply_edit(line(b"baseX"));
            editor.register_undo_edit(4, b"X", b"");
            editor.apply_edit(line(b"baseXtail"));
            editor.undo();
            editor.undo();
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            let snapshot = editor.snapshot();
            assert_eq!((snapshot.line, snapshot.point), (&b"base"[..], 4));
            editor.register_undo_edit(4, b"", b"!");
            editor.register_undo_edit(5, b"", b"?");
            editor.register_undo_edit(usize::MAX, b"X", b"");
            editor.register_undo_edit(0, b"B", b"");
            editor.register_undo_edit(0, b"", b"");
            editor.undo();
        }
    }

    let mut editor = editor(24);
    let read = editor.start_read_line(Prompt::new(""), &mut Order).unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"base!");
}

#[test]
fn hook_bells_bracket_the_initial_render() {
    struct Bell;
    impl Hooks for Bell {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit_group([Edit {
                line: Some(b"abc".to_vec()),
                ..Edit::default()
            }]);
            editor.ring_bell();
        }
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.ring_bell();
        }
    }

    let render = |style: &str| {
        let mut editor = editor(24);
        editor
            .load_inputrc_str(&format!("set bell-style {style}"))
            .unwrap();
        let output = editor.terminal_mut().capture_output();
        let read = editor
            .start_read_line(Prompt::new("> "), &mut Bell)
            .unwrap();
        let draft = read.snapshot().unwrap();
        assert_eq!(draft.line, b"abc");
        assert_eq!(draft.undo_list.len(), 1);
        output.lock().unwrap().clone()
    };
    let silent = render("none");
    assert!(silent.contains("> abc"));
    assert!(!silent.contains('\x07'));
    let flash = "\x1b[?5h\x1b[?5l";
    assert_eq!(render("visible"), format!("{flash}{silent}{flash}"));
}

#[test]
fn hook_register_undo_edit_and_bell_preserve_search() {
    struct Undo;
    impl Hooks for Undo {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            editor.apply_edit(Edit::default());
            editor.apply_edit_group([]);
            editor.apply_edit_group([Edit::default()]);
            editor.insert_text(b"");
            editor.undo(); // Empty stack: ring once.
            editor.ring_bell();
            editor.register_undo_edit(0, b"previous", b"next");
        }
    }

    let mut editor = editor(24);
    editor.history_mut().push("previous needle");
    editor.history_mut().reset_cursor();
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut Undo)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x12need"), &mut Undo).unwrap(),
        Poll::Pending
    );
    output.lock().unwrap().clear();
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(read.poll(&mut Undo).unwrap(), Poll::Pending);
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.search_mode,
        ReadLineSearchMode::Incremental
    );
    assert_eq!(read.snapshot().unwrap().undo_list.len(), 1);
    assert_eq!(*output.lock().unwrap(), "\x07\x07");
}

#[test]
fn hook_undo_follows_edit_order_and_redraws_before_acceptance() {
    fn line(text: &str) -> Edit {
        Edit {
            line: Some(text.as_bytes().to_vec()),
            ..Edit::default()
        }
    }

    struct Undo;
    impl Hooks for Undo {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.undo(); // Empty stack: ring before applying the edits.
            editor.apply_edit(line("base"));
            editor.apply_edit_group([line("baseAB"), Edit::default(), line("baseABCD")]);
            editor.apply_edit(line("discard"));
            editor.undo();
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit_group([line("temp"), line("remove")]);
            editor.undo();
            editor.undo();
            assert_eq!(editor.snapshot().line, b"baseABCD");
        }

        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            assert_eq!(editor.snapshot().line, b"base");
            editor.apply_edit_group([line("idle"), line("idle draft")]);
            editor.undo();
            editor.undo();
            editor.accept_line();
        }
    }

    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut Undo)
        .unwrap();
    assert_eq!(output.lock().unwrap().matches('\x07').count(), 1);
    assert!(output.lock().unwrap().contains("> base"));
    output.lock().unwrap().clear();
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(
        read.poll(&mut Undo).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
    assert!(output.lock().unwrap().contains("> "));
}

#[test]
fn hook_undo_boundaries_separate_insert_text_from_typing() {
    struct Boundary(fn(&mut StartupEditor<'_>, Edit));
    impl Hooks for Boundary {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.insert_text(b"a");
            (self.0)(
                editor,
                Edit {
                    line: Some(b"AB".to_vec()),
                    point: Some(2),
                    ..Edit::default()
                },
            );
        }
    }

    for (mut hooks, draft, previous) in [
        (
            Boundary(|e, edit| e.apply_edit_group([edit])),
            &b"AB"[..],
            &b"a"[..],
        ),
        (Boundary(|e, edit| e.apply_edit(edit)), b"AB", b"a"),
        (
            Boundary(|e, _| e.register_undo_edit(0, b"a", b"b")),
            b"a",
            b"b",
        ),
    ] {
        let mut editor = editor(24);
        let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
        assert_eq!(
            read.feed(bytes(b"x\x1f"), &mut hooks).unwrap(),
            Poll::Pending
        );
        let snapshot = read.snapshot().unwrap();
        assert_eq!((snapshot.line, snapshot.point), (draft, draft.len()));
        assert_eq!(
            read.feed(bytes(b"\x1f"), &mut hooks).unwrap(),
            Poll::Pending
        );
        assert_eq!(read.snapshot().unwrap().line, previous);
    }
}

#[test]
fn hook_insert_text_groups_a_following_byte_only_below_twenty_bytes() {
    struct Insert(usize);
    impl Hooks for Insert {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"bab".to_vec()),
                point: Some(1),
                ..Edit::default()
            });
            editor.insert_text(&[b'a'; 20][..self.0]);
        }
    }

    for (len, keys, retained) in [(19, &b"x\x1f"[..], 0), (20, b"x\x1f", 20), (20, b"\x1f", 0)] {
        let mut editor = editor(24);
        let mut hooks = Insert(len);
        let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
        assert_eq!(read.feed(bytes(keys), &mut hooks).unwrap(), Poll::Pending);
        let draft = read.snapshot().unwrap();
        assert_eq!(draft.point, 1 + retained);
        assert_eq!(
            draft.line,
            format!("b{}ab", "a".repeat(retained)).as_bytes()
        );
    }
}

#[test]
fn hook_insert_text_uses_the_queued_byte_point_and_undo_order() {
    struct Insert;
    impl Hooks for Insert {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"ab".to_vec()),
                point: Some(1),
                ..Edit::default()
            });
            editor.insert_text(b"\xffX");
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            let draft = editor.snapshot();
            assert_eq!(draft.line, b"a\xffXb");
            assert_eq!(draft.point, 3);
            editor.undo();
            editor.insert_text(b"\xfeY");
        }

        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            editor.undo();
            editor.insert_text(b"discard");
            editor.undo();
            editor.insert_text(b"\xff!");
            assert_eq!(editor.snapshot().line, b"a\xfeYb");
            editor.accept_line();
        }
    }

    let mut editor = editor(24);
    let mut read = editor
        .start_read_line(Prompt::new(""), &mut Insert)
        .unwrap();
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(
        read.poll(&mut Insert).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"a\xff!b".to_vec()))
    );
}

#[test]
fn hook_grouped_inserts_undo_as_one_step_in_startup_and_preinput() {
    fn line(text: &str) -> Edit {
        Edit {
            line: Some(text.as_bytes().to_vec()),
            point: Some(text.len()),
            ..Edit::default()
        }
    }

    #[derive(Clone, Copy)]
    enum Moment {
        StartupGrouped,
        StartupUngrouped,
        PreInputGrouped,
        PreInputUngrouped,
    }

    struct Grouped(Moment);
    impl Hooks for Grouped {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            if let Moment::StartupGrouped = self.0 {
                // Mirrors the pinned GNU 8.3-p6 probe's startup_group stage:
                // base ungrouped, AB and CD as one group, one undo clears the group.
                editor.apply_edit(line("base"));
                editor.apply_edit_group([line("baseAB"), line("baseABCD")]);
                editor.undo();
            }
            if let Moment::StartupUngrouped = self.0 {
                // Ungrouped control: the same inserts without grouping clear one insert.
                editor.apply_edit(line("base"));
                editor.apply_edit(line("baseAB"));
                editor.apply_edit(line("baseABCD"));
                editor.undo();
            }
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            match self.0 {
                Moment::StartupGrouped => {
                    assert_eq!(editor.snapshot().line, b"base");
                    assert_eq!(editor.snapshot().point, 4);
                }
                Moment::StartupUngrouped => {
                    assert_eq!(editor.snapshot().line, b"baseAB");
                    assert_eq!(editor.snapshot().point, 6);
                }
                Moment::PreInputGrouped => {
                    editor.apply_edit(line("base"));
                    editor.apply_edit_group([line("baseAB"), line("baseABCD")]);
                    editor.undo();
                }
                Moment::PreInputUngrouped => {
                    editor.apply_edit(line("base"));
                    editor.apply_edit(line("baseAB"));
                    editor.apply_edit(line("baseABCD"));
                    editor.undo();
                }
            }
        }
    }

    for (moment, expected) in [
        (Moment::StartupGrouped, &b"base"[..]),
        (Moment::StartupUngrouped, &b"baseAB"[..]),
        (Moment::PreInputGrouped, &b"base"[..]),
        (Moment::PreInputUngrouped, &b"baseAB"[..]),
    ] {
        let mut editor = editor(24);
        let mut hooks = Grouped(moment);
        let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
        let (draft_line, draft_point) = {
            let draft = read.snapshot().unwrap();
            (draft.line.to_vec(), draft.point)
        };
        assert_eq!(
            read.feed(bytes(b"\r"), &mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(expected.to_vec()))
        );
        let accepted_point = match expected {
            b"base" => 4,
            _ => 6,
        };
        assert_eq!(draft_line, expected);
        assert_eq!(draft_point, accepted_point);
    }
}

#[test]
fn hook_grouped_inserts_undo_as_one_step_in_event_hook() {
    fn line(text: &str) -> Edit {
        Edit {
            line: Some(text.as_bytes().to_vec()),
            point: Some(text.len()),
            ..Edit::default()
        }
    }

    struct Grouped(bool);
    impl Hooks for Grouped {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            if self.0 {
                editor.apply_edit(line("base"));
                editor.apply_edit_group([line("baseAB"), line("baseABCD")]);
            } else {
                editor.apply_edit(line("base"));
                editor.apply_edit(line("baseAB"));
                editor.apply_edit(line("baseABCD"));
            }
            editor.undo();
            editor.accept_line();
        }
    }

    for (grouped, expected) in [(true, &b"base"[..]), (false, &b"baseAB"[..])] {
        let mut editor = editor(24);
        let mut hooks = Grouped(grouped);
        let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
        std::thread::sleep(read.next_timeout().unwrap());
        assert_eq!(
            read.poll(&mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(expected.to_vec()))
        );
    }
}

#[test]
fn idle_edit_redraws_before_input_and_can_finish_the_poll() {
    for accept in [false, true] {
        let mut editor = editor(24);
        let output = editor.terminal_mut().capture_output();
        let mut hooks = IdleEdit { accept };
        let mut read = editor
            .start_read_line(Prompt::new("old> "), &mut hooks)
            .unwrap();
        std::thread::sleep(read.next_timeout().unwrap());
        let result = read.poll(&mut hooks).unwrap();
        assert!(output.lock().unwrap().contains("event> idle"));
        if accept {
            assert_eq!(result, Poll::Ready(ReadlineResult::Line(b"idle".to_vec())));
        } else {
            assert_eq!(result, Poll::Pending);
            assert_eq!(
                read.feed(bytes(b"\x01ab\r"), &mut hooks).unwrap(),
                Poll::Ready(ReadlineResult::Line(b"idleQQab".to_vec()))
            );
        }
        assert!(read.snapshot().is_none());
        drop(read);
        assert_eq!(editor.terminal().restores, 1);
    }
}

#[test]
fn blocking_idle_acceptance_needs_no_further_terminal_read() {
    let mut editor = editor(24);
    let terminal = editor.terminal_mut();
    terminal.reject_reads = false;
    let mut waited = false;
    terminal.read_from = Some(Mutex::new(Box::new(move |timeout| {
        assert!(!waited, "read again after idle acceptance");
        waited = true;
        std::thread::sleep(timeout.unwrap());
        TerminalEvent::Timeout
    })));
    let result = editor
        .read_line(Prompt::new("old> "), &mut IdleEdit { accept: true })
        .unwrap();
    assert_eq!(result, ReadlineResult::Line(b"idle".to_vec()));
}

#[test]
fn blocking_read_wakes_for_idle_hooks_without_a_read_deadline() {
    const INTERVAL: Duration = Duration::from_millis(5);
    struct IdleHook {
        calls: Vec<&'static str>,
    }
    impl Hooks for IdleHook {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(INTERVAL)
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            self.calls.push("idle");
            if self.calls.len() == 2 {
                editor.queue_input(b"ready\x0f\r");
            }
        }

        fn input_available_hook(&mut self, _: &mut HookEditor<'_>) {
            self.calls.push("input");
        }

        fn on_command(&mut self, _: CommandContext<'_>, _: &mut CommandEditor) {
            self.calls.push("command");
        }

        fn timeout_event_hook(&mut self, kind: TimeoutEvent, _: &mut HookEditor<'_>) {
            panic!("idle wakeup is not an editor timeout: {kind:?}");
        }
    }

    let mut terminal = MemoryTerminal::with_events(Vec::new());
    let mut waits = 0;
    terminal.read_from = Some(Mutex::new(Box::new(move |timeout| {
        let timeout = timeout.expect("idle hook must set a finite wait");
        assert!(timeout <= INTERVAL);
        waits += 1;
        assert!(waits <= 8, "idle callbacks failed to supply input");
        std::thread::sleep(timeout);
        TerminalEvent::Timeout
    })));
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        keyseq_timeout_ms: 0,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "observe-dispatch")
        .unwrap();
    let mut hooks = IdleHook { calls: Vec::new() };
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"ready".to_vec())
    );
    assert_eq!(hooks.calls, ["idle", "idle", "input", "command"]);
}

#[test]
fn blocking_signal_poll_wait_is_not_a_key_sequence_timeout() {
    const WAIT: Duration = Duration::from_millis(1);
    let mut terminal = MemoryTerminal::with_events(Vec::new());
    let mut events = [TerminalEvent::Timeout, bytes(b"ready\r")].into_iter();
    terminal.read_from = Some(Mutex::new(Box::new(move |timeout| {
        assert_eq!(timeout, Some(WAIT));
        let event = events.next().expect("read should finish on ready input");
        if event == TerminalEvent::Timeout {
            std::thread::sleep(WAIT);
        }
        event
    })));
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        keyseq_timeout_ms: 1,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let mut hooks = Notifications::default();
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"ready".to_vec())
    );
    assert!(hooks.timeouts.is_empty());
}

#[test]
fn session_polls_idle_hooks_at_the_interval_sampled_after_startup() {
    struct IdleHook {
        interval: Duration,
        initialized: bool,
        samples: Cell<usize>,
        ticks: usize,
    }
    impl Hooks for IdleHook {
        fn pre_input(&mut self, _editor: &mut StartupEditor<'_>) {
            self.initialized = true;
        }

        fn event_hook_interval(&self) -> Option<Duration> {
            assert!(self.initialized);
            self.samples.set(self.samples.get() + 1);
            Some(self.interval)
        }

        fn event_hook(&mut self, _: &mut EventEditor<'_>) {
            self.ticks += 1;
        }
    }

    let mut editor = editor(24);
    let mut hooks = IdleHook {
        interval: Duration::MAX,
        initialized: false,
        samples: Cell::new(0),
        ticks: 0,
    };
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    hooks.interval = Duration::from_millis(5);
    assert!(read.next_timeout().unwrap() > Duration::from_secs(60));
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(hooks.ticks, 0);
    drop(read);

    hooks.initialized = false;
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    let wait = read.next_timeout().unwrap();
    assert!(wait <= hooks.interval);
    std::thread::sleep(wait + hooks.interval * 2);
    assert_eq!(read.next_timeout(), Some(Duration::ZERO));
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(hooks.ticks, 1, "missed ticks must not replay");
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(
        read.feed(bytes(b"ready\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"ready".to_vec()))
    );
    assert_eq!(hooks.ticks, 1, "ready input must precede idle work");
    assert_eq!(hooks.samples.get(), 2);
    assert_eq!(read.next_timeout(), None);
}

#[test]
fn startup_can_disable_initial_zero_idle_interval() {
    struct Disabled;
    impl Hooks for Disabled {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::ZERO)
        }
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.set_event_hook_interval(None);
        }
        fn event_hook(&mut self, _: &mut EventEditor<'_>) {
            panic!("startup disabled idle callbacks");
        }
    }
    let mut editor = editor(24);
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut Disabled)
        .unwrap();
    assert_eq!(read.next_timeout(), None);
    assert_eq!(read.poll(&mut Disabled).unwrap(), Poll::Pending);
}

#[test]
fn zero_idle_polls_once_per_call_and_restores_terminal() {
    struct Idle(usize);
    impl Hooks for Idle {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::ZERO)
        }
        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            self.0 += 1;
            assert!(self.0 <= 2);
            if self.0 == 2 {
                assert_eq!(editor.set_event_hook_interval(None), Some(Duration::ZERO));
                assert_eq!(editor.event_hook_interval(), None);
            }
        }
        fn input_available_hook(&mut self, editor: &mut HookEditor<'_>) {
            assert_eq!(editor.set_event_hook_interval(Some(Duration::ZERO)), None);
        }
    }
    let mut editor = editor(24);
    let mut hooks = Idle(0);
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    for tick in 1..=2 {
        assert_eq!(read.next_timeout(), Some(Duration::ZERO));
        assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
        assert_eq!(hooks.0, tick);
    }
    assert_eq!(read.next_timeout(), None);
    assert_eq!(read.feed(bytes(b"x"), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(read.next_timeout(), Some(Duration::ZERO));
    read.set_deadline(Some(Instant::now())).unwrap();
    assert_eq!(
        read.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::TimedOut)
    );
    drop(read);
    assert!(editor.terminal().out.ends_with("\r\n"));
    assert_eq!(editor.terminal().restores, 1);
}

#[test]
fn sigint_skips_signal_notification_without_changing_policy() {
    let mut editor = editor(24);
    let mut hooks = Notifications::default();
    editor.set_sigint_policy(SigintPolicy::Continue);
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(TerminalEvent::Signal(libc::SIGINT), &mut hooks)
            .unwrap(),
        Poll::Pending
    );
    assert!(hooks.signals.is_empty());
    assert_eq!(
        read.feed(bytes(b"continue\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"continue".to_vec()))
    );
    drop(read);

    editor.set_sigint_policy(SigintPolicy::Interrupted);
    hooks.pending_signal = Some(libc::SIGINT);
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Interrupted)
    );
    assert!(hooks.signals.is_empty());
}

#[test]
fn zero_duration_blocking_timeout_finalizes_the_prompt() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    pin_terminal_defaults(&mut editor);

    struct Deadline;
    impl Hooks for Deadline {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"draft".to_vec()),
                point: Some(4),
                mark: None,
            });
        }

        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::ReadDeadline);
            assert_eq!(editor.timeout_remaining(), Some(Duration::ZERO));
            editor.insert_text(b"!");
            let entry = editor.snapshot();
            assert_eq!((entry.line, entry.point), (&b"draft"[..], 4));
            editor.queue_input(b"next\r");
        }
    }
    editor.set_redisplay_callback(|ctx, mut io| {
        io.write(&format!(
            "{}:{}",
            std::str::from_utf8(ctx.line).unwrap(),
            ctx.point
        ))?;
        Ok(readline::RedisplayFrame::single_line())
    });
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut Deadline
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    assert!(editor.terminal().out.ends_with("draf!t:5\r\n"));
    assert!(editor.history().entries().is_empty());
    assert_eq!(editor.terminal().restores, 1);
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut ()).unwrap(),
        ReadlineResult::Line(b"next".to_vec())
    );
}

#[test]
fn read_deadline_hook_refuses_completion_invocation() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .load_inputrc_str("set completion-query-items 1")
        .unwrap();
    struct Deadline {
        complete_calls: usize,
    }
    impl Hooks for Deadline {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"a".to_vec()),
                point: Some(1),
                mark: None,
            });
        }
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::ReadDeadline);
            assert!(editor.invoke_named_command("possible-completions", 1));
            // Point is at end of line, so this name takes its listing branch.
            assert!(editor.invoke_named_command("delete-char-or-list", 1));
        }
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.complete_calls += 1;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: ["alpha", "apricot"]
                    .into_iter()
                    .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
                    .collect(),
                ..Default::default()
            })
        }
    }
    let mut hooks = Deadline { complete_calls: 0 };
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut hooks
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    // Invoked completions still dispatch and generate at the deadline; only
    // their listing display is suppressed, so no confirmation starts.
    assert_eq!(hooks.complete_calls, 2);
    assert!(
        !editor.terminal().out.contains("Display all"),
        "suppressed listing must not prompt: {:?}",
        editor.terminal().out
    );
}

#[test]
fn read_deadline_hook_preserves_noninteractive_completion() {
    // Export lists through terminal writes, not the confirmation/pager
    // display, so a deadline invocation still generates and exports.
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    struct ExportDeadline {
        complete_calls: usize,
    }
    impl Hooks for ExportDeadline {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"a".to_vec()),
                point: Some(1),
                mark: None,
            });
        }
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::ReadDeadline);
            assert!(editor.invoke_named_command("export-completions", 1));
        }
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.complete_calls += 1;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: ["alpha", "apricot"]
                    .into_iter()
                    .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
                    .collect(),
                ..Default::default()
            })
        }
    }
    let mut hooks = ExportDeadline { complete_calls: 0 };
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut hooks
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    assert_eq!(hooks.complete_calls, 1);
    assert!(
        editor.terminal().out.contains("alpha") && editor.terminal().out.contains("apricot"),
        "export must still write candidates at ReadDeadline: {:?}",
        editor.terminal().out
    );

    // A single-match `complete` inserts into the draft without starting a
    // listing, so the deadline invocation still applies it.
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    struct SingleDeadline {
        complete_calls: usize,
    }
    impl Hooks for SingleDeadline {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"a".to_vec()),
                point: Some(1),
                mark: None,
            });
        }
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::ReadDeadline);
            assert!(editor.invoke_named_command("complete", 1));
        }
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.complete_calls += 1;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"alpha".to_vec())],
                ..Default::default()
            })
        }
    }
    editor.set_redisplay_callback(|ctx, mut io| {
        io.write(&format!(
            "{}:{}",
            std::str::from_utf8(ctx.line).unwrap(),
            ctx.point
        ))?;
        Ok(readline::RedisplayFrame::single_line())
    });
    let mut hooks = SingleDeadline { complete_calls: 0 };
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut hooks
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    assert_eq!(hooks.complete_calls, 1);
    assert!(
        editor.terminal().out.contains("alpha"),
        "single-match insertion must apply at ReadDeadline: {:?}",
        editor.terminal().out
    );
}

#[test]
fn read_deadline_hook_preserves_noninteractive_invocation() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    pin_terminal_defaults(&mut editor);
    struct Deadline;
    impl Hooks for Deadline {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"ab".to_vec()),
                point: Some(2),
                mark: None,
            });
        }
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::ReadDeadline);
            assert!(editor.invoke_named_command("backward-char", 1));
        }
    }
    editor.set_redisplay_callback(|ctx, mut io| {
        io.write(&format!(
            "{}:{}",
            std::str::from_utf8(ctx.line).unwrap(),
            ctx.point
        ))?;
        Ok(readline::RedisplayFrame::single_line())
    });
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut Deadline
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    assert!(
        editor.terminal().out.ends_with("ab:1\r\n"),
        "backward-char must dispatch at ReadDeadline: {:?}",
        editor.terminal().out
    );
}

#[test]
fn key_sequence_hook_allows_completion_invocation() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set keyseq-timeout 1\n\"ab\": accept-line\nset completion-query-items 1")
        .unwrap();
    struct KeySeq {
        complete_calls: usize,
    }
    impl Hooks for KeySeq {
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::KeySequence);
            assert!(editor.invoke_named_command("possible-completions", 1));
        }
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.complete_calls += 1;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: ["alpha", "apricot"]
                    .into_iter()
                    .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
                    .collect(),
                ..Default::default()
            })
        }
    }
    let mut hooks = KeySeq { complete_calls: 0 };
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(read.feed(bytes(b"a"), &mut hooks).unwrap(), Poll::Pending);
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(
        read.feed(TerminalEvent::Timeout, &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(hooks.complete_calls, 1);
    assert!(
        output
            .lock()
            .unwrap()
            .contains("Display all 2 possibilities? (y or n)"),
        "KeySequence completion must prompt: {:?}",
        output.lock().unwrap().clone()
    );
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.completion_prompt,
        ReadLineCompletionPrompt::Confirmation
    );
    assert_eq!(read.feed(bytes(b"n"), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.completion_prompt,
        ReadLineCompletionPrompt::None
    );
    assert!(matches!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(_))
    ));
}

#[test]
fn unrepresentable_blocking_timeout_reports_invalid_input_and_cleans_up() {
    if Instant::now().checked_add(Duration::MAX).is_some() {
        return;
    }
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    let error = editor
        .read_line_with(
            Prompt::new("timed> "),
            ReadOptions::default().with_timeout(Duration::MAX),
            &mut (),
        )
        .unwrap_err();
    assert!(matches!(
        error,
        ReadlineError::Io(ref error) if error.kind() == io::ErrorKind::InvalidInput
    ));
    assert_eq!(editor.terminal().restores, 1);
}

#[test]
fn blocking_timeout_accepts_input_before_expiration() {
    let terminal = MemoryTerminal::with_events(vec![bytes(b"ready\r")]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::from_secs(1)),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(b"ready".to_vec())
    );
}

#[test]
fn session_deadline_is_reported_and_can_be_cleared() {
    let mut editor = editor(24);
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(read.next_timeout(), None);
    let checkpoint = read.save_state().unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    read.set_deadline(Some(deadline)).unwrap();
    read.restore_state(checkpoint).unwrap();
    let timeout = read.next_timeout().unwrap();
    assert!(timeout <= Duration::from_secs(120));

    read.set_deadline(None).unwrap();
    assert_eq!(read.next_timeout(), None);
    assert_eq!(read.poll(&mut ()).unwrap(), Poll::Pending);
}

#[test]
fn session_deadline_preempts_late_input_and_preserves_it_for_the_next_read() {
    let mut editor = editor(24);
    let mut hooks = Notifications::default();
    let mut read = editor
        .start_read_line(Prompt::new("old> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"abandoned"), &mut hooks).unwrap(),
        Poll::Pending
    );
    read.set_deadline(Some(Instant::now() - Duration::from_secs(1)))
        .unwrap();
    assert_eq!(read.next_timeout(), Some(Duration::ZERO));
    assert_eq!(
        read.feed(bytes(b"later"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::TimedOut)
    );
    assert!(read.snapshot().is_none());
    assert!(read.poll(&mut hooks).is_err());
    assert_eq!(hooks.timeouts, [TimeoutEvent::ReadDeadline]);
    drop(read);
    assert!(editor.history().entries().is_empty());

    let mut next = editor
        .start_read_line(Prompt::new("fresh> "), &mut hooks)
        .unwrap();
    assert_eq!(next.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(next.snapshot().unwrap().line, b"later");
    assert_eq!(
        next.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"later".to_vec()))
    );
    drop(next);

    let output = &editor.terminal().out;
    let abandoned = output.find("old> abandoned").unwrap();
    let fresh = abandoned + output[abandoned..].find("fresh> ").unwrap();
    assert!(
        output[abandoned..fresh].contains("\r\n"),
        "timed-out display was not finalized before the next prompt: {output:?}"
    );
    assert!(
        editor
            .history()
            .entries()
            .iter()
            .all(|entry| entry.line() != "abandoned")
    );
}

#[test]
fn session_deadline_finalizes_wrapped_display_before_the_next_prompt() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 8;
    let abandoned = "x".repeat(20);
    let mut read = editor
        .start_read_line(Prompt::new("old> "), &mut ())
        .unwrap();
    assert_eq!(
        read.feed(bytes(abandoned.as_bytes()), &mut ()).unwrap(),
        Poll::Pending
    );
    read.set_deadline(Some(Instant::now() - Duration::from_secs(1)))
        .unwrap();
    assert_eq!(
        read.poll(&mut ()).unwrap(),
        Poll::Ready(ReadlineResult::TimedOut)
    );
    drop(read);

    let next = editor
        .start_read_line(Prompt::new("fresh> "), &mut ())
        .unwrap();
    drop(next);
    assert_clean_row_before_prompt(
        &editor.terminal().out,
        &format!("old> {abandoned}"),
        "fresh> ",
    );
}

#[test]
fn session_deadline_finalizes_completion_prompts_before_the_next_prompt() {
    for pager in [false, true] {
        let mut editor = completion_editor();
        let mut hooks = Completions;
        let mut read = editor
            .start_read_line(Prompt::new("old> "), &mut hooks)
            .unwrap();
        assert_eq!(
            read.feed(bytes(b"\x1b?"), &mut hooks).unwrap(),
            Poll::Pending
        );
        if pager {
            assert_eq!(read.feed(bytes(b"y"), &mut hooks).unwrap(), Poll::Pending);
        }
        let rendered = if pager {
            "--More--"
        } else {
            "Display all 2 possibilities? (y or n)"
        };
        read.set_deadline(Some(Instant::now() - Duration::from_secs(1)))
            .unwrap();
        assert_eq!(
            read.poll(&mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::TimedOut)
        );
        drop(read);
        assert!(editor.terminal().out.contains(rendered));

        let next = editor
            .start_read_line(Prompt::new("fresh> "), &mut hooks)
            .unwrap();
        drop(next);
        assert_clean_row_before_prompt(&editor.terminal().out, rendered, "fresh> ");
    }
}

#[test]
fn session_deadline_and_partial_key_timeout_report_the_nearest_wait() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set keyseq-timeout 3600000\n\"\\eX\": accept-line")
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"\x1b"), &mut ()).unwrap(), Poll::Pending);
    let key_timeout = read.next_timeout().unwrap();
    assert!(key_timeout <= Duration::from_secs(3600));

    read.set_deadline(Some(Instant::now() + Duration::from_secs(600)))
        .unwrap();
    assert!(read.next_timeout().unwrap() < Duration::from_secs(3600));
    read.set_deadline(Some(Instant::now() + Duration::from_secs(7200)))
        .unwrap();
    assert!(read.next_timeout().unwrap() <= key_timeout);
    assert_eq!(
        read.feed(bytes(b"X"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
}

#[test]
fn host_prompt_update_preserves_partial_key_and_its_deadline() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set keyseq-timeout 60000\n\"\\eX\": accept-line")
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(read.feed(bytes(b"\x1b"), &mut ()).unwrap(), Poll::Pending);
    let before = read.next_timeout().unwrap();
    read.set_prompt(Prompt::new("async> ")).unwrap();
    assert!(read.next_timeout().is_some_and(|after| after <= before));
    assert_eq!(
        read.feed(bytes(b"X"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
    drop(read);
    assert!(editor.terminal().out.contains("async> "));
}

#[test]
fn failed_host_prompt_redraw_ends_the_session_and_restores_terminal_modes() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 4;
    editor.terminal_mut().fail_on_write = Some("\r\n");
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert!(matches!(
        read.set_prompt(Prompt::new("abcd")),
        Err(ReadlineError::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe
    ));
    assert!(read.snapshot().is_none());
    assert!(read.poll(&mut ()).is_err());
    drop(read);
    assert_eq!(editor.terminal().restores, 1);
}

#[test]
fn host_edit_sets_raw_line_point_and_mark_and_cancels_a_partial_key() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set keyseq-timeout 60000\n\"\\eX\": accept-line")
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"\x1b"), &mut ()).unwrap(), Poll::Pending);
    assert!(read.next_timeout().is_some());
    // An empty edit is a no-op and does not discard the pending sequence.
    read.apply_edit(Edit::default()).unwrap();
    assert!(read.next_timeout().is_some());

    read.apply_edit(Edit {
        line: Some(b"\xffab".to_vec()),
        point: Some(1),
        mark: Some(Some(2)),
    })
    .unwrap();
    assert!(matches!(
        read.snapshot(),
        Some(ReadLineSnapshot {
            line: b"\xffab",
            point: 1,
            mark: Some(2),
            editing_mode: EditingMode::Emacs,
            keymap: &KeyMapName::EmacsStandard,
            executing_key_sequence: b"",
            pending_key_sequence: b"",
            ..
        })
    ));
    assert_eq!(read.next_timeout(), None);
    assert_eq!(
        read.feed(bytes(b"X\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"\xffXab".to_vec()))
    );
    assert!(read.apply_edit(Edit::default()).is_err());
}

#[test]
fn host_edit_is_one_undo_group_between_typed_edits() {
    let mut editor = editor(24);
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"before"), &mut ()).unwrap(), Poll::Pending);
    read.apply_edit(Edit {
        line: Some(b"host".to_vec()),
        ..Edit::default()
    })
    .unwrap();
    assert_eq!(read.feed(bytes(b"!\x1f"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"host");
    assert_eq!(read.feed(bytes(b"\x1f"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"before");
    assert_eq!(read.feed(bytes(b"\x1f"), &mut ()).unwrap(), Poll::Pending);
    assert!(read.snapshot().unwrap().line.is_empty());
}

#[test]
fn host_edit_group_commits_one_raw_diff_between_separate_edits() {
    let mut editor = editor(24);
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"abc!"), &mut ()).unwrap(), Poll::Pending);
    assert!(read.snapshot().unwrap().undo_list.is_empty());
    read.apply_edit_group([]).unwrap();
    read.apply_edit_group([Edit::default(), Edit::default()])
        .unwrap();
    assert!(read.snapshot().unwrap().undo_list.is_empty());

    read.apply_edit_group([
        Edit::default(),
        Edit {
            line: Some(b"aXc!".to_vec()),
            mark: Some(Some(1)),
            ..Edit::default()
        },
        Edit {
            line: Some(b"aX\xff!".to_vec()),
            point: Some(2),
            ..Edit::default()
        },
    ])
    .unwrap();
    let snapshot = read.snapshot().unwrap();
    assert_eq!(
        (snapshot.line, snapshot.point, snapshot.mark),
        (&b"aX\xff!"[..], 2, Some(1))
    );
    let [typed, group]: &[UndoRecord] = snapshot.undo_list else {
        panic!("expected one entry for typing and one for the group");
    };
    assert_eq!(typed.removed_bytes(), b"abc!");
    assert_eq!(typed.restored_point(), Some(0));
    assert_eq!(group.start(), 1);
    assert_eq!(group.restored_bytes(), b"bc");
    assert_eq!(group.removed_bytes(), b"X\xff");
    assert_eq!(group.restored_point(), None);

    read.apply_edit_group([Edit {
        point: Some(0),
        mark: Some(None),
        ..Edit::default()
    }])
    .unwrap();
    let snapshot = read.snapshot().unwrap();
    assert_eq!(
        (snapshot.point, snapshot.mark, snapshot.undo_list.len()),
        (0, None, 2)
    );

    read.apply_edit(Edit {
        line: Some(b"after".to_vec()),
        ..Edit::default()
    })
    .unwrap();
    assert_eq!(read.snapshot().unwrap().undo_list.len(), 3);
    for (expected, remaining) in [(&b"aX\xff!"[..], 2), (b"abc!", 1), (b"", 0)] {
        assert_eq!(read.feed(bytes(b"\x1f"), &mut ()).unwrap(), Poll::Pending);
        let snapshot = read.snapshot().unwrap();
        assert_eq!(snapshot.line, expected);
        assert_eq!(snapshot.undo_list.len(), remaining);
    }
    assert_eq!(read.snapshot().unwrap().point, 0);
}

#[test]
fn vi_redo_rejects_a_recursive_binding_and_resumes_typed_input() {
    let mut editor = editor_with_mode(24, EditingMode::Vi);
    let mut read = editor.start_read_line(Prompt::new(""), &mut ()).unwrap();
    assert_eq!(
        read.feed(bytes(b"abc\x1b0x"), &mut ()).unwrap(),
        Poll::Pending
    );
    read.with_configuration(|config| {
        config.bind_api().apply_line(r#""x": vi-redo"#).unwrap();
    })
    .unwrap();
    assert_eq!(
        read.feed(bytes(b".iZ\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"Zbc".to_vec()))
    );
}

#[test]
fn host_edit_group_keeps_its_undo_boundary_on_history_recall_in_vi() {
    let mut editor = editor_with_mode(24, EditingMode::Vi);
    editor.history_mut().push("old");
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"\x1bk"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"old");
    read.apply_edit_group([b"odd".as_slice(), b"ox"].map(|line| Edit {
        line: Some(line.to_vec()),
        ..Edit::default()
    }))
    .unwrap();
    assert_eq!(read.feed(bytes(b"j"), &mut ()).unwrap(), Poll::Pending);
    assert!(read.snapshot().unwrap().undo_list.is_empty());
    assert_eq!(read.feed(bytes(b"k"), &mut ()).unwrap(), Poll::Pending);
    let snapshot = read.snapshot().unwrap();
    assert_eq!(snapshot.line, b"ox");
    assert_eq!(snapshot.undo_list.len(), 1);
    assert_eq!(read.feed(bytes(b"u"), &mut ()).unwrap(), Poll::Pending);
    let snapshot = read.snapshot().unwrap();
    assert_eq!((snapshot.line, snapshot.point), (&b"old"[..], 2));
    assert!(snapshot.undo_list.is_empty());
}

#[test]
fn host_edit_clears_vi_replace_backspace_history_but_preserves_replace_mode() {
    let mut editor = editor_with_mode(24, EditingMode::Vi);
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(
        read.feed(bytes(b"abc\x1b0RX"), &mut ()).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"Xbc");
    read.apply_edit(Edit {
        line: Some(b"123".to_vec()),
        point: Some(1),
        ..Edit::default()
    })
    .unwrap();

    assert_eq!(read.feed(bytes(b"\x08"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"123");
    assert_eq!(read.feed(bytes(b"Y"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"1Y3");
    assert_eq!(read.feed(bytes(b"\x08"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"123");
    assert_eq!(
        read.feed(TerminalEvent::Eof, &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"123".to_vec()))
    );
}

#[test]
fn failed_host_edit_redraw_ends_the_session_and_restores_terminal_modes() {
    let mut editor = editor(24);
    // The edited prompt plus line wraps at column four and writes CRLF.
    editor.terminal_mut().columns = 4;
    editor.terminal_mut().fail_on_write = Some("\r\n");
    editor
        .load_inputrc_str("set enable-bracketed-paste on")
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert!(matches!(
        read.apply_edit(Edit { line: Some(b"ab".to_vec()), ..Edit::default() }),
        Err(ReadlineError::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe
    ));
    assert!(read.snapshot().is_none());
    assert!(read.poll(&mut ()).is_err());
    drop(read);
    assert_eq!(editor.terminal().restores, 1);
    assert!(editor.terminal().out.ends_with("\x1b[?2004l"));
}

#[test]
fn host_edit_rebases_an_in_progress_bracketed_paste() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set enable-bracketed-paste on")
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        read.feed(bytes(b"old\x1b[200~one\x1b[20"), &mut ())
            .unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"old");
    read.apply_edit(Edit {
        line: Some(b"ab".to_vec()),
        point: Some(1),
        ..Edit::default()
    })
    .unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"ab");
    assert_eq!(read.feed(bytes(b"1~"), &mut ()).unwrap(), Poll::Pending);
    assert!(matches!(
        read.snapshot(),
        Some(ReadLineSnapshot {
            line: b"aoneb",
            point: 4,
            mark: Some(1),
            editing_mode: EditingMode::Emacs,
            keymap: &KeyMapName::EmacsStandard,
            executing_key_sequence: b"[200~",
            pending_key_sequence: b"",
            ..
        })
    ));
}

#[test]
fn application_message_does_not_hide_search_feedback() {
    for horizontal in [false, true] {
        let config = Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        };
        let mut terminal = MemoryTerminal::with_events(Vec::new());
        terminal.reject_reads = true;
        let mut history = History::new();
        history.push("previous");
        let mut editor = Editor::new(config, terminal, history);
        if horizontal {
            editor
                .load_inputrc_str("set horizontal-scroll-mode on")
                .unwrap();
        }
        let output = editor.terminal_mut().capture_output();
        let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
        read.set_message("working").unwrap();
        assert_eq!(read.feed(bytes(b"\x12"), &mut ()).unwrap(), Poll::Pending);
        assert_eq!(read.feed(bytes(b"prev"), &mut ()).unwrap(), Poll::Pending);
        let visible = output.lock().unwrap().clone();
        assert!(
            visible.contains("(reverse-i-search)`prev': previous"),
            "horizontal={horizontal}, output={visible:?}"
        );
        assert_eq!(read.feed(bytes(b"z"), &mut ()).unwrap(), Poll::Pending);
        let visible = output.lock().unwrap().clone();
        assert!(
            visible.contains("failed reverse-i-search"),
            "horizontal={horizontal}, output={visible:?}"
        );
        assert_eq!(read.feed(bytes(b"\x07"), &mut ()).unwrap(), Poll::Pending);
        assert_eq!(read.snapshot().unwrap().line, b"");
        assert!(output.lock().unwrap().ends_with("working"));
        read.clear_message().unwrap();
        assert!(output.lock().unwrap().ends_with("> "));
    }
}

#[test]
fn hook_display_controls_draw_in_order_through_the_callback() {
    struct Draw;
    impl Hooks for Draw {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.insert_text(b"a");
            editor.force_display_update();
            editor.set_prompt(Prompt::new("Q"));
        }
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.clear_visible_line();
            editor.crlf();
            editor.set_message("M");
            editor.force_display_update();
            editor.insert_text(b"b");
            editor.clear_message();
            editor.force_display_update();
            editor.set_prompt(Prompt::new("R"));
        }
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }
        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            editor.on_new_line();
            editor.force_display_update();
            editor.undo();
        }
    }
    let mut editor = editor(24);
    editor.set_redisplay_callback(|ctx, mut io| {
        io.write(ctx.prompt)?;
        io.write(std::str::from_utf8(ctx.line).unwrap())?;
        Ok(readline::RedisplayFrame::single_line())
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("P"), &mut Draw).unwrap();
    assert_eq!(*output.lock().unwrap(), "PaQa\r\nMaQab");
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(read.poll(&mut Draw).unwrap(), Poll::Pending);
    assert_eq!(*output.lock().unwrap(), "PaQa\r\nMaQabRabR");
    assert_eq!(read.snapshot().unwrap().line, b"");
    drop(read);
    // One explicit clear plus replacement of Pa, Ma and Rab. The idle
    // on_new_line starts a fresh frame instead of clearing Qab.
    assert_eq!(editor.terminal().cleared_lines, 4);
}

#[test]
fn hook_display_controls_leave_completion_in_front() {
    struct Tick(usize);
    impl Hooks for Tick {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::ZERO)
        }
        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            self.0 += 1;
            editor.clear_visible_line();
            editor.crlf();
            editor.force_display_update();
        }
    }
    let mut editor = completion_editor();
    editor.terminal_mut().trace_screen_ops = true;
    let output = editor.terminal_mut().capture_output();
    let mut hooks = Tick(0);
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    for key in [&b"\x1b?"[..], b"y"] {
        assert_eq!(
            read.feed(bytes(key), &mut Completions).unwrap(),
            Poll::Pending
        );
        output.lock().unwrap().clear();
        assert_eq!(read.next_timeout(), Some(Duration::ZERO));
        assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
        assert!(output.lock().unwrap().is_empty());
    }
    assert_eq!(hooks.0, 2);
    assert_eq!(
        read.feed(bytes(b"qx\r"), &mut Completions).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"x".to_vec()))
    );
}

#[test]
fn hook_messages_redraw_only_on_visible_changes_and_preserve_the_draft() {
    struct Status(Option<&'static str>);
    impl Hooks for Status {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"ab".to_vec()),
                point: Some(1),
                mark: Some(Some(0)),
            });
            editor.set_message("starting> ");
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.set_prompt(Prompt::new("new> "));
            editor.clear_message();
        }

        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            match self.0 {
                Some(text) => editor.set_message(text),
                None => editor.clear_message(),
            }
        }
    }

    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = Status(None);
    let mut read = editor
        .start_read_line(Prompt::new("old> "), &mut hooks)
        .unwrap();
    let initial = std::mem::take(&mut *output.lock().unwrap());
    assert_eq!(initial.matches("starting> ab").count(), 1);
    assert!(!initial.contains("old> "));
    assert!(initial.contains("new> ab"));
    let undo = read.snapshot().unwrap().undo_list.to_vec();
    let mut tick = |message| {
        hooks.0 = message;
        output.lock().unwrap().clear();
        std::thread::sleep(read.next_timeout().unwrap());
        assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
        std::mem::take(&mut *output.lock().unwrap())
    };
    assert!(tick(None).is_empty());
    assert!(tick(Some("busy> ")).contains("busy> ab"));
    assert!(tick(Some("busy> ")).is_empty());
    assert!(tick(None).contains("new> ab"));
    let draft = read.snapshot().unwrap();
    assert_eq!((draft.point, draft.mark), (1, Some(0)));
    assert_eq!(draft.undo_list, undo);
    assert_eq!(
        read.feed(bytes(b"X\x12"), &mut hooks).unwrap(),
        Poll::Pending
    );
    hooks.0 = Some("ready> ");
    output.lock().unwrap().clear();
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert!(output.lock().unwrap().is_empty());
    assert_eq!(
        read.feed(bytes(b"\x07"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert!(output.lock().unwrap().contains("ready> aXb"));
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"aXb".to_vec()))
    );
}

#[test]
fn startup_and_idle_hooks_restore_the_prompt_without_rewinding_the_draft() {
    struct Swap(Option<SavedPrompt>);
    impl Hooks for Swap {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.set_prompt(Prompt::new("new> "));
            self.0 = Some(editor.save_prompt());
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.restore_prompt(self.0.take().unwrap());
            editor.set_message("discarded");
            editor.clear_message();
            self.0 = Some(editor.save_prompt());
        }

        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            let original = editor.save_prompt();
            editor.set_prompt(Prompt::new("ignored> "));
            editor.restore_prompt(self.0.take().unwrap());
            assert_eq!(editor.save_prompt(), original);
        }
    }

    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = Swap(None);
    let mut read = editor
        .start_read_line(Prompt::new("old> "), &mut hooks)
        .unwrap();
    assert!(output.lock().unwrap().contains("new> "));
    assert!(!output.lock().unwrap().contains("old> "));
    read.apply_edit(Edit {
        line: Some(b"ab".to_vec()),
        point: Some(1),
        mark: Some(Some(0)),
    })
    .unwrap();
    assert!(output.lock().unwrap().contains("old> ab"));
    let undo = read.snapshot().unwrap().undo_list.to_vec();
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert!(output.lock().unwrap().contains("new> ab"));
    let draft = read.snapshot().unwrap();
    assert_eq!(draft.line, b"ab");
    assert_eq!((draft.point, draft.mark), (1, Some(0)));
    assert_eq!(draft.undo_list, undo);
    assert_eq!(
        read.feed(bytes(b"X\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"aXb".to_vec()))
    );
}
