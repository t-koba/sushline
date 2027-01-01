use super::*;

#[test]
fn completion_picker_orders_candidates_per_sort_options() {
    struct Picker {
        seen: Option<Vec<Vec<u8>>>,
        line: Option<Vec<u8>>,
        point: Option<usize>,
        word: Option<Vec<u8>>,
        completion_type: Option<CompletionType>,
        nosort: bool,
        preserve_duplicates: bool,
    }

    impl Hooks for Picker {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: [b"ccc".as_slice(), b"aaa", b"bbb", b"aaa"]
                    .into_iter()
                    .map(|word| CompletionCandidate::plain(word.to_vec()))
                    .collect(),
                options: CompletionOptions {
                    nosort: self.nosort,
                    preserve_duplicates: self.preserve_duplicates,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }

        fn select_completion_candidate(
            &mut self,
            context: CompletionPickerContext<'_>,
            _editor: &mut readline::HookEditor<'_>,
        ) -> Option<usize> {
            self.seen = Some(
                context
                    .candidates
                    .iter()
                    .map(|candidate| candidate.replacement_bytes().to_vec())
                    .collect(),
            );
            self.line = Some(context.line.to_vec());
            self.point = Some(context.point);
            self.word = Some(context.word.to_vec());
            self.completion_type = Some(context.completion_type);
            None
        }
    }

    for (nosort, preserve_duplicates, expected) in [
        (
            false,
            false,
            vec![b"aaa".to_vec(), b"bbb".to_vec(), b"ccc".to_vec()],
        ),
        (
            true,
            true,
            vec![
                b"ccc".to_vec(),
                b"aaa".to_vec(),
                b"bbb".to_vec(),
                b"aaa".to_vec(),
            ],
        ),
    ] {
        let mut hooks = Picker {
            seen: None,
            line: None,
            point: None,
            word: None,
            completion_type: None,
            nosort,
            preserve_duplicates,
        };
        // Single common-prefix insertion would otherwise hide the finalized order;
        // returning `None` keeps the normal path while recording the context.
        let input = b"cmd ";
        assert_eq!(
            complete_line(input, &mut hooks),
            ReadlineResult::Line(input.to_vec()),
            "nosort={nosort} preserve_duplicates={preserve_duplicates}"
        );
        assert_eq!(
            hooks.seen,
            Some(expected),
            "nosort={nosort} preserve_duplicates={preserve_duplicates}"
        );
        assert_eq!(hooks.line.as_deref(), Some(b"cmd ".as_slice()));
        assert_eq!(hooks.point, Some(4));
        assert_eq!(hooks.word.as_deref(), Some(b"".as_slice()));
        assert_eq!(hooks.completion_type, Some(CompletionType::Complete));
    }
}

#[test]
fn completion_picker_edits_supersede_selection_prefix_and_listing() {
    struct Picker(Option<usize>);
    impl Hooks for Picker {
        fn complete(
            &mut self,
            request: CompletionRequest,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            listing_candidates().complete(request, editor)
        }
        fn select_completion_candidate(
            &mut self,
            context: CompletionPickerContext<'_>,
            editor: &mut readline::HookEditor<'_>,
        ) -> Option<usize> {
            editor.apply_edit(readline::Edit {
                point: Some(0),
                ..Default::default()
            });
            assert_eq!(editor.snapshot().point, context.point);
            assert_eq!(editor.snapshot().line, context.line);
            self.0
        }
        fn display_completion_matches(
            &mut self,
            _: CompletionDisplayContext<'_>,
            _: &mut readline::HookEditor<'_>,
        ) -> Option<String> {
            panic!("stale listing")
        }
    }
    for command in ["complete", "possible-completions"] {
        for index in [None, Some(0)] {
            let terminal =
                MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"cmd \x0f!\r".to_vec())]);
            assert_eq!(
                completion_line_with_inputrc_and_terminal(
                    &format!(r#""\C-o": {command}"#),
                    terminal,
                    &mut Picker(index)
                ),
                ReadlineResult::Line(b"!cmd ".to_vec())
            );
        }
    }
}

