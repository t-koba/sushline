use super::*;

#[test]
fn editor_reports_orphan_else_without_failing_the_inputrc_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inputrc");
    std::fs::write(&path, "$else\n").unwrap();
    let config = Config {
        inputrc_path: crate::config::InputrcPath::Path(path),
        ..Config::default()
    };

    let line = Editor::new(config.clone(), MemoryTerminal::default(), History::new());
    assert_eq!(line.initial_inputrc_error(), None);
    assert_eq!(
        line.inputrc_diagnostics()
            .iter()
            .map(|d| d.message.as_str())
            .collect::<Vec<_>>(),
        vec!["$else found without matching $if"]
    );

    let line = Editor::try_new(config, MemoryTerminal::default(), History::new())
        .expect("an orphan $else is non-fatal");
    assert_eq!(
        line.inputrc_diagnostics()[0].message,
        "$else found without matching $if"
    );
}

#[test]
fn input_meta_setting_reaches_terminal_before_raw_mode_entry() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(vec![b'\r'])]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set input-meta on").unwrap();

    line.read_line(Prompt::new("P>"), &mut ()).unwrap();

    assert_eq!(line.terminal.input_meta_on_raw_entry, [true]);
}

#[test]
fn inputrc_diagnostics_go_to_the_terminal_diagnostic_sink() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(vec![b'\r'])]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set bell-style no-such-style")
        .unwrap();
    line.read_line(Prompt::new("P>"), &mut ()).unwrap();

    let terminal = &line.terminal;
    assert!(
        terminal
            .diagnostics
            .contains("could not set value to `no-such-style'"),
        "{}",
        terminal.diagnostics
    );
    assert!(
        !terminal.out.contains("could not set value"),
        "{}",
        terminal.out
    );
}

#[test]
fn already_prompted_read_renders_prompt_after_screen_diagnostics() {
    let mut terminal = MemoryTerminal::with_events(Vec::new());
    terminal.diagnostics_on_screen = true;
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut line = Editor::new(config, terminal, History::new());
    line.load_inputrc_str("set bell-style no-such-style")
        .unwrap();
    let prompt = Prompt::new("host> ");
    line.terminal.out.push_str(prompt.visible());

    let read = line
        .start_read_line_already_prompted(prompt, &mut ())
        .unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"");
    drop(read);

    let diagnostic = line.terminal.out.find("readline:").unwrap();
    let prompt = line.terminal.out.rfind("host> ").unwrap();
    assert!(prompt > diagnostic, "{}", line.terminal.out);
    assert_eq!(line.terminal.moved_columns.last(), Some(&6));
}

#[test]
fn already_prompted_exact_width_prompt_does_not_assume_wrap() {
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut line = Editor::new(
        config,
        MemoryTerminal::with_events(Vec::new()),
        History::new(),
    );
    line.terminal.columns = 8;
    let prompt = Prompt::new("12345678");
    line.terminal.out.push_str(prompt.visible());

    let mut read = line
        .start_read_line_already_prompted(prompt, &mut ())
        .unwrap();
    assert_eq!(
        read.feed(TerminalEvent::Bytes(b"x".to_vec()), &mut ())
            .unwrap(),
        std::task::Poll::Pending
    );
    drop(read);

    assert!(
        line.terminal.moved_up.is_empty(),
        "{:?}",
        line.terminal.moved_up
    );
    assert_eq!(line.terminal.cleared_screen, 0);
}

#[test]
fn editor_with_builtin_terminal_remains_send() {
    fn assert_send<T: Send>() {}
    assert_send::<Editor<crate::Terminal>>();
}

#[cfg(unix)]
#[test]
fn editor_with_builtin_terminal_remains_sync_on_unix() {
    fn assert_sync<T: Sync>() {}
    assert_sync::<Editor<crate::Terminal>>();
}

#[test]
fn send_only_line_highlighter_preserves_editor_sync() {
    fn assert_sync<T: Sync>() {}
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut line = Editor::new(
        config,
        MemoryTerminal::with_events(Vec::new()),
        History::new(),
    );
    let calls = std::cell::Cell::new(0);
    line.set_line_highlighter(move |_, _| {
        calls.set(calls.get() + 1);
        Vec::new()
    });
    assert_sync::<Editor<MemoryTerminal>>();
}

#[test]
fn every_readline_command_is_in_typed_or_named_dispatch_table() {
    assert!(
        NAMED_READLINE_COMMAND_DISPATCH
            .binary_search(&"vi-set-register")
            .is_ok()
    );
    for command in crate::keymap::BIND_FUNCTION_NAMES {
        assert!(
            EditCommand::parse(command).is_some()
                || NAMED_READLINE_COMMAND_DISPATCH
                    .binary_search(command)
                    .is_ok(),
            "{command} must have an explicit dispatch classification"
        );
    }
}

#[test]
fn effective_prompt_width_uses_last_line_only() {
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.load_inputrc_str("set show-mode-in-prompt on").unwrap();
    line.variables_mut()
        .insert("emacs-mode-string".to_string(), "ab\ncde".to_string());

    // Multiline prompt: mode lines do not contribute to the last line.
    let state = EditorState::new(Prompt::new("12\n345"), None);
    let (text, width) = line.effective_prompt(&state);
    assert_eq!(text, "ab\ncde12\n345");
    assert_eq!(width, 3);

    // Single-line prompt: only the mode last line contributes.
    let state = EditorState::new(Prompt::new("XY"), None);
    let (_, width) = line.effective_prompt(&state);
    assert_eq!(width, 3 + 2);
}

#[test]
fn do_lowercase_version_self_binding_does_not_recurse() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(b"1".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"a\": do-lowercase-version\n\"1\": do-lowercase-version")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"".to_vec()));
    assert!(
        line.terminal.out.contains("\x07"),
        "self-binding without case difference must ding, got {:?}",
        line.terminal.out
    );
}

#[test]
fn do_lowercase_version_preserves_meta_prefix_for_unbound_lowercase() {
    // GNU `do-lowercase-version` runs the lowercase version of the full
    // key sequence: `ESC A` dispatches `ESC a`, not plain `a`. The default
    // map leaves `ESC a` unbound, so it dings and inserts nothing. The
    // pinned C-locale incremental-search fixture requires this prefix
    // preservation: converted `ESC C` must dispatch `ESC c`
    // (capitalize-word), not insert `c`.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x1b, b'A']),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"".to_vec()));
    assert!(
        line.terminal.out.contains("\x07"),
        "unbound lowercase Meta must ding, got {:?}",
        line.terminal.out
    );
}

#[test]
fn do_lowercase_version_dispatches_lowercase_meta_binding() {
    // `ESC C` must run `ESC c` (capitalize-word), not insert `c`. Typing
    // `hello`, moving to the start, then `ESC C` capitalizes to `Hello`;
    // prefix-dropping would yield `chello` and break C-locale meta
    // conversion in incremental search.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"hello".to_vec()),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(vec![0x1b, b'C']),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"Hello".to_vec()));
}

#[test]
fn resize_columns_change_recomputes_prompt_wrap() {
    let line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let output = "a".repeat(30);

    let mut narrow = EditorState::new(Prompt::new("> "), None);
    narrow.display.last_terminal_size = Some(TerminalSize {
        columns: 20,
        rows: 24,
    });
    let mut wide = EditorState::new(Prompt::new("> "), None);
    wide.display.last_terminal_size = Some(TerminalSize {
        columns: 80,
        rows: 24,
    });

    // Resize plumbing follows the latest size for both shrink and grow.
    assert_eq!(line.tracked_terminal_columns(&narrow), 20);
    assert_eq!(line.tracked_terminal_columns(&wide), 80);

    // Per-render measurement recomputes wrap from those columns, matching
    // unconditional recompute semantics without a cached newlines array.
    let (narrow_rows, _) =
        crate::width::measured_rows_for_output(&output, line.tracked_terminal_columns(&narrow));
    let (wide_rows, _) =
        crate::width::measured_rows_for_output(&output, line.tracked_terminal_columns(&wide));
    assert_eq!(narrow_rows, 1);
    assert_eq!(wide_rows, 0);
}

// Shared harness for the batched-read lifecycle tests below: feed `chunks`
// as one `Bytes` event each, accept the line, and return the accepted result
// plus terminal output (for bell-count assertions). Each table preserves the
// original cases' exact expected lines and assertion strength; the row name
// carries the original `batched_*` case.
fn batched_run(
    inputrc: Option<&str>,
    history: History,
    utf8_io: bool,
    bind_vi_register: bool,
    chunks: Vec<Vec<u8>>,
) -> (ReadlineResult, String) {
    let events = chunks.into_iter().map(TerminalEvent::Bytes).collect();
    let terminal = MemoryTerminal::with_events(events);
    let terminal = if utf8_io {
        terminal.with_utf8_byte_io()
    } else {
        terminal
    };
    let mut line = Editor::new(Config::default(), terminal, history);
    if let Some(text) = inputrc {
        line.load_inputrc_str(text).unwrap();
    }
    if bind_vi_register {
        line.keymap.bind(
            &crate::keymap::KeyMapName::ViCommand,
            crate::keymap::KeySequence::new(b"Q".to_vec()),
            crate::keymap::KeyBinding::NamedCommand("vi-set-register".to_string()),
        );
    }
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    (result, line.terminal.out.clone())
}

fn history_with_invalid_search_entry() -> History {
    let mut history = History::new();
    history.push_bytes(vec![0xFF]);
    history.push("A");
    history
}

fn history_with_search_pair() -> History {
    let mut history = History::new();
    history.push("A_first");
    history.push("A_second");
    history
}

fn history_with_search_pair_at_cursor() -> History {
    let mut history = history_with_search_pair();
    history.reset_cursor();
    history
}

#[test]
fn batched_plain_input_matches_fragmented_reads() {
    // Live batching may deliver several keys in one `Bytes` chunk; the
    // one-byte path saw them separately. Rows merge
    // `batched_numeric_continuation_matches_fragmented_reads` ("numeric") and
    // `batched_mixed_control_and_multibyte_matches_fragmented_reads` ("mixed").
    let cases = [
        (
            "numeric",
            false,
            vec![
                b"FOO BAR".to_vec(),
                vec![0x1b, b'-'],
                b"1".to_vec(),
                vec![0x1b, b'l'],
                b"\r".to_vec(),
            ],
            vec![
                b"FOO BAR".to_vec(),
                vec![0x1b, b'-', b'1', 0x1b, b'l'],
                b"\r".to_vec(),
            ],
            b"FOO bar".to_vec(),
        ),
        (
            "mixed",
            true,
            vec![
                b"a".to_vec(),
                vec![0x01],
                "é".as_bytes().to_vec(),
                b"\r".to_vec(),
            ],
            vec![
                [b"a".as_slice(), &[0x01], "é".as_bytes()].concat(),
                b"\r".to_vec(),
            ],
            "éa".as_bytes().to_vec(),
        ),
    ];
    for (case, utf8_io, fragmented, batched, expected) in cases {
        for (shape, chunks) in [("fragmented", fragmented), ("batched", batched)] {
            let (result, _) = batched_run(None, History::new(), utf8_io, false, chunks);
            assert_eq!(
                result,
                ReadlineResult::Line(expected.clone()),
                "{case}/{shape}: batched and fragmented input must agree"
            );
        }
    }
}

