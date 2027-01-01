use super::*;

#[test]
fn display_hook_point_edit_cancels_menu_insertion_and_retry() {
    struct MovePoint(CompletionType, usize);
    impl Hooks for MovePoint {
        fn complete(
            &mut self,
            request: CompletionRequest,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.completion_type, self.0);
            assert_eq!(request.context.line, b"a");
            assert_eq!(request.context.point, 1 - self.1);
            self.1 += 1;
            let mut response = listing_candidates().complete(request, editor)?;
            response.options.action =
                (self.1 == 2).then_some(readline::CompletionAction::DisplayOnly);
            Some(response)
        }
        fn display_completion_matches(
            &mut self,
            _: CompletionDisplayContext<'_>,
            editor: &mut readline::HookEditor<'_>,
        ) -> Option<String> {
            editor.apply_edit(readline::Edit {
                point: Some(0),
                ..Default::default()
            });
            Some("choices".into())
        }
    }
    for (command, kind) in [
        ("menu-complete", CompletionType::MenuComplete),
        ("complete", CompletionType::Complete),
    ] {
        let terminal =
            MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"a\x0f\x0f!\r".to_vec())]);
        let mut editor = Editor::new(
            Config {
                inputrc_path: readline::InputrcPath::Disabled,
                ..Config::default()
            },
            terminal,
            History::new(),
        );
        editor
            .load_inputrc_str(&format!(
                "\"\\C-o\": {command}\nset show-all-if-ambiguous on"
            ))
            .unwrap();
        let mut hooks = MovePoint(kind, 0);
        assert_eq!(
            editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
            ReadlineResult::Line(b"!a".to_vec())
        );
        assert_eq!(hooks.1, 2);
    }
}

#[test]
fn completion_listing_hook_overrides_confirmation_or_defers_to_builtin() {
    struct ListingHook {
        custom: bool,
        calls: usize,
    }

    impl Hooks for ListingHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            listing_candidates().complete(request, editor)
        }

        fn display_completion_matches(
            &mut self,
            context: CompletionDisplayContext<'_>,
            editor: &mut readline::HookEditor<'_>,
        ) -> Option<String> {
            self.calls += 1;
            assert_eq!(editor.snapshot().line, b"ax");
            assert_eq!(editor.snapshot().point, 1);
            editor.insert_text(b"+");
            assert_eq!(editor.snapshot().line, b"ax");
            let replacements = context
                .candidates
                .iter()
                .map(CompletionCandidate::replacement_bytes)
                .collect::<Vec<_>>();
            assert_eq!(replacements, [b"aa", b"az"]);
            assert_eq!(context.longest_match_width, 7);
            assert_eq!(context.terminal_width, 8);
            self.custom
                .then(|| "Custom matches\r\nPick one".to_string())
        }
    }

    const QUESTION: &str = "Display all 2 possibilities? (y or n)\r\n";
    for answer in [None, Some(b'y'), Some(b'n')] {
        // Move point before the final x, then list matches and resume typing.
        let mut events = vec![TerminalEvent::Bytes(b"ax\x02\x0f".to_vec())];
        if let Some(answer) = answer {
            events.push(TerminalEvent::Bytes(vec![answer]));
            if answer == b'y' {
                // The narrow list spans two rows, so advance the built-in pager.
                events.push(TerminalEvent::Bytes(b" ".to_vec()));
            }
        }
        // Ctrl-C is only reached if a regression waits for more input.
        events.push(TerminalEvent::Bytes(b"!\r\x03".to_vec()));
        let mut terminal = MemoryTerminal::with_events(events);
        terminal.rows = 2;
        let mut editor = Editor::new(
            Config {
                inputrc_path: readline::InputrcPath::Disabled,
                ..Config::default()
            },
            terminal,
            History::new(),
        );
        editor
            .load_inputrc_str(
                "\"\\C-o\": possible-completions\nset completion-display-width 8\nset completion-query-items 2\nset page-completions on",
            )
            .unwrap();
        let mut hooks = ListingHook {
            custom: answer.is_none(),
            calls: 0,
        };
        assert_eq!(
            editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
            ReadlineResult::Line(b"a+!x".to_vec()),
            "answer={answer:?}"
        );
        assert_eq!(hooks.calls, 1, "answer={answer:?}");
        let out = &editor.terminal().out;
        assert!(out.contains("> ax\r\n"), "{out:?}");
        assert!(out.contains("> ax"), "{out:?}");
        if answer.is_none() {
            assert!(out.contains("Custom matches\r\nPick one\r\n"), "{out:?}");
            assert!(!out.contains("Display all"), "{out:?}");
            assert!(!out.contains("alpha界") && !out.contains("zeta"), "{out:?}");
            assert!(!out.contains("--More--"), "{out:?}");
        } else {
            assert!(out.contains(QUESTION), "{out:?}");
            assert_eq!(out.contains("alpha界"), answer == Some(b'y'), "{out:?}");
            assert_eq!(out.contains("zeta"), answer == Some(b'y'), "{out:?}");
            assert_eq!(out.contains("--More--"), answer == Some(b'y'), "{out:?}");
        }
    }
}

