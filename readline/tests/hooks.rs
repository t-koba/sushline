//! Hooks contract tests.

mod common;

use common::MemoryTerminal;
use readline::{
    CommandContext, CommandEditor, CompletionCandidate, CompletionContext, CompletionOptions,
    CompletionQuoteState, CompletionRequest, CompletionResponse, CompletionType, Config, Edit,
    Editor, EventEditor, History, HistoryExpansion, HistoryExpansionContext, HookAccess,
    HookEditor, Hooks, KeyMapName, LineExpansionContext, Prompt, QuoteContext, ReadlineResult,
    SpellCorrectionContext, StartupEditor, TerminalEvent, TerminalSize,
};
use std::cell::Cell;

fn line_with_history(
    events: Vec<TerminalEvent>,
    history_entries: &[&str],
    hooks: &mut impl Hooks,
) -> ReadlineResult {
    let terminal = MemoryTerminal::with_events(events);
    let mut history = History::new();
    for entry in history_entries {
        history.push(*entry);
    }
    let mut line = Editor::new(Config::default(), terminal, history);
    // Use a dedicated nonprefix key for expansion so default C-x submaps stay unrelated.
    line.load_inputrc_str(
        r#"
"\C-o": history-expand-line
"\C-]": shell-expand-line
"\C-y": yank-last-arg
"\C-f": shell-forward-word
        "#,
    )
    .unwrap();
    line.read_line(Prompt::new("> "), hooks).unwrap()
}

struct SelectOnFirstRead {
    target: KeyMapName,
    calls: usize,
}

impl Hooks for SelectOnFirstRead {
    fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
        self.calls += 1;
        if self.calls == 1 {
            let entry_map = editor.snapshot().keymap.clone();
            editor.select_keymap(&self.target).unwrap();
            assert_eq!(editor.snapshot().keymap, &entry_map);
        }
    }

    fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
        match context.command {
            "first-marker" => {
                editor.insert_text(b"FIRST");
            }
            "second-marker" => {
                editor.insert_text(b"SECOND");
            }
            other => panic!("unexpected command {other}"),
        }
    }
}

fn marker_maps(editor: &mut Editor<MemoryTerminal>, base: &KeyMapName) -> KeyMapName {
    editor
        .bind_api_for_keymap(base)
        .unwrap()
        .bind_application_command(r#""a""#, "first-marker")
        .unwrap();
    let second = editor.copy_keymap(base, "second").unwrap();
    editor
        .bind_api_for_keymap(&second)
        .unwrap()
        .bind_application_command(r#""a""#, "second-marker")
        .unwrap();
    second
}

#[test]
fn on_command_reads_resident_history_through_command_editor() {
    struct HistoryReadingHook {
        seen: Option<(usize, Option<Vec<u8>>)>,
    }

    impl Hooks for HistoryReadingHook {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "read-history");
            let history = editor.history();
            self.seen = Some((
                history.len(),
                history.get(0).map(|entry| entry.line_bytes.clone()),
            ));
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"a\r".to_vec())]);
    let mut history = History::new();
    history.push("seeded");
    let mut line = Editor::new(Config::default(), terminal, history);
    line.bind_api()
        .bind_application_command(r#""a""#, "read-history")
        .unwrap();
    let mut hooks = HistoryReadingHook { seen: None };
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"".to_vec()));
    assert_eq!(
        hooks.seen,
        Some((1, Some(b"seeded".to_vec()))),
        "on_command must see the resident history through CommandEditor::history"
    );
}

#[test]
fn print_last_keyboard_macro_uses_application_display_hook() {
    struct MacroDisplayHook {
        seen: Option<Vec<u8>>,
    }

    impl Hooks for MacroDisplayHook {
        fn display_keyboard_macro(
            &mut self,
            macro_bytes: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<String> {
            self.seen = Some(macro_bytes.to_vec());
            Some("custom macro display".to_string())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        b"\x18(\x01X\x18)\x0f\r".to_vec(),
    )]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str(r#""\C-o": print-last-kbd-macro"#)
        .unwrap();
    let mut hooks = MacroDisplayHook { seen: None };

    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"X".to_vec()));
    assert_eq!(hooks.seen, Some(b"\x01X".to_vec()));
    assert!(line.terminal().out.contains("custom macro display"));
}

#[test]
fn pre_prompt_hook_initializes_line_before_the_first_render() {
    struct PrefillHook {
        before_prompt_calls: usize,
        pre_input_calls: usize,
    }

    impl Hooks for PrefillHook {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            self.before_prompt_calls += 1;
            editor.apply_edit(Edit {
                line: Some(b"base".to_vec()),
                point: Some(2),
                mark: Some(Some(4)),
            });
            assert!(editor.snapshot().line.is_empty());
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            self.pre_input_calls += 1;
            let draft = editor.snapshot();
            assert_eq!(draft.line, b"base");
            assert_eq!((draft.point, draft.mark), (2, Some(4)));
            let point = draft.mark;
            editor.apply_edit(Edit {
                point,
                ..Edit::default()
            });
            assert_eq!(editor.snapshot().point, 2);
        }
    }

    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let mut hooks = PrefillHook {
        before_prompt_calls: 0,
        pre_input_calls: 0,
    };

    let read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    let snapshot = read.snapshot().unwrap();
    assert_eq!(snapshot.line, b"base");
    assert_eq!(snapshot.point, 4);
    assert_eq!(snapshot.mark, Some(4));
    assert_eq!(hooks.before_prompt_calls, 1);
    assert_eq!(hooks.pre_input_calls, 1);
    drop(read);
    assert!(
        editor.terminal().out.starts_with("> base"),
        "the initial render did not include the pre-prompt edit: {:?}",
        editor.terminal().out
    );
}

#[test]
fn pre_prompt_replaces_the_first_prompt_and_binds_before_dispatch() {
    struct Startup;
    impl Hooks for Startup {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.set_prompt(Prompt::new("new> "));
            editor
                .bind_api()
                .apply_line(r#""x": beginning-of-line"#)
                .unwrap();
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"abxc\r".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    assert_eq!(
        editor
            .read_line(Prompt::new("old> "), &mut Startup)
            .unwrap(),
        ReadlineResult::Line(b"cab".to_vec())
    );
    let output = &editor.terminal().out;
    assert!(output.starts_with("new> "), "{output:?}");
    assert!(!output.contains("old>"), "{output:?}");
}

#[test]
fn pre_prompt_edit_is_undoable() {
    struct PrefillHook;
    impl Hooks for PrefillHook {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"base".to_vec()),
                point: Some(4),
                mark: None,
            });
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x1f\r".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut PrefillHook)
            .unwrap(),
        ReadlineResult::Line(Vec::new())
    );
}

#[test]
fn pre_input_hook_initializes_line_before_first_key() {
    struct PrefillHook {
        calls: usize,
    }

    impl Hooks for PrefillHook {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            self.calls += 1;
            editor.apply_edit(Edit {
                line: Some(b"base".to_vec()),
                point: Some(2),
                mark: None,
            });
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"X\r".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let mut hooks = PrefillHook { calls: 0 };

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"baXse".to_vec())
    );
    assert_eq!(hooks.calls, 1);
    assert!(
        editor.terminal().out.starts_with("> > base"),
        "pre_input no longer runs after the initial prompt: {:?}",
        editor.terminal().out
    );
}

#[test]
fn pre_input_can_bind_key_before_first_dispatch() {
    struct BindCtrlA {
        calls: usize,
    }

    impl Hooks for BindCtrlA {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            self.calls += 1;
            editor
                .bind_api()
                .bind_application_command(r#""\C-a""#, "insert-qq")
                .unwrap();
        }

        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "insert-qq");
            editor.insert_text(b"QQ");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x01ab\r".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let mut hooks = BindCtrlA { calls: 0 };

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"QQab".to_vec())
    );
    assert_eq!(hooks.calls, 1);
}

#[test]
fn pre_input_select_keymap_persists_across_emacs_reads() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a\r".to_vec()),
        TerminalEvent::Bytes(b"a\r".to_vec()),
    ]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let second = marker_maps(&mut editor, &KeyMapName::EmacsStandard);
    let mut hooks = SelectOnFirstRead {
        target: second,
        calls: 0,
    };

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"SECOND".to_vec())
    );
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"SECOND".to_vec())
    );
    assert_eq!(hooks.calls, 2);
}

#[test]
fn pre_input_select_keymap_resets_between_vi_reads() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a\r".to_vec()),
        TerminalEvent::Bytes(b"a\r".to_vec()),
    ]);
    let config = Config {
        editing_mode: readline::EditingMode::Vi,
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let second = marker_maps(&mut editor, &KeyMapName::ViInsert);
    let mut hooks = SelectOnFirstRead {
        target: second,
        calls: 0,
    };

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"SECOND".to_vec())
    );
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"FIRST".to_vec())
    );
    assert_eq!(hooks.calls, 2);
}

#[test]
fn pre_input_bind_api_for_keymap_leaves_dispatch_in_base_map() {
    struct BindOtherMap {
        second: KeyMapName,
        unknown_rejected: bool,
    }

    impl Hooks for BindOtherMap {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor
                .bind_api_for_keymap(&self.second)
                .unwrap()
                .bind_application_command(r#""b""#, "second-marker")
                .unwrap();
            let unknown = KeyMapName::Custom("no-such-map".into());
            assert!(matches!(
                editor.bind_api_for_keymap(&unknown),
                Err(readline::KeyMapError::UnknownName(_))
            ));
            self.unknown_rejected = true;
        }

        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            match context.command {
                "first-marker" => {
                    editor.select_keymap(&self.second.clone()).unwrap();
                    editor.insert_text(b"FIRST");
                }
                "second-marker" => {
                    editor.insert_text(b"SECOND");
                }
                other => panic!("unexpected command {other}"),
            }
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"ab\r".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let second = marker_maps(&mut editor, &KeyMapName::EmacsStandard);
    let mut hooks = BindOtherMap {
        second,
        unknown_rejected: false,
    };

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"FIRSTSECOND".to_vec())
    );
    assert!(hooks.unknown_rejected);
}

#[test]
fn pre_input_can_set_exact_byte_count_before_input() {
    struct ExactCutoff;

    impl Hooks for ExactCutoff {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.set_exact_byte_count_limit(std::num::NonZeroUsize::new(2).unwrap());
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"abcd".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut ExactCutoff)
            .unwrap(),
        ReadlineResult::Line(b"ab".to_vec())
    );
}

#[test]
fn pre_input_cutoff_accepts_prefilled_line_before_reading_input() {
    struct PrefilledCutoff;

    impl Hooks for PrefilledCutoff {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"already long".to_vec()),
                point: Some(12),
                mark: None,
            });
            editor.set_exact_byte_count_limit(std::num::NonZeroUsize::new(2).unwrap());
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"x".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut PrefilledCutoff)
            .unwrap(),
        ReadlineResult::Line(b"already long".to_vec())
    );
}

#[test]
fn startup_message_after_noop_listing_stays_adjacent() {
    struct NoopListingMessages;

    impl Hooks for NoopListingMessages {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.message("first note");
            editor.list_completions();
            editor.message("second note");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"ab\r".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .load_inputrc_str("set disable-completion on")
        .unwrap();

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut NoopListingMessages)
            .unwrap(),
        ReadlineResult::Line(b"ab".to_vec())
    );
    let output = &editor.terminal().out;
    assert!(output.contains("first note\r\n"), "{output:?}");
    assert!(
        output.contains("second note\r\n")
            && !output.contains("\x07\r\nsecond note")
            && !output.contains("first note\r\n\r\n"),
        "a no-op listing between messages must not insert a blank line: {output:?}"
    );
}

#[test]
fn hook_editor_message_writes_below_the_line_and_redisplays() {
    struct MessageHook {
        calls: usize,
    }

    impl Hooks for MessageHook {
        fn input_available_hook(&mut self, editor: &mut HookEditor<'_>) {
            self.calls += 1;
            if self.calls == 1 {
                editor.message("first note");
                editor.force_display_update();
                editor.message("second note");
            }
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"ab\r".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut MessageHook { calls: 0 })
            .unwrap(),
        ReadlineResult::Line(b"ab".to_vec())
    );
    let output = &editor.terminal().out;
    assert!(
        output.contains("first note\r\n"),
        "the first message must appear below the prompt: {output:?}"
    );
    assert!(
        output.contains("second note\r\n") && !output.contains("> second note"),
        "after a forced redisplay the second message must move below the line again, not append to the prompt: {output:?}"
    );
}