#[test]
fn completion_picker_edit_clears_retry_even_when_point_returns() {
    struct Picker(Vec<CompletionType>);
    impl Hooks for Picker {
        fn complete(
            &mut self,
            request: CompletionRequest,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0.push(request.context.completion_type);
            listing_candidates().complete(request, editor)
        }
        fn select_completion_candidate(
            &mut self,
            _: CompletionPickerContext<'_>,
            editor: &mut readline::HookEditor<'_>,
        ) -> Option<usize> {
            if self.0.len() == 2 {
                editor.apply_edit_group([0, 1].map(|point| readline::Edit {
                    point: Some(point),
                    ..Default::default()
                }));
            }
            None
        }
    }
    let mut picker = Picker(Vec::new());
    assert_eq!(
        complete_line(b"a\x0f\x0f", &mut picker),
        ReadlineResult::Line(b"a".to_vec())
    );
    assert_eq!(
        picker.0,
        [
            CompletionType::Complete,
            CompletionType::PossibleCompletions,
            CompletionType::Complete
        ]
    );
}

#[test]
fn completion_picker_selection_inserts_exact_final_replacement() {
    struct SelectSecond;

    impl Hooks for SelectSecond {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: [b"ccc".as_slice(), b"aaa", b"bbb"]
                    .into_iter()
                    .map(|word| CompletionCandidate::plain(word.to_vec()))
                    .collect(),
                ..CompletionResponse::default()
            })
        }

        fn select_completion_candidate(
            &mut self,
            context: CompletionPickerContext<'_>,
            editor: &mut readline::HookEditor<'_>,
        ) -> Option<usize> {
            editor.bind_api().apply_line("set bell-style none").unwrap();
            editor.ring_bell();
            assert_eq!(
                context
                    .candidates
                    .iter()
                    .map(|candidate| candidate.replacement_bytes().to_vec())
                    .collect::<Vec<_>>(),
                vec![b"aaa".to_vec(), b"bbb".to_vec(), b"ccc".to_vec()]
            );
            Some(2)
        }
    }

    // Sorted order is [aaa, bbb, ccc]; index 2 must insert exactly ccc plus the
    // normal trailing space, not the common prefix or another row.
    assert_eq!(
        complete_line(b"cmd ", &mut SelectSecond),
        ReadlineResult::Line(b"cmd ccc ".to_vec())
    );
}

#[test]
fn completion_picker_selection_for_list_operation_uses_normal_insertion() {
    struct SelectFirst;

    impl Hooks for SelectFirst {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: [b"bbb".as_slice(), b"aaa"]
                    .into_iter()
                    .map(|word| CompletionCandidate::plain(word.to_vec()))
                    .collect(),
                ..CompletionResponse::default()
            })
        }

        fn select_completion_candidate(
            &mut self,
            context: CompletionPickerContext<'_>,
            _editor: &mut readline::HookEditor<'_>,
        ) -> Option<usize> {
            assert_eq!(context.completion_type, CompletionType::PossibleCompletions);
            assert_eq!(
                context
                    .candidates
                    .iter()
                    .map(|candidate| candidate.replacement_bytes().to_vec())
                    .collect::<Vec<_>>(),
                vec![b"aaa".to_vec(), b"bbb".to_vec()]
            );
            Some(0)
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"cmd \x0f\r".to_vec())]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor
        .load_inputrc_str("\"\\C-o\": possible-completions")
        .unwrap();
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut SelectFirst).unwrap(),
        ReadlineResult::Line(b"cmd aaa ".to_vec())
    );
    assert!(
        !editor.terminal().out.contains("bbb"),
        "picker insertion must not list: {:?}",
        editor.terminal().out
    );
}