#[test]
fn batched_noop_universal_digits_match_fragmented_reads() {
    // The fast path handles a bare-digit run, while a single byte goes
    // through key lookup. Both shapes must insert the same repeated digit
    // after a universal-argument no-op.
    let cases: [(&str, &[&[u8]]); 3] = [
        ("single", &[b"\x1b3\x15", b"5", b"\x06X\r"]),
        (
            "split",
            &[b"\x1b", b"3", b"\x15", b"5", b"\x06", b"X", b"\r"],
        ),
        ("batched", &[b"\x1b3\x155\x06X\r"]),
    ];
    for (label, chunked) in cases {
        let events = chunked
            .iter()
            .map(|chunk| TerminalEvent::Bytes(chunk.to_vec()))
            .collect();
        let terminal = super::MemoryTerminal::with_events(events);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("\"\\C-u\": universal-argument")
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(b"555X".to_vec()),
            "{label}: batched and fragmented no-op digits must agree"
        );
    }
}

#[test]
fn batched_unbound_prefix_matches_fragmented_reads() {
    // A keymap miss rings once and drops the prefix whether the bytes arrive
    // together or one at a time; later text is kept. Rows merge
    // `batched_unbound_csi_prefix_matches_fragmented_reads` ("csi") and
    // `batched_unbound_ctrl_x_matches_fragmented_reads` ("ctrl-x").
    let cases = [
        (
            "csi",
            vec![
                b"abc".to_vec(),
                vec![0x1b],
                b"[".to_vec(),
                b"9".to_vec(),
                b"9~X".to_vec(),
                b"\r".to_vec(),
            ],
            vec![b"abc\x1b[99~X".to_vec(), b"\r".to_vec()],
            b"abc9~X".to_vec(),
        ),
        (
            "ctrl-x",
            vec![
                b"abc".to_vec(),
                vec![0x18],
                b"q".to_vec(),
                b"X".to_vec(),
                b"\r".to_vec(),
            ],
            vec![b"abc\x18qX".to_vec(), b"\r".to_vec()],
            b"abcX".to_vec(),
        ),
    ];
    for (case, fragmented, batched, expected) in cases {
        for (shape, chunks) in [("fragmented", fragmented), ("batched", batched)] {
            let (result, out) = batched_run(None, History::new(), false, false, chunks);
            assert_eq!(
                result,
                ReadlineResult::Line(expected.clone()),
                "{case}/{shape}: unbound prefix must keep later text"
            );
            assert_eq!(
                out.matches("\x07").count(),
                1,
                "{case}/{shape}: unbound prefix must ring once: {out:?}"
            );
        }
    }
}

#[test]
fn batched_invalid_multibyte_chunk_preserves_both_bytes() {
    // Pin-independent lock: a single `Bytes([0xFF, 0x41])` chunk through the
    // live dispatch preserves both bytes. Each byte is bound to `self-insert`
    // in the default map, so `longest_matching_prefix` splits the chunk and
    // the invalid-byte `insert_bytes` fallback keeps `0xFF`. The
    // `handle_unbound` `>= 0x80` filter is not reached for this chunk; the
    // same filter in search/replace accumulation still needs oracle review.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0xFF, 0x41]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ])
    .with_utf8_byte_io();
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(vec![0xFF, 0x41]),
        "batched invalid chunk must preserve both bytes via split self-insert"
    );
}

#[test]
fn batched_search_accumulation_matches_fragmented_reads() {
    // Search accumulation must treat a batched query chunk like split reads.
    // Rows merge
    // `batched_invalid_search_chunk_preserves_ascii_like_fragmented_reads`
    // ("invalid"),
    // `batched_invalid_non_incremental_search_chunk_matches_fragmented_reads`
    // ("non-incremental-invalid"),
    // `batched_search_control_matches_fragmented_reads` ("direction-toggle"),
    // and `batched_non_incremental_query_plus_enter_matches_fragmented_reads`
    // ("enter").
    let cases = [
        (
            "invalid",
            history_with_invalid_search_entry as fn() -> History,
            true,
            vec![vec![0x12], vec![0xFF], vec![b'A'], b"\r".to_vec()],
            vec![vec![0x12], vec![0xFF, b'A'], b"\r".to_vec()],
            b"".to_vec(),
        ),
        (
            "non-incremental-invalid",
            history_with_invalid_search_entry as fn() -> History,
            false,
            vec![
                vec![0x1b, b'p'],
                vec![0xFF],
                vec![b'A'],
                b"\r".to_vec(),
                b"\r".to_vec(),
            ],
            vec![
                vec![0x1b, b'p'],
                vec![0xFF, b'A'],
                b"\r".to_vec(),
                b"\r".to_vec(),
            ],
            b"".to_vec(),
        ),
        (
            "direction-toggle",
            history_with_search_pair as fn() -> History,
            false,
            vec![vec![0x12], vec![b'A'], vec![0x12], b"\r".to_vec()],
            vec![vec![0x12], vec![b'A', 0x12], b"\r".to_vec()],
            b"A_first".to_vec(),
        ),
        (
            "enter",
            history_with_search_pair_at_cursor as fn() -> History,
            false,
            vec![vec![0x1b, b'p'], vec![b'A'], b"\r".to_vec(), b"\r".to_vec()],
            vec![vec![0x1b, b'p'], vec![b'A', b'\r'], b"\r".to_vec()],
            b"A_second".to_vec(),
        ),
    ];
    for (case, make_history, utf8_io, fragmented, batched, expected) in cases {
        for (shape, chunks) in [("fragmented", fragmented), ("batched", batched)] {
            let (result, _) = batched_run(None, make_history(), utf8_io, false, chunks);
            assert_eq!(
                result,
                ReadlineResult::Line(expected.clone()),
                "{case}/{shape}: batched and fragmented search must agree"
            );
        }
    }
}

#[test]
fn valid_query_after_raw_history_match_keeps_the_match_on_accept() {
    let mut history = History::new();
    history.push_bytes(vec![0xff, b'a']);
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x12]),
        TerminalEvent::Bytes(b"ab\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, history);
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line(vec![0xff, b'a']),
        "an ASCII query that matched a raw-byte entry must keep that entry after a failed extension"
    );
    assert_eq!(line.terminal.out.matches('\x07').count(), 1);
}

#[test]
fn batched_display_changes_draw_like_split_reads() {
    // A key that changes the display without running a command, like the
    // query of a search or the target of the vi character search, redraws
    // at once, so a batch that carries such a key with the command
    // before it draws like the split reads. Rows also merge
    // `batched_search_query_draws_like_split_reads` ("incremental-query"),
    // whose drawings must additionally show the query text.
    fn run(inputrc: &str, events: Vec<Vec<u8>>) -> (String, Vec<u16>) {
        let terminal = super::MemoryTerminal::with_events(
            events.into_iter().map(TerminalEvent::Bytes).collect(),
        );
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        line.read_line(Prompt::new("> "), &mut ()).unwrap();
        (
            line.terminal.out.clone(),
            line.terminal.moved_columns.clone(),
        )
    }
    type Case = (
        &'static str,
        Option<&'static str>,
        Vec<Vec<u8>>,
        Vec<Vec<u8>>,
    );
    let cases: [Case; 4] = [
        // The incremental search query.
        (
            "",
            Some("reverse-i-search)`ab"),
            vec![vec![0x12], b"ab".to_vec(), vec![b'\r']],
            vec![b"\x12ab".to_vec(), vec![b'\r']],
        ),
        // The non-incremental search query.
        (
            "",
            None,
            vec![vec![0x1b, b'p'], b"ab".to_vec(), vec![b'\r'], vec![b'\r']],
            vec![b"\x1bpab".to_vec(), vec![b'\r'], vec![b'\r']],
        ),
        // The vi character search target.
        (
            "set editing-mode vi",
            None,
            vec![b"abc,def\x1b0f".to_vec(), vec![b','], vec![b'\r']],
            vec![b"abc,def\x1b0f,".to_vec(), vec![b'\r']],
        ),
        // The vi overwrite-mode replacement.
        (
            "set editing-mode vi",
            None,
            vec![b"abc\x1b0r".to_vec(), vec![b'X'], vec![b'\r']],
            vec![b"abc\x1b0rX".to_vec(), vec![b'\r']],
        ),
    ];
    for (inputrc, query, split, batched) in cases {
        let split_drawing = run(inputrc, split.clone());
        let batched_drawing = run(inputrc, batched.clone());
        if let Some(query) = query {
            assert!(
                split_drawing.0.contains(query),
                "the split reads must draw the query: {:?}",
                split_drawing.0
            );
            assert!(
                batched_drawing.0.contains(query),
                "the batched reads must draw the query: {:?}",
                batched_drawing.0
            );
        }
        assert_eq!(
            batched_drawing, split_drawing,
            "the batched drawing must match the split drawing for {split:?}"
        );
    }
}
#[test]
fn batched_vi_pending_unit_matches_fragmented_reads() {
    // A pending vi key consumes one unit (`r` replaces, `f` searches, `m`
    // marks, `Q` selects the Sushline register); trailing bytes are separate
    // input. Rows merge
    // `batched_vi_replace_remainder_matches_fragmented_reads` ("replace"),
    // `batched_vi_char_search_remainder_matches_fragmented_reads`
    // ("char-search"), `batched_vi_mark_remainder_matches_fragmented_reads`
    // ("mark"), `batched_vi_register_remainder_matches_fragmented_reads`
    // ("register"),
    // `batched_vi_pending_invalid_chunk_matches_fragmented_reads`
    // ("mark-invalid"),
    // `batched_vi_replace_invalid_chunk_matches_fragmented_reads`
    // ("replace-invalid"),
    // `batched_vi_char_search_invalid_chunk_matches_fragmented_reads`
    // ("char-search-invalid"), and
    // `batched_vi_register_invalid_chunk_matches_fragmented_reads`
    // ("register-invalid").
    const VI: &str = "set editing-mode vi";
    const VI_REGISTERS: &str = "set editing-mode vi\nset sushline-vi-registers on";
    let cases = [
        (
            "replace",
            VI,
            false,
            b"abc".to_vec(),
            b"r".to_vec(),
            vec![b"X".to_vec(), b"d".to_vec(), b"l".to_vec()],
            b"Xdl".to_vec(),
            b"bc".to_vec(),
        ),
        (
            "char-search",
            VI,
            false,
            b"abc,def".to_vec(),
            b"f".to_vec(),
            vec![b",".to_vec(), b"d".to_vec(), b"l".to_vec()],
            b",dl".to_vec(),
            b"abcdef".to_vec(),
        ),
        (
            "mark",
            VI,
            false,
            b"abc".to_vec(),
            b"m".to_vec(),
            vec![b"a".to_vec(), b"i".to_vec(), b"Z".to_vec()],
            b"aiZ".to_vec(),
            b"Zabc".to_vec(),
        ),
        (
            "register",
            VI_REGISTERS,
            true,
            b"abc".to_vec(),
            b"Q".to_vec(),
            vec![b"a".to_vec(), b"i".to_vec(), b"Z".to_vec()],
            b"aiZ".to_vec(),
            b"Zabc".to_vec(),
        ),
        (
            "mark-invalid",
            VI,
            false,
            b"abc".to_vec(),
            b"m".to_vec(),
            vec![vec![0xFF], b"i".to_vec(), b"Z".to_vec()],
            vec![0xFF, b'i', b'Z'],
            b"Zabc".to_vec(),
        ),
        (
            "replace-invalid",
            VI,
            false,
            b"abc".to_vec(),
            b"r".to_vec(),
            vec![vec![0xFF], b"d".to_vec(), b"l".to_vec()],
            vec![0xFF, b'd', b'l'],
            b"bc".to_vec(),
        ),
        (
            "char-search-invalid",
            VI,
            false,
            b"abc,def".to_vec(),
            b"f".to_vec(),
            vec![vec![0xFF], b"d".to_vec(), b"l".to_vec()],
            vec![0xFF, b'd', b'l'],
            b"bc,def".to_vec(),
        ),
        (
            "register-invalid",
            VI_REGISTERS,
            true,
            b"abc".to_vec(),
            b"Q".to_vec(),
            vec![vec![0xFF], b"i".to_vec(), b"Z".to_vec()],
            vec![0xFF, b'i', b'Z'],
            b"Zabc".to_vec(),
        ),
    ];
    for (case, inputrc, bind_register, initial, pending, rest_split, rest_batched, expected) in
        cases
    {
        let prefix = vec![initial, vec![0x1b], b"0".to_vec(), pending];
        let mut fragmented = prefix.clone();
        fragmented.extend(rest_split);
        fragmented.push(b"\r".to_vec());
        let mut batched = prefix;
        batched.push(rest_batched);
        batched.push(b"\r".to_vec());
        let (fragmented_result, _) = batched_run(
            Some(inputrc),
            History::new(),
            false,
            bind_register,
            fragmented,
        );
        assert_eq!(
            fragmented_result,
            ReadlineResult::Line(expected.clone()),
            "{case}: fragmented vi pending unit must accept the expected line"
        );
        let (batched_result, _) =
            batched_run(Some(inputrc), History::new(), false, bind_register, batched);
        assert_eq!(
            batched_result, fragmented_result,
            "{case}: batched and fragmented vi pending units must agree"
        );
    }
}

