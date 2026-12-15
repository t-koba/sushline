mod common;

use common::MemoryTerminal;
use readline::{
    CompletionAction, CompletionCandidate, CompletionContext, CompletionDisplayContext,
    CompletionFileKind, CompletionOptions, CompletionPickerContext, CompletionQuoteState,
    CompletionRequest, CompletionResponse, CompletionType, CompletionWordScope, Config, Editor,
    History, HookAccess, HookEditor, Hooks, MenuCompletionEntryResult, Prompt, QuoteContext,
    ReadlineResult, TerminalEvent, TerminalSize,
};

fn completion_line(input: &[u8], function: &str, hooks: &mut impl Hooks) -> ReadlineResult {
    completion_line_with_inputrc(input, &format!(r#""\C-o": {function}"#), hooks)
}

fn completion_line_with_inputrc(
    input: &[u8],
    inputrc: &str,
    hooks: &mut impl Hooks,
) -> ReadlineResult {
    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes([input, b"\x0f\r"].concat())]);
    completion_line_with_inputrc_and_terminal(inputrc, terminal, hooks)
}

fn completion_line_with_inputrc_and_terminal(
    inputrc: &str,
    terminal: MemoryTerminal,
    hooks: &mut impl Hooks,
) -> ReadlineResult {
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor.load_inputrc_str(inputrc).unwrap();
    editor.read_line(Prompt::new(""), hooks).unwrap()
}

fn complete_line(input: &[u8], hooks: &mut impl Hooks) -> ReadlineResult {
    completion_line(input, "complete", hooks)
}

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
fn filename_quote_bytes_prevent_unquoting_a_closed_ansi_c_filename() {
    struct FilenameQuote;

    impl Hooks for FilenameQuote {
        fn filename_quote_characters(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(vec![0xff])
        }

        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::plain(b"safe\xff".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    suppress_append: true,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }
    }

    assert_eq!(
        complete_line(b"$'a'", &mut FilenameQuote),
        ReadlineResult::Line(b"$'safe\xff'".to_vec())
    );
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

#[derive(Default)]
struct StaticCompletion {
    expected_type: Option<CompletionType>,
    expected_word: Option<&'static str>,
    filenames: bool,
}

impl Hooks for StaticCompletion {
    fn complete(
        &mut self,
        request: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        if let Some(expected_type) = self.expected_type {
            assert_eq!(request.context.completion_type, expected_type);
        }
        if let Some(expected_word) = self.expected_word {
            assert_eq!(request.context.word.as_slice(), expected_word.as_bytes());
        }
        Some(CompletionResponse {
            common_prefix: None,
            candidates: vec![
                CompletionCandidate::plain(b"alpha".to_vec()),
                CompletionCandidate::plain(b"beta".to_vec()),
            ],
            options: CompletionOptions {
                filenames: self.filenames,
                ..Default::default()
            },
        })
    }
}

struct OptionCompletion {
    options: CompletionOptions,
    candidates: Vec<CompletionCandidate>,
}

impl Hooks for OptionCompletion {
    fn complete(
        &mut self,
        _: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        Some(CompletionResponse {
            common_prefix: None,
            candidates: self.candidates.clone(),
            options: self.options.clone(),
        })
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
        ReadlineResult::Line(b"echo $'alpha".to_vec())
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

fn listing_candidates() -> OptionCompletion {
    OptionCompletion {
        options: CompletionOptions::default(),
        candidates: [("az", "zeta"), ("aa", "alpha界"), ("az", "zz-duplicate")]
            .into_iter()
            .map(|(replacement, display)| {
                CompletionCandidate::new(replacement.as_bytes().to_vec(), Some(display.to_string()))
            })
            .collect(),
    }
}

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
fn menu_complete_uses_completion_hook() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = StaticCompletion {
        expected_type: Some(CompletionType::MenuComplete),
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("alpha ".as_bytes().to_vec()));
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

#[test]
fn menu_complete_replaces_previous_candidate() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = StaticCompletion {
        expected_type: Some(CompletionType::MenuComplete),
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("beta ".as_bytes().to_vec()));
}

#[test]
fn menu_complete_wraps_to_empty_common_prefix_without_erasing_input() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = StaticCompletion {
        expected_type: Some(CompletionType::MenuComplete),
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"a".to_vec()));
}

#[test]
fn menu_complete_keeps_state_after_wrapping_to_common_prefix() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = StaticCompletion {
        expected_type: Some(CompletionType::MenuComplete),
        ..Default::default()
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("alpha ".as_bytes().to_vec()));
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
fn menu_completion_entry_filename_entry_marks_existing_directory() {
    let directory = tempfile::tempdir().expect("completion fixture directory");
    std::fs::create_dir(directory.path().join("aldir")).unwrap();
    let prefix = format!("{}/al", directory.path().display());
    let candidate = format!("{}/aldir", directory.path().display());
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
        "a filename entry marks an existing directory with a slash",
    );
    assert_eq!(
        run(false),
        ReadlineResult::Line(format!("{candidate} ").into_bytes()),
        "a plain entry inserts the same directory bytes with a space",
    );
}

#[test]
fn menu_completion_entry_filename_entry_inserts_directory_with_space_raw() {
    let directory = tempfile::tempdir().expect("completion fixture directory");
    std::fs::create_dir(directory.path().join("al dir")).unwrap();
    let prefix = format!("{}/al", directory.path().display());
    let candidate = format!("{}/al dir", directory.path().display());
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
        "a filename entry inserts an existing directory with a space raw plus a slash, like GNU",
    );
    assert_eq!(
        run(false),
        ReadlineResult::Line(format!("{candidate} ").into_bytes()),
        "a plain entry inserts the same directory bytes with a space",
    );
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
fn menu_complete_backward_and_old_menu_complete_share_cycle_behavior() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = ThreeCompletion {
        options: CompletionOptions {
            nospace: true,
            ..Default::default()
        },
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete\n\"\\C-p\": menu-complete-backward")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("".as_bytes().to_vec()));

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = ThreeCompletion {
        options: CompletionOptions {
            nospace: true,
            ..Default::default()
        },
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": old-menu-complete")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("beta".as_bytes().to_vec()));
}

#[test]
fn shift_tab_sequence_can_bind_to_menu_complete_backward() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1b[Z".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = ThreeCompletion {
        options: CompletionOptions {
            nospace: true,
            ..Default::default()
        },
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\e[Z\": menu-complete-backward")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("gamma".as_bytes().to_vec()));
}

#[test]
fn menu_complete_numeric_argument_moves_within_saved_candidates() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1b2".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = ThreeCompletion {
        options: CompletionOptions {
            nospace: true,
            ..Default::default()
        },
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("beta".as_bytes().to_vec()));

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\x1b2".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = ThreeCompletion {
        options: CompletionOptions {
            nospace: true,
            ..Default::default()
        },
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("gamma".as_bytes().to_vec()));
}

#[test]
fn menu_completion_numeric_exhaustion_rings_and_old_menu_keeps_prefix() {
    type Case = (&'static str, &'static [u8], &'static str);
    let cases: &[Case] = &[
        ("menu-complete", b"\x1b3", "alpX"),
        ("menu-complete", b"\x1b0", "alpX"),
        ("menu-complete-backward", b"\x1b3", "alpX"),
        ("menu-complete-backward", b"\x1b0", "alpX"),
        ("old-menu-complete", b"\x1b3", "alX"),
        ("old-menu-complete", b"\x1b0", "alX"),
    ];
    for (command, argument, expected) in cases {
        let mut keys = b"al".to_vec();
        keys.extend_from_slice(argument);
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
            "{command}"
        );
        assert_eq!(line.terminal().out.matches('\u{7}').count(), 1, "{command}");
    }
}

#[test]
fn repeated_numeric_menu_prefix_exhaustion_rings_once_per_action() {
    let cases: &[(&str, &[u8], &str)] = &[
        ("menu-complete", b"\x1b3", "alpX"),
        ("menu-complete", b"\x1b0", "alpX"),
        ("menu-complete-backward", b"\x1b3", "alpX"),
        ("menu-complete-backward", b"\x1b0", "alpX"),
        ("old-menu-complete", b"\x1b3", "alX"),
        ("old-menu-complete", b"\x1b0", "alX"),
    ];
    for (command, argument, expected) in cases {
        let mut keys = b"al".to_vec();
        keys.extend_from_slice(argument);
        keys.push(0x0f);
        keys.extend_from_slice(argument);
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
            "{command}"
        );
        assert_eq!(line.terminal().out.matches('\u{7}').count(), 2, "{command}");
    }
}

#[test]
fn menu_complete_display_prefix_is_first_menu_choice() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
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
    assert_eq!(result, ReadlineResult::Line("alp".as_bytes().to_vec()));

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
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
    assert_eq!(result, ReadlineResult::Line("alpha".as_bytes().to_vec()));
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
    assert_eq!(result, ReadlineResult::Line(b"echo $'alpha':".to_vec()));
}

#[test]
fn completion_sort_removes_duplicate_replacements_even_when_display_differs() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions::default(),
        candidates: vec![
            CompletionCandidate::new(b"same".to_vec(), Some("zeta".to_string())),
            CompletionCandidate::plain(b"other".to_vec()),
            CompletionCandidate::new(b"same".to_vec(), Some("alpha".to_string())),
        ],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": insert-completions")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"same other ".to_vec()));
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
fn completion_nosort_preserves_first_occurrence_but_still_removes_duplicates() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            nosort: true,
            ..Default::default()
        },
        candidates: vec![
            CompletionCandidate::plain(b"beta".to_vec()),
            CompletionCandidate::plain(b"alpha".to_vec()),
            CompletionCandidate::plain(b"beta".to_vec()),
        ],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": insert-completions")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"beta alpha ".to_vec()));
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
fn menu_completion_preserves_ansi_c_tail_for_case_insensitive_prefix_match() {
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
        ReadlineResult::Line(b"echo $'safe-Alphapha'".to_vec())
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

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"echo \"al".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OneCompletion;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("echo \"alpha\" ".as_bytes().to_vec())
    );

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"cat foo\\ bar".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OneCompletion;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("cat foo\\ bar\\ baz ".as_bytes().to_vec())
    );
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

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(word.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            filenames: true,
            ..Default::default()
        },
        candidates: vec![CompletionCandidate::plain(replacement.clone())],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(format!("{}/alpha-dir/", dir.path().display()).into_bytes())
    );

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(word.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            filenames: true,
            ..Default::default()
        },
        candidates: vec![CompletionCandidate::plain(replacement)],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete\nset mark-directories off")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(format!("{}/alpha-dir", dir.path().display()).into_bytes())
    );

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(word.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            filenames: true,
            suppress_append: true,
            ..Default::default()
        },
        candidates: vec![CompletionCandidate::plain(
            format!("{}/alpha-dir", dir.path().display()).into_bytes(),
        )],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(format!("{}/alpha-dir/", dir.path().display()).into_bytes())
    );

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(word.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            filenames: true,
            append_character: Some(':'),
            ..Default::default()
        },
        candidates: vec![CompletionCandidate::plain(
            format!("{}/alpha-dir", dir.path().display()).into_bytes(),
        )],
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete\nset mark-directories off")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(format!("{}/alpha-dir", dir.path().display()).into_bytes())
    );
}

