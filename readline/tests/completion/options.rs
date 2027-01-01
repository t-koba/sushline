use super::*;

#[test]
fn programmable_completion_options_control_fallbacks_and_spacing() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("alpha-dir")).unwrap();
    std::fs::write(dir.path().join("alpha-file"), "").unwrap();
    let word = format!("{}/alp", dir.path().display());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(word.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            dirnames: true,
            nospace: true,
            ..Default::default()
        },
        candidates: Vec::new(),
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(
        matches!(&result, ReadlineResult::Line(line) if line.ends_with(b"alpha-dir/")),
        "{result:?}"
    );

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"x".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            nosort: true,
            nospace: true,
            ..Default::default()
        },
        candidates: vec![
            CompletionCandidate::plain(b"zeta".to_vec()),
            CompletionCandidate::plain(b"alpha".to_vec()),
        ],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("zeta".as_bytes().to_vec()));

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"no-match".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions::default(),
        candidates: Vec::new(),
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("no-match".as_bytes().to_vec()));

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("alpha-file"), "").unwrap();
    let word = format!("{}/alp", dir.path().display());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(word.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            bashdefault: true,
            ..Default::default()
        },
        candidates: Vec::new(),
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(word.into_bytes()));
}

#[test]
fn programmable_completion_options_cover_quote_and_directory_fallbacks() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"cat \"alp".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            filenames: true,
            noquote: true,
            ..Default::default()
        },
        candidates: vec![CompletionCandidate::plain(b"alpha file".to_vec())],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("cat \"alpha file\" ".as_bytes().to_vec())
    );

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"cat \"alp".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            fullquote: true,
            ..Default::default()
        },
        candidates: vec![CompletionCandidate::plain(b"alpha $file".to_vec())],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("cat \"alpha \\$file\" ".as_bytes().to_vec())
    );

    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("alpha-dir")).unwrap();
    let word = format!("{}/alp", dir.path().display());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(word.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            plusdirs: true,
            nospace: true,
            ..Default::default()
        },
        candidates: Vec::new(),
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete\nset mark-directories off")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(
        matches!(&result, ReadlineResult::Line(line) if line.ends_with(b"alpha-dir")),
        "{result:?}"
    );
}

#[test]
fn programmable_completion_options_filter_transform_and_display_only() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            filter_suffix: Some(b".rs".to_vec()),
            replacement_prefix: Some(b"--".to_vec()),
            suppress_append: true,
            ..Default::default()
        },
        candidates: vec![
            CompletionCandidate::plain(b"alpha.rs".to_vec()),
            CompletionCandidate::plain(b"alpha.txt".to_vec()),
        ],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("--alpha.rs".as_bytes().to_vec())
    );

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            action: Some(CompletionAction::DisplayOnly),
            ..Default::default()
        },
        candidates: vec![CompletionCandidate::plain(b"alpha".to_vec())],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("a".as_bytes().to_vec()));
    assert!(line.terminal().out.contains("alpha"));
}