#[test]
fn vi_register_named_command_has_no_effect_when_extension_is_disabled() {
    let terminal = super::MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Bytes(b"0dw".to_vec()),
        TerminalEvent::Bytes(b"iDEF".to_vec()),
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Bytes(b"0dw".to_vec()),
        TerminalEvent::Bytes(b"Qa\x1bP\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    // Raw keymap insertion bypasses the bind API intentionally: execution
    // still must not activate a disabled implementation-specific command.
    line.keymap.bind(
        &crate::keymap::KeyMapName::ViCommand,
        crate::keymap::KeySequence::new(b"Q".to_vec()),
        crate::keymap::KeyBinding::NamedCommand("vi-set-register".to_string()),
    );
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"DEF".to_vec())
    );
}

#[test]
fn vi_register_extension_binds_from_inputrc_and_controls_kill_put() {
    let terminal = super::MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Bytes(b"0Qadw".to_vec()),
        TerminalEvent::Bytes(b"iDEF".to_vec()),
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Bytes(b"0dw".to_vec()),
        TerminalEvent::Bytes(b"QaP\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str(
        "set editing-mode vi\nset sushline-vi-registers on\nset keymap vi-command\n\"Q\": vi-set-register",
    )
    .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"abc".to_vec())
    );
}

#[test]
fn empty_vi_register_put_with_kill_ring_fallback_does_not_hang() {
    let terminal = super::MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Bytes(b"0xQzp\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str(
        "set editing-mode vi\nset sushline-vi-registers on\nset keymap vi-command\n\"Q\": vi-set-register",
    )
    .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"bac".to_vec())
    );
}

#[test]
fn vi_register_extension_runs_through_execute_named_command() {
    let terminal = super::MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Bytes(b"0Qvi-set-register\ra".to_vec()),
        TerminalEvent::Bytes(b"iZ\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str(
        "set editing-mode vi\nset sushline-vi-registers on\nset keymap vi-command\n\"Q\": execute-named-command",
    )
    .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"Zabc".to_vec())
    );
}

#[test]
fn batched_named_command_matches_fragmented_reads() {
    // Named-command text mixed with Enter or invalid bytes in one chunk must
    // behave like split reads. Rows merge
    // `batched_named_command_enter_matches_fragmented_reads` ("enter") and
    // `batched_named_command_invalid_chunk_matches_fragmented_reads`
    // ("invalid-query").
    const INPUTRC: &str = "\"\\C-o\": execute-named-command";
    let cases = [
        (
            "enter",
            vec![
                b"abc".to_vec(),
                vec![0x0f],
                b"beginning-of-line".to_vec(),
                b"\r".to_vec(),
                b"X".to_vec(),
                b"\r".to_vec(),
            ],
            vec![
                b"abc".to_vec(),
                vec![0x0f],
                b"beginning-of-line\r".to_vec(),
                b"X".to_vec(),
                b"\r".to_vec(),
            ],
            b"Xabc".to_vec(),
        ),
        (
            "invalid-query",
            vec![
                b"abc".to_vec(),
                vec![0x0f],
                vec![0xFF],
                b"beginning-of-line".to_vec(),
                b"\r".to_vec(),
                b"X".to_vec(),
                b"\r".to_vec(),
            ],
            vec![
                b"abc".to_vec(),
                vec![0x0f],
                {
                    let mut query = vec![0xFF];
                    query.extend_from_slice(b"beginning-of-line\r");
                    query
                },
                b"X".to_vec(),
                b"\r".to_vec(),
            ],
            b"abcX".to_vec(),
        ),
    ];
    for (case, fragmented, batched, expected) in cases {
        let (fragmented_result, _) =
            batched_run(Some(INPUTRC), History::new(), false, false, fragmented);
        assert_eq!(
            fragmented_result,
            ReadlineResult::Line(expected.clone()),
            "{case}: fragmented named command must accept the expected line"
        );
        let (batched_result, _) = batched_run(Some(INPUTRC), History::new(), false, false, batched);
        assert_eq!(
            batched_result, fragmented_result,
            "{case}: batched and fragmented named commands must agree"
        );
    }
}

