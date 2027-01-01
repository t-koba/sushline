use super::*;

#[test]
fn host_can_update_prompt_without_changing_raw_edit_state_or_consuming_input() {
    let mut editor = editor(24);
    editor.load_inputrc_str("\"\\C-o\": set-mark").unwrap();
    let mut hooks = RawPrefill;
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();

    assert_eq!(
        read.feed(bytes(b"\x02\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let undo_list = read.snapshot().unwrap().undo_list.to_vec();
    let expected = ReadLineSnapshot {
        line: b"\xffa",
        point: 1,
        mark: Some(1),
        undo_list: &undo_list,
        editing_mode: EditingMode::Emacs,
        keymap: &KeyMapName::EmacsStandard,
        executing_key_sequence: b"\x0f",
        pending_key_sequence: b"",
        runtime_flags: ReadLineRuntimeFlags::default(),
    };
    assert_eq!(read.snapshot(), Some(expected));

    read.set_prompt(Prompt::new("async> ")).unwrap();
    assert_eq!(read.snapshot(), Some(expected));
    assert_eq!(
        read.feed(bytes(b"X\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"\xffXa".to_vec()))
    );
    assert!(read.set_prompt(Prompt::new("not shown> ")).is_err());
    drop(read);

    assert!(editor.terminal().out.contains("async> "));
    assert!(!editor.terminal().out.contains("not shown> "));
}

#[test]
fn host_prompt_update_redraws_a_complete_replacement_ansi_sequence() {
    let mut editor = editor(24);
    let red = Prompt::new("\x01\x1b[31m\x02> \x01\x1b[0m\x02");
    let green = Prompt::new("\x01\x1b[32m\x02> \x01\x1b[0m\x02");
    let mut read = editor.start_read_line(red, &mut ()).unwrap();

    assert_eq!(read.feed(bytes(b"x"), &mut ()).unwrap(), Poll::Pending);
    read.set_prompt(green).unwrap();

    let snapshot = read.snapshot().unwrap();
    assert_eq!(snapshot.line, b"x");
    assert_eq!(snapshot.point, 1);
    drop(read);
    assert!(editor.terminal().out.contains("\x1b[32m> \x1b[0m"));
}

#[test]
fn already_prompted_session_skips_initial_write_and_redraws_prompt() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 8;
    // The trailing reset is invisible and lands on the old last row. Widening
    // must still place the cursor after the visible prompt, not those bytes.
    let prompt = Prompt::new("\x01\x1b[31m\x02host> prompt\x01\x1b[00m\x02");
    let prompt_visible = prompt.visible().to_owned();
    editor.terminal_mut().out.push_str(&prompt_visible);
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line_with(
            prompt.clone(),
            ReadOptions::default().already_prompted(),
            &mut (),
        )
        .unwrap();

    assert_eq!(output.lock().unwrap().as_str(), prompt_visible.as_str());
    assert_eq!(read.snapshot().unwrap().line, b"");

    read.set_prompt(prompt).unwrap();
    assert_eq!(output.lock().unwrap().matches("host> prompt").count(), 2);
    assert_eq!(
        read.feed(
            TerminalEvent::Resize(readline::TerminalSize {
                columns: 32,
                rows: 24,
            }),
            &mut (),
        )
        .unwrap(),
        Poll::Pending
    );
    let output = output.lock().unwrap();
    assert_eq!(output.matches("host> prompt").count(), 3);
    assert!(output.ends_with(&prompt_visible));
    drop(output);
    drop(read);
    assert!(editor.terminal().moved_up.iter().any(|rows| *rows > 0));
    assert_eq!(editor.terminal().moved_columns.last().copied(), Some(12));
}

#[test]
fn already_prompted_read_uses_screen_size_override_for_wrapping() {
    let mut editor = editor(24);
    editor.set_screen_size(readline::TerminalSize {
        columns: 4,
        rows: 24,
    });
    editor.terminal_mut().trace_cursor_ops = true;
    editor.terminal_mut().out.push_str("> ");
    let mut read = editor
        .start_read_line_with(
            Prompt::new("> "),
            ReadOptions::default().already_prompted(),
            &mut (),
        )
        .unwrap();

    assert_eq!(read.feed(bytes(b"abc"), &mut ()).unwrap(), Poll::Pending);
    read.set_prompt(Prompt::new("> ")).unwrap();
    drop(read);

    assert!(
        editor.terminal().moved_up.iter().any(|rows| *rows > 0),
        "override width must make the prompt and input wrap: {:?}",
        editor.terminal().moved_up
    );
}

#[test]
fn already_prompted_prompt_geometry_keeps_the_cursor_row() {
    let cases: [(&str, u16, &str, Option<u16>); 3] = [
        (
            "multiline prompt with zero-width text",
            8,
            "abc\n\u{0301}",
            None,
        ),
        ("tab prompt", 16, "12345678\t> ", Some(2)),
        ("exact width crlf", 8, "12345678\r\n> ", None),
    ];
    for (name, columns, prompt, last_column) in cases {
        let mut editor = editor(24);
        editor.terminal_mut().columns = columns;
        let prompt = Prompt::new(prompt);
        editor.terminal_mut().out.push_str(prompt.visible());
        let mut read = editor
            .start_read_line_with(prompt, ReadOptions::default().already_prompted(), &mut ())
            .unwrap();

        assert_eq!(read.feed(bytes(b"x"), &mut ()).unwrap(), Poll::Pending);
        drop(read);
        assert_eq!(editor.terminal().moved_up, [1], "{name}");
        if let Some(column) = last_column {
            assert_eq!(
                editor.terminal().moved_columns.last(),
                Some(&column),
                "{name}"
            );
        }
    }
}

#[test]
fn ordinary_tab_prompt_positions_wrapped_input_with_terminal_geometry() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 8;
    let prompt = Prompt::new("\t");
    assert_eq!(prompt.width(), 1);
    let mut read = editor.start_read_line(prompt, &mut ()).unwrap();

    assert_eq!(read.feed(bytes(b"x"), &mut ()).unwrap(), Poll::Pending);
    drop(read);
    assert_eq!(editor.terminal().moved_columns.last(), Some(&0));
}

#[test]
fn set_prompt_tab_uses_terminal_geometry_for_cursor_position() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 8;
    let mut read = editor.start_read_line(Prompt::new(">"), &mut ()).unwrap();

    read.set_prompt(Prompt::new("\t")).unwrap();
    drop(read);
    assert_eq!(editor.terminal().moved_columns.last(), Some(&7));
}

#[test]
fn literal_carriage_return_prompt_positions_input_at_physical_cursor() {
    for horizontal in [false, true] {
        let mut editor = editor(24);
        editor.terminal_mut().columns = 24;
        if horizontal {
            editor
                .load_inputrc_str("set horizontal-scroll-mode on")
                .unwrap();
        }
        let prompt = Prompt::new("abcd\r> ");
        assert_eq!(prompt.width(), 6);
        let mut read = editor.start_read_line(prompt, &mut ()).unwrap();

        assert_eq!(read.feed(bytes(b"x"), &mut ()).unwrap(), Poll::Pending);
        drop(read);

        assert!(editor.terminal().out.contains("abcd\r> x"));
        assert_eq!(editor.terminal().moved_columns.last().copied(), Some(3));
    }
}

#[test]
fn prompt_tab_counts_as_a_visible_column_when_positioning_the_line() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 24;
    let prompt = Prompt::new("123456789012345\t1234567> ");
    assert_eq!(prompt.width(), 25);

    let mut read = editor.start_read_line(prompt, &mut ()).unwrap();
    assert_eq!(
        read.feed(bytes(b"x\x01\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"x".to_vec()))
    );
    drop(read);

    // The prompt's TAB advances one cell to the in-range stop at column 16;
    // the following text fills the row and its trailing space wraps.
    assert_eq!(editor.terminal().moved_columns.last().copied(), Some(1));
}

#[test]
fn already_prompted_start_applies_pre_prompt_edits_before_pre_input() {
    struct StartupHooks(Vec<&'static str>);

    impl Hooks for StartupHooks {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            self.0.push("pre_prompt");
            editor.apply_edit(Edit {
                line: Some(b"ready".to_vec()),
                point: Some(5),
                mark: None,
            });
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            self.0.push("pre_input");
            editor.apply_edit(Edit::default());
        }
    }

    let mut editor = editor(24);
    let prompt = Prompt::new("host> ");
    editor.terminal_mut().out.push_str(prompt.visible());
    let output = editor.terminal_mut().capture_output();
    let mut hooks = StartupHooks(Vec::new());
    let read = editor
        .start_read_line_with(
            prompt,
            ReadOptions::default().already_prompted(),
            &mut hooks,
        )
        .unwrap();

    assert_eq!(hooks.0, ["pre_prompt", "pre_input"]);
    assert!(read.snapshot().unwrap().undo_list.is_empty());
    assert_eq!(read.snapshot().unwrap().line, b"ready");
    assert_eq!(read.snapshot().unwrap().point, 5);
    assert!(output.lock().unwrap().contains("host> ready"));
}

#[test]
fn already_prompted_read_preserves_the_blocking_read_path() {
    let terminal = MemoryTerminal::with_events(vec![bytes(b"x"), bytes(b"\r")]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor.terminal_mut().out.push_str("host> ");

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("host> "),
                ReadOptions::default().already_prompted(),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(b"x".to_vec())
    );
    assert_eq!(editor.terminal().out.matches("host> ").count(), 2);
}

#[test]
fn line_highlighter_styles_raw_byte_ranges_without_changing_input() {
    let mut editor = editor_with_utf8_byte_io(24);
    let observed = Arc::new(Mutex::new(Vec::new()));
    let callback_observed = Arc::clone(&observed);
    editor.set_line_highlighter(move |line, _point| {
        callback_observed.lock().unwrap().push(line.to_vec());
        if line == b"a\xffb" {
            vec![HighlightSpan::new(1, 2, "\x1b[31m")]
        } else {
            Vec::new()
        }
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("raw> "), &mut ())
        .unwrap();

    assert_eq!(read.feed(bytes(b"a\xffb"), &mut ()).unwrap(), Poll::Pending);
    let snapshot = read.snapshot().unwrap();
    assert_eq!(snapshot.line, b"a\xffb");
    assert_eq!(snapshot.point, 3);
    assert!(
        observed
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == b"a\xffb")
    );
    assert!(output.lock().unwrap().contains("\x1b[31m�\x1b[0m"));
}

#[test]
fn line_highlighter_receives_the_current_raw_byte_point() {
    let mut editor = editor(24);
    editor.set_line_highlighter(|line, point| {
        if line.get(point) == Some(&b'&') {
            vec![HighlightSpan::new(point, point + 1, "\x1b[36m")]
        } else {
            Vec::new()
        }
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(read.feed(bytes(b"a&b"), &mut ()).unwrap(), Poll::Pending);
    read.apply_edit(Edit {
        point: Some(1),
        ..Edit::default()
    })
    .unwrap();
    assert_eq!(read.snapshot().unwrap().point, 1);
    assert!(output.lock().unwrap().contains("\x1b[36m&\x1b[0m"));
}

#[test]
fn line_highlighter_keeps_cursor_and_mark_geometry_through_prompt_redraw() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set enable-active-region on")
        .unwrap();
    editor.set_line_highlighter(|line, _point| {
        if line == b"abc" {
            vec![HighlightSpan::new(0, 3, "\x1b[32m")]
        } else {
            Vec::new()
        }
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("P> "), &mut ()).unwrap();

    assert_eq!(read.feed(bytes(b"abc"), &mut ()).unwrap(), Poll::Pending);
    read.apply_edit(Edit {
        point: Some(3),
        mark: Some(Some(1)),
        ..Edit::default()
    })
    .unwrap();
    read.set_prompt(Prompt::new("long> ")).unwrap();
    let snapshot = read.snapshot().unwrap();
    assert_eq!(snapshot.line, b"abc");
    assert_eq!(snapshot.point, 3);
    assert_eq!(snapshot.mark, Some(1));
    assert!(output.lock().unwrap().matches("\x1b[32m").count() >= 2);

    drop(read);
    assert_eq!(editor.terminal().moved_columns.last(), Some(&9));
}

#[test]
fn line_highlighter_styles_visible_bytes_after_horizontal_scroll() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set horizontal-scroll-mode on")
        .unwrap();
    editor.set_line_highlighter(|line, _point| {
        if line.len() >= 2 {
            vec![HighlightSpan::new(line.len() - 2, line.len(), "\x1b[36m")]
        } else {
            Vec::new()
        }
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("P> "), &mut ()).unwrap();
    let line = b"0123456789".repeat(10);

    assert_eq!(
        read.feed(TerminalEvent::Bytes(line.clone()), &mut ())
            .unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, line);
    assert!(output.lock().unwrap().contains("\x1b[36m89\x1b[0m"));
}

#[test]
fn no_line_highlighter_keeps_empty_callback_output_identical() {
    fn output(with_empty_callback: bool) -> String {
        let mut editor = editor(24);
        if with_empty_callback {
            editor.set_line_highlighter(|_, _| Vec::new());
        }
        let output = editor.terminal_mut().capture_output();
        let mut read = editor
            .start_read_line(Prompt::new("plain> "), &mut ())
            .unwrap();
        assert_eq!(read.feed(bytes(b"abc"), &mut ()).unwrap(), Poll::Pending);
        drop(read);
        output.lock().unwrap().clone()
    }

    assert_eq!(output(false), output(true));
}

#[test]
fn disabled_or_ignored_line_hint_keeps_default_output() {
    fn output(setup: impl FnOnce(&mut Editor<MemoryTerminal>)) -> String {
        let mut editor = editor(24);
        editor.terminal_mut().trace_cursor_ops = true;
        setup(&mut editor);
        let mut read = editor
            .start_read_line(Prompt::new("plain> "), &mut ())
            .unwrap();
        assert_eq!(
            read.feed(bytes(b"abc\r"), &mut ()).unwrap(),
            Poll::Ready(ReadlineResult::Line(b"abc".to_vec()))
        );
        drop(read);
        editor.terminal().out.clone()
    }

    let plain = output(|_| {});
    assert_eq!(
        plain,
        output(|editor| editor.set_line_hinter(|_, _, _| None))
    );
    assert_eq!(
        plain,
        output(|editor| editor.set_line_hinter(|_, _, _| Some(LineHint::new([], "\x1b[2m"))))
    );
    assert_eq!(
        plain,
        output(|editor| editor.set_line_hinter(|_, _, _| Some(LineHint::new(b"hint", "\x1b[2J"))))
    );
    assert_eq!(
        plain,
        output(|editor| {
            editor.set_line_hinter(|_, _, _| panic!("cleared hinter must not run"));
            editor.clear_line_hinter();
        })
    );
}

#[derive(Default)]
struct AcceptLineHint(Option<Edit>);

impl Hooks for AcceptLineHint {
    fn named_command_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
        vec![b"take-hint".to_vec()]
    }

    fn on_command(&mut self, _: CommandContext<'_>, command: &mut CommandEditor) {
        if let Some(edit) = self.0.take() {
            command.apply_edit(edit);
        }
        command.accept_line_hint();
    }
}

#[test]
fn line_hint_renders_raw_suffix_and_accepts_as_one_undoable_append() {
    let mut editor = editor_with_utf8_byte_io(24);
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "take-hint")
        .unwrap();
    // The first hint would complete a UTF-8 scalar if it were joined to the
    // actual buffer before decoding. The two byte sequences render separately.
    let calls = std::cell::Cell::new(0);
    editor.set_line_hinter(move |line, point, _history| {
        if line != b"a\xc3" || point != 1 {
            return None;
        }
        calls.set(calls.get() + 1);
        let suffix = if calls.get() == 1 {
            b"\xa9\xff!"
        } else {
            b"new"
        };
        Some(LineHint::new(suffix, "\x1b[2m"))
    });
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Editor<MemoryTerminal>>();
    let output = editor.terminal_mut().capture_output();
    let mut hooks = AcceptLineHint::default();
    let mut read = editor
        .start_read_line(Prompt::new("P> "), &mut hooks)
        .unwrap();
    read.apply_edit(Edit {
        line: Some(b"a\xc3".to_vec()),
        point: Some(1),
        mark: Some(Some(0)),
    })
    .unwrap();

    let snapshot = read.snapshot().unwrap();
    assert_eq!(
        (snapshot.line, snapshot.point, snapshot.mark),
        (b"a\xc3".as_slice(), 1, Some(0))
    );
    assert!(output.lock().unwrap().contains("a�\x1b[2m��!\x1b[0m"));
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let snapshot = read.snapshot().unwrap();
    assert_eq!(
        (snapshot.line, snapshot.point, snapshot.mark),
        (b"a\xc3\xa9\xff!".as_slice(), 5, Some(0))
    );

    assert_eq!(
        read.feed(bytes(b"\x1f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let snapshot = read.snapshot().unwrap();
    assert_eq!(
        (snapshot.line, snapshot.point, snapshot.mark),
        (b"a\xc3".as_slice(), 1, Some(0))
    );
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"a\xc3".to_vec()))
    );
    drop(read);
    assert!(editor.history().entries().is_empty());
}

#[test]
fn accepted_line_does_not_leave_a_display_only_hint_on_screen() {
    let mut editor = editor(24);
    editor.set_line_hinter(|line, point, _history| {
        (line == b"run" && point == line.len()).then(|| LineHint::new(b" suggestion", "\x1b[2m"))
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("P> "), &mut ()).unwrap();
    assert_eq!(
        read.feed(bytes(b"run\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"run".to_vec()))
    );
    drop(read);
    let output = output.lock().unwrap();
    let last_render = output.rfind("P> run").unwrap();
    assert!(
        !output[last_render..].contains("\x1b[2m suggestion"),
        "{}",
        output[last_render..].escape_debug()
    );
}

#[test]
fn eof_does_not_leave_a_display_only_line_hint_on_screen() {
    let mut editor = editor(24);
    editor.set_line_hinter(|line, point, _history| {
        (line.is_empty() && point == 0).then(|| LineHint::new(b" suggestion", "\x1b[2m"))
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("P> "), &mut ()).unwrap();
    assert_eq!(
        read.feed(TerminalEvent::Eof, &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Eof)
    );
    drop(read);
    let output = output.lock().unwrap();
    let last_render = output.rfind("P> ").unwrap();
    assert!(output[..last_render].contains("\x1b[2m suggestion"));
    assert!(
        !output[last_render..].contains("\x1b[2m suggestion"),
        "{}",
        output[last_render..].escape_debug()
    );
}

#[test]
fn line_hint_callback_can_read_the_editor_owned_history() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut history = History::new();
    history.push("echo historical suggestion");
    let mut editor = Editor::new(config, terminal, history);
    editor.set_line_hinter(|line, point, history| {
        if line.is_empty() || point != line.len() {
            return None;
        }
        history.entries().iter().rev().find_map(|entry| {
            entry
                .line_bytes
                .strip_prefix(line)
                .filter(|suffix| !suffix.is_empty())
                .map(|suffix| LineHint::new(suffix.to_vec(), "\x1b[2m"))
        })
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("P> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"echo"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"echo");
    assert!(
        output
            .lock()
            .unwrap()
            .contains("echo\x1b[2m historical suggestion\x1b[0m")
    );
}

#[test]
fn line_hint_rejects_source_changes_from_earlier_queued_operations() {
    let mut editor = editor(24);
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "take-hint")
        .unwrap();
    editor.set_line_hinter(|_, _, _| Some(LineHint::new(b"!", "\x1b[2m")));
    for (edit, line, point) in [
        (
            Edit {
                line: Some(b"xyz".to_vec()),
                point: Some(3),
                ..Edit::default()
            },
            b"xyz",
            3,
        ),
        (
            Edit {
                point: Some(1),
                ..Edit::default()
            },
            b"abc",
            1,
        ),
    ] {
        let mut hooks = AcceptLineHint(Some(edit));
        let mut read = editor
            .start_read_line(Prompt::new("P> "), &mut hooks)
            .unwrap();
        assert_eq!(
            read.feed(bytes(b"abc\x0f"), &mut hooks).unwrap(),
            Poll::Pending
        );
        let snapshot = read.snapshot().unwrap();
        assert_eq!((snapshot.line, snapshot.point), (line.as_slice(), point));
    }
}

#[test]
fn line_hint_is_discarded_after_source_changes_even_if_the_line_is_restored() {
    struct RestoreSource;

    impl Hooks for RestoreSource {
        fn named_command_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
            vec![b"restore-source".to_vec()]
        }

        fn on_command(&mut self, _: CommandContext<'_>, command: &mut CommandEditor) {
            command.apply_edit(Edit {
                line: Some(b"xyz".to_vec()),
                point: Some(3),
                ..Edit::default()
            });
            command.accept_line_hint();
            command.apply_edit(Edit {
                line: Some(b"abc".to_vec()),
                point: Some(3),
                ..Edit::default()
            });
            command.accept_line_hint();
        }
    }

    let mut editor = editor(24);
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "restore-source")
        .unwrap();
    editor.set_line_hinter(|_, _, _| Some(LineHint::new(b"!", "\x1b[2m")));
    let mut read = editor
        .start_read_line(Prompt::new("P> "), &mut RestoreSource)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"abc\x0f"), &mut RestoreSource).unwrap(),
        Poll::Pending
    );
    let snapshot = read.snapshot().unwrap();
    assert_eq!((snapshot.line, snapshot.point), (b"abc".as_slice(), 3));
}

#[test]
fn line_hint_uses_horizontal_viewport_and_wrapped_cursor_geometry() {
    for horizontal in [false, true] {
        let mut editor = editor(24);
        editor.terminal_mut().columns = 12;
        if horizontal {
            editor
                .load_inputrc_str("set horizontal-scroll-mode on")
                .unwrap();
        }
        editor.set_line_hinter(|line, _, _history| {
            (line == b"0123456789AB").then(|| LineHint::new(b"hint that wraps", "\x1b[2m"))
        });
        let mut read = editor.start_read_line(Prompt::new("P>"), &mut ()).unwrap();
        assert_eq!(
            read.feed(bytes(b"0123456789AB"), &mut ()).unwrap(),
            Poll::Pending
        );
        let snapshot = read.snapshot().unwrap();
        assert_eq!(
            (snapshot.line, snapshot.point),
            (b"0123456789AB".as_slice(), 12)
        );
        drop(read);
        let terminal = editor.terminal();
        if horizontal {
            assert!(
                terminal.out.contains("<789AB\x1b[2mhint\x1b[0m>"),
                "{}",
                terminal.out.escape_debug()
            );
            assert_eq!(terminal.moved_columns.last(), Some(&6));
        } else {
            assert!(
                terminal
                    .out
                    .contains("P>0123456789AB\x1b[2mhint that wraps\x1b[0m")
            );
            assert_eq!(terminal.moved_up, [1]);
            assert_eq!(terminal.moved_columns.last(), Some(&2));
        }
    }
}

#[test]
fn hidden_line_does_not_render_or_offer_its_previous_line_hint() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str(
            r#""\C-o": execute-named-command
"\C-]": non-incremental-reverse-search-history"#,
        )
        .unwrap();
    let calls = Arc::new(Mutex::new(0));
    let observed = Arc::clone(&calls);
    editor.set_line_hinter(move |line, _, _history| {
        *observed.lock().unwrap() += 1;
        (line == b"abc").then(|| LineHint::new(b"hint!", "\x1b[2m"))
    });
    let output = editor.terminal_mut().capture_output();
    let mut hooks = AcceptLineHint(Some(Edit {
        mark: Some(Some(1)),
        ..Edit::default()
    }));
    let mut read = editor
        .start_read_line(Prompt::new("P> "), &mut hooks)
        .unwrap();
    assert_eq!(read.feed(bytes(b"abc"), &mut hooks).unwrap(), Poll::Pending);
    assert!(output.lock().unwrap().contains("abc\x1b[2mhint!\x1b[0m"));
    for open in [b"\x1dsearch".as_slice(), b"\x0ftake-hint".as_slice()] {
        let before = *calls.lock().unwrap();
        let output_start = output.lock().unwrap().len();
        assert_eq!(read.feed(bytes(open), &mut hooks).unwrap(), Poll::Pending);
        assert_eq!(*calls.lock().unwrap(), before);
        let frame = output.lock().unwrap();
        assert!(!frame[output_start..].contains("\x1b[2mhint!"));
        drop(frame);
        // Abort the search; submit the named command before the edit line
        // has been made visible and offered a fresh hint.
        let close = if open.starts_with(b"\x1d") {
            b"\x07"
        } else {
            b"\r"
        };
        assert_eq!(read.feed(bytes(close), &mut hooks).unwrap(), Poll::Pending);
        assert_eq!(read.snapshot().unwrap().line, b"abc");
    }
    assert_eq!(read.snapshot().unwrap().mark, Some(1));
}
