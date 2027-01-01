use super::*;

#[test]
fn history_navigation_search_restores_displaced_edits_on_accept() {
    for (binding, search_key) in [
        (r#""\e[5~": history-search-backward"#, &b"\x1b[5~"[..]),
        (r#""\C-]": history-substring-search-backward"#, &b"\x1d"[..]),
    ] {
        let mut keys = vec![0x10, 0x1b, b'b', b'w'];
        keys.extend_from_slice(search_key);
        keys.push(b'\r');
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let config = Config {
            inputrc_path: InputrcPath::Disabled,
            auto_add_history: true,
            ..Config::default()
        };
        let mut history = History::new();
        history.push("echo world");
        history.push("echo hello");
        let mut editor = Editor::new(config, terminal, history);
        editor
            .load_inputrc_str(&format!("set revert-all-at-newline off\n{binding}"))
            .unwrap();

        assert_eq!(
            editor
                .read_line(Prompt::new("> "), &mut TestHistoryHook)
                .unwrap(),
            ReadlineResult::Line(b"echo world".to_vec()),
            "binding={binding}"
        );
        let entries: Vec<_> = editor
            .history
            .entries()
            .iter()
            .map(|entry| entry.line_bytes.as_slice())
            .collect();
        assert_eq!(
            entries,
            [b"echo world".as_slice(), b"echo hello", b"echo world"]
        );
    }
}

#[test]
fn history_navigation_search_keeps_edit_and_undo_when_returning_to_entry() {
    let keys = b"\x10\x1bbw\x1b[5~\x0e\x1f\r";
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        auto_add_history: true,
        ..Config::default()
    };
    let mut history = History::new();
    history.push("echo world");
    history.push("echo hello");
    let mut editor = Editor::new(config, terminal, history);
    editor
        .load_inputrc_str("set revert-all-at-newline off\n\"\\e[5~\": history-search-backward")
        .unwrap();

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Line(b"echo hello".to_vec())
    );
    let entries: Vec<_> = editor
        .history
        .entries()
        .iter()
        .map(|entry| entry.line_bytes.as_slice())
        .collect();
    assert_eq!(
        entries,
        [b"echo world".as_slice(), b"echo hello", b"echo hello"]
    );
    assert!(editor.history.undo_list(1).unwrap().is_empty());
}

#[test]
fn history_search_forward_can_find_the_recalled_edit_left_by_backward_search() {
    let keys = b"\x10\x1bbw\x1b[5~\x0f\r";
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        auto_add_history: true,
        ..Config::default()
    };
    let mut history = History::new();
    history.push("echo world");
    history.push("echo hello");
    let mut editor = Editor::new(config, terminal, history);
    editor
        .load_inputrc_str(
            "set revert-all-at-newline off\n\"\\e[5~\": history-search-backward\n\"\\C-o\": history-search-forward",
        )
        .unwrap();

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Line(b"echo whello".to_vec())
    );
    let entries: Vec<_> = editor
        .history
        .entries()
        .iter()
        .map(|entry| entry.line_bytes.as_slice())
        .collect();
    assert_eq!(
        entries,
        [b"echo world".as_slice(), b"echo whello", b"echo whello"]
    );
}

#[test]
fn history_search_abandonment_restores_temporary_history_edits() {
    let search_keys = b"\x10\x1bbw\x1b[5~";
    for interrupt in [true, false] {
        let mut keys = search_keys.to_vec();
        if interrupt {
            keys.push(0x03);
        }
        let terminal = if interrupt {
            MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.clone())])
        } else {
            MemoryTerminal::default()
        };
        let config = Config {
            inputrc_path: InputrcPath::Disabled,
            auto_add_history: true,
            ..Config::default()
        };
        let mut history = History::new();
        history.push("echo world");
        history.push("echo hello");
        let mut editor = Editor::new(config, terminal, history);
        editor
            .load_inputrc_str("set revert-all-at-newline off\n\"\\e[5~\": history-search-backward")
            .unwrap();

        if interrupt {
            assert_eq!(
                editor
                    .read_line(Prompt::new("> "), &mut TestHistoryHook)
                    .unwrap(),
                ReadlineResult::Interrupted
            );
        } else {
            let mut session = editor
                .start_read_line(Prompt::new("> "), &mut TestHistoryHook)
                .unwrap();
            assert_eq!(
                session
                    .feed(TerminalEvent::Bytes(keys), &mut TestHistoryHook)
                    .unwrap(),
                std::task::Poll::Pending
            );
            assert_eq!(session.snapshot().unwrap().line, b"echo world");
            drop(session);
        }

        assert_eq!(editor.history.entries()[1].line_bytes, b"echo hello");
        assert!(editor.history.undo_list(1).unwrap().is_empty());
    }
}

#[test]
fn auto_add_history_skips_empty_accepted_lines() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let config = Config {
        auto_add_history: true,
        ..Config::default()
    };
    let mut history = History::new();
    history.push("one");
    history.push("two");
    assert!(history.set_pos(0));
    let mut editor = Editor::new(config, terminal, history);

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Line(Vec::new())
    );
    assert_eq!(editor.history.len(), 2);
    assert_eq!(editor.history.where_history(), 2);
}