#[test]
fn vi_search_again_steps_exclusively_past_matches_with_bell() {
    // Vi `/` lands on the newest match; each `n` must step exclusively to
    // the older match, and exhausting matches must bell and keep the line.
    fn run(events: Vec<TerminalEvent>) -> (ReadlineResult, String) {
        let terminal = super::MemoryTerminal::with_events(events);
        let mut history = History::new();
        history.push("alpha one");
        history.push("alpha two");
        history.push("gamma");
        history.reset_cursor();
        let mut line = Editor::new(Config::default(), terminal, history);
        line.load_inputrc_str("set editing-mode vi").unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        (result, line.terminal.out.clone())
    }
    // `n` steps from "alpha two" to "alpha one"; second `n` exhausts matches.
    // GNU vi `/` is non-incremental: the first Enter executes the query
    // (prompt `/alpha` hidden until then) and the final Enter accepts.
    let (result, out) = run(vec![
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Bytes(b"/".to_vec()),
        TerminalEvent::Bytes(b"alpha".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
        TerminalEvent::Bytes(b"n".to_vec()),
        TerminalEvent::Bytes(b"n".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    assert_eq!(result, ReadlineResult::Line(b"alpha one".to_vec()));
    assert!(
        out.contains("\x07"),
        "exhausted repeat must bell, got {out:?}"
    );
    // `N` flips to forward: from the newest alpha there is no newer match,
    // so it must bell and keep "alpha two".
    let (result, out) = run(vec![
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Bytes(b"/".to_vec()),
        TerminalEvent::Bytes(b"alpha".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
        TerminalEvent::Bytes(b"N".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    assert_eq!(result, ReadlineResult::Line(b"alpha two".to_vec()));
    assert!(
        out.contains("\x07"),
        "failed opposite repeat must bell, got {out:?}"
    );
    // No prior search must bell without changing the line.
    let terminal = super::MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Bytes(b"n".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"".to_vec()));
    assert!(
        line.terminal.out.contains("\x07"),
        "repeat without search must bell, got {:?}",
        line.terminal.out
    );
}

#[test]
fn incremental_no_match_bells_per_keystroke_without_extra_at_terminate() {
    // GNU emacs incremental search (patch 0 Bash 5.3 PTY oracle) rings
    // once per failing query extension: `C-r zzz` yields three bells.
    // Terminating that failed query (C-J) and accepting the line add no
    // extra bell, and the line stays the original.
    fn run(events: Vec<TerminalEvent>) -> (ReadlineResult, String) {
        let terminal = super::MemoryTerminal::with_events(events);
        let mut history = History::new();
        history.push("alpha one");
        history.push("alpha two");
        history.reset_cursor();
        let mut line = Editor::new(Config::default(), terminal, history);
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        (result, line.terminal.out.clone())
    }
    let (result, out) = run(vec![
        TerminalEvent::Bytes(b"draft".to_vec()),
        TerminalEvent::Bytes(vec![0x12]),
        TerminalEvent::Bytes(b"zzz".to_vec()),
        TerminalEvent::Bytes(b"\n".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    assert_eq!(result, ReadlineResult::Line(b"draft".to_vec()));
    assert_eq!(
        out.bytes().filter(|byte| *byte == b'\x07').count(),
        3,
        "each failing keystroke must bell once, got {out:?}"
    );
    // A matching query stays silent.
    let (result, out) = run(vec![
        TerminalEvent::Bytes(vec![0x12]),
        TerminalEvent::Bytes(b"alpha".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    assert_eq!(result, ReadlineResult::Line(b"alpha two".to_vec()));
    assert!(
        !out.contains("\x07"),
        "matching query must not bell, got {out:?}"
    );
    // A failed repeat toggle keeps the line and bells once.
    let (result, out) = run(vec![
        TerminalEvent::Bytes(vec![0x12]),
        TerminalEvent::Bytes(b"alpha".to_vec()),
        TerminalEvent::Bytes(vec![0x12]),
        TerminalEvent::Bytes(vec![0x12]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    assert_eq!(result, ReadlineResult::Line(b"alpha one".to_vec()));
    assert!(
        out.contains("\x07"),
        "exhausted repeat toggle must bell, got {out:?}"
    );
}

#[test]
fn vi_no_match_execute_bells_once_and_keeps_original() {
    // GNU vi `/` is non-incremental (patch 0 Bash 5.3 PTY oracle): the
    // query stays in the `/query` prompt until Enter executes, and a
    // failed or empty execute bells once while the line stays original.
    fn run(events: Vec<TerminalEvent>) -> (ReadlineResult, String) {
        let terminal = super::MemoryTerminal::with_events(events);
        let mut history = History::new();
        history.push("alpha one");
        history.push("alpha two");
        history.reset_cursor();
        let mut line = Editor::new(Config::default(), terminal, history);
        line.load_inputrc_str("set editing-mode vi").unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        (result, line.terminal.out.clone())
    }
    let (result, out) = run(vec![
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Bytes(b"/".to_vec()),
        TerminalEvent::Bytes(b"zzz".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    assert_eq!(result, ReadlineResult::Line(b"".to_vec()));
    assert_eq!(
        out.bytes().filter(|byte| *byte == b'\x07').count(),
        1,
        "vi no-match execute must bell exactly once, got {out:?}"
    );
    assert!(
        out.contains("/zzz"),
        "vi prompt must show `/zzz` while querying, got {out:?}"
    );
    // A matching vi query stays silent at execute.
    let (result, out) = run(vec![
        TerminalEvent::Bytes(vec![0x1b]),
        TerminalEvent::Bytes(b"/".to_vec()),
        TerminalEvent::Bytes(b"alpha".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    assert_eq!(result, ReadlineResult::Line(b"alpha two".to_vec()));
    assert!(
        !out.contains("\x07"),
        "vi matching execute must not bell, got {out:?}"
    );
    assert!(
        out.contains("/alpha"),
        "vi prompt must show `/alpha` while querying, got {out:?}"
    );
    // Emacs non-incremental search shows `:` while querying.
    let terminal = super::MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1bp".to_vec()),
        TerminalEvent::Bytes(b"alpha".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut history = History::new();
    history.push("alpha one");
    history.push("alpha two");
    history.reset_cursor();
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\ep\": non-incremental-reverse-search-history")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alpha two".to_vec()));
    assert!(
        line.terminal.out.contains(":alpha"),
        "emacs non-incremental prompt must show `:alpha`, got {:?}",
        line.terminal.out
    );
}

#[test]
fn setup_failure_after_raw_entry_still_restores_terminal_mode() {
    #[derive(Default)]
    struct FailingSetupTerminal {
        fail_meta: bool,
        fail_keypad: bool,
        fail_write: bool,
        fail_flush: bool,
        raw: bool,
        restores: usize,
    }

    impl crate::terminal::TerminalIo for FailingSetupTerminal {
        fn enter_raw_mode(&mut self) -> std::io::Result<()> {
            self.raw = true;
            Ok(())
        }
        fn restore_mode(&mut self) -> std::io::Result<()> {
            self.restores += 1;
            self.raw = false;
            Ok(())
        }
        fn read_event(
            &mut self,
            _: Option<std::time::Duration>,
        ) -> std::io::Result<crate::terminal::TerminalEvent> {
            Ok(crate::terminal::TerminalEvent::Timeout)
        }
        fn write(&mut self, _: &str) -> std::io::Result<()> {
            if self.fail_write {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "injected write failure",
                ));
            }
            Ok(())
        }
        fn write_bytes(&mut self, _: &[u8]) -> std::io::Result<()> {
            if self.fail_write {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "injected write failure",
                ));
            }
            Ok(())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            if self.fail_flush {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "injected flush failure",
                ));
            }
            Ok(())
        }
        fn size(&self) -> std::io::Result<crate::terminal::TerminalSize> {
            Ok(crate::terminal::TerminalSize {
                columns: 80,
                rows: 24,
            })
        }
        fn clear_after_cursor(&mut self) -> std::io::Result<()> {
            Ok(())
        }
        fn move_to_column(&mut self, _: u16) -> std::io::Result<()> {
            Ok(())
        }
        fn set_meta_key_enabled(&mut self, _: bool) -> std::io::Result<()> {
            if self.fail_meta {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "injected meta failure",
                ));
            }
            Ok(())
        }
        fn set_application_keypad_enabled(&mut self, _: bool) -> std::io::Result<()> {
            if self.fail_keypad {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "injected keypad failure",
                ));
            }
            Ok(())
        }
    }

    // Each post-entry setup operation fails while raw mode was entered;
    // cleanup must still restore the terminal and the setup error survives.
    for (name, make_terminal) in [
        (
            "meta",
            (|t: &mut FailingSetupTerminal| t.fail_meta = true) as fn(&mut FailingSetupTerminal),
        ),
        (
            "keypad",
            (|t: &mut FailingSetupTerminal| t.fail_keypad = true) as fn(&mut FailingSetupTerminal),
        ),
        (
            "write",
            (|t: &mut FailingSetupTerminal| t.fail_write = true) as fn(&mut FailingSetupTerminal),
        ),
        (
            "flush",
            (|t: &mut FailingSetupTerminal| t.fail_flush = true) as fn(&mut FailingSetupTerminal),
        ),
    ] {
        let mut terminal = FailingSetupTerminal::default();
        make_terminal(&mut terminal);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        // Keep this failure-path test independent of TERM-sensitive defaults:
        // keypad failure requires an explicit on override, and bracketed paste
        // exercises setup writes for the write/flush cases.
        let inputrc = if name == "keypad" {
            "set enable-keypad on\nset enable-bracketed-paste on"
        } else {
            "set enable-bracketed-paste on"
        };
        line.load_inputrc_str(inputrc).unwrap();
        assert!(
            line.flag(crate::variables::BoolVariable::EnableBracketedPaste),
            "{name}: bracketed paste must be on for write/flush coverage"
        );
        if name == "keypad" {
            assert!(line.flag(crate::variables::BoolVariable::EnableKeypad));
        }
        let err = match line.read_line(Prompt::new("> "), &mut ()) {
            Ok(_) => panic!("{name}: setup failure must error"),
            Err(err) => err,
        };
        assert_eq!(
            err.to_string(),
            "injected ".to_string() + name + " failure",
            "{name}: original setup error must survive cleanup"
        );
        assert!(
            !line.terminal.raw,
            "{name}: raw mode must be restored after setup failure"
        );
        assert_eq!(
            line.terminal.restores, 1,
            "{name}: restore must run once after setup failure"
        );
    }
}

#[test]
fn positive_digit_overflow_resets_without_panic() {
    // A numeric argument may not exceed 1000000, as measured on GNU
    // The host's Readline 8.3: ESC + 13 nines fills the argument with six nines, the
    // seventh exceeds the limit and resets the argument with a bell so no
    // huge repeat executes, and the six digits that follow the reset are
    // ordinary input, as they are on GNU. The editor dispatches the input
    // one byte at a time, like GNU Readline's per-character reads.
    let terminal = super::MemoryTerminal::with_events(vec![crate::terminal::TerminalEvent::Bytes(
        b"\x1b9999999999999\x01\r".to_vec(),
    )]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ());
    assert_eq!(
        result.unwrap(),
        ReadlineResult::Line(b"999999".to_vec()),
        "overflowing positive arg must not panic and must accept"
    );
    assert!(
        line.terminal.out.contains("\x07"),
        "overflow must bell, got {:?}",
        line.terminal.out
    );
}

#[test]
fn negative_digit_overflow_resets_without_panic() {
    // The negative argument has the same limit: the magnitude may not
    // exceed 1000000, so the same reset policy applies, and the digits
    // that follow the reset are ordinary input, as they are on GNU.
    let terminal = super::MemoryTerminal::with_events(vec![crate::terminal::TerminalEvent::Bytes(
        b"\x1b-9999999999999\x01\r".to_vec(),
    )]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ());
    assert_eq!(
        result.unwrap(),
        ReadlineResult::Line(b"999999".to_vec()),
        "overflowing negative arg must not panic and must accept"
    );
    assert!(
        line.terminal.out.contains("\x07"),
        "negative overflow must bell, got {:?}",
        line.terminal.out
    );
}

#[test]
fn numeric_argument_accepts_the_limit_and_resets_above_it() {
    // The limit is the magnitude 1000000, as measured on the Bash 5.3 host,
    // the argument of 1000000 is accepted without a bell, and the argument
    // of 10000001 exceeds the limit, so the bell rings and the argument is
    // reset. The digits of the argument are consumed either way, so the
    // accepted line is empty.
    let terminal = super::MemoryTerminal::with_events(vec![crate::terminal::TerminalEvent::Bytes(
        b"\x1b1000000\r".to_vec(),
    )]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ());
    assert_eq!(
        result.unwrap(),
        ReadlineResult::Line(Vec::new()),
        "the argument at the limit must be accepted"
    );
    assert!(
        !line.terminal.out.contains("\x07"),
        "the argument at the limit must not bell, got {:?}",
        line.terminal.out
    );

    let terminal = super::MemoryTerminal::with_events(vec![crate::terminal::TerminalEvent::Bytes(
        b"\x1b10000001\r".to_vec(),
    )]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ());
    assert_eq!(
        result.unwrap(),
        ReadlineResult::Line(Vec::new()),
        "the argument above the limit must be consumed with the argument"
    );
    assert!(
        line.terminal.out.contains("\x07"),
        "the argument above the limit must bell, got {:?}",
        line.terminal.out
    );
}

#[test]
fn repeated_universal_argument_overflow_resets_without_panic() {
    // The universal argument obeys the same limit as the digit argument:
    // 4^9 is 262144 and 4^10 is 1048576, which exceeds 1000000, so the
    // tenth universal argument must reset with a bell instead of panicking
    // (debug) or wrapping to 0 (release). With reset the following `a`
    // inserts once; wrap would insert zero.
    let mut events = Vec::new();
    for _ in 0..10 {
        events.push(crate::terminal::TerminalEvent::Bytes(vec![0x15]));
    }
    events.push(crate::terminal::TerminalEvent::Bytes(b"a".to_vec()));
    events.push(crate::terminal::TerminalEvent::Bytes(b"\r".to_vec()));
    let terminal = super::MemoryTerminal::with_events(events);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-u\": universal-argument")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ());
    assert_eq!(
        result.unwrap(),
        ReadlineResult::Line(b"a".to_vec()),
        "universal overflow must reset to no-arg, not wrap to zero"
    );
    assert!(
        line.terminal.out.contains("\x07"),
        "universal overflow must bell, got {:?}",
        line.terminal.out
    );
}

#[test]
fn lone_bracketed_paste_end_dispatches_when_fragmented() {
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.load_inputrc_str("set enable-bracketed-paste off")
        .unwrap();
    let mut state = EditorState::new(Prompt::new("> "), None);
    let marker = b"\x1b[201~";
    for (index, byte) in marker.iter().enumerate() {
        let outcome = line.handle_bytes(&mut state, &[*byte], &mut ()).unwrap();
        assert!(matches!(outcome, EditorOutcome::Continue));
        if index + 1 < marker.len() {
            assert!(state.buffer.as_bytes().is_empty());
            assert!(!line.terminal().out.contains('\x07'));
        }
    }
    // Do not wait for another byte (or a key-sequence timeout) to complete
    // an otherwise-unbound marker.
    assert!(state.input.pending_key.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"~");
    assert_eq!(line.terminal().out.matches('\x07').count(), 1);
    let outcome = line.handle_bytes(&mut state, b"abc\r", &mut ()).unwrap();
    assert!(matches!(outcome, EditorOutcome::Accepted(bytes) if bytes == b"~abc"));
}

#[test]
fn lone_bracketed_paste_end_respects_keymap_and_chunk_boundaries() {
    let keys = b"\x1b[201~abc\r";
    for (inputrc, expected, bells) in [
        ("", b"~abc".as_slice(), 1),
        ("set enable-bracketed-paste off", b"~abc", 1),
        ("\"\\e[201~\": \"X\"", b"Xabc", 0),
        ("\"\\e[201\": \"X\"", b"X~abc", 0),
        ("\"\\e[201~a\": \"X\"", b"Xbc", 0),
        ("\"\\e[201~z\": \"X\"", b"~abc", 1),
        ("\"~\": \"X\"", b"Xabc", 1),
    ] {
        // Batched, every two-chunk split, and entirely bytewise reads.
        let mut chunks = vec![vec![keys.as_slice()]];
        chunks.extend((1..keys.len()).map(|split| vec![&keys[..split], &keys[split..]]));
        chunks.push(keys.chunks(1).collect());
        for chunks in chunks {
            let terminal = MemoryTerminal::with_events(
                chunks
                    .iter()
                    .map(|chunk| TerminalEvent::Bytes(chunk.to_vec()))
                    .collect(),
            );
            let mut line = Editor::new(Config::default(), terminal, History::new());
            line.load_inputrc_str(inputrc).unwrap();
            let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
            assert_eq!(
                result,
                ReadlineResult::Line(expected.to_vec()),
                "inputrc={inputrc:?}, chunks={chunks:?}"
            );
            assert_eq!(
                line.terminal().out.matches('\x07').count(),
                bells,
                "inputrc={inputrc:?}, chunks={chunks:?}"
            );
        }
    }
}

#[test]
fn empty_bracketed_paste_sets_mark_at_point_for_frame_and_eof() {
    let mut editor = Editor::new(Config::default(), MemoryTerminal::default(), History::new());

    let mut framed = EditorState::new(Prompt::new("> "), Some(b"abc".to_vec()));
    let point = framed.buffer.point();
    framed.mark = Some(1);
    framed.paste.bracketed_paste = true;
    framed.paste.bracketed_paste_start = Some(point);
    editor
        .handle_bytes(&mut framed, b"\x1b[201~", &mut ())
        .unwrap();
    assert_eq!(framed.mark, Some(point));
    assert!(!framed.paste.bracketed_paste);

    let mut eof = EditorState::new(Prompt::new("> "), Some(b"abc".to_vec()));
    let point = eof.buffer.point();
    eof.mark = Some(1);
    eof.paste.bracketed_paste = true;
    eof.paste.bracketed_paste_start = Some(point);
    editor.finish_bracketed_paste(&mut eof);
    assert_eq!(eof.mark, Some(point));
    assert!(!eof.paste.bracketed_paste);
}

#[test]
fn bracketed_paste_start_is_recognized_when_fragmented_bytewise() {
    let mut editor = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let mut state = EditorState::new(Prompt::new("> "), Some(b"prefix".to_vec()));
    let mark = state.buffer.point();
    let start = b"\x1b[200~";

    for (index, byte) in start.iter().enumerate() {
        assert!(matches!(
            editor.handle_bytes(&mut state, &[*byte], &mut ()).unwrap(),
            EditorOutcome::Continue
        ));
        assert_eq!(state.buffer.as_bytes(), b"prefix");
        if index + 1 < start.len() {
            assert!(!state.paste.bracketed_paste);
            assert!(state.paste.bracketed_paste_pending.is_empty());
            assert_eq!(state.input.pending_key.as_slice(), &start[..=index]);
        }
    }
    assert!(state.paste.bracketed_paste);
    assert_eq!(state.paste.bracketed_paste_start, Some(mark));
    assert!(state.input.pending_key.is_empty());

    editor.handle_bytes(&mut state, b"abc", &mut ()).unwrap();
    assert!(state.paste.bracketed_paste);
    assert_eq!(state.paste.bracketed_paste_pending, b"abc");
    assert_eq!(state.buffer.as_bytes(), b"prefix");

    editor
        .handle_bytes(&mut state, b"\x1b[201~", &mut ())
        .unwrap();
    assert!(!state.paste.bracketed_paste);
    assert_eq!(state.buffer.as_bytes(), b"prefixabc");
    assert_eq!(state.mark, Some(mark));
}

#[test]
fn bracketed_paste_normalizes_cr_to_lf_in_complete_and_eof_payloads() {
    let mut editor = Editor::new(Config::default(), MemoryTerminal::default(), History::new());

    let mut complete = EditorState::new(Prompt::new("> "), Some(b"prefix".to_vec()));
    editor
        .handle_bytes(&mut complete, b"\x1b[200~", &mut ())
        .unwrap();
    editor
        .handle_bytes(&mut complete, b"a\rb", &mut ())
        .unwrap();
    assert_eq!(complete.buffer.as_bytes(), b"prefix");
    assert_eq!(complete.paste.bracketed_paste_pending, b"a\nb");
    editor
        .handle_bytes(&mut complete, b"\x1b[201~", &mut ())
        .unwrap();
    assert_eq!(complete.buffer.as_bytes(), b"prefixa\nb");

    let mut eof = EditorState::new(Prompt::new("> "), None);
    editor
        .handle_bytes(&mut eof, b"\x1b[200~", &mut ())
        .unwrap();
    editor.handle_bytes(&mut eof, b"a\rb", &mut ()).unwrap();
    editor.finish_bracketed_paste(&mut eof);
    assert_eq!(eof.buffer.as_bytes(), b"a\nb");
}

#[test]
fn bracketed_paste_leaves_trailing_cr_outside_the_payload() {
    // The custom CR binding must run after the paste marker, not be normalized.
    let mut editor = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    editor
        .load_inputrc_str(
            "set enable-bracketed-paste on\nset bind-tty-special-chars off\n\"\\C-m\": self-insert",
        )
        .unwrap();
    let mut state = EditorState::new(Prompt::new("> "), None);
    editor
        .handle_bytes(&mut state, b"\x1b[200~", &mut ())
        .unwrap();

    assert!(matches!(
        editor
            .handle_bytes(&mut state, b"a\x1b[201~\r", &mut ())
            .unwrap(),
        EditorOutcome::Continue
    ));
    assert_eq!(state.buffer.as_bytes(), b"a\r");
}

#[test]
fn incomplete_bracketed_paste_flushes_before_propagating_read_error() {
    let terminal = MemoryTerminal::with_events_then_error(
        vec![
            TerminalEvent::Bytes(b"\x1b[200~".to_vec()),
            TerminalEvent::Bytes(b"partial\x1b[201".to_vec()),
        ],
        std::io::Error::from_raw_os_error(libc::EIO),
    );
    let mut editor = Editor::new(Config::default(), terminal, History::new());
    editor
        .load_inputrc_str("set enable-bracketed-paste on")
        .unwrap();

    let result = editor.read_line(Prompt::new("> "), &mut ());

    match result {
        Err(ReadlineError::Io(error)) => assert_eq!(error.raw_os_error(), Some(libc::EIO)),
        other => panic!("expected EIO, got {other:?}"),
    }
    assert!(
        editor.terminal().out.contains("partial") && editor.terminal().out.contains("201"),
        "pending paste and its partial end marker were not redisplayed before the I/O error: {:?}",
        editor.terminal().out
    );
}

#[test]
fn bracketed_paste_buffers_partial_data_until_the_split_terminator_completes() {
    let mut editor = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let mut state = EditorState::new(Prompt::new("> "), Some(b"prefix".to_vec()));
    editor
        .handle_bytes(&mut state, b"\x1b[200~", &mut ())
        .unwrap();
    let chunks = [
        b"abcdefgh".as_slice(),
        b"ijklmnop",
        b"\x1b",
        b"[",
        b"2",
        b"0",
        b"1",
    ];
    let mut pending = Vec::new();
    for chunk in chunks {
        pending.extend_from_slice(chunk);
        assert!(matches!(
            editor.handle_bytes(&mut state, chunk, &mut ()).unwrap(),
            EditorOutcome::Continue
        ));
        editor.render(&mut state).unwrap();
        assert!(state.paste.bracketed_paste);
        assert_eq!(state.buffer.as_bytes(), b"prefix");
        assert_eq!(state.paste.bracketed_paste_pending, pending);
        assert!(!editor.terminal().out.contains("abc"));
        assert!(!editor.terminal().out.contains("ijklmnop"));
    }
    editor.handle_bytes(&mut state, b"~", &mut ()).unwrap();
    editor.render(&mut state).unwrap();
    assert!(!state.paste.bracketed_paste);
    assert!(state.paste.bracketed_paste_pending.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"prefixabcdefghijklmnop");
    assert!(editor.terminal().out.contains("abcdefghijklmnop"));
    assert!(matches!(
        editor.handle_bytes(&mut state, b"\r", &mut ()).unwrap(),
        EditorOutcome::Accepted(line) if line == b"prefixabcdefghijklmnop"
    ));
}

#[test]
fn bracketed_paste_normalizes_cr_while_preserving_truncated_end_prefix() {
    let mut editor = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    let mut state = EditorState::new(Prompt::new("> "), None);
    for chunk in [b"\x1b[200~abc\x1b[201".as_slice(), b"\r", b"~"] {
        assert!(matches!(
            editor.handle_bytes(&mut state, chunk, &mut ()).unwrap(),
            EditorOutcome::Continue
        ));
        editor.render(&mut state).unwrap();
        assert!(state.paste.bracketed_paste);
        assert!(state.buffer.as_bytes().is_empty());
        assert!(!editor.terminal().out.contains("abc"));
    }
    assert_eq!(state.paste.bracketed_paste_pending, b"abc\x1b[201\n~");
    editor
        .handle_bytes(&mut state, b"\x1b[201~", &mut ())
        .unwrap();
    assert!(!state.paste.bracketed_paste);
    assert_eq!(state.buffer.as_bytes(), b"abc\x1b[201\n~");
}

fn read_line_bytes_with_inputrc(input: &[u8], inputrc: &str, utf8_byte_io: bool) -> Vec<u8> {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(input.to_vec())]);
    let terminal = if utf8_byte_io {
        terminal.with_utf8_byte_io()
    } else {
        terminal
    };
    let mut line = Editor::new(Config::default(), terminal, History::new());
    if !inputrc.is_empty() {
        line.load_inputrc_str(inputrc).unwrap();
    }
    match line.read_line(Prompt::new("> "), &mut ()).unwrap() {
        ReadlineResult::Line(bytes) => bytes,
        other => panic!("expected accepted line, got {other:?}"),
    }
}

#[test]
fn character_motion_with_byte_oriented_on_steps_single_bytes() {
    // Byte-oriented motion steps UTF-8 constituent bytes: 中 is e4 b8 ad,
    // x is 78, Y is 59. Two backward bytes from the end rest at 2, so Y
    // lands inside the sequence; two forward bytes from the start rest at
    // the same offset. Both directions yield e4 b8 59 ad 78.
    let backward = "中x\x02\x02Y\r".as_bytes();
    assert_eq!(
        read_line_bytes_with_inputrc(backward, "set byte-oriented on", true),
        vec![0xe4, 0xb8, 0x59, 0xad, 0x78]
    );
    let forward = "中x\x01\x06\x06Y\r".as_bytes();
    assert_eq!(
        read_line_bytes_with_inputrc(forward, "set byte-oriented on", true),
        vec![0xe4, 0xb8, 0x59, 0xad, 0x78]
    );
}

#[test]
fn character_motion_in_utf8_without_byte_oriented_preserves_current_motion() {
    // UTF-8 `byte-oriented off` keeps the current character motion for this fixture: two backward steps
    // from the end reach the start (Y中x) and two forward steps from the
    // start reach the end (中xY). This is the retained behavior when the
    // locale is UTF-8; the C-locale bytewise case is covered by the PTY
    // oracle with `LC_ALL=C` in the child process.
    let probe = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    if !probe.variables.utf8_locale() {
        return;
    }
    let backward = "中x\x02\x02Y\r".as_bytes();
    assert_eq!(
        read_line_bytes_with_inputrc(backward, "set byte-oriented off", false),
        vec![0x59, 0xe4, 0xb8, 0xad, 0x78]
    );
    let forward = "中x\x01\x06\x06Y\r".as_bytes();
    assert_eq!(
        read_line_bytes_with_inputrc(forward, "set byte-oriented off", false),
        vec![0xe4, 0xb8, 0xad, 0x78, 0x59]
    );
}

#[test]
fn explicit_emacs_submaps_dispatch_across_input_chunk_boundaries() {
    for (map, prefix) in [("emacs-meta", 0x1b), ("emacs-ctlx", 0x18)] {
        let keys = [prefix, 0x18, b'a', b'\r'];
        for chunk_size in [1, 2, keys.len()] {
            let terminal = MemoryTerminal::with_events(
                keys.chunks(chunk_size)
                    .map(|bytes| TerminalEvent::Bytes(bytes.to_vec()))
                    .collect(),
            );
            let mut line = Editor::new(Config::default(), terminal, History::new());
            line.load_inputrc_str(&format!("set keymap {map}\n\"\\C-xa\": \"NESTED\"\n\"\\C-x\": \"FALLBACK\"\nset keymap emacs")).unwrap();
            assert_eq!(
                line.read_line(Prompt::new("P>"), &mut ()).unwrap(),
                ReadlineResult::Line(b"NESTED".to_vec()),
                "{map}, chunk size {chunk_size}"
            );
        }
    }
}

#[test]
fn emacs_submap_user_identity_protects_terminal_refreshes() {
    for (map, prefix) in [(KeyMapName::EmacsMeta, 0x1b), (KeyMapName::EmacsCtlx, 0x18)] {
        for remove in [false, true] {
            let terminal = MemoryTerminal {
                tty_special: vec![(prefix, "delete-char")],
                ..Default::default()
            };
            let mut line = Editor::new(Config::default(), terminal, History::new());
            let key = crate::keymap::KeySequence::new(vec![]);
            let binding = KeyBinding::Macro(b"USER".to_vec());
            line.keymap.bind_user(&map, key.clone(), binding.clone());
            if remove {
                line.keymap.unbind_key(&map, &key);
            }
            line.bind_tty_special_chars();
            assert_eq!(
                line.keymap.lookup(&KeyMapName::Emacs, &[prefix]),
                if remove { None } else { Some(&binding) }
            );
        }
    }
}

#[test]
fn named_digit_argument_with_an_empty_key_does_not_panic() {
    // Executing the command reader by name does not supply an invoking key.
    let terminal = super::MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1bxexecute-named-command\rdigit-argument\r".to_vec()),
        TerminalEvent::Bytes(b"X\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    assert!(matches!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(line) if line == b"X"
    ));
}

#[test]
fn fragmented_utf8_search_prefix_keeps_the_following_byte() {
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.variables.use_utf8_io_defaults();
    let mut state = EditorState::new(Prompt::new("> "), None);

    for chunk in [&b"\x12"[..], &b"\xc3"[..], &b"a"[..]] {
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, chunk, &mut ())
            .unwrap();
        assert!(matches!(outcome, EditorOutcome::Continue));
        assert!(remainder.is_empty());
    }

    let search = state
        .search
        .reverse_search
        .as_ref()
        .expect("the query is still active");
    assert_eq!(search.query, b"\xc3a");
    assert!(state.input.pending_char_bytes.is_empty());
}

#[test]
fn fragmented_utf8_search_prefix_keeps_a_following_control_byte() {
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.variables.use_utf8_io_defaults();
    let mut state = EditorState::new(Prompt::new("> "), None);

    for chunk in [&b"\x12"[..], &b"\xc3"[..], &b"\x0d"[..]] {
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, chunk, &mut ())
            .unwrap();
        assert!(matches!(outcome, EditorOutcome::Continue));
        assert!(remainder.is_empty());
    }

    let search = state
        .search
        .reverse_search
        .as_ref()
        .expect("the query is still active");
    assert_eq!(search.query, b"\xc3\r");
    assert!(state.input.pending_char_bytes.is_empty());
}

#[test]
fn fragmented_utf8_search_prefix_does_not_swallow_abort() {
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.variables.use_utf8_io_defaults();
    let mut state = EditorState::new(Prompt::new("> "), None);

    for chunk in [&b"\x12"[..], &b"\xc3"[..], &b"\x07"[..]] {
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, chunk, &mut ())
            .unwrap();
        assert!(matches!(outcome, EditorOutcome::Continue));
        assert!(remainder.is_empty());
    }

    assert!(state.search.reverse_search.is_none());
    assert!(state.input.pending_char_bytes.is_empty());
}

#[test]
fn batched_utf8_search_prefix_keeps_the_invalidating_byte() {
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.variables.use_utf8_io_defaults();
    let mut state = EditorState::new(Prompt::new("> "), None);

    for chunk in [&b"\x12"[..], &b"\xc3"[..], &b"\xc3a"[..]] {
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, chunk, &mut ())
            .unwrap();
        assert!(matches!(outcome, EditorOutcome::Continue));
        assert!(remainder.is_empty());
    }

    let search = state
        .search
        .reverse_search
        .as_ref()
        .expect("the query is still active");
    assert_eq!(search.query, b"\xc3\xc3a");
    assert!(state.input.pending_char_bytes.is_empty());
}

#[test]
fn three_byte_utf8_search_prefix_keeps_the_invalidating_byte() {
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.variables.use_utf8_io_defaults();
    let mut state = EditorState::new(Prompt::new("> "), None);

    for chunk in [&b"\x12"[..], &b"\xe2\x82"[..], &b"a"[..]] {
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, chunk, &mut ())
            .unwrap();
        assert!(matches!(outcome, EditorOutcome::Continue));
        assert!(remainder.is_empty());
    }

    let search = state
        .search
        .reverse_search
        .as_ref()
        .expect("the query is still active");
    assert_eq!(search.query, b"\xe2\x82a");
    assert!(state.input.pending_char_bytes.is_empty());
}

#[test]
fn invalid_utf8_search_prefix_preserves_query_editing_commands() {
    fn stale_history() -> History {
        let mut history = History::new();
        history.push("alpha");
        history.push("alphabet");
        history.reset_cursor();
        history
    }
    fn bell_count(line: &Editor<MemoryTerminal>) -> usize {
        line.terminal
            .out
            .bytes()
            .filter(|byte| *byte == b'\x07')
            .count()
    }
    // An empty prior query stays active: Ctrl-A keeps the stale byte while
    // Ctrl-W and Ctrl-Y discard it. With no match they ring twice on the
    // measured Readline 8.3 host.
    for (byte, expected_query, expected_bells) in [
        (0x01, vec![0xc3], None),
        (0x17, Vec::new(), Some(2)),
        (0x19, Vec::new(), Some(2)),
    ] {
        let mut line = Editor::new(
            Config::default(),
            MemoryTerminal::default(),
            stale_history(),
        );
        line.variables.use_utf8_io_defaults();
        let mut state = EditorState::new(Prompt::new("> "), None);

        for chunk in [&b"\x12"[..], &b"\xc3"[..], &[byte][..]] {
            let (outcome, remainder, _) = line
                .dispatch_input_bytes(&mut state, chunk, &mut ())
                .unwrap();
            assert!(matches!(outcome, EditorOutcome::Continue));
            assert!(remainder.is_empty());
        }

        let search = state
            .search
            .reverse_search
            .as_ref()
            .expect("query editing keeps the search active");
        assert_eq!(
            search.query, expected_query,
            "byte 0x{byte:02x} with an empty prior query"
        );
        assert!(state.input.pending_char_bytes.is_empty());
        if let Some(expected) = expected_bells {
            assert_eq!(
                bell_count(&line),
                expected,
                "byte 0x{byte:02x} with an empty prior query must ring {expected} time(s)"
            );
        }
    }
    // A prior matching query keeps its text: Ctrl-A appends the stale byte
    // while Ctrl-W and Ctrl-Y drop it and keep `a`. The selected `a` in
    // `alphabet` is interior, so GNU stays silent for Ctrl-W/Ctrl-Y.
    for (byte, expected_query, expected_bells) in [
        (0x01, b"a\xc3".to_vec(), None),
        (0x17, b"a".to_vec(), Some(0)),
        (0x19, b"a".to_vec(), Some(0)),
    ] {
        let mut line = Editor::new(
            Config::default(),
            MemoryTerminal::default(),
            stale_history(),
        );
        line.variables.use_utf8_io_defaults();
        let mut state = EditorState::new(Prompt::new("> "), None);

        for chunk in [&b"\x12"[..], &b"a"[..], &b"\xc3"[..], &[byte][..]] {
            let (outcome, remainder, _) = line
                .dispatch_input_bytes(&mut state, chunk, &mut ())
                .unwrap();
            assert!(matches!(outcome, EditorOutcome::Continue));
            assert!(remainder.is_empty());
        }

        let search = state
            .search
            .reverse_search
            .as_ref()
            .expect("query editing keeps the search active");
        assert_eq!(
            search.query, expected_query,
            "byte 0x{byte:02x} with prior query `a`"
        );
        assert!(state.input.pending_char_bytes.is_empty());
        if let Some(expected) = expected_bells {
            assert_eq!(
                bell_count(&line),
                expected,
                "byte 0x{byte:02x} with prior query `a` must ring {expected} time(s)"
            );
        }
    }
    // A selected match ending at the line's end rings once on the measured
    // host, unlike the interior match above.
    for byte in [0x17, 0x19] {
        let mut history = History::new();
        history.push("alpha");
        history.reset_cursor();
        let mut line = Editor::new(Config::default(), MemoryTerminal::default(), history);
        line.variables.use_utf8_io_defaults();
        let mut state = EditorState::new(Prompt::new("> "), None);

        for chunk in [&b"\x12"[..], &b"a"[..], &b"\xc3"[..], &[byte][..]] {
            let (outcome, remainder, _) = line
                .dispatch_input_bytes(&mut state, chunk, &mut ())
                .unwrap();
            assert!(matches!(outcome, EditorOutcome::Continue));
            assert!(remainder.is_empty());
        }

        let search = state
            .search
            .reverse_search
            .as_ref()
            .expect("query editing keeps the search active");
        assert_eq!(search.query, b"a".to_vec(), "byte 0x{byte:02x}");
        assert_eq!(
            bell_count(&line),
            1,
            "byte 0x{byte:02x} with a terminal match must ring once"
        );
    }
}

#[test]
fn invalid_utf8_search_prefix_ends_on_configured_escape_terminator() {
    fn bell_count(line: &Editor<MemoryTerminal>) -> usize {
        line.terminal
            .out
            .bytes()
            .filter(|byte| *byte == b'\x07')
            .count()
    }
    // An empty prior query ends the search without adding the stale byte.
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.variables.use_utf8_io_defaults();
    let mut state = EditorState::new(Prompt::new("> "), None);

    for chunk in [&b"\x12"[..], &b"\xc3"[..], &b"\x1b"[..]] {
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, chunk, &mut ())
            .unwrap();
        assert!(matches!(outcome, EditorOutcome::Continue));
        assert!(remainder.is_empty());
    }

    assert!(state.search.reverse_search.is_none());
    assert!(state.buffer.as_bytes().is_empty());
    assert!(state.input.pending_char_bytes.is_empty());
    assert_eq!(
        bell_count(&line),
        0,
        "stale-byte ESC must not add a bell, got {:?}",
        line.terminal.out
    );
    // A prior successful match is preserved without the stale byte.
    let mut history = History::new();
    history.push("alpha");
    history.push("alphabet");
    history.reset_cursor();
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), history);
    line.variables.use_utf8_io_defaults();
    let mut state = EditorState::new(Prompt::new("> "), None);

    for chunk in [&b"\x12"[..], &b"a"[..], &b"\xc3"[..], &b"\x1b"[..]] {
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, chunk, &mut ())
            .unwrap();
        assert!(matches!(outcome, EditorOutcome::Continue));
        assert!(remainder.is_empty());
    }

    assert!(state.search.reverse_search.is_none());
    assert_eq!(
        state.buffer.as_bytes(),
        b"alphabet",
        "ESC after a stale prefix must keep the matched line"
    );
    assert!(state.input.pending_char_bytes.is_empty());
    assert_eq!(
        bell_count(&line),
        0,
        "stale-byte ESC on a match must not add a bell, got {:?}",
        line.terminal.out
    );
}