#[test]
fn hook_editor_runtime_configuration_matches_command_editor() {
    use std::sync::{Arc, Mutex};

    struct ParityHook {
        calls: usize,
        redisplay_calls: Arc<Mutex<usize>>,
        observed: Vec<(Option<String>, String, bool)>,
    }

    impl Hooks for ParityHook {
        fn input_available_hook(&mut self, editor: &mut HookEditor<'_>) {
            self.calls += 1;
            if self.calls == 1 {
                editor
                    .variables_mut()
                    .insert("parity-probe".to_owned(), "on".to_owned());
                editor.set_application_name("parity-app");
                editor
                    .load_inputrc_str("set completion-query-items 7\n")
                    .unwrap();
                let counter = self.redisplay_calls.clone();
                editor.set_redisplay_callback(move |ctx, mut io: readline::RedisplayIo<'_>| {
                    *counter.lock().unwrap() += 1;
                    io.write_bytes(ctx.line)?;
                    Ok(readline::RedisplayFrame::single_line())
                });
                editor.set_exact_byte_count_limit(std::num::NonZeroUsize::new(2).unwrap());
            }
            self.observed.push((
                editor.variables().get("parity-probe").cloned(),
                editor.application_name().to_owned(),
                editor
                    .variables()
                    .get("completion-query-items")
                    .is_some_and(|v| v == "7"),
            ));
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"abcd".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let mut hooks = ParityHook {
        calls: 0,
        redisplay_calls: Arc::new(Mutex::new(0)),
        observed: Vec::new(),
    };

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"ab".to_vec()),
        "the queued exact cutoff must accept at two raw bytes"
    );
    assert!(
        hooks
            .observed
            .iter()
            .all(|(probe, app, query)| *probe == Some("on".to_owned())
                && app == "parity-app"
                && *query),
        "later HookEditor calls must observe variables, application name, and inputrc state: {:?}",
        hooks.observed
    );
    assert!(
        *hooks.redisplay_calls.lock().unwrap() > 0,
        "the replacement redisplay installed through HookEditor must render this read"
    );
}

#[test]
fn completion_hook_exact_cutoff_applies_in_queue_order() {
    struct CompletionCutoff {
        calls: usize,
    }

    impl Hooks for CompletionCutoff {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.calls += 1;
            editor.set_exact_byte_count_limit(std::num::NonZeroUsize::new(2).unwrap());
            None
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"ab\t".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let mut hooks = CompletionCutoff { calls: 0 };

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"ab".to_vec()),
        "a cutoff queued by a completion hook must accept before more input"
    );
    assert_eq!(hooks.calls, 1);
}

#[test]
fn pre_input_deferred_prompt_appears_on_next_redisplay() {
    use std::task::Poll;

    struct ReplacePrompt {
        pre_input_calls: usize,
        prompt_replacement_calls: usize,
    }

    impl Hooks for ReplacePrompt {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            self.pre_input_calls += 1;
            self.prompt_replacement_calls += 1;
            editor
                .bind_api()
                .bind_application_command(r#""\C-a""#, "insert-qq")
                .unwrap();
            editor.set_prompt(Prompt::new("pre-input> "));
        }

        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "insert-qq");
            editor.insert_text(b"QQ");
        }
    }

    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let mut hooks = ReplacePrompt {
        pre_input_calls: 0,
        prompt_replacement_calls: 0,
    };
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("hook> "), &mut hooks)
        .unwrap();
    assert_eq!(hooks.pre_input_calls, 1);
    assert_eq!(hooks.prompt_replacement_calls, 1);
    {
        let initial = output.lock().unwrap().clone();
        assert_eq!(initial, "hook> ");
        assert!(
            !initial.contains("pre-input> "),
            "replacement must not redraw before input: {initial:?}"
        );
    }
    assert_eq!(
        read.feed(TerminalEvent::Bytes(b"\x01".to_vec()), &mut hooks)
            .unwrap(),
        Poll::Pending
    );
    {
        let redrawn = output.lock().unwrap().clone();
        assert!(
            redrawn.contains("pre-input> "),
            "replacement appears on redisplay after the first key: {redrawn:?}"
        );
    }
    assert_eq!(
        read.feed(TerminalEvent::Bytes(b"ab\r".to_vec()), &mut hooks)
            .unwrap(),
        Poll::Ready(ReadlineResult::Line(b"QQab".to_vec()))
    );
}

#[test]
fn pre_input_single_context_binds_edits_and_replaces_prompt_together() {
    use std::task::Poll;

    struct CombinedInput {
        calls: usize,
    }

    impl Hooks for CombinedInput {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            self.calls += 1;
            editor
                .bind_api()
                .bind_application_command(r#""\C-a""#, "insert-qq")
                .unwrap();
            editor.apply_edit(Edit {
                line: Some(b"base".to_vec()),
                point: Some(4),
                mark: None,
            });
            editor.set_prompt(Prompt::new("pre-input> "));
        }

        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "insert-qq");
            editor.insert_text(b"QQ");
        }
    }

    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let mut hooks = CombinedInput { calls: 0 };
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("hook> "), &mut hooks)
        .unwrap();
    assert_eq!(hooks.calls, 1);
    {
        let initial = output.lock().unwrap().clone();
        assert!(
            initial.contains("pre-input> base"),
            "edit with prompt replacement must redraw together: {initial:?}"
        );
    }
    assert_eq!(
        read.feed(TerminalEvent::Bytes(b"\x01".to_vec()), &mut hooks)
            .unwrap(),
        Poll::Pending
    );
    assert_eq!(
        read.feed(TerminalEvent::Bytes(b"ab\r".to_vec()), &mut hooks)
            .unwrap(),
        Poll::Ready(ReadlineResult::Line(b"baseQQab".to_vec()))
    );
}

#[test]
fn default_history_expansion_is_builtin_and_hooks_can_pass_through() {
    let result = line_with_history(
        vec![
            TerminalEvent::Bytes(b"!!".to_vec()),
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ],
        &["echo previous"],
        &mut (),
    );
    assert_eq!(result, ReadlineResult::Line(b"echo previous".to_vec()));

    struct PassThroughHistory;
    impl Hooks for PassThroughHistory {
        fn expand_history(
            &mut self,
            context: HistoryExpansionContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Result<HistoryExpansion, String> {
            Ok(HistoryExpansion::unchanged(context.line))
        }
    }

    let result = line_with_history(
        vec![
            TerminalEvent::Bytes(b"!!".to_vec()),
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ],
        &["echo previous"],
        &mut PassThroughHistory,
    );
    assert_eq!(result, ReadlineResult::Line(b"!!".to_vec()));
}

#[test]
fn expand_line_receives_context_and_can_set_point() {
    struct ExpandHook {
        seen: bool,
    }

    impl Hooks for ExpandHook {
        fn expand_line(
            &mut self,
            context: LineExpansionContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Edit> {
            assert_eq!(context.line, b"abcd");
            assert_eq!(context.point, 2);
            self.seen = true;
            Some(Edit {
                line: Some(b"wxyz".to_vec()),
                point: Some(1),
                mark: None,
            })
        }
    }

    let mut hooks = ExpandHook { seen: false };
    let result = line_with_history(
        vec![
            TerminalEvent::Bytes(b"abcd".to_vec()),
            TerminalEvent::Bytes(vec![0x02, 0x02, 0x1d]),
            TerminalEvent::Bytes(b"!\r".to_vec()),
        ],
        &[],
        &mut hooks,
    );
    assert_eq!(result, ReadlineResult::Line(b"w!xyz".to_vec()));
    assert!(hooks.seen);
}

#[test]
fn dynamic_history_uses_application_quoted_break_predicate() {
    struct QuotedBreakFilter {
        context: Option<CompletionContext>,
    }

    impl Hooks for QuotedBreakFilter {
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

        fn filter_completion_candidates(
            &mut self,
            context: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            assert!(candidates.is_empty());
            self.context = Some(context.clone());
        }
    }

    let input = b"run pre\xff^ fi";
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        [input.as_slice(), b"\x0f\r"].concat(),
    )]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .load_inputrc_str(r#""\C-o": dynamic-complete-history"#)
        .unwrap();
    let mut hooks = QuotedBreakFilter { context: None };

    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(input.to_vec())
    );
    let context = hooks.context.expect("history filter context");
    assert_eq!(context.word_start, 4);
    assert_eq!(context.word, b"pre\xff^ fi");
}

#[test]
fn spell_correction_uses_application_quoted_break_predicate() {
    struct QuotedBreakSpellCorrection {
        context: Option<(usize, usize, Vec<u8>)>,
    }

    impl Hooks for QuotedBreakSpellCorrection {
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

        fn spell_correct(
            &mut self,
            context: SpellCorrectionContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.context = Some((context.word_start, context.word_end, context.word.to_vec()));
            None
        }
    }

    let input = b"run pre\xff^ fi";
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        [input.as_slice(), b"\x0f\r"].concat(),
    )]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .load_inputrc_str(r#""\C-o": spell-correct-word"#)
        .unwrap();
    let mut hooks = QuotedBreakSpellCorrection { context: None };

    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(input.to_vec())
    );
    assert_eq!(
        hooks.context,
        Some((4, input.len(), b"pre\xff^ fi".to_vec()))
    );
}

#[test]
fn quote_completion_controls_hook_quoting_and_builtin_fallback() {
    struct QuoteHook {
        quote: bool,
    }

    impl Hooks for QuoteHook {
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
            assert!(context.quote_filename);
            self.quote.then(|| b"hook quoted".to_vec())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"alp".to_vec()),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line
        .read_line(Prompt::new("> "), &mut QuoteHook { quote: false })
        .unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alpha\\ file ".to_vec()));

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"alp".to_vec()),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line
        .read_line(Prompt::new("> "), &mut QuoteHook { quote: true })
        .unwrap();
    assert_eq!(result, ReadlineResult::Line(b"hook quoted ".to_vec()));
}

#[test]
fn shell_words_only_affects_history_words_not_shell_word_motion() {
    struct WordsOnlyHook {
        words_called: Cell<bool>,
    }

    impl Hooks for WordsOnlyHook {
        fn shell_words(&mut self, _: &[u8], _editor: &mut HookEditor<'_>) -> Option<Vec<Vec<u8>>> {
            self.words_called.set(true);
            Some(vec![b"HOOKWORD".to_vec()])
        }
    }

    let mut hooks = WordsOnlyHook {
        words_called: Cell::new(false),
    };
    let result = line_with_history(
        vec![
            TerminalEvent::Bytes(vec![0x19]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ],
        &["echo builtin"],
        &mut hooks,
    );
    assert_eq!(result, ReadlineResult::Line(b"HOOKWORD".to_vec()));
    assert!(hooks.words_called.get());

    let mut hooks = WordsOnlyHook {
        words_called: Cell::new(false),
    };
    let result = line_with_history(
        vec![
            TerminalEvent::Bytes(b"aa:bb".to_vec()),
            TerminalEvent::Bytes(vec![0x01, 0x06]),
            TerminalEvent::Bytes(b"X\r".to_vec()),
        ],
        &[],
        &mut hooks,
    );
    assert_eq!(result, ReadlineResult::Line(b"aa:bbX".to_vec()));
    assert!(!hooks.words_called.get());
}

#[test]
fn invalid_shell_word_spans_fall_back_to_builtin_parser() {
    struct InvalidSpanHook;
    impl Hooks for InvalidSpanHook {
        fn shell_word_spans(
            &mut self,
            _: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<(usize, usize)>> {
            Some(vec![(2, 2), (1, 4)])
        }
    }

    let result = line_with_history(
        vec![
            TerminalEvent::Bytes(b"aa bb".to_vec()),
            TerminalEvent::Bytes(vec![0x01, 0x06]),
            TerminalEvent::Bytes(b"X\r".to_vec()),
        ],
        &[],
        &mut InvalidSpanHook,
    );
    assert_eq!(result, ReadlineResult::Line(b"aaX bb".to_vec()));
}

#[test]
fn complete_none_and_bashdefault_use_default_complete() {
    struct DefaultHook {
        complete_empty_with_bashdefault: bool,
        default_called: Cell<bool>,
    }

    impl Hooks for DefaultHook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.complete_empty_with_bashdefault
                .then(|| CompletionResponse {
                    common_prefix: None,
                    candidates: Vec::new(),
                    options: CompletionOptions {
                        bashdefault: true,
                        ..Default::default()
                    },
                })
        }

        fn default_complete(
            &mut self,
            _: &CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.default_called.set(true);
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"defaulted".to_vec())],
                options: CompletionOptions::default(),
            })
        }
    }

    for complete_empty_with_bashdefault in [false, true] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"def".to_vec()),
            TerminalEvent::Bytes(b"\t".to_vec()),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut hooks = DefaultHook {
            complete_empty_with_bashdefault,
            default_called: Cell::new(false),
        };
        let mut line = Editor::new(Config::default(), terminal, History::new());
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(result, ReadlineResult::Line(b"defaulted ".to_vec()));
        assert!(hooks.default_called.get());
    }
}

#[test]
fn primary_and_default_completion_rewrite_candidates_before_filtering() {
    struct CompletionHook {
        use_default: bool,
        filter_calls: usize,
    }

    fn response() -> CompletionResponse {
        CompletionResponse {
            common_prefix: None,
            candidates: vec![CompletionCandidate::plain(b"alpha".to_vec())],
            options: CompletionOptions {
                replacement_suffix: Some(b".rs".to_vec()),
                nospace: true,
                ..Default::default()
            },
        }
    }

    impl Hooks for CompletionHook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            (!self.use_default).then(response)
        }

        fn default_complete(
            &mut self,
            _: &CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.use_default.then(response)
        }

        fn filter_completion_candidates(
            &mut self,
            _: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            _: &mut HookEditor<'_>,
        ) {
            assert_eq!(candidates.len(), 1);
            assert_eq!(candidates[0].replacement_bytes(), b"alpha.rs");
            self.filter_calls += 1;
        }
    }

    for use_default in [false, true] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"al\t\r".to_vec())]);
        let config = Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        };
        let mut line = Editor::new(config, terminal, History::new());
        let mut hooks = CompletionHook {
            use_default,
            filter_calls: 0,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(result, ReadlineResult::Line(b"alpha.rs".to_vec()));
        assert_eq!(hooks.filter_calls, 1);
    }
}