#[test]
fn auto_add_history_resets_cursor_after_nonempty_accepted_line() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"new\r".to_vec()),
        TerminalEvent::Bytes(b"\x1b[A\r".to_vec()),
    ]);
    let config = Config {
        auto_add_history: true,
        ..Config::default()
    };
    let mut history = History::new();
    history.push("old");
    let mut editor = Editor::new(config, terminal, history);

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Line(b"new".to_vec())
    );
    assert_eq!(editor.history.where_history(), 2);
    assert!(editor.history.current_history().is_none());
    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Line(b"new".to_vec())
    );
}

#[test]
fn history_beginning_loads_entry_for_fresh_state_at_current_cursor() {
    use crate::prompt::Prompt;
    use crate::state::EditorState;

    let terminal = MemoryTerminal::with_events(vec![]);
    let mut history = History::new();
    history.push("alpha old");
    assert!(history.set_pos(0));
    let mut editor = Editor::new(Config::default(), terminal, history);
    let mut state = EditorState::new(Prompt::new("> "), None);
    let line = editor
        .history
        .beginning_bytes(state.buffer.as_bytes().to_vec())
        .expect("history beginning");

    assert_eq!(editor.history.current_index(), Some(0));
    editor.replace_from_history(&mut state, line);
    assert_eq!(state.buffer.as_bytes(), b"alpha old");
}

#[test]
fn history_navigation_does_not_replace_an_entry_from_a_fresh_read() {
    // GNU readline() starts every read at the unsaved end: the second read
    // needs two Ups to reach `alpha old` (end -> `alpha new` -> `alpha old`).
    // Its first motion from the fresh line must not overwrite that entry.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x10\x05 EDIT\r".to_vec()),
        TerminalEvent::Bytes(b"\x10\x10\r".to_vec()),
    ]);
    let mut history = History::new();
    history.push("alpha old");
    history.push("alpha new");
    history.reset_cursor();
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor
        .load_inputrc_str("set revert-all-at-newline off")
        .unwrap();
    let mut hooks = TestHistoryHook;

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"alpha new EDIT".to_vec())
    );
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"alpha old".to_vec())
    );
    // A new read starts with a fresh line, not the entry left selected by the
    // previous call. Its first history motion must not overwrite that entry.
    assert_eq!(editor.history.entries()[1].line_bytes, b"alpha new");
}

#[test]
fn revert_all_at_newline_commits_edited_entry_when_traversal_moves_away() {
    // Ctrl-P, End, " EDIT", Ctrl-P, Ctrl-C: with the option on GNU commits the
    // edit to the entry left behind even though no line is accepted.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        b"\x10\x05 EDIT\x10\x03".to_vec(),
    )]);
    let mut history = History::new();
    history.push("alpha old");
    history.push("alpha new");
    history.reset_cursor();
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor
        .load_inputrc_str("set revert-all-at-newline on")
        .unwrap();

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Interrupted
    );
    assert_eq!(editor.history.entries()[0].line_bytes, b"alpha old");
    assert_eq!(editor.history.entries()[1].line_bytes, b"alpha new EDIT");
    assert!(!editor.history.undo_list(1).unwrap().is_empty());
}

#[test]
fn revert_all_at_newline_commits_edited_entry_when_isearch_starts() {
    // Ctrl-P, End, " EDIT", Ctrl-R, Ctrl-C: entering reverse isearch commits
    // the edited recalled entry even though the option reverts on accept and
    // no line is accepted.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        b"\x10\x05 EDIT\x12\x03".to_vec(),
    )]);
    let mut history = History::new();
    history.push("alpha old");
    history.push("alpha new");
    history.reset_cursor();
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor
        .load_inputrc_str("set revert-all-at-newline on")
        .unwrap();

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Interrupted
    );
    assert_eq!(editor.history.entries()[0].line_bytes, b"alpha old");
    assert_eq!(editor.history.entries()[1].line_bytes, b"alpha new EDIT");
}

#[test]
fn accept_restores_original_entry_after_repeated_traversals_with_revert_enabled() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        b"\x10\x05 EDIT\x10\x0e\x10\r".to_vec(),
    )]);
    let mut history = History::new();
    history.push("alpha old");
    history.push("alpha new");
    history.reset_cursor();
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor
        .load_inputrc_str("set revert-all-at-newline on")
        .unwrap();

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Line(b"alpha old".to_vec())
    );
    assert_eq!(editor.history.entries()[1].line_bytes, b"alpha new");
    assert!(editor.history.undo_list(1).unwrap().is_empty());
    assert!(!editor.history.entries()[1].modified);
}

