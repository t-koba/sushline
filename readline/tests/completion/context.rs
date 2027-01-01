use super::*;

#[test]
fn completion_context_exposes_editor_quote_metadata() {
    struct Capture(Option<CompletionContext>);

    impl Hooks for Capture {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0 = Some(request.context);
            Some(CompletionResponse::default())
        }
    }

    for (input, quote, found) in [
        (b"echo plain".as_slice(), None, false),
        (b"echo 'open", Some('\''), true),
        (b"echo \"open", Some('"'), true),
        (b"echo 'closed'", None, true),
        (br"echo escaped\'quote", None, false),
        (b"echo $'ansi", Some('\''), true),
        (b"echo 'first''again", Some('\''), true),
        (b"echo before'after", None, true),
    ] {
        let mut hooks = Capture(None);
        assert_eq!(
            complete_line(input, &mut hooks),
            ReadlineResult::Line(input.to_vec())
        );
        let context = hooks.0.expect("completion request");
        assert_eq!(context.quote_character, quote, "input: {input:?}");
        assert_eq!(context.found_quote, found, "input: {input:?}");
    }
}

#[test]
fn completion_context_reports_readline_operation_metadata() {
    struct Capture(Vec<CompletionContext>);

    impl Hooks for Capture {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0.push(request.context);
            Some(CompletionResponse::default())
        }
    }

    let capture = |inputrc: &str, input: &[u8]| {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(input.to_vec())]);
        let mut hooks = Capture(Vec::new());
        let _ = completion_line_with_inputrc_and_terminal(inputrc, terminal, &mut hooks);
        hooks.0
    };
    let metadata = |context: &CompletionContext| {
        (
            context.readline.completion_type,
            context.readline.invoking_key,
        )
    };

    let complete = capture("\"\\C-o\": complete", b"echo x\x0f\r");
    assert_eq!(complete.len(), 1);
    assert_eq!(metadata(&complete[0]), (b'\t' as i32, 0x0f));
    assert_eq!(complete[0].key, b"\x0f");
    assert_eq!(complete[0].completion_type, CompletionType::Complete);

    for (ambiguous, unmodified, expected) in [
        (false, false, b'\t'),
        (true, false, b'!'),
        (false, true, b'@'),
        (true, true, b'!'),
    ] {
        let inputrc = format!(
            "set show-all-if-ambiguous {}\nset show-all-if-unmodified {}\n\"\\C-o\": complete",
            if ambiguous { "on" } else { "off" },
            if unmodified { "on" } else { "off" },
        );
        let contexts = capture(&inputrc, b"echo x\x0f\r");
        assert_eq!(metadata(&contexts[0]), (expected as i32, 0x0f));
    }

    for (command, type_code, initial_key) in [
        ("export-completions", b'$' as i32, 0),
        ("menu-complete", b'%' as i32, 0),
        ("menu-complete-backward", b'%' as i32, 0),
        ("old-menu-complete", b'%' as i32, 0x0f),
    ] {
        let contexts = capture(&format!("\"\\C-o\": {command}"), b"echo x\x0f\r");
        assert_eq!(
            metadata(&contexts[0]),
            (type_code, initial_key),
            "{command}"
        );
        assert_eq!(contexts[0].key, b"\x0f", "{command}");
    }

    for command in [
        "export-completions",
        "menu-complete",
        "menu-complete-backward",
        "old-menu-complete",
    ] {
        let contexts = capture(&format!("\"\\C-o\": {command}"), b"echo x\t\x0f\r");
        assert_eq!(contexts.len(), 2, "{command}");
        assert_eq!(metadata(&contexts[0]), (b'\t' as i32, b'\t' as i32));
        let expected_type = if command == "export-completions" {
            b'$'
        } else {
            b'%'
        };
        let expected_key = if command == "old-menu-complete" {
            0x0f
        } else {
            b'\t' as i32
        };
        assert_eq!(
            metadata(&contexts[1]),
            (expected_type as i32, expected_key),
            "{command}"
        );
        assert_eq!(contexts[1].key, b"\x0f", "{command}");
    }

    let repeated = capture("\"\\C-o\": complete", b"echo x\x0f\x0f\r");
    assert_eq!(repeated.len(), 2);
    assert_eq!(metadata(&repeated[0]), (b'\t' as i32, 0x0f));
    assert_eq!(metadata(&repeated[1]), (b'?' as i32, 0x0f));
    assert_eq!(
        repeated[1].completion_type,
        CompletionType::PossibleCompletions
    );
}