#[test]
fn dynamic_history_completion_filters_candidates_without_calling_complete() {
    struct FilterHook {
        calls: usize,
    }

    impl Hooks for FilterHook {
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            panic!("dynamic history completion must not call complete");
        }

        fn filter_completion_candidates(
            &mut self,
            context: &CompletionContext,
            candidates: &mut Vec<CompletionCandidate>,
            editor: &mut HookEditor<'_>,
        ) {
            assert_eq!(
                *context,
                CompletionContext {
                    line: b"al".to_vec(),
                    point: 2,
                    word_start: 0,
                    word_end: 2,
                    word: b"al".to_vec(),
                    quote_character: None,
                    found_quote: false,
                    quoted_ranges: Vec::new(),
                    key: b"\x0f".to_vec(),
                    completion_type: CompletionType::DynamicHistory,
                }
            );
            assert_eq!(
                candidates
                    .iter()
                    .map(CompletionCandidate::replacement_bytes)
                    .collect::<Vec<_>>(),
                [b"alpine".as_slice(), b"alpha".as_slice()]
            );
            if self.calls == 0 {
                candidates.clear();
            } else {
                editor.insert_text(b"!");
            }
            self.calls += 1;
        }
    }

    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"al\x0f\x0f\r".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut history = History::new();
    history.push("echo alpha");
    history.push("echo alpine");
    let mut editor = Editor::new(config, terminal, history);
    editor
        .load_inputrc_str(r#""\C-o": dynamic-complete-history"#)
        .unwrap();
    let mut hooks = FilterHook { calls: 0 };
    let result = editor.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(hooks.calls, 2);
    assert_eq!(result, ReadlineResult::Line(b"al!".to_vec()));
    assert_eq!(editor.terminal().out.matches('\x07').count(), 1);
}

#[test]
fn glob_expand_uses_byte_patterns() {
    struct GlobHook;
    impl Hooks for GlobHook {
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
        TerminalEvent::Bytes(vec![0x18, b'*']),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut GlobHook).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"pre\xff-match".to_vec()));
}

#[test]
fn glob_expand_edit_cancels_insertion() {
    struct EditingGlobHook {
        edited: bool,
    }
    impl Hooks for EditingGlobHook {
        fn glob_expand(
            &mut self,
            _pattern: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<Vec<u8>>> {
            self.edited = true;
            editor.insert_text(b"X");
            Some(vec![b"match".to_vec()])
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"pre*".to_vec()),
        TerminalEvent::Bytes(vec![0x18, b'*']),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = EditingGlobHook { edited: false };
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(hooks.edited);
    assert_eq!(result, ReadlineResult::Line(b"pre*X".to_vec()));
}

#[test]
fn glob_expand_none_with_edit_cancels_insertion() {
    struct DecliningEditingGlobHook {
        edited: bool,
    }
    impl Hooks for DecliningEditingGlobHook {
        fn glob_expand(
            &mut self,
            _pattern: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<Vec<u8>>> {
            self.edited = true;
            editor.insert_text(b"X");
            None
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"pre*".to_vec()),
        TerminalEvent::Bytes(vec![0x18, b'*']),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = DecliningEditingGlobHook { edited: false };
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(hooks.edited);
    assert_eq!(result, ReadlineResult::Line(b"pre*X".to_vec()));
}

#[test]
fn glob_expand_failed_undo_still_expands() {
    struct UndoOnlyGlobHook;
    impl Hooks for UndoOnlyGlobHook {
        fn glob_expand(
            &mut self,
            _pattern: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<Vec<u8>>> {
            editor.undo();
            None
        }
    }

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("matched"), "").unwrap();
    let pattern = format!("{}/*", dir.path().display());
    let mut history = History::new();
    history.push(&pattern);
    // Recall the pattern from history so the draft carries an empty undo
    // list: typing the pattern would leave a pending undo entry that a
    // queued undo could actually consume.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x10".to_vec()),
        TerminalEvent::Bytes(vec![0x18, b'*']),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, history);
    let mut hooks = UndoOnlyGlobHook;
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    let expected = format!("{}/matched", dir.path().display()).into_bytes();
    assert_eq!(
        result,
        ReadlineResult::Line(expected),
        "a queued undo that cannot edit the draft must not suppress glob enumeration"
    );
}

#[test]
fn quote_completion_edit_cancels_insertion() {
    struct EditingQuoteHook {
        edited: bool,
    }
    impl Hooks for EditingQuoteHook {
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

        fn quote_completion(
            &mut self,
            _context: QuoteContext<'_>,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            self.edited = true;
            editor.insert_text(b"!");
            Some(b"quoted".to_vec())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"al\t\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = EditingQuoteHook { edited: false };
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(hooks.edited);
    assert_eq!(result, ReadlineResult::Line(b"al!".to_vec()));
}

#[test]
fn completion_quote_characters_edit_cancels_completion() {
    struct EditingQuoteCharsHook {
        edited: bool,
    }
    impl Hooks for EditingQuoteCharsHook {
        fn completion_quote_characters(&mut self, editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            self.edited = true;
            editor.insert_text(b"!");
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

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"al\t\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = EditingQuoteCharsHook { edited: false };
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(hooks.edited);
    assert_eq!(result, ReadlineResult::Line(b"al!".to_vec()));
}

#[test]
fn completion_quote_state_edit_stops_later_word_selection_hooks() {
    struct EditingQuoteStateHook {
        edited: bool,
        later_calls: usize,
    }
    impl Hooks for EditingQuoteStateHook {
        fn completion_quote_state(
            &mut self,
            _line: &[u8],
            _point: usize,
            editor: &mut HookEditor<'_>,
        ) -> Option<CompletionQuoteState> {
            self.edited = true;
            editor.insert_text(b"!");
            None
        }

        fn completion_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            self.later_calls += 1;
            None
        }

        fn completion_quote_characters(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            self.later_calls += 1;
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

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"al\t\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = EditingQuoteStateHook {
        edited: false,
        later_calls: 0,
    };
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(hooks.edited);
    assert_eq!(hooks.later_calls, 0, "no later hook may run after the edit");
    assert_eq!(result, ReadlineResult::Line(b"al!".to_vec()));
}

#[test]
fn filename_quote_characters_edit_cancels_insertion() {
    struct EditingFilenameQuotesHook {
        edited: bool,
    }
    impl Hooks for EditingFilenameQuotesHook {
        fn filename_quote_characters(&mut self, editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            self.edited = true;
            editor.insert_text(b"!");
            Some(b"#".to_vec())
        }

        fn complete(
            &mut self,
            _request: CompletionRequest,
            _editor: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::plain(b"a#b".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"a\t\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = EditingFilenameQuotesHook { edited: false };
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert!(hooks.edited);
    assert_eq!(result, ReadlineResult::Line(b"a!".to_vec()));
}

#[test]
fn reopened_filename_segment_preserves_full_callback_context_and_quote_override() {
    struct SegmentHook {
        line: Vec<u8>,
        word: Vec<u8>,
        value: Vec<u8>,
        override_quote: bool,
        saw_complete: bool,
        saw_default: bool,
        saw_quote: bool,
    }

    impl SegmentHook {
        fn check_request(&self, request: &CompletionRequest) {
            assert_eq!(request.context.line, self.line);
            assert_eq!(request.context.point, self.line.len());
            assert_eq!(request.context.word_start, 5);
            assert_eq!(request.context.word_end, self.line.len());
            assert_eq!(request.context.word, self.word);
        }
    }

    impl Hooks for SegmentHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.check_request(&request);
            self.saw_complete = true;
            None
        }

        fn default_complete(
            &mut self,
            request: &CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.check_request(request);
            self.saw_default = true;
            None
        }

        fn quote_completion(
            &mut self,
            context: QuoteContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(context.line, self.line);
            assert_eq!(context.point, self.line.len());
            assert_eq!(context.word_start, 5);
            assert_eq!(context.word_end, self.line.len());
            assert_eq!(context.word, self.word);
            assert_eq!(context.quote, Some('\''));
            assert_eq!(context.value, self.value);
            self.saw_quote = true;
            self.override_quote.then(|| b"hook quoted".to_vec())
        }
    }

    let dir = tempfile::tempdir().unwrap();
    for name in ["eagle-one", "eagle-two"] {
        std::fs::write(dir.path().join(name), b"").unwrap();
    }
    let segment = format!("{}/e", dir.path().display());
    let input = format!("echo 'sa'f'{segment}").into_bytes();
    for command in ["complete", "complete-filename"] {
        for override_quote in [false, true] {
            let terminal = MemoryTerminal::with_events(vec![
                TerminalEvent::Bytes(input.clone()),
                TerminalEvent::Bytes(b"\x0fX\r".to_vec()),
            ]);
            let mut line = Editor::new(Config::default(), terminal, History::new());
            line.load_inputrc_str(&format!("\"\\C-o\": {command}"))
                .unwrap();
            let mut hooks = SegmentHook {
                line: input.clone(),
                word: format!("saf{segment}").into_bytes(),
                value: format!("saf{segment}agle-").into_bytes(),
                override_quote,
                saw_complete: false,
                saw_default: false,
                saw_quote: false,
            };
            let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
            let expected = if override_quote {
                b"echo hook quotedX".to_vec()
            } else {
                format!("echo 'sa'f'{segment}agle-X").into_bytes()
            };
            assert_eq!(result, ReadlineResult::Line(expected));
            assert!(hooks.saw_complete && hooks.saw_quote);
            assert_eq!(hooks.saw_default, command == "complete");
        }
    }
}

#[test]
fn reopened_quote_does_not_rescope_application_completion_candidates() {
    struct ApplicationHook {
        use_default: bool,
    }

    impl ApplicationHook {
        fn response(&self, request: &CompletionRequest) -> CompletionResponse {
            assert_eq!(request.context.line, b"echo 'sa'f'e");
            assert_eq!(request.context.point, 12);
            assert_eq!(request.context.word_start, 5);
            assert_eq!(request.context.word_end, 12);
            assert_eq!(request.context.word, b"safe");
            CompletionResponse {
                common_prefix: None,
                candidates: vec![
                    CompletionCandidate::plain(b"safe-one".to_vec()),
                    CompletionCandidate::plain(b"safe-two".to_vec()),
                ],
                options: CompletionOptions {
                    filenames: true,
                    ..Default::default()
                },
            }
        }
    }

    impl Hooks for ApplicationHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            (!self.use_default).then(|| self.response(&request))
        }

        fn default_complete(
            &mut self,
            request: &CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert!(self.use_default);
            Some(self.response(request))
        }

        fn quote_completion(
            &mut self,
            context: QuoteContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(context.word, b"safe");
            assert_eq!(context.value, b"safe-");
            None
        }
    }

    for use_default in [false, true] {
        let terminal =
            MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"echo 'sa'f'e\tX\r".to_vec())]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        let result = line
            .read_line(Prompt::new("> "), &mut ApplicationHook { use_default })
            .unwrap();
        assert_eq!(result, ReadlineResult::Line(b"echo 'safe-'X".to_vec()));
    }
}

#[test]
fn fullquote_ansi_c_completion_reuses_existing_closer() {
    struct FullquoteHook {
        filenames: bool,
        called: bool,
    }
    impl Hooks for FullquoteHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, b"echo $'saf'");
            assert_eq!(request.context.point, request.context.line.len() - 1);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"saf'file".to_vec())],
                options: CompletionOptions {
                    filenames: self.filenames,
                    fullquote: true,
                    ..Default::default()
                },
            })
        }
    }

    for filenames in [false, true] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"echo $'saf'\x1b[D".to_vec()),
            TerminalEvent::Bytes(b"\tX\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        let mut hooks = FullquoteHook {
            filenames,
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(b"echo $'saf'\\''file' X".to_vec())
        );
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0
        );
    }
}

#[test]
fn quote_completion_reports_single_and_multiple_matches() {
    struct MatchTypeHook {
        candidates: Vec<Vec<u8>>,
        calls: Vec<(Vec<u8>, bool, bool)>,
    }

    impl Hooks for MatchTypeHook {
        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                candidates: self
                    .candidates
                    .iter()
                    .cloned()
                    .map(CompletionCandidate::plain)
                    .collect(),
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
            self.calls.push((
                context.value.to_vec(),
                context.multiple_matches,
                context.quote_filename,
            ));
            None
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"al\t\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = MatchTypeHook {
        candidates: vec![b"alpha".to_vec()],
        calls: Vec::new(),
    };
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"alpha".to_vec())
    );
    assert_eq!(hooks.calls, vec![(b"alpha".to_vec(), false, true)]);

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"al\t\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = MatchTypeHook {
        candidates: vec![b"alpha one".to_vec(), b"alpha two".to_vec()],
        calls: Vec::new(),
    };
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"alpha\\ ".to_vec())
    );
    assert_eq!(hooks.calls, vec![(b"alpha ".to_vec(), true, true)]);
}