/// Terminating a search must keep the occurrence the user selected, not the
/// first one in the line. With one repeat, `a` in `xayazaw` moves from byte 5
/// to byte 3; inserting after the terminator shows where the point landed.
#[test]
fn isearch_termination_keeps_the_repeated_occurrence_point() {
    for (repeats, point, accepted) in [(0, 5, "xayaz!aw"), (1, 3, "xay!azaw")] {
        let terminal = MemoryTerminal::default();
        let mut history = History::new();
        history.push("xayazaw");
        let mut line = Editor::new_without_inputrc(Config::default(), terminal, history);
        let mut state = EditorState::new(Prompt::new("> "), None);
        let mut keys = b"\x12a".to_vec();
        keys.extend(std::iter::repeat_n(b'\x12', repeats));
        keys.push(b'\n');
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, &keys, &mut ())
            .unwrap();
        assert!(
            matches!(outcome, EditorOutcome::Continue),
            "repeats={repeats}"
        );
        assert!(remainder.is_empty(), "repeats={repeats}");
        assert_eq!(state.buffer.point(), point, "repeats={repeats}");
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, b"!", &mut ())
            .unwrap();
        assert!(
            matches!(outcome, EditorOutcome::Continue),
            "repeats={repeats}"
        );
        assert!(remainder.is_empty(), "repeats={repeats}");
        assert_eq!(
            state.buffer.as_bytes(),
            accepted.as_bytes(),
            "repeats={repeats}"
        );
    }
}