#[test]
fn completion_variables_display_and_skip_completed_text() {
    struct AlpineCompletion;
    impl Hooks for AlpineCompletion {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"alpine".to_vec())],
                options: Default::default(),
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"alpine".to_vec()),
        TerminalEvent::Bytes(b"\x02\x02\x02\x02".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = AlpineCompletion;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete\nset skip-completed-text on")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("alpine ".as_bytes().to_vec()));

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = StaticCompletion {
        expected_type: Some(CompletionType::Complete),
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete\nset show-all-if-ambiguous on")
        .unwrap();
    let _ = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(line.terminal().out.contains("alpha"));
    assert!(line.terminal().out.contains("beta"));
}

#[test]
fn variable_completion_uses_hook_names_with_original_word() {
    struct VariableHook;
    impl Hooks for VariableHook {
        fn rewrite_completion_word(
            &mut self,
            context: &CompletionContext,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(context.word, b"$SUSH_L");
            Some(b"$SUSH_O".to_vec())
        }

        fn variable_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
            vec![b"SUSH_LOCAL".to_vec(), b"SUSH_OTHER".to_vec()]
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"$SUSH_L".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = VariableHook;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete-variable")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("$SUSH_LOCAL ".as_bytes().to_vec())
    );
}

#[test]
fn variable_names_edit_cancels_completion() {
    struct EditingVariableHook {
        edited: bool,
    }
    impl Hooks for EditingVariableHook {
        fn variable_names(&mut self, editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
            self.edited = true;
            editor.insert_text(b"!");
            vec![b"SUSH_LOCAL".to_vec()]
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"$SU".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingVariableHook { edited: false };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete-variable")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(hooks.edited);
    assert_eq!(result, ReadlineResult::Line(b"$SU!".to_vec()));
}

#[test]
fn completion_word_breaks_edit_cancels_completion() {
    struct EditingBreaksHook {
        edited: bool,
        quote_calls: usize,
    }
    impl Hooks for EditingBreaksHook {
        fn completion_word_breaks(&mut self, editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            self.edited = true;
            editor.insert_text(b"!");
            None
        }

        fn completion_quote_characters(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            self.quote_calls += 1;
            None
        }

        fn complete(
            &mut self,
            _request: CompletionRequest,
            _editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::plain(b"alpha".to_vec())],
                ..CompletionResponse::default()
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"al".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingBreaksHook {
        edited: false,
        quote_calls: 0,
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(hooks.edited);
    assert_eq!(
        hooks.quote_calls, 0,
        "later word-selection hooks must not run"
    );
    assert_eq!(result, ReadlineResult::Line(b"al!".to_vec()));
}

#[test]
fn completion_retry_inserts_unique_matches_but_only_lists_ambiguous_matches() {
    use CompletionType::{Complete, PossibleCompletions};

    struct Dynamic {
        miss_first: bool,
        ambiguous: bool,
        requests: Vec<(CompletionType, Vec<u8>)>,
    }
    impl Hooks for Dynamic {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            let context = request.context;
            self.requests.push((context.completion_type, context.key));
            let mut response = CompletionResponse::default();
            if !self.miss_first || self.requests.len() > 1 {
                response
                    .candidates
                    .push(CompletionCandidate::plain(b"xyz".to_vec()));
                if self.ambiguous {
                    response
                        .candidates
                        .push(CompletionCandidate::plain(b"xyw".to_vec()));
                }
            }
            Some(response)
        }
    }

    let tab = (Complete, b"\t".to_vec());
    let retry = (PossibleCompletions, b"\t".to_vec());
    let list = (PossibleCompletions, b"\x1b?".to_vec());
    let multi_retry = (PossibleCompletions, b"\x1b[Z".to_vec());
    for (keys, requests, ambiguous, expected, listings) in [
        ("\t\t", vec![&tab, &retry], false, "xyz ", 0),
        ("\t\t\t", vec![&tab, &retry, &retry], true, "x", 2),
        ("\t\x02\x06\t", vec![&tab, &tab], false, "xyz ", 0),
        ("\t\x02\x06\t", vec![&tab, &tab], true, "xy", 0),
        ("\t\x1b[Z", vec![&tab, &multi_retry], true, "x", 1),
        ("\t\x1b?", vec![&tab, &list], false, "x", 1),
        ("\x1b?", vec![&list], false, "x", 1),
    ] {
        let input = format!("x{keys}\r").into_bytes();
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(input)]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("\"\\e[Z\": complete").unwrap();
        let mut hooks = Dynamic {
            miss_first: requests[0] == &tab,
            ambiguous,
            requests: Vec::new(),
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(hooks.requests.iter().collect::<Vec<_>>(), requests);
        assert_eq!(result, ReadlineResult::Line(expected.as_bytes().to_vec()));
        if ambiguous || listings > 0 {
            assert_eq!(line.terminal().out.matches("xyz").count(), listings);
            if ambiguous {
                assert_eq!(line.terminal().out.matches("xyw").count(), listings);
            }
        }
    }
}

#[test]
fn completion_retry_vi_complete_consumes_but_never_primes() {
    use CompletionType::{Complete, PossibleCompletions};

    struct Capture(Vec<CompletionType>);
    impl Hooks for Capture {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0.push(request.context.completion_type);
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"xa".to_vec()),
                    CompletionCandidate::plain(b"xb".to_vec()),
                ],
                ..Default::default()
            })
        }
    }

    for (keys, expected) in [
        ("\t\x14\t", vec![Complete, PossibleCompletions, Complete]),
        ("\x14\t", vec![Complete, Complete]),
        ("\t\x1b1\t", vec![Complete, PossibleCompletions]),
    ] {
        let input = format!("demo x{keys}\r").into_bytes();
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(input)]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str(r#""\C-t": vi-complete"#).unwrap();
        let mut hooks = Capture(Vec::new());
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(hooks.0, expected, "{keys:?}");
        assert_eq!(result, ReadlineResult::Line(b"demo x".to_vec()));
        let listings = usize::from(expected.contains(&PossibleCompletions));
        let out = &line.terminal().out;
        assert_eq!(out.matches("xa").count(), listings);
        assert_eq!(out.matches("xb").count(), listings);
        assert_eq!(out.matches('\x07').count(), expected.len() - listings);
    }
}