#[test]
fn named_command_listing_does_not_confirm_at_completion_threshold() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        b"abc\x0fbeginning-of-\tline\rX\r\x03".to_vec(),
    )]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor
        .load_inputrc_str("\"\\C-o\": execute-named-command\nset completion-query-items 2")
        .unwrap();
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"Xabc".to_vec())
    );
    let out = &editor.terminal().out;
    assert!(
        out.contains("beginning-of-history  beginning-of-line"),
        "{out:?}"
    );
    assert!(!out.contains("Display all"), "{out:?}");
}

struct AnsiCQuoteCompletion {
    candidates: Vec<Vec<u8>>,
    closes_quote: bool,
}

impl Hooks for AnsiCQuoteCompletion {
    fn complete(
        &mut self,
        _: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        Some(CompletionResponse {
            common_prefix: None,
            candidates: self
                .candidates
                .iter()
                .map(|replacement| CompletionCandidate::plain(replacement.clone()))
                .collect(),
            options: CompletionOptions {
                filenames: true,
                ..Default::default()
            },
        })
    }

    fn quote_completion(
        &mut self,
        context: QuoteContext<'_>,
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        assert_eq!(context.quote, Some('\''));
        let mut quoted = b"$'".to_vec();
        quoted.extend_from_slice(context.value);
        if self.closes_quote {
            quoted.push(b'\'');
        }
        Some(quoted)
    }
}

struct ThreeCompletion {
    options: CompletionOptions,
}

impl Hooks for ThreeCompletion {
    fn complete(
        &mut self,
        _: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        Some(CompletionResponse {
            common_prefix: None,
            candidates: vec![
                CompletionCandidate::plain(b"alpha".to_vec()),
                CompletionCandidate::plain(b"beta".to_vec()),
                CompletionCandidate::plain(b"gamma".to_vec()),
            ],
            options: self.options.clone(),
        })
    }
}

#[test]
fn menu_complete_reports_single_match_to_quote_hook() {
    struct MenuMatchTypeHook {
        calls: Vec<(Vec<u8>, bool)>,
    }

    impl Hooks for MenuMatchTypeHook {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                options: CompletionOptions {
                    filenames: true,
                    suppress_append: true,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }

        fn quote_completion(
            &mut self,
            context: QuoteContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.calls
                .push((context.value.to_vec(), context.multiple_matches));
            None
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"al".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = MenuMatchTypeHook { calls: Vec::new() };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alpha".to_vec()));
    assert_eq!(hooks.calls, [(b"alpha".to_vec(), false)]);
}

#[test]
fn menu_complete_cycles_through_saved_candidates() {
    for (initial, presses, expected) in [
        (b"".as_slice(), 1, "alpha "),
        (b"".as_slice(), 2, "beta "),
        (b"a".as_slice(), 3, "a"),
        (b"a".as_slice(), 4, "alpha "),
    ] {
        let mut events = Vec::new();
        if !initial.is_empty() {
            events.push(TerminalEvent::Bytes(initial.to_vec()));
        }
        for _ in 0..presses {
            events.push(TerminalEvent::Bytes(vec![0x0f]));
        }
        events.push(TerminalEvent::Bytes(b"\r".to_vec()));
        let terminal = MemoryTerminal::with_events(events);
        let mut hooks = StaticCompletion {
            expected_type: Some(CompletionType::MenuComplete),
            ..Default::default()
        };
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "initial={initial:?} presses={presses}"
        );
    }
}

#[test]
fn completion_query_ctrl_c_interrupts_and_clears_transient_prompt() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\x03".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = StaticCompletion::default();
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set completion-query-items 1")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Interrupted);
    assert!(line.terminal().out.contains("> ^C\r\n"));
    assert!(
        !line
            .terminal()
            .out
            .contains("Display all 2 possibilities?^C")
    );
}

#[derive(Default)]
struct MenuCompletionEntryHooks {
    entries: Vec<Vec<u8>>,
    filename: Vec<bool>,
    calls: Vec<(Vec<u8>, usize)>,
    delegate_to_default: bool,
    application_response: Option<CompletionResponse>,
}

impl Hooks for MenuCompletionEntryHooks {
    fn complete(
        &mut self,
        _: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        self.application_response.clone()
    }