#[test]
fn fullquote_calls_quote_completion_for_non_filename_candidates() {
    struct FullquoteHook {
        fullquote: bool,
        quote_calls: usize,
        called: bool,
    }

    impl Hooks for FullquoteHook {
        fn filename_quote_characters(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b"#".to_vec())
        }

        fn quote_completion(
            &mut self,
            context: QuoteContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            if !context.quote_filename {
                return None;
            }
            self.quote_calls += 1;
            Some(b"Q".to_vec())
        }

        fn complete(
            &mut self,
            _request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.called = true;
            Some(CompletionResponse {
                candidates: vec![CompletionCandidate::plain(b"a#b".to_vec())],
                options: CompletionOptions {
                    fullquote: self.fullquote,
                    suppress_append: true,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            })
        }
    }

    for (fullquote, expected, quote_calls) in
        [(false, b"a#b".as_slice(), 0), (true, b"Q".as_slice(), 1)]
    {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"a\t\r".to_vec())]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        let mut hooks = FullquoteHook {
            fullquote,
            quote_calls: 0,
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.to_vec()),
            "fullquote={fullquote}"
        );
        assert!(hooks.called);
        assert_eq!(hooks.quote_calls, quote_calls, "fullquote={fullquote}");
    }
}

#[test]
fn fullquote_ansi_c_completion_overrides_noquote() {
    struct FullquoteHook {
        noquote: bool,
        called: bool,
    }
    impl Hooks for FullquoteHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, b"echo $'saf");
            assert_eq!(request.context.point, request.context.line.len());
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"saf'file".to_vec())],
                options: CompletionOptions {
                    fullquote: true,
                    noquote: self.noquote,
                    ..Default::default()
                },
            })
        }
    }

    for noquote in [false, true] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"echo $'saf".to_vec()),
            TerminalEvent::Bytes(b"\tX\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        let mut hooks = FullquoteHook {
            noquote,
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(b"echo $'saf'\\''file' X".to_vec())
        );
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0
        );
    }
}

#[test]
fn menu_nospace_ansi_c_completion_inserts_without_separator() {
    struct MenuHook {
        noquote: bool,
        called: bool,
    }
    impl Hooks for MenuHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, b"echo $'saf");
            assert_eq!(request.context.point, request.context.line.len());
            assert_eq!(request.context.word, b"saf");
            assert_eq!(
                request.context.completion_type,
                CompletionType::MenuComplete
            );
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![
                    CompletionCandidate::plain(b"saf file-one".to_vec()),
                    CompletionCandidate::plain(b"saf file-two".to_vec()),
                ],
                options: CompletionOptions {
                    filenames: true,
                    noquote: self.noquote,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    for noquote in [false, true] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"echo $'saf".to_vec()),
            TerminalEvent::Bytes(b"\x0fX\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
        let mut hooks = MenuHook {
            noquote,
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(b"echo $'saf file-one'X".to_vec())
        );
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0
        );
    }
}

#[test]
fn ambiguous_nospace_ansi_c_completion_keeps_common_prefix_open() {
    struct AmbiguousHook {
        noquote: bool,
        called: bool,
    }
    impl Hooks for AmbiguousHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, b"echo $'saf");
            assert_eq!(request.context.point, request.context.line.len());
            assert_eq!(request.context.word, b"saf");
            assert_eq!(request.context.completion_type, CompletionType::Complete);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![
                    CompletionCandidate::plain(b"saf file-one".to_vec()),
                    CompletionCandidate::plain(b"saf file-two".to_vec()),
                ],
                options: CompletionOptions {
                    filenames: true,
                    noquote: self.noquote,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    for noquote in [false, true] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"echo $'saf".to_vec()),
            TerminalEvent::Bytes(b"\tX\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        let mut hooks = AmbiguousHook {
            noquote,
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(result, ReadlineResult::Line(b"echo $'saf file-X".to_vec()));
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            1
        );
    }
}

#[test]
fn fullquote_ansi_c_completion_respects_skip_completed_text_suffix() {
    struct FullquoteSuffixHook {
        called: bool,
    }
    impl Hooks for FullquoteSuffixHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, b"echo $'saf file'");
            assert_eq!(request.context.point, request.context.line.len() - 5);
            assert_eq!(request.context.completion_type, CompletionType::Complete);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"saf file".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    fullquote: true,
                    noquote: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    for (skip, expected) in [
        ("on", b"echo $'saf file'X".as_slice()),
        ("off", b"echo $'saf file'Xfile'".as_slice()),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"echo $'saf file'".to_vec()),
            TerminalEvent::Bytes(b"\x1b[D\x1b[D\x1b[D\x1b[D\x1b[D\tX\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.variables_mut()
            .insert("skip-completed-text".to_string(), skip.to_string());
        let mut hooks = FullquoteSuffixHook { called: false };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.to_vec()),
            "skip={skip}"
        );
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0
        );
    }
}

#[test]
fn fullquote_closed_ansi_c_safe_candidate_replaces_the_quoted_word() {
    struct SafeCandidateHook {
        called: bool,
        expected_type: CompletionType,
    }
    impl Hooks for SafeCandidateHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.called = true;
            assert_eq!(request.context.line, b"echo $'\\x61'");
            assert_eq!(request.context.point, request.context.line.len());
            assert_eq!(request.context.completion_type, self.expected_type);
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"a".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    fullquote: true,
                    noquote: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }
    for (menu_complete, expected_type) in [
        (false, CompletionType::Complete),
        (true, CompletionType::MenuComplete),
    ] {
        let terminal =
            MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"echo $'\\x61'\t\r".to_vec())]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        if menu_complete {
            line.load_inputrc_str("\"\\C-i\": menu-complete").unwrap();
        }
        let mut hooks = SafeCandidateHook {
            called: false,
            expected_type,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(result, ReadlineResult::Line(b"echo a".to_vec()));
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0
        );
    }
}

#[test]
fn closed_ansi_c_safe_candidate_without_filename_option_is_unquoted() {
    struct SafeCandidateHook {
        expected_type: CompletionType,
        fullquote: bool,
    }
    impl Hooks for SafeCandidateHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, b"echo $'\\x61'");
            assert_eq!(request.context.point, request.context.line.len());
            assert_eq!(request.context.completion_type, self.expected_type);
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"a".to_vec())],
                options: CompletionOptions {
                    preserve_duplicates: false,
                    fullquote: self.fullquote,
                    ..CompletionOptions::default()
                },
            })
        }
    }
    for fullquote in [false, true] {
        for (menu_complete, expected_type) in [
            (false, CompletionType::Complete),
            (true, CompletionType::MenuComplete),
        ] {
            let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
                b"echo $'\\x61'\t\r".to_vec(),
            )]);
            let mut line = Editor::new(Config::default(), terminal, History::new());
            if menu_complete {
                line.load_inputrc_str("\"\\C-i\": menu-complete").unwrap();
            }
            let mut hooks = SafeCandidateHook {
                expected_type,
                fullquote,
            };
            let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
            assert_eq!(
                result,
                ReadlineResult::Line(b"echo a ".to_vec()),
                "fullquote={fullquote} menu_complete={menu_complete}"
            );
            assert_eq!(
                line.terminal()
                    .out
                    .bytes()
                    .filter(|byte| *byte == b'\x07')
                    .count(),
                0
            );
        }
    }
}

#[test]
fn fullquote_escaped_ansi_c_suffix_preserves_raw_overlap_behavior() {
    struct EscapedSuffixHook {
        called: bool,
    }
    impl Hooks for EscapedSuffixHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            let input = b"echo $'saf\\'file'";
            assert_eq!(request.context.line, input);
            assert_eq!(request.context.point, input.len() - 7);
            assert_eq!(request.context.completion_type, CompletionType::Complete);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"saf'file".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    fullquote: true,
                    noquote: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    let input = b"echo $'saf\\'file'".to_vec();
    let expected = b"echo $'saf'\\''file'X\\'file'";
    for skip in ["on", "off"] {
        let mut events = vec![TerminalEvent::Bytes(input.clone())];
        for _ in 0..7 {
            events.push(TerminalEvent::Bytes(b"\x1b[D".to_vec()));
        }
        events.push(TerminalEvent::Bytes(b"\tX\r".to_vec()));
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.variables_mut()
            .insert("skip-completed-text".to_string(), skip.to_string());
        let mut hooks = EscapedSuffixHook { called: false };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.to_vec()),
            "skip={skip}"
        );
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0
        );
    }
}

#[test]
fn fullquote_ansi_c_completion_preserves_radix_escape_suffixes_at_cursor_splits() {
    struct RadixSuffixHook {
        input: Vec<u8>,
        point: usize,
        completion_type: CompletionType,
        called: bool,
    }
    impl Hooks for RadixSuffixHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.input);
            assert_eq!(request.context.point, self.point);
            assert_eq!(request.context.completion_type, self.completion_type);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"safe space-tail".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    fullquote: true,
                    noquote: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    let cases = [
        (
            "hex before escape",
            b"\\x20tail".as_slice(),
            8,
            b"\\x20tail".as_slice(),
        ),
        (
            "hex after x",
            b"\\x20tail".as_slice(),
            6,
            b"20tail".as_slice(),
        ),
        (
            "hex after first digit",
            b"\\x20tail".as_slice(),
            5,
            b"0tail".as_slice(),
        ),
        (
            "hex after escape",
            b"\\x20tail".as_slice(),
            4,
            b"tail".as_slice(),
        ),
        (
            "octal before escape",
            b"\\040tail".as_slice(),
            8,
            b"\\040tail".as_slice(),
        ),
        (
            "octal after zero",
            b"\\040tail".as_slice(),
            6,
            b"40tail".as_slice(),
        ),
        (
            "octal after second digit",
            b"\\040tail".as_slice(),
            5,
            b"0tail".as_slice(),
        ),
        (
            "octal after escape",
            b"\\040tail".as_slice(),
            4,
            b"tail".as_slice(),
        ),
    ];
    let modes = [
        (
            "complete",
            CompletionType::Complete,
            b"\tX\r".as_slice(),
            false,
        ),
        (
            "menu-complete",
            CompletionType::MenuComplete,
            b"\x0fX\r".as_slice(),
            true,
        ),
    ];

    for skip in ["on", "off"] {
        for (mode, completion_type, completion_keys, menu_complete) in modes {
            for (case, escape, left_count, suffix) in cases {
                let mut input = b"echo $'safe".to_vec();
                input.extend_from_slice(escape);
                let mut events = vec![TerminalEvent::Bytes(input.clone())];
                for _ in 0..left_count {
                    events.push(TerminalEvent::Bytes(b"\x1b[D".to_vec()));
                }
                events.push(TerminalEvent::Bytes(completion_keys.to_vec()));
                let terminal = MemoryTerminal::with_events(events);
                let mut line = Editor::new(Config::default(), terminal, History::new());
                if menu_complete {
                    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
                }
                line.variables_mut()
                    .insert("skip-completed-text".to_string(), skip.to_string());
                let point = input.len() - left_count;
                let mut hooks = RadixSuffixHook {
                    input,
                    point,
                    completion_type,
                    called: false,
                };
                let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
                let mut expected = b"echo $'safe space-tail'X".to_vec();
                expected.extend_from_slice(suffix);
                assert_eq!(
                    result,
                    ReadlineResult::Line(expected),
                    "mode={mode} skip={skip} case={case}"
                );
                assert!(hooks.called);
                assert_eq!(
                    line.terminal()
                        .out
                        .bytes()
                        .filter(|byte| *byte == b'\x07')
                        .count(),
                    0,
                    "mode={mode} skip={skip} case={case}"
                );
            }
        }
    }
}