fn run_application_filename_completion(
    command: &str,
    variables: &str,
    hooks: &mut impl Hooks,
) -> (ReadlineResult, String) {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"vi\x0f\r".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .load_inputrc_str(&format!("\"\\C-o\": {command}\n{variables}"))
        .unwrap();
    let accepted = editor.read_line(Prompt::new("probe> "), hooks).unwrap();
    (accepted, editor.terminal().out.clone())
}

#[test]
fn application_file_kinds_apply_filename_policies_to_nonexistent_paths() {
    use CompletionFileKind::*;

    let root = tempfile::tempdir().unwrap();
    let parent = root.path().to_str().unwrap().replace('\\', "/");
    let replacement = format!("{parent}/virtual-item");
    let bytes = replacement.as_bytes();
    let display = Some("remote item".to_owned());
    let directory = CompletionCandidate::directory(bytes.to_vec(), display.clone());
    let plain = CompletionCandidate::new(bytes.to_vec(), display.clone());
    assert_eq!(directory, plain);
    assert_eq!(format!("{directory:?}"), format!("{plain:?}"));

    let link_dir = Symlink { to_directory: true };
    let link_file = Symlink {
        to_directory: false,
    };
    let link_with_dir_target = SymlinkWithTarget {
        target: readline::SymlinkTargetKind::Directory,
    };
    let (on, off) = ("on", "off");
    // With both listing flags on, a symlink to a directory lists as `/@`,
    // while export uses only `@`. Insertion needs both directory-marking
    // options; the symlink-specific option is an additional gate.
    for (kind, filenames, (mark_dir, mark_link, stats), (insert, list, export)) in [
        (None, true, (on, off, off), ("/", "/", "/")), // Directory shorthand
        (Some(Directory), true, (on, off, off), ("/", "/", "/")),
        (Some(Directory), true, (off, off, on), ("", "/", "/")),
        (Some(Directory), true, (off, off, off), ("", "", "")),
        (Some(link_dir), true, (on, on, off), ("/", "/", "/")),
        (Some(link_dir), true, (on, off, off), ("", "/", "/")),
        (Some(link_dir), true, (on, on, on), ("/", "/@", "@")),
        (Some(link_dir), true, (on, off, on), ("", "/@", "@")),
        (Some(link_dir), true, (off, on, on), ("", "@", "@")),
        (Some(link_dir), true, (off, on, off), ("", "", "")),
        (
            Some(link_with_dir_target),
            true,
            (on, on, on),
            ("/", "/@", "@"),
        ),
        (
            Some(link_with_dir_target),
            true,
            (on, off, on),
            ("", "/@", "@"),
        ),
        (
            Some(link_with_dir_target),
            true,
            (off, on, on),
            ("", "@", "@"),
        ),
        (Some(link_file), true, (on, on, on), (" ", "@", "@")),
        (Some(Executable), true, (on, off, on), (" ", "*", "*")),
        (Some(Executable), true, (on, off, off), (" ", "", "")),
        (Some(Fifo), true, (on, off, on), (" ", "|", "|")),
        (Some(Socket), true, (on, off, on), (" ", "=", "=")),
        (Some(RegularFile), true, (on, off, on), (" ", "", "")),
        (Some(Other), true, (on, off, on), (" ", "", "")),
        (Some(link_dir), false, (on, on, on), (" ", "", "")),
    ] {
        let candidate = kind.map_or_else(
            || directory.clone(),
            |kind| CompletionCandidate::with_file_kind(bytes.to_vec(), display.clone(), kind),
        );
        let variables = format!(
            "set mark-directories {mark_dir}\nset mark-symlinked-directories {mark_link}\nset visible-stats {stats}"
        );
        let mut hooks = OptionCompletion {
            options: CompletionOptions {
                filenames,
                noquote: true,
                ..Default::default()
            },
            candidates: vec![candidate],
        };
        let mut run =
            |command| run_application_filename_completion(command, &variables, &mut hooks);
        let case = format!("{kind:?}, filenames={filenames}, {mark_dir}/{mark_link}/{stats}");
        assert_eq!(
            run("complete").0,
            ReadlineResult::Line(format!("{replacement}{insert}").into_bytes()),
            "{case}"
        );
        for (command, expected) in [
            ("possible-completions", format!("\r\nremote item{list}\r\n")),
            (
                "export-completions",
                format!("\r\n1\nvi\n0:2\n{replacement}{export}\n"),
            ),
        ] {
            let (accepted, output) = run(command);
            assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
            assert!(output.contains(&expected), "{case}, {command}: {output:?}");
        }
    }
}

#[test]
fn application_mark_symlinked_directories_override_controls_symlink_insertion() {
    use CompletionFileKind::Symlink;

    struct Override {
        mark: Option<bool>,
    }

    impl Hooks for Override {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::with_file_kind(
                    b"link".to_vec(),
                    None,
                    Symlink { to_directory: true },
                )],
                options: CompletionOptions {
                    filenames: true,
                    noquote: true,
                    mark_symlinked_directories: self.mark,
                    ..Default::default()
                },
                ..Default::default()
            })
        }
    }

    // With mark-directories on, an explicit response override follows the
    // callback rather than the inputrc value in both polarities, while unset
    // keeps editor policy. The gate stays closed when mark-directories is off.
    for (inputrc_link, mark, expected) in [
        ("off", Some(true), b"link/".as_slice()),
        ("on", Some(false), b"link".as_slice()),
        ("off", None, b"link".as_slice()),
        ("on", None, b"link/".as_slice()),
    ] {
        let mut hooks = Override { mark };
        let (accepted, _) = run_application_filename_completion(
            "complete",
            &format!("set mark-directories on\nset mark-symlinked-directories {inputrc_link}"),
            &mut hooks,
        );
        assert_eq!(
            accepted,
            ReadlineResult::Line(expected.to_vec()),
            "inputrc={inputrc_link}, override={mark:?}",
        );
    }

    // The mark-symlinked-directories override cannot open the separate
    // mark-directories gate or affect listing/export. With editor policy
    // marking symlinked directories but the response disabling them,
    // insertion drops the slash while listing and export keep it.
    let mut hooks = Override { mark: Some(true) };
    let (accepted, _) = run_application_filename_completion(
        "complete",
        "set mark-directories off\nset mark-symlinked-directories on",
        &mut hooks,
    );
    assert_eq!(accepted, ReadlineResult::Line(b"link".to_vec()));
    let (accepted, output) = run_application_filename_completion(
        "possible-completions",
        "set mark-directories on\nset mark-symlinked-directories on",
        &mut Override { mark: Some(false) },
    );
    assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
    assert!(output.contains("\r\nlink/\r\n"), "{output:?}");
    let (accepted, output) = run_application_filename_completion(
        "export-completions",
        "set mark-directories on\nset mark-symlinked-directories on",
        &mut Override { mark: Some(false) },
    );
    assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
    assert!(output.contains("\nlink/\n"), "{output:?}");

    // A real directory keeps its slash when mark-directories is on, even with
    // the symlink override disabled.
    struct RealDir;
    impl Hooks for RealDir {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::directory(b"real".to_vec(), None)],
                options: CompletionOptions {
                    filenames: true,
                    noquote: true,
                    mark_symlinked_directories: Some(false),
                    ..Default::default()
                },
                ..Default::default()
            })
        }
    }
    let (accepted, _) = run_application_filename_completion(
        "complete",
        "set mark-directories on\nset mark-symlinked-directories on",
        &mut RealDir,
    );
    assert_eq!(accepted, ReadlineResult::Line(b"real/".to_vec()));
}