    fn menu_completion_entry(
        &mut self,
        text: &[u8],
        state: usize,
        _: &mut HookEditor<'_>,
    ) -> MenuCompletionEntryResult {
        self.calls.push((text.to_vec(), state));
        if state == 0 && self.delegate_to_default {
            return MenuCompletionEntryResult::UseDefault;
        }
        let Some(entry) = self.entries.get(state).cloned() else {
            return MenuCompletionEntryResult::End;
        };
        if self.filename.get(state).copied().unwrap_or(false) {
            MenuCompletionEntryResult::FilenameEntry(entry)
        } else {
            MenuCompletionEntryResult::Entry(entry)
        }
    }
}

#[test]
fn menu_completion_entry_generates_candidates_once_for_saved_cycles() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"al".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = MenuCompletionEntryHooks {
        entries: [b"alfa".to_vec(), b"alpine".to_vec(), b"alps".to_vec()].into(),
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete\n\"\\C-p\": menu-complete-backward")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alps ".to_vec()));
    assert_eq!(
        hooks.calls,
        [
            (b"al".to_vec(), 0),
            (b"al".to_vec(), 1),
            (b"al".to_vec(), 2),
            (b"al".to_vec(), 3),
        ]
    );
}

#[test]
fn menu_completion_entry_use_default_keeps_filename_fallback() {
    let directory = tempfile::tempdir().expect("completion fixture directory");
    std::fs::write(directory.path().join("alpha"), b"").unwrap();
    let prefix = format!("{}/al", directory.path().display());
    let candidate = format!("{}/alpha ", directory.path().display());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(prefix.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = MenuCompletionEntryHooks {
        delegate_to_default: true,
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(candidate.into_bytes()));
    assert_eq!(hooks.calls, [(prefix.into_bytes(), 0)]);
}

#[test]
fn menu_completion_entry_inserts_a_unique_candidate() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"on".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = MenuCompletionEntryHooks {
        entries: vec![b"only".to_vec()],
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"only ".to_vec()));
    assert_eq!(hooks.calls, [(b"on".to_vec(), 0), (b"on".to_vec(), 1)]);
}

#[test]
fn menu_completion_entry_filename_entry_inserts_space_candidate_raw_like_gnu() {
    let run = |filename: bool| {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"al".to_vec()),
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut hooks = MenuCompletionEntryHooks {
            entries: vec![b"al fa".to_vec()],
            filename: vec![filename],
            ..Default::default()
        };
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
        line.read_line(Prompt::new("> "), &mut hooks).unwrap()
    };
    assert_eq!(
        run(true),
        ReadlineResult::Line(b"al fa ".to_vec()),
        "a filename entry inserts the embedded space raw, like GNU",
    );
    assert_eq!(
        run(false),
        ReadlineResult::Line(b"al fa ".to_vec()),
        "a plain entry inserts the same bytes raw",
    );
}

#[test]
fn menu_completion_entry_filename_entry_marks_existing_directories() {
    for (dirname, note) in [
        ("aldir", "marks an existing directory with a slash"),
        (
            "al dir",
            "inserts an existing directory with a space raw plus a slash, like GNU",
        ),
    ] {
        let directory = tempfile::tempdir().expect("completion fixture directory");
        std::fs::create_dir(directory.path().join(dirname)).unwrap();
        let prefix = format!("{}/al", directory.path().display());
        let candidate = format!("{}/{dirname}", directory.path().display());
        let run = |filename: bool| {
            let terminal = MemoryTerminal::with_events(vec![
                TerminalEvent::Bytes(prefix.as_bytes().to_vec()),
                TerminalEvent::Bytes(vec![0x0f]),
                TerminalEvent::Bytes(b"\r".to_vec()),
            ]);
            let mut hooks = MenuCompletionEntryHooks {
                entries: vec![candidate.as_bytes().to_vec()],
                filename: vec![filename],
                ..Default::default()
            };
            let mut line = Editor::new(Config::default(), terminal, History::new());
            line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
            line.read_line(Prompt::new("> "), &mut hooks).unwrap()
        };
        assert_eq!(
            run(true),
            ReadlineResult::Line(format!("{candidate}/").into_bytes()),
            "a filename entry {note}",
        );
        assert_eq!(
            run(false),
            ReadlineResult::Line(format!("{candidate} ").into_bytes()),
            "a plain entry inserts the same directory bytes with a space",
        );
    }
}

