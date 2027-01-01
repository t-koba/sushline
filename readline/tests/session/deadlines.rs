use super::*;

fn deadline_listing_editor(rows: u16) -> Editor<MemoryTerminal> {
    let mut terminal = MemoryTerminal::with_events(Vec::new());
    terminal.rows = rows;
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    pin_terminal_defaults(&mut editor);
    editor
}

#[test]
fn read_deadline_hook_runs_synchronous_completion_display_hook() {
    let mut editor = deadline_listing_editor(24);
    let mut hooks = DeadlineListingHooks {
        names: &["alpha", "apricot"],
        display_text: Some("custom listing"),
        edit_draft: true,
        complete_calls: 0,
        display_calls: 0,
    };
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
    assert_eq!((hooks.complete_calls, hooks.display_calls), (1, 1));
    assert!(editor.terminal().out.contains("custom listing"));
    assert!(
        editor.terminal().out.contains("a!"),
        "{:?}",
        editor.terminal().out
    );
}

#[test]
fn read_deadline_hook_renders_completion_listing_that_fits_without_paging() {
    let mut editor = deadline_listing_editor(24);
    let mut hooks = DeadlineListingHooks {
        names: &["alpha", "apricot"],
        display_text: None,
        edit_draft: false,
        complete_calls: 0,
        display_calls: 0,
    };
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
    assert_eq!((hooks.complete_calls, hooks.display_calls), (1, 1));
    let output = &editor.terminal().out;
    assert!(
        output.contains("alpha") && output.contains("apricot"),
        "{output:?}"
    );
    assert!(
        !output.contains("Display all") && !output.contains("--More--"),
        "{output:?}"
    );
}

#[test]
fn read_deadline_hook_does_not_enter_completion_pager() {
    let mut editor = deadline_listing_editor(2);
    editor.load_inputrc_str("set page-completions on").unwrap();
    let mut hooks = DeadlineListingHooks {
        names: &["alpha", "apricot", "avocado", "almond"],
        display_text: None,
        edit_draft: false,
        complete_calls: 0,
        display_calls: 0,
    };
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
    assert_eq!((hooks.complete_calls, hooks.display_calls), (1, 1));
    let output = &editor.terminal().out;
    assert!(
        !output.contains("--More--") && !output.contains("Display all"),
        "{output:?}"
    );
}

#[test]
fn read_deadline_hook_suppressed_paging_leaves_no_blank_row() {
    // Narrow the listing so four candidates need four rows while the
    // two-row terminal pages after one: at the read deadline the pager is
    // suppressed, so no listing row may move the cursor below the line.
    let mut editor = deadline_listing_editor(2);
    editor.load_inputrc_str("set page-completions on").unwrap();
    editor
        .load_inputrc_str("set completion-display-width 10")
        .unwrap();
    let mut hooks = DeadlineListingHooks {
        names: &["alpha", "apricot", "avocado", "almond"],
        display_text: None,
        edit_draft: false,
        complete_calls: 0,
        display_calls: 0,
    };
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
    assert_eq!((hooks.complete_calls, hooks.display_calls), (1, 1));
    let output = &editor.terminal().out;
    assert!(
        !output.contains("alpha")
            && !output.contains("apricot")
            && !output.contains("--More--")
            && !output.contains("Display all"),
        "{output:?}"
    );
    assert_eq!(output, "timed> a\r\n");
}