#[test]
fn completion_invoking_key_persists_across_line_reads() {
    struct Capture(Vec<CompletionContext>);

    impl Hooks for Capture {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0.push(request.context);
            Some(CompletionResponse::default())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        b"first\t\rsecond\x0f\r".to_vec(),
    )]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .load_inputrc_str("\"\\C-o\": export-completions")
        .unwrap();
    let mut hooks = Capture(Vec::new());

    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(b"first".to_vec())
    );
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(b"second".to_vec())
    );
    assert_eq!(hooks.0.len(), 2);
    assert_eq!(
        (
            hooks.0[0].readline.completion_type,
            hooks.0[0].readline.invoking_key,
        ),
        (b'\t' as i32, b'\t' as i32)
    );
    assert_eq!(
        (
            hooks.0[1].readline.completion_type,
            hooks.0[1].readline.invoking_key,
        ),
        (b'$' as i32, b'\t' as i32)
    );
}

#[cfg(unix)]
#[test]
fn builtin_filename_completion_matches_ansi_c_prefix_with_ordinary_quotes() {
    let directory = tempfile::tempdir_in(".").unwrap();
    std::fs::write(directory.path().join("safe\\x20tail"), b"").unwrap();
    let prefix = directory.path().join("safe\\x20");
    let input = format!("echo $'{}", prefix.display()).into_bytes();
    let inputrc = "\"\\C-o\": complete-filename";
    let mut hooks = ();
    assert_eq!(
        completion_line_with_inputrc(&input, inputrc, &mut hooks),
        ReadlineResult::Line(
            format!(
                "echo '{}tail' ",
                directory.path().join("safe\\x20").display()
            )
            .into_bytes()
        )
    );
}
#[test]
fn completion_quote_delimiters_select_word_without_changing_shell_dequoting() {
    #[derive(Default)]
    struct Capture<'a> {
        delimiters: Option<&'a [u8]>,
        context: Option<CompletionContext>,
    }

    impl Hooks for Capture<'_> {
        fn completion_quote_characters(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            self.delimiters.map(<[u8]>::to_vec)
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.context = Some(request.context);
            Some(CompletionResponse::default())
        }
    }

    for (input, delimiters, start, word, quote) in [
        (
            b"run ^two words^".as_slice(),
            Some(b"^".as_slice()),
            4,
            b"^two words^".as_slice(),
            None,
        ),
        (b"run ^two words^", None, 9, b"words^", None),
        (b"run ^two words^ next", Some(b"^"), 16, b"next", None),
        (
            b"run \xfftwo words",
            Some(b"\xff"),
            4,
            b"\xfftwo words",
            None,
        ),
        (b"run 'two words", None, 4, b"two words", Some('\'')),
        (b"run 'two words", Some(b""), 9, b"words", None),
        (b"run 'one", Some(b"^"), 4, b"one", Some('\'')),
    ] {
        let mut hooks = Capture {
            delimiters,
            ..Capture::default()
        };
        assert_eq!(
            complete_line(input, &mut hooks),
            ReadlineResult::Line(input.to_vec())
        );
        let context = hooks.context.expect("completion request");
        assert_eq!(
            (context.word_start, context.word_end),
            (start, input.len()),
            "{input:?}"
        );
        assert_eq!(context.word, word, "{input:?}");
        assert_eq!(context.quote_character, quote, "{input:?}");
        assert_eq!(context.found_quote, quote.is_some(), "{input:?}");
    }
}

#[test]
fn completion_retains_only_the_immediately_preceding_configured_break() {
    struct Capture<'a> {
        breaks: &'a [u8],
        prefixes: Option<&'a [u8]>,
        context: Option<CompletionContext>,
    }

    impl Hooks for Capture<'_> {
        fn completion_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(self.breaks.to_vec())
        }

        fn completion_quote_characters(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(Vec::new())
        }

        fn completion_special_prefixes(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            self.prefixes.map(<[u8]>::to_vec)
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            let mut replacement = request.context.word.clone();
            replacement.push(b'b');
            self.context = Some(request.context);
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::plain(replacement)],
                options: CompletionOptions {
                    suppress_append: true,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }
    }

    for (input, breaks, prefixes, start, word) in [
        (
            b"run x:@a".as_slice(),
            b" :@".as_slice(),
            None,
            7,
            b"a".as_slice(),
        ),
        (b"run x:@a", b" :@", Some(b":@".as_slice()), 6, b"@a"),
        (b"run x:@a", b" :", Some(b"@"), 6, b"@a"),
        (b"run x:@ a", b" :@", Some(b":@"), 8, b"a"),
        (b"run x'a", b" '", Some(b"'"), 5, b"'a"),
        (b"run x:\xffa", b" :\xff", Some(b"\xff"), 6, b"\xffa"),
    ] {
        let mut hooks = Capture {
            breaks,
            prefixes,
            context: None,
        };
        assert_eq!(
            complete_line(input, &mut hooks),
            ReadlineResult::Line([input, b"b"].concat())
        );
        let context = hooks.context.expect("completion request");
        assert_eq!(
            (context.word_start, context.word_end),
            (start, input.len()),
            "{input:?}"
        );
        assert_eq!(context.word, word, "{input:?}");
        assert_eq!(
            (context.quote_character, context.found_quote),
            (None, false)
        );
    }
}