/// C.UTF-8 case folding maps `Ä` and `ä` one-to-one. The selected match in
/// `Ä x ÄLPHA` starts at byte 5; termination must use that byte offset, as
/// the earlier rescan-based helper's unit test required.
#[test]
fn isearch_termination_uses_the_selected_folded_byte_offset() {
    #[cfg(target_os = "windows")]
    let _locale =
        crate::locale::LocaleLowercase::new("C.UTF-8").expect("Windows invariant UTF-8 locale");
    #[cfg(not(target_os = "windows"))]
    if crate::locale::LocaleLowercase::new("C.UTF-8").is_none() {
        return;
    }
    let mut history = History::new();
    history.push("Ä x ÄLPHA");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    line.load_inputrc_str("set search-ignore-case on").unwrap();
    line.variables.use_utf8_io_defaults();
    line.variables.set_lc_ctype_for_test("C.UTF-8");
    assert_eq!(line.variables.lc_ctype(), Some("C.UTF-8"));
    assert!(line.variables.utf8_locale());
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = [b"\x12".as_slice(), "älp".as_bytes(), b"\n".as_slice()].concat();
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, &keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), "Ä x ÄLPHA".as_bytes());
    assert_eq!(state.buffer.point(), 5);

    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), "Ä x !ÄLPHA".as_bytes());

    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"\r", &mut ())
        .unwrap();
    assert!(matches!(
        outcome,
        EditorOutcome::Accepted(accepted) if accepted == "Ä x !ÄLPHA".as_bytes()
    ));
    assert!(remainder.is_empty());
}