#[test]
fn history_expansion_supports_quick_substitution_and_event_search() {
    let mut history = History::new();
    history.push("echo src/lib.rs src/main.rs");
    history.push("git checkout main");

    assert_eq!(
        expand_history_for_test("^main^feature^", &history),
        "git checkout feature"
    );
    assert_eq!(
        expand_history_for_test("^main^feature", &history),
        "git checkout feature"
    );
    assert_eq!(
        expand_history_for_test("!?checkout?:2", &history),
        "main".to_string()
    );
    assert_eq!(
        expand_history_for_test("!?checkout?:%", &history),
        "checkout"
    );
    assert_eq!(
        expand_history_for_test("!-2:$:r", &history),
        "src/main".to_string()
    );
    assert_eq!(
        expand_history_for_test("!-2:1-$", &history),
        "src/lib.rs src/main.rs".to_string()
    );
    assert_eq!(
        expand_history_for_test("!-2:1-2", &history),
        "src/lib.rs src/main.rs".to_string()
    );
}

#[test]
fn history_expansion_honors_custom_histchars() {
    // GNU has no `histchars` inputrc variable, so custom characters only
    // apply through the direct expansion API, not editor inputrc.
    let mut history = History::new();
    history.push("git checkout main");
    assert_eq!(
        expand_history_with_chars_for_test("~main~dev~", &history, HistoryChars::parse("%~#")),
        Ok("git checkout dev".to_string())
    );
}

#[test]
fn history_expansion_reports_event_and_word_errors() {
    let mut history = History::new();
    history.push("echo one");

    assert_eq!(
        expand_history_with_chars_for_test("!missing", &history, HistoryChars::parse("!^#")),
        Err(HistoryExpansionError::EventNotFound("!missing".to_string()))
    );
    assert_eq!(
        expand_history_with_chars_for_test("!!:9", &history, HistoryChars::parse("!^#")),
        Err(HistoryExpansionError::BadWordSpecifier("9".to_string()))
    );

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!missing".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": history-expand-line")
        .unwrap();
    let mut hooks = TestHistoryHook;
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("!missing".as_bytes().to_vec()));
    // The failure is error text, so it goes to the diagnostic sink instead
    // of the display stream.
    assert!(
        line.terminal
            .diagnostics
            .contains("!missing: event not found\n")
    );
    assert!(!line.terminal.out.contains("!missing: event not found"));
}

#[test]
fn history_expansion_print_only_result_goes_to_the_diagnostic_sink() {
    // The print-only result is not error text, but GNU writes it to standard
    // error as well, so it takes the diagnostic sink.
    let mut history = History::new();
    history.push("echo one");

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!echo:p".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": history-expand-line")
        .unwrap();
    let mut hooks = TestHistoryHook;
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();

    // The print-only result does not become the line.
    assert_eq!(result, ReadlineResult::Line("!echo:p".as_bytes().to_vec()));
    assert!(line.terminal.diagnostics.contains("echo one\n"));
    assert!(!line.terminal.out.contains("echo one"));
}

#[test]
fn incremental_search_abort_restores_history_buffer_ownership() {
    let keys = b"\x10\x10\x05 EDIT\x13BBB\x07\x0e\x10\x0e\r";
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
    let mut history = History::new();
    history.push("AAA");
    history.push("BBB");
    history.reset_cursor();
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor
        .load_inputrc_str("set revert-all-at-newline off")
        .unwrap();
    let mut hooks = TestHistoryHook;

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"BBB".to_vec())
    );
    assert_eq!(editor.history.entries()[0].line_bytes, b"AAA EDIT");
    // GNU discards the recalled entry's undo when incremental search starts
    // there; aborting the search does not bring it back.
    assert!(editor.history.undo_list(0).unwrap().is_empty());
}

#[test]
fn nonincremental_search_abort_restores_history_buffer_ownership() {
    let keys = b"\x10\x10\x05 EDIT\x0fBBB\x1b\x0e\x10\x0e\r";
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
    let mut history = History::new();
    history.push("AAA");
    history.push("BBB");
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor
        .load_inputrc_str(
            "set revert-all-at-newline off\n\"\\C-o\": non-incremental-forward-search-history",
        )
        .unwrap();
    let mut hooks = TestHistoryHook;

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"BBB".to_vec())
    );
    assert_eq!(editor.history.entries()[0].line_bytes, b"AAA EDIT");
    assert!(!editor.history.undo_list(0).unwrap().is_empty());
}

#[test]
fn nonincremental_search_overlay_preserves_the_origin_edit() {
    let keys = b"\x10\x10\x05 EDIT\x0fBBB\r\r";
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
    let mut history = History::new();
    history.push("AAA");
    history.push("BBB");
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor
        .load_inputrc_str(
            "set revert-all-at-newline off\n\"\\C-o\": non-incremental-forward-search-history",
        )
        .unwrap();
    let mut hooks = TestHistoryHook;

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"BBB".to_vec())
    );
    assert_eq!(editor.history.entries()[0].line_bytes, b"AAA EDIT");
    assert!(!editor.history.undo_list(0).unwrap().is_empty());
}