#[test]
fn application_mark_directories_override_controls_directory_listing_markers() {
    struct Override {
        mark: Option<bool>,
        candidate: CompletionCandidate,
    }

    impl Hooks for Override {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![self.candidate.clone()],
                options: CompletionOptions {
                    filenames: true,
                    noquote: true,
                    mark_directories: self.mark,
                    ..Default::default()
                },
                ..Default::default()
            })
        }
    }

    let root = tempfile::tempdir().unwrap();
    let dir_path = root.path().join("real-dir");
    std::fs::create_dir(&dir_path).unwrap();
    #[cfg(windows)]
    let dir_bytes = dir_path.to_str().unwrap().replace('\\', "/").into_bytes();
    #[cfg(not(windows))]
    let dir_bytes = {
        use std::os::unix::ffi::OsStrExt;
        dir_path.as_os_str().as_bytes().to_vec()
    };

    // Insertion follows the response override in both polarities, while `None`
    // keeps editor policy.
    for (inputrc, mark, expected) in [
        ("off", Some(true), "/"),
        ("on", Some(false), ""),
        ("off", None, ""),
        ("on", None, "/"),
    ] {
        let mut hooks = Override {
            mark,
            candidate: CompletionCandidate::new(dir_bytes.clone(), None),
        };
        let (accepted, _) = run_application_filename_completion(
            "complete",
            &format!("set mark-directories {inputrc}"),
            &mut hooks,
        );
        assert_eq!(
            accepted,
            ReadlineResult::Line([dir_bytes.as_slice(), expected.as_bytes()].concat()),
            "insertion inputrc={inputrc}, override={mark:?}",
        );
    }

    // Listing follows the same ordinary-directory override.
    for (inputrc, mark, expected) in [
        ("off", Some(true), "real-dir/"),
        ("on", Some(false), "real-dir"),
        ("off", None, "real-dir"),
        ("on", None, "real-dir/"),
    ] {
        let mut hooks = Override {
            mark,
            candidate: CompletionCandidate::new(dir_bytes.clone(), None),
        };
        let (accepted, output) = run_application_filename_completion(
            "possible-completions",
            &format!("set mark-directories {inputrc}"),
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
        assert!(
            output.contains(&format!("\r\n{expected}\r\n")),
            "listing inputrc={inputrc}, override={mark:?}: {output:?}",
        );
    }

    // Export keeps editor policy regardless of the ordinary override.
    for (inputrc, mark, expected_suffix) in [("off", Some(true), ""), ("on", Some(false), "/")] {
        let mut hooks = Override {
            mark,
            candidate: CompletionCandidate::new(dir_bytes.clone(), None),
        };
        let (accepted, output) = run_application_filename_completion(
            "export-completions",
            &format!("set mark-directories {inputrc}"),
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
        let expected = [dir_bytes.as_slice(), expected_suffix.as_bytes()].concat();
        assert!(
            output
                .as_bytes()
                .windows(expected.len())
                .any(|window| window == expected),
            "export inputrc={inputrc}, override={mark:?}: {output:?}",
        );
    }

    use CompletionFileKind::Symlink;

    // Symlink insertion uses the response mark-directories value as its gate,
    // with mark-symlinked-directories as an additional gate; `None` keeps
    // editor policy.
    for (inputrc_mark, mark_directories_override, inputrc_link, expected) in [
        ("off", Some(true), "off", "link"),
        ("off", Some(true), "on", "link/"),
        ("on", Some(false), "off", "link"),
        ("on", Some(false), "on", "link"),
        ("off", None, "on", "link"),
        ("on", None, "on", "link/"),
    ] {
        let mut hooks = Override {
            mark: mark_directories_override,
            candidate: CompletionCandidate::with_file_kind(
                b"link".to_vec(),
                None,
                Symlink { to_directory: true },
            ),
        };
        let (accepted, _) = run_application_filename_completion(
            "complete",
            &format!(
                "set mark-directories {inputrc_mark}\nset mark-symlinked-directories {inputrc_link}"
            ),
            &mut hooks,
        );
        assert_eq!(
            accepted,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "symlink insertion inputrc={inputrc_mark}, mark-directories override={mark_directories_override:?}, link={inputrc_link}",
        );
    }

    // Listing uses the mark-directories response override, while the
    // mark-symlinked-directories inputrc value has no effect on its slash.
    for (inputrc_mark, mark_directories_override, inputrc_link, expected) in [
        ("off", Some(true), "off", "link/"),
        ("off", Some(true), "on", "link/"),
        ("on", Some(false), "off", "link"),
        ("on", Some(false), "on", "link"),
    ] {
        let mut hooks = Override {
            mark: mark_directories_override,
            candidate: CompletionCandidate::with_file_kind(
                b"link".to_vec(),
                None,
                Symlink { to_directory: true },
            ),
        };
        let (accepted, output) = run_application_filename_completion(
            "possible-completions",
            &format!(
                "set mark-directories {inputrc_mark}\nset mark-symlinked-directories {inputrc_link}"
            ),
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
        assert!(
            output.contains(&format!("\r\n{expected}\r\n")),
            "symlink listing inputrc={inputrc_mark}, mark-directories override={mark_directories_override:?}, link={inputrc_link}: {output:?}",
        );
    }

    // Unset keeps the editor mark-directories policy for symlink listings.
    for (inputrc_mark, inputrc_link, expected) in [("off", "off", "link"), ("on", "on", "link/")] {
        let mut hooks = Override {
            mark: None,
            candidate: CompletionCandidate::with_file_kind(
                b"link".to_vec(),
                None,
                Symlink { to_directory: true },
            ),
        };
        let (accepted, output) = run_application_filename_completion(
            "possible-completions",
            &format!(
                "set mark-directories {inputrc_mark}\nset mark-symlinked-directories {inputrc_link}"
            ),
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
        assert!(
            output.contains(&format!("\r\n{expected}\r\n")),
            "symlink listing inputrc={inputrc_mark}, override=None, link={inputrc_link}: {output:?}",
        );
    }

    // Export continues to use editor policy, not the per-response override.
    for (inputrc_mark, mark_directories_override, expected) in
        [("off", Some(true), "link"), ("on", Some(false), "link/")]
    {
        let mut hooks = Override {
            mark: mark_directories_override,
            candidate: CompletionCandidate::with_file_kind(
                b"link".to_vec(),
                None,
                Symlink { to_directory: true },
            ),
        };
        let (accepted, output) = run_application_filename_completion(
            "export-completions",
            &format!("set mark-directories {inputrc_mark}\nset mark-symlinked-directories on"),
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
        assert!(
            output.contains(&format!("\n{expected}\n")),
            "symlink export inputrc={inputrc_mark}, mark-directories override={mark_directories_override:?}: {output:?}",
        );
    }
}

#[test]
fn filename_stat_path_rewrite_changes_classification_not_the_candidate() {
    struct StatPath {
        candidate: CompletionCandidate,
        alternate: Option<Vec<u8>>,
        seen: Vec<Vec<u8>>,
    }

    impl Hooks for StatPath {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![self.candidate.clone()],
                options: CompletionOptions {
                    filenames: true,
                    noquote: true,
                    ..Default::default()
                },
                ..Default::default()
            })
        }

        fn rewrite_filename_stat_path(
            &mut self,
            path: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.seen.push(path.to_vec());
            self.alternate.clone()
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let path = |name| {
        let path = dir.path().join(name);
        if cfg!(windows) {
            path.to_str().unwrap().replace('\\', "/").into_bytes()
        } else {
            path.as_os_str().as_encoded_bytes().to_vec()
        }
    };
    let missing = path("unmapped");
    let existing = path("target");
    std::fs::create_dir(dir.path().join("target")).unwrap();
    for (spelling, kind, alternate, marked) in [
        (&missing, None, Some(existing.clone()), true),
        (&missing, None, None, false),
        (&existing, None, None, true),
        (
            &missing,
            Some(CompletionFileKind::RegularFile),
            Some(existing.clone()),
            false,
        ),
    ] {
        let label = Some("candidate label".to_owned());
        let mut hooks = StatPath {
            candidate: match kind {
                Some(kind) => CompletionCandidate::with_file_kind(spelling.clone(), label, kind),
                None => CompletionCandidate::new(spelling.clone(), label),
            },
            alternate,
            seen: Vec::new(),
        };
        let (accepted, _) =
            run_application_filename_completion("complete", "set mark-directories on", &mut hooks);
        let suffix = if marked { b"/" } else { b" " };
        assert_eq!(
            accepted,
            ReadlineResult::Line([spelling.as_slice(), suffix].concat())
        );
        for variables in [
            "set mark-directories on\nset visible-stats off",
            "set mark-directories off\nset visible-stats on",
        ] {
            let (accepted, output) =
                run_application_filename_completion("possible-completions", variables, &mut hooks);
            assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
            let label = if marked {
                "candidate label/"
            } else {
                "candidate label"
            };
            assert!(output.contains(&format!("\r\n{label}\r\n")), "{output:?}");
        }
        let (_, output) = run_application_filename_completion(
            "export-completions",
            "set mark-directories off\nset visible-stats on",
            &mut hooks,
        );
        let exported = [spelling.as_slice(), if marked { b"/\n" } else { b"\n" }].concat();
        assert!(
            output
                .as_bytes()
                .windows(exported.len())
                .any(|bytes| bytes == exported)
        );
        if kind.is_some() {
            assert!(hooks.seen.is_empty());
        } else {
            assert_eq!(hooks.seen, [spelling.as_slice(); 4]);
        }

        hooks.seen.clear();
        run_application_filename_completion(
            "possible-completions",
            "set mark-directories off\nset visible-stats off\nset colored-stats on",
            &mut hooks,
        );
        assert!(
            hooks.seen.is_empty(),
            "coloring must not rewrite the stat path"
        );
    }

    // Both insertion and visible stats pass a basename relative to the typed directory.
    let mut hooks = StatPath {
        candidate: CompletionCandidate::plain(b"unmapped".to_vec()),
        alternate: Some(existing),
        seen: Vec::new(),
    };
    let input = path("unmap");
    assert_eq!(
        complete_line(&input, &mut hooks),
        ReadlineResult::Line(b"unmapped/".to_vec())
    );
    let (_, listing) = run_filename_rewrite(
        &[input.as_slice(), b"\x0f\r"].concat(),
        "possible-completions\nset mark-directories off\nset visible-stats on",
        &mut hooks,
    );
    assert_eq!(listing, "unmapped/\r\n");
    assert_eq!(hooks.seen, [missing.as_slice(); 2]);
}

#[test]
fn filename_stat_path_rewrite_does_not_change_dirnames_matches() {
    struct StatPath {
        file: String,
        directory: String,
        calls: usize,
    }

    impl Hooks for StatPath {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                options: CompletionOptions {
                    dirnames: true,
                    ..Default::default()
                },
                ..Default::default()
            })
        }

        fn rewrite_filename_stat_path(
            &mut self,
            path: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.calls += 1;
            if path.ends_with(b"match-file") {
                Some(self.directory.as_bytes().to_vec())
            } else if path.ends_with(b"match-dir") {
                Some(self.file.as_bytes().to_vec())
            } else {
                None
            }
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("match-file"), b"").unwrap();
    std::fs::create_dir(root.path().join("match-dir")).unwrap();
    std::fs::create_dir(root.path().join("other-dir")).unwrap();
    let parent = root.path().to_str().unwrap().replace('\\', "/");
    let mut hooks = StatPath {
        file: format!("{parent}/match-file"),
        directory: format!("{parent}/match-dir"),
        calls: 0,
    };
    let word = format!("{parent}/match-");
    let input = format!("'{word}'");
    let (accepted, exported) = run_filename_rewrite(
        format!("{input}\x0f\r").as_bytes(),
        "export-completions\nset mark-directories off\nset visible-stats off",
        &mut hooks,
    );
    assert_eq!(accepted, ReadlineResult::Line(input.as_bytes().to_vec()));
    assert_eq!(
        exported,
        format!("1\n{word}\n0:{}\n{}\n", input.len(), hooks.directory)
    );
    assert_eq!(hooks.calls, 0, "directory filtering must not call the hook");
}

#[cfg(unix)]
#[test]
fn filename_stat_path_rewrite_uses_visible_raw_path_for_a_filesystem_alias() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    struct StatPath {
        visible: Vec<u8>,
        alternate: Option<Vec<u8>>,
        calls: usize,
    }

    impl Hooks for StatPath {
        fn rewrite_filename_entry(
            &mut self,
            name: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            (name == b"original-\xff").then(|| b"alias".to_vec())
        }

        fn rewrite_filename_stat_path(
            &mut self,
            path: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(path, self.visible);
            self.calls += 1;
            self.alternate.clone()
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join(OsStr::from_bytes(b"parent-\xfe"));
    std::fs::create_dir(&dir).unwrap();
    let original = dir.join(OsStr::from_bytes(b"original-\xff"));
    let alternate = dir.join(OsStr::from_bytes(b"runner-\xfd"));
    std::fs::create_dir(&original).unwrap();
    std::fs::write(&alternate, b"").unwrap();
    std::fs::set_permissions(&alternate, std::fs::Permissions::from_mode(0o755)).unwrap();
    let parent = dir.as_os_str().as_bytes();
    let input = [parent, b"/al"].concat();
    let listing_input = [input.as_slice(), b"\x0f\r"].concat();
    let mut hooks = StatPath {
        visible: [parent, b"/alias"].concat(),
        alternate: None,
        calls: 0,
    };
    for (alternate, tail, listed) in [
        (None, b"/alias ".as_slice(), "alias\r\n"),
        (
            Some(alternate.as_os_str().as_bytes().to_vec()),
            b"/alias ",
            "alias*\r\n",
        ),
    ] {
        hooks.alternate = alternate;
        assert_eq!(
            complete_line(&input, &mut hooks),
            ReadlineResult::Line([parent, tail].concat())
        );
        let (accepted, listing) = run_filename_rewrite(
            &listing_input,
            "possible-completions\nset mark-directories off\nset visible-stats on",
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(input.clone()));
        assert_eq!(listing, listed);

        let expected_directory_label = "alias\r\n";
        let (_, directory_listing) = run_filename_rewrite(
            &listing_input,
            "possible-completions\nset mark-directories on\nset visible-stats off",
            &mut hooks,
        );
        assert_eq!(directory_listing, expected_directory_label);
    }
    assert!(hooks.calls > 0);
}

#[test]
fn colored_stats_styles_annotated_filename_labels_before_markers() {
    const CHILD: &str = "SUSHLINE_COLORED_STATS_LABELS_TEST";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "colored_stats_styles_annotated_filename_labels_before_markers",
            ])
            .env(CHILD, "1")
            .env("LS_COLORS", "ex=97;46:ln=92:di=01;34")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    use CompletionFileKind::Executable;
    let mut hooks = OptionCompletion {
        options: CompletionOptions {
            filenames: true,
            ..Default::default()
        },
        candidates: vec![
            CompletionCandidate::with_file_kind(
                b"virtual/default-runner".to_vec(),
                None,
                Executable,
            ),
            CompletionCandidate::with_file_kind(
                b"virtual/custom-runner".to_vec(),
                Some("remote runner".to_owned()),
                Executable,
            ),
            CompletionCandidate::with_file_kind(
                b"virtual/styled-runner".to_vec(),
                Some("\x1b[35mstyled runner\x1b[0m".to_owned()),
                Executable,
            ),
            CompletionCandidate::directory(
                b"virtual/directory".to_vec(),
                Some("remote directory".to_owned()),
            ),
            CompletionCandidate::with_file_kind(
                b"virtual/directory-label".to_vec(),
                Some("remote labeled directory/".to_owned()),
                CompletionFileKind::Directory,
            ),
            CompletionCandidate::with_file_kind(
                b"virtual/runner-label".to_vec(),
                Some("remote labeled runner*".to_owned()),
                Executable,
            ),
            CompletionCandidate::with_file_kind(
                b"virtual/runner-slash-label".to_vec(),
                Some("remote runner/".to_owned()),
                Executable,
            ),
            CompletionCandidate::with_file_kind(
                b"virtual/link-label".to_vec(),
                Some("remote link@".to_owned()),
                CompletionFileKind::Symlink {
                    to_directory: false,
                },
            ),
        ],
    };
    let (_, output) = run_application_filename_completion(
        "possible-completions",
        "set colored-stats on\nset visible-stats on\nset mark-directories on",
        &mut hooks,
    );
    let (_, without_visible_stats) = run_application_filename_completion(
        "possible-completions",
        "set colored-stats on\nset visible-stats off\nset mark-directories on",
        &mut hooks,
    );
    assert!(
        without_visible_stats.contains("\x1b[01;34mremote labeled directory\x1b[0m/"),
        "pre-suffixed directory slash must remain outside SGR without visible-stats: {without_visible_stats:?}"
    );
    assert!(
        without_visible_stats.contains("\x1b[97;46mremote runner/\x1b[0m"),
        "slash in an executable display label must remain part of its colored label: {without_visible_stats:?}"
    );

    for expected in [
        "\x1b[97;46mdefault-runner\x1b[0m*",
        "\x1b[97;46mremote runner\x1b[0m*",
        "\x1b[35mstyled runner\x1b[0m*",
        "\x1b[01;34mremote directory\x1b[0m/",
        "\x1b[01;34mremote labeled directory\x1b[0m/",
        "\x1b[97;46mremote labeled runner\x1b[0m*",
        "\x1b[97;46mremote runner/\x1b[0m*",
        "\x1b[92mremote link\x1b[0m@",
    ] {
        assert!(
            output.contains(expected),
            "missing {expected:?}: {output:?}"
        );
    }
}

