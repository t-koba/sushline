use super::*;

#[test]
fn bind_x_hook_can_update_line_point_and_mark() {
    struct BoundCommandHook;

    impl Hooks for BoundCommandHook {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(context.command, "rewrite");
            assert_eq!(context.line, b"abc");
            assert_eq!(context.point, 3);
            assert_eq!(context.mark, None);
            editor.apply_edit(Edit {
                line: Some(b"aXYZc".to_vec()),
                point: Some(4),
                mark: Some(Some(1)),
            });
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\x17\r".to_vec()),
    ]);
    let mut hooks = BoundCommandHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.bind_api()
        .bind_application_command("\"\\C-o\"", "rewrite")
        .unwrap();
    line.load_inputrc_str(r#""\C-w": kill-region"#).unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"ac".to_vec()));
}

#[test]
fn bound_command_message_placement_cases() {
    struct Widget(bool);
    impl Hooks for Widget {
        fn on_command(&mut self, _context: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.message("first note");
            if self.0 {
                editor.list_completions();
            } else {
                editor.force_display_update();
            }
            editor.message("second note");
            editor.accept_line();
        }
    }
    for (name, listing) in [("noop-listing", true), ("forced-redisplay", false)] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f\r".to_vec())]);
        let config = Config {
            auto_add_history: true,
            ..isolated_config()
        };
        let mut line = Editor::new(config, terminal, History::new());
        line.load_inputrc_str("set disable-completion on").unwrap();
        line.bind_api()
            .bind_application_command(r#""\C-o""#, "widget")
            .unwrap();
        let mut widget = Widget(listing);
        let result = line.read_line(Prompt::new("> "), &mut widget).unwrap();
        assert_eq!(result, ReadlineResult::Line(Vec::new()), "{name}");
        let output = &line.terminal().out;
        assert!(output.contains("first note\r\n"), "{output:?} {name}");
        if listing {
            assert!(
                output.contains("second note\r\n")
                    && !output.contains("\x07\r\nsecond note")
                    && !output.contains("first note\r\n\r\n"),
                "a no-op listing between messages must not insert a blank line: {output:?}"
            );
        } else {
            assert!(
                output.contains("second note\r\n") && !output.contains("> second note"),
                "after a forced redisplay the second message must move below the line again, not append to the prompt: {output:?}"
            );
        }
    }
}

#[test]
fn bound_command_inserts_displays_and_accepts() {
    struct Widget;

    impl Hooks for Widget {
        fn on_command(&mut self, _context: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.insert_text(b"b");
            editor.message("Completed the line");
            editor.accept_line();
            editor.insert_text(b"ignored");
            editor.message("Ignored message");
        }
    }

    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"ac\x02\x0fZ\r".to_vec())]);
    let config = Config {
        auto_add_history: true,
        ..isolated_config()
    };
    let mut line = Editor::new(config, terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "widget")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut Widget).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"abc".to_vec()));
    assert_eq!(line.history().len(), 1);
    assert_eq!(line.history().entries()[0].line_bytes, b"abc");
    let output = &line.terminal().out;
    assert!(
        output.ends_with("> ac\r\nCompleted the line\r\n> abc\r\n"),
        "{output:?}"
    );
    assert!(!output.contains("Ignored message"));
}