#[test]
fn filename_quote_bytes_extend_unquoted_completions_when_quoting_is_desired() {
    struct FilenameQuotes {
        extra: bool,
        options: CompletionOptions,
        override_quoting: bool,
    }

    impl Hooks for FilenameQuotes {
        fn filename_quote_characters(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            self.extra.then(|| b"#:\xff".to_vec())
        }

        fn quote_completion(
            &mut self,
            _context: QuoteContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.override_quoting.then(|| b"custom\xff".to_vec())
        }

        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::plain(b"#a:\xff b".to_vec())],
                options: self.options.clone(),
                ..CompletionResponse::default()
            })
        }
    }

    for (input, extra, filenames, noquote, fullquote, override_quoting, expected) in [
        (
            b"a".as_slice(),
            false,
            true,
            false,
            false,
            false,
            b"\\#a:\xff\\ b".as_slice(),
        ),
        (b"a", true, true, false, false, false, b"\\#a\\:\\\xff\\ b"),
        (b"a", true, true, true, false, false, b"#a:\xff b"),
        (b"a", true, true, true, true, false, b"\\#a\\:\\\xff\\ b"),
        (b"a", true, false, false, true, false, b"\\#a\\:\\\xff\\ b"),
        (b"a", true, false, true, true, false, b"\\#a\\:\\\xff\\ b"),
        (b"a", true, true, false, false, true, b"custom\xff"),
        (b"'a", true, true, false, false, false, b"'#a:\xff b'"),
    ] {
        let mut hooks = FilenameQuotes {
            extra,
            options: CompletionOptions {
                filenames,
                noquote,
                fullquote,
                suppress_append: true,
                ..CompletionOptions::default()
            },
            override_quoting,
        };
        assert_eq!(
            complete_line(input, &mut hooks),
            ReadlineResult::Line(expected.to_vec())
        );
    }
}

#[test]
fn completion_response_common_prefix_override_controls_lcd() {
    struct Override(Option<Vec<u8>>);

    impl Hooks for Override {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alphabet".to_vec()),
                ],
                common_prefix: self.0.clone(),
                options: CompletionOptions::default(),
            })
        }
    }

    for (prefix, expected) in [
        (None, b"alpha".as_slice()),
        (Some(b"al".to_vec()), b"al".as_slice()),
        (Some(Vec::new()), b"a".as_slice()),
        (Some(b"not-a-prefix".to_vec()), b"alpha".as_slice()),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"a\x0f\r".to_vec())]);
        let config = Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        };
        let mut editor = Editor::new(config, terminal, History::new());
        editor.load_inputrc_str(r#""\C-o": complete"#).unwrap();

        assert_eq!(
            editor
                .read_line(Prompt::new(""), &mut Override(prefix.clone()))
                .unwrap(),
            ReadlineResult::Line(expected.to_vec()),
            "override: {prefix:?}"
        );
    }
}

#[test]
fn completion_response_common_prefix_override_controls_brace_completion() {
    struct Override;

    impl Hooks for Override {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alpha".to_vec()),
                    CompletionCandidate::plain(b"alphabet".to_vec()),
                ],
                common_prefix: Some(b"al".to_vec()),
                options: CompletionOptions::default(),
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"a\x0f\r".to_vec())]);
    let mut editor = Editor::new(Config::default(), terminal, History::new());
    editor
        .load_inputrc_str(r#""\C-o": complete-into-braces"#)
        .unwrap();

    assert_eq!(
        editor.read_line(Prompt::new(""), &mut Override).unwrap(),
        ReadlineResult::Line(b"al{pha,phabet} ".to_vec())
    );
}