#[test]
fn application_file_kinds_follow_surviving_rows_and_reject_replacement_edits() {
    use CompletionFileKind::*;

    struct Transform(OptionCompletion);
    impl Hooks for Transform {
        fn complete(
            &mut self,
            request: CompletionRequest,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0.complete(request, editor)
        }

        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            candidates.retain(|candidate| candidate.display_text() != Some("drop"));
            candidates.reverse(); // Put the executable ahead of the directory with the same bytes.
            for candidate in candidates {
                match candidate.display_text() {
                    Some("update display") => candidate.set_display(Some("kept runner".to_owned())),
                    Some("setter edit") => {
                        let mut changed = candidate.replacement_bytes().to_vec();
                        changed.pop();
                        candidate.set_replacement(changed);
                    }
                    Some("in-place edit") => {
                        candidate.replacement.pop();
                    }
                    _ => {}
                }
            }
        }
    }

    let root = tempfile::tempdir().unwrap();
    let parent = root.path().to_str().unwrap().replace('\\', "/");
    let virtual_name = format!("{parent}/virtual");
    let candidate = |suffix, display: &str, kind| {
        CompletionCandidate::with_file_kind(
            format!("{virtual_name}{suffix}").into_bytes(),
            Some(display.to_owned()),
            kind,
        )
    };
    let mut hooks = Transform(OptionCompletion {
        options: CompletionOptions {
            filenames: true,
            ..Default::default()
        },
        candidates: vec![
            candidate("", "losing duplicate", Directory),
            candidate("-c!", "in-place edit", Symlink { to_directory: true }),
            candidate("", "update display", Executable),
            candidate("-drop", "drop", Socket),
            candidate("-b!", "setter edit", Fifo),
            candidate("-a", "kept directory", Directory),
        ],
    });
    let variables = "set mark-directories on\nset visible-stats on";
    let (accepted, output) =
        run_application_filename_completion("export-completions", variables, &mut hooks);
    assert_eq!(accepted, ReadlineResult::Line(b"vi".to_vec()));
    // The exact common-prefix record also uses the winning row's kind.
    let expected = format!(
        "\r\n5\nvi\n0:2\n{virtual_name}*\n{virtual_name}*\n{virtual_name}-a/\n{virtual_name}-b\n{virtual_name}-c\n"
    );
    assert!(output.contains(&expected), "{output:?}");

    let (_, output) =
        run_application_filename_completion("possible-completions", variables, &mut hooks);
    assert!(
        output.contains("kept runner*") && output.contains("kept directory/"),
        "{output:?}"
    );
    assert!(
        !output.contains("losing duplicate") && !output.contains("drop"),
        "{output:?}"
    );
}

#[test]
fn glob_complete_marks_directories_but_glob_expand_does_not() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("alpha-dir")).unwrap();
    let word = format!("{}/al*", dir.path().display());

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(word.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": glob-complete-word")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(format!("{}/alpha-dir/", dir.path().display()).into_bytes())
    );

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(word.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": glob-expand-word")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(format!("{}/alpha-dir", dir.path().display()).into_bytes())
    );
}

#[test]
fn glob_completion_hook_can_expand_non_utf8_patterns() {
    struct ByteGlobHook;

    impl Hooks for ByteGlobHook {
        fn glob_expand(
            &mut self,
            pattern: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<Vec<u8>>> {
            assert_eq!(pattern, b"pre\xff*");
            Some(vec![b"pre\xff-match".to_vec()])
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"pre\xff*".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = ByteGlobHook;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": glob-complete-word")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"pre\xff-match ".to_vec()));
}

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
fn complete_into_braces_prefix_quote_edit_stops_candidate_requoting() {
    struct EditingBracedQuoteHook {
        quote_calls: usize,
    }

    impl Hooks for EditingBracedQuoteHook {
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

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"al".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingBracedQuoteHook { quote_calls: 0 };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": complete-into-braces")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"al!".to_vec()));
    assert_eq!(
        hooks.quote_calls, 1,
        "only the prefix requote may run after its edit cancels the insertion"
    );
}

#[test]
fn complete_into_braces_history_recall_identity_quote_keeps_candidates() {
    struct IdentityBracedQuoteHook {
        quote_calls: usize,
    }

    impl Hooks for IdentityBracedQuoteHook {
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
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.quote_calls += 1;
            None
        }
    }

    let mut history = History::new();
    history.push_bytes(b"al".to_vec());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = IdentityBracedQuoteHook { quote_calls: 0 };
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": complete-into-braces")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alp{ha,ine} ".to_vec()));
    assert_eq!(
        hooks.quote_calls, 3,
        "prefix plus one requote per candidate suffix"
    );
}

#[test]
fn complete_into_braces_noop_undo_in_prefix_quote_keeps_candidates() {
    struct NoopUndoBracedQuoteHook {
        quote_calls: usize,
    }

    impl Hooks for NoopUndoBracedQuoteHook {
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
            // History recall leaves the undo list empty, so this undo is a
            // no-op: replay reports unedited and the assembly must continue.
            if self.quote_calls == 0 {
                editor.undo();
            }
            self.quote_calls += 1;
            None
        }
    }

    let mut history = History::new();
    history.push_bytes(b"al".to_vec());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = NoopUndoBracedQuoteHook { quote_calls: 0 };
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": complete-into-braces")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alp{ha,ine} ".to_vec()));
    assert_eq!(
        hooks.quote_calls, 3,
        "a no-op undo must not stop the braced assembly"
    );
}

#[test]
fn complete_into_braces_noop_invoked_forward_char_in_prefix_quote_keeps_candidates() {
    struct NoopInvokedBracedQuoteHook {
        quote_calls: usize,
    }

    impl Hooks for NoopInvokedBracedQuoteHook {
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
            // Point is already at the end of the recalled `al`, so this
            // forward motion changes neither bytes nor point: replay must
            // report unedited and the assembly must continue.
            if self.quote_calls == 0 {
                assert!(editor.invoke_named_command("forward-char", 1));
            }
            self.quote_calls += 1;
            None
        }
    }

    let mut history = History::new();
    history.push_bytes(b"al".to_vec());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = NoopInvokedBracedQuoteHook { quote_calls: 0 };
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": complete-into-braces")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alp{ha,ine} ".to_vec()));
    assert_eq!(
        hooks.quote_calls, 3,
        "a no-op invoked motion must not stop the braced assembly"
    );
}

#[test]
fn complete_into_braces_effective_invoked_backward_char_in_prefix_quote_cancels() {
    struct EffectiveInvokedBracedQuoteHook {
        quote_calls: usize,
    }

    impl Hooks for EffectiveInvokedBracedQuoteHook {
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
            // Point starts at the end of the recalled `al`, so moving back
            // one character is a real point change: replay must report
            // edited and stop the braced assembly.
            if self.quote_calls == 0 {
                assert!(editor.invoke_named_command("backward-char", 1));
            }
            self.quote_calls += 1;
            None
        }
    }

    let mut history = History::new();
    history.push_bytes(b"al".to_vec());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EffectiveInvokedBracedQuoteHook { quote_calls: 0 };
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": complete-into-braces")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"al".to_vec()));
    assert_eq!(
        hooks.quote_calls, 1,
        "an effective invoked motion must stop the braced assembly"
    );
}

#[test]
fn insert_completions_noop_undo_in_first_quote_keeps_all_candidates() {
    struct NoopUndoInsertQuoteHook {
        quote_calls: usize,
    }

    impl Hooks for NoopUndoInsertQuoteHook {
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
            // History recall leaves the undo list empty, so this undo is a
            // no-op: replay reports unedited and the assembly must continue.
            if self.quote_calls == 0 {
                editor.undo();
            }
            self.quote_calls += 1;
            None
        }
    }

    let mut history = History::new();
    history.push_bytes(b"al".to_vec());
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = NoopUndoInsertQuoteHook { quote_calls: 0 };
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": insert-completions")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alpha alpine ".to_vec()));
    assert_eq!(
        hooks.quote_calls, 2,
        "a no-op undo must not stop the insert-completions assembly"
    );
}

#[test]
fn insert_completions_real_edit_in_first_quote_cancels_insertion() {
    struct EditingInsertQuoteHook {
        quote_calls: usize,
    }

    impl Hooks for EditingInsertQuoteHook {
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

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"al\x0f\r".to_vec())]);
    let mut hooks = EditingInsertQuoteHook { quote_calls: 0 };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": insert-completions")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"al!".to_vec()));
    assert_eq!(
        hooks.quote_calls, 1,
        "a real edit must still stop the insert-completions assembly"
    );
}

#[test]
fn dynamic_history_noop_undo_in_first_line_keeps_remaining_lines() {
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
            }
            self.calls += 1;
            None
        }
    }

    let mut history = History::new();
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
        "every history line must be scanned after a no-op undo"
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