#[test]
fn menu_completion_entry_filename_flag_applies_to_the_whole_response() {
    let run = |filename: Vec<bool>| {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"al".to_vec()),
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut hooks = MenuCompletionEntryHooks {
            entries: vec![b"al fa".to_vec(), b"al fb".to_vec()],
            filename,
            ..Default::default()
        };
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
        line.read_line(Prompt::new("> "), &mut hooks).unwrap()
    };
    assert_eq!(
        run(vec![false, true]),
        ReadlineResult::Line(b"al fa ".to_vec()),
        "a later filename entry still marks the whole response as filenames, inserted raw",
    );
    assert_eq!(
        run(vec![true, false]),
        ReadlineResult::Line(b"al fa ".to_vec()),
        "a first filename entry marks the whole response as filenames, inserted raw",
    );
    assert_eq!(
        run(vec![false, false]),
        ReadlineResult::Line(b"al fa ".to_vec()),
        "plain entries insert the same bytes raw",
    );
}

#[test]
fn possible_completions_do_not_call_the_menu_entry_generator() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"al".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = MenuCompletionEntryHooks {
        entries: vec![b"unexpected".to_vec()],
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": possible-completions")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"al".to_vec()));
    assert!(hooks.calls.is_empty());
}

#[test]
fn menu_completion_entry_is_bypassed_by_application_candidates() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f\r".to_vec())]);
    let mut hooks = MenuCompletionEntryHooks {
        entries: vec![b"custom".to_vec()],
        application_response: Some(CompletionResponse {
            candidates: vec![CompletionCandidate::plain(b"standard".to_vec())],
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"standard ".to_vec()));
    assert!(hooks.calls.is_empty());
}

#[test]
fn menu_complete_reuses_initial_completion_response() {
    #[derive(Default)]
    struct WordDependentCompletion {
        calls: usize,
        filter_calls: usize,
        rewrite_calls: usize,
        dequote_calls: usize,
    }
    impl Hooks for WordDependentCompletion {
        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            _scope: CompletionWordScope,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.dequote_calls += 1;
            assert_eq!(context.word, b"\xffa");
            context.word.strip_prefix(b"\xff").map(<[u8]>::to_vec)
        }

        fn rewrite_completion_word(
            &mut self,
            context: &CompletionContext,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.rewrite_calls += 1;
            assert_eq!(context.word, b"a");
            Some(b"app:a".to_vec())
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.calls += 1;
            assert_eq!(request.context.word, b"app:a");
            Some(CompletionResponse {
                common_prefix: None,
                candidates: ["alpine", "albert", "alpha", "alpha"]
                    .into_iter()
                    .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
                    .collect(),
                options: CompletionOptions {
                    nospace: true,
                    replacement_suffix: Some(b".rs".to_vec()),
                    ..Default::default()
                },
            })
        }

        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            self.filter_calls += 1;
            let replacements: Vec<_> = candidates
                .iter()
                .map(CompletionCandidate::replacement_bytes)
                .collect();
            assert_eq!(
                replacements,
                [
                    b"alpine.rs".as_slice(),
                    b"albert.rs",
                    b"alpha.rs",
                    b"alpha.rs"
                ]
            );
            candidates.retain(|candidate| candidate.replacement_bytes() != b"albert.rs");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\xffa".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = WordDependentCompletion::default();
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alpine.rs".to_vec()));
    assert_eq!(hooks.dequote_calls, 1);
    assert_eq!(
        (hooks.calls, hooks.filter_calls, hooks.rewrite_calls),
        (1, 1, 1)
    );
}

#[test]
fn menu_complete_motion_commands_cycle_saved_candidates() {
    for (binding, keys, expected) in [
        (
            "\"\\C-o\": menu-complete\n\"\\C-p\": menu-complete-backward",
            [b"\x0f".as_slice(), b"\x10".as_slice(), b"\r".as_slice()].as_slice(),
            "",
        ),
        (
            "\"\\C-o\": old-menu-complete",
            [b"\x0f".as_slice(), b"\x0f".as_slice(), b"\r".as_slice()].as_slice(),
            "beta",
        ),
        (
            "\"\\e[Z\": menu-complete-backward",
            [b"\x1b[Z".as_slice(), b"\r".as_slice()].as_slice(),
            "gamma",
        ),
        (
            "\"\\C-o\": menu-complete",
            [b"\x1b2".as_slice(), b"\x0f".as_slice(), b"\r".as_slice()].as_slice(),
            "beta",
        ),
        (
            "\"\\C-o\": menu-complete",
            [
                b"\x0f".as_slice(),
                b"\x1b2".as_slice(),
                b"\x0f".as_slice(),
                b"\r".as_slice(),
            ]
            .as_slice(),
            "gamma",
        ),
    ] {
        let terminal = MemoryTerminal::with_events(
            keys.iter()
                .map(|keys| TerminalEvent::Bytes(keys.to_vec()))
                .collect(),
        );
        let mut hooks = ThreeCompletion {
            options: CompletionOptions {
                nospace: true,
                ..Default::default()
            },
        };
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str(binding).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{binding:?} {keys:?}"
        );
    }
}