#[test]
fn fullquote_ansi_c_completion_preserves_radix_suffix_before_closer() {
    struct RadixCloserHook {
        input: Vec<u8>,
        point: usize,
        completion_type: CompletionType,
        called: bool,
    }
    impl Hooks for RadixCloserHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.input);
            assert_eq!(request.context.point, self.point);
            assert_eq!(request.context.completion_type, self.completion_type);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"safe space-tail".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    fullquote: true,
                    noquote: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    let cases = [
        (
            "hex after x",
            b"echo $'safe\\x20tail'".as_slice(),
            7,
            b"20tail'".as_slice(),
        ),
        (
            "hex after escape",
            b"echo $'safe\\x20tail'".as_slice(),
            5,
            b"tail'".as_slice(),
        ),
        (
            "octal after zero",
            b"echo $'safe\\040tail'".as_slice(),
            7,
            b"40tail'".as_slice(),
        ),
        (
            "octal after escape",
            b"echo $'safe\\040tail'".as_slice(),
            5,
            b"tail'".as_slice(),
        ),
    ];
    let modes = [
        (
            "complete",
            CompletionType::Complete,
            b"\tX\r".as_slice(),
            false,
        ),
        (
            "menu-complete",
            CompletionType::MenuComplete,
            b"\x0fX\r".as_slice(),
            true,
        ),
    ];

    for skip in ["on", "off"] {
        for (mode, completion_type, completion_keys, menu_complete) in modes {
            for (case, input, left_count, suffix) in cases {
                let mut events = vec![TerminalEvent::Bytes(input.to_vec())];
                for _ in 0..left_count {
                    events.push(TerminalEvent::Bytes(b"\x1b[D".to_vec()));
                }
                events.push(TerminalEvent::Bytes(completion_keys.to_vec()));
                let terminal = MemoryTerminal::with_events(events);
                let mut line = Editor::new(Config::default(), terminal, History::new());
                if menu_complete {
                    line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
                }
                line.variables_mut()
                    .insert("skip-completed-text".to_string(), skip.to_string());
                let mut hooks = RadixCloserHook {
                    input: input.to_vec(),
                    point: input.len() - left_count,
                    completion_type,
                    called: false,
                };
                let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
                let mut expected = b"echo $'safe space-tail'X".to_vec();
                expected.extend_from_slice(suffix);
                assert_eq!(
                    result,
                    ReadlineResult::Line(expected),
                    "mode={mode} skip={skip} case={case}"
                );
                assert!(hooks.called);
                assert_eq!(
                    line.terminal()
                        .out
                        .bytes()
                        .filter(|byte| *byte == b'\x07')
                        .count(),
                    0,
                    "mode={mode} skip={skip} case={case}"
                );
            }
        }
    }
}

#[test]
fn fullquote_ansi_c_completion_replaces_radix_prefix_boundaries() {
    struct RadixPrefixHook {
        input: Vec<u8>,
        called: bool,
    }
    impl Hooks for RadixPrefixHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.input);
            assert_eq!(request.context.point, self.input.len());
            assert_eq!(request.context.completion_type, CompletionType::Complete);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"safe space-tail".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    fullquote: true,
                    noquote: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    let cases = [
        ("hex prefix", b"echo $'safe\\x".as_slice()),
        ("hex partial", b"echo $'safe\\x2".as_slice()),
        ("octal prefix", b"echo $'safe\\0".as_slice()),
        ("octal partial", b"echo $'safe\\04".as_slice()),
        ("hex escape", b"echo $'safe\\x20tail".as_slice()),
        ("octal escape", b"echo $'safe\\040tail".as_slice()),
    ];
    for skip in ["on", "off"] {
        for (case, input) in cases {
            let terminal = MemoryTerminal::with_events(vec![
                TerminalEvent::Bytes(input.to_vec()),
                TerminalEvent::Bytes(b"\tX\r".to_vec()),
            ]);
            let mut line = Editor::new(Config::default(), terminal, History::new());
            line.variables_mut()
                .insert("skip-completed-text".to_string(), skip.to_string());
            let mut hooks = RadixPrefixHook {
                input: input.to_vec(),
                called: false,
            };
            let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
            assert_eq!(
                result,
                ReadlineResult::Line(b"echo $'safe space-tail'X".to_vec()),
                "skip={skip} case={case}"
            );
            assert!(hooks.called);
            assert_eq!(
                line.terminal()
                    .out
                    .bytes()
                    .filter(|byte| *byte == b'\x07')
                    .count(),
                0,
                "skip={skip} case={case}"
            );
        }
    }
}

#[test]
fn fullquote_ansi_c_directory_completion_marks_radix_split_suffixes() {
    struct RadixDirectoryHook {
        input: Vec<u8>,
        point: usize,
        completion_type: CompletionType,
        candidate: Vec<u8>,
        called: bool,
    }
    impl Hooks for RadixDirectoryHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.input);
            assert_eq!(request.context.point, self.point);
            assert_eq!(request.context.completion_type, self.completion_type);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(self.candidate.clone())],
                options: CompletionOptions {
                    filenames: true,
                    fullquote: true,
                    noquote: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("safe space-tail");
    std::fs::create_dir(&directory).unwrap();
    let prefix = root.path().join("safe").to_string_lossy().into_owned();
    let candidate = directory.to_string_lossy().into_owned().into_bytes();
    let cases = [
        (
            "hex after x",
            format!("echo $'{prefix}\\x20tail'").into_bytes(),
            7,
            b"20tail'".as_slice(),
        ),
        (
            "hex after escape",
            format!("echo $'{prefix}\\x20tail'").into_bytes(),
            5,
            b"tail'".as_slice(),
        ),
        (
            "octal after zero",
            format!("echo $'{prefix}\\040tail'").into_bytes(),
            7,
            b"40tail'".as_slice(),
        ),
        (
            "octal after escape",
            format!("echo $'{prefix}\\040tail'").into_bytes(),
            5,
            b"tail'".as_slice(),
        ),
    ];
    let modes = [
        (
            "complete",
            CompletionType::Complete,
            b"\tX\r".as_slice(),
            false,
        ),
        (
            "menu-complete",
            CompletionType::MenuComplete,
            b"\x0fX\r".as_slice(),
            true,
        ),
    ];

    for mark in ["on", "off"] {
        for skip in ["on", "off"] {
            for (mode, completion_type, completion_keys, menu_complete) in modes {
                for (case, input, left_count, suffix) in &cases {
                    let mut events = vec![TerminalEvent::Bytes(input.to_vec())];
                    for _ in 0..*left_count {
                        events.push(TerminalEvent::Bytes(b"\x1b[D".to_vec()));
                    }
                    events.push(TerminalEvent::Bytes(completion_keys.to_vec()));
                    let terminal = MemoryTerminal::with_events(events);
                    let mut line = Editor::new(Config::default(), terminal, History::new());
                    if menu_complete {
                        line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
                    }
                    line.variables_mut()
                        .insert("mark-directories".to_string(), mark.to_string());
                    line.variables_mut()
                        .insert("skip-completed-text".to_string(), skip.to_string());
                    let mut hooks = RadixDirectoryHook {
                        input: input.to_vec(),
                        point: input.len() - *left_count,
                        completion_type,
                        candidate: candidate.clone(),
                        called: false,
                    };
                    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
                    let mut expected = b"echo $'".to_vec();
                    expected.extend_from_slice(&candidate);
                    expected.push(b'\'');
                    if mark == "on" {
                        expected.push(b'/');
                    }
                    expected.push(b'X');
                    expected.extend_from_slice(suffix);
                    assert_eq!(
                        result,
                        ReadlineResult::Line(expected),
                        "mode={mode} mark={mark} skip={skip} case={case}"
                    );
                    assert!(hooks.called);
                    assert_eq!(
                        line.terminal()
                            .out
                            .bytes()
                            .filter(|byte| *byte == b'\x07')
                            .count(),
                        0,
                        "mode={mode} mark={mark} skip={skip} case={case}"
                    );
                }
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn fullquote_ansi_c_symlink_directory_avoids_duplicate_typed_slash_at_radix_splits() {
    use std::os::unix::fs::symlink;

    struct SymlinkDirectoryHook {
        input: Vec<u8>,
        point: usize,
        completion_type: CompletionType,
        candidate: Vec<u8>,
        called: bool,
    }
    impl Hooks for SymlinkDirectoryHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.input);
            assert_eq!(request.context.point, self.point);
            assert_eq!(request.context.completion_type, self.completion_type);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(self.candidate.clone())],
                options: CompletionOptions {
                    filenames: true,
                    fullquote: true,
                    noquote: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("target-dir")).unwrap();
    let directory = root.path().join("safe space-tail");
    symlink(root.path().join("target-dir"), &directory).unwrap();
    let candidate = directory.to_string_lossy().into_owned().into_bytes();
    let cases = [
        (
            "hex after escape",
            b"echo $'safe\\x20tail/'".to_vec(),
            6,
            b"tail/'".as_slice(),
        ),
        (
            "hex before slash",
            b"echo $'safe\\x20tail/'".to_vec(),
            2,
            b"/'".as_slice(),
        ),
        (
            "octal after escape",
            b"echo $'safe\\040tail/'".to_vec(),
            6,
            b"tail/'".as_slice(),
        ),
        (
            "octal before slash",
            b"echo $'safe\\040tail/'".to_vec(),
            2,
            b"/'".as_slice(),
        ),
    ];
    let modes = [
        (
            "complete",
            CompletionType::Complete,
            b"\tX\r".as_slice(),
            false,
        ),
        (
            "menu-complete",
            CompletionType::MenuComplete,
            b"\x0fX\r".as_slice(),
            true,
        ),
    ];

    for mark in ["on", "off"] {
        for symlinked in ["on", "off"] {
            for skip in ["on", "off"] {
                for (mode, completion_type, completion_keys, menu_complete) in modes {
                    for (case, input, left_count, suffix) in &cases {
                        let mut events = vec![TerminalEvent::Bytes(input.to_vec())];
                        for _ in 0..*left_count {
                            events.push(TerminalEvent::Bytes(b"\x1b[D".to_vec()));
                        }
                        events.push(TerminalEvent::Bytes(completion_keys.to_vec()));
                        let terminal = MemoryTerminal::with_events(events);
                        let mut line = Editor::new(Config::default(), terminal, History::new());
                        if menu_complete {
                            line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
                        }
                        line.variables_mut()
                            .insert("mark-directories".to_string(), mark.to_string());
                        line.variables_mut().insert(
                            "mark-symlinked-directories".to_string(),
                            symlinked.to_string(),
                        );
                        line.variables_mut()
                            .insert("skip-completed-text".to_string(), skip.to_string());
                        let mut hooks = SymlinkDirectoryHook {
                            input: input.to_vec(),
                            point: input.len() - *left_count,
                            completion_type,
                            candidate: candidate.clone(),
                            called: false,
                        };
                        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
                        let mut expected = b"echo $'".to_vec();
                        expected.extend_from_slice(&candidate);
                        expected.push(b'\'');
                        if mark == "on" && symlinked == "on" && suffix.first() != Some(&b'/') {
                            expected.push(b'/');
                        }
                        expected.push(b'X');
                        expected.extend_from_slice(suffix);
                        assert_eq!(
                            result,
                            ReadlineResult::Line(expected),
                            "mode={mode} mark={mark} symlinked={symlinked} skip={skip} case={case}"
                        );
                        assert!(hooks.called);
                        assert_eq!(
                            line.terminal()
                                .out
                                .bytes()
                                .filter(|byte| *byte == b'\x07')
                                .count(),
                            0,
                            "mode={mode} mark={mark} symlinked={symlinked} skip={skip} case={case}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn fullquote_ansi_c_directory_marking_preserves_incomplete_radix_suffixes() {
    struct RadixDirectoryHook {
        input: Vec<u8>,
        point: usize,
        completion_type: CompletionType,
        candidate: Vec<u8>,
        called: bool,
    }
    impl Hooks for RadixDirectoryHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.input);
            assert_eq!(request.context.point, self.point);
            assert_eq!(request.context.completion_type, self.completion_type);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(self.candidate.clone())],
                options: CompletionOptions {
                    filenames: true,
                    fullquote: true,
                    noquote: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("safe space-tail");
    std::fs::create_dir(&directory).unwrap();
    let candidate = directory.to_string_lossy().into_owned().into_bytes();
    let cases = [
        (
            "hex after x",
            b"echo $'safe\\x20tail/'".as_slice(),
            8,
            b"20tail/'".as_slice(),
        ),
        (
            "hex after first digit",
            b"echo $'safe\\x20tail/'".as_slice(),
            7,
            b"0tail/'".as_slice(),
        ),
        (
            "octal after zero",
            b"echo $'safe\\040tail/'".as_slice(),
            8,
            b"40tail/'".as_slice(),
        ),
        (
            "octal after second digit",
            b"echo $'safe\\040tail/'".as_slice(),
            7,
            b"0tail/'".as_slice(),
        ),
    ];
    let modes = [
        (
            "complete",
            CompletionType::Complete,
            b"\tX\r".as_slice(),
            false,
        ),
        (
            "menu-complete",
            CompletionType::MenuComplete,
            b"\x0fX\r".as_slice(),
            true,
        ),
    ];

    for mark in ["on", "off"] {
        for skip in ["on", "off"] {
            for (mode, completion_type, completion_keys, menu_complete) in modes {
                for (case, input, left_count, suffix) in &cases {
                    let mut events = vec![TerminalEvent::Bytes(input.to_vec())];
                    for _ in 0..*left_count {
                        events.push(TerminalEvent::Bytes(b"\x1b[D".to_vec()));
                    }
                    events.push(TerminalEvent::Bytes(completion_keys.to_vec()));
                    let terminal = MemoryTerminal::with_events(events);
                    let mut line = Editor::new(Config::default(), terminal, History::new());
                    if menu_complete {
                        line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
                    }
                    line.variables_mut()
                        .insert("mark-directories".to_string(), mark.to_string());
                    line.variables_mut()
                        .insert("skip-completed-text".to_string(), skip.to_string());
                    let mut hooks = RadixDirectoryHook {
                        input: input.to_vec(),
                        point: input.len() - *left_count,
                        completion_type,
                        candidate: candidate.clone(),
                        called: false,
                    };
                    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
                    let mut expected = b"echo $'".to_vec();
                    expected.extend_from_slice(&candidate);
                    expected.push(b'\'');
                    if mark == "on" {
                        expected.push(b'/');
                    }
                    expected.push(b'X');
                    expected.extend_from_slice(suffix);
                    assert_eq!(
                        result,
                        ReadlineResult::Line(expected),
                        "mode={mode} mark={mark} skip={skip} case={case}"
                    );
                    assert!(hooks.called);
                    assert_eq!(
                        line.terminal()
                            .out
                            .bytes()
                            .filter(|byte| *byte == b'\x07')
                            .count(),
                        0,
                        "mode={mode} mark={mark} skip={skip} case={case}"
                    );
                }
            }
        }
    }
}

#[test]
fn fullquote_ansi_c_menu_completion_replaces_radix_prefix_boundaries() {
    struct RadixMenuHook {
        input: Vec<u8>,
        called: bool,
    }
    impl Hooks for RadixMenuHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.input);
            assert_eq!(request.context.point, self.input.len());
            assert_eq!(
                request.context.completion_type,
                CompletionType::MenuComplete
            );
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"safe space-tail".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    fullquote: true,
                    noquote: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    let cases = [
        b"echo $'safe\\x".as_slice(),
        b"echo $'safe\\x2".as_slice(),
        b"echo $'safe\\0".as_slice(),
        b"echo $'safe\\04".as_slice(),
        b"echo $'safe\\x20tail".as_slice(),
        b"echo $'safe\\040tail".as_slice(),
    ];
    for skip in ["on", "off"] {
        for input in cases {
            let terminal = MemoryTerminal::with_events(vec![
                TerminalEvent::Bytes(input.to_vec()),
                TerminalEvent::Bytes(b"\x0fX\r".to_vec()),
            ]);
            let mut line = Editor::new(Config::default(), terminal, History::new());
            line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
            line.variables_mut()
                .insert("skip-completed-text".to_string(), skip.to_string());
            let mut hooks = RadixMenuHook {
                input: input.to_vec(),
                called: false,
            };
            let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
            assert_eq!(
                result,
                ReadlineResult::Line(b"echo $'safe space-tail'X".to_vec()),
                "skip={skip} input={input:?}"
            );
            assert!(hooks.called);
            assert_eq!(
                line.terminal()
                    .out
                    .bytes()
                    .filter(|byte| *byte == b'\x07')
                    .count(),
                0,
                "skip={skip} input={input:?}"
            );
        }
    }
}

#[test]
fn nospace_ansi_c_completion_respects_skip_completed_text_suffix() {
    struct SkipHook {
        noquote: bool,
        nospace: bool,
        line: Vec<u8>,
        called: bool,
    }
    impl Hooks for SkipHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.line);
            assert_eq!(request.context.point, self.line.len() - 5);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"saf file".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    noquote: self.noquote,
                    nospace: self.nospace,
                    ..Default::default()
                },
            })
        }
    }

    let input = b"echo $'saf file'".to_vec();
    for nospace in [false, true] {
        for (skip, noquote, expected) in [
            ("on", true, b"echo $'saf fileX'".as_slice()),
            ("off", true, b"echo $'saf fileXfile'".as_slice()),
            ("on", false, b"echo $'saf file'X".as_slice()),
            ("off", false, b"echo $'saf file'Xfile'".as_slice()),
        ] {
            let mut events = vec![TerminalEvent::Bytes(input.clone())];
            for _ in 0..5 {
                events.push(TerminalEvent::Bytes(b"\x1b[D".to_vec()));
            }
            events.push(TerminalEvent::Bytes(b"\tX\r".to_vec()));
            let terminal = MemoryTerminal::with_events(events);
            let mut line = Editor::new(Config::default(), terminal, History::new());
            line.variables_mut()
                .insert("skip-completed-text".to_string(), skip.to_string());
            let mut hooks = SkipHook {
                noquote,
                nospace,
                line: input.clone(),
                called: false,
            };
            let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
            let expected = if !nospace && skip == "on" && !noquote {
                b"echo $'saf file' X".as_slice()
            } else {
                expected
            };
            assert_eq!(
                result,
                ReadlineResult::Line(expected.to_vec()),
                "skip={skip} noquote={noquote} nospace={nospace}"
            );
            assert!(hooks.called);
            assert_eq!(
                line.terminal()
                    .out
                    .bytes()
                    .filter(|byte| *byte == b'\x07')
                    .count(),
                0
            );
        }
    }
}