#[test]
fn blocking_char_count_read_accepts_three_multibyte_chars_and_keeps_batch_tail() {
    let line = "あいう".as_bytes().to_vec();
    assert_eq!(line.len(), 9);
    let mut input = line.clone();
    input.extend_from_slice(b"z\r");
    let terminal = MemoryTerminal::with_events(vec![bytes(&input)]).with_utf8_byte_io();
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::Characters(NonZeroUsize::new(3).unwrap())),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(line)
    );
    assert_eq!(
        editor.read_line(Prompt::new("next> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"z".to_vec())
    );
}

#[test]
fn blocking_char_count_counts_invalid_bytes_as_single_characters() {
    let terminal =
        MemoryTerminal::with_events(vec![bytes(&[0xff, 0xfe, b'x', b'\r'])]).with_utf8_byte_io();
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::Characters(NonZeroUsize::new(2).unwrap())),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(vec![0xff, 0xfe])
    );
    assert_eq!(
        editor.read_line(Prompt::new("next> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"x".to_vec())
    );
}

#[test]
fn temporary_message_on_wrapped_prompt_matches_p6_message_rows_and_restores_input() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 20;
    editor.terminal_mut().trace_screen_ops = true;
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("prompt> "), &mut ())
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"abcdefghijklmnopqrstuvwxy"), &mut ())
            .unwrap(),
        Poll::Pending
    );

    let render = |output: &str| {
        let mut screen = screen::Screen::new(24, 20);
        screen.feed(output.as_bytes());
        screen
    };
    let initial = output.lock().unwrap().clone();
    let initial = render(&initial);
    let mut p6 = screen::Screen::new(24, 20);
    p6.feed(b"prompt> abcdefghijklmnopqrstuvwxy");
    assert_eq!(initial.rows_text(), p6.rows_text());
    assert_eq!(initial.cursor(), p6.cursor());

    read.set_message("P6_ECHO_AREA_MARKER").unwrap();
    let message = output.lock().unwrap().clone();
    let message = render(&message);
    p6.feed(b"\x1b[A\rP6_ECHO_AREA_MARKERabcdefghijklmnopqrstuvwxy");
    assert_eq!(message.rows_text(), p6.rows_text());
    assert_eq!(message.cursor(), p6.cursor());

    assert_eq!(read.feed(bytes(b"z"), &mut ()).unwrap(), Poll::Pending);
    let typed = output.lock().unwrap().clone();
    let typed = render(&typed);
    p6.feed(b"z");
    assert_eq!(typed.rows_text(), p6.rows_text());
    assert_eq!(typed.cursor(), p6.cursor());

    read.clear_message().unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"abcdefghijklmnopqrstuvwxyz");
    let cleared = output.lock().unwrap().clone();
    let cleared = render(&cleared);
    // The captured p6 clear+forced stage applied unmodified.
    p6.feed(b"\x1b[A\x1b[A\rprompt> abcdefghijklm\x1b[6Pnopqrstuvwxyz\r\n\r\x1b[K\x1b[A\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[Cprompt> abcdefghijklmnopqrstuvwxyz");
    assert_eq!(p6.rows_text()[0], "prompt> abcdefghijkl");
    assert_eq!(p6.rows_text()[1], "mnopqrstuvwxyzprompt");
    assert_eq!(p6.rows_text()[2], "> abcdefghijklmnopqr");
    assert_eq!(p6.rows_text()[3], "stuvwxyz");
    assert_eq!(p6.cursor(), (3, 8));
    assert!(!p6.shows("P6_ECHO_AREA_MARKER"));
    assert_eq!(cleared.rows_text()[0], "prompt> abcdefghijkl");
    assert_eq!(cleared.rows_text()[1], "mnopqrstuvwxyz");
    assert_eq!(cleared.cursor(), (1, 14));
    assert!(!cleared.shows("P6_ECHO_AREA_MARKER"));

    assert_eq!(
        read.feed(bytes(b"\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"abcdefghijklmnopqrstuvwxyz".to_vec()))
    );
}

#[test]
fn persistent_read_timeout_applies_to_next_blocking_read_until_cleared() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    assert_eq!(editor.read_timeout(), None);

    editor.set_read_timeout(Duration::ZERO);
    assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
    assert_eq!(
        editor.read_line(Prompt::new("timed> "), &mut ()).unwrap(),
        ReadlineResult::TimedOut
    );
    // The setting persists across the timed-out read.
    assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
    assert_eq!(
        editor.read_line(Prompt::new("timed> "), &mut ()).unwrap(),
        ReadlineResult::TimedOut
    );

    editor.clear_read_timeout();
    assert_eq!(editor.read_timeout(), None);
    editor.queue_input(b"ok\r");
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"ok".to_vec())
    );
}