#[test]
fn numeric_menu_prefix_exhaustion_rings_once_per_action() {
    type Case = (&'static str, &'static [u8], &'static str);
    let cases: &[Case] = &[
        ("menu-complete", b"\x1b3", "alpX"),
        ("menu-complete", b"\x1b0", "alpX"),
        ("menu-complete-backward", b"\x1b3", "alpX"),
        ("menu-complete-backward", b"\x1b0", "alpX"),
        ("old-menu-complete", b"\x1b3", "alX"),
        ("old-menu-complete", b"\x1b0", "alX"),
    ];
    for repeat in [false, true] {
        for (command, argument, expected) in cases {
            let mut keys = b"al".to_vec();
            keys.extend_from_slice(argument);
            if repeat {
                keys.push(0x0f);
                keys.extend_from_slice(argument);
            }
            keys.extend_from_slice(b"\x0fX\r");
            let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
            let mut hooks = OptionCompletion {
                options: CompletionOptions {
                    nospace: true,
                    ..Default::default()
                },
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
            };
            let mut line = Editor::new(Config::default(), terminal, History::new());
            line.load_inputrc_str(&format!("\"\\C-o\": {command}"))
                .unwrap();
            let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
            assert_eq!(
                result,
                ReadlineResult::Line(expected.as_bytes().to_vec()),
                "{command} repeat={repeat}"
            );
            assert_eq!(
                line.terminal().out.matches('\u{7}').count(),
                usize::from(repeat) + 1,
                "{command} repeat={repeat}"
            );
        }
    }
}

#[test]
fn menu_complete_display_prefix_is_first_menu_choice() {
    for (presses, expected) in [(1, "alp"), (2, "alpha")] {
        let mut events = vec![TerminalEvent::Bytes(b"a".to_vec())];
        for _ in 0..presses {
            events.push(TerminalEvent::Bytes(vec![0x0f]));
        }
        events.push(TerminalEvent::Bytes(b"\r".to_vec()));
        let terminal = MemoryTerminal::with_events(events);
        let mut hooks = OptionCompletion {
            options: CompletionOptions {
                nospace: true,
                ..Default::default()
            },
            candidates: vec![
                CompletionCandidate::plain(b"alpha".to_vec()),
                CompletionCandidate::plain(b"alpine".to_vec()),
            ],
        };
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("\"\\C-o\": menu-complete\nset menu-complete-display-prefix on")
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "presses={presses}"
        );
    }
}

#[test]
fn menu_complete_empty_common_prefix_preserves_original_word() {
    struct EmptyPrefixCompletion;

    impl Hooks for EmptyPrefixCompletion {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                common_prefix: Some(Vec::new()),
                options: CompletionOptions::default(),
            })
        }
    }

    for (input, expected) in [
        (b"al\x0f\r".as_slice(), b"al".as_slice()),
        (b"al\x0f\x0f\x0f\x0f\r".as_slice(), b"al".as_slice()),
        (b"'al\x0f\r".as_slice(), b"'al".as_slice()),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(input.to_vec())]);
        let mut editor = Editor::new(Config::default(), terminal, History::new());
        editor
            .load_inputrc_str("\"\\C-o\": menu-complete\nset menu-complete-display-prefix on")
            .unwrap();

        assert_eq!(
            editor
                .read_line(Prompt::new("> "), &mut EmptyPrefixCompletion)
                .unwrap(),
            ReadlineResult::Line(expected.to_vec()),
            "input: {input:?}"
        );
    }
}

#[test]
fn menu_complete_show_all_if_ambiguous_displays_matches_on_first_menu() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = StaticCompletion {
        expected_type: Some(CompletionType::MenuComplete),
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete\nset show-all-if-ambiguous on")
        .unwrap();
    let _ = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(line.terminal().out.contains("alpha"));
    assert!(line.terminal().out.contains("beta"));
}

#[test]
fn menu_complete_single_match_completes_without_starting_menu_state() {
    struct SingleCompletion {
        calls: usize,
    }

    impl Hooks for SingleCompletion {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.calls += 1;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"alpha".to_vec())],
                options: CompletionOptions::default(),
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = SingleCompletion { calls: 0 };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("alpha alpha ".as_bytes().to_vec())
    );
    assert_eq!(hooks.calls, 2);
}

#[test]
fn menu_complete_display_only_does_not_start_menu_state() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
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
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("a".as_bytes().to_vec()));
    assert!(line.terminal().out.contains("alpha"));
}