#[test]
fn repeated_tab_lists_unmodified_directory_completions() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("alpha"), "").unwrap();
    std::fs::write(dir.path().join("beta"), "").unwrap();
    let input = format!("{}/", dir.path().display());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(input.as_bytes().to_vec()),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(input.into_bytes()));
    assert!(line.terminal().out.contains("alpha"));
    assert!(line.terminal().out.contains("beta"));
}

#[test]
fn repeated_tab_uses_default_screen_size_when_terminal_reports_zero() {
    struct AlphaCompletion;
    impl Hooks for AlphaCompletion {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                options: CompletionOptions::default(),
            })
        }
    }

    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.columns = 0;
    terminal.rows = 0;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = AlphaCompletion;

    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"alp".to_vec()));
    assert!(line.terminal().out.contains("alpha   alpine"));
    assert!(!line.terminal().out.contains("--More--"));
}

#[test]
fn insertion_quote_edit_in_first_quote_cancels_assembly() {
    struct EditingQuoteHook {
        quote_calls: usize,
    }

    impl Hooks for EditingQuoteHook {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                ..CompletionResponse::default()
            })
        }

        fn quote_completion(
            &mut self,
            _context: QuoteContext<'_>,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.quote_calls += 1;
            editor.insert_text(b"!");
            None
        }
    }

    for (command, keys, message) in [
        (
            "\"\\C-o\": complete-into-braces",
            [b"al".as_slice(), b"\x0f".as_slice(), b"\r".as_slice()].as_slice(),
            "only the prefix requote may run after its edit cancels the insertion",
        ),
        (
            "\"\\C-o\": insert-completions",
            [b"al\x0f\r".as_slice()].as_slice(),
            "a real edit must still stop the insert-completions assembly",
        ),
    ] {
        let terminal = MemoryTerminal::with_events(
            keys.iter()
                .map(|keys| TerminalEvent::Bytes(keys.to_vec()))
                .collect(),
        );
        let mut hooks = EditingQuoteHook { quote_calls: 0 };
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str(command).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(result, ReadlineResult::Line(b"al!".to_vec()), "{command:?}");
        assert_eq!(hooks.quote_calls, 1, "{message}");
    }
}

#[test]
fn insertion_quote_probe_decides_candidate_assembly() {
    #[derive(Clone, Copy, Debug)]
    enum Probe {
        Identity,
        Undo,
        ForwardChar,
        BackwardChar,
    }

    struct ProbedQuoteHook {
        probe: Probe,
        quote_calls: usize,
    }

    impl Hooks for ProbedQuoteHook {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                ..CompletionResponse::default()
            })
        }

        fn quote_completion(
            &mut self,
            _context: QuoteContext<'_>,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            // Every probe runs once against the recalled `al`: identity and
            // no-op probes leave the replay unedited so the assembly
            // continues, while an effective probe reports edited and stops it.
            if self.quote_calls == 0 {
                match self.probe {
                    Probe::Identity => {}
                    Probe::Undo => {
                        // History recall leaves the undo list empty, so this undo is a
                        // no-op: replay reports unedited and the assembly must continue.
                        editor.undo();
                    }
                    Probe::ForwardChar => {
                        // Point is already at the end of the recalled `al`, so this
                        // forward motion changes neither bytes nor point: replay must
                        // report unedited and the assembly must continue.
                        assert!(editor.invoke_named_command("forward-char", 1));
                    }
                    Probe::BackwardChar => {
                        // Point starts at the end of the recalled `al`, so moving back
                        // one character is a real point change: replay must report
                        // edited and stop the braced assembly.
                        assert!(editor.invoke_named_command("backward-char", 1));
                    }
                }
            }
            self.quote_calls += 1;
            None
        }
    }

    for (command, probe, expected, calls, message) in [
        (
            "\"\\C-o\": complete-into-braces",
            Probe::Identity,
            b"alp{ha,ine} ".as_slice(),
            3,
            "prefix plus one requote per candidate suffix",
        ),
        (
            "\"\\C-o\": complete-into-braces",
            Probe::Undo,
            b"alp{ha,ine} ".as_slice(),
            3,
            "a no-op undo must not stop the braced assembly",
        ),
        (
            "\"\\C-o\": complete-into-braces",
            Probe::ForwardChar,
            b"alp{ha,ine} ".as_slice(),
            3,
            "a no-op invoked motion must not stop the braced assembly",
        ),
        (
            "\"\\C-o\": complete-into-braces",
            Probe::BackwardChar,
            b"al".as_slice(),
            1,
            "an effective invoked motion must stop the braced assembly",
        ),
        (
            "\"\\C-o\": insert-completions",
            Probe::Undo,
            b"alpha alpine ".as_slice(),
            2,
            "a no-op undo must not stop the insert-completions assembly",
        ),
    ] {
        let mut history = History::new();
        history.push_bytes(b"al".to_vec());
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(vec![0x10]),
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut hooks = ProbedQuoteHook {
            probe,
            quote_calls: 0,
        };
        let mut line = Editor::new(Config::default(), terminal, history);
        line.load_inputrc_str(command).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.to_vec()),
            "{command:?} {probe:?}"
        );
        assert_eq!(hooks.quote_calls, calls, "{message}");
    }
}