#[test]
fn nospace_ansi_c_filename_completion_suppresses_trailing_space() {
    struct FilenameHook {
        candidate: Vec<u8>,
        line: Vec<u8>,
        called: bool,
    }
    impl Hooks for FilenameHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.line);
            assert_eq!(request.context.point, self.line.len());
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(self.candidate.clone())],
                options: CompletionOptions {
                    filenames: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    let root = tempfile::tempdir().unwrap();
    let file_path = root.path().join("saf file");
    std::fs::write(&file_path, b"").unwrap();
    let directory_path = root.path().join("saf dir");
    std::fs::create_dir(&directory_path).unwrap();
    let prefix = root.path().join("saf");
    let input = format!("echo $'{}", prefix.display()).into_bytes();

    for (candidate_path, mark_directories, suffix) in [
        (&file_path, "on", ""),
        (&directory_path, "on", "/"),
        (&directory_path, "off", ""),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(input.clone()),
            TerminalEvent::Bytes(b"\tX\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.variables_mut()
            .insert("mark-directories".to_string(), mark_directories.to_string());
        let mut hooks = FilenameHook {
            candidate: candidate_path.to_string_lossy().into_owned().into_bytes(),
            line: input.clone(),
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        let expected = format!("echo $'{}'{suffix}X", candidate_path.display());
        assert_eq!(result, ReadlineResult::Line(expected.into_bytes()));
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0
        );
    }
}

#[test]
fn nospace_ansi_c_filename_completion_preserves_existing_closer() {
    struct FilenameHook {
        candidate: Vec<u8>,
        line: Vec<u8>,
        called: bool,
    }
    impl Hooks for FilenameHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.line);
            assert_eq!(request.context.point, self.line.len() - 1);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(self.candidate.clone())],
                options: CompletionOptions {
                    filenames: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    let root = tempfile::tempdir().unwrap();
    let file_path = root.path().join("saf file");
    std::fs::write(&file_path, b"").unwrap();
    let directory_path = root.path().join("saf dir");
    std::fs::create_dir(&directory_path).unwrap();
    let prefix = root.path().join("saf");
    let input = format!("echo $'{}'", prefix.display()).into_bytes();

    for (candidate_path, mark_directories, suffix) in [
        (&file_path, "on", ""),
        (&directory_path, "on", "/"),
        (&directory_path, "off", ""),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(input.clone()),
            TerminalEvent::Bytes(b"\x1b[D\tX\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.variables_mut()
            .insert("mark-directories".to_string(), mark_directories.to_string());
        let mut hooks = FilenameHook {
            candidate: candidate_path.to_string_lossy().into_owned().into_bytes(),
            line: input.clone(),
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        let expected = format!("echo $'{}'{suffix}X", candidate_path.display());
        assert_eq!(result, ReadlineResult::Line(expected.into_bytes()));
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0
        );
    }
}

#[test]
fn noquote_nospace_ansi_c_directory_completion_preserves_closer() {
    struct DirectoryHook {
        candidate: Vec<u8>,
        line: Vec<u8>,
        called: bool,
    }
    impl Hooks for DirectoryHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.line);
            assert_eq!(request.context.point, self.line.len() - 1);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(self.candidate.clone())],
                options: CompletionOptions {
                    filenames: true,
                    noquote: true,
                    nospace: true,
                    ..Default::default()
                },
            })
        }
    }

    let root = tempfile::tempdir().unwrap();
    let directory_path = root.path().join("saf dir");
    std::fs::create_dir(&directory_path).unwrap();
    let prefix = root.path().join("saf");
    let input = format!("echo $'{}'", prefix.display()).into_bytes();
    let candidate = directory_path.to_string_lossy().into_owned().into_bytes();

    for (mark_directories, suffix) in [("on", "/"), ("off", "")] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(input.clone()),
            TerminalEvent::Bytes(b"\x1b[D\tX\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.variables_mut()
            .insert("mark-directories".to_string(), mark_directories.to_string());
        let mut hooks = DirectoryHook {
            candidate: candidate.clone(),
            line: input.clone(),
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        let expected = format!("echo $'{}{suffix}X'", directory_path.display());
        assert_eq!(result, ReadlineResult::Line(expected.into_bytes()));
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0
        );
    }
}

#[test]
fn noquote_ansi_c_directory_completion_stays_open() {
    struct DirectoryHook {
        candidate: Vec<u8>,
        line: Vec<u8>,
        called: bool,
    }
    impl Hooks for DirectoryHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.line);
            assert_eq!(request.context.point, self.line.len());
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(self.candidate.clone())],
                options: CompletionOptions {
                    filenames: true,
                    noquote: true,
                    ..Default::default()
                },
            })
        }
    }

    let root = tempfile::tempdir().unwrap();
    let candidate_path = root.path().join("saf dir");
    std::fs::create_dir(&candidate_path).unwrap();
    let prefix = root.path().join("saf");
    let input = format!("echo $'{}", prefix.display()).into_bytes();
    let candidate = candidate_path.to_string_lossy().into_owned().into_bytes();

    for mark_directories in ["on", "off"] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(input.clone()),
            TerminalEvent::Bytes(b"\tX\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.variables_mut()
            .insert("mark-directories".to_string(), mark_directories.to_string());
        let mut hooks = DirectoryHook {
            candidate: candidate.clone(),
            line: input.clone(),
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        let slash = if mark_directories == "on" { "/" } else { "" };
        let expected = format!("echo $'{}{slash}X", candidate_path.display());
        assert_eq!(result, ReadlineResult::Line(expected.into_bytes()));
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0
        );
    }
}

#[test]
fn unquoted_completion_preserves_existing_ansi_c_closer() {
    struct ContextHook {
        options: CompletionOptions,
        called: bool,
    }
    impl Hooks for ContextHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, b"echo $'saf'");
            assert_eq!(request.context.point, request.context.line.len() - 1);
            assert_eq!(request.context.word, b"saf");
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"saf file".to_vec())],
                options: self.options.clone(),
            })
        }
    }

    for options in [
        CompletionOptions::default(),
        CompletionOptions {
            filenames: true,
            noquote: true,
            ..Default::default()
        },
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
            b"echo $'saf'\x1b[D\tX\r".to_vec(),
        )]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        let mut hooks = ContextHook {
            options,
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(result, ReadlineResult::Line(b"echo $'saf fileX'".to_vec()));
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0
        );
    }
}

#[test]
fn noquote_ansi_c_completion_preserves_existing_closer_and_suffix() {
    struct NoquoteCloserHook {
        completion_type: CompletionType,
        called: bool,
    }
    impl Hooks for NoquoteCloserHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, b"echo $'saf' X");
            assert_eq!(request.context.point, request.context.line.len() - 3);
            assert_eq!(request.context.word, b"saf");
            assert_eq!(request.context.completion_type, self.completion_type);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"saf file".to_vec())],
                options: CompletionOptions {
                    filenames: true,
                    noquote: true,
                    ..Default::default()
                },
            })
        }
    }

    let input = b"echo $'saf' X";
    for skip in ["on", "off"] {
        for (mode, completion_type, completion_keys, menu_complete) in [
            (
                "complete",
                CompletionType::Complete,
                b"\t\r".as_slice(),
                false,
            ),
            (
                "menu-complete",
                CompletionType::MenuComplete,
                b"\x0f\r".as_slice(),
                true,
            ),
        ] {
            let mut events = vec![TerminalEvent::Bytes(input.to_vec())];
            for _ in 0..3 {
                events.push(TerminalEvent::Bytes(b"\x1b[D".to_vec()));
            }
            events.push(TerminalEvent::Bytes(completion_keys.to_vec()));
            let terminal = MemoryTerminal::with_events(events);
            let mut line = Editor::new(Config::default(), terminal, History::new());
            if menu_complete {
                line.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
            }
            line.variables_mut()
                .insert("skip-completed-text".to_string(), skip.to_string());
            let mut hooks = NoquoteCloserHook {
                completion_type,
                called: false,
            };
            let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();

            assert_eq!(
                result,
                ReadlineResult::Line(b"echo $'saf file' X".to_vec()),
                "mode={mode} skip={skip}"
            );
            assert!(hooks.called, "mode={mode} skip={skip}");
            assert_eq!(
                line.terminal()
                    .out
                    .bytes()
                    .filter(|byte| *byte == b'\x07')
                    .count(),
                0,
                "mode={mode} skip={skip}"
            );
        }
    }
}

#[test]
fn plain_application_completion_preserves_ansi_c_quote_context() {
    struct PlainHook {
        called: bool,
    }
    impl Hooks for PlainHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, b"echo $'saf");
            assert_eq!(request.context.point, request.context.line.len());
            assert_eq!(request.context.word, b"saf");
            assert_eq!(request.context.completion_type, CompletionType::Complete);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"saf file".to_vec())],
                options: CompletionOptions::default(),
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"echo $'saf".to_vec()),
        TerminalEvent::Bytes(b"\tX\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = PlainHook { called: false };
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"echo $'saf file' X".to_vec()));
    assert!(hooks.called);
    assert_eq!(
        line.terminal()
            .out
            .bytes()
            .filter(|byte| *byte == b'\x07')
            .count(),
        0
    );
}