#[test]
fn completion_picker_insertion_uses_filename_quoting_and_quote_hooks() {
    struct QuotedPicker {
        quote_calls: usize,
    }

    impl Hooks for QuotedPicker {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: [b"zz top".as_slice(), b"aa top"]
                    .into_iter()
                    .map(|word| CompletionCandidate::plain(word.to_vec()))
                    .collect(),
                options: CompletionOptions {
                    filenames: true,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }

        fn select_completion_candidate(
            &mut self,
            context: CompletionPickerContext<'_>,
            _editor: &mut readline::HookEditor<'_>,
        ) -> Option<usize> {
            assert_eq!(
                context
                    .candidates
                    .iter()
                    .map(|candidate| candidate.replacement_bytes().to_vec())
                    .collect::<Vec<_>>(),
                vec![b"aa top".to_vec(), b"zz top".to_vec()]
            );
            Some(1)
        }

        fn quote_completion(
            &mut self,
            context: QuoteContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.quote_calls += 1;
            assert_eq!(context.value, b"zz top");
            Some(b"CUSTOM".to_vec())
        }
    }

    let mut hooks = QuotedPicker { quote_calls: 0 };
    assert_eq!(
        complete_line(b"cmd ", &mut hooks),
        ReadlineResult::Line(b"cmd CUSTOM ".to_vec())
    );
    assert_eq!(hooks.quote_calls, 1);

    struct FilenamePicker;

    impl Hooks for FilenamePicker {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: [b"zz top".as_slice(), b"aa top"]
                    .into_iter()
                    .map(|word| CompletionCandidate::plain(word.to_vec()))
                    .collect(),
                options: CompletionOptions {
                    filenames: true,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }

        fn select_completion_candidate(
            &mut self,
            _context: CompletionPickerContext<'_>,
            _editor: &mut readline::HookEditor<'_>,
        ) -> Option<usize> {
            Some(1)
        }
    }

    // Without a quote-hook override the normal filename quoting still runs.
    assert_eq!(
        complete_line(b"cmd ", &mut FilenamePicker),
        ReadlineResult::Line(b"cmd zz\\ top ".to_vec())
    );
}

#[test]
fn completion_picker_none_keeps_display_hook_override() {
    struct DisplayOnlyPicker {
        picker_calls: usize,
        display_calls: usize,
    }

    impl Hooks for DisplayOnlyPicker {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: [b"bbb".as_slice(), b"aaa"]
                    .into_iter()
                    .map(|word| CompletionCandidate::plain(word.to_vec()))
                    .collect(),
                ..CompletionResponse::default()
            })
        }

        fn select_completion_candidate(
            &mut self,
            _context: CompletionPickerContext<'_>,
            _editor: &mut readline::HookEditor<'_>,
        ) -> Option<usize> {
            self.picker_calls += 1;
            None
        }

        fn display_completion_matches(
            &mut self,
            _context: CompletionDisplayContext<'_>,
            _editor: &mut readline::HookEditor<'_>,
        ) -> Option<String> {
            self.display_calls += 1;
            Some("Custom matches\r\nPick one".to_string())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"cmd \x0f\r".to_vec())]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor
        .load_inputrc_str("\"\\C-o\": possible-completions")
        .unwrap();
    let mut hooks = DisplayOnlyPicker {
        picker_calls: 0,
        display_calls: 0,
    };
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(b"cmd ".to_vec())
    );
    assert_eq!(hooks.picker_calls, 1);
    assert_eq!(hooks.display_calls, 1);
    assert!(
        editor
            .terminal()
            .out
            .contains("Custom matches\r\nPick one\r\n"),
        "{:?}",
        editor.terminal().out
    );
}

