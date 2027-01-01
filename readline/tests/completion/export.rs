use super::*;

#[test]
fn export_completions_redraws_wrapped_prompt_without_erasing_records() {
    let prompt = "wrapped> ";
    let mut terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"al\x0f\r".to_vec())]);
    terminal.columns = 8;
    terminal.trace_cursor_ops = true;
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut line = Editor::new(config, terminal, History::new());
    line.load_inputrc_str(r#""\C-o": export-completions"#)
        .unwrap();
    let mut hooks = OptionCompletion {
        options: CompletionOptions::default(),
        candidates: vec![CompletionCandidate::plain(b"alpha".to_vec())],
    };
    let result = line.read_line(Prompt::new(prompt), &mut hooks).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"al".to_vec()));
    let output = &line.terminal().out;
    let (_, redraw) = output.split_once("\r\n1\nal\n0:2\nalpha\n").unwrap();
    // Cursor tracing puts any clear-to-screen-end into the output before the prompt.
    assert!(redraw.starts_with(prompt), "after export: {redraw:?}");
}

#[test]
fn export_completions_reports_utf8_byte_range_without_changing_accepted_line() {
    struct Hook;
    impl Hooks for Hook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.word.as_slice(), b"al");
            Some(CompletionResponse {
                common_prefix: None,
                candidates: [b"algae".as_slice(), b"alpha", b"alpine"]
                    .into_iter()
                    .map(|replacement| CompletionCandidate::plain(replacement.to_vec()))
                    .collect(),
                ..Default::default()
            })
        }

        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            // Export computes its common prefix before sorting and deduplication.
            candidates.retain(|candidate| candidate.replacement_bytes() != b"algae");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        ["probe é al".as_bytes(), b"\x0f\r"].concat(),
    )]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": export-completions")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut Hook).unwrap();

    assert_eq!(
        result,
        ReadlineResult::Line("probe é al".as_bytes().to_vec())
    );
    assert!(
        line.terminal()
            .out
            .contains("\r\n3\nal\n9:11\nalp\nalpha\nalpine\n")
    );
}

#[test]
fn export_completions_falls_back_to_typed_text_when_candidates_share_no_prefix() {
    struct Hook;
    impl Hooks for Hook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: [b"prezebra".as_slice(), b"prezoom", b"zap"]
                    .into_iter()
                    .map(|name| CompletionCandidate::plain(name.to_vec()))
                    .collect(),
                ..Default::default()
            })
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"z".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": export-completions")
        .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut Hook).unwrap(),
        ReadlineResult::Line(b"z".to_vec())
    );
    assert!(
        line.terminal()
            .out
            .contains("\r\n4\nz\n0:1\nz\nprezebra\nprezoom\nzap\n")
    );
}

#[test]
fn export_completions_sorts_before_deduplicating_replacements() {
    struct Hook;
    impl Hooks for Hook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.word.as_slice(), b"al");
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![
                    CompletionCandidate::new(b"alpha".to_vec(), Some("zulu display".to_string())),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                    CompletionCandidate::new(
                        b"alpha".to_vec(),
                        Some("aardvark duplicate display".to_string()),
                    ),
                ],
                ..Default::default()
            })
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"al".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = Hook;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": export-completions")
        .unwrap();
    let _ = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    // Sort by display key first, then keep the first alpha replacement encountered.
    assert!(
        line.terminal()
            .out
            .contains("\r\n3\nal\n0:2\nalp\nalpha\nalpine\n")
    );
}

#[test]
fn export_completions_reports_byte_offsets() {
    struct Hook;
    impl Hooks for Hook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.point, "é a".len());
            assert_eq!(request.context.word_start, "é ".len());
            assert_eq!(request.context.word_end, "é a".len());
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"alpha".to_vec())],
                ..Default::default()
            })
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes("é a".as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = Hook;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": export-completions")
        .unwrap();
    let _ = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(line.terminal().out.contains("\r\n1\na\n3:4\nalpha\n"));
}

