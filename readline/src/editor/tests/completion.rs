use super::*;
use crate::HookEditor;
use crate::completion::builtin::glob_enumerate;

fn list_completions(
    line: &mut Editor<MemoryTerminal>,
    response: &CompletionResponse,
    check_signals: impl FnMut() -> Option<i32>,
) -> ReadlineResult {
    struct ListHook<'a, F> {
        response: &'a CompletionResponse,
        check_signals: F,
    }
    impl<F: FnMut() -> Option<i32>> Hooks for ListHook<'_, F> {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(self.response.clone())
        }

        fn check_signals(&mut self, _editor: &mut HookEditor<'_>) -> Option<i32> {
            (self.check_signals)()
        }
    }
    line.terminal
        .events
        .push_front(TerminalEvent::Bytes(b"\x1b?".to_vec()));
    line.terminal.events.push_back(TerminalEvent::Eof);
    line.read_line(
        Prompt::new("> "),
        &mut ListHook {
            response,
            check_signals,
        },
    )
    .unwrap()
}

#[test]
fn revert_line_restores_initial_prefill() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"X".to_vec()),
        TerminalEvent::Bytes(vec![0x1b, b'r']),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.pending_initial_line = Some(b"seed".to_vec());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("seed".as_bytes().to_vec()));
}

#[test]
fn default_filename_completion_generates_candidates() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("alpha-file");
    std::fs::write(&file, "").unwrap();
    let word = format!("{}/alp", dir.path().display());
    let line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let response = complete_filenames_bytes(
        word.as_bytes(),
        &FilenameOptions::from_variables(&line.variables),
        &mut (),
    );
    assert_eq!(response.candidates.len(), 1);
    assert!(response.candidates[0].replacement.ends_with(b"alpha-file"));
}

#[cfg(unix)]
#[test]
fn export_completions_uses_duplicates_to_compute_the_prefix() {
    use crate::completion::{CompletionCandidate, CompletionOptions, CompletionResponse};

    struct Hook;
    impl Hooks for Hook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                common_prefix: None,
                candidates: [
                    b"./match-\xc3\xa9".as_slice(),
                    b"./match-\xc3x",
                    b"./match-\xc3\xaa",
                    b"./match-\xc3\xa9",
                ]
                .into_iter()
                .map(|bytes| CompletionCandidate::plain(bytes.to_vec()))
                .collect(),
                options: CompletionOptions {
                    filenames: true,
                    ..Default::default()
                },
            })
        }
    }

    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"probe ./mat\x0f\r".to_vec())])
            .with_utf8_byte_io();
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set mark-directories off\n\"\\C-o\": export-completions")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut Hook).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"probe ./mat".to_vec()));
    // MemoryTerminal renders invalid bytes lossily; the oracle checks raw bytes.
    assert!(
        line.terminal()
            .out
            .contains("\r\n4\n./mat\n6:11\n./match-\n./match-�x\n./match-é\n./match-ê\n"),
        "{:?}",
        line.terminal().out
    );
}

#[cfg(unix)]
#[test]
fn export_completions_uses_response_common_prefix_override() {
    use crate::completion::{CompletionCandidate, CompletionOptions, CompletionResponse};

    struct Hook;
    impl Hooks for Hook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: [b"./match-alpha".as_slice(), b"./match-alphabet"]
                    .into_iter()
                    .map(|bytes| CompletionCandidate::plain(bytes.to_vec()))
                    .collect(),
                common_prefix: Some(b"./match-".to_vec()),
                options: CompletionOptions {
                    filenames: true,
                    ..Default::default()
                },
            })
        }
    }

    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"probe ./mat\x0f\r".to_vec())])
            .with_utf8_byte_io();
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set mark-directories off\n\"\\C-o\": export-completions")
        .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut Hook).unwrap(),
        ReadlineResult::Line(b"probe ./mat".to_vec())
    );
    assert!(
        line.terminal()
            .out
            .contains("\r\n3\n./mat\n6:11\n./match-\n./match-alpha\n./match-alphabet\n")
    );
}

#[cfg(unix)]
#[test]
fn export_completions_can_preserve_duplicate_replacements() {
    use crate::completion::{CompletionCandidate, CompletionOptions, CompletionResponse};

    struct Hook(bool);
    impl Hooks for Hook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: [b"./match-alpha".as_slice(), b"./match-alpha"]
                    .into_iter()
                    .map(|bytes| CompletionCandidate::plain(bytes.to_vec()))
                    .collect(),
                options: CompletionOptions {
                    preserve_duplicates: self.0,
                    ..Default::default()
                },
                ..CompletionResponse::default()
            })
        }
    }

    for (preserve_duplicates, expected) in [(false, 1), (true, 3)] {
        let terminal =
            MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"probe ./mat\x0f\r".to_vec())])
                .with_utf8_byte_io();
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("\"\\C-o\": export-completions")
            .unwrap();
        assert_eq!(
            line.read_line(Prompt::new("> "), &mut Hook(preserve_duplicates))
                .unwrap(),
            ReadlineResult::Line(b"probe ./mat".to_vec())
        );
        assert_eq!(
            line.terminal().out.matches("./match-alpha").count(),
            expected
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn filename_completion_preserves_non_utf8_names_as_raw_bytes() {
    use std::os::unix::ffi::OsStringExt;
    let dir = tempfile::tempdir().unwrap();
    let name = std::ffi::OsString::from_vec(vec![b'a', 0xff, b'b']);
    std::fs::write(dir.path().join(&name), "").unwrap();
    let word = format!("{}/a", dir.path().display());
    let line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let response = complete_filenames_bytes(
        word.as_bytes(),
        &FilenameOptions::from_variables(&line.variables),
        &mut (),
    );
    assert_eq!(response.candidates.len(), 1);
    assert!(
        response.candidates[0]
            .replacement_bytes()
            .ends_with(&[b'a', 0xff, b'b'])
    );
}

#[test]
fn filename_completion_honors_mark_directories_and_map_case() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("alpha-dir")).unwrap();
    let word = format!("{}/alpha_dir", dir.path().display());
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.load_inputrc_str(
        "set mark-directories off\nset completion-ignore-case on\nset completion-map-case on",
    )
    .unwrap();
    let response = complete_filenames_bytes(
        word.as_bytes(),
        &FilenameOptions::from_variables(&line.variables),
        &mut (),
    );
    assert_eq!(response.candidates.len(), 1);
    assert!(response.candidates[0].replacement.ends_with(b"alpha-dir"));
    assert!(!response.candidates[0].replacement.ends_with(b"/"));
    assert_eq!(response.candidates[0].display.as_deref(), Some("alpha-dir"));
}