#[test]
fn history_search_overlay_preserves_the_origin_edit_across_navigation() {
    use crate::buffer::LineBuffer;
    use crate::prompt::Prompt;
    use crate::state::EditorState;
    use ::history::HistoryDirection;

    let terminal = MemoryTerminal::with_events(vec![]);
    let mut history = History::new();
    history.push("AAA");
    history.push("BBB");
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor
        .load_inputrc_str("set revert-all-at-newline off")
        .unwrap();
    assert!(editor.history.set_pos(0));

    let mut state = EditorState::new(Prompt::new("> "), None);
    state.original_line = b"AAA".to_vec();
    state.history_entry_index = Some(0);
    state.buffer = LineBuffer::from_bytes(b"AAA".to_vec());
    state.record_undo();
    state.buffer = LineBuffer::from_bytes(b"AAA EDIT".to_vec());
    state.commit_pending_undo();
    assert!(!state.undo_snapshot_lines().is_empty());

    // A search overlay displays another entry without moving the history cursor.
    editor.replace_from_history_at(&mut state, Some(1), b"BBB".as_slice());
    assert_eq!(state.buffer.as_bytes(), b"BBB");
    assert_eq!(editor.history.current_index(), Some(0));
    assert_eq!(editor.history.entries()[0].line_bytes, b"AAA EDIT");
    assert!(!editor.history.undo_list(0).unwrap().is_empty());

    // Moving after the overlay must not associate its text with the origin.
    let line = editor
        .history
        .navigate_bytes(HistoryDirection::Next, state.buffer.as_bytes().to_vec())
        .expect("next history");
    editor.replace_from_history(&mut state, line);
    assert_eq!(editor.history.entries()[0].line_bytes, b"AAA EDIT");

    // Returning to the origin restores both its edit and its undo state.
    let line = editor
        .history
        .navigate_bytes(HistoryDirection::Previous, state.buffer.as_bytes().to_vec())
        .expect("previous history");
    editor.replace_from_history(&mut state, line);
    assert_eq!(state.buffer.as_bytes(), b"AAA EDIT");
    assert!(state.undo(
        editor.effective_editing_mode_is_vi(),
        editor.char_motion_is_bytewise()
    ));
    assert_eq!(state.buffer.as_bytes(), b"AAA");
}

#[test]
fn history_navigation_preserves_edited_entry_and_undo_ownership() {
    use crate::buffer::LineBuffer;
    use crate::prompt::Prompt;
    use crate::state::EditorState;
    use ::history::HistoryDirection;

    let terminal = MemoryTerminal::with_events(vec![]);
    let mut history = History::new();
    history.push("alpha old");
    history.push("alpha new");
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor
        .load_inputrc_str("set revert-all-at-newline off")
        .unwrap();
    assert!(editor.history.set_pos(1));

    let mut state = EditorState::new(Prompt::new("> "), None);
    state.original_line = b"alpha new".to_vec();
    state.history_entry_index = Some(1);
    state.buffer = LineBuffer::from_bytes(b"alpha new".to_vec());
    state.record_undo();
    state.buffer = LineBuffer::from_bytes(b"alpha new EDIT".to_vec());
    state.commit_pending_undo();
    assert!(!state.undo_snapshot_lines().is_empty());

    // Leave the newest entry for the older one.
    let line = editor
        .history
        .navigate_bytes(HistoryDirection::Previous, state.buffer.as_bytes().to_vec())
        .expect("previous history");
    editor.replace_from_history(&mut state, line);
    assert_eq!(state.buffer.as_bytes(), b"alpha old");
    // The edited text and its undo state stay on the entry left behind.
    assert_eq!(
        editor.history.entries()[1].line_bytes,
        b"alpha new EDIT".to_vec()
    );
    assert!(!editor.history.undo_list(1).unwrap().is_empty());
    // The destination keeps its own (empty) undo state.
    assert!(editor.history.undo_list(0).unwrap().is_empty());
    assert!(state.undo_snapshot_lines().is_empty());

    // Returning restores the preserved edit and its undo state.
    let line = editor
        .history
        .navigate_bytes(HistoryDirection::Next, state.buffer.as_bytes().to_vec())
        .expect("next history");
    assert_eq!(line, b"alpha new EDIT".to_vec());
    editor.replace_from_history(&mut state, line);
    assert_eq!(state.buffer.as_bytes(), b"alpha new EDIT");
    assert!(!state.undo_snapshot_lines().is_empty());
    assert!(state.undo(
        editor.effective_editing_mode_is_vi(),
        editor.char_motion_is_bytewise()
    ));
    assert_eq!(state.buffer.as_bytes(), b"alpha new");
}