#[test]
fn completion_picker_invalid_index_rings_bell_without_inserting() {
    struct InvalidPicker {
        completion_type: CompletionType,
    }

    impl Hooks for InvalidPicker {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: [b"aaa".as_slice(), b"bbb"]
                    .into_iter()
                    .map(|word| CompletionCandidate::plain(word.to_vec()))
                    .collect(),
                ..CompletionResponse::default()
            })
        }

        fn select_completion_candidate(
            &mut self,
            context: CompletionPickerContext<'_>,
            _editor: &mut readline::HookEditor<'_>,
        ) -> Option<usize> {
            assert_eq!(context.completion_type, self.completion_type);
            Some(context.candidates.len())
        }
    }

    // Regular completion with no common prefix leaves the line unchanged; an
    // out-of-range index must ding and fall back there instead of inserting an
    // arbitrary row.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"cmd \x0f\r".to_vec())]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let mut hooks = InvalidPicker {
        completion_type: CompletionType::Complete,
    };
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(b"cmd ".to_vec())
    );
    assert!(
        editor.terminal().out.contains('\x07'),
        "{:?}",
        editor.terminal().out
    );

    // A list operation falls back to the normal listing after the bell.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"cmd \x0f\r".to_vec())]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor
        .load_inputrc_str("\"\\C-o\": possible-completions")
        .unwrap();
    let mut hooks = InvalidPicker {
        completion_type: CompletionType::PossibleCompletions,
    };
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(b"cmd ".to_vec())
    );
    let out = &editor.terminal().out;
    assert!(out.contains('\x07'), "{out:?}");
    assert!(out.contains("aaa"), "{out:?}");
    assert!(out.contains("bbb"), "{out:?}");
}

#[test]
fn completion_picker_sees_filtered_candidates_and_skips_display_only() {
    struct FilteredPicker {
        filter_saw: Option<Vec<Vec<u8>>>,
        picker_saw: Option<Vec<Vec<u8>>>,
    }

    impl Hooks for FilteredPicker {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: [b"bbb".as_slice(), b"aaa", b"ccc", b"aaa"]
                    .into_iter()
                    .map(|word| CompletionCandidate::plain(word.to_vec()))
                    .collect(),
                ..CompletionResponse::default()
            })
        }

        fn filter_completion_candidates(
            &mut self,
            _context: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            self.filter_saw = Some(
                candidates
                    .iter()
                    .map(|candidate| candidate.replacement_bytes().to_vec())
                    .collect(),
            );
            candidates.retain(|candidate| candidate.replacement_bytes() != b"bbb");
        }

        fn select_completion_candidate(
            &mut self,
            context: CompletionPickerContext<'_>,
            _editor: &mut readline::HookEditor<'_>,
        ) -> Option<usize> {
            self.picker_saw = Some(
                context
                    .candidates
                    .iter()
                    .map(|candidate| candidate.replacement_bytes().to_vec())
                    .collect(),
            );
            None
        }
    }

    let mut hooks = FilteredPicker {
        filter_saw: None,
        picker_saw: None,
    };
    assert_eq!(
        complete_line(b"cmd ", &mut hooks),
        ReadlineResult::Line(b"cmd ".to_vec())
    );
    // Filter sees the provider order including duplicates, picker sees the
    // filtered, sorted, and deduplicated order.
    assert_eq!(
        hooks.filter_saw,
        Some(vec![
            b"bbb".to_vec(),
            b"aaa".to_vec(),
            b"ccc".to_vec(),
            b"aaa".to_vec()
        ])
    );
    assert_eq!(
        hooks.picker_saw,
        Some(vec![b"aaa".to_vec(), b"ccc".to_vec()])
    );

    struct DisplayOnlySkip {
        picker_calls: usize,
    }

    impl Hooks for DisplayOnlySkip {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: [b"bbb".as_slice(), b"aaa"]
                    .into_iter()
                    .map(|word| CompletionCandidate::plain(word.to_vec()))
                    .collect(),
                options: CompletionOptions {
                    action: Some(CompletionAction::DisplayOnly),
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }

        fn select_completion_candidate(
            &mut self,
            _context: CompletionPickerContext<'_>,
            _editor: &mut readline::HookEditor<'_>,
        ) -> Option<usize> {
            self.picker_calls += 1;
            Some(0)
        }
    }

    // A DisplayOnly response must not consult the picker or insert.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"cmd \x0f\r".to_vec())]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor
        .load_inputrc_str("\"\\C-o\": possible-completions")
        .unwrap();
    let mut hooks = DisplayOnlySkip { picker_calls: 0 };
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(b"cmd ".to_vec())
    );
    assert_eq!(hooks.picker_calls, 0);
}