#[test]
fn application_commands_can_invoke_named_commands_in_order_with_current_context() {
    #[derive(Debug, PartialEq, Eq)]
    struct SeenCommand {
        command: String,
        line: Vec<u8>,
        point: usize,
        mark: Option<usize>,
        argument: Option<i32>,
        key: Vec<u8>,
        editing_mode: EditingMode,
        keymap: KeyMapName,
    }

    #[derive(Default)]
    struct CommandChain {
        seen: Vec<SeenCommand>,
    }

    impl Hooks for CommandChain {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            self.seen.push(SeenCommand {
                command: context.command.to_owned(),
                line: context.line.to_vec(),
                point: context.point,
                mark: context.mark,
                argument: context.argument,
                key: context.key.to_vec(),
                editing_mode: context.editing_mode,
                keymap: context.keymap,
            });
            match context.command {
                "outer" => {
                    editor.apply_edit(Edit {
                        line: None,
                        point: Some(0),
                        mark: Some(Some(0)),
                    });
                    editor.insert_text(b"A");
                    editor.invoke_application_command("middle");
                    editor.insert_text(b"D");
                }
                "middle" => {
                    editor.insert_text(b"B");
                    editor.invoke_application_command("inner");
                }
                "inner" => {
                    editor.insert_text(b"C");
                }
                _ => unreachable!("unexpected application command"),
            }
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x1b2\x0f\r".to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "outer")
        .unwrap();
    let mut hooks = CommandChain::default();

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"ABCD".to_vec())
    );
    assert_eq!(
        hooks.seen,
        vec![
            SeenCommand {
                command: "outer".to_owned(),
                line: Vec::new(),
                point: 0,
                mark: None,
                argument: Some(2),
                key: vec![0x0f],
                editing_mode: EditingMode::Emacs,
                keymap: KeyMapName::EmacsStandard,
            },
            SeenCommand {
                command: "middle".to_owned(),
                line: b"A".to_vec(),
                point: 1,
                mark: Some(0),
                argument: None,
                key: Vec::new(),
                editing_mode: EditingMode::Emacs,
                keymap: KeyMapName::EmacsStandard,
            },
            SeenCommand {
                command: "inner".to_owned(),
                line: b"AB".to_vec(),
                point: 2,
                mark: Some(0),
                argument: None,
                key: Vec::new(),
                editing_mode: EditingMode::Emacs,
                keymap: KeyMapName::EmacsStandard,
            },
        ]
    );
}

#[test]
fn application_command_context_reports_vi_editing_mode() {
    struct ModeCapture(Option<EditingMode>);

    impl Hooks for ModeCapture {
        fn on_command(&mut self, context: CommandContext<'_>, _editor: &mut CommandEditor) {
            self.0 = Some(context.editing_mode);
        }
    }

    let config = isolated_config();
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f\r".to_vec())]);
    let mut line = Editor::new(config, terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    line.bind_api_for_keymap(&KeyMapName::ViInsert)
        .unwrap()
        .bind_application_command(r#""\C-o""#, "observe-mode")
        .unwrap();
    let mut hooks = ModeCapture(None);

    assert_eq!(
        line.read_line(Prompt::new("vi> "), &mut hooks).unwrap(),
        ReadlineResult::Line(Vec::new())
    );
    assert_eq!(hooks.0, Some(EditingMode::Vi));
}

#[test]
fn application_command_reentry_handles_deep_terminating_self_chain() {
    const COMMAND_COUNT: usize = 20_000;

    struct Chain {
        calls: usize,
    }

    impl Hooks for Chain {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(context.command, "chain");
            self.calls += 1;
            if self.calls < COMMAND_COUNT {
                editor.invoke_application_command("chain");
            }
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f\r".to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "chain")
        .unwrap();
    let mut hooks = Chain { calls: 0 };

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(Vec::new())
    );
    assert_eq!(hooks.calls, COMMAND_COUNT);
}

#[test]
fn nested_application_command_acceptance_stops_the_whole_operation_chain() {
    struct CommandChain;

    impl Hooks for CommandChain {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            match context.command {
                "outer" => {
                    editor.insert_text(b"A");
                    editor.invoke_application_command("inner");
                    editor.insert_text(b"ignored outer text");
                }
                "inner" => {
                    editor.insert_text(b"B");
                    editor.accept_line();
                    editor.insert_text(b"ignored inner text");
                }
                _ => unreachable!("unexpected application command"),
            }
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f".to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "outer")
        .unwrap();

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut CommandChain)
            .unwrap(),
        ReadlineResult::Line(b"AB".to_vec())
    );
}

#[test]
fn undo_restores_point_and_bytes_before_bound_command_insertion() {
    struct Insert;

    impl Hooks for Insert {
        fn on_command(&mut self, _context: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.insert_text(b"a");
        }
    }

    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"aaa\x01\x0f\x1fX\r".to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "insert")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut Insert).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"Xaaa".to_vec()));
}