#[test]
fn completion_response_common_prefix_override_controls_list_abbreviation() {
    struct Override;

    impl Hooks for Override {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![
                    CompletionCandidate::plain(b"alphabet".to_vec()),
                    CompletionCandidate::plain(b"alpine".to_vec()),
                ],
                common_prefix: Some(b"a".to_vec()),
                options: CompletionOptions::default(),
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f\r".to_vec())]);
    let mut editor = Editor::new(Config::default(), terminal, History::new());
    editor
        .load_inputrc_str("\"\\C-o\": possible-completions\nset completion-prefix-display-length 1")
        .unwrap();
    let _ = editor.read_line(Prompt::new(""), &mut Override).unwrap();

    let output = &editor.terminal().out;
    assert!(output.contains("alphabet"), "{output:?}");
    assert!(output.contains("alpine"), "{output:?}");
    assert!(!output.contains("...habet"), "{output:?}");
    assert!(!output.contains("...ine"), "{output:?}");
}

#[test]
fn application_can_keep_a_raw_quoted_break_inside_completion_word() {
    struct Capture(Option<CompletionContext>);

    impl Hooks for Capture {
        fn completion_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b" ".to_vec())
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0 = Some(request.context);
            Some(CompletionResponse::default())
        }
    }

    struct CaretCapture(Option<CompletionContext>);

    impl Hooks for CaretCapture {
        fn completion_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b" ".to_vec())
        }

        fn completion_word_break_is_quoted(
            &mut self,
            line: &[u8],
            byte_index: usize,
            _editor: &mut HookEditor<'_>,
        ) -> bool {
            assert_eq!(line.get(byte_index), Some(&b' '));
            byte_index > 0 && line[byte_index - 1] == b'^'
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0 = Some(request.context);
            Some(CompletionResponse::default())
        }
    }

    let input = b"run pre\xff^ fix";
    let mut default_hook = Capture(None);
    assert_eq!(
        complete_line(input, &mut default_hook),
        ReadlineResult::Line(input.to_vec())
    );
    let default_context = default_hook.0.expect("completion request");
    assert_eq!(default_context.word_start, 10);
    assert_eq!(default_context.word, b"fix");

    let mut caret_hook = CaretCapture(None);
    assert_eq!(
        complete_line(input, &mut caret_hook),
        ReadlineResult::Line(input.to_vec())
    );
    let caret_context = caret_hook.0.expect("completion request");
    assert_eq!(caret_context.word_start, 4);
    assert_eq!(caret_context.word, b"pre\xff^ fix");
}

#[test]
fn application_quote_state_supplies_raw_byte_ranges_and_metadata() {
    struct Capture {
        context: Option<CompletionContext>,
        legacy_break_queries: usize,
        quote_calls: usize,
    }

    impl Hooks for Capture {
        fn completion_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b" ".to_vec())
        }

        fn completion_quote_characters(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(Vec::new())
        }

        fn completion_quote_state(
            &mut self,
            line: &[u8],
            point: usize,
            _editor: &mut HookEditor<'_>,
        ) -> Option<CompletionQuoteState> {
            assert_eq!(line, b"run pre\xff fix");
            assert_eq!(point, line.len());
            Some(CompletionQuoteState::new(
                std::iter::once(8..9).collect(),
                Some('^'),
                true,
            ))
        }

        fn completion_word_break_is_quoted(
            &mut self,
            _line: &[u8],
            _byte_index: usize,
            _editor: &mut HookEditor<'_>,
        ) -> bool {
            self.legacy_break_queries += 1;
            false
        }

        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            scope: CompletionWordScope,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(scope, CompletionWordScope::Application);
            assert_eq!(
                context.quoted_ranges,
                std::iter::once(8..9).collect::<Vec<_>>()
            );
            assert_eq!(context.quote_character, Some('^'));
            assert!(context.found_quote);
            None
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.context = Some(request.context);
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::plain(b"pre\xff fix-X".to_vec())],
                options: CompletionOptions {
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
            self.quote_calls += 1;
            assert_eq!(context.quote, Some('^'));
            assert_eq!(context.word, b"pre\xff fix");
            Some(context.value.to_vec())
        }
    }

    let input = b"run pre\xff fix";
    let mut hooks = Capture {
        context: None,
        legacy_break_queries: 0,
        quote_calls: 0,
    };
    assert_eq!(
        complete_line(input, &mut hooks),
        ReadlineResult::Line(b"run pre\xff fix-X".to_vec())
    );
    let context = hooks.context.expect("completion request");
    assert_eq!((context.word_start, context.word_end), (4, input.len()));
    assert_eq!(context.word, b"pre\xff fix");
    assert_eq!(context.quote_character, Some('^'));
    assert!(context.found_quote);
    assert_eq!(
        context.quoted_ranges,
        std::iter::once(8..9).collect::<Vec<_>>()
    );
    assert_eq!(hooks.legacy_break_queries, 0);
    assert_eq!(hooks.quote_calls, 1);
}