#[test]
fn menu_complete_uses_programmable_filter_replacement_and_append_options() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            filter_suffix: Some(b".rs".to_vec()),
            replacement_prefix: Some(b"--".to_vec()),
            nosort: true,
            nospace: true,
            ..Default::default()
        },
        candidates: vec![
            CompletionCandidate::plain(b"alpha.rs".to_vec()),
            CompletionCandidate::plain(b"alpha.txt".to_vec()),
            CompletionCandidate::plain(b"alpine.rs".to_vec()),
        ],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("--alpine.rs".as_bytes().to_vec())
    );

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            append_character: Some(':'),
            ..Default::default()
        },
        candidates: vec![
            CompletionCandidate::plain(b"alpha".to_vec()),
            CompletionCandidate::plain(b"beta".to_vec()),
        ],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("alpha:".as_bytes().to_vec()));
}

#[test]
fn menu_completion_respects_explicit_append_character_inside_quotes() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"echo $'a'".to_vec()),
        TerminalEvent::Bytes(vec![0x02]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            filenames: true,
            append_character: Some(':'),
            ..Default::default()
        },
        candidates: vec![
            CompletionCandidate::plain(b"alpha".to_vec()),
            CompletionCandidate::plain(b"alpine".to_vec()),
        ],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"echo 'alpha':".to_vec()));
}

#[test]
fn completion_deduplication_respects_sort_options() {
    // Replacement identity, not display labels, controls deduplication; with
    // `nosort`, the first occurrence is the one that survives.
    let cases = [
        (
            "default sorting",
            CompletionOptions::default(),
            vec![
                CompletionCandidate::new(b"same".to_vec(), Some("zeta".to_string())),
                CompletionCandidate::plain(b"other".to_vec()),
                CompletionCandidate::new(b"same".to_vec(), Some("alpha".to_string())),
            ],
            b"same other ".as_slice(),
        ),
        (
            "nosort",
            CompletionOptions {
                nosort: true,
                ..Default::default()
            },
            vec![
                CompletionCandidate::plain(b"beta".to_vec()),
                CompletionCandidate::plain(b"alpha".to_vec()),
                CompletionCandidate::plain(b"beta".to_vec()),
            ],
            b"beta alpha ".as_slice(),
        ),
    ];
    for (mode, options, candidates, expected) in cases {
        let mut hooks = OptionCompletion {
            options,
            candidates,
        };
        let result = completion_line(b"", "insert-completions", &mut hooks);
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()), "{mode}");
    }
}

#[test]
fn completion_can_preserve_duplicate_replacements_with_distinct_display_text() {
    struct Hook;
    impl Hooks for Hook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::new(b"same".to_vec(), Some("first label".to_string())),
                    CompletionCandidate::new(b"same".to_vec(), Some("second label".to_string())),
                ],
                options: CompletionOptions {
                    preserve_duplicates: true,
                    ..Default::default()
                },
                ..CompletionResponse::default()
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f\r".to_vec())]);
    let mut editor = Editor::new(Config::default(), terminal, History::new());
    editor
        .load_inputrc_str(r#""\C-o": possible-completions"#)
        .unwrap();
    let _ = editor.read_line(Prompt::new(""), &mut Hook).unwrap();

    let output = &editor.terminal().out;
    assert!(output.contains("first label"), "{output:?}");
    assert!(output.contains("second label"), "{output:?}");
}

#[test]
fn menu_complete_marks_and_quotes_filename_candidates() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("alpha dir")).unwrap();
    std::fs::write(dir.path().join("alpha file"), "").unwrap();
    let word = format!("{}/alpha", dir.path().display());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(word.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    let ReadlineResult::Line(line) = result else {
        panic!("expected accepted line");
    };
    assert!(
        line.ends_with(b"alpha\\ dir/") || line.ends_with(b"alpha\\ file "),
        "{line:?}"
    );
}

#[test]
fn menu_completion_preserves_existing_ansi_c_quote_from_quote_hook() {
    for skip_completed_text in ["on", "off"] {
        for closes_quote in [false, true] {
            for cursor_before_quote in [false, true] {
                for actions in [1, 2] {
                    let mut events = vec![TerminalEvent::Bytes(b"echo $'al'".to_vec())];
                    if cursor_before_quote {
                        events.push(TerminalEvent::Bytes(vec![0x02]));
                    }
                    events.extend((0..actions).map(|_| TerminalEvent::Bytes(vec![0x0f])));
                    events.push(TerminalEvent::Bytes(b"\r".to_vec()));
                    let terminal = MemoryTerminal::with_events(events);
                    let mut hooks = AnsiCQuoteCompletion {
                        candidates: vec![b"alpha".to_vec(), b"alpine".to_vec()],
                        closes_quote,
                    };
                    let mut line = Editor::new(Config::default(), terminal, History::new());
                    line.load_inputrc_str(&format!(
                        "\"\\C-o\": menu-complete\nset skip-completed-text {skip_completed_text}"
                    ))
                    .unwrap();
                    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
                    let candidate = if actions == 1 {
                        b"alpha".as_slice()
                    } else {
                        b"alpine".as_slice()
                    };
                    let mut expected = b"echo $'".to_vec();
                    expected.extend_from_slice(candidate);
                    expected.extend_from_slice(b"'");
                    assert_eq!(
                        result,
                        ReadlineResult::Line(expected),
                        "skip_completed_text={skip_completed_text}, closes_quote={closes_quote}, cursor_before_quote={cursor_before_quote}, actions={actions}"
                    );
                }
            }
        }
    }
}