#[cfg(unix)]
#[test]
fn filename_completion_marks_symlinked_directories_like_readline() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("target-dir")).unwrap();
    symlink(dir.path().join("target-dir"), dir.path().join("alpha-link")).unwrap();
    let word = format!("{}/alp", dir.path().display());

    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let response = complete_filenames_bytes(
        word.as_bytes(),
        &FilenameOptions::from_variables(&line.variables),
        &mut (),
    );
    assert_eq!(response.candidates.len(), 1);
    assert!(response.options.nospace);
    assert!(response.candidates[0].replacement.ends_with(b"alpha-link"));
    assert!(!response.candidates[0].replacement.ends_with(b"/"));
    assert_eq!(
        response.candidates[0].display.as_deref(),
        Some("alpha-link/")
    );

    line.load_inputrc_str("set mark-symlinked-directories on")
        .unwrap();
    let response = complete_filenames_bytes(
        word.as_bytes(),
        &FilenameOptions::from_variables(&line.variables),
        &mut (),
    );
    assert_eq!(response.candidates.len(), 1);
    assert!(response.options.nospace);
    assert!(response.candidates[0].replacement.ends_with(b"alpha-link"));
    assert!(!response.candidates[0].replacement.ends_with(b"/"));
    assert_eq!(
        response.candidates[0].display.as_deref(),
        Some("alpha-link/")
    );

    line.load_inputrc_str("set mark-directories off").unwrap();
    let response = complete_filenames_bytes(
        word.as_bytes(),
        &FilenameOptions::from_variables(&line.variables),
        &mut (),
    );
    assert_eq!(response.candidates.len(), 1);
    assert!(response.options.nospace);
    assert!(response.candidates[0].replacement.ends_with(b"alpha-link"));
    assert!(!response.candidates[0].replacement.ends_with(b"/"));
    assert_eq!(
        response.candidates[0].display.as_deref(),
        Some("alpha-link")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn raw_filename_completion_does_not_append_space_after_marked_directory() {
    use std::ffi::OsString;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let dir = tempfile::tempdir().unwrap();
    let name = OsString::from_vec(vec![b'a', 0xff]);
    std::fs::create_dir(dir.path().join(&name)).unwrap();
    let mut word = dir.path().as_os_str().as_bytes().to_vec();
    word.push(b'/');
    word.push(b'a');

    let line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let response = complete_filenames_bytes(
        &word,
        &FilenameOptions::from_variables(&line.variables),
        &mut (),
    );
    assert_eq!(response.candidates.len(), 1);
    assert!(response.options.nospace);
    assert!(response.candidates[0].replacement.ends_with(&[b'a', 0xff]));
    assert!(!response.candidates[0].replacement.ends_with(b"/"));

    let response =
        complete_directories_bytes(&word, &FilenameOptions::from_variables(&line.variables));
    assert_eq!(response.candidates.len(), 1);
    assert!(response.options.nospace);
    assert!(response.candidates[0].replacement.ends_with(&[b'a', 0xff]));
    assert!(!response.candidates[0].replacement.ends_with(b"/"));
}

#[test]
fn directory_completion_recomputes_nospace_after_filtering() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("alpha-dir")).unwrap();
    std::fs::write(dir.path().join("alpha-file"), "").unwrap();
    let word = format!("{}/alp", dir.path().display());

    let line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let response = complete_directories_bytes(
        word.as_bytes(),
        &FilenameOptions::from_variables(&line.variables),
    );
    assert_eq!(response.candidates.len(), 1);
    assert!(response.options.nospace);
    assert!(response.candidates[0].replacement.ends_with(b"alpha-dir"));
}

#[test]
fn ls_colors_extension_rules_override_directory_type_colors() {
    let path = Path::new("alpha.rs");
    assert_eq!(
        ls_color_code_from_spec("alpha.rs", Some(path), "di", "di=0:*.rs=38;5;214:*.txt=32"),
        Some("38;5;214".to_string())
    );
    assert_eq!(
        ls_color_code_from_spec("alpha.bin", Some(path), "di", "di=0:*.rs=38;5;214"),
        Some("0".to_string())
    );
}

#[test]
fn default_completion_leaves_application_context_to_hook() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("alpha-file"), "").unwrap();

    struct CompletionApplicationHook;
    impl Hooks for CompletionApplicationHook {
        fn default_complete(
            &mut self,
            request: &CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![crate::completion::CompletionCandidate::plain(
                    format!("app:{}", String::from_utf8_lossy(&request.context.word)).into_bytes(),
                )],
                options: Default::default(),
            })
        }
    }
    let request = |line: &[u8], word_start| CompletionRequest {
        context: CompletionContext {
            line: line.to_vec(),
            point: line.len(),
            word_start,
            word_end: line.len(),
            word: line[word_start..].to_vec(),
            quote_character: None,
            found_quote: false,
            quoted_ranges: Vec::new(),
            key: b"\t".to_vec(),
            completion_type: CompletionType::Complete,
        },
    };
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let mut state = EditorState::new(Prompt::new(""), None);
    let command = request(b"sushline-c", 0);
    let mut command_scope =
        crate::completion::engine::FilenameLookupScope::new(&command.context, true, None);
    let (command_response, _) = line
        .default_completion(
            &mut state,
            &command,
            &command.context.word,
            &mut command_scope,
            &mut CompletionApplicationHook,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        command_response.candidates[0].replacement.as_slice(),
        b"app:sushline-c"
    );

    let filename = request(format!("{}/alp", dir.path().display()).as_bytes(), 0);
    let mut filename_scope =
        crate::completion::engine::FilenameLookupScope::new(&filename.context, true, None);
    let (filename_response, _) = line
        .default_completion(
            &mut state,
            &filename,
            &filename.context.word,
            &mut filename_scope,
            &mut (),
        )
        .unwrap()
        .unwrap();
    assert!(
        filename_response
            .candidates
            .iter()
            .any(|candidate| candidate.replacement.ends_with(b"alpha-file"))
    );
    let bare = request(b"sudo sushline-c", 5);
    let mut bare_scope =
        crate::completion::engine::FilenameLookupScope::new(&bare.context, true, None);
    let (bare_response, _) = line
        .default_completion(
            &mut state,
            &bare,
            &bare.context.word,
            &mut bare_scope,
            &mut (),
        )
        .unwrap()
        .unwrap();
    assert!(
        !bare_response
            .candidates
            .iter()
            .any(|candidate| candidate.replacement.as_slice() == b"app:sushline-c")
    );
}

#[test]
fn command_completion_gets_application_language_words_from_hooks() {
    struct CommandHook;
    impl Hooks for CommandHook {
        fn command_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
            vec![b"while".to_vec(), b"echo".to_vec()]
        }
    }
    let mut hooks = CommandHook;
    let response = crate::hooks::with_detached_hook_editor(|editor| {
        complete_commands_with_hooks_bytes(b"wh", &mut hooks, editor)
    });
    assert!(
        response
            .candidates
            .iter()
            .any(|candidate| candidate.replacement.as_slice() == b"while")
    );
    let response = crate::hooks::with_detached_hook_editor(|editor| {
        complete_commands_with_hooks_bytes(b"ech", &mut hooks, editor)
    });
    assert!(
        response
            .candidates
            .iter()
            .any(|candidate| candidate.replacement.as_slice() == b"echo")
    );
}