#[derive(Default)]
struct FilenameRewrite {
    response: Option<CompletionResponse>,
    calls: usize,
    entry_calls: usize,
}

impl Hooks for FilenameRewrite {
    fn complete(
        &mut self,
        _: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        self.response.clone()
    }

    fn rewrite_filename_prefix(
        &mut self,
        filename: &[u8],
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        assert_eq!(filename, b"typed-name");
        self.calls += 1;
        Some(b"rea".to_vec())
    }

    fn rewrite_filename_entry(
        &mut self,
        _: &[u8],
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        self.entry_calls += 1;
        None
    }
}

fn run_filename_rewrite(
    input: &[u8],
    command: &str,
    hooks: &mut impl Hooks,
) -> (ReadlineResult, String) {
    run_filename_rewrite_with_inputrc(
        input,
        &format!("\"\\C-o\": {command}\n\"\\C-i\": complete"),
        hooks,
    )
}

fn run_filename_rewrite_with_inputrc(
    input: &[u8],
    inputrc: &str,
    hooks: &mut impl Hooks,
) -> (ReadlineResult, String) {
    let mut terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(input.to_vec())]);
    terminal.columns = 512;
    let mut editor = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor.load_inputrc_str(inputrc).unwrap();
    let accepted = editor.read_line(Prompt::new("probe> "), hooks).unwrap();
    let out = &editor.terminal().out;
    let (_, below_input) = out.split_once("\r\n").unwrap_or_else(|| panic!("{out:?}"));
    let (listing, _) = below_input
        .split_once("probe> ")
        .unwrap_or_else(|| panic!("{out:?}"));
    (accepted, listing.to_owned())
}

#[cfg(unix)]
#[test]
fn filename_rewrite_edit_cancels_completion() {
    use std::os::unix::ffi::OsStrExt;

    struct EditEntry {
        calls: usize,
    }

    impl Hooks for EditEntry {
        fn rewrite_filename_entry(
            &mut self,
            _name: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.calls += 1;
            editor.insert_text(b"!");
            None
        }
    }

    let temp = tempfile::tempdir().unwrap();
    for name in ["alpha", "alpine", "alps"] {
        std::fs::write(temp.path().join(name), b"").unwrap();
    }
    let input = [temp.path().as_os_str().as_bytes(), b"/al"].concat();
    let mut hooks = EditEntry { calls: 0 };
    let result = complete_line(&input, &mut hooks);
    assert_eq!(hooks.calls, 1, "the first edit must stop the filename scan");
    assert_eq!(
        result,
        ReadlineResult::Line([input.as_slice(), b"!"].concat())
    );
}

#[test]
fn filename_rewrite_matches_the_readline_8_3_fixture() {
    const CHILD: &str = "SUSHLINE_FILENAME_REWRITE_TEST";
    if std::env::var_os(CHILD).is_none() {
        // Run the relative-path fixture without changing the test runner's CWD.
        let dir = tempfile::tempdir().unwrap();
        for name in ["real-one", "real-two", "other"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "filename_rewrite_matches_the_readline_8_3_fixture",
            ])
            .current_dir(dir.path())
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let input = b"./typed-name\x0f\t\r";
    let mut hooks = FilenameRewrite::default();
    assert_eq!(
        run_filename_rewrite(input, "export-completions", &mut hooks),
        (
            ReadlineResult::Line(b"./real-".to_vec()),
            "3\n./typed-name\n0:12\n./real-\n./real-one\n./real-two\n".into()
        )
    );
    assert_eq!(hooks.calls, 2);
    assert_eq!(
        run_filename_rewrite(input, "export-completions", &mut ()),
        (
            ReadlineResult::Line(b"./typed-name".to_vec()),
            "0\n./typed-name\n0:12\n".into()
        )
    );
    assert_eq!(
        run_filename_rewrite(
            b"./typed-name\x0f\r",
            "possible-filename-completions",
            &mut hooks
        ),
        (
            ReadlineResult::Line(b"./typed-name".to_vec()),
            "real-one  real-two\r\n".into()
        )
    );
}

#[test]
fn filename_rewrite_only_matches_builtin_fallback_candidates() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("real-file"), "").unwrap();
    std::fs::create_dir(dir.path().join("real-folder")).unwrap();
    let directory = dir.path().display();
    // The filename spans a quote boundary, so the callback must see dequoted bytes.
    let input = format!("'{directory}/typed'-name");
    let keys = format!("{input}\x0f\r");
    let application = format!("{directory}/typed-name-from-app");
    let for_app = || vec![CompletionCandidate::plain(application.as_bytes().to_vec())];
    for (candidates, default, dirnames, plusdirs, calls, expected) in [
        (
            vec![],
            true,
            false,
            false,
            1,
            format!("{directory}/real-f\n{directory}/real-file\n{directory}/real-folder/\n"),
        ),
        (
            vec![],
            false,
            true,
            false,
            1,
            format!("{directory}/real-folder/\n"),
        ),
        (
            for_app(),
            false,
            false,
            true,
            1,
            format!("{directory}/\n{directory}/real-folder/\n{application}\n"),
        ),
        (
            for_app(),
            false,
            false,
            false,
            0,
            format!("{application}\n"),
        ),
    ] {
        let mut hooks = FilenameRewrite {
            response: Some(CompletionResponse {
                common_prefix: None,
                candidates,
                options: CompletionOptions {
                    filenames: true,
                    default,
                    dirnames,
                    plusdirs,
                    ..Default::default()
                },
            }),
            ..Default::default()
        };
        let (accepted, output) =
            run_filename_rewrite(keys.as_bytes(), "export-completions", &mut hooks);
        assert_eq!(accepted, ReadlineResult::Line(input.as_bytes().to_vec()));
        assert_eq!(hooks.calls, calls);
        assert_eq!(hooks.entry_calls, calls * 4); // two entries plus `.` and `..`
        let count = expected.lines().count();
        let word = format!("{directory}/typed-name");
        assert_eq!(
            output,
            format!("{count}\n{word}\n0:{}\n{expected}", input.len())
        );
    }
}

#[test]
fn filename_directory_rewrite_composes_with_completion_word_dequoting() {
    struct Dequote<'a> {
        root: &'a str,
        directories_only: bool,
        lookup_calls: usize,
        directory_calls: usize,
    }

    impl Hooks for Dequote<'_> {
        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            _scope: CompletionWordScope,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            // The fixture pins Meta input policy so its raw 0xff marker reaches
            // the hook unchanged on every host.
            let suffix = context.word.strip_prefix(b"@/\xff").unwrap();
            Some([b"@/".as_slice(), suffix].concat())
        }

        fn rewrite_filename_directory(
            &mut self,
            directory: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.directory_calls += 1;
            let expected = if cfg!(windows) {
                b"@/".as_slice()
            } else {
                b"@"
            };
            assert_eq!(directory, expected);
            Some(self.root.as_bytes().to_vec())
        }

        fn rewrite_completion_word(
            &mut self,
            _: &CompletionContext,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            Some(b"application-only".to_vec())
        }

        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.directories_only.then(|| CompletionResponse {
                options: CompletionOptions {
                    dirnames: true,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }

        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            quote: Option<char>,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.lookup_calls += 1;
            assert_eq!(word, b"@/report f");
            assert_eq!(quote, Some('\''));
            self.directories_only
                .then(|| word.strip_suffix(b"f").unwrap().to_vec())
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("report file"), b"").unwrap();
    std::fs::create_dir(root.path().join("report dir")).unwrap();
    let path = root.path().to_str().unwrap().replace('\\', "/");
    let input = b"'@/\xffreport f";
    for (directories_only, display, inserted) in [
        (false, "report file\r\n", b"'@/report file' ".as_slice()),
        (true, "report dir/\r\n", b"'@/report dir'/"),
    ] {
        let mut hooks = Dequote {
            root: &path,
            directories_only,
            lookup_calls: 0,
            directory_calls: 0,
        };
        let listing_inputrc = "set convert-meta off\nset input-meta on\nset mark-directories on\n\"\\C-o\": possible-completions\n\"\\C-i\": complete";
        let (accepted, listing) = run_filename_rewrite_with_inputrc(
            &[input.as_slice(), b"\x0f\r"].concat(),
            listing_inputrc,
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(input.to_vec()));
        assert_eq!(listing, display);
        let insertion_inputrc =
            "set convert-meta off\nset input-meta on\nset mark-directories on\n\"\\C-o\": complete";
        assert_eq!(
            completion_line_with_inputrc(input, insertion_inputrc, &mut hooks),
            ReadlineResult::Line(inserted.to_vec())
        );
        assert_eq!(hooks.lookup_calls, 2);
        assert_eq!(hooks.directory_calls, 2);
    }
}

#[test]
fn filename_directory_rewrite_dequotes_reopened_filename_scope() {
    struct Dequote {
        replace_percent: bool,
        dequote_contexts: Vec<(CompletionWordScope, CompletionContext)>,
        application_contexts: Vec<CompletionContext>,
        lookup_words: Vec<Vec<u8>>,
    }

    impl Hooks for Dequote {
        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            scope: CompletionWordScope,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            editor.ring_bell();
            self.dequote_contexts.push((scope, context.clone()));
            Some(
                context
                    .word
                    .iter()
                    .map(|byte| {
                        if self.replace_percent && *byte == b'%' {
                            b't'
                        } else {
                            *byte
                        }
                    })
                    .collect(),
            )
        }

        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.application_contexts.push(request.context);
            Some(CompletionResponse {
                options: CompletionOptions {
                    default: true,
                    plusdirs: true,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }

        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            quote: Option<char>,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.lookup_words.push(word.to_vec());
            assert_eq!(quote, Some('\''));
            None
        }
    }

    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("match file"), b"").unwrap();
    let directory = directory.path().to_str().unwrap().replace('\\', "/");

    for (typed_suffix, replace_percent) in [("mat", false), ("ma%", true)] {
        let input = format!("echo 'prefix'x'{directory}/{typed_suffix}");
        let expected_path = format!("{directory}/mat");
        let expected_application_word = format!("prefixx{expected_path}");
        let expected = format!("echo 'prefix'x'{directory}/match file' ");
        let mut hooks = Dequote {
            replace_percent,
            dequote_contexts: Vec::new(),
            application_contexts: Vec::new(),
            lookup_words: Vec::new(),
        };

        assert_eq!(
            complete_line(input.as_bytes(), &mut hooks),
            ReadlineResult::Line(expected.into_bytes())
        );
        assert_eq!(hooks.dequote_contexts.len(), 2);
        let (application_scope, application_context) = &hooks.dequote_contexts[0];
        let (filename_scope, filename_context) = &hooks.dequote_contexts[1];
        assert_eq!(*application_scope, CompletionWordScope::Application);
        assert_eq!(*filename_scope, CompletionWordScope::Filename);
        assert_eq!(
            application_context.word,
            format!("prefixx{directory}/{typed_suffix}").into_bytes()
        );
        assert_eq!(
            filename_context.word,
            format!("{directory}/{typed_suffix}").into_bytes()
        );
        assert!(filename_context.word_start > application_context.word_start);
        assert_eq!(application_context.line, input.as_bytes());
        assert_eq!(filename_context.line, input.as_bytes());
        assert_eq!(
            hooks.application_contexts[0].word,
            expected_application_word.into_bytes()
        );
        assert_eq!(hooks.lookup_words, [expected_path.as_bytes(); 2]);
    }
}