#[test]
fn shell_word_commands_use_hook_token_spans() {
    struct ColonTokenHook;

    impl Hooks for ColonTokenHook {
        fn shell_word_spans(
            &mut self,
            line: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<(usize, usize)>> {
            Some(test_word_spans(line))
        }
    }

    let inputrc = r#"
"\C-o": shell-transpose-words
"\C-p": shell-backward-kill-word
"\C-t": shell-forward-word
"#;
    type Case = (&'static [u8], Option<usize>, &'static [u8], &'static str);
    let cases: &[Case] = &[
        (b"aa:bb", Some(0), b"\x14X\r", "aaX:bb"),
        (b"aa:bb", None, b"\x10\r", "aa:"),
        (b"aa:bb", None, b"\x0f\r", "bb:aa"),
        (b"aa:bb:cc", None, b"\x1b2\x10X\x19\r", "aa:Xbb:cc"),
        (b"aa:bb:cc:dd", None, b"\x1b2\x0fX\r", "aa:dd:cc:bbX"),
        (b"aa:bb:cc:dd", Some(2), b"\x1b2\x0fX\r", "cc:bb:aaX:dd"),
        (b"aa:bb:cc:dd", Some(2), b"\x1b-1\x0fX\r", "aaX:bb:cc:dd"),
        (b"aa:bb:cc:dd", None, b"\x1b-1\x0fX\r", "aa:bb:cc:ddX"),
        (b"aa:bb:cc:dd", None, b"\x1b0\x0fX\r", "aa:bb:cc:ddX"),
    ];
    for (initial, position, command_keys, expected) in cases {
        let mut keys = initial.to_vec();
        if let Some(forward_chars) = position {
            keys.push(0x01);
            keys.extend(std::iter::repeat_n(0x06, *forward_chars));
        }
        keys.extend_from_slice(command_keys);
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line
            .read_line(Prompt::new("> "), &mut ColonTokenHook)
            .unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.as_bytes().to_vec()));
    }
}

#[test]
fn negative_numeric_argument_reverses_motion_direction() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"ab".to_vec()),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(vec![0x1b, b'-']),
        TerminalEvent::Bytes(vec![0x06]),
        TerminalEvent::Bytes(b"X\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("Xab".as_bytes().to_vec()));
}

#[test]
fn unix_word_rubout_honors_positive_numeric_count() {
    let inputrc = r#""\C-o": unix-word-rubout"#;
    let prefix = b"one two three four\x01\x06\x06\x06\x06\x06\x06\x06";
    type Case = (&'static str, &'static [u8], &'static [u8], &'static str);
    let cases: &[Case] = &[
        ("positive_two", b"\x1b2", b"\x0fX\r", "X three four"),
        ("explicit_zero", b"\x1b0", b"\x0fX\r", "one X three four"),
        ("negative_one", b"\x1b-1", b"\x0fX\r", "one X three four"),
        (
            "positive_two_yank_at_eol",
            b"\x1b2",
            b"\x0f\x05\x19X\r",
            " three fourone twoX",
        ),
    ];
    for (name, argument, suffix, expected) in cases {
        let mut keys = prefix.to_vec();
        keys.extend_from_slice(argument);
        keys.extend_from_slice(suffix);
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{name}"
        );
    }
}

#[test]
fn unix_filename_rubout_honors_positive_numeric_count() {
    let inputrc = r#""\C-o": unix-filename-rubout"#;
    let prefix = b"one/two three four\x01\x06\x06\x06\x06\x06\x06\x06";
    let cases: &[(&str, &[u8], &str)] = &[
        ("plain", b"", "one/ three fourtwoX"),
        ("positive_two", b"\x1b2", " three fourone/twoX"),
        ("explicit_zero", b"\x1b0", "one/ three fourtwoX"),
        ("negative_one", b"\x1b-1", "one/ three fourtwoX"),
    ];
    for (name, argument, expected) in cases {
        let mut keys = prefix.to_vec();
        keys.extend_from_slice(argument);
        keys.extend_from_slice(b"\x0f\x05\x19X\r");
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{name}"
        );
        assert_eq!(line.terminal().out.matches('\u{7}').count(), 0, "{name}");
    }
}