#[test]
fn named_command_completion_uses_embedder_supplied_names() {
    struct AppCommands;
    impl Hooks for AppCommands {
        fn named_command_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
            let names: [&[u8]; 2] = [b"app-alpha", b"app-alpine"];
            names.iter().map(|name| name.to_vec()).collect()
        }
    }

    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let mut state = EditorState::new(Prompt::new("> "), None);
    state.input.named_command = Some(PendingNamedCommand {
        query: "app-".to_string(),
        invoking_key: None,
        quoted_pending: false,
        ..Default::default()
    });

    line.handle_bytes(&mut state, b"\t", &mut AppCommands)
        .unwrap();

    // Only the hook supplies names with this prefix, so the query must extend
    // to their common prefix. Without the hook candidates it would stay `app-`.
    assert_eq!(
        state
            .input
            .named_command
            .as_ref()
            .map(|pending| pending.query.as_str()),
        Some("app-alp")
    );
}

#[test]
fn named_command_completion_then_embedder_execution() {
    struct NamedApplicationHook {
        invoked: Vec<Vec<u8>>,
    }

    impl Hooks for NamedApplicationHook {
        fn named_command_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
            vec![b"app-insert-X".to_vec()]
        }

        fn on_command(
            &mut self,
            context: crate::hooks::CommandContext<'_>,
            editor: &mut crate::hooks::CommandEditor,
        ) {
            self.invoked.push(context.command.as_bytes().to_vec());
            editor.insert_text(b"X");
        }
    }

    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let mut state = EditorState::new(Prompt::new("> "), Some(b"abc".to_vec()));
    state.input.named_command = Some(PendingNamedCommand {
        query: "app-".to_string(),
        invoking_key: None,
        quoted_pending: false,
        ..Default::default()
    });
    let mut hooks = NamedApplicationHook {
        invoked: Vec::new(),
    };

    line.handle_bytes(&mut state, b"\t", &mut hooks).unwrap();
    assert_eq!(
        state
            .input
            .named_command
            .as_ref()
            .map(|pending| pending.query.as_str()),
        Some("app-insert-X")
    );
    line.handle_bytes(&mut state, b"\r", &mut hooks).unwrap();

    assert!(state.input.named_command.is_none());
    assert_eq!(hooks.invoked, vec![b"app-insert-X".to_vec()]);
    assert_eq!(state.buffer.as_bytes(), b"abcX");
}

#[test]
fn application_command_binding_passes_readline_context_and_applies_edit() {
    #[derive(Debug, PartialEq, Eq)]
    struct SeenCommand {
        command: String,
        line: Vec<u8>,
        point: usize,
        mark: Option<usize>,
        argument: Option<i32>,
        key: Vec<u8>,
        keymap: crate::keymap::KeyMapName,
    }

    struct ApplicationCommandHook {
        seen: Vec<SeenCommand>,
    }

    impl Hooks for ApplicationCommandHook {
        fn on_command(
            &mut self,
            context: crate::hooks::CommandContext<'_>,
            editor: &mut crate::hooks::CommandEditor,
        ) {
            self.seen.push(SeenCommand {
                command: context.command.to_string(),
                line: context.line.to_vec(),
                point: context.point,
                mark: context.mark,
                argument: context.argument,
                key: context.key.to_vec(),
                keymap: context.keymap,
            });
            editor.apply_edit(crate::hooks::Edit {
                line: Some(b"rewritten".to_vec()),
                point: Some(3),
                mark: Some(Some(1)),
            });
        }
    }

    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"abc\x1b2\x0f\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.bind_api()
        .apply_builtin_args(&["-x", "\"\\C-o\": __widget"])
        .unwrap();
    let mut hooks = ApplicationCommandHook { seen: Vec::new() };

    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"rewritten".to_vec()));
    assert_eq!(
        hooks.seen,
        vec![SeenCommand {
            command: "__widget".to_string(),
            line: b"abc".to_vec(),
            point: 3,
            mark: None,
            argument: Some(2),
            key: vec![0x0f],
            keymap: crate::keymap::KeyMapName::EmacsStandard,
        }]
    );
}

#[test]
fn glob_completion_matches_bracket_expressions() {
    assert!(glob_match_bytes(b"file[0-9].rs", b"file7.rs"));
    assert!(glob_match_bytes(b"file[!0-9].rs", b"filex.rs"));
    assert!(!glob_match_bytes(b"file[!0-9].rs", b"file7.rs"));
    assert!(glob_match_bytes(br"file\*.rs", br"file*.rs"));
    assert!(!glob_match_bytes(br"file\*.rs", b"file1.rs"));
    assert!(glob_match("file[0-9].rs", "file7.rs"));
    assert!(glob_match("file[!0-9].rs", "filex.rs"));
    assert!(!glob_match("file[!0-9].rs", "file7.rs"));
    assert!(glob_match("[[:alpha:]][[:digit:]]", "a7"));
    assert!(!glob_match("[![:digit:]]", "7"));
    assert!(glob_match_bytes(b"[[:alpha:]][[:digit:]]", b"a7"));
    assert!(!glob_match_bytes(b"[![:digit:]]", b"7"));
    assert!(glob_match_bytes(b"*[[:lower:]]*", b"abc"));
    assert!(glob_match_bytes(b"[[:lower:]]", b"a"));
    assert!(glob_match_bytes(b"[[:graph:]]", b"!"));
    assert!(!glob_match_bytes(b"[[:graph:]]", &[0x80]));
    assert!(!glob_match_bytes(b"[[:graph:]]", &[0xFF]));
    assert!(glob_match_bytes(b"[[:print:]]", b" "));
    assert!(!glob_match_bytes(b"[[:print:]]", &[0x80]));
    assert!(!glob_match_bytes(b"[[:print:]]", &[0xFF]));
    assert!(glob_match_bytes(b"[[:space:]]", b" "));
    assert!(glob_match_bytes(b"[[:space:]]", &[0x0B]));
    assert!(!glob_match_bytes(b"[[:space:]]", b"a"));
    assert!(!glob_match_bytes(b"[[:space:]]", &[0x80]));
    assert!(glob_match(r"file\*.rs", "file*.rs"));
    assert!(!glob_match(r"file\*.rs", "file1.rs"));
}

#[test]
fn glob_completion_hides_dotfiles_unless_pattern_starts_with_dot() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".secret"), "").unwrap();
    std::fs::write(dir.path().join("visible"), "").unwrap();
    let line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let response = glob_enumerate(
        format!("{}/*", dir.path().display()).as_bytes(),
        line.variables().utf8_locale(),
    )
    .unwrap();
    assert!(
        response
            .candidates
            .iter()
            .all(|candidate| !candidate.replacement.ends_with(b".secret"))
    );
    let response = glob_enumerate(
        format!("{}/.*", dir.path().display()).as_bytes(),
        line.variables().utf8_locale(),
    )
    .unwrap();
    assert!(
        response
            .candidates
            .iter()
            .any(|candidate| candidate.replacement.ends_with(b".secret"))
    );
}

#[test]
fn completion_display_honors_layout_variables() {
    let items = vec![
        "alpha".to_string(),
        "beta".to_string(),
        "gamma".to_string(),
        "delta".to_string(),
    ];
    let items = CompletionDisplayItems::new(&items);
    assert_eq!(
        items.format(16, false, false),
        vec!["alpha  gamma", "beta   delta"]
    );
    assert_eq!(
        items.format(16, true, false),
        vec!["alpha  beta", "gamma  delta"]
    );
    assert_eq!(
        items.format(16, false, true),
        vec!["alpha  gamma  ", "beta   delta  "]
    );
}