#[test]
fn bell_style_controls_completion_failure_signal() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete\nset disable-completion on\nset bell-style visible")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(Vec::new()));
    assert!(line.terminal().out.contains("\x1b[?5h\x1b[?5l"));
}

#[test]
fn completion_query_response_suffix_survives_batching() {
    fn run(events: Vec<TerminalEvent>) -> (ReadlineResult, ReadlineResult, String) {
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("set completion-query-items 1")
            .unwrap();
        let mut hooks = StaticCompletion::default();
        let first = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        let second = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        let out = line.terminal().out.clone();
        (first, second, out)
    }

    for answer in [b"y".as_slice(), b"n".as_slice()] {
        let split = run(vec![
            TerminalEvent::Bytes(b"\t".to_vec()),
            TerminalEvent::Bytes(b"\t".to_vec()),
            TerminalEvent::Bytes(answer.to_vec()),
            TerminalEvent::Bytes(b"Z".to_vec()),
            TerminalEvent::Bytes(b"\r".to_vec()),
            TerminalEvent::Bytes(b"W".to_vec()),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut batched_answer = answer.to_vec();
        batched_answer.extend_from_slice(b"Z\rW");
        let batched = run(vec![
            TerminalEvent::Bytes(b"\t".to_vec()),
            TerminalEvent::Bytes(b"\t".to_vec()),
            TerminalEvent::Bytes(batched_answer),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        assert_eq!(split.0, batched.0, "answer={answer:?}");
        assert_eq!(split.1, batched.1, "answer={answer:?}");
        assert_eq!(
            split.0,
            ReadlineResult::Line(b"Z".to_vec()),
            "answer={answer:?}"
        );
        assert_eq!(
            split.1,
            ReadlineResult::Line(b"W".to_vec()),
            "answer={answer:?}"
        );
        let split_listed = split.2.contains("alpha") && split.2.contains("beta");
        let batched_listed = batched.2.contains("alpha") && batched.2.contains("beta");
        assert_eq!(split_listed, batched_listed, "answer={answer:?}");
        assert_eq!(
            split_listed,
            answer == b"y",
            "answer={answer:?} split={:?} batched={:?}",
            split.2,
            batched.2
        );
    }
}

#[test]
fn completion_query_interrupt_preserves_suffix_for_next_read() {
    for batched in [false, true] {
        let query_response = if batched {
            TerminalEvent::Bytes(vec![0x03, b'Z'])
        } else {
            TerminalEvent::Bytes(vec![0x03])
        };
        let mut events = vec![
            TerminalEvent::Bytes(b"\t".to_vec()),
            TerminalEvent::Bytes(b"\t".to_vec()),
            query_response,
        ];
        if !batched {
            events.push(TerminalEvent::Bytes(b"Z".to_vec()));
        }
        events.push(TerminalEvent::Bytes(b"\r".to_vec()));
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("set completion-query-items 1")
            .unwrap();
        let mut hooks = StaticCompletion::default();
        let first = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(first, ReadlineResult::Interrupted, "batched={batched}");
        let second = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            second,
            ReadlineResult::Line(b"Z".to_vec()),
            "batched={batched}"
        );
    }
}

struct ManyCompletion;

impl Hooks for ManyCompletion {
    fn complete(
        &mut self,
        _: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        Some(CompletionResponse {
            common_prefix: None,
            candidates: [
                "alpha-00",
                "bravo-01",
                "charlie-02",
                "delta-03",
                "echo-04",
                "foxtrot-05",
                "golf-06",
                "hotel-07",
                "india-08",
                "juliet-09",
            ]
            .into_iter()
            .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
            .collect(),
            options: CompletionOptions::default(),
        })
    }
}

#[test]
fn completion_display_uses_editor_screen_size_override() {
    struct WidthHook(Option<usize>);

    impl Hooks for WidthHook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::plain(b"candidate".to_vec())],
                ..Default::default()
            })
        }

        fn display_completion_matches(
            &mut self,
            context: CompletionDisplayContext<'_>,
            _editor: &mut readline::HookEditor<'_>,
        ) -> Option<String> {
            self.0 = Some(context.terminal_width);
            Some("listed".to_owned())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f\r".to_vec())]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor.set_screen_size(TerminalSize {
        columns: 4,
        rows: 24,
    });
    editor
        .load_inputrc_str(
            "\"\\C-o\": possible-completions\nset completion-query-items 0\nset completion-display-width 80",
        )
        .unwrap();
    let mut hooks = WidthHook(None);

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(Vec::new())
    );
    assert_eq!(hooks.0, Some(4));
    assert!(editor.terminal().out.contains("listed"));
}