/// A search can select an occurrence in a history entry whose live buffer was
/// shortened. The stored match offset then points past the accepted edit, so
/// termination must rescan the query in that buffer.
#[test]
fn isearch_termination_after_a_shortened_live_edit_rescans_the_query() {
    let mut history = History::new();
    history.push("abcabc");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10\x7f\x7f\x7f\x12abc\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"abc");
    assert_eq!(state.buffer.point(), 0);

    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"!abc");
}

/// A shortened live edit can contain the query more than once. The stored
/// match selects the last occurrence in `abcabcabc` (byte 6), so the rescan
/// in `abcabc` must resume at its last occurrence (byte 3).
#[test]
fn isearch_termination_after_a_shortened_live_edit_rescans_the_last_occurrence() {
    let mut history = History::new();
    history.push("abcabcabc");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10\x7f\x7f\x7f\x12abc\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"abcabc");
    assert_eq!(state.buffer.point(), 3);

    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"abc!abc");
}

/// Another Ctrl-R after the shortened live edit steps from the stored last
/// `abc` (byte 6) to byte 3; termination must rebase that selection to the
/// start of the accepted `abcabc` buffer instead of rescanning its last match.
#[test]
fn isearch_termination_after_a_shortened_live_edit_and_one_repeat() {
    let mut history = History::new();
    history.push("abcabcabc");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10\x7f\x7f\x7f\x12abc\x12\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"abcabc");
    assert_eq!(state.buffer.point(), 0);

    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"!abcabc");
}

/// A second repeat underflows the live-buffer rebasing (stored byte 0 minus
/// the three removed bytes), so termination falls back to the first `abc` in
/// the accepted buffer.
#[test]
fn isearch_termination_after_a_shortened_live_edit_and_two_repeats() {
    let mut history = History::new();
    history.push("abcabcabc");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10\x7f\x7f\x7f\x12abc\x12\x12\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"abcabc");
    assert_eq!(state.buffer.point(), 0);

    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"!abcabc");
}

/// With a prefix before the three repeated groups, one repeat selects stored
/// byte 4; removing the tail shifts it to byte 1 of the accepted `xabcabc`.
#[test]
fn isearch_termination_after_a_shortened_live_edit_and_one_repeat_with_prefix() {
    let mut history = History::new();
    history.push("xabcabcabc");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10\x7f\x7f\x7f\x12abc\x12\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"xabcabc");
    assert_eq!(state.buffer.point(), 1);

    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"x!abcabc");
}

/// A reverse search that starts at the end of a prefixed line selects that
/// line's last occurrence, not its first.
#[test]
fn isearch_termination_after_a_prepend_and_end() {
    let mut history = History::new();
    history.push("abcabc");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10\x01x\x1b[F\x12abc\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.point(), 4);
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"xabc!abc");
}

/// A reverse search starting inside an overlapping occurrence selects the
/// occurrence beginning at the point, as GNU's byte-step scan does.
#[test]
fn isearch_termination_keeps_an_overlapping_occurrence_at_the_point() {
    let mut history = History::new();
    history.push("aaa");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10X\x01\x06\x12aa\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.point(), 1);
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"a!aaX");
}

/// A reverse search inside an overlapping occurrence selects the last start
/// at or before the point, not the first occurrence or a later start.
#[test]
fn isearch_termination_selects_the_last_overlap_at_or_before_the_point() {
    let cases: &[(&str, &[u8], &[u8])] = &[
        ("ababab", b"\x10X\x01\x06\x12abab\n", b"!abababX"),
        ("abababa", b"\x10X\x01\x06\x12aba\n", b"!abababaX"),
        ("ababab", b"\x10X\x01\x06\x06\x06\x12abab\n", b"ab!ababX"),
    ];
    for (entry, keys, expected) in cases {
        let mut history = History::new();
        history.push(*entry);
        let mut line =
            Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
        let mut state = EditorState::new(Prompt::new("> "), None);
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, keys, &mut ())
            .unwrap();
        assert!(matches!(outcome, EditorOutcome::Continue));
        assert!(remainder.is_empty());
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, b"!", &mut ())
            .unwrap();
        assert!(matches!(outcome, EditorOutcome::Continue));
        assert!(remainder.is_empty());
        assert_eq!(state.buffer.as_bytes(), *expected);
    }
}

/// A forward search selects the first occurrence at or after its starting
/// point, not the line's first occurrence.
#[test]
fn forward_isearch_termination_uses_the_start_point() {
    let mut history = History::new();
    history.push("abcabc");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    line.load_inputrc_str(r#""\C-t": forward-search-history"#)
        .unwrap();
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10\x01\x1b[C\x1b[C\x1b[C\x14abc\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.point(), 3);
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"abc!abc");
}

/// A forward repeat advances to the next occurrence after the search point.
#[test]
fn forward_isearch_termination_advances_on_repeat() {
    let mut history = History::new();
    history.push("abcabc");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    line.load_inputrc_str(r#""\C-t": forward-search-history"#)
        .unwrap();
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10\x01x\x14abc\x14\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.point(), 4);
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"xabc!abc");
}

/// An appended query copy must not be mistaken for a prepended prefix when
/// translating the selected occurrence into the accepted buffer.
#[test]
fn isearch_termination_after_an_appended_query_copy() {
    let mut history = History::new();
    history.push("abcabc");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10\x1b[Fabc\x12abc\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.point(), 6);
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"abcabc!abc");
}

/// A repeated search on an edited multibyte line keeps the middle occurrence.
#[test]
fn isearch_termination_after_a_multibyte_appended_suffix() {
    let mut history = History::new();
    history.push("äxäxäx");
    let mut line = Editor::new_without_inputrc(
        Config::default(),
        MemoryTerminal::default().with_utf8_byte_io(),
        history,
    );
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10\x1b[FZ\x12\xc3\xa4\x12\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.point(), 3);
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), "äx!äxäxZ".as_bytes());
}

/// Partial tail removals keep the last occurrence of the query in the edited
/// buffer, whether or not the entry has a prefix.
#[test]
fn isearch_termination_after_partial_tail_edits() {
    for (entry, keys, expected, point) in [
        (
            "abcabcabc",
            b"\x10\x7f\x12abc\n".as_slice(),
            &b"abc!abcab"[..],
            3,
        ),
        (
            "abcabcabc",
            b"\x10\x7f\x7f\x12abc\n".as_slice(),
            b"abc!abca",
            3,
        ),
        (
            "xabcabcabc",
            b"\x10\x7f\x7f\x7f\x12abc\n".as_slice(),
            b"xabc!abc",
            4,
        ),
    ] {
        let mut history = History::new();
        history.push(entry);
        let mut line =
            Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
        let mut state = EditorState::new(Prompt::new("> "), None);
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, keys, &mut ())
            .unwrap();
        assert!(matches!(outcome, EditorOutcome::Continue));
        assert!(remainder.is_empty());
        assert_eq!(state.buffer.point(), point, "{keys:?}");
        let (outcome, remainder, _) = line
            .dispatch_input_bytes(&mut state, b"!", &mut ())
            .unwrap();
        assert!(matches!(outcome, EditorOutcome::Continue));
        assert!(remainder.is_empty());
        assert_eq!(state.buffer.as_bytes(), expected, "{keys:?}");
    }
}