#[test]
fn completion_display_reserves_final_column_at_width_boundary() {
    let items = (1..=12)
        .map(|index| format!("alpha-{index:02}"))
        .collect::<Vec<_>>();

    let display = CompletionDisplayItems::new(&items);
    assert_eq!(display.format(20, true, false), items);
    assert_eq!(
        display.format(21, true, false),
        vec![
            "alpha-01  alpha-02",
            "alpha-03  alpha-04",
            "alpha-05  alpha-06",
            "alpha-07  alpha-08",
            "alpha-09  alpha-10",
            "alpha-11  alpha-12",
        ]
    );
}

#[test]
fn colored_completion_prefix_marks_common_prefix() {
    let items = ["alpha".to_string(), "alpine".to_string()];
    let candidates = items
        .iter()
        .map(|item| crate::completion::CompletionCandidate::plain(item.clone().into_bytes()))
        .collect::<Vec<_>>();
    let prefix_bytes = common_prefix_bytes(&candidates).unwrap();
    let prefix = std::str::from_utf8(&prefix_bytes).unwrap();
    let replacement = std::str::from_utf8(&candidates[0].replacement).unwrap();
    assert_eq!(
        color_completion_prefix(&items[0], replacement, prefix),
        "\x1b[01;35malp\x1b[0mha"
    );
}

#[test]
fn colored_completion_prefix_preserves_sgr_state_after_selective_reset() {
    let item = "\x1b[1;31malpha-\x1b[39mrest-one\x1b[0m";
    let output = color_completion_prefix(item, "alpha-rest-one", "alpha-rest-");

    assert!(
        output.contains("alpha-rest-\x1b[0m"),
        "full visible prefix should be highlighted: {output:?}"
    );
    assert!(
        output.contains("\x1b[1;31m\x1b[39mone\x1b[0m"),
        "selective foreground reset must preserve bold on the suffix: {output:?}"
    );
}

#[test]
fn colored_completion_prefix_highlights_shared_non_utf8_prefix() {
    let terminal = MemoryTerminal::default();
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set colored-completion-prefix on")
        .unwrap();
    let response = CompletionResponse {
        common_prefix: None,
        candidates: vec![
            crate::completion::CompletionCandidate::plain(vec![b'a', 0xff, b'1']),
            crate::completion::CompletionCandidate::plain(vec![b'a', 0xff, b'2']),
        ],
        options: Default::default(),
    };
    list_completions(&mut line, &response, || None);
    assert!(
        line.terminal.out.contains("\x1b["),
        "shared non-UTF8 prefix should be highlighted: {:?}",
        line.terminal.out
    );
    assert!(line.terminal.out.contains('1'));
    assert!(line.terminal.out.contains('2'));
}

#[test]
fn colored_completion_prefix_highlights_shared_non_utf8_filename_prefix() {
    let terminal = MemoryTerminal::default();
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set colored-completion-prefix on")
        .unwrap();
    let response = CompletionResponse {
        common_prefix: None,
        candidates: vec![
            crate::completion::CompletionCandidate::plain(vec![b'a', 0xff, b'1']),
            crate::completion::CompletionCandidate::plain(vec![b'a', 0xff, b'2']),
        ],
        options: crate::completion::CompletionOptions {
            filenames: true,
            ..Default::default()
        },
    };
    list_completions(&mut line, &response, || None);
    assert!(
        line.terminal.out.contains("\x1b["),
        "shared non-UTF8 filename prefix should be highlighted: {:?}",
        line.terminal.out
    );
}

#[test]
fn prefix_display_length_abbreviates_shared_non_utf8_filename_prefix() {
    let terminal = MemoryTerminal::default();
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set completion-prefix-display-length 1")
        .unwrap();
    let response = CompletionResponse {
        common_prefix: None,
        candidates: vec![
            crate::completion::CompletionCandidate::plain(vec![b'a', 0xff, b'X', b'1']),
            crate::completion::CompletionCandidate::plain(vec![b'a', 0xff, b'X', b'2']),
        ],
        options: crate::completion::CompletionOptions {
            filenames: true,
            ..Default::default()
        },
    };
    list_completions(&mut line, &response, || None);
    assert!(
        line.terminal.out.contains("..."),
        "shared non-UTF8 filename prefix should abbreviate: {:?}",
        line.terminal.out
    );
}

#[test]
fn prefix_display_length_abbreviates_dir_prefixed_non_utf8_filename_prefix() {
    let terminal = MemoryTerminal::default();
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set completion-prefix-display-length 1")
        .unwrap();
    let response = CompletionResponse {
        common_prefix: None,
        candidates: vec![
            crate::completion::CompletionCandidate::plain(vec![
                b'd', b'i', b'r', b'/', b'a', 0xff, b'X', b'1',
            ]),
            crate::completion::CompletionCandidate::plain(vec![
                b'd', b'i', b'r', b'/', b'a', 0xff, b'X', b'2',
            ]),
        ],
        options: crate::completion::CompletionOptions {
            filenames: true,
            ..Default::default()
        },
    };
    list_completions(&mut line, &response, || None);
    assert!(
        line.terminal.out.contains("..."),
        "shared dir-prefixed non-UTF8 filename prefix should abbreviate: {:?}",
        line.terminal.out
    );
}

#[test]
fn possible_completions_uses_query_and_visible_stats() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"y".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set completion-query-items 1\nset visible-stats on")
        .unwrap();
    let response = CompletionResponse {
        common_prefix: None,
        candidates: vec![
            crate::completion::CompletionCandidate::plain(b"alpha".to_vec()),
            crate::completion::CompletionCandidate::plain(b"beta".to_vec()),
        ],
        options: Default::default(),
    };
    list_completions(&mut line, &response, || None);
    assert!(line.terminal.out.contains("Display all 2 possibilities?"));
    assert!(line.terminal.out.contains("alpha "));
}

#[test]
fn completion_query_wakeup_rechecks_hooks_without_answering_prompt() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Wakeup,
        TerminalEvent::Bytes(b"n".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set completion-query-items 1")
        .unwrap();
    let response = CompletionResponse {
        common_prefix: None,
        candidates: [b"alpha".as_slice(), b"beta".as_slice()]
            .into_iter()
            .map(|replacement| crate::completion::CompletionCandidate::plain(replacement.to_vec()))
            .collect(),
        options: Default::default(),
    };
    let mut checks = 0;
    list_completions(&mut line, &response, || {
        checks += 1;
        None
    });

    // Before the list command, before and after the wakeup, and before EOF.
    assert_eq!(checks, 4);
    assert!(line.terminal.out.contains("Display all 2 possibilities?"));
    assert!(!line.terminal.out.contains("alpha"));
    assert!(!line.terminal.out.contains("beta"));
}