#[test]
fn noquote_filename_completion_preserves_ansi_c_quote_context() {
    struct NoquoteHook {
        candidate: Vec<u8>,
        called: bool,
    }
    impl Hooks for NoquoteHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, b"echo $'saf");
            assert_eq!(request.context.point, request.context.line.len());
            assert_eq!(request.context.word, b"saf");
            assert_eq!(request.context.completion_type, CompletionType::Complete);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(self.candidate.clone())],
                options: CompletionOptions {
                    filenames: true,
                    noquote: true,
                    ..Default::default()
                },
            })
        }
    }

    for (candidate, expected) in [
        (b"saf file".as_slice(), b"echo $'saf file' X".as_slice()),
        (b"saf'file".as_slice(), b"echo $'saf'file' X".as_slice()),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"echo $'saf".to_vec()),
            TerminalEvent::Bytes(b"\tX\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        let mut hooks = NoquoteHook {
            candidate: candidate.to_vec(),
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()));
        assert!(hooks.called);
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0
        );
    }
}

#[test]
fn reopened_plusdirs_supplements_nonempty_full_word_candidates() {
    let root = tempfile::tempdir().unwrap();
    let segment_dir = root.path().join("segment");
    std::fs::create_dir(&segment_dir).unwrap();
    std::fs::create_dir(segment_dir.join("eagle-dir-one")).unwrap();
    std::fs::create_dir(segment_dir.join("eagle-dir-two")).unwrap();
    let segment = format!("{}/e", segment_dir.display());
    let input = format!("echo 'sa'f'{segment}").into_bytes();
    let word = format!("saf{segment}").into_bytes();
    let application_candidate = format!("saf{}/eagle-app", segment_dir.display()).into_bytes();

    struct MixedPlusdirsHook {
        line: Vec<u8>,
        word: Vec<u8>,
        candidate: Vec<u8>,
        completion_type: CompletionType,
        called: bool,
    }

    impl Hooks for MixedPlusdirsHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.line);
            assert_eq!(request.context.point, self.line.len());
            assert_eq!(request.context.word_start, 5);
            assert_eq!(request.context.word_end, self.line.len());
            assert_eq!(request.context.word, self.word);
            assert_eq!(request.context.completion_type, self.completion_type);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(self.candidate.clone())],
                options: CompletionOptions {
                    plusdirs: true,
                    ..Default::default()
                },
            })
        }
    }

    for (completion_type, keys, expected_line, expected_bells) in [
        (
            CompletionType::Complete,
            b"\tX\r".as_slice(),
            [input.as_slice(), b"X"].concat(),
            1,
        ),
        (
            CompletionType::PossibleCompletions,
            b"\x0f\r".as_slice(),
            input.clone(),
            0,
        ),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(input.clone()),
            TerminalEvent::Bytes(keys.to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        if completion_type == CompletionType::PossibleCompletions {
            line.load_inputrc_str("\"\\C-o\": possible-completions")
                .unwrap();
        }
        let mut hooks = MixedPlusdirsHook {
            line: input.clone(),
            word: word.clone(),
            candidate: application_candidate.clone(),
            completion_type,
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected_line),
            "{completion_type:?}"
        );
        assert!(hooks.called, "{completion_type:?}");
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            expected_bells,
            "{completion_type:?}"
        );
        if completion_type == CompletionType::PossibleCompletions {
            let output = &line.terminal().out;
            for candidate in ["eagle-app", "eagle-dir-one/", "eagle-dir-two/"] {
                assert!(
                    output.contains(candidate),
                    "missing {candidate:?} in {output:?}"
                );
            }
        }
    }
}

#[test]
fn reopened_segment_scopes_builtin_directory_fallbacks() {
    let root = tempfile::tempdir().unwrap();
    let cases: [(&str, CompletionOptions, &[&str], &str); 3] = [
        (
            "dirnames",
            CompletionOptions {
                dirnames: true,
                ..Default::default()
            },
            &["safe-one", "safe-two", "eagle-dir-one", "eagle-dir-two"],
            "agle-dir-X",
        ),
        (
            "plusdirs",
            CompletionOptions {
                plusdirs: true,
                ..Default::default()
            },
            &["eagle-dir-one", "eagle-dir-two", "safe-dir-one"],
            "agle-dir-X",
        ),
        (
            "default-plusdirs",
            CompletionOptions {
                default: true,
                plusdirs: true,
                ..Default::default()
            },
            &["safe-one", "safe-two", "eagle-one", "eagle-two", "safe-dir"],
            "agle-X",
        ),
    ];

    struct EmptyApplicationHook {
        options: CompletionOptions,
        line: Vec<u8>,
        word: Vec<u8>,
        called: bool,
    }

    impl Hooks for EmptyApplicationHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.line);
            assert_eq!(request.context.point, self.line.len());
            assert_eq!(request.context.word_start, 5);
            assert_eq!(request.context.word_end, self.line.len());
            assert_eq!(request.context.word, self.word);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: Vec::new(),
                options: self.options.clone(),
            })
        }
    }

    for (kind, options, names, expected_suffix) in cases {
        let cwd = root.path().join(kind);
        std::fs::create_dir(&cwd).unwrap();
        for name in names {
            let path = cwd.join(name);
            if name.contains("-dir-") || name.ends_with("-dir") {
                std::fs::create_dir(path).unwrap();
            } else {
                std::fs::write(path, b"").unwrap();
            }
        }

        let segment = format!("{}/e", cwd.display());
        let input = format!("echo 'sa'f'{segment}").into_bytes();
        let expected = format!("echo 'sa'f'{segment}{expected_suffix}");
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(input.clone()),
            TerminalEvent::Bytes(b"\tX\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        let mut hooks = EmptyApplicationHook {
            options,
            line: input.clone(),
            word: format!("saf{segment}").into_bytes(),
            called: false,
        };
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.into_bytes()),
            "{kind}"
        );
        assert_eq!(
            line.terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            1,
            "{kind} should report ambiguous built-in fallback"
        );
        assert!(hooks.called, "{kind}");
    }
}

#[test]
fn fullquote_only_changes_quoted_match_listing_for_ordinary_quotes() {
    struct QuotedMatchHook {
        fullquote: bool,
        expected_line: Vec<u8>,
        called: bool,
    }

    impl Hooks for QuotedMatchHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.line, self.expected_line);
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![
                    CompletionCandidate::plain(b"ab".to_vec()),
                    CompletionCandidate::plain(b"ac".to_vec()),
                ],
                options: CompletionOptions {
                    preserve_duplicates: false,
                    fullquote: self.fullquote,
                    ..CompletionOptions::default()
                },
            })
        }
    }

    let fixtures: &[(&[u8], bool, &[u8], bool)] = &[
        (b"echo 'a'", false, b"echo 'a'", false),
        (b"echo 'a'", true, b"echo a", true),
        (b"echo $'\\x61'", false, b"echo $'\\x61'", false),
        (b"echo $'\\x61'", true, b"echo $'\\x61'", false),
    ];
    for (input, fullquote, expected_line, displays_matches) in fixtures {
        let mut events = input.to_vec();
        events.extend_from_slice(b"\t\r");
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(events)]);
        let mut editor = Editor::new(Config::default(), terminal, History::new());
        editor
            .load_inputrc_str(
                "set show-all-if-unmodified on\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off",
            )
            .unwrap();
        let mut hooks = QuotedMatchHook {
            fullquote: *fullquote,
            expected_line: input.to_vec(),
            called: false,
        };
        let result = editor.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected_line.to_vec()),
            "fullquote={fullquote}, input={:?}",
            String::from_utf8_lossy(input)
        );
        assert!(hooks.called);
        for candidate in ["ab", "ac"] {
            assert_eq!(
                editor.terminal().out.contains(candidate),
                *displays_matches,
                "display for fullquote={fullquote}, input={:?}, candidate={candidate}",
                String::from_utf8_lossy(input)
            );
        }
        assert_eq!(
            editor
                .terminal()
                .out
                .bytes()
                .filter(|byte| *byte == b'\x07')
                .count(),
            0,
            "fullquote={fullquote}, input={:?}",
            String::from_utf8_lossy(input)
        );
    }
}

#[test]
fn show_all_if_unmodified_lists_candidates_without_common_prefix() {
    struct NoCommonPrefixHook {
        called: bool,
    }

    impl Hooks for NoCommonPrefixHook {
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            assert_eq!(request.context.word, b"");
            self.called = true;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![
                    CompletionCandidate::plain(b"ab".to_vec()),
                    CompletionCandidate::plain(b"cd".to_vec()),
                ],
                ..CompletionResponse::default()
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"echo \t\r".to_vec())]);
    let mut editor = Editor::new(Config::default(), terminal, History::new());
    editor
        .load_inputrc_str(
            "set show-all-if-unmodified on\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off",
        )
        .unwrap();
    let mut hooks = NoCommonPrefixHook { called: false };

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"echo ".to_vec())
    );
    assert!(hooks.called);
    assert!(editor.terminal().out.contains("ab"));
    assert!(editor.terminal().out.contains("cd"));
    assert_eq!(
        editor
            .terminal()
            .out
            .bytes()
            .filter(|byte| *byte == b'\x07')
            .count(),
        0
    );
}

#[test]
fn hook_invoked_named_command_runs_in_order_with_count() {
    struct InvokeBackward;

    impl Hooks for InvokeBackward {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "outer");
            assert!(editor.invoke_named_command("backward-char", 2));
            editor.insert_text(b"X");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"abc\x0f\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "outer")
        .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut InvokeBackward)
            .unwrap(),
        ReadlineResult::Line(b"aXbc".to_vec())
    );
}

#[test]
fn startup_hook_invoked_named_command_runs_in_order_with_count() {
    struct InvokeBackward;

    impl Hooks for InvokeBackward {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.insert_text(b"abc");
            assert!(editor.invoke_named_command("backward-char", 2));
            assert!(!editor.invoke_named_command("no-such-command", 1));
            editor.insert_text(b"X");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut InvokeBackward)
            .unwrap(),
        ReadlineResult::Line(b"aXbc".to_vec())
    );
}

#[test]
fn unknown_named_command_queues_nothing() {
    struct InvokeUnknown;

    impl Hooks for InvokeUnknown {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "outer");
            assert!(!editor.invoke_named_command("no-such-command", 2));
            assert!(!editor.invoke_named_command("", 1));
            editor.insert_text(b"X");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"abc\x0f\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "outer")
        .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut InvokeUnknown)
            .unwrap(),
        ReadlineResult::Line(b"abcX".to_vec())
    );
}

#[test]
fn hook_invoked_named_command_counts_as_explicit_edit() {
    struct CancelWithInvoke;

    impl Hooks for CancelWithInvoke {
        fn editing_word_breaks(&mut self, editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            assert!(editor.invoke_named_command("forward-char", 1));
            None
        }
    }

    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"ab cd\x01\x1bfX\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut CancelWithInvoke)
            .unwrap(),
        ReadlineResult::Line(b"aXb cd".to_vec())
    );
}

#[test]
fn hook_invoked_named_command_count_semantics() {
    struct InvokeCounts;

    impl Hooks for InvokeCounts {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "outer");
            // A zero count resolves but moves nothing, like a typed M-0 prefix.
            assert!(editor.invoke_named_command("backward-char", 0));
            editor.apply_edit(Edit {
                line: None,
                point: Some(1),
                mark: None,
            });
            // A negative count reverses the motion, like a typed M-- prefix.
            assert!(editor.invoke_named_command("backward-char", -1));
            editor.insert_text(b"X");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"abcd\x0f\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "outer")
        .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut InvokeCounts)
            .unwrap(),
        ReadlineResult::Line(b"abXcd".to_vec())
    );
}

#[test]
fn hook_invoked_yank_pop_uses_the_yank_it_just_made() {
    struct YankThenPop {
        armed: bool,
    }

    impl Hooks for YankThenPop {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            if self.armed {
                assert!(editor.invoke_named_command("yank", 1));
                assert!(editor.invoke_named_command("yank-pop", 1));
            }
        }
    }

    // Two reads kill "first" then "second", leaving a two-entry kill ring
    // whose newest entry is "second". Keyed Ctrl-Y then M-y yanks "second"
    // and pops it to "first"; the queued invocations must do the same.
    let keyed_terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"first\x15\r".to_vec()),
        TerminalEvent::Bytes(b"second\x15\r".to_vec()),
        TerminalEvent::Bytes(b"\x19\x1by\r".to_vec()),
    ]);
    let mut keyed = Editor::new(Config::default(), keyed_terminal, History::new());
    keyed.read_line(Prompt::new("> "), &mut ()).unwrap();
    keyed.read_line(Prompt::new("> "), &mut ()).unwrap();
    let keyed_result = keyed.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(keyed_result, ReadlineResult::Line(b"first".to_vec()));

    let hooked_terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"first\x15\r".to_vec()),
        TerminalEvent::Bytes(b"second\x15\r".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooked = Editor::new(Config::default(), hooked_terminal, History::new());
    let mut hooks = YankThenPop { armed: false };
    hooked.read_line(Prompt::new("> "), &mut hooks).unwrap();
    hooked.read_line(Prompt::new("> "), &mut hooks).unwrap();
    hooks.armed = true;
    assert_eq!(
        hooked.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        keyed_result
    );
}