#[test]
fn history_search_restores_origin_undo_after_overlay_navigation() {
    // Search starts on the edited recalled entry. GNU discards that entry's
    // undo when an incremental search starts there, so undo rings and keeps
    // `AAA EDIT`; non-incremental searches keep the origin undo.
    for (case, search_keys, expected) in [
        ("incremental", &b"\x1dBBB\n\x10"[..], "AAA EDIT"),
        ("nonincremental", &b"\x0fBBB\r\x1b<"[..], "AAA"),
        ("incremental abort", &b"\x1dBBB\x07\x0e\x10"[..], "AAA EDIT"),
        ("nonincremental abort", &b"\x0fBBB\x07\x0e\x10"[..], "AAA"),
        (
            "failed incremental command",
            &b"\x1dBBBZ\x06\x1b<"[..],
            "AAA EDIT",
        ),
        // Clearing the query keeps BBB selected. Move back once to
        // exercise the same origin undo as the nonempty query above.
        (
            "erased incremental query",
            &b"\x1dBBB\x7f\x7f\x7f\n\x10"[..],
            "AAA EDIT",
        ),
    ] {
        let keys = [b"\x10\x10\x05 EDIT".as_slice(), search_keys, b"\x1f\r"].concat();
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut history = History::new();
        history.push("AAA");
        history.push("BBB");
        history.reset_cursor();
        let mut editor = Editor::new(Config::default(), terminal, history);
        editor
            .load_inputrc_str(
                "set revert-all-at-newline off\n\"\\C-o\": non-incremental-forward-search-history\n\"\\C-]\": forward-search-history",
            )
            .unwrap();
        assert_eq!(
            editor
                .read_line(Prompt::new("> "), &mut TestHistoryHook)
                .unwrap(),
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{case}"
        );
        assert_eq!(
            editor.history.entries()[0].line_bytes,
            b"AAA EDIT",
            "{case}"
        );
        assert_eq!(editor.history.entries()[1].line_bytes, b"BBB", "{case}");
    }
}

#[test]
fn failed_isearch_extension_keeps_displayed_history_entry() {
    for (command, expected) in [(0x10, "older"), (0x1f, "before")] {
        let keys = [b"\x10\x12alZ\n".as_slice(), &[command, b'\r']].concat();
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut history = History::new();
        history.push("older");
        history.push("alpha");
        history.push("beta");
        history.reset_cursor();
        history.set_undo_list(
            1,
            vec![crate::HistoryUndoEntry {
                start: 0,
                deleted: b"before".to_vec(),
                inserted: b"alpha".to_vec(),
                undo_point: None,
            }],
        );
        let mut editor = Editor::new(Config::default(), terminal, history);
        editor
            .load_inputrc_str("set revert-all-at-newline off")
            .unwrap();
        let result = editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap();
        assert_eq!(editor.history.entries()[2].line_bytes, b"beta");
        assert_eq!(result, ReadlineResult::Line(expected.as_bytes().to_vec()));
    }
}

#[test]
fn incremental_history_search_keeps_the_edit_when_matching_its_own_entry() {
    for terminator in *b"\n\x06\r" {
        let keys = [b"\x10\x05 EDIT\x12A".as_slice(), &[terminator], b"\r"].concat();
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut history = History::new();
        history.push("AAA");
        let mut editor = Editor::new(Config::default(), terminal, history);
        editor
            .load_inputrc_str("set revert-all-at-newline off")
            .unwrap();
        assert_eq!(
            editor
                .read_line(Prompt::new("> "), &mut TestHistoryHook)
                .unwrap(),
            ReadlineResult::Line(b"AAA EDIT".to_vec()),
            "terminator {terminator}"
        );
    }
}

#[test]
fn reverse_incremental_search_matches_invalid_utf8_history_fixture() {
    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x12alpha\n\r".to_vec())]);
    let mut history = History::new();
    history.push_bytes(b"pre\xffALPHA".to_vec());
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor
        .load_inputrc_str("set search-ignore-case on")
        .unwrap();

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Line(b"pre\xffALPHA".to_vec())
    );
}

#[test]
fn utf8_terminal_defaults_search_multibyte_history_under_c_locale() {
    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x12\xc3\xa9\r".to_vec())])
            .with_utf8_byte_io();
    let mut history = History::new();
    history.push("café");
    let mut editor = Editor::new_without_inputrc(Config::default(), terminal, history);

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Line("café".as_bytes().to_vec())
    );
}

#[test]
fn prefix_search_matches_invalid_utf8_history_fixture() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"alpha\x0f\r".to_vec())]);
    let mut history = History::new();
    history.push_bytes(b"ALPHA\xfftail".to_vec());
    assert!(history.set_pos(history.len()));
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor
        .load_inputrc_str("set search-ignore-case on\n\"\\C-o\": history-search-backward")
        .unwrap();

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Line(b"ALPHA\xfftail".to_vec())
    );
}

#[test]
fn prefix_search_point_stays_a_byte_offset_in_a_multibyte_character() {
    // Paired Bash 5.3 PTY probe: with `search-ignore-case` on, prefix `k`
    // recalls the history entry `KELVIN` (U+212A) with READLINE_POINT=1,
    // inside the three-byte character; inserting `X` splits those bytes.
    let probe = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    if !probe.variables.utf8_locale() {
        return;
    }
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"k\x0fX\r".to_vec())]);
    let mut history = History::new();
    history.push("KELVIN");
    assert!(history.set_pos(history.len()));
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor
        .load_inputrc_str("set search-ignore-case on\n\"\\C-o\": history-search-backward")
        .unwrap();

    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Line(b"\xe2X\x84\xaaELVIN".to_vec())
    );
}