#[test]
fn completion_pager_resize_does_not_advance_page_and_consumes_quit() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Resize(TerminalSize {
            columns: 32,
            rows: 5,
        }),
        TerminalEvent::Bytes(b"qx\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set completion-query-items 0\nset page-completions on")
        .unwrap();
    let response = CompletionResponse {
        common_prefix: None,
        candidates: (0..48)
            .map(|index| {
                crate::completion::CompletionCandidate::plain(
                    format!("candidate-{index:02}-{}", "x".repeat(90)).into_bytes(),
                )
            })
            .collect(),
        options: Default::default(),
    };

    assert_eq!(
        list_completions(&mut line, &response, || None),
        ReadlineResult::Line(b"x".to_vec())
    );

    // Resize is recorded without printing a page; q quits at the first pager
    // prompt, leaving the suffix for normal line input.
    assert_eq!(line.terminal.out.matches("--More--").count(), 1);
    assert!(line.terminal.out.contains("candidate-22-"));
    assert!(!line.terminal.out.contains("candidate-23-"));
}

#[test]
fn completion_query_resize_does_not_answer_prompt() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Resize(TerminalSize {
            columns: 32,
            rows: 12,
        }),
        TerminalEvent::Bytes(b"n".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set completion-query-items 1")
        .unwrap();
    let response = CompletionResponse {
        common_prefix: None,
        candidates: [b"alpha".as_slice(), b"beta".as_slice()]
            .into_iter()
            .map(|replacement| crate::completion::CompletionCandidate::plain(replacement.to_vec()))
            .collect(),
        options: Default::default(),
    };

    list_completions(&mut line, &response, || None);

    assert!(line.terminal.out.contains("Display all 2 possibilities?"));
    assert!(!line.terminal.out.contains("alpha"));
    assert!(!line.terminal.out.contains("beta"));
}

#[cfg(unix)]
#[test]
fn completion_query_wakeup_delivers_hook_signal() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Wakeup]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set completion-query-items 1")
        .unwrap();
    let response = CompletionResponse {
        common_prefix: None,
        candidates: [b"alpha".as_slice(), b"beta".as_slice()]
            .into_iter()
            .map(|replacement| crate::completion::CompletionCandidate::plain(replacement.to_vec()))
            .collect(),
        options: Default::default(),
    };
    let mut checks = 0;
    let result = list_completions(&mut line, &response, || {
        checks += 1;
        (checks == 3).then_some(libc::SIGINT)
    });

    assert_eq!(checks, 3);
    assert_eq!(result, ReadlineResult::Interrupted);
    assert!(line.terminal.out.contains("^C"));
}

#[test]
fn completion_query_is_independent_of_page_completions() {
    let response = CompletionResponse {
        common_prefix: None,
        candidates: (0..24)
            .map(|index| {
                crate::completion::CompletionCandidate::plain(
                    format!("candidate-{index:02}-{}", "x".repeat(90)).into_bytes(),
                )
            })
            .collect(),
        options: Default::default(),
    };

    for (answer, should_display) in [(b"y".as_slice(), true), (b"n".as_slice(), false)] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(answer.to_vec())]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("set page-completions off\nset completion-query-items 1")
            .unwrap();

        list_completions(&mut line, &response, || None);
        assert!(line.terminal.out.contains("Display all 24 possibilities?"));
        assert_eq!(
            line.terminal.out.contains("candidate-00-"),
            should_display,
            "answer={answer:?} output={:?}",
            line.terminal.out
        );
        assert!(!line.terminal.out.contains("--More--"));
    }
}

#[test]
fn visible_stats_marks_file_types_for_filename_completions() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("dir")).unwrap();
    let file = dir.path().join("run");
    std::fs::write(&file, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let terminal = MemoryTerminal::default();
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set visible-stats on").unwrap();
    let response = CompletionResponse {
        common_prefix: None,
        candidates: vec![
            crate::completion::CompletionCandidate::new(
                dir.path().join("dir").display().to_string().into_bytes(),
                Some("dir".to_string()),
            ),
            crate::completion::CompletionCandidate::new(
                file.display().to_string().into_bytes(),
                Some("run".to_string()),
            ),
        ],
        options: crate::completion::CompletionOptions {
            filenames: true,
            ..Default::default()
        },
    };
    list_completions(&mut line, &response, || None);
    assert!(line.terminal.out.contains("dir/"));
    #[cfg(unix)]
    assert!(line.terminal.out.contains("run*"));
}

#[test]
fn page_completions_negative_answer_suppresses_display() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"n".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set completion-query-items 1\nset visible-stats on")
        .unwrap();
    let response = CompletionResponse {
        common_prefix: None,
        candidates: vec![
            crate::completion::CompletionCandidate::plain(b"alpha".to_vec()),
            crate::completion::CompletionCandidate::plain(b"beta".to_vec()),
        ],
        options: Default::default(),
    };
    list_completions(&mut line, &response, || None);
    assert!(line.terminal.out.contains("Display all 2 possibilities?"));
    assert!(!line.terminal.out.contains("alpha "));
}

#[cfg(target_os = "linux")]
#[test]
fn visible_stats_marker_uses_raw_bytes_for_non_utf8_paths() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let name = std::ffi::OsString::from_vec(vec![b'v', 0xff]);
    let path = dir.path().join(&name);
    std::fs::write(&path, "").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut replacement = dir.path().as_os_str().as_bytes().to_vec();
    replacement.push(b'/');
    replacement.extend_from_slice(&[b'v', 0xff]);
    assert_eq!(
        crate::hooks::with_detached_hook_editor(|editor| filename_visible_stats_marker(
            &replacement,
            &replacement,
            None,
            &mut (),
            editor
        )),
        Some('*')
    );
    let mut with_slash = replacement.clone();
    with_slash.push(b'/');
    assert_eq!(
        crate::hooks::with_detached_hook_editor(|editor| filename_visible_stats_marker(
            &replacement,
            &with_slash,
            None,
            &mut (),
            editor
        )),
        Some('*')
    );
    let dir_name = dir.path().as_os_str().as_bytes().to_vec();
    assert_eq!(
        crate::hooks::with_detached_hook_editor(|editor| filename_visible_stats_marker(
            &dir_name,
            &dir_name,
            None,
            &mut (),
            editor
        )),
        Some('/')
    );
}