#[test]
fn editing_word_breaks_hook_controls_word_commands() {
    struct WordBreakHook;

    impl Hooks for WordBreakHook {
        fn editing_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b" \t\n".to_vec())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"one two-three".to_vec()),
        TerminalEvent::Bytes(vec![0x17]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = WordBreakHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("one ".as_bytes().to_vec()));
}

#[test]
fn editing_word_breaks_hook_preserves_special_break_bytes() {
    struct BreakHook(Vec<u8>);
    impl Hooks for BreakHook {
        fn editing_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(self.0.clone())
        }
    }
    for (name, input, breaks, expected) in [
        (
            "non-utf8",
            vec![b'a', 0xff, b'b'],
            vec![0xff],
            vec![b'a', 0xff],
        ),
        (
            "multibyte",
            vec![b'a', 0xc3, 0xa9, b'b'],
            "é".as_bytes().to_vec(),
            vec![b'a', 0xc3, 0xa9],
        ),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(input),
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut hooks = BreakHook(breaks);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(r#""\C-o": backward-kill-word"#)
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected), "{name}");
    }
}

#[test]
fn editing_word_breaks_edit_cancels_word_motion() {
    struct EditingBreaksHook;
    impl Hooks for EditingBreaksHook {
        fn editing_word_breaks(&mut self, editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            editor.insert_text(b"!");
            Some(b" ".to_vec())
        }
    }
    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"one two\x1bbX\r".to_vec())]);
    let mut hooks = EditingBreaksHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"one two!X".to_vec()));
}

#[test]
fn spell_correct_edit_cancels_replacement() {
    struct EditingSpellHook;
    impl Hooks for EditingSpellHook {
        fn spell_correct(
            &mut self,
            _context: SpellCorrectionContext<'_>,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            editor.insert_text(b"!");
            Some(b"the".to_vec())
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"teh".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingSpellHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": spell-correct-word")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"teh!".to_vec()));
}

#[test]
fn tty_status_edit_cancels_status_display() {
    struct EditingTtyHook;
    impl Hooks for EditingTtyHook {
        fn tty_status(&mut self, editor: &mut HookEditor<'_>) -> Option<String> {
            editor.insert_text(b"!");
            Some("speed 9600 baud".to_string())
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingTtyHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": tty-status").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"abc!".to_vec()));
    assert!(!line.terminal().out.contains("speed 9600 baud"));
}

#[test]
fn shell_word_spans_edit_cancels_shell_word_motion() {
    struct EditingSpansHook;
    impl Hooks for EditingSpansHook {
        fn shell_word_spans(
            &mut self,
            _line: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<(usize, usize)>> {
            editor.insert_text(b"!");
            Some(vec![(0, 3), (4, 7)])
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"one two".to_vec()),
        TerminalEvent::Bytes(vec![0x01, 0x0f]),
        TerminalEvent::Bytes(b"X\r".to_vec()),
    ]);
    let mut hooks = EditingSpansHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": shell-forward-word")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"!Xone two".to_vec()));
}