#[test]
fn application_quote_metadata_survives_builtin_filename_fallback() {
    let dir = tempfile::tempdir().expect("completion fixture directory");
    std::fs::write(dir.path().join("match-file"), "").expect("write completion fixture");
    let input = format!("probe '{}/match", dir.path().display());

    struct Capture {
        context: Option<CompletionContext>,
        quote_calls: usize,
    }

    impl Hooks for Capture {
        fn completion_quote_state(
            &mut self,
            _line: &[u8],
            _point: usize,
            _editor: &mut HookEditor<'_>,
        ) -> Option<CompletionQuoteState> {
            Some(CompletionQuoteState::new(Vec::new(), Some('^'), true))
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.context = Some(request.context);
            Some(CompletionResponse {
                options: CompletionOptions {
                    default: true,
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
            self.quote_calls += 1;
            assert_eq!(context.quote, Some('^'));
            Some(context.value.to_vec())
        }
    }

    let mut hooks = Capture {
        context: None,
        quote_calls: 0,
    };
    assert_eq!(
        complete_line(input.as_bytes(), &mut hooks),
        ReadlineResult::Line(format!("probe {}/match-file", dir.path().display()).into_bytes())
    );
    let context = hooks.context.expect("completion request");
    assert_eq!(context.quote_character, Some('^'));
    assert!(context.found_quote);
    assert!(context.quoted_ranges.is_empty());
    assert_eq!(hooks.quote_calls, 1);
}

#[test]
fn invalid_application_quote_state_falls_back_to_existing_parser_and_break_hook() {
    struct Capture {
        context: Option<CompletionContext>,
        legacy_break_queries: usize,
    }

    impl Hooks for Capture {
        fn completion_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b" ".to_vec())
        }

        fn completion_quote_characters(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(Vec::new())
        }

        fn completion_quote_state(
            &mut self,
            line: &[u8],
            _point: usize,
            _editor: &mut HookEditor<'_>,
        ) -> Option<CompletionQuoteState> {
            Some(CompletionQuoteState::new(
                std::iter::once(line.len()..line.len() + 1).collect(),
                Some('^'),
                true,
            ))
        }

        fn completion_word_break_is_quoted(
            &mut self,
            line: &[u8],
            byte_index: usize,
            _editor: &mut HookEditor<'_>,
        ) -> bool {
            self.legacy_break_queries += 1;
            byte_index == 13 && line.get(byte_index) == Some(&b' ')
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.context = Some(request.context);
            Some(CompletionResponse::default())
        }
    }

    let input = b"run pre\xff 'fix more";
    let mut hooks = Capture {
        context: None,
        legacy_break_queries: 0,
    };
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        [input.as_slice(), b"\x0f\r"].concat(),
    )])
    .with_utf8_byte_io();
    assert_eq!(
        completion_line_with_inputrc_and_terminal(r#""\C-o": complete"#, terminal, &mut hooks),
        ReadlineResult::Line(input.to_vec())
    );
    let context = hooks.context.expect("completion request");
    assert_eq!((context.word_start, context.word_end), (9, input.len()));
    assert_eq!(context.word, b"fix more");
    assert_eq!(context.quote_character, Some('\''));
    assert!(context.found_quote);
    assert!(context.quoted_ranges.is_empty());
    assert!(hooks.legacy_break_queries > 0);
}

#[test]
fn application_quote_state_does_not_change_dynamic_history_completion() {
    struct Capture {
        quote_state_calls: usize,
        break_queries: usize,
    }

    impl Hooks for Capture {
        fn completion_quote_state(
            &mut self,
            _line: &[u8],
            _point: usize,
            _editor: &mut HookEditor<'_>,
        ) -> Option<CompletionQuoteState> {
            self.quote_state_calls += 1;
            Some(CompletionQuoteState::new(Vec::new(), Some('^'), true))
        }

        fn completion_word_break_is_quoted(
            &mut self,
            _line: &[u8],
            _byte_index: usize,
            _editor: &mut HookEditor<'_>,
        ) -> bool {
            self.break_queries += 1;
            false
        }
    }

    let mut history = History::new();
    history.push_bytes(b"pre fixture".to_vec());
    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"pre fix\x0f\r".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, history);
    editor
        .load_inputrc_str(r#""\C-o": dynamic-complete-history"#)
        .unwrap();
    let mut hooks = Capture {
        quote_state_calls: 0,
        break_queries: 0,
    };

    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(b"pre fixture".to_vec())
    );
    assert_eq!(hooks.quote_state_calls, 0);
    assert!(hooks.break_queries > 0);
}