#[cfg(windows)]
#[test]
fn windows_paths_complete_drive_relative_names_through_editor() {
    // Run in an isolated CWD on the fixture's drive, never the shared test
    // process. The parent owns cleanup after the child releases its CWD.
    if std::env::var_os("SUSHLINE_DRIVE_RELATIVE_EDITOR_CHILD").is_none() {
        let dir =
            tempfile::tempdir().unwrap_or_else(|_| panic!("create drive-relative editor fixture"));
        assert!(std::fs::write(dir.path().join("report.txt"), b"").is_ok());
        assert!(std::fs::create_dir(dir.path().join("folder")).is_ok());
        assert!(std::fs::write(dir.path().join("folder/child.txt"), b"").is_ok());
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "editor::tests::completion::windows_paths_complete_drive_relative_names_through_editor",
                "--test-threads=1",
            ])
            .env("SUSHLINE_DRIVE_RELATIVE_EDITOR_CHILD", "1")
            .current_dir(dir.path())
            .status()
            .expect("run drive-relative editor child");
        assert!(status.success(), "drive-relative editor child failed");
        return;
    }
    let cwd = std::env::current_dir().expect("read fixture directory");
    let cwd = cwd.to_str().expect("UTF-8 fixture directory").as_bytes();
    assert!(cwd.len() >= 3 && cwd[0].is_ascii_alphabetic() && cwd[1] == b':');
    let drive = std::str::from_utf8(&cwd[..2]).unwrap();
    for command in ["complete", "complete-filename"] {
        for (prefix, keys, suffix) in [
            ("rep", b"\t\r".as_slice(), "report.txt "),
            // Complete a drive-relative directory, then its child on Tab 2.
            ("fo", b"\t\t\r".as_slice(), "folder/child.txt "),
        ] {
            let terminal = MemoryTerminal::with_events(vec![
                TerminalEvent::Bytes(format!("{drive}{prefix}").into_bytes()),
                TerminalEvent::Bytes(keys.to_vec()),
            ]);
            let mut line = Editor::new(Config::default(), terminal, History::new());
            assert!(
                line.load_inputrc_str(&format!("\"\\C-i\": {command}"))
                    .is_ok()
            );
            let expected = format!("{drive}{suffix}").into_bytes();
            let result = line.read_line(Prompt::new("> "), &mut ());
            assert!(
                matches!(result, Ok(ReadlineResult::Line(bytes)) if bytes == expected),
                "wrong drive-relative completed line"
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn windows_paths_complete_repeatedly_through_editor_with_shell_escapes() {
    #[derive(Default)]
    struct Observe {
        words: Vec<Vec<u8>>,
        defaults: Vec<Vec<u8>>,
        replacements: Vec<Vec<u8>>,
        request: Option<crate::completion::CompletionContext>,
        override_quote: bool,
    }
    impl Hooks for Observe {
        fn rewrite_completion_word(
            &mut self,
            context: &CompletionContext,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            // Compare against the generic scanner, even when it sees only
            // the suffix after a leading escaped byte.
            let buffer = crate::buffer::LineBuffer::from_bytes(context.line.clone());
            let (start, end) = buffer.completion_word_bounds(Some(b" \t\n&"));
            assert!(context.word_start == start && context.word_end == end);
            self.request = Some(context.clone());
            Some([b"app:", context.word.as_slice()].concat())
        }
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            let original = self.request.as_ref().unwrap();
            assert!(request.context.word.strip_prefix(b"app:") == Some(original.word.as_slice()));
            self.words.push(request.context.word);
            None
        }
        fn default_complete(
            &mut self,
            request: &CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.defaults.push(request.context.word.clone());
            None
        }
        fn completion_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b" \t\n&".to_vec())
        }
        fn quote_completion(
            &mut self,
            context: crate::hooks::QuoteContext<'_>,
            _editor: &mut crate::hooks::HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            let request = self.request.as_ref().unwrap();
            assert!(context.line == request.line && context.point == request.point);
            assert!(
                context.word_start == request.word_start && context.word_end == request.word_end
            );
            assert!(context.word == request.word && context.quote.is_none());
            self.replacements.push(context.value.to_vec());
            if self.override_quote && self.words.len() == 2 {
                let mut quoted = b"hook:".to_vec();
                quoted.extend_from_slice(context.value);
                Some(quoted)
            } else {
                None
            }
        }
    }

    // Do not include filesystem paths or edited lines in failure diagnostics.
    let dir = tempfile::tempdir().unwrap_or_else(|_| panic!("create completion fixture"));
    let parent = dir.path().join("native space");
    assert!(
        std::fs::create_dir(&parent).is_ok(),
        "create fixture directory"
    );
    assert!(
        std::fs::write(parent.join("report file.txt"), b"").is_ok(),
        "create fixture file"
    );
    let parent = parent
        .to_str()
        .expect("UTF-8 fixture path")
        .replace('/', "\\");
    let candidate = format!("{parent}\\report file.txt").into_bytes();
    // Leave native separators literal and escape only characters that are
    // shell-significant here. In particular, `~` and `#` are not special in
    // the middle of this absolute word; closing bracket/brace escapes depend
    // on their corresponding opener.
    let escape = |bytes: &[u8]| {
        let escape_closing_brackets = bytes.contains(&b'[');
        let escape_brace_expansion = bytes.contains(&b'{');
        let mut out = Vec::new();
        for (index, byte) in bytes.iter().enumerate() {
            let needs_escape = byte.is_ascii_whitespace()
                || b"\"'`$!&|;<>()[*?{".contains(byte)
                || (*byte == b']' && escape_closing_brackets)
                || (escape_brace_expansion && matches!(*byte, b'}' | b','))
                || (index == 0 && matches!(*byte, b'~' | b'#'));
            if needs_escape {
                out.push(b'\\');
            }
            out.push(*byte);
        }
        out
    };
    assert_eq!(escape(b"X:dir~1"), b"X:dir~1");
    for (command_case, command) in [
        "complete",
        "complete-filename",
        "possible-filename-completions",
    ]
    .into_iter()
    .enumerate()
    {
        for (prefix_case, prefix) in [b"rep".as_slice(), br"report\ f"].into_iter().enumerate() {
            let mut typed = escape(parent.as_bytes());
            typed.push(b'\\');
            typed.extend_from_slice(prefix);
            let terminal = MemoryTerminal::with_events(vec![
                TerminalEvent::Bytes(typed.clone()),
                TerminalEvent::Bytes(b"\t\r".to_vec()),
            ]);
            let mut line = Editor::new(Config::default(), terminal, History::new());
            assert!(
                line.load_inputrc_str(&format!("\"\\C-i\": {command}"))
                    .is_ok()
            );
            let mut hooks = Observe::default();
            let result = line.read_line(Prompt::new("> "), &mut hooks);
            assert!(result.is_ok(), "editor completion failed");
            let listing = command == "possible-filename-completions";
            let expected = if listing {
                assert!(
                    line.terminal.out.contains("report file.txt"),
                    "missing candidate listing"
                );
                typed
            } else {
                assert!(
                    hooks.replacements.iter().any(|value| value == &candidate),
                    "wrong lookup candidate"
                );
                let mut expected = escape(&candidate);
                expected.push(b' ');
                expected
            };
            let actual = match result {
                Ok(ReadlineResult::Line(bytes)) => bytes,
                _ => panic!(
                    "wrong completion result (command case {command_case}, prefix case {prefix_case})"
                ),
            };
            let mismatch = expected
                .iter()
                .zip(&actual)
                .position(|(expected, actual)| expected != actual)
                .unwrap_or(expected.len().min(actual.len()));
            let byte_class = |byte: Option<&u8>| match byte {
                None => "end",
                Some(b'\\') => "backslash",
                Some(b'/') => "slash",
                Some(b' ' | b'\t' | b'\n' | b'\r') => "whitespace",
                Some(byte) if byte.is_ascii_alphanumeric() => "alphanumeric",
                Some(_) => "other",
            };
            let expected_class = byte_class(expected.get(mismatch));
            let actual_class = byte_class(actual.get(mismatch));
            let expected_separators = expected[..mismatch]
                .iter()
                .filter(|&&byte| byte == b'\\')
                .count();
            let actual_separators = actual[..mismatch]
                .iter()
                .filter(|&&byte| byte == b'\\')
                .count();
            let common_suffix = expected
                .iter()
                .rev()
                .zip(actual.iter().rev())
                .take_while(|(expected, actual)| expected == actual)
                .count();
            assert!(
                actual == expected,
                "wrong completed line (command case {command_case}, prefix case {prefix_case}, mismatch byte {mismatch}, expected length {}, actual length {}, expected class {expected_class}, actual class {actual_class}, separators before mismatch {expected_separators}/{actual_separators}, common suffix bytes {common_suffix})",
                expected.len(),
                actual.len()
            );
            assert_eq!(hooks.words.len(), 1);
            // The rewrite starts from the generic word, not the native path.
            assert!(
                !hooks
                    .request
                    .as_ref()
                    .unwrap()
                    .word
                    .starts_with(parent.as_bytes())
            );
            if command == "complete" {
                assert!(
                    hooks.defaults == hooks.words,
                    "application word changed in fallback"
                );
            } else {
                assert!(hooks.defaults.is_empty());
            }
        }
    }

    for (name, prefix) in [
        ("nested dir[x]", "nest"),
        (" space-dir", " spa"),
        ("&break-dir", "&br"),
    ] {
        let nested = dir.path().join("native space").join(name);
        assert!(
            std::fs::create_dir(&nested).is_ok(),
            "create nested fixture"
        );
        assert!(
            std::fs::write(nested.join("child file.txt"), b"").is_ok(),
            "create nested file"
        );
        for command in ["complete", "complete-filename"] {
            for override_quote in [false, true] {
                let mut typed = escape(parent.as_bytes());
                typed.push(b'\\');
                typed.extend_from_slice(&escape(prefix.as_bytes()));
                let terminal = MemoryTerminal::with_events(vec![
                    TerminalEvent::Bytes(typed),
                    // Complete the directory, then its sole child from the
                    // inserted line, including a separator + escaped byte.
                    TerminalEvent::Bytes(b"\t\t\r".to_vec()),
                ]);
                let mut line = Editor::new(Config::default(), terminal, History::new());
                assert!(
                    line.load_inputrc_str(&format!("\"\\C-i\": {command}"))
                        .is_ok()
                );
                let mut hooks = Observe {
                    override_quote,
                    ..Observe::default()
                };
                let result = line.read_line(Prompt::new("> "), &mut hooks);
                let candidate = format!("{parent}\\{name}/child file.txt").into_bytes();
                assert!(
                    hooks.replacements.iter().any(|value| value == &candidate),
                    "second completion did not look up the child"
                );
                let mut expected = if override_quote {
                    let mut bytes = b"hook:".to_vec();
                    bytes.extend_from_slice(&candidate);
                    bytes
                } else {
                    escape(&candidate)
                };
                expected.push(b' ');
                assert!(
                    matches!(result, Ok(ReadlineResult::Line(bytes)) if bytes == expected),
                    "wrong sequentially completed line"
                );
                assert_eq!(hooks.words.len(), 2);
                if command == "complete" {
                    assert!(
                        hooks.defaults == hooks.words,
                        "fallback changed application words"
                    );
                }
            }
        }
    }
}