#[cfg(windows)]
#[test]
fn filename_directory_rewrite_dequotes_same_range_windows_filename_context() {
    struct Dequote<'a> {
        root: &'a str,
        calls: Vec<(CompletionWordScope, CompletionContext)>,
    }

    impl Hooks for Dequote<'_> {
        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            scope: CompletionWordScope,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.calls.push((scope, context.clone()));
            (scope == CompletionWordScope::Application).then(|| b"application-only".to_vec())
        }

        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            _quote_character: Option<char>,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(word, br"dir\mat");
            None
        }

        fn rewrite_filename_directory(
            &mut self,
            directory: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(directory, b"dir\\");
            Some(self.root.as_bytes().to_vec())
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("match-file"), b"").unwrap();
    let mut hooks = Dequote {
        root: root.path().to_str().unwrap(),
        calls: Vec::new(),
    };
    let input = br"dir\mat";
    assert_eq!(
        complete_line(input, &mut hooks),
        ReadlineResult::Line(br"dir\match-file ".to_vec())
    );

    assert_eq!(hooks.calls.len(), 2);
    let (application_scope, application) = &hooks.calls[0];
    let (filename_scope, filename) = &hooks.calls[1];
    assert_eq!(*application_scope, CompletionWordScope::Application);
    assert_eq!(*filename_scope, CompletionWordScope::Filename);
    assert_eq!(
        (application.word_start, application.word_end),
        (0, input.len())
    );
    assert_eq!(application.word_start, filename.word_start);
    assert_eq!(application.word_end, filename.word_end);
    assert_eq!(application.word, b"dirmat");
    assert_eq!(filename.word, input);
}

#[test]
fn filename_directory_rewrite_preserves_spelling_and_discovered_kind() {
    struct RewriteDirectory {
        physical: Vec<u8>,
        lookups: Vec<Vec<u8>>,
        stat_paths: Vec<Vec<u8>>,
    }

    impl Hooks for RewriteDirectory {
        fn rewrite_filename_directory(
            &mut self,
            directory: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.lookups.push(directory.to_vec());
            Some(self.physical.clone())
        }

        fn rewrite_filename_stat_path(
            &mut self,
            path: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.stat_paths.push(path.to_vec());
            None
        }
    }

    let root = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let physical = root.path().join({
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(b"physical-\xff")
    });
    #[cfg(not(unix))]
    let physical = root.path().join("physical");
    std::fs::create_dir_all(physical.join("report-dir")).unwrap();

    let spellings = if cfg!(windows) {
        &["@virtual/", "@virtual\\"][..]
    } else {
        &["@virtual/"]
    };
    for typed_dir in spellings {
        let mut hooks = RewriteDirectory {
            physical: physical.as_os_str().as_encoded_bytes().to_vec(),
            lookups: Vec::new(),
            stat_paths: Vec::new(),
        };
        let word = format!("{typed_dir}report-d");
        let candidate = format!("{typed_dir}report-dir");
        // Single quotes keep a native Windows backslash a literal path
        // separator instead of a shell escape in this host-driven fixture.
        let input = format!("'{word}");
        let completion = if cfg!(windows) && candidate.contains('\\') {
            format!("'{candidate}'/")
        } else {
            format!("'{candidate}/")
        };
        assert_eq!(
            complete_line(input.as_bytes(), &mut hooks),
            ReadlineResult::Line(completion.into_bytes())
        );

        let keys = format!("{input}\x0f\r");
        let stats = "\nset mark-directories off\nset visible-stats on";
        let (_, listing) = run_filename_rewrite(
            keys.as_bytes(),
            &format!("possible-completions{stats}"),
            &mut hooks,
        );
        assert_eq!(listing, "report-dir/\r\n");
        let (_, exported) = run_filename_rewrite(
            keys.as_bytes(),
            &format!("export-completions{stats}"),
            &mut hooks,
        );
        assert_eq!(
            exported,
            format!("1\n{word}\n0:{}\n{candidate}/\n", input.len())
        );
        let lookup = if cfg!(windows) {
            typed_dir
        } else {
            &typed_dir[..typed_dir.len() - 1]
        };
        assert_eq!(hooks.lookups, [lookup.as_bytes(); 3]);
        assert!(!hooks.stat_paths.is_empty());
        assert!(
            hooks
                .stat_paths
                .iter()
                .all(|path| path == candidate.as_bytes())
        );
    }
}

#[test]
fn filename_directory_rewrite_changes_only_output_spelling() {
    struct DisplayDirectory {
        original: Vec<u8>,
        output: Vec<u8>,
        stat_paths: Vec<Vec<u8>>,
        stat_alternate: Option<Vec<u8>>,
    }

    impl Hooks for DisplayDirectory {
        fn rewrite_filename_display_directory(
            &mut self,
            directory: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(directory, self.original);
            Some(self.output.clone())
        }

        fn rewrite_filename_stat_path(
            &mut self,
            path: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.stat_paths.push(path.to_vec());
            self.stat_alternate.clone()
        }
    }

    let root = tempfile::tempdir().unwrap();
    let physical = root.path().join("physical dir");
    let missing = root.path().join("missing");
    std::fs::create_dir_all(physical.join("report-dir")).unwrap();
    std::fs::create_dir(physical.join("other-dir")).unwrap();
    assert!(!missing.exists());

    let separator = std::path::MAIN_SEPARATOR;
    let original = format!("{}{separator}", physical.display());
    let word = format!("{original}report-d");
    let input = format!("'{word}");
    let keys = format!("{input}\x0f\r");
    for output in [
        format!("{}{separator}", missing.display()).into_bytes(),
        Vec::new(),
        #[cfg(unix)]
        [
            root.path().as_os_str().as_encoded_bytes(),
            b"/missing-\xff/",
        ]
        .concat(),
    ] {
        let candidate = [output.as_slice(), b"report-dir"].concat();
        let removed_prefix = output.is_empty();
        let mut hooks = DisplayDirectory {
            original: original.as_bytes().to_vec(),
            output,
            stat_paths: Vec::new(),
            stat_alternate: None,
        };
        let run = |command, hooks: &mut DisplayDirectory| {
            let (accepted, text) = run_filename_rewrite(
                keys.as_bytes(),
                &format!("{command}\nset mark-directories off\nset visible-stats on"),
                hooks,
            );
            assert_eq!(accepted, ReadlineResult::Line(input.as_bytes().to_vec()));
            text
        };
        assert_eq!(run("possible-completions", &mut hooks), "report-dir/\r\n");
        let exported = |suffix| {
            // MemoryTerminal renders raw output bytes lossily; the hook sees them intact.
            let spelling = String::from_utf8_lossy(&candidate);
            format!("1\n{word}\n0:{}\n{spelling}{suffix}\n", input.len())
        };
        assert_eq!(run("export-completions", &mut hooks), exported("/"));
        assert_eq!(hooks.stat_paths, [candidate.as_slice(); 2]);

        // Overriding classification must not substitute the alternate spelling.
        hooks.stat_alternate = Some(missing.as_os_str().as_encoded_bytes().to_vec());
        assert_eq!(run("export-completions", &mut hooks), exported(""));

        if removed_prefix {
            hooks.stat_alternate = None;
            assert_eq!(
                completion_line(input.as_bytes(), "menu-complete", &mut hooks),
                ReadlineResult::Line(b"'report-dir/".to_vec())
            );
        }
    }
}