#[test]
fn bare_tilde_filename_directory_escaping_respects_home_state() {
    const CHILD: &str = "SUSHLINE_BARE_TILDE_COMPLETION_TEST";
    if std::env::var_os(CHILD).is_some() {
        let home = std::env::var_os("HOME");
        // HOME-empty's reviewed Readline fixture retains a bare prefix without a slash.
        // Exercise expansion-on only for the existing nonempty-HOME case.
        let expansions: &[&str] = if home.as_ref().is_some_and(|home| !home.is_empty()) {
            &["off", "on"]
        } else {
            &["off"]
        };
        for expand in expansions {
            let terminal =
                MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"~\x0f\r".to_vec())]);
            let mut line = Editor::new(
                Config {
                    inputrc_path: readline::InputrcPath::Disabled,
                    ..Config::default()
                },
                terminal,
                History::new(),
            );
            line.load_inputrc_str(&format!(
                "set expand-tilde {expand}\n\"\\C-o\": complete-filename"
            ))
            .unwrap();
            let expected = if home.as_ref().is_some_and(|home| home.is_empty()) {
                b"~".as_slice()
            } else if *expand == "off" {
                b"~/".as_slice()
            } else {
                b"\\~/".as_slice()
            };
            assert_eq!(
                line.read_line(Prompt::new(""), &mut ()).unwrap(),
                ReadlineResult::Line(expected.to_vec()),
                "expand-tilde {expand}"
            );
        }
        return;
    }

    // HOME and CWD belong only to the child; never mutate the test runner's state.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("~")).unwrap();
    std::fs::create_dir(dir.path().join("home")).unwrap();
    for home_state in ["nonempty", "unset", "empty"] {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "bare_tilde_filename_directory_escaping_respects_home_state",
                "--nocapture",
            ])
            .current_dir(dir.path())
            .env(CHILD, "1");
        match home_state {
            "nonempty" => child.env("HOME", dir.path().join("home")),
            "unset" => child.env_remove("HOME"),
            "empty" => child.env("HOME", ""),
            _ => unreachable!(),
        };
        let output = child.output().unwrap();
        assert!(
            output.status.success(),
            "HOME {home_state}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn completion_candidate_filter_can_remove_builtin_filename_match() {
    #[derive(Default)]
    struct RemoveMatch(Option<CompletionContext>);

    impl Hooks for RemoveMatch {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0 = Some(request.context);
            None
        }

        fn filter_completion_candidates(
            &mut self,
            context: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            assert_eq!(self.0.take().as_ref(), Some(context));
            assert_eq!(candidates.len(), 1);
            assert!(candidates[0].replacement_bytes().ends_with(b"/match file"));
            candidates.clear();
        }
    }

    fn read(input: &str, hooks: &mut impl Hooks) -> ReadlineResult {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
            [input.as_bytes(), b"\x0f\r"].concat(),
        )]);
        let config = Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        };
        let mut editor = Editor::new(config, terminal, History::new());
        editor.load_inputrc_str("\"\\C-o\": complete").unwrap();
        editor.read_line(Prompt::new("> "), hooks).unwrap()
    }

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("match file"), "").unwrap();
    let directory = dir.path().display();
    // The built-in provider uses the reopened segment; the filter sees the full request.
    let input = format!("echo 'prefix'x'{directory}/mat");
    assert_eq!(
        read(&input, &mut ()),
        ReadlineResult::Line(format!("echo 'prefix'x'{directory}/match file' ").into_bytes())
    );
    let mut hooks = RemoveMatch::default();
    assert_eq!(
        read(&input, &mut hooks),
        ReadlineResult::Line(input.into_bytes())
    );
    assert_eq!(hooks.0, None);
}

#[test]
fn application_default_filename_fallback_uses_reopened_segment_scope() {
    let dir = tempfile::tempdir().expect("completion fixture directory");
    for name in ["safe-one", "safe-two", "eagle-one", "eagle-two"] {
        std::fs::write(dir.path().join(name), "").expect("write completion fixture");
    }

    struct DefaultFallback {
        contexts: Vec<readline::CompletionContext>,
    }

    impl Hooks for DefaultFallback {
        fn rewrite_completion_word(
            &mut self,
            context: &CompletionContext,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            Some([b"application:".as_slice(), context.word.as_slice()].concat())
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.contexts.push(request.context);
            Some(CompletionResponse {
                common_prefix: None,
                candidates: Vec::new(),
                options: CompletionOptions {
                    default: true,
                    ..Default::default()
                },
            })
        }

        fn default_complete(
            &mut self,
            _: &CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            panic!("default_complete is not requested without bashdefault")
        }
    }

    for command in ["complete", "complete-filename"] {
        let input = format!("echo 'safe'f'{}/e", dir.path().display());
        let expected = format!("echo 'safe'f'{}/eagle-X", dir.path().display());
        let mut events = input.as_bytes().to_vec();
        events.extend_from_slice(b"\x0fX\r");
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(events)]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str(&format!("\"\\C-o\": {command}"))
            .unwrap();
        let mut hooks = DefaultFallback {
            contexts: Vec::new(),
        };

        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();

        assert_eq!(
            result,
            ReadlineResult::Line(expected.into_bytes()),
            "{command}"
        );
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            1,
            "{command} should report the ambiguous filename fallback"
        );
        let mut expected_word = b"application:".to_vec();
        expected_word.extend_from_slice(format!("safef{}/e", dir.path().display()).as_bytes());
        assert_eq!(
            hooks.contexts,
            vec![readline::CompletionContext {
                line: input.as_bytes().to_vec(),
                point: input.len(),
                word_start: 5,
                word_end: input.len(),
                word: expected_word,
                quote_character: Some('\''),
                found_quote: true,
                quoted_ranges: Vec::new(),
                key: vec![0x0f],
                completion_type: if command == "complete" {
                    CompletionType::Complete
                } else {
                    CompletionType::Filename
                },
                readline: readline::ReadlineCompletionMetadata {
                    completion_type: b'\t' as i32,
                    invoking_key: if command == "complete" { 0x0f } else { 0 },
                },
            }],
            "{command} must receive the full-word completion context"
        );
    }

    let input = format!("echo '{}/safe", dir.path().display());
    let expected = format!("echo '{}/safe-X", dir.path().display());
    let mut events = input.as_bytes().to_vec();
    events.extend_from_slice(b"\x0fX\r");
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(events)]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let mut hooks = DefaultFallback {
        contexts: Vec::new(),
    };

    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();

    assert_eq!(result, ReadlineResult::Line(expected.into_bytes()));
    assert_eq!(
        line.terminal()
            .out
            .bytes()
            .filter(|byte| *byte == b'\x07')
            .count(),
        1
    );
    let mut expected_word = b"application:".to_vec();
    expected_word.extend_from_slice(format!("{}/safe", dir.path().display()).as_bytes());
    assert_eq!(hooks.contexts[0].word, expected_word);
}