#[test]
fn windows_paths_honor_application_completion_boundaries_through_editor() {
    use crate::completion::{CompletionCandidate, CompletionContext, CompletionWordScope};

    /// Custom boundaries on a Windows-path line: `@`/space breaks, `^`
    /// delimiters, an `@` special prefix, and a `~`-quoted space. Every probe
    /// runs through production hook batches in [`Editor::completion_edit`].
    #[derive(Default)]
    struct Boundaries {
        application: Option<CompletionContext>,
        filename: Option<CompletionContext>,
    }

    impl Hooks for Boundaries {
        fn completion_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b" @".to_vec())
        }

        fn completion_quote_characters(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b"^".to_vec())
        }

        fn completion_special_prefixes(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b"@".to_vec())
        }

        fn completion_word_break_is_quoted(
            &mut self,
            line: &[u8],
            byte_index: usize,
            _editor: &mut HookEditor<'_>,
        ) -> bool {
            line.get(byte_index) == Some(&b' ') && byte_index > 0 && line[byte_index - 1] == b'~'
        }

        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            scope: CompletionWordScope,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            match scope {
                CompletionWordScope::Application => self.application = Some(context.clone()),
                CompletionWordScope::Filename => self.filename = Some(context.clone()),
            }
            None
        }

        fn filter_completion_candidates(
            &mut self,
            _context: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _editor: &mut HookEditor<'_>,
        ) {
            candidates.clear();
        }
    }

    let input = br"run @^C:\dir two^~ fix";
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(input.to_vec()),
        TerminalEvent::Bytes(b"\t\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    assert!(line.load_inputrc_str("\"\\C-i\": complete").is_ok());
    let mut hooks = Boundaries::default();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(input.to_vec()));
    let application = hooks.application.expect("application completion context");
    // The `~`-quoted space must not split the word, the `^` delimiters
    // protect the inner space, and the `@` break stays as a special prefix.
    assert_eq!(
        (application.word_start, application.word_end),
        (4, input.len())
    );
    assert_eq!(application.word, br"@^C:dir two^~ fix");
    assert_eq!(
        (application.quote_character, application.found_quote),
        (None, false)
    );
    #[cfg(windows)]
    {
        let filename = hooks.filename.expect("filename completion context");
        assert_eq!((filename.word_start, filename.word_end), (4, input.len()));
        assert_eq!(filename.word, br"@^C:\dir two^~ fix");
    }
    #[cfg(not(windows))]
    {
        // Identical scopes share one dequote: the filename scope only
        // re-dequotes when its context differs from the application one.
        assert!(hooks.filename.is_none());
    }
}

#[test]
fn windows_paths_keep_escaped_leading_component_bytes_through_editor() {
    use crate::completion::{CompletionCandidate, CompletionContext, CompletionWordScope};

    /// Default-ish boundaries with `&` added, so the escaped separators in
    /// these Windows-path lines split the generic word while the native
    /// filename bound stays at the drive prefix.
    #[derive(Default)]
    struct EscapedBounds {
        application: Option<CompletionContext>,
        filename: Option<CompletionContext>,
    }

    impl Hooks for EscapedBounds {
        fn completion_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b" \t\n&".to_vec())
        }

        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            scope: CompletionWordScope,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            match scope {
                CompletionWordScope::Application => self.application = Some(context.clone()),
                CompletionWordScope::Filename => self.filename = Some(context.clone()),
            }
            None
        }

        fn filter_completion_candidates(
            &mut self,
            _context: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _editor: &mut HookEditor<'_>,
        ) {
            candidates.clear();
        }
    }

    for (input, expected_word, expected_filename) in [
        (
            br"run C:\dir\\ space\\child".as_slice(),
            br"space\child".as_slice(),
            br"C:\dir\ space\\child".as_slice(),
        ),
        (
            br"run C:\dir\\&break\child".as_slice(),
            br"breakchild".as_slice(),
            br"C:\dir\&break\child".as_slice(),
        ),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(input.to_vec()),
            TerminalEvent::Bytes(b"\t\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        assert!(line.load_inputrc_str("\"\\C-i\": complete").is_ok());
        let mut hooks = EscapedBounds::default();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(result, ReadlineResult::Line(input.to_vec()));
        let application = hooks.application.expect("application completion context");
        assert_eq!(application.word_end, input.len());
        assert_eq!(application.word, expected_word);
        assert!(
            application.word_start > 4,
            "generic word must split past the drive prefix"
        );
        #[cfg(windows)]
        {
            let filename = hooks.filename.expect("filename completion context");
            assert_eq!((filename.word_start, filename.word_end), (4, input.len()));
            assert_eq!(filename.word, expected_filename);
        }
        #[cfg(not(windows))]
        {
            // Identical scopes share one dequote: the filename scope only
            // re-dequotes when its context differs from the application one.
            assert!(hooks.filename.is_none());
            let _ = expected_filename;
        }
    }
}