#[test]
fn menu_completion_preserves_ansi_c_match_suffix_with_ordinary_quotes() {
    struct CaseInsensitiveCompletion;

    impl Hooks for CaseInsensitiveCompletion {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.word.as_slice(), b"safe-al");
            Some(CompletionResponse {
                common_prefix: None,
                candidates: [b"safe-Alpha".as_slice(), b"safe-Alpine".as_slice()]
                    .into_iter()
                    .map(|replacement| CompletionCandidate::plain(replacement.to_vec()))
                    .collect(),
                options: CompletionOptions {
                    filenames: true,
                    ..Default::default()
                },
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"echo $'safe-alpha'".to_vec()),
        TerminalEvent::Bytes(vec![0x02, 0x02, 0x02, 0x02]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = CaseInsensitiveCompletion;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str(
        "\"\\C-o\": menu-complete\nset completion-ignore-case on\nset skip-completed-text on",
    )
    .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(b"echo 'safe-Alphapha'".to_vec())
    );
}

#[test]
fn single_completion_preserves_existing_ansi_c_quote_from_quote_hook() {
    for skip_completed_text in ["on", "off"] {
        for closes_quote in [false, true] {
            for cursor_before_quote in [false, true] {
                let mut events = vec![TerminalEvent::Bytes(b"echo $'al'".to_vec())];
                if cursor_before_quote {
                    events.push(TerminalEvent::Bytes(vec![0x02]));
                }
                events.extend([
                    TerminalEvent::Bytes(vec![0x0f]),
                    TerminalEvent::Bytes(b"\r".to_vec()),
                ]);
                let terminal = MemoryTerminal::with_events(events);
                let mut hooks = AnsiCQuoteCompletion {
                    candidates: vec![b"alpha".to_vec()],
                    closes_quote,
                };
                let mut line = Editor::new(Config::default(), terminal, History::new());
                line.load_inputrc_str(&format!(
                    "\"\\C-o\": complete\nset skip-completed-text {skip_completed_text}"
                ))
                .unwrap();
                let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
                assert_eq!(
                    result,
                    ReadlineResult::Line(b"echo $'alpha' ".to_vec()),
                    "skip_completed_text={skip_completed_text}, closes_quote={closes_quote}, cursor_before_quote={cursor_before_quote}"
                );
            }
        }
    }
}

#[test]
fn insert_completions_replaces_word_and_separates_candidates() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = StaticCompletion {
        expected_type: Some(CompletionType::InsertCompletions),
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": insert-completions")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("alpha beta ".as_bytes().to_vec())
    );
}

#[test]
fn insert_completions_with_no_candidates_preserves_word_and_rings_bell() {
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
    line.load_inputrc_str("\"\\C-o\": insert-completions")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("no-match".as_bytes().to_vec()));
    assert!(line.terminal().out.contains("\x07"));
}

#[test]
fn insert_completions_does_not_mark_directories() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("alpha-dir")).unwrap();
    std::fs::write(dir.path().join("alpha-file"), "").unwrap();
    let word = format!("{}/alp", dir.path().display());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(word.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": insert-completions")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    let ReadlineResult::Line(line) = result else {
        panic!("expected line");
    };
    assert!(
        line.windows(format!("{}/alpha-dir ", dir.path().display()).len())
            .any(|window| window == format!("{}/alpha-dir ", dir.path().display()).as_bytes()),
        "{line:?}"
    );
    assert!(
        !line
            .windows(format!("{}/alpha-dir/ ", dir.path().display()).len())
            .any(|window| window == format!("{}/alpha-dir/ ", dir.path().display()).as_bytes()),
        "{line:?}"
    );
}