#[test]
fn completion_word_rewrite_only_changes_application_context_word() {
    #[derive(Clone, Copy)]
    enum Provider {
        Programmable,
        BashDefault,
        ApplicationDefault,
    }

    struct Capture {
        provider: Provider,
        custom_dequoting: bool,
        replacement_word: Option<&'static [u8]>,
        calls: Vec<(&'static str, CompletionContext)>,
        quote_calls: usize,
    }

    const INPUT: &[u8] = b"\xc3\xa9cho 'sa'f'\xffe";
    const CANDIDATE: &[u8] = b"application-result";

    fn response() -> CompletionResponse {
        CompletionResponse {
            candidates: vec![CompletionCandidate::plain(CANDIDATE.to_vec())],
            ..Default::default()
        }
    }

    impl Hooks for Capture {
        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            _scope: CompletionWordScope,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.calls.push(("dequote", context.clone()));
            self.custom_dequoting.then(|| {
                context
                    .word
                    .iter()
                    .copied()
                    .filter(|byte| *byte != 0xff)
                    .collect()
            })
        }

        fn rewrite_completion_word(
            &mut self,
            context: &CompletionContext,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.calls.push(("rewrite", context.clone()));
            self.replacement_word.map(<[u8]>::to_vec)
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.calls.push(("complete", request.context));
            match self.provider {
                Provider::Programmable => Some(response()),
                Provider::BashDefault => Some(CompletionResponse {
                    options: CompletionOptions {
                        default: true,
                        bashdefault: true,
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                Provider::ApplicationDefault => None,
            }
        }

        fn default_complete(
            &mut self,
            request: &CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.calls.push(("default", request.context.clone()));
            Some(response())
        }

        fn filter_completion_candidates(
            &mut self,
            context: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            self.calls.push(("filter", context.clone()));
            assert_eq!(candidates.len(), 1);
            assert_eq!(candidates[0].replacement_bytes(), CANDIDATE);
        }

        fn quote_completion(
            &mut self,
            context: QuoteContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.quote_calls += 1;
            assert_eq!(context.value, CANDIDATE);
            assert_eq!(context.word, b"saf\xffe");
            assert_eq!(context.line, INPUT);
            assert_eq!(context.point, INPUT.len());
            assert_eq!(context.word_start, 6);
            assert_eq!(context.word_end, INPUT.len());
            assert_eq!(context.quote, Some('\''));
            assert_eq!(context.completion_type, CompletionType::Complete);
            None
        }
    }

    let original = CompletionContext {
        line: INPUT.to_vec(),
        point: INPUT.len(),
        word_start: 6,
        word_end: INPUT.len(),
        word: b"saf\xffe".to_vec(),
        quote_character: Some('\''),
        found_quote: true,
        quoted_ranges: Vec::new(),
        key: vec![0x0f],
        completion_type: CompletionType::Complete,
        readline: readline::ReadlineCompletionMetadata {
            completion_type: b'\t' as i32,
            invoking_key: 0x0f,
        },
    };
    for provider in [
        Provider::Programmable,
        Provider::BashDefault,
        Provider::ApplicationDefault,
    ] {
        for custom_dequoting in [false, true] {
            let dequoted = CompletionContext {
                word: if custom_dequoting {
                    b"safe".to_vec()
                } else {
                    original.word.clone()
                },
                ..original.clone()
            };
            for replacement_word in [None, Some(b"app:\xff".as_slice())] {
                let mut hooks = Capture {
                    provider,
                    custom_dequoting,
                    replacement_word,
                    calls: Vec::new(),
                    quote_calls: 0,
                };
                assert_eq!(
                    complete_line(INPUT, &mut hooks),
                    ReadlineResult::Line(b"\xc3\xa9cho 'application-result' ".to_vec())
                );
                let application = CompletionContext {
                    word: replacement_word.unwrap_or(&dequoted.word).to_vec(),
                    ..original.clone()
                };
                let mut calls = vec![
                    ("dequote", original.clone()),
                    ("rewrite", dequoted.clone()),
                    ("complete", application.clone()),
                ];
                if !matches!(provider, Provider::Programmable) {
                    calls.push(("default", application.clone()));
                }
                calls.push(("filter", application));
                assert_eq!(hooks.calls, calls);
                assert_eq!(hooks.quote_calls, 1);
            }
        }
    }
}

#[test]
fn completion_responses_can_suppress_generated_closing_quotes() {
    let options = |suppress_quote, suppress_append| CompletionOptions {
        suppress_quote,
        suppress_append,
        ..CompletionOptions::default()
    };
    let filename_options = |suppress_quote| {
        let mut options = options(suppress_quote, true);
        options.filenames = true;
        options
    };
    let candidates = |words: &[&[u8]]| {
        words
            .iter()
            .map(|word| CompletionCandidate::plain(word.to_vec()))
            .collect()
    };
    let run = |input: &[u8], function: &str, options: CompletionOptions, words: &[&[u8]]| {
        let mut hooks = OptionCompletion {
            options,
            candidates: candidates(words),
        };
        completion_line(input, function, &mut hooks)
    };

    assert_eq!(
        run(b"echo 'a", "complete", options(false, true), &[b"alpha"],),
        ReadlineResult::Line(b"echo 'alpha'".to_vec())
    );
    assert_eq!(
        run(
            b"echo 'a",
            "complete",
            options(true, false),
            &[b"alpha\xff"],
        ),
        ReadlineResult::Line(b"echo 'alpha\xff ".to_vec())
    );
    assert_eq!(
        run(
            b"al",
            "complete",
            filename_options(false),
            &[b"alpha\nbeta"],
        ),
        ReadlineResult::Line(b"'alpha\nbeta'".to_vec())
    );
    assert_eq!(
        run(b"al", "complete", filename_options(true), &[b"alpha\nbeta"],),
        ReadlineResult::Line(b"'alpha\nbeta".to_vec())
    );
    assert_eq!(
        run(
            b"echo 'a",
            "complete",
            options(true, true),
            &[b"alpha", b"alpine"],
        ),
        ReadlineResult::Line(b"echo 'alp".to_vec())
    );
    assert_eq!(
        run(b"echo \"a", "complete", options(true, true), &[b"alpha"],),
        ReadlineResult::Line(b"echo \"alpha".to_vec())
    );
    assert_eq!(
        run(b"echo $'a", "complete", options(true, true), &[b"alpha"],),
        ReadlineResult::Line(b"echo 'alpha".to_vec())
    );
    assert_eq!(
        run(
            b"echo 'a",
            "complete-into-braces",
            options(true, true),
            &[b"alpha", b"alphabet"],
        ),
        ReadlineResult::Line(b"echo 'alpha{,bet}".to_vec())
    );
    assert_eq!(
        run(
            b"echo 'a",
            "menu-complete",
            options(true, true),
            &[b"alpha", b"alpine"],
        ),
        ReadlineResult::Line(b"echo 'alpha".to_vec())
    );
    assert_eq!(
        run(
            b"echo 'a",
            "insert-completions",
            options(true, false),
            &[b"alpha"],
        ),
        ReadlineResult::Line(b"echo 'alpha ".to_vec())
    );

    let directory = tempfile::tempdir().unwrap();
    let subdirectory = directory.path().join("alpha dir");
    std::fs::create_dir(&subdirectory).unwrap();
    let candidate = subdirectory.display().to_string().into_bytes();
    let input = format!("cd '{}/al", directory.path().display()).into_bytes();
    let mut filename_response = filename_options(true);
    filename_response.suppress_append = true;
    let ReadlineResult::Line(line) = run(
        &input,
        "complete",
        filename_response,
        &[candidate.as_slice()],
    ) else {
        panic!("expected completed line");
    };
    assert!(line.ends_with(b"alpha dir/"), "{line:?}");
}