#[cfg(windows)]
#[test]
fn windows_paths_select_builtin_filename_through_editor() {
    use crate::completion::{CompletionCandidate, CompletionContext, CompletionWordScope};

    /// Successful built-in filename selection through the production
    /// assembly for escaped leading-component Windows paths (`\\ ` and
    /// `\\&`). Restores the `windows_paths_bounds_keep_...` coverage that
    /// the dequote-only test cannot see: the native replacement start
    /// (via the accepted line), the native matching word, and the saved
    /// generic application word reused by later quote hooks.
    #[derive(Default)]
    struct SelectObserve {
        application: Option<CompletionContext>,
        filename: Option<CompletionContext>,
        filter: Option<CompletionContext>,
        quote_word: Option<Vec<u8>>,
        quote_start: Option<usize>,
        quote_end: Option<usize>,
        quote_value: Option<Vec<u8>>,
    }

    impl Hooks for SelectObserve {
        fn completion_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b" \t\n&".to_vec())
        }

        fn dequote_completion_word(
            &mut self,
            context: &CompletionContext,
            scope: CompletionWordScope,
            _: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            match scope {
                CompletionWordScope::Application => self.application = Some(context.clone()),
                CompletionWordScope::Filename => self.filename = Some(context.clone()),
            }
            None
        }

        fn filter_completion_candidates(
            &mut self,
            context: &CompletionContext,
            _candidates: &mut Vec<CompletionCandidate>,
            _editor: &mut HookEditor<'_>,
        ) {
            self.filter = Some(context.clone());
        }

        fn quote_completion(
            &mut self,
            context: crate::hooks::QuoteContext<'_>,
            _editor: &mut crate::hooks::HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.quote_word = Some(context.word.to_vec());
            self.quote_start = Some(context.word_start);
            self.quote_end = Some(context.word_end);
            self.quote_value = Some(context.value.to_vec());
            None
        }
    }

    // Same shell-significant escaping as the repeated-completion fixture:
    // whitespace and shell metacharacters get a backslash, so a separator
    // before an escaped leading byte yields `\\ ` / `\\&` in the typed line.
    let escape = |bytes: &[u8]| {
        let escape_closing_brackets = bytes.contains(&b'[');
        let escape_brace_expansion = bytes.contains(&b'{');
        let mut out = Vec::new();
        for (index, byte) in bytes.iter().enumerate() {
            let needs_escape = byte.is_ascii_whitespace()
                || b"\"'`$!&|;<>()[*?{".contains(byte)
                || (*byte == b']' && escape_closing_brackets)
                || (escape_brace_expansion && matches!(*byte, b'}' | b','))
                || (index == 0 && matches!(*byte, b'~' | b'#'));
            if needs_escape {
                out.push(b'\\');
            }
            out.push(*byte);
        }
        out
    };

    let dir = tempfile::tempdir().expect("create selection fixture");
    let parent = dir.path().join("native space");
    std::fs::create_dir(&parent).expect("create fixture parent");
    for name in [" space-report.txt", "&break-report.txt"] {
        std::fs::write(parent.join(name), b"").expect("create fixture file");
    }
    let parent_native = parent
        .to_str()
        .expect("UTF-8 fixture path")
        .replace('/', "\\");

    for (name, prefix) in [(" space-report.txt", " spa"), ("&break-report.txt", "&br")] {
        let candidate_native = format!("{parent_native}\\{name}").into_bytes();
        let expected_native_word = format!("{parent_native}\\{prefix}").into_bytes();
        for command in ["complete", "complete-filename"] {
            let mut typed = b"run ".to_vec();
            typed.extend_from_slice(&escape(parent_native.as_bytes()));
            typed.push(b'\\');
            typed.extend_from_slice(&escape(prefix.as_bytes()));
            let mut expected = b"run ".to_vec();
            expected.extend_from_slice(&escape(&candidate_native));
            expected.push(b' ');

            let terminal = MemoryTerminal::with_events(vec![
                TerminalEvent::Bytes(typed.clone()),
                TerminalEvent::Bytes(b"\t\r".to_vec()),
            ]);
            let mut line = Editor::new(Config::default(), terminal, History::new());
            assert!(
                line.load_inputrc_str(&format!("\"\\C-i\": {command}"))
                    .is_ok()
            );
            let mut hooks = SelectObserve::default();
            let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
            assert_eq!(
                result,
                ReadlineResult::Line(expected.clone()),
                "wrong completed line for {name} via {command}"
            );

            // The generic word splits past the drive prefix while the native
            // filename bound stays at the `run ` prefix.
            let application = hooks.application.expect("application completion context");
            assert!(
                application.word_start > 4,
                "generic word must split past the drive prefix for {name} via {command}"
            );
            assert_eq!(application.word_end, typed.len());
            let filename = hooks.filename.expect("filename completion context");
            assert_eq!(
                (filename.word_start, filename.word_end),
                (4, typed.len()),
                "native filename bound must stay at the drive prefix for {name} via {command}"
            );
            assert_eq!(
                filename.word, expected_native_word,
                "wrong native matching word for {name} via {command}"
            );

            // The later filter still sees the generic application word ...
            let filter = hooks.filter.expect("filter completion context");
            assert_eq!(
                (filter.word_start, filter.word_end),
                (application.word_start, application.word_end),
                "filter must see the generic application word for {name} via {command}"
            );
            assert_eq!(
                filter.word, application.word,
                "filter must see the generic application word for {name} via {command}"
            );
            // ... and the quote hook reuses the saved generic word even
            // though the replacement started at the native bound.
            assert_eq!(
                hooks.quote_word.as_deref(),
                Some(application.word.as_slice()),
                "quote hook must reuse the saved application word for {name} via {command}"
            );
            assert_eq!(
                hooks.quote_start,
                Some(application.word_start),
                "quote hook must reuse the generic start for {name} via {command}"
            );
            assert_eq!(
                hooks.quote_end,
                Some(application.word_end),
                "quote hook must reuse the generic end for {name} via {command}"
            );
            // The built-in lookup itself used the native spelling: the quoted
            // value is the full native candidate, not the generic suffix.
            assert_eq!(
                hooks.quote_value.as_deref(),
                Some(candidate_native.as_slice()),
                "wrong built-in lookup value for {name} via {command}"
            );
        }
    }
}