#[test]
fn completion_pager_quit_preserves_batched_suffix() {
    fn run(events: Vec<TerminalEvent>) -> (ReadlineResult, String) {
        let mut terminal = MemoryTerminal::with_events(events);
        terminal.columns = 20;
        terminal.rows = 5;
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("set completion-display-width 20")
            .unwrap();
        let mut hooks = ManyCompletion;
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        let out = line.terminal().out.clone();
        (result, out)
    }

    let split = run(vec![
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"q".to_vec()),
        TerminalEvent::Bytes(b"Z".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let batched = run(vec![
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"qZ".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    for (label, output) in [("split", &split.1), ("batched", &batched.1)] {
        assert!(
            output.contains("--More--"),
            "{label} pager should prompt, got {output:?}"
        );
    }
    assert_eq!(split.0, batched.0);
    assert_eq!(split.0, ReadlineResult::Line(b"Z".to_vec()));
}

#[test]
fn completion_pager_erases_from_the_prompt_start() {
    let mut hooks = OptionCompletion {
        options: CompletionOptions::default(),
        candidates: [b"one", b"two", b"yet"]
            .into_iter()
            .map(|name| CompletionCandidate::plain(name.to_vec()))
            .collect(),
    };
    for (columns, cursor_up) in [(8, ""), (4, "\x1b[1A"), (9, "")] {
        for (answer, next_candidate) in [(b'q', ""), (0x07, ""), (b' ', "yet")] {
            let mut terminal = MemoryTerminal::with_events(vec![
                TerminalEvent::Bytes(vec![0x1b, b'?', answer, b'\r']),
                TerminalEvent::Eof,
            ]);
            terminal.columns = columns;
            terminal.rows = 3;
            terminal.trace_cursor_ops = true;
            let config = Config {
                inputrc_path: readline::InputrcPath::Disabled,
                ..Config::default()
            };
            let mut line = Editor::new(config, terminal, History::new());
            line.load_inputrc_str("set page-completions on\nset bell-style none")
                .unwrap();
            assert_eq!(
                line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
                ReadlineResult::Line(Vec::new())
            );
            let out = &line.terminal().out;
            // At width 8 the cursor is still on the prompt's first row. At
            // width 4 it is on its second row. Moving up any farther before
            // clearing would erase the candidate directly above the prompt.
            assert!(
                out.contains(&format!(
                    "two\r\n--More--{cursor_up}\x1b[J{next_candidate}\r\n"
                )),
                "columns={columns}, answer={answer:?}, output={out:?}"
            );
        }
    }
}

#[test]
fn a_private_use_character_in_a_completion_display_is_written_as_itself() {
    // An application may use the private-use area for its own glyphs in the
    // display text of a candidate, so the character reaches the terminal as
    // its own bytes.
    struct Hook;
    impl Hooks for Hook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![
                    CompletionCandidate::new(b"alpha".to_vec(), Some("\u{e0b0}alpha".to_string())),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                ..Default::default()
            })
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"al".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = Hook;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": possible-completions")
        .unwrap();
    let _ = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    let out = &line.terminal().out;
    assert!(out.contains('\u{e0b0}'), "out: {out:?}");
}

#[test]
fn completion_prompts_follow_sigint_policy_without_losing_suffix() {
    for pager in [false, true] {
        for policy in [
            readline::SigintPolicy::Continue,
            readline::SigintPolicy::Interrupted,
        ] {
            for signal_event in [false, true] {
                let mut events = vec![
                    TerminalEvent::Bytes(b"abc".to_vec()),
                    TerminalEvent::Bytes(vec![0x0f]),
                ];
                if signal_event {
                    events.push(TerminalEvent::Signal(libc::SIGINT));
                    events.push(TerminalEvent::Bytes(b"X\r".to_vec()));
                } else {
                    events.push(TerminalEvent::Bytes(b"\x03X\r".to_vec()));
                }
                let mut terminal = MemoryTerminal::with_events(events);
                terminal.columns = 20;
                terminal.rows = if pager { 5 } else { 24 };
                let mut line = Editor::new(Config::default(), terminal, History::new());
                line.set_sigint_policy(policy);
                line.load_inputrc_str(if pager {
                    "\"\\C-o\": possible-completions\nset completion-query-items 0\nset completion-display-width 20"
                } else {
                    "\"\\C-o\": possible-completions\nset completion-query-items 1"
                }).unwrap();
                let first = line
                    .read_line(Prompt::new("> "), &mut ManyCompletion)
                    .unwrap();
                if policy == readline::SigintPolicy::Continue {
                    assert_eq!(first, ReadlineResult::Line(b"abcX".to_vec()));
                } else {
                    assert_eq!(first, ReadlineResult::Interrupted);
                    assert_eq!(
                        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
                        ReadlineResult::Line(b"X".to_vec())
                    );
                }
                assert!(line.terminal().out.contains(if pager {
                    "--More--"
                } else {
                    "Display all"
                }));
                assert!(line.terminal().out.contains("^C\r\n"));
            }
        }
    }
}

#[test]
fn sigint_after_completion_confirm_abort_follows_policy() {
    // A maintainer-confirmed GNU bug crashes after Ctrl-G at the completion
    // confirmation prompt followed by SIGINT. Sushline has no shared cleanup
    // argument to leave stale; pin that the whole sequence follows the
    // configured interrupt policy and leaves usable input.
    for policy in [
        readline::SigintPolicy::Continue,
        readline::SigintPolicy::Interrupted,
    ] {
        for signal_event in [false, true] {
            let mut events = vec![
                TerminalEvent::Bytes(b"abc".to_vec()),
                TerminalEvent::Bytes(vec![0x0f]),
                TerminalEvent::Bytes(vec![0x07]),
            ];
            if signal_event {
                events.push(TerminalEvent::Signal(libc::SIGINT));
                events.push(TerminalEvent::Bytes(b"X\r".to_vec()));
            } else {
                events.push(TerminalEvent::Bytes(b"\x03X\r".to_vec()));
            }
            let mut terminal = MemoryTerminal::with_events(events);
            terminal.columns = 20;
            let mut line = Editor::new(Config::default(), terminal, History::new());
            line.set_sigint_policy(policy);
            line.load_inputrc_str("\"\\C-o\": possible-completions\nset completion-query-items 1")
                .unwrap();
            let first = line
                .read_line(Prompt::new("> "), &mut ManyCompletion)
                .unwrap();
            if policy == readline::SigintPolicy::Continue {
                assert_eq!(first, ReadlineResult::Line(b"abcX".to_vec()));
            } else {
                assert_eq!(first, ReadlineResult::Interrupted);
                assert_eq!(
                    line.read_line(Prompt::new("> "), &mut ()).unwrap(),
                    ReadlineResult::Line(b"X".to_vec())
                );
            }
            assert!(line.terminal().out.contains("Display all"));
            assert!(line.terminal().out.contains("^C\r\n"));
        }
    }
}