#[test]
fn dynamic_history_visits_each_retained_line_once_after_noop_undo_and_trim() {
    struct NoopUndoShellWords {
        calls: usize,
    }

    impl Hooks for NoopUndoShellWords {
        fn shell_words(
            &mut self,
            _line: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<Vec<u8>>> {
            // The recalled draft leaves the undo list empty, so this undo is
            // a no-op: replay reports unedited and the scan must continue.
            if self.calls == 0 {
                editor.undo();
                editor.load_inputrc_str("set history-size 3").unwrap();
            }
            self.calls += 1;
            None
        }
    }

    let mut history = History::new();
    history.push("alphabet"); // trimmed before the scan reaches it
    history.push("alpha-one");
    history.push("alpha-two");
    history.push("alpha");
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = NoopUndoShellWords { calls: 0 };
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": dabbrev-expand").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(b"alpha-".to_vec()),
        "a no-op undo must not stop the history word scan"
    );
    assert_eq!(
        hooks.calls, 3,
        "only retained lines should be scanned after a no-op undo"
    );
}

#[test]
fn export_completions_noop_undo_in_first_row_keeps_remaining_rows() {
    struct NoopUndoStatHook {
        calls: usize,
    }

    impl Hooks for NoopUndoStatHook {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                options: CompletionOptions {
                    filenames: true,
                    ..Default::default()
                },
                ..CompletionResponse::default()
            })
        }

        fn rewrite_filename_stat_path(
            &mut self,
            _path: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            // The recalled draft leaves the undo list empty, so this undo is
            // a no-op: replay reports unedited and the export must continue.
            if self.calls == 0 {
                editor.undo();
            }
            self.calls += 1;
            None
        }
    }

    let mut history = History::new();
    history.push_bytes(b"vi".to_vec());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = NoopUndoStatHook { calls: 0 };
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": export-completions\nset visible-stats on")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"vi".to_vec()));
    let out = line.terminal().out.clone();
    assert!(
        out.contains("\n3\n"),
        "a no-op undo must not drop the second exported row, got {out:?}"
    );
    assert!(
        out.contains("\nalpha\n") && out.contains("\nalpine\n"),
        "both exported rows must survive a no-op undo, got {out:?}"
    );
}

#[test]
fn completion_word_breaks_noop_undo_keeps_completion() {
    struct NoopUndoWordBreaks {
        calls: usize,
    }

    impl Hooks for NoopUndoWordBreaks {
        fn completion_word_breaks(&mut self, editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            // The recalled draft leaves the undo list empty, so this undo is
            // a no-op: replay reports unedited and the completion must run.
            if self.calls == 0 {
                editor.undo();
            }
            self.calls += 1;
            None
        }

        fn complete(
            &mut self,
            _request: CompletionRequest,
            _editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                ..CompletionResponse::default()
            })
        }
    }

    let mut history = History::new();
    history.push_bytes(b"al".to_vec());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = NoopUndoWordBreaks { calls: 0 };
    let mut line = Editor::new(Config::default(), terminal, history);
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(b"alp".to_vec()),
        "a no-op undo in word-break selection must not cancel completion"
    );
}

#[test]
fn filename_rewrite_directory_noop_undo_keeps_candidates() {
    struct NoopUndoRewriteDir {
        calls: usize,
    }

    impl Hooks for NoopUndoRewriteDir {
        fn rewrite_filename_directory(
            &mut self,
            _dir: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            // The recalled draft leaves the undo list empty, so this undo is
            // a no-op: replay reports unedited and the lookup must continue.
            if self.calls == 0 {
                editor.undo();
            }
            self.calls += 1;
            None
        }
    }

    let dir = tempfile::tempdir().unwrap();
    for name in ["alpha", "alpine", "alps"] {
        std::fs::write(dir.path().join(name), b"").unwrap();
    }
    let input = format!("{}/al", dir.path().display());
    let mut history = History::new();
    history.push_bytes(input.as_bytes().to_vec());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = NoopUndoRewriteDir { calls: 0 };
    let mut line = Editor::new(Config::default(), terminal, history);
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    let expected = format!("{}/alp", dir.path().display()).into_bytes();
    assert_eq!(
        result,
        ReadlineResult::Line(expected),
        "a no-op undo in directory rewrite must not cancel filename lookup"
    );
}