fn test_word_spans(line: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = None;
    for (index, byte) in line.iter().enumerate() {
        if matches!(*byte, b' ' | b':') {
            if let Some(start) = start.take() {
                spans.push((start, index));
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(start) = start {
        spans.push((start, line.len()));
    }
    spans
}

#[test]
fn counted_shell_hook_sees_current_draft_per_step() {
    struct RecordingSpansHook {
        calls: Vec<(Vec<u8>, Vec<u8>, usize)>,
    }
    impl Hooks for RecordingSpansHook {
        fn shell_word_spans(
            &mut self,
            line: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<(usize, usize)>> {
            let snapshot = editor.snapshot();
            self.calls
                .push((line.to_vec(), snapshot.line.to_vec(), snapshot.point));
            Some(test_word_spans(line))
        }
    }
    for (name, keys, inputrc, expected_line, expected_calls) in [
        (
            "kill",
            &b"one two three\x1b2\x0f\r"[..],
            r#""\C-o": shell-backward-kill-word"#,
            &b"one "[..],
            &[
                (&b"one two three"[..], &b"one two three"[..], 13usize),
                (&b"one two "[..], &b"one two "[..], 8usize),
            ][..],
        ),
        (
            "motion",
            &b"one two three\x01\x1b2\x0fX\r"[..],
            r#""\C-o": shell-forward-word"#,
            &b"one twoX three"[..],
            &[
                (&b"one two three"[..], &b"one two three"[..], 0usize),
                (&b"one two three"[..], &b"one two three"[..], 3usize),
            ][..],
        ),
        (
            "stop at boundary",
            &b"one\x1b9\x0f\r"[..],
            r#""\C-o": shell-forward-word"#,
            &b"one"[..],
            &[(&b"one"[..], &b"one"[..], 3usize)][..],
        ),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        let mut hooks = RecordingSpansHook { calls: Vec::new() };
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected_line.to_vec()),
            "{name}"
        );
        let expected: Vec<(Vec<u8>, Vec<u8>, usize)> = expected_calls
            .iter()
            .map(|(a, b, c)| (a.to_vec(), b.to_vec(), *c))
            .collect();
        assert_eq!(hooks.calls, expected, "{name}");
    }
}

#[test]
fn expand_line_edit_cancels_returned_edit() {
    struct EditingExpandLineHook;
    impl Hooks for EditingExpandLineHook {
        fn expand_line(
            &mut self,
            _context: LineExpansionContext<'_>,
            editor: &mut HookEditor<'_>,
        ) -> Option<Edit> {
            editor.insert_text(b"!");
            Some(Edit {
                line: Some(b"replaced".to_vec()),
                point: None,
                mark: None,
            })
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingExpandLineHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": shell-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"abc!".to_vec()));
}

#[test]
fn version_edit_cancels_version_display() {
    struct EditingVersionHook;
    impl Hooks for EditingVersionHook {
        fn version(&mut self, editor: &mut HookEditor<'_>) -> Option<String> {
            editor.insert_text(b"!");
            Some("version-nine".to_string())
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingVersionHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": display-shell-version")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"abc!".to_vec()));
    assert!(!line.terminal().out.contains("version-nine"));
}

#[test]
fn expand_aliases_edit_cancels_expansion() {
    struct EditingAliasesHook;
    impl Hooks for EditingAliasesHook {
        fn expand_aliases(&mut self, _line: &[u8], editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            editor.insert_text(b"!");
            Some(b"expanded".to_vec())
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingAliasesHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": alias-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"abc!".to_vec()));
}

#[test]
fn hook_backed_commands_use_application_supplied_behavior() {
    for (name, reads, inputrc, expected) in [
        (
            "edit-execute",
            &[&b"echo"[..], &[0x0f][..], &b"\r"[..]][..],
            "\"\\C-o\": edit-and-execute-command",
            &b"echo edited"[..],
        ),
        (
            "expand-line",
            &[&b"~/src"[..], &[0x0f][..], &b"\r"[..]][..],
            "\"\\C-o\": shell-expand-line",
            &b"expanded ~/src"[..],
        ),
        (
            "spell-correct",
            &[&b"teh"[..], &[0x0f][..], &b"\r"[..]][..],
            "\"\\C-o\": spell-correct-word",
            &b"the"[..],
        ),
        (
            "vi-edit-execute",
            &[&b"echo"[..], &[0x1b, 0x0f][..]][..],
            "set editing-mode vi\nset keymap vi-command\n\"\\C-o\": vi-edit-and-execute-command",
            &b"echo edited"[..],
        ),
    ] {
        let events = reads
            .iter()
            .map(|read| TerminalEvent::Bytes(read.to_vec()))
            .collect();
        let terminal = MemoryTerminal::with_events(events);
        let mut hooks = EditingHook;
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()), "{name}");
    }
    for (name, inputrc, output) in [
        (
            "version",
            "\"\\C-o\": display-shell-version",
            "GNU bash, version test",
        ),
        ("tty-status", "\"\\C-o\": tty-status", "speed 9600 baud"),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut hooks = EditingHook;
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let _ = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert!(line.terminal().out.contains(output), "{name}");
    }
}

#[test]
fn vi_default_v_invokes_edit_and_execute_hook() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x1b, b'v']),
    ]);
    let mut hooks = EditingHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("abc edited".as_bytes().to_vec())
    );
}