#[test]
fn explicit_blocking_timeout_wins_over_persistent_setting() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor.set_read_timeout(Duration::from_secs(60));
    // Explicit zero expires immediately even though the persistent budget is long.
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    // The explicit read does not change the stored setting.
    assert_eq!(editor.read_timeout(), Some(Duration::from_secs(60)));

    // Explicit long budget wins over a stored immediate timeout.
    editor.set_read_timeout(Duration::ZERO);
    editor.queue_input(b"ok\r");
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("> "),
                ReadOptions::default().with_timeout(Duration::from_secs(60)),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(b"ok".to_vec())
    );
    assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
}

#[test]
fn persistent_timeout_set_from_bound_command_leaves_active_blocking_read_live() {
    struct SetTimeout;
    impl Hooks for SetTimeout {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "set-timeout");
            assert_eq!(editor.read_timeout(), None);
            editor.set_read_timeout(Duration::ZERO);
            assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
            // The active read keeps its sampled (unlimited) deadline.
            assert_eq!(editor.timeout_remaining(), None);
        }
    }

    let terminal = MemoryTerminal::with_events(vec![bytes(b"\x0fhi\r")]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "set-timeout")
        .unwrap();
    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut SetTimeout)
            .unwrap(),
        ReadlineResult::Line(b"hi".to_vec())
    );
    // The command's setting persists for the next read.
    assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::TimedOut
    );
}

#[test]
fn persistent_timeout_set_from_hook_leaves_active_read_live() {
    struct SetFromPreInput;
    impl Hooks for SetFromPreInput {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            assert_eq!(editor.read_timeout(), None);
            editor.set_read_timeout(Duration::ZERO);
            assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
            assert_eq!(editor.timeout_remaining(), None);
        }
    }

    let terminal = MemoryTerminal::with_events(vec![bytes(b"hi\r")]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut SetFromPreInput)
            .unwrap(),
        ReadlineResult::Line(b"hi".to_vec())
    );
    assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
}

#[test]
fn host_session_inherits_persistent_timeout_and_command_change_keeps_active_deadline() {
    struct SetTimeout;
    impl Hooks for SetTimeout {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "set-timeout");
            editor.set_read_timeout(Duration::from_secs(60));
        }
    }

    let mut editor = editor(24);
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "set-timeout")
        .unwrap();

    // No persistent budget: host reads start unlimited.
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut SetTimeout)
        .unwrap();
    assert_eq!(read.next_timeout(), None);
    assert_eq!(
        read.with_configuration(|config| config.read_timeout())
            .unwrap(),
        None
    );
    // The bound command stores a 60 s budget but the active read stays live.
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut SetTimeout).unwrap(),
        Poll::Pending
    );
    assert_eq!(
        read.with_configuration(|config| config.read_timeout())
            .unwrap(),
        Some(Duration::from_secs(60))
    );
    // The active read sampled no deadline, so it stays unlimited even though
    // a 60 s budget is now stored for later reads.
    assert_eq!(read.next_timeout(), None);
    // Accept the line.
    assert_eq!(
        read.feed(bytes(b"hi\r"), &mut SetTimeout).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"hi".to_vec()))
    );
    drop(read);
    // The next host read inherits the stored budget.
    let read = editor
        .start_read_line(Prompt::new("> "), &mut SetTimeout)
        .unwrap();
    let wait = read.next_timeout().unwrap();
    assert!(wait <= Duration::from_secs(60));
    assert!(wait > Duration::ZERO);
    drop(read);
}