#[test]
fn completion_word_break_is_quoted_keeps_hook_answer_after_noop_undo() {
    struct NoopUndoBreaksQuoted {
        breaks_calls: usize,
        quoted_calls: usize,
    }

    impl Hooks for NoopUndoBreaksQuoted {
        fn completion_word_breaks(&mut self, editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            // The recalled draft leaves the undo list empty, so this undo is
            // a no-op: replay reports unedited and the quoted-break probe
            // must still consult the hook.
            if self.breaks_calls == 0 {
                editor.undo();
            }
            self.breaks_calls += 1;
            Some(b" ".to_vec())
        }

        fn completion_word_break_is_quoted(
            &mut self,
            _line: &[u8],
            _byte_index: usize,
            _editor: &mut HookEditor<'_>,
        ) -> bool {
            self.quoted_calls += 1;
            true
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            // With the space treated as quoted the whole line is one word.
            assert_eq!(request.context.word.as_slice(), b"a b");
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::plain(b"a b-one".to_vec())],
                ..CompletionResponse::default()
            })
        }
    }

    let mut history = History::new();
    history.push_bytes(b"a b".to_vec());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = NoopUndoBreaksQuoted {
        breaks_calls: 0,
        quoted_calls: 0,
    };
    let mut line = Editor::new(Config::default(), terminal, history);
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(b"a b-one ".to_vec()),
        "a no-op undo must not suppress the quoted-break hook"
    );
    assert!(
        hooks.quoted_calls > 0,
        "the quoted-break hook must run after a no-op undo"
    );
}

#[test]
fn complete_into_braces_uses_default_completion_fallbacks() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("alpha"), "").unwrap();
    std::fs::write(dir.path().join("alpine"), "").unwrap();
    let input = format!("{}/al", dir.path().display());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(input.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete-into-braces")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    let ReadlineResult::Line(line) = result else {
        panic!("expected accepted line");
    };
    assert_eq!(
        line,
        format!("{}/alp{{ha,ine}} ", dir.path().display()).into_bytes()
    );
}

#[test]
fn completion_prefix_display_length_abbreviates_common_prefix() {
    struct LongPrefixCompletion;
    impl Hooks for LongPrefixCompletion {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![
                    CompletionCandidate::plain(b"longprefix-alpha".to_vec()),
                    CompletionCandidate::plain(b"longprefix-beta".to_vec()),
                ],
                options: CompletionOptions {
                    filenames: true,
                    ..Default::default()
                },
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = LongPrefixCompletion;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str(
        "\"\\C-o\": possible-completions\nset completion-prefix-display-length 4",
    )
    .unwrap();
    let _ = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(line.terminal().out.contains("...alpha"));
    assert!(line.terminal().out.contains("...beta"));
}

#[test]
fn filename_listing_renders_control_bytes_as_caret_notation() {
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
                    CompletionCandidate::plain(b"probe\x1b[2Jend".to_vec()),
                    CompletionCandidate::plain(b"probe-plain".to_vec()),
                ],
                options: CompletionOptions {
                    filenames: true,
                    ..Default::default()
                },
            })
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"probe".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = Hook;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": possible-completions")
        .unwrap();
    let _ = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    let out = line.terminal().out.clone();
    assert!(
        out.contains("probe^[[2Jend"),
        "caret rendering missing in {out:?}"
    );
    assert!(
        !out.contains("\x1b[2J"),
        "raw ESC sequence leaked into listing in {out:?}"
    );
}

#[test]
fn possible_completions_after_point_moves_to_previous_visual_row_redraws_below_listing() {
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcdef".to_vec()),
        TerminalEvent::Bytes(b"\x02".to_vec()),
        TerminalEvent::Bytes(b"\x02".to_vec()),
        TerminalEvent::Bytes(b"\x0f".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.columns = 8;
    terminal.trace_cursor_ops = true;
    let mut hooks = StaticCompletion {
        expected_type: Some(CompletionType::PossibleCompletions),
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": possible-completions")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"abcdef".to_vec()));
    let output = &line.terminal().out;
    // Move below the old frame from the first visual row, list, then redraw
    // and return the cursor to the first visual row of the new frame.
    assert!(
        output.contains("\r\n\r\nalpha\r\nbeta\r\n> abcdef\r\n\x1b[1A"),
        "{output:?}"
    );
}