#[test]
fn contextual_shell_expand_hook_can_set_line_and_point() {
    struct ContextShellExpandHook {
        seen: bool,
    }

    impl Hooks for ContextShellExpandHook {
        fn expand_line(
            &mut self,
            context: LineExpansionContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Edit> {
            assert_eq!(context.line, b"abc");
            assert_eq!(context.point, 1);
            self.seen = true;
            Some(Edit {
                line: Some(b"abcd".to_vec()),
                point: Some(2),
                mark: None,
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x02, 0x02, 0x0f]),
        TerminalEvent::Bytes(b"X\r".to_vec()),
    ]);
    let mut hooks = ContextShellExpandHook { seen: false };
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": shell-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"abXcd".to_vec()));
    assert!(hooks.seen);
}

#[test]
fn contextual_spell_correct_hook_receives_line_and_word_range() {
    struct ContextSpellHook {
        seen: bool,
    }

    impl Hooks for ContextSpellHook {
        fn spell_correct(
            &mut self,
            context: SpellCorrectionContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(context.line, b"say teh");
            assert_eq!(context.point, 7);
            assert_eq!(context.word_start, 4);
            assert_eq!(context.word_end, 7);
            assert_eq!(context.word, b"teh");
            self.seen = true;
            Some(b"the".to_vec())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"say teh".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = ContextSpellHook { seen: false };
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": spell-correct-word")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"say the".to_vec()));
    assert!(hooks.seen);
}

#[test]
fn editing_command_dispatch_cases() {
    for (name, reads, inputrc, expected, expect_bell) in [
        (
            "edit-and-execute",
            &[&b"original"[..], &[0x0f][..], &b"\r"[..]][..],
            "\"\\C-o\": edit-and-execute-command",
            &b"original"[..],
            Some(true),
        ),
        (
            "execute-named",
            &[
                &b"abc"[..],
                &[0x0f][..],
                &b"beginning-of-line"[..],
                &b"\r"[..],
                &b"X"[..],
                &b"\r"[..],
            ][..],
            "\"\\C-o\": execute-named-command",
            &b"Xabc"[..],
            None,
        ),
        (
            "prefix-meta",
            &[&b"ab"[..], &[0x18][..], &b"a"[..], &b"X"[..], &b"\r"[..]][..],
            "set convert-meta on\n\"\\C-x\": prefix-meta\n\"\\M-a\": beginning-of-line",
            &b"Xab"[..],
            None,
        ),
        (
            "set-mark",
            &[
                &b"abcdef"[..],
                &[0x01][..],
                &b"\x1b3"[..],
                &[0x18][..],
                &[0x17][..],
                &b"\r"[..],
            ][..],
            "\"\\C-x\": set-mark\n\"\\C-w\": kill-region",
            &b"def"[..],
            None,
        ),
        (
            "insert-comment",
            &[&b"#abc"[..], &b"\x1b1"[..], &[0x0f][..]][..],
            "\"\\C-o\": insert-comment",
            &b"abc"[..],
            None,
        ),
    ] {
        let events = reads
            .iter()
            .map(|read| TerminalEvent::Bytes(read.to_vec()))
            .collect();
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()), "{name}");
        if let Some(expect) = expect_bell {
            assert_eq!(line.terminal().out.contains('\x07'), expect, "{name}");
        }
    }
}