/// A suffix appended after the recalled entry leaves the stored last `abc`
/// last in the accepted buffer too, so termination resumes at byte 6 of
/// `abcabcabcX`.
#[test]
fn isearch_termination_after_an_appended_live_edit() {
    let mut history = History::new();
    history.push("abcabcabc");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10\x1b[FX\x12abc\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"abcabcabcX");
    assert_eq!(state.buffer.point(), 6);

    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"abcabc!abcX");
}

/// A repeat steps to the middle `abc` of both the stored entry and the
/// accepted buffer with its appended suffix.
#[test]
fn isearch_termination_after_an_appended_live_edit_and_one_repeat() {
    let mut history = History::new();
    history.push("abcabcabc");
    let mut line =
        Editor::new_without_inputrc(Config::default(), MemoryTerminal::default(), history);
    let mut state = EditorState::new(Prompt::new("> "), None);
    let keys = b"\x10\x1b[FX\x12abc\x12\n";
    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, keys, &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"abcabcabcX");
    assert_eq!(state.buffer.point(), 3);

    let (outcome, remainder, _) = line
        .dispatch_input_bytes(&mut state, b"!", &mut ())
        .unwrap();
    assert!(matches!(outcome, EditorOutcome::Continue));
    assert!(remainder.is_empty());
    assert_eq!(state.buffer.as_bytes(), b"abc!abcabcX");
}

fn incremental_search_result(entries: &[&str], terminal: MemoryTerminal) -> (Vec<u8>, usize) {
    let mut history = History::new();
    for &entry in entries {
        history.push(entry);
    }
    history.reset_cursor();
    let mut line = Editor::new_without_inputrc(Config::default(), terminal, history);
    line.variables.use_utf8_io_defaults();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    let ReadlineResult::Line(accepted) = result else {
        panic!("expected an accepted line, got {result:?}");
    };
    let bells = line.terminal.out.bytes().filter(|&byte| byte == 7).count();
    (accepted, bells)
}

#[test]
fn isearch_keeps_draft_undo_and_discards_recalled_undo() {
    for (keys, expected, bells) in [
        (b"czz\x12ab\n\x0e\r".as_slice(), "czz", 0),
        (b"czz\x12ab\n\x0e\x1f\r", "", 0),
        (b"czz\x12ab\n\x01\x13cz\n\x1f\r", "", 0),
        // GNU discards a recalled entry's undo when search starts there,
        // even if the search aborts or returns to that entry.
        (b"czz\x10\x05Q\x01\x13cz\n\x10\x1f\r", "abcQ", 1),
        (b"czz\x10\x05Q\x01\x13ab\n\x1f\r", "abcQ", 1),
        (b"czz\x10\x05Q\x01\x13ab\x07\x1f\r", "abcQ", 1),
        // Plain history navigation keeps the recalled edit undoable.
        (b"czz\x10\x05Q\x01\x0e\x10\x1f\r", "abc", 0),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        assert_eq!(
            incremental_search_result(&["abc"], terminal),
            (expected.as_bytes().to_vec(), bells),
            "{keys:?}"
        );
    }
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        b"czz\x10\x05Q\x01\x13cz\n\x1f\r".to_vec(),
    )]);
    assert_eq!(
        incremental_search_result(&["abc"], terminal),
        (Vec::new(), 0),
        "the saved draft keeps its undo through the search"
    );
}

#[test]
fn forward_isearch_selects_the_saved_draft_after_history() {
    for (keys, expected, bells) in [
        (b"czz\x10\x01\x13cz\0\nX\r".as_slice(), "cXzz", 1),
        (b"qqczz\x10\x01\x13cz\x12\x12\x06X\r", "qXqczz", 1),
        (b"qqczz\x10\x01\x13cz\x12\x12\nX\r", "Xqqczz", 1),
        (b"qqczz\x10\x01\x13cz\x13\x02X\r", "qqcXzz", 1),
        (b"qqczz\x10\x01\x13czx\x02X\r", "qqXczz", 1),
        (b"czz\x10\x01\x13cz\nX\r", "Xczz", 0),
        (b"czz\x10\x01\x13cz\x12z\nX\r", "Xczz", 0),
        (b"czz\x10\x01\x13cz\x12\x12\nX\r", "Xczz", 1),
        (b"czz\x10\x13c\nX\r", "Xczz", 0),
        (b"czz\x10\x01\x13c\x13\nX\r", "Xczz", 0),
        (b"czcz\x10\x01\x13cz\x13\x7f\nX\r", "czXcz", 0),
        (b"czz\x10\x01\x13czx\nX\r", "cXzz", 1),
        (b"czz\x10\x01\x13cz\x13\nX\r", "czXz", 1),
        (b"czz\x10\x01\x13cz\0\n\x1f\r", "", 1),
        (b"czz\x10\x01\x13cz\0\x07X\r", "Xabc", 1),
        (b"czz\x10\x01\x13cz\x07\x0e\x1f\r", "", 0),
        (b"czz\x10\x01\x13cz\x10\r", "abc", 0),
        (b"czz\x10\x01\x13cz\nX\x10\x0e\r", "Xczz", 0),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        assert_eq!(
            incremental_search_result(&["abc"], terminal),
            (expected.as_bytes().to_vec(), bells),
            "{keys:?}"
        );
    }
}

#[test]
fn reversing_forward_isearch_checks_the_current_draft_before_history() {
    for (keys, expected) in [
        (b"czz\x10\x01\x13cz\x12z\nX\r".as_slice(), "Xczz"),
        (b"czz\x10\x01\x13cz\x12\x12\nX\r", "old Xczz"),
        (b"cz czz\x10\x01\x13cz\x12z\nX\r", "old Xczz"),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        assert_eq!(
            incremental_search_result(&["old czz", "abc"], terminal),
            (expected.as_bytes().to_vec(), 0),
            "{keys:?}"
        );
    }
}

#[test]
fn exhausted_reverse_isearch_keeps_the_draft_but_scans_the_oldest_line() {
    for (history, tail, expected, bells) in [
        (&["abc"][..], b"\x7f".as_slice(), "abXc", 1),
        (&["abc"], b"z", "Xczz", 2),
        (&["abc"], b"\x13\x7f", "czXz", 2),
        (&["old c", "abc"], b"\x12\x7f", "abXc", 2),
        (&["cold", "abc"], b"\x7fo", "Xczz", 1),
        (&["cold", "abc"], b"\x7f\x12", "abXc", 1),
        (&["abc", "def"], b"z\x7f\x7f", "abXc", 3),
    ] {
        let keys = [b"czz\x10\x01\x13cz\x12\x12".as_slice(), tail, b"\nX\r"].concat();
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        assert_eq!(
            incremental_search_result(history, terminal),
            (expected.as_bytes().to_vec(), bells),
            "{history:?} {tail:?}"
        );
    }
}

#[test]
fn isearch_nul_freeze_resumes_at_the_scan_boundary() {
    for (keys, expected, bells) in [
        (b"foo\x01\x13o\0\nX\r".as_slice(), "foXo", 1),
        (b"foo\x02\x13o\0\x02X\r", "fXoo", 1),
        (b"foo\x01\x13oo\0\nX\r", "fXoo", 1),
        (b"foo\x01\x13ozz\0\nX\r", "foXo", 3),
        (b"foo\x01\x13z\0\nX\r", "fooX", 2),
        ("abc\x01\x13cé\0\nX\r".as_bytes(), "abXc", 2),
        (b"xy\x10\x01\x13c\0\nX\r", "aXbc", 1),
        // GNU 8.3: a failed extension can exhaust the saved draft. A
        // longer scan skips a short draft but revisits one that still fits.
        (b"xy\x10\x01\x13cz\0\nX\r", "aXbc", 2),
        (b"xy\x10\x01\x13czz\0\nX\r", "aXbc", 3),
        (b"xyyy\x10\x01\x13cz\0\nX\r", "abXc", 2),
        (b"x\x10\x01\x13ab\0\nX\r", "aXbc", 1),
        (b"x\x10\x01\x13cz\0\nX\r", "Xabc", 2),
        (b"x\x10\x13c\0\nX\r", "aXbc", 2),
        ("féé\x01\x13é\0\nX\r".as_bytes(), "féXé", 1),
        (b"foo\x12o\0\x02X\r", "fXoo", 0),
        (b"foo\x02\x02\x12o\0\nX\r", "Xfoo", 1),
        (b"foo\x12c\x7f\nX\r", "abXc", 2),
        (b"foo\x12c\x7f\0\nX\r", "Xabc", 3),
        (b"foo\x12c\x7f\0\x06X\r", "aXbc", 3),
        (b"foo\x02\x12\0\nX\r", "Xfoo", 1),
        (b"foo\x12\0\x02X\r", "foXo", 0),
        (b"foo\x02\x13\0\nX\r", "fooX", 1),
        (b"foo\x13\0\nX\r", "fooX", 1),
        (b"x\x10\x13\0\nX\r", "aXbc", 1),
        (b"x\x10\x01\x13c\x7f\0\nX\r", "aXbc", 3),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        assert_eq!(
            incremental_search_result(&["abc"], terminal),
            (expected.as_bytes().to_vec(), bells),
            "{keys:?}"
        );
    }
    // The last entry long enough for the scan can precede the draft.
    let keys = b"x\x10\x10\x01\x13a\0\nX\r";
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
    assert_eq!(
        incremental_search_result(&["abc", "xy"], terminal),
        (b"aXbc".to_vec(), 1)
    );
}

/// A frozen-search C-] target that arrives as a split UTF-8 sequence must
/// decode to one character, matching a batched read. The hit and miss cases
/// pin the same accepted lines and bells as the paired C.UTF-8 oracle fixture;
/// this test forces the split rather than relying on PTY scheduling.
#[test]
fn frozen_char_search_target_survives_a_split_utf8_read() {
    fn run(entry: &str, split: bool) -> (Vec<u8>, usize) {
        let terminal = if split {
            MemoryTerminal::with_events(vec![
                TerminalEvent::Bytes(b"\x12a\x00\x1d".to_vec()),
                TerminalEvent::Bytes(vec![0xc3]),
                TerminalEvent::Bytes(vec![0xa9]),
                TerminalEvent::Bytes(b"Y\r\r".to_vec()),
            ])
        } else {
            let keys = [
                b"\x12a\x00\x1d".as_slice(),
                "\u{e9}".as_bytes(),
                b"Y\r\r".as_slice(),
            ]
            .concat();
            MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)])
        };
        incremental_search_result(&[entry], terminal)
    }

    for (name, entry, expected, bells) in [
        ("hit", "a\u{e9}b", "aY\u{e9}b".as_bytes().to_vec(), 1),
        ("miss", "abd", b"Yabd".to_vec(), 2),
    ] {
        let split = run(entry, true);
        let batched = run(entry, false);
        assert_eq!(split, (expected, bells), "{name}");
        assert_eq!(split, batched, "{name}");
    }
}

#[test]
fn feed_preserves_a_nonbyte_event_if_queued_input_finishes_first() {
    let mut line = Editor::new(Config::default(), MemoryTerminal::default(), History::new());
    line.pending_input.bytes.extend(b"queued\r");

    let mut session = line.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        session.feed(TerminalEvent::Eof, &mut ()).unwrap(),
        std::task::Poll::Ready(ReadlineResult::Line(b"queued".to_vec()))
    );
    drop(session);

    let mut next = line.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        next.poll(&mut ()).unwrap(),
        std::task::Poll::Ready(ReadlineResult::Eof)
    );
}