#[test]
fn completion_dequotes_and_requotes_current_word() {
    struct OneCompletion;
    impl Hooks for OneCompletion {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert!(matches!(
                request.context.word.as_slice(),
                b"al" | b"foo bar"
            ));
            let replacement = if request.context.word.as_slice() == b"foo bar" {
                "foo bar baz"
            } else {
                "alpha"
            };
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(replacement.as_bytes().to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    ..Default::default()
                },
            })
        }
    }

    for (keys, expected) in [
        (b"echo \"al".as_slice(), b"echo \"alpha\" ".as_slice()),
        (
            b"cat foo\\ bar".as_slice(),
            b"cat foo\\ bar\\ baz ".as_slice(),
        ),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(keys.to_vec()),
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut hooks = OneCompletion;
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("\"\\C-o\": complete").unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.to_vec()),
            "keys={keys:?}"
        );
    }
}

#[test]
fn quote_completion_hook_receives_completion_context_inside_quotes() {
    use std::cell::Cell;

    struct ContextQuoteHook {
        seen_quote_context: Cell<bool>,
    }

    impl Hooks for ContextQuoteHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line.as_slice(), b"cat \"alp");
            assert_eq!(request.context.point, b"cat \"alp".len());
            assert_eq!(request.context.word_start, 4);
            assert_eq!(request.context.word_end, b"cat \"alp".len());
            assert_eq!(request.context.word.as_slice(), b"alp");
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"alpha $file".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    ..Default::default()
                },
            })
        }

        fn quote_completion(
            &mut self,
            context: QuoteContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(context.value, b"alpha $file");
            assert_eq!(context.line, b"cat \"alp");
            assert_eq!(context.point, b"cat \"alp".len());
            assert_eq!(context.word_start, 4);
            assert_eq!(context.word_end, b"cat \"alp".len());
            assert_eq!(context.word, b"alp");
            assert_eq!(context.quote, Some('"'));
            assert_eq!(context.completion_type, CompletionType::Complete);
            assert!(context.quote_filename);
            self.seen_quote_context.set(true);
            Some(b"\"sush-quoted\"".to_vec())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"cat \"alp".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = ContextQuoteHook {
        seen_quote_context: Cell::new(false),
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("cat \"sush-quoted\" ".as_bytes().to_vec())
    );
    assert!(hooks.seen_quote_context.get());
}

#[test]
fn quote_completion_hook_keeps_midword_suffix_inside_quotes() {
    struct MidwordQuoteHook;

    impl Hooks for MidwordQuoteHook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"alpha".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    ..Default::default()
                },
            })
        }

        fn quote_completion(
            &mut self,
            context: QuoteContext<'_>,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(context.quote, Some('"'));
            Some(b"\"alpha\"".to_vec())
        }
    }

    for command in ["complete", "menu-complete"] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
            b"cat \"alTAIL\"\x02\x02\x02\x02\x02\x0f\r".to_vec(),
        )]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str(&format!("\"\\C-o\": {command}"))
            .unwrap();
        assert_eq!(
            line.read_line(Prompt::new("> "), &mut MidwordQuoteHook)
                .unwrap(),
            ReadlineResult::Line(b"cat \"alphaTAIL\"".to_vec()),
            "command={command}"
        );
    }
}

#[test]
fn quote_completion_hook_can_quote_unquoted_filename_completions() {
    struct LegacyQuoteHook;

    impl Hooks for LegacyQuoteHook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"alpha file".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    ..Default::default()
                },
            })
        }

        fn quote_completion(
            &mut self,
            context: QuoteContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(context.value, b"alpha file");
            assert_eq!(context.quote, None);
            assert!(context.quote_filename);
            Some(b"legacy-quoted".to_vec())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"alp".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = LegacyQuoteHook;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("legacy-quoted ".as_bytes().to_vec())
    );
}

#[test]
fn filename_hook_candidates_honor_directory_marking() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("alpha-dir")).unwrap();
    let replacement = format!("{}/alpha-dir", dir.path().display()).into_bytes();
    let word = format!("{}/alp", dir.path().display());

    for (suppress_append, append_character, mark_directories_off, suffix) in [
        (false, None, false, "/"),
        (false, None, true, ""),
        (true, None, false, "/"),
        (false, Some(':'), true, ""),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(word.as_bytes().to_vec()),
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut hooks = OptionCompletion {
            options: CompletionOptions {
                filenames: true,
                suppress_append,
                append_character,
                ..Default::default()
            },
            candidates: vec![CompletionCandidate::plain(replacement.clone())],
        };
        let mut line = Editor::new(Config::default(), terminal, History::new());
        let mut binding = "\"\\C-o\": complete".to_string();
        if mark_directories_off {
            binding.push_str("\nset mark-directories off");
        }
        line.load_inputrc_str(&binding).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(
                format!("{}/alpha-dir{suffix}", dir.path().display()).into_bytes()
            ),
            "suppress_append={suppress_append} append_character={append_character:?} mark_directories_off={mark_directories_off}"
        );
    }
}