#[test]
fn host_session_clear_keeps_active_deadline_but_frees_next_read() {
    struct ClearTimeout;
    impl Hooks for ClearTimeout {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "clear-timeout");
            editor.clear_read_timeout();
        }
    }

    let mut editor = editor(24);
    editor.set_read_timeout(Duration::from_secs(60));
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "clear-timeout")
        .unwrap();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut ClearTimeout)
        .unwrap();
    let before = read.next_timeout().unwrap();
    assert!(before <= Duration::from_secs(60));
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut ClearTimeout).unwrap(),
        Poll::Pending
    );
    // The stored budget is cleared but the active deadline keeps elapsing.
    assert_eq!(
        read.with_configuration(|config| config.read_timeout())
            .unwrap(),
        None
    );
    let after = read.next_timeout().unwrap();
    assert!(after <= before);
    drop(read);
    assert_eq!(editor.read_timeout(), None);
    // The next read starts unlimited.
    let mut next = editor
        .start_read_line(Prompt::new("> "), &mut ClearTimeout)
        .unwrap();
    assert_eq!(next.next_timeout(), None);
    assert_eq!(
        next.feed(bytes(b"ok\r"), &mut ClearTimeout).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"ok".to_vec()))
    );
    drop(next);
}

#[test]
fn host_with_configuration_timeout_change_keeps_active_deadline() {
    let mut editor = editor(24);
    assert_eq!(
        editor.set_paren_blink_timeout(Duration::from_millis(20)),
        Duration::from_millis(500)
    );
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.next_timeout(), None);
    read.with_configuration(|config| {
        assert_eq!(
            config.set_paren_blink_timeout(Duration::ZERO),
            Duration::from_millis(20)
        );
        config.set_read_timeout(Duration::from_secs(60));
    })
    .unwrap();
    assert_eq!(
        read.with_configuration(|config| config.read_timeout())
            .unwrap(),
        Some(Duration::from_secs(60))
    );
    // The active read sampled no deadline, so it stays pending without a timer.
    assert_eq!(read.next_timeout(), None);
    assert_eq!(
        read.feed(bytes(b"ok\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"ok".to_vec()))
    );
    drop(read);
    let read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    let wait = read.next_timeout().unwrap();
    assert!(wait <= Duration::from_secs(60));
    drop(read);
}

#[test]
fn nested_host_read_inherits_persistent_timeout_while_outer_keeps_deadline() {
    let mut editor = editor(24);
    editor.set_read_timeout(Duration::from_secs(60));
    let outer = editor
        .start_read_line(Prompt::new("outer> "), &mut ())
        .unwrap();
    let outer_wait = outer.next_timeout().unwrap();
    assert!(outer_wait <= Duration::from_secs(60));
    let mut suspended = outer.suspend().unwrap();
    let nested = suspended
        .start_nested_read_line(Prompt::new("inner> "), &mut ())
        .unwrap();
    let nested_wait = nested.next_timeout().unwrap();
    assert!(nested_wait <= Duration::from_secs(60));
    assert!(nested_wait > Duration::ZERO);
    drop(nested);
    let mut outer = suspended.resume().unwrap();
    let resumed_wait = outer.next_timeout().unwrap();
    assert!(resumed_wait <= Duration::from_secs(60));
    assert_eq!(
        outer.feed(bytes(b"ok\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"ok".to_vec()))
    );
    drop(outer);
}

struct DeadlineListingHooks {
    names: &'static [&'static str],
    display_text: Option<&'static str>,
    edit_draft: bool,
    complete_calls: usize,
    display_calls: usize,
}

impl Hooks for DeadlineListingHooks {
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
    }

    fn complete(
        &mut self,
        _: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        self.complete_calls += 1;
        Some(CompletionResponse {
            candidates: self
                .names
                .iter()
                .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
                .collect(),
            ..Default::default()
        })
    }

    fn display_completion_matches(
        &mut self,
        _: CompletionDisplayContext<'_>,
        editor: &mut HookEditor<'_>,
    ) -> Option<String> {
        self.display_calls += 1;
        if self.edit_draft {
            editor.insert_text(b"!");
        }
        self.display_text.map(str::to_owned)
    }
}