#[test]
fn completion_generation_edits_consume_generation_before_fallback_and_filtering() {
    struct Provider;
    impl Hooks for Provider {
        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            scope: CompletionWordScope,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(scope, CompletionWordScope::Application);
            assert_eq!(editor.snapshot().line, context.line);
            if context.line.is_empty() {
                editor.insert_text(b"a");
                return Some(b"stale".to_vec());
            }
            None
        }
        fn rewrite_completion_word(
            &mut self,
            context: &CompletionContext,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(editor.snapshot().line, context.line);
            if context.word == b"a" {
                editor.insert_text(b"b");
                return Some(b"stale".to_vec());
            }
            None
        }
        fn complete(
            &mut self,
            request: CompletionRequest,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(editor.snapshot().line, request.context.line);
            match request.context.word.as_slice() {
                b"ab" => {
                    editor.insert_text(b"c");
                    None
                }
                b"abc" => None,
                b"abcd" => Some(CompletionResponse {
                    options: CompletionOptions {
                        bashdefault: true,
                        default: true,
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                _ => panic!("unexpected completion"),
            }
        }
        fn default_complete(
            &mut self,
            request: &CompletionRequest,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            match request.context.word.as_slice() {
                b"abc" => {
                    editor.insert_text(b"d");
                    listing_candidates().complete(request.clone(), editor)
                }
                b"abcd" => {
                    editor.insert_text(b"e");
                    None
                }
                _ => panic!("stale default"),
            }
        }
        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            _: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            panic!("stale filter")
        }
    }
    for command in [
        "complete",
        "possible-completions",
        "menu-complete",
        "complete-into-braces",
        "export-completions",
    ] {
        assert_eq!(
            completion_line(b"\x0f\x0f\x0f\x0f", command, &mut Provider),
            ReadlineResult::Line(b"abcde".to_vec()),
            "{command}"
        );
    }
}

#[test]
fn filename_dequote_edits_cancel_fallback_and_plusdirs_even_for_export() {
    struct Provider(bool);
    impl Hooks for Provider {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            let mut response = CompletionResponse::default();
            if self.0 {
                response
                    .candidates
                    .push(CompletionCandidate::plain(b"stale".to_vec()));
                response.options.plusdirs = true;
            } else {
                response.options.dirnames = true;
            }
            Some(response)
        }
        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            scope: CompletionWordScope,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            if scope == CompletionWordScope::Filename {
                assert_eq!(context.word, b"mat");
                assert_eq!(editor.snapshot().line, context.line);
                editor.insert_text(b"ch");
            }
            None
        }
        fn rewrite_filename_lookup_word(
            &mut self,
            _: &[u8],
            _: Option<char>,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            panic!("stale lookup")
        }
        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            _: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            panic!("stale filter")
        }
    }
    for plusdirs in [false, true] {
        for command in ["complete", "export-completions"] {
            assert_eq!(
                completion_line(b"'prefix'x'mat", command, &mut Provider(plusdirs)),
                ReadlineResult::Line(b"'prefix'x'match".to_vec())
            );
        }
    }
}

#[test]
fn completion_generation_feedback_and_configuration_preserve_fallback_and_insertion() {
    struct Provider;
    impl Hooks for Provider {
        fn rewrite_completion_word(
            &mut self,
            _: &CompletionContext,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            editor.ring_bell();
            Some(b"ab".to_vec())
        }
        fn complete(
            &mut self,
            request: CompletionRequest,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.word, b"ab");
            editor
                .bind_api()
                .apply_line(r#""x": beginning-of-line"#)
                .unwrap();
            None
        }
        fn default_complete(
            &mut self,
            _: &CompletionRequest,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            editor.ring_bell();
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::plain(b"abc".to_vec())],
                ..Default::default()
            })
        }
    }
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"a\tx!\r".to_vec())]);
    assert_eq!(
        completion_line_with_inputrc_and_terminal("", terminal, &mut Provider),
        ReadlineResult::Line(b"!abc ".to_vec())
    );
}