#[test]
fn pre_input_can_set_exact_char_count_before_input() {
    struct ExactCutoff;

    impl Hooks for ExactCutoff {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.set_exact_char_count_limit(std::num::NonZeroUsize::new(2).unwrap());
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"abcd".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line_with_char_count(
                Prompt::new("> "),
                std::num::NonZeroUsize::new(4).unwrap(),
                &mut ExactCutoff,
            )
            .unwrap(),
        ReadlineResult::Line(b"ab".to_vec())
    );
}

#[test]
fn pre_input_char_cutoff_accepts_prefilled_line_before_reading_input() {
    struct PrefilledCutoff;

    impl Hooks for PrefilledCutoff {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some("あいう".as_bytes().to_vec()),
                point: Some(9),
                mark: None,
            });
            editor.set_exact_char_count_limit(std::num::NonZeroUsize::new(2).unwrap());
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"x".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut PrefilledCutoff)
            .unwrap(),
        ReadlineResult::Line("あいう".as_bytes().to_vec())
    );
}

#[test]
fn pre_input_insert_text_returns_queued_byte_count() {
    struct InsertProbe {
        nonempty: Option<usize>,
        empty: Option<usize>,
    }

    impl Hooks for InsertProbe {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            self.nonempty = Some(editor.insert_text(b"XYZ"));
            self.empty = Some(editor.insert_text(b""));
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let config = Config {
        inputrc_path: readline::InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let mut hooks = InsertProbe {
        nonempty: None,
        empty: None,
    };

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"XYZ".to_vec())
    );
    assert_eq!(hooks.nonempty, Some(3));
    assert_eq!(hooks.empty, Some(0));
}

/// One helper written against the shared hook capability shape.
///
/// Every hook moment below calls this same generic function unchanged. It
/// exercises the coincident operations with their staged semantics: a
/// synchronous variable change, a queued undo, a synchronous
/// application-name change, and a queued insert. Callers first queue an
/// explicit seed edit so the accepted line proves the undo ran (removing only
/// the seed) and the insert applied after it.
fn shared_shape_edits<'a, E: HookAccess<'a>>(editor: &mut E, tag: &[u8]) {
    editor
        .variables_mut()
        .insert("bell-style".to_owned(), "none".to_owned());
    editor.undo();
    editor.set_application_name("shared-shape");
    editor.insert_text(tag);
}

fn seeded_shared_shape<'a, E: HookAccess<'a>>(editor: &mut E, tag: &[u8]) {
    editor.apply_edit(Edit {
        line: Some(b"seed".to_vec()),
        point: Some(4),
        mark: None,
    });
    shared_shape_edits(editor, tag);
}

fn assert_shared_shape_outcome(line: &Editor<MemoryTerminal>) {
    assert_eq!(
        line.variables().get("bell-style").map(String::as_str),
        Some("none")
    );
}

#[test]
fn shared_shape_helper_runs_unchanged_in_startup_hooks() {
    struct SharedStartup;
    impl Hooks for SharedStartup {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            seeded_shared_shape(editor, b"PRE");
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            assert_eq!(editor.application_name(), "shared-shape");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = SharedStartup;
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"PRE".to_vec())
    );
    assert_shared_shape_outcome(&line);
}

#[test]
fn shared_shape_helper_runs_unchanged_in_pre_input() {
    struct SharedPreInput;
    impl Hooks for SharedPreInput {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            seeded_shared_shape(editor, b"IN");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = SharedPreInput;
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"IN".to_vec())
    );
    assert_shared_shape_outcome(&line);
}

#[test]
fn shared_shape_helper_runs_unchanged_in_event_hook() {
    use std::task::Poll;
    use std::time::Duration;

    struct SharedIdle {
        fired: bool,
    }
    impl Hooks for SharedIdle {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            if !self.fired {
                self.fired = true;
                seeded_shared_shape(editor, b"IDLE");
                editor.accept_line();
            }
        }
    }

    let mut terminal = MemoryTerminal::with_events(Vec::new());
    terminal.reject_reads = true;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = SharedIdle { fired: false };
    let mut read = line.start_read_line(Prompt::new("> "), &mut hooks).unwrap();
    let mut result = Poll::Pending;
    for _ in 0..100 {
        if let Some(timeout) = read.next_timeout() {
            std::thread::sleep(timeout);
        }
        result = read.poll(&mut hooks).unwrap();
        if result.is_ready() {
            break;
        }
    }
    assert_eq!(result, Poll::Ready(ReadlineResult::Line(b"IDLE".to_vec())));
    assert!(hooks.fired);
    drop(read);
    assert_shared_shape_outcome(&line);
}

#[test]
fn shared_shape_helper_runs_unchanged_in_completion_hook() {
    struct SharedRewrite {
        ran: bool,
    }
    impl Hooks for SharedRewrite {
        fn rewrite_completion_word(
            &mut self,
            context: &CompletionContext,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(context.word, b"x");
            seeded_shared_shape(editor, b"C");
            self.ran = true;
            None
        }
    }

    // The entry line already holds the typed `x`, so the seeded edit applies
    // on top of it and the helper's undo restores `x` before inserting `C`.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"x\t\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = SharedRewrite { ran: false };
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"xC".to_vec())
    );
    assert!(hooks.ran);
    assert_shared_shape_outcome(&line);
}

#[test]
fn shared_shape_helper_runs_unchanged_in_on_command() {
    struct SharedCommand;
    impl Hooks for SharedCommand {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "shared");
            seeded_shared_shape(editor, b"O");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"q\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""q""#, "shared")
        .unwrap();
    let mut hooks = SharedCommand;
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"O".to_vec())
    );
    assert_shared_shape_outcome(&line);
}

#[test]
fn shared_shape_helper_runs_unchanged_in_on_command_key() {
    struct SharedKey;
    impl Hooks for SharedKey {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "ask");
            editor.request_key();
        }

        fn on_command_key(
            &mut self,
            context: CommandContext<'_>,
            key: Option<u8>,
            editor: &mut CommandEditor<'_>,
        ) {
            assert_eq!(context.command, "ask");
            assert_eq!(key, Some(b'X'));
            seeded_shared_shape(editor, b"K");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"qX\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""q""#, "ask")
        .unwrap();
    let mut hooks = SharedKey;
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"K".to_vec())
    );
    assert_shared_shape_outcome(&line);
}

/// One helper exercising the wider coincident surface through one bound.
///
/// Every hook moment below calls this same generic function unchanged. It
/// covers the prompt, geometry, idle-interval, feedback, display, cutoff, and
/// queued-input operations that both [`CommandEditor`] and [`HookEditor`]
/// expose: `set_prompt`/`save_prompt`/`restore_prompt`,
/// `screen_size`/`set_screen_size`, `set_event_hook_interval`,
/// `queue_input`, `set_message`/`clear_message`/`message`,
/// `clear_visible_line`/`on_new_line`/`force_display_update`/`crlf`, and the
/// exact byte/char cutoffs. Geometry and interval changes read back
/// immediately; the prompt replacement is the visible `shared> ` asserted by
/// each test. Display and feedback operations keep their staged timing but do
/// not change the accepted line.
fn shared_surface_edits<'a, E: HookAccess<'a>>(editor: &mut E, tag: &[u8]) {
    use std::num::NonZeroUsize;
    use std::time::Duration;

    editor.set_screen_size(TerminalSize {
        columns: 17,
        rows: 9,
    });
    assert_eq!(
        editor.screen_size(),
        TerminalSize {
            columns: 17,
            rows: 9,
        }
    );
    let previous = editor.set_event_hook_interval(Some(Duration::from_millis(5)));
    assert_eq!(editor.event_hook_interval(), Some(Duration::from_millis(5)));
    let _ = editor.set_event_hook_interval(previous);
    editor.queue_input(b"");
    editor.set_message("tmp");
    editor.clear_message();
    editor.message("note");
    editor.clear_visible_line();
    editor.on_new_line();
    editor.force_display_update();
    editor.crlf();
    editor.set_exact_byte_count_limit(NonZeroUsize::new(1000).unwrap());
    editor.set_exact_char_count_limit(NonZeroUsize::new(1000).unwrap());
    let saved = editor.save_prompt();
    editor.set_prompt(Prompt::new("other> "));
    editor.restore_prompt(saved);
    editor.set_prompt(Prompt::new("shared> "));
    editor.insert_text(tag);
}

#[test]
fn shared_surface_helper_runs_unchanged_in_startup_hooks() {
    struct SharedSurface;
    impl Hooks for SharedSurface {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            shared_surface_edits(editor, b"PRE");
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            assert_eq!(
                editor.application_name(),
                Config::default().application_name
            );
            assert_eq!(
                editor.screen_size(),
                TerminalSize {
                    columns: 17,
                    rows: 9,
                }
            );
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let output = line.terminal_mut().capture_output();
    let mut hooks = SharedSurface;
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"PRE".to_vec())
    );
    let rendered = output.lock().unwrap().clone();
    assert!(
        rendered.contains("shared> "),
        "startup prompt replacement must be visible: {rendered:?}"
    );
}

#[test]
fn shared_surface_helper_runs_unchanged_in_pre_input() {
    struct SharedSurfacePreInput;
    impl Hooks for SharedSurfacePreInput {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            shared_surface_edits(editor, b"IN");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x01".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let output = line.terminal_mut().capture_output();
    let mut hooks = SharedSurfacePreInput;
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"IN".to_vec())
    );
    let rendered = output.lock().unwrap().clone();
    assert!(
        rendered.contains("shared> "),
        "pre-input prompt replacement must appear on redisplay: {rendered:?}"
    );
}

#[test]
fn shared_surface_helper_runs_unchanged_in_event_hook() {
    use std::task::Poll;
    use std::time::Duration;

    struct SharedSurfaceIdle {
        fired: bool,
    }
    impl Hooks for SharedSurfaceIdle {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            if !self.fired {
                self.fired = true;
                shared_surface_edits(editor, b"IDLE");
                editor.accept_line();
            }
        }
    }

    let mut terminal = MemoryTerminal::with_events(Vec::new());
    terminal.reject_reads = true;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let output = line.terminal_mut().capture_output();
    let mut hooks = SharedSurfaceIdle { fired: false };
    let mut read = line.start_read_line(Prompt::new("> "), &mut hooks).unwrap();
    let mut result = Poll::Pending;
    for _ in 0..100 {
        if let Some(timeout) = read.next_timeout() {
            std::thread::sleep(timeout);
        }
        result = read.poll(&mut hooks).unwrap();
        if result.is_ready() {
            break;
        }
    }
    assert_eq!(result, Poll::Ready(ReadlineResult::Line(b"IDLE".to_vec())));
    assert!(hooks.fired);
    drop(read);
    let rendered = output.lock().unwrap().clone();
    assert!(
        rendered.contains("shared> "),
        "idle prompt replacement must be visible: {rendered:?}"
    );
}

#[test]
fn shared_surface_helper_runs_unchanged_in_completion_hook() {
    struct SharedSurfaceRewrite {
        ran: bool,
    }
    impl Hooks for SharedSurfaceRewrite {
        fn rewrite_completion_word(
            &mut self,
            context: &CompletionContext,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(context.word, b"x");
            shared_surface_edits(editor, b"C");
            self.ran = true;
            None
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"x\t\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let mut hooks = SharedSurfaceRewrite { ran: false };
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"xC".to_vec())
    );
    assert!(hooks.ran);
}

#[test]
fn shared_surface_helper_runs_unchanged_in_on_command() {
    struct SharedSurfaceCommand;
    impl Hooks for SharedSurfaceCommand {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "shared");
            shared_surface_edits(editor, b"O");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"q\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""q""#, "shared")
        .unwrap();
    let output = line.terminal_mut().capture_output();
    let mut hooks = SharedSurfaceCommand;
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"O".to_vec())
    );
    let rendered = output.lock().unwrap().clone();
    assert!(
        rendered.contains("shared> "),
        "command prompt replacement must be visible: {rendered:?}"
    );
}

#[test]
fn shared_surface_helper_runs_unchanged_in_on_command_key() {
    struct SharedSurfaceKey;
    impl Hooks for SharedSurfaceKey {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "ask");
            editor.request_key();
        }

        fn on_command_key(
            &mut self,
            context: CommandContext<'_>,
            key: Option<u8>,
            editor: &mut CommandEditor<'_>,
        ) {
            assert_eq!(context.command, "ask");
            assert_eq!(key, Some(b'X'));
            shared_surface_edits(editor, b"K");
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"qX\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""q""#, "ask")
        .unwrap();
    let output = line.terminal_mut().capture_output();
    let mut hooks = SharedSurfaceKey;
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"K".to_vec())
    );
    let rendered = output.lock().unwrap().clone();
    assert!(
        rendered.contains("shared> "),
        "command-key prompt replacement must be visible: {rendered:?}"
    );
}