#[test]
fn history_navigation_search_needle_lasts_until_the_next_edit() {
    for (tail, expected) in [
        (&b"\x1b1\x1d\r"[..], &b"alpha one"[..]),
        (&b"X\x1d\r"[..], &b"alpXha two"[..]),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"alp\x1d".to_vec()),
            TerminalEvent::Bytes(tail.to_vec()),
        ]);
        let mut history = History::new();
        for line in ["alpha one", "beta", "alpha two"] {
            history.push(line);
        }
        assert!(history.set_pos(history.len()));
        let mut editor = Editor::new_without_inputrc(Config::default(), terminal, history);
        editor
            .load_inputrc_str(r#""\C-]": history-search-backward"#)
            .unwrap();

        // Argument prefixes keep the needle; literal insertion (including the
        // coalesced-input path) starts a new search from the edited buffer.
        assert_eq!(
            editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
            ReadlineResult::Line(expected.to_vec()),
            "tail={tail:?}"
        );
    }
}

#[test]
fn history_size_set_and_reload_trim_existing_history() {
    use std::fs;

    let mut history = History::new();
    for entry in ["one", "two", "three"] {
        history.push(entry);
    }
    history.reset_cursor();
    let terminal = MemoryTerminal::with_events(vec![]);
    let mut editor = Editor::new_without_inputrc(Config::default(), terminal, history);

    editor.load_inputrc_str("set history-size 2").unwrap();
    assert_eq!(
        editor
            .history
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        ["two", "three"]
    );

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inputrc");
    fs::write(&path, "set history-size 1").unwrap();
    editor.load_inputrc_file(&path).unwrap();
    editor.reload_inputrc().unwrap();
    assert_eq!(
        editor
            .history
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        ["three"]
    );
}

#[test]
fn history_size_load_without_trim_preserves_navigation_and_edit() {
    use ::history::HistoryDirection;

    let mut history = History::new();
    for entry in ["one", "two", "three"] {
        history.push(entry);
    }
    history.reset_cursor();
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
        Some(b"three".to_vec())
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"two".to_vec())
    );
    let terminal = MemoryTerminal::with_events(vec![]);
    let mut editor = Editor::new_without_inputrc(Config::default(), terminal, history);

    editor.load_inputrc_str("set history-size 5").unwrap();

    assert_eq!(editor.history.current_index(), Some(1));
    assert_eq!(editor.history.where_history(), 1);
    assert_eq!(
        editor.history.end_bytes().as_deref(),
        Some(b"draft".as_slice())
    );
}

#[test]
fn history_size_load_trim_during_navigation_resets_position_and_edit() {
    use ::history::HistoryDirection;

    let mut history = History::new();
    for entry in ["one", "two", "three", "four"] {
        history.push(entry);
    }
    history.reset_cursor();
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
        Some(b"four".to_vec())
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"three".to_vec())
    );
    let terminal = MemoryTerminal::with_events(vec![]);
    let mut editor = Editor::new_without_inputrc(Config::default(), terminal, history);

    editor.load_inputrc_str("set history-size 2").unwrap();

    assert_eq!(editor.history.current_index(), None);
    assert_eq!(editor.history.where_history(), editor.history.len());
    assert_eq!(
        editor
            .history
            .navigate_bytes(HistoryDirection::Next, b"three".to_vec()),
        Some(b"draft".to_vec())
    );
    assert_eq!(
        editor
            .history
            .navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"four".to_vec())
    );
}

#[test]
fn history_size_trim_shifts_persistent_search_match_index() {
    let mut history = History::new();
    for entry in ["one", "two", "three", "four"] {
        history.push(entry);
    }
    history.reset_cursor();
    let terminal = MemoryTerminal::with_events(vec![]);
    let mut editor = Editor::new_without_inputrc(Config::default(), terminal, history);
    editor.search_memory.match_index = Some(3);

    editor.bind_api().apply_line("set history-size 3").unwrap();
    assert_eq!(editor.search_memory.match_index, Some(2));

    editor.load_inputrc_str("set history-size 2").unwrap();
    assert_eq!(editor.search_memory.match_index, Some(1));

    editor.load_inputrc_str("set history-size 0").unwrap();
    assert_eq!(editor.search_memory.match_index, None);
    assert!(editor.history.is_empty());
    assert_eq!(editor.history.event_base(), Some(5));
}

#[test]
fn history_size_bind_set_trims_existing_history_immediately() {
    let mut history = History::new();
    for entry in ["one", "two", "three"] {
        history.push(entry);
    }
    history.reset_cursor();
    let terminal = MemoryTerminal::with_events(vec![]);
    let mut editor = Editor::new_without_inputrc(Config::default(), terminal, history);

    editor.bind_api().apply_line("set history-size 2").unwrap();
    assert_eq!(
        editor
            .history
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        ["two", "three"]
    );
    assert_eq!(
        editor.variables().get("history-size").map(String::as_str),
        Some("2")
    );

    editor.bind_api().apply_line("set HISTORY-SIZE 1").unwrap();
    assert_eq!(
        editor
            .history
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        ["three"]
    );
}