#[test]
fn completion_filter_edits_discard_matches_but_feedback_preserves_insertion() {
    struct Filter(bool);
    impl Hooks for Filter {
        fn complete(
            &mut self,
            request: CompletionRequest,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            listing_candidates().complete(request, editor)
        }

        fn filter_completion_candidates(
            &mut self,
            context: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            editor: &mut HookEditor<'_>,
        ) {
            assert_eq!(editor.snapshot().line, context.line);
            candidates.truncate(1);
            editor.ring_bell();
            if self.0 {
                editor.apply_edit(readline::Edit {
                    point: Some(0),
                    ..Default::default()
                });
            }
        }
    }
    for (command, edit, expected) in [
        ("complete", false, "az !"),
        ("menu-complete", true, "!a"),
        ("export-completions", true, "!a"),
    ] {
        let terminal =
            MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"a\x0f!\r".to_vec())]);
        let mut editor = Editor::new(
            Config {
                inputrc_path: readline::InputrcPath::Disabled,
                ..Config::default()
            },
            terminal,
            History::new(),
        );
        editor
            .load_inputrc_str(&format!(r#""\C-o": {command}"#))
            .unwrap();
        let result = editor
            .read_line(Prompt::new(""), &mut Filter(edit))
            .unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.as_bytes().to_vec()));
        let output = &editor.terminal().out;
        assert_eq!(output.matches('\x07').count(), 1);
        assert!(!edit || !output.contains("az"), "{output:?}");
    }
}

#[test]
fn completion_word_break_is_quoted_probe_edit_applies_once() {
    struct ProbeEdits {
        calls: usize,
        completed: bool,
    }

    impl Hooks for ProbeEdits {
        fn completion_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b" ".to_vec())
        }

        fn completion_word_break_is_quoted(
            &mut self,
            _line: &[u8],
            _byte_index: usize,
            editor: &mut HookEditor<'_>,
        ) -> bool {
            self.calls += 1;
            editor.insert_text(b"X");
            true
        }

        fn complete(
            &mut self,
            _request: CompletionRequest,
            _editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.completed = true;
            Some(CompletionResponse::default())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a b c".to_vec()),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = ProbeEdits {
        calls: 0,
        completed: false,
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(b"a b cX".to_vec()),
        "each quoted-break probe must replay in its own batch so the first edit stops the scan"
    );
    assert_eq!(
        hooks.calls, 1,
        "a replayed edit must stop further quoted-break probes"
    );
    assert!(
        !hooks.completed,
        "a probe edit must cancel completion before the provider runs"
    );
}

#[test]
fn prune_completion_candidates_runs_after_dedup_leaving_single_match() {
    struct PruneAfterDedup {
        seen: usize,
        context_word: Vec<u8>,
    }

    impl Hooks for PruneAfterDedup {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                ..Default::default()
            })
        }

        fn prune_completion_candidates(
            &mut self,
            context: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            self.seen = candidates.len();
            self.context_word = context.word.clone();
            candidates.retain(|candidate| candidate.replacement_bytes() != b"alpha");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"alp\x0f\r".to_vec())]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let mut hooks = PruneAfterDedup {
        seen: 0,
        context_word: Vec::new(),
    };
    let result = editor.read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alpine ".to_vec()));
    assert_eq!(hooks.seen, 2, "prune must see the deduplicated list");
    assert_eq!(hooks.context_word, b"alp");
    assert!(
        !editor.terminal().out.contains("alpha"),
        "pruned candidate must not be listed: {:?}",
        editor.terminal().out
    );
}