#[test]
fn filename_directory_rewrite_respects_builtin_fallback() {
    #[derive(Default)]
    struct RewriteDirectory {
        alternate: Option<Vec<u8>>,
        display: Option<Vec<u8>>,
        displays: usize,
        response: Option<CompletionResponse>,
        lookups: usize,
        prefixes: usize,
    }

    impl Hooks for RewriteDirectory {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.response.clone()
        }

        fn rewrite_filename_directory(
            &mut self,
            _: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.lookups += 1;
            self.alternate.clone()
        }

        fn rewrite_filename_display_directory(
            &mut self,
            _: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.displays += 1;
            self.display.clone()
        }

        fn rewrite_filename_prefix(
            &mut self,
            _: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.prefixes += 1;
            None
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("report-dir")).unwrap();
    let dir = root.path().to_str().unwrap().replace('\\', "/");
    let word = format!("{dir}/report-d");
    let keys = format!("'{word}\x0f\r");
    let export = |hooks: &mut RewriteDirectory| {
        run_filename_rewrite(keys.as_bytes(), "export-completions", hooks).1
    };
    let (_, default) = run_filename_rewrite(keys.as_bytes(), "export-completions", &mut ());
    assert!(
        default.ends_with(&format!("\n{dir}/report-dir/\n")),
        "{default:?}"
    );

    let mut hooks = RewriteDirectory {
        response: Some(CompletionResponse {
            options: CompletionOptions {
                dirnames: true,
                ..Default::default()
            },
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(export(&mut hooks), default);
    assert_eq!(hooks.displays, 1);
    assert_eq!((hooks.lookups, hooks.prefixes), (1, 1));

    hooks.alternate = Some(
        root.path()
            .join("missing")
            .as_os_str()
            .as_encoded_bytes()
            .to_vec(),
    );
    assert!(export(&mut hooks).starts_with("0\n"));
    assert_eq!((hooks.lookups, hooks.prefixes, hooks.displays), (2, 1, 2));

    hooks.alternate = None;
    let displayed = format!("{dir}/missing/");
    hooks.display = Some(displayed.as_bytes().to_vec());
    std::fs::write(root.path().join("report-data"), b"").unwrap();
    let output = export(&mut hooks);
    assert!(output.starts_with("1\n"), "{output:?}");
    assert!(
        output.ends_with(&format!("\n{displayed}report-dir/\n")),
        "{output:?}"
    );
    assert_eq!((hooks.lookups, hooks.prefixes, hooks.displays), (3, 2, 3));

    hooks.response.as_mut().unwrap().candidates =
        vec![CompletionCandidate::plain(b"provided".to_vec())];
    assert!(export(&mut hooks).ends_with("\nprovided\n"));
    assert_eq!((hooks.lookups, hooks.prefixes, hooks.displays), (3, 2, 3));
}

#[cfg(unix)]
#[test]
fn filename_entry_rewrite_matches_and_inserts_aliases_with_original_metadata() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    struct Rewrite<'a>(&'a str);

    impl Hooks for Rewrite<'_> {
        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            _: Option<char>,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            let suffix = word.strip_prefix(b"@/")?;
            Some([self.0.as_bytes(), suffix].concat())
        }

        fn rewrite_filename_prefix(
            &mut self,
            prefix: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            (prefix == b"typed").then(|| b"alias-".to_vec())
        }

        fn rewrite_filename_entry(
            &mut self,
            name: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            let alias: &[u8] = match name {
                b".raw-\xff" => b"alias-run-\xfe",
                b"raw-dir" => b"alias-dir",
                b"raw-file" => b".alias-hidden",
                b"." => b"current",
                _ => return None,
            };
            Some(alias.to_vec())
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join(OsStr::from_bytes(b".raw-\xff"));
    std::fs::write(&executable, "").unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::create_dir(directory.path().join("raw-dir")).unwrap();
    std::fs::write(directory.path().join("raw-file"), "").unwrap();
    let parent = format!("{}/", directory.path().display());
    let mut hooks = Rewrite(&parent);

    // Both typed-side rewrites compose with entry rewriting. Export retains
    // the typed directory spelling and the original file metadata.
    let export = "export-completions\nset match-hidden-files off\nset visible-stats on";
    let (_, listing) = run_filename_rewrite(b"@/typed\x0f\r", export, &mut hooks);
    assert_eq!(
        listing,
        "3\n@/typed\n0:7\n@/alias-\n@/alias-dir\n@/alias-run-�\n"
    );

    // Hidden-file policy sees the rewritten names even with an empty prefix.
    let keys = format!("{parent}\x0f\r");
    let (_, listing) = run_filename_rewrite(keys.as_bytes(), export, &mut hooks);
    assert_eq!(
        listing,
        format!(
            "4\n{parent}\n0:{}\n{parent}\n{parent}alias-dir\n{parent}alias-run-�\n{parent}current\n",
            parent.len()
        )
    );
    let keys = format!("{parent}.alias\x0f\r");
    let (_, listing) = run_filename_rewrite(keys.as_bytes(), export, &mut hooks);
    assert!(
        listing.ends_with(&format!("{parent}.alias-hidden\n")),
        "{listing:?}"
    );

    let keys = format!("{parent}alias-d\x0f\r");
    let (_, listing) = run_filename_rewrite(
        keys.as_bytes(),
        "possible-filename-completions\nset colored-stats on\nset mark-directories on",
        &mut hooks,
    );
    assert!(
        listing.contains("malias-dir\x1b[0m") && !listing.contains("malias-dir\x1b[0m/"),
        "{listing:?}"
    );

    for (prefix, tail) in [
        (b"alias-d", b"alias-dir ".as_slice()),
        (b"alias-r", b"alias-run-\xfe "),
    ] {
        assert_eq!(
            complete_line(&[parent.as_bytes(), prefix].concat(), &mut hooks),
            ReadlineResult::Line([parent.as_bytes(), tail].concat())
        );
    }
}

fn assert_filename_collision(hooks: &mut impl Hooks, root: &std::path::Path, tail: &str) {
    let parent = root.to_str().unwrap().replace('\\', "/");
    let word = format!("{parent}/ali");
    let keys = format!("{word}\x0f\r");
    let suffix = if tail.ends_with('/') { "" } else { " " };
    assert_eq!(
        complete_line(word.as_bytes(), hooks),
        ReadlineResult::Line(format!("{parent}/{tail}{suffix}").into_bytes())
    );
    let (_, listing) = run_filename_rewrite(
        keys.as_bytes(),
        "possible-completions\nset mark-directories on",
        hooks,
    );
    assert_eq!(listing, format!("{tail}\r\n"));
    let (_, exported) = run_filename_rewrite(
        keys.as_bytes(),
        "export-completions\nset mark-directories on",
        hooks,
    );
    assert_eq!(
        exported,
        format!("1\n{word}\n0:{}\n{parent}/{tail}\n", word.len())
    );
}

#[test]
fn filename_entry_rewrite_collision_keeps_the_first_regular_file() {
    struct RewriteDot;
    impl Hooks for RewriteDot {
        fn rewrite_filename_entry(
            &mut self,
            name: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            (name == b".").then(|| b"alias".to_vec())
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("alias"), b"").unwrap();
    assert_filename_collision(&mut RewriteDot, root.path(), "alias");
}

#[test]
fn filename_entry_rewrite_collision_tracks_filtered_and_duplicate_rows() {
    #[derive(Default)]
    struct RewriteFile {
        preserve_duplicates: bool,
        remove_directory: bool,
        file_first: Option<bool>,
    }
    impl Hooks for RewriteFile {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                options: CompletionOptions {
                    default: true,
                    preserve_duplicates: self.preserve_duplicates,
                    ..Default::default()
                },
                ..Default::default()
            })
        }

        fn rewrite_filename_entry(
            &mut self,
            name: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            if matches!(name, b"alias" | b"raw-file") {
                self.file_first.get_or_insert(name == b"raw-file");
            }
            (name == b"raw-file").then(|| b"alias".to_vec())
        }

        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            // Put the unchanged directory first regardless of read_dir order.
            assert_eq!(candidates.len(), 2);
            if self.file_first.take().unwrap() {
                candidates.swap(0, 1);
            }
            if self.remove_directory {
                candidates.remove(0);
            }
            // Markers must come from metadata, not the generated display text.
            for row in candidates {
                row.set_display(None);
            }
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("alias")).unwrap();
    std::fs::write(root.path().join("raw-file"), b"").unwrap();
    let mut hooks = RewriteFile::default();
    assert_filename_collision(&mut hooks, root.path(), "alias/");
    hooks.remove_directory = true;
    assert_filename_collision(&mut hooks, root.path(), "alias/");

    hooks.remove_directory = false;
    hooks.preserve_duplicates = true;
    let parent = root.path().to_str().unwrap().replace('\\', "/");
    let word = format!("{parent}/ali");
    let alias = format!("{parent}/alias");
    let (_, exported) = run_filename_rewrite(
        format!("{word}\x0f\r").as_bytes(),
        "export-completions\nset mark-directories on",
        &mut hooks,
    );
    assert_eq!(
        exported,
        format!(
            "3\n{word}\n0:{}\n{alias}/\n{alias}/\n{alias}/\n",
            word.len()
        )
    );
    let (_, listing) = run_filename_rewrite(
        format!("{word}\x0f\r").as_bytes(),
        "possible-completions\nset mark-directories on",
        &mut hooks,
    );
    assert_eq!(listing, "alias/  alias/\r\n");
    let accepted = completion_line(
        format!("{word}\x0f").as_bytes(),
        "menu-complete",
        &mut hooks,
    );
    assert_eq!(
        accepted,
        ReadlineResult::Line(format!("{alias}/").into_bytes())
    );
}

#[test]
fn filename_entry_rewrite_hook_created_rows_fall_back_to_spelling_stats() {
    struct Hook {
        mode: u8,
        file_first: Option<bool>,
    }
    impl Hooks for Hook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                options: CompletionOptions {
                    default: true,
                    preserve_duplicates: true,
                    ..Default::default()
                },
                ..Default::default()
            })
        }

        fn rewrite_filename_entry(
            &mut self,
            name: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            if matches!(name, b"alias" | b"raw-file") {
                self.file_first.get_or_insert(name == b"raw-file");
            }
            (name == b"raw-file").then(|| b"alias".to_vec())
        }

        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            // Put the unchanged directory first regardless of read_dir order.
            assert_eq!(candidates.len(), 2);
            if self.file_first.take().unwrap() {
                candidates.swap(0, 1);
            }
            let alias_bytes = candidates[0].replacement.clone();
            match self.mode {
                // A fresh push with the same spelling must not inherit the
                // rewritten file's metadata.
                0 => candidates.push(CompletionCandidate::plain(alias_bytes)),
                // Removing the rewritten row frees its buffer; a new row with
                // the same bytes must still fall back even if the allocator
                // reuses the address. The spare capacity distinguishes them.
                1 => {
                    candidates.remove(1);
                    candidates.push(CompletionCandidate::plain(alias_bytes));
                }
                // Replacing the buffer with an identical spelling is a new
                // row, not a move, so it falls back to spelling stats.
                2 => candidates[1].set_replacement(alias_bytes),
                _ => unreachable!(),
            }
            // Markers must come from metadata, not the generated display text.
            for row in candidates {
                row.set_display(None);
            }
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("alias")).unwrap();
    std::fs::write(root.path().join("raw-file"), b"").unwrap();
    let parent = root.path().to_str().unwrap().replace('\\', "/");
    let word = format!("{parent}/ali");
    let alias = format!("{parent}/alias");
    for (mode, expected) in [
        (
            0,
            format!(
                "4\n{word}\n0:{}\n{alias}/\n{alias}/\n{alias}/\n{alias}/\n",
                word.len()
            ),
        ),
        (
            1,
            format!(
                "3\n{word}\n0:{}\n{alias}/\n{alias}/\n{alias}/\n",
                word.len()
            ),
        ),
        (
            2,
            format!(
                "3\n{word}\n0:{}\n{alias}/\n{alias}/\n{alias}/\n",
                word.len()
            ),
        ),
    ] {
        let mut hooks = Hook {
            mode,
            file_first: None,
        };
        let (_, exported) = run_filename_rewrite(
            format!("{word}\x0f\r").as_bytes(),
            "export-completions\nset mark-directories on",
            &mut hooks,
        );
        assert_eq!(exported, expected, "mode {mode}");
    }
}

#[derive(Default)]
struct FilenameLookupRewrite {
    application_word: Option<Vec<u8>>,
    rewritten_word: Option<Vec<u8>>,
    complete_response: Option<CompletionResponse>,
    default_response: Option<CompletionResponse>,
    seen: Vec<Vec<u8>>,
    seen_quote_characters: Vec<Option<char>>,
    context: Option<CompletionContext>,
}

impl Hooks for FilenameLookupRewrite {
    fn rewrite_completion_word(
        &mut self,
        _: &CompletionContext,
        _: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        self.application_word.clone()
    }

    fn complete(
        &mut self,
        request: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        self.context = Some(request.context);
        self.complete_response.clone()
    }

    fn default_complete(
        &mut self,
        _: &CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        self.default_response.clone()
    }

    fn rewrite_filename_lookup_word(
        &mut self,
        word: &[u8],
        quote_character: Option<char>,
        _: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        self.seen.push(word.to_vec());
        self.seen_quote_characters.push(quote_character);
        self.rewritten_word.clone()
    }
}