#[test]
fn history_size_bind_set_without_trim_preserves_navigation_and_edit() {
    use ::history::HistoryDirection;

    let mut history = History::new();
    for entry in ["one", "two", "three"] {
        history.push(entry);
    }
    history.reset_cursor();
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
        Some(b"three".to_vec())
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"two".to_vec())
    );
    let terminal = MemoryTerminal::with_events(vec![]);
    let mut editor = Editor::new_without_inputrc(Config::default(), terminal, history);

    editor.bind_api().apply_line("set history-size 5").unwrap();

    assert_eq!(editor.history.current_index(), Some(1));
    assert_eq!(editor.history.where_history(), 1);
    assert_eq!(
        editor.history.end_bytes().as_deref(),
        Some(b"draft".as_slice())
    );
}

#[test]
fn history_size_bind_set_trim_during_navigation_resets_position_and_edit() {
    use ::history::HistoryDirection;

    let mut history = History::new();
    for entry in ["one", "two", "three", "four"] {
        history.push(entry);
    }
    history.reset_cursor();
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
        Some(b"four".to_vec())
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"three".to_vec())
    );
    let terminal = MemoryTerminal::with_events(vec![]);
    let mut editor = Editor::new_without_inputrc(Config::default(), terminal, history);

    editor.bind_api().apply_line("set history-size 2").unwrap();

    assert_eq!(editor.history.current_index(), None);
    assert_eq!(editor.history.where_history(), editor.history.len());
    assert_eq!(
        editor
            .history
            .navigate_bytes(HistoryDirection::Next, b"three".to_vec()),
        Some(b"draft".to_vec())
    );
    assert_eq!(
        editor
            .history
            .navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"four".to_vec())
    );
}

#[test]
fn portable_search_selector_requires_utf8_backend_without_explicit_locale() {
    // A UTF-8 backend with no effective locale selects the portable mapper.
    // Native hosts override only platform eligibility; both paths use the same
    // production selector. Explicit names stay native/validated.
    let mut utf8_no_locale = Editor::new_without_inputrc(
        Config::default(),
        MemoryTerminal::with_events(vec![]).with_utf8_byte_io(),
        History::new(),
    );
    utf8_no_locale.variables.clear_lc_ctype_for_test();
    utf8_no_locale.variables.use_utf8_io_defaults();
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "windows"
    ))]
    utf8_no_locale.force_portable_search_lowercase_for_test();
    assert!(utf8_no_locale.variables.lc_ctype().is_none());
    assert!(utf8_no_locale.variables.utf8_locale());
    let portable = utf8_no_locale
        .search_locale_lowercase(true)
        .expect("forced portable mapper");
    assert_eq!(portable.lowercase('\u{00C4}'), '\u{00E4}');
    assert!(utf8_no_locale.search_locale_lowercase(false).is_none());

    // A non-UTF-8 backend with no effective locale keeps byte fallback even
    // when forced.
    let mut byte_no_locale = Editor::new_without_inputrc(
        Config::default(),
        MemoryTerminal::with_events(vec![]),
        History::new(),
    );
    // Preserve non-UTF-8 semantics while clearing the locale name.
    byte_no_locale.variables.set_lc_ctype_for_test("C");
    byte_no_locale.variables.clear_lc_ctype_for_test();
    byte_no_locale.force_portable_search_lowercase_for_test();
    assert!(byte_no_locale.variables.lc_ctype().is_none());
    assert!(!byte_no_locale.variables.utf8_locale());
    assert!(byte_no_locale.search_locale_lowercase(true).is_none());

    // Explicit locale names, including C, never select the portable mapper
    // even when forced with a UTF-8 backend.
    let mut explicit_c = Editor::new_without_inputrc(
        Config::default(),
        MemoryTerminal::with_events(vec![]).with_utf8_byte_io(),
        History::new(),
    );
    explicit_c.variables.set_lc_ctype_for_test("C");
    explicit_c.variables.use_utf8_io_defaults();
    explicit_c.force_portable_search_lowercase_for_test();
    assert_eq!(explicit_c.variables.lc_ctype(), Some("C"));
    assert!(explicit_c.variables.utf8_locale());
    match explicit_c.search_locale_lowercase(true) {
        None => {}
        Some(mapper) => assert_eq!(mapper.lowercase('\u{00C4}'), '\u{00C4}'),
    }

    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "windows"
    )))]
    {
        let mut explicit_utf8 = Editor::new_without_inputrc(
            Config::default(),
            MemoryTerminal::with_events(vec![]).with_utf8_byte_io(),
            History::new(),
        );
        explicit_utf8.variables.set_lc_ctype_for_test("en_US.UTF-8");
        explicit_utf8.variables.use_utf8_io_defaults();
        assert_eq!(explicit_utf8.variables.lc_ctype(), Some("en_US.UTF-8"));
        assert!(explicit_utf8.search_locale_lowercase(true).is_none());
    }
}