#[test]
fn prune_completion_candidates_sees_duplicates_with_preserve_duplicates() {
    struct PruneDuplicates {
        seen: usize,
    }

    impl Hooks for PruneDuplicates {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                options: CompletionOptions {
                    preserve_duplicates: true,
                    ..Default::default()
                },
                ..Default::default()
            })
        }

        fn prune_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            self.seen = candidates.len();
            if let Some(position) = candidates
                .iter()
                .position(|candidate| candidate.replacement_bytes() == b"alpha")
            {
                candidates.remove(position);
            }
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"alp\x0f\r".to_vec())]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor
        .load_inputrc_str("\"\\C-o\": possible-completions")
        .unwrap();
    let mut hooks = PruneDuplicates { seen: 0 };
    let result = editor.read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alp".to_vec()));
    assert_eq!(hooks.seen, 3, "duplicates must be retained for pruning");
    let output = editor.terminal().out.clone();
    assert!(
        output.contains("alpha"),
        "one alpha must remain: {output:?}"
    );
    assert!(output.contains("alpine"), "alpine must remain: {output:?}");
    assert_eq!(
        output.matches("alpha").count(),
        1,
        "exactly one alpha must remain: {output:?}"
    );
}

#[test]
fn prune_completion_candidates_removing_all_yields_no_match() {
    struct PruneAll {
        called: bool,
    }

    impl Hooks for PruneAll {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                ..Default::default()
            })
        }

        fn prune_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            self.called = true;
            candidates.clear();
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"alp\x0f\r".to_vec())]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let mut hooks = PruneAll { called: false };
    let result = editor.read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alp".to_vec()));
    assert!(hooks.called, "prune hook must run");
    assert!(
        !editor.terminal().out.contains("alpine"),
        "nothing may be inserted or listed: {:?}",
        editor.terminal().out
    );
}

#[test]
fn prune_completion_candidates_edit_discards_response() {
    struct PruneEdit;

    impl Hooks for PruneEdit {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::plain(b"alpine".to_vec())],
                ..Default::default()
            })
        }

        fn prune_completion_candidates(
            &mut self,
            _: &CompletionContext,
            _: &mut Vec<CompletionCandidate>,
            editor: &mut HookEditor<'_>,
        ) {
            editor.insert_text(b"!");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"alp\x0f\r".to_vec())]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = editor.read_line(Prompt::new(""), &mut PruneEdit).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alp!".to_vec()));
    assert!(
        !editor.terminal().out.contains("alpine"),
        "a prune edit must discard the response: {:?}",
        editor.terminal().out
    );
}

#[test]
fn prune_completion_candidates_applies_to_export() {
    struct PruneForExport;

    impl Hooks for PruneForExport {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                ..Default::default()
            })
        }

        fn prune_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            candidates.retain(|candidate| candidate.replacement_bytes() != b"alpha");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"alp\x0f\r".to_vec())]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor
        .load_inputrc_str("\"\\C-o\": export-completions")
        .unwrap();
    let mut hooks = PruneForExport;
    let result = editor.read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alp".to_vec()));
    let out = editor.terminal().out.clone();
    assert!(
        out.contains("\n1\nalp\n0:3\nalpine\n"),
        "export must contain only the unpruned row: {out:?}"
    );
    assert!(
        !out.contains("alpha"),
        "pruned candidate must not be exported: {out:?}"
    );
}

#[test]
fn prune_completion_candidates_recomputes_export_prefix() {
    struct PruneToBeta;

    impl Hooks for PruneToBeta {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                    CompletionCandidate::plain(b"beta".to_vec()),
                    CompletionCandidate::plain(b"betel".to_vec()),
                ],
                ..Default::default()
            })
        }

        fn prune_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            candidates.retain(|candidate| candidate.replacement_bytes().starts_with(b"bet"));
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
    editor
        .load_inputrc_str("\"\\C-o\": export-completions")
        .unwrap();
    let mut hooks = PruneToBeta;
    let result = editor.read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(Vec::new()));
    let out = editor.terminal().out.clone();
    assert!(
        out.contains("\n3\n\n0:0\nbet\nbeta\nbetel\n"),
        "export prefix row must describe the pruned candidates: {out:?}"
    );
    assert!(
        !out.contains("alpha"),
        "pruned rows must not export: {out:?}"
    );
}