#[test]
fn filename_lookup_word_rewrite_preserves_source_and_quote_context() {
    let directory = tempfile::tempdir().unwrap();
    for name in ["real-one", "real-two"] {
        std::fs::write(directory.path().join(name), "").unwrap();
    }
    std::fs::create_dir(directory.path().join("real-folder")).unwrap();
    let lookup = directory
        .path()
        .join("real-")
        .to_string_lossy()
        .as_bytes()
        .to_vec();

    let mut hooks = FilenameLookupRewrite {
        application_word: Some(b"app:typed-name".to_vec()),
        rewritten_word: Some(lookup),
        ..Default::default()
    };
    let (accepted, listing) =
        run_filename_rewrite(b"'@/typed-name\x0f\r", "export-completions", &mut hooks);
    assert_eq!(accepted, ReadlineResult::Line(b"'@/typed-name".to_vec()));
    assert_eq!(hooks.seen, [b"@/typed-name".to_vec()]);
    assert_eq!(hooks.seen_quote_characters, [Some('\'')]);
    let context = hooks.context.expect("programmable completion context");
    assert_eq!(context.line, b"'@/typed-name");
    assert_eq!(context.word, b"app:typed-name");
    assert_eq!(context.word_start, 0);
    assert_eq!(context.word_end, 13);
    assert_eq!(context.quote_character, Some('\''));
    assert!(context.found_quote);
    assert_eq!(
        listing,
        "4\n@/typed-name\n0:13\n@/real-\n@/real-folder/\n@/real-one\n@/real-two\n"
    );

    let mut hooks = FilenameLookupRewrite {
        rewritten_word: Some(
            directory
                .path()
                .join("real-")
                .to_string_lossy()
                .as_bytes()
                .to_vec(),
        ),
        ..Default::default()
    };
    let (accepted, _) =
        run_filename_rewrite(b"\"@/typed-name\x0f\r", "export-completions", &mut hooks);
    assert_eq!(accepted, ReadlineResult::Line(b"\"@/typed-name".to_vec()));
    assert_eq!(hooks.seen_quote_characters, [Some('\"')]);

    let mut hooks = FilenameLookupRewrite {
        rewritten_word: Some(
            directory
                .path()
                .join("real-")
                .to_string_lossy()
                .as_bytes()
                .to_vec(),
        ),
        complete_response: Some(CompletionResponse {
            options: CompletionOptions {
                dirnames: true,
                ..Default::default()
            },
            ..Default::default()
        }),
        ..Default::default()
    };
    let (accepted, listing) =
        run_filename_rewrite(b"@/typed-name\x0f\r", "export-completions", &mut hooks);
    assert_eq!(accepted, ReadlineResult::Line(b"@/typed-name".to_vec()));
    assert_eq!(hooks.seen, [b"@/typed-name".to_vec()]);
    assert_eq!(hooks.seen_quote_characters, [None]);
    assert!(listing.contains("@/real-folder/\n"));
    assert!(!listing.contains("@/real-one"));

    let default_directory = tempfile::tempdir().unwrap();
    for name in ["plain-one", "plain-two"] {
        std::fs::write(default_directory.path().join(name), "").unwrap();
    }
    let default_word = default_directory
        .path()
        .to_string_lossy()
        .replace('\\', "/");
    let default_word = format!("{default_word}/plain");
    let input = format!("'{default_word}\x0f\r");
    let mut hooks = FilenameLookupRewrite::default();
    let (accepted, listing) =
        run_filename_rewrite(input.as_bytes(), "export-completions", &mut hooks);
    assert_eq!(
        accepted,
        ReadlineResult::Line(input.as_bytes()[..input.len() - 2].to_vec())
    );
    assert_eq!(hooks.seen, [default_word.as_bytes().to_vec()]);
    assert!(listing.contains(&format!(
        "{default_word}-\n{default_word}-one\n{default_word}-two\n"
    )));

    let mut hooks = FilenameLookupRewrite {
        rewritten_word: Some(
            directory
                .path()
                .join("real-")
                .to_string_lossy()
                .as_bytes()
                .to_vec(),
        ),
        ..Default::default()
    };
    let (accepted, _) =
        run_filename_rewrite(b"@/typed-name\x0f\t\r", "export-completions", &mut hooks);
    assert_eq!(accepted, ReadlineResult::Line(b"@/real-".to_vec()));
    assert_eq!(
        hooks.seen,
        [b"@/typed-name".to_vec(), b"@/typed-name".to_vec()]
    );
}

#[cfg(unix)]
#[test]
fn rewritten_directory_alias_keeps_metadata_for_insertion_listing_and_export() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct AliasLookup {
        root: Vec<u8>,
        replacement: Option<Vec<u8>>,
    }

    impl Hooks for AliasLookup {
        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            _quote_character: Option<char>,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            let suffix = word.strip_prefix(b"@/")?;
            let mut path = self.root.clone();
            path.push(b'/');
            path.extend_from_slice(suffix);
            Some(path)
        }

        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            if let Some(replacement) = &self.replacement {
                for candidate in candidates {
                    candidate.set_replacement(replacement.clone());
                    candidate.set_display(None);
                }
            }
        }
    }

    fn run(
        input: &[u8],
        command: &str,
        variables: &str,
        hooks: &mut AliasLookup,
    ) -> (ReadlineResult, String) {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(input.to_vec())]);
        let config = Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        };
        let mut editor = Editor::new(config, terminal, History::new());
        editor
            .load_inputrc_str(&format!("{variables}\n\"\\C-o\": {command}"))
            .unwrap();
        let result = editor.read_line(Prompt::new("probe> "), hooks).unwrap();
        (result, editor.terminal().out.clone())
    }

    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("child"), "").unwrap();
    symlink(&folder, directory.path().join("link")).unwrap();
    let mut hooks = AliasLookup {
        root: directory.path().as_os_str().as_bytes().to_vec(),
        replacement: None,
    };

    let (accepted, _) = run(
        b"@/fol\x0f\x0f\r",
        "complete",
        "set mark-directories on",
        &mut hooks,
    );
    assert_eq!(accepted, ReadlineResult::Line(b"@/folder/child ".to_vec()));

    for (mark_symlinked, expected) in [("on", b"@/link/".as_slice()), ("off", b"@/link")] {
        let (accepted, _) = run(
            b"@/li\x0f\r",
            "complete",
            &format!("set mark-directories on\nset mark-symlinked-directories {mark_symlinked}"),
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(expected.to_vec()));
    }

    for command in ["possible-completions", "export-completions"] {
        let (accepted, output) = run(
            b"@/fol\x0f\r",
            command,
            "set mark-directories off\nset visible-stats on",
            &mut hooks,
        );
        assert_eq!(accepted, ReadlineResult::Line(b"@/fol".to_vec()));
        assert!(output.contains("folder/"), "{command}: {output:?}");
    }

    let executable = directory.path().join("filtered-executable");
    std::fs::write(&executable, "").unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    hooks.replacement = Some(executable.as_os_str().as_bytes().to_vec());
    let (_, output) = run(
        b"@/fol\x0f\r",
        "export-completions",
        "set mark-directories off\nset visible-stats on",
        &mut hooks,
    );
    assert!(output.contains("filtered-executable*"), "{output:?}");
}

#[test]
fn filename_lookup_edits_stop_matching_and_export() {
    struct Provider(Option<CompletionOptions>);
    impl Hooks for Provider {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.0.take().map(|options| CompletionResponse {
                options,
                ..Default::default()
            })
        }
        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            _: Option<char>,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(word, b"mat");
            assert_eq!(editor.snapshot().line, b"mat");
            editor.insert_text(b"ch");
            Some(b"stale".to_vec())
        }
        fn rewrite_filename_directory(
            &mut self,
            _: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            panic!("stale filesystem lookup")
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
    for (command, options) in [
        ("complete-filename", None),
        ("glob-complete-word", None),
        (
            "export-completions",
            Some(CompletionOptions {
                dirnames: true,
                ..Default::default()
            }),
        ),
        (
            "complete",
            Some(CompletionOptions {
                plusdirs: true,
                ..Default::default()
            }),
        ),
    ] {
        assert_eq!(
            completion_line(b"mat", command, &mut Provider(options)),
            ReadlineResult::Line(b"match".to_vec()),
            "{command}"
        );
    }
}

#[test]
fn filename_lookup_configuration_applies_before_matching_even_for_glob_fallback() {
    struct Provider {
        path: Vec<u8>,
        declined: bool,
    }
    impl Hooks for Provider {
        fn dequote_completion_word(
            &mut self,
            _: &CompletionContext,
            _: CompletionWordScope,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            Some(b"semantic".to_vec())
        }
        fn glob_expand(
            &mut self,
            pattern: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<Vec<u8>>> {
            assert_eq!(pattern, b"alias/ma");
            self.declined = true;
            None
        }
        fn rewrite_filename_lookup_word(
            &mut self,
            word: &[u8],
            quote: Option<char>,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            if self.declined {
                assert_eq!(word, b"alias/ma");
                assert_eq!(quote, None);
            } else {
                assert_eq!(word, b"semantic");
                assert_eq!(quote, Some('"'));
            }
            editor.ring_bell();
            editor
                .bind_api()
                .apply_line("set completion-ignore-case on")
                .unwrap();
            Some(self.path.clone())
        }
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Match"), "").unwrap();
    for command in ["complete", "glob-complete-word"] {
        let mut hooks = Provider {
            path: dir.path().join("ma").to_string_lossy().as_bytes().to_vec(),
            declined: false,
        };
        assert_eq!(
            completion_line(b"\"alias/ma", command, &mut hooks),
            ReadlineResult::Line(b"\"alias/Match\" ".to_vec()),
            "{command}"
        );
        assert_eq!(hooks.declined, command == "glob-complete-word");
    }
}

#[test]
fn filename_lookup_word_rewrite_runs_only_for_builtin_fallbacks() {
    let app_candidate = CompletionCandidate::plain(b"from-app".to_vec());
    for (complete_response, default_response) in [
        (
            Some(CompletionResponse {
                candidates: vec![app_candidate.clone()],
                ..Default::default()
            }),
            None,
        ),
        (
            Some(CompletionResponse {
                options: CompletionOptions {
                    bashdefault: true,
                    ..Default::default()
                },
                ..Default::default()
            }),
            Some(CompletionResponse {
                candidates: vec![app_candidate.clone()],
                ..Default::default()
            }),
        ),
        (
            Some(CompletionResponse {
                candidates: vec![app_candidate],
                options: CompletionOptions {
                    plusdirs: true,
                    ..Default::default()
                },
                ..Default::default()
            }),
            None,
        ),
    ] {
        let mut hooks = FilenameLookupRewrite {
            rewritten_word: Some(b"rewritten".to_vec()),
            complete_response,
            default_response,
            ..Default::default()
        };
        run_filename_rewrite(b"typed-name\x0f\r", "export-completions", &mut hooks);
        assert!(
            hooks.seen.is_empty(),
            "application candidates must not be rewritten"
        );
    }

    let mut hooks = FilenameLookupRewrite {
        rewritten_word: Some(b"rewritten".to_vec()),
        ..Default::default()
    };
    run_filename_rewrite(b"typed-name\x0f\r", "export-completions", &mut hooks);
    assert_eq!(hooks.seen, [b"typed-name".to_vec()]);
}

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

#[test]
fn completion_picker_sees_default_sorted_deduplicated_candidates() {
    struct Picker {
        seen: Option<Vec<Vec<u8>>>,
        line: Option<Vec<u8>>,
        point: Option<usize>,
        word: Option<Vec<u8>>,
        completion_type: Option<CompletionType>,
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

    let mut hooks = Picker {
        seen: None,
        line: None,
        point: None,
        word: None,
        completion_type: None,
    };
    // Single common-prefix insertion would otherwise hide the finalized order;
    // returning `None` keeps the normal path while recording the context.
    let input = b"cmd ";
    assert_eq!(
        complete_line(input, &mut hooks),
        ReadlineResult::Line(b"cmd ".to_vec())
    );
    assert_eq!(
        hooks.seen,
        Some(vec![b"aaa".to_vec(), b"bbb".to_vec(), b"ccc".to_vec()])
    );
    assert_eq!(hooks.line.as_deref(), Some(b"cmd ".as_slice()));
    assert_eq!(hooks.point, Some(4));
    assert_eq!(hooks.word.as_deref(), Some(b"".as_slice()));
    assert_eq!(hooks.completion_type, Some(CompletionType::Complete));
}

#[test]
fn completion_picker_respects_unsorted_and_duplicate_options() {
    struct Picker {
        seen: Option<Vec<Vec<u8>>>,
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
                    nosort: true,
                    preserve_duplicates: true,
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
            None
        }
    }

    let mut hooks = Picker { seen: None };
    let input = b"cmd ";
    assert_eq!(
        complete_line(input, &mut hooks),
        ReadlineResult::Line(input.to_vec())
    );
    assert_eq!(
        hooks.seen,
        Some(vec![
            b"ccc".to_vec(),
            b"aaa".to_vec(),
            b"bbb".to_vec(),
            b"aaa".to_vec()
        ])
    );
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