#[test]
fn forced_portable_history_search_matches_a_umlaut_case_insensitively() {
    // Real editor prefix search on the forced portable/no-locale path
    // accepts `ÄLPHA` for query `älp`.
    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes("älp\x0f\r".as_bytes().to_vec())])
            .with_utf8_byte_io();
    let mut history = History::new();
    history.push("ÄLPHA");
    assert!(history.set_pos(history.len()));
    let mut editor = Editor::new_without_inputrc(Config::default(), terminal, history);
    editor.variables.clear_lc_ctype_for_test();
    editor.variables.use_utf8_io_defaults();
    editor.force_portable_search_lowercase_for_test();
    editor
        .load_inputrc_str("set search-ignore-case on\n\"\\C-o\": history-search-backward")
        .unwrap();
    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Line("ÄLPHA".as_bytes().to_vec())
    );
}

#[test]
fn explicit_c_history_search_keeps_byte_fallback_for_a_umlaut() {
    // Explicit `C` never selects the portable mapper and does not accept the
    // accented case-insensitive match.
    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes("älp\x0f\r".as_bytes().to_vec())])
            .with_utf8_byte_io();
    let mut history = History::new();
    history.push("ÄLPHA");
    assert!(history.set_pos(history.len()));
    let mut editor = Editor::new_without_inputrc(Config::default(), terminal, history);
    editor.variables.set_lc_ctype_for_test("C");
    editor.variables.use_utf8_io_defaults();
    editor.force_portable_search_lowercase_for_test();
    match editor.search_locale_lowercase(true) {
        None => {}
        Some(mapper) => assert_eq!(mapper.lowercase('\u{00C4}'), '\u{00C4}'),
    }
    editor
        .load_inputrc_str("set search-ignore-case on\n\"\\C-o\": history-search-backward")
        .unwrap();
    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut TestHistoryHook)
            .unwrap(),
        ReadlineResult::Line("älp".as_bytes().to_vec())
    );
}

#[test]
fn history_size_bind_set_uses_the_inputrc_value_normalization() {
    let mut history = History::new();
    for entry in ["one", "two", "three"] {
        history.push(entry);
    }
    history.reset_cursor();
    let terminal = MemoryTerminal::with_events(vec![]);
    let mut editor = Editor::new_without_inputrc(Config::default(), terminal, history);

    editor.bind_api().apply_line("set history-size -3").unwrap();
    assert_eq!(
        editor.variables().get("history-size").map(String::as_str),
        Some("-1")
    );
    assert_eq!(editor.history.len(), 3);

    editor
        .bind_api()
        .apply_line("set history-size many")
        .unwrap();
    assert_eq!(
        editor.variables().get("history-size").map(String::as_str),
        Some("0")
    );
    assert_eq!(editor.history.len(), 0);
}

#[test]
fn nonincremental_search_leaves_cursor_on_match_and_rings_on_abort() {
    // GNU leaves the history cursor on an accepted non-incremental match:
    // Ctrl-N then reaches the draft and Ctrl-P returns to the match.
    // Aborting with C-g or ESC rings once and keeps the origin undo.
    let pre = b"\x10\x10\x05 EDIT".as_slice();
    for (case, tail, expected, bells) in [
        (
            "accept then oldest and undo",
            &b"\x0fBBB\r\x1b<\x1f\r"[..],
            "AAA",
            0,
        ),
        ("accept then next is draft", &b"\x0fBBB\r\x0e\r"[..], "", 0),
        (
            "accept next previous",
            &b"\x0fBBB\r\x0e\x10\r"[..],
            "BBB",
            0,
        ),
        (
            "abort C-g then undo origin",
            &b"\x0fBBB\x07\x0e\x10\x1f\r"[..],
            "AAA",
            1,
        ),
        (
            "abort ESC then undo origin",
            &b"\x0fBBB\x1b\x0e\x10\x1f\r"[..],
            "AAA",
            1,
        ),
    ] {
        let keys = [pre, tail].concat();
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut history = History::new();
        history.push("AAA");
        history.push("BBB");
        history.reset_cursor();
        let mut editor = Editor::new(Config::default(), terminal, history);
        editor
            .load_inputrc_str(
                "set revert-all-at-newline off\n\"\\C-o\": non-incremental-forward-search-history\n\"\\C-]\": forward-search-history",
            )
            .unwrap();
        assert_eq!(
            editor
                .read_line(Prompt::new("> "), &mut TestHistoryHook)
                .unwrap(),
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{case}"
        );
        assert_eq!(
            editor
                .terminal
                .out
                .bytes()
                .filter(|&byte| byte == 7)
                .count(),
            bells,
            "{case}"
        );
        assert_eq!(
            editor.history.entries()[0].line_bytes,
            b"AAA EDIT",
            "{case}"
        );
        assert!(!editor.history.undo_list(0).unwrap().is_empty(), "{case}");
    }
}
