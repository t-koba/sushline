use super::*;

#[test]
fn inputrc_and_quoted_insert_cases() {
    for (name, reads, inputrc, expected) in [
        (
            "macro",
            &[&[0x0f][..], &b"\r"[..]][..],
            Some("\"\\C-o\": \"hello\""),
            &b"hello"[..],
        ),
        (
            "disable-completion",
            &[&b"\t"[..], &b"\r"[..]][..],
            Some("set disable-completion on"),
            &b"\t"[..],
        ),
        (
            "quoted-ctrl-c",
            &[&[0x16][..], &[0x03][..], &b"\r"[..]][..],
            None,
            &[0x03][..],
        ),
        (
            "reads-basic",
            &[&b"a"[..], &b"b"[..], &[0x7f][..], &b"c"[..], &b"\r"[..]][..],
            None,
            &b"ac"[..],
        ),
    ] {
        let events = reads
            .iter()
            .map(|read| TerminalEvent::Bytes(read.to_vec()))
            .collect();
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        if let Some(bindings) = inputrc {
            line.load_inputrc_str(bindings).unwrap();
        }
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()), "{name}");
    }
}

#[test]
fn vi_dot_repeats_pasted_change_text_without_dispatching_newlines() {
    let keys = b"abc\x1b0s\x1b[200~X\nY\x1b[201~\x1bl.A!\r";
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi\n").unwrap();
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"X\nYX\nYc!".to_vec())
    );
}

#[test]
fn inputrc_can_make_ctrl_v_harmless_before_bracketed_paste() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x16]),
        TerminalEvent::Bytes(b"\x1b[200~pasted text\x1b[201~".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-v\": \"\"")
        .expect("disable Ctrl-V quoted-insert");

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"pasted text".to_vec())
    );
}

#[test]
fn inputrc_macros_feed_history_queries_and_resume_editing() {
    for body in [r"\C-rneedle\C-m", r"\epneedle\C-m\C-m"] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f!\r".to_vec())]);
        let mut history = History::new();
        history.push("find needle");
        history.push("other");
        let mut editor = Editor::new(isolated_config(), terminal, history);
        editor
            .load_inputrc_str(&format!(
                "\"\\ep\": non-incremental-reverse-search-history\n\"\\C-o\": \"{body}next\""
            ))
            .unwrap();
        for expected in ["find needle", "next!"] {
            assert_eq!(
                editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
                ReadlineResult::Line(expected.as_bytes().to_vec()),
                "{body}"
            );
        }
    }
}

#[test]
fn inputrc_macro_body_replays_key_sequences_with_meta_variables() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": \"\\C-aX\"").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("Xabc".as_bytes().to_vec()));

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0xe1]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("set input-meta on\nset convert-meta off\n\"\\M-a\": \"eight\"")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("eight".as_bytes().to_vec()));
}

#[test]
fn operate_and_get_next_prefills_next_readline() {
    let mut history = History::new();
    history.push("one");
    history.push("two");
    history.reset_cursor();
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x10".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": operate-and-get-next")
        .unwrap();
    let first = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(first, ReadlineResult::Line("two".as_bytes().to_vec()));

    *line.terminal_mut() = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let second = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(second, ReadlineResult::Line(Vec::new()));
}

#[test]
fn keyboard_macros_replay_literal_input_and_query_exit_keys_once() {
    for (body, expected) in [
        (b"\x10\x01\x1de".as_slice(), "oth!er"),
        (b"\x12needle\n", "find !needle"),
        (b"\x12needle\x1b", "find !needle"),
        (b"\x12needle\x06", "find n!eedle"),
        (b"\x1bpneedle\r", "find needle!"),
        ("あ".as_bytes(), "あ!"),
        (b"\x16\tx", "\tx!"),
        (b"\x1b[200~hi\x01yo\r\x1b[201~", "hi\x01yo\n!"),
    ] {
        let keys = [b"\x18(".as_slice(), body].concat();
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(keys),
            TerminalEvent::Bytes(b"!\x18)\r\x18e\r".to_vec()),
        ]);
        let mut history = History::new();
        history.push("find needle");
        history.push("other");
        let mut editor = Editor::new(isolated_config(), terminal, history);
        editor
            .load_inputrc_str("\"\\ep\": non-incremental-reverse-search-history")
            .unwrap();
        for phase in ["record", "replay"] {
            assert_eq!(
                editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
                ReadlineResult::Line(expected.as_bytes().to_vec()),
                "{phase} {body:?}"
            );
        }
    }
}

#[test]
fn vi_macros_preserve_character_arguments_and_dot_changes() {
    for (keys, expected) in [
        (b"abcb\x1b0QfbrXWE\r".as_slice(), b"aXcX".as_slice()),
        // Record dot, not both dot and the deletion it replays.
        (b"abcde\x1b0xQ.WE\r", b"de"),
        // Dot repeats the macro insertion, not the earlier deletion.
        (b"abcde\x1b0xMl.\r", b"XYXYbcde"),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        let mut editor = Editor::new(isolated_config(), terminal, History::new());
        editor
            .load_inputrc_str(
                r#"set editing-mode vi
set keymap vi-command
"Q": start-kbd-macro
"W": end-kbd-macro
"E": call-last-kbd-macro
"M": "iXY\e"
"#,
            )
            .unwrap();
        assert_eq!(
            editor.read_line(Prompt::new(""), &mut ()).unwrap(),
            ReadlineResult::Line(expected.to_vec())
        );
    }
}

#[test]
fn rebound_keyboard_macro_aborts_recursion_and_keeps_physical_input() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        b"\x18(q\x18)\r\x18eOK\r".to_vec(),
    )]);
    let mut editor = Editor::new(isolated_config(), terminal, History::new());
    editor.read_line(Prompt::new(""), &mut ()).unwrap();
    editor
        .load_inputrc_str(r#""q": call-last-kbd-macro"#)
        .unwrap();
    let result = editor.read_line(Prompt::new(""), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"OK".to_vec()));
    assert_eq!(
        editor
            .terminal()
            .out
            .matches("maximum macro execution nesting")
            .count(),
        1
    );
}

#[test]
fn counted_macro_resumes_each_pass_before_terminal_input() {
    let keys = b"\x18(A\rB\x18)\x1b3\x18eEND\r";
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
    let mut editor = Editor::new(isolated_config(), terminal, History::new());
    for expected in ["A", "BA", "BA", "BA", "BEND"] {
        let result = editor.read_line(Prompt::new(""), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.as_bytes().to_vec()));
    }
}

#[test]
fn last_keyboard_macro_persists_across_reads_for_replay() {
    for (chunk, replay) in [(1, "abc"), (3, "a")] {
        let mut events = vec![TerminalEvent::Bytes(b"\x18(".to_vec())];
        events.extend(
            b"abc"
                .chunks(chunk)
                .map(|bytes| TerminalEvent::Bytes(bytes.to_vec())),
        );
        events.push(TerminalEvent::Bytes(b"\x18)\r\x18e\r".to_vec()));
        let terminal = MemoryTerminal::with_events(events);
        let mut editor = Editor::new(isolated_config(), terminal, History::new());
        for expected in ["abc", replay] {
            assert_eq!(
                editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
                ReadlineResult::Line(expected.as_bytes().to_vec())
            );
        }
    }
}

#[test]
fn yank_pop_selects_the_default_across_reads_until_the_next_kill() {
    let keys = b"long\x15\rx\x15\r\x19\x1d\x19\r\x19\r\
                 new\x15\x19\x1d\x1f\r\x19\r\x19\x1d\x1f\x1f\r";
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str(r#""\C-]": yank-pop"#).unwrap();
    for expected in ["", "", "longlong", "long", "", "x", "x"] {
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.as_bytes().to_vec()));
    }
}

#[test]
fn re_read_init_file_cases() {
    for (name, initial, rewrite, use_path) in [
        ("loads", "\"\\C-p\": beginning-of-line\n", None, true),
        (
            "reloads",
            "\"\\C-o\": re-read-init-file\n",
            Some("\"\\C-o\": re-read-init-file\n\"\\C-p\": beginning-of-line\n"),
            false,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let inputrc = dir.path().join("inputrc");
        std::fs::write(&inputrc, initial).unwrap();
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"abc".to_vec()),
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\x10".to_vec()),
            TerminalEvent::Bytes(b"X".to_vec()),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut line = if use_path {
            let config = Config {
                inputrc_path: InputrcPath::Path(inputrc.clone()),
                ..Default::default()
            };
            let mut line = Editor::new(config, terminal, History::new());
            line.load_inputrc_str("\"\\C-o\": re-read-init-file")
                .unwrap();
            line
        } else {
            let mut line = Editor::new(isolated_config(), terminal, History::new());
            line.load_inputrc_file(&inputrc).unwrap();
            std::fs::write(&inputrc, rewrite.unwrap()).unwrap();
            line
        };
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line("Xabc".as_bytes().to_vec()),
            "{name}"
        );
    }
}

#[test]
fn configured_inputrc_is_loaded_at_construction_and_persists_across_reads() {
    let dir = tempfile::tempdir().unwrap();
    let inputrc = dir.path().join("inputrc");
    std::fs::write(&inputrc, "\"\\C-o\": \"X\"").unwrap();
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let config = Config {
        inputrc_path: InputrcPath::Path(inputrc),
        ..Default::default()
    };
    let mut line = Editor::new(config, terminal, History::new());
    let first = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(first, ReadlineResult::Line(b"X".to_vec()));

    *line.terminal_mut() = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let second = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(second, ReadlineResult::Line(b"X".to_vec()));
}

#[test]
fn search_ignore_case_affects_incremental_search() {
    let mut history = History::new();
    history.push("Alpha One");
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x12".to_vec()),
        TerminalEvent::Bytes(b"alpha".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, history);
    line.load_inputrc_str("set search-ignore-case on").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("Alpha One".as_bytes().to_vec())
    );
}

#[test]
fn character_search_takes_a_whole_multibyte_character() {
    // The search target is one character, so the bytes of a multibyte
    // character wait for the rest of it, the search matches it, and the
    // rest of it never reaches the line.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a\xC3\xA9bc".to_vec()),
        TerminalEvent::Bytes(b"\x01".to_vec()),
        TerminalEvent::Bytes(b"\x1d".to_vec()),
        TerminalEvent::Bytes(vec![0xC3]),
        TerminalEvent::Bytes(vec![0xA9]),
        TerminalEvent::Bytes(b"\x04".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abc".as_bytes().to_vec()));
}

#[test]
fn vi_mark_commands_followed_by_arrow_key_keep_line_intact() {
    // Set mark a (valid), move to line start, then goto-mark + arrow.
    for (name, keys) in [
        ("set-mark", &b"hello\x1bm\x1b[C\r"[..]),
        ("goto-mark", &b"hello\x1bma0`\x1b[C\r"[..]),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str("set editing-mode vi").unwrap();
        assert_eq!(
            line.read_line(Prompt::new("vi> "), &mut ()).unwrap(),
            ReadlineResult::Line(b"hello".to_vec()),
            "{name}"
        );
    }
}

#[test]
fn vi_register_and_char_search_followed_by_arrow_key_keep_line_intact() {
    for keys in [&b"hello\x1bhQ\x1b[C\r"[..], &b"hello\x1bf\x1b[C\r"[..]] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(
            "set editing-mode vi\nset sushline-vi-registers on\nset keymap vi-command\n\"Q\": vi-set-register",
        )
        .unwrap();
        assert_eq!(
            line.read_line(Prompt::new("vi> "), &mut ()).unwrap(),
            ReadlineResult::Line(b"hello".to_vec()),
            "keys {keys:?}"
        );
    }
}

#[test]
fn vi_pending_name_survives_arrow_split_at_a_read_boundary() {
    // Fragmented delivery: ESC ends one terminal event and [C starts the
    // next. The ESC arms as a partial key sequence instead of answering
    // the pending name, so the arrow still dispatches whole for a set
    // mark, a goto mark, and a register. (A character search instead
    // takes ESC as its literal target, matching GNU.)
    for events in [
        vec![
            TerminalEvent::Bytes(b"hello\x1bm\x1b".to_vec()),
            TerminalEvent::Bytes(b"[C\r".to_vec()),
        ],
        vec![
            TerminalEvent::Bytes(b"hello\x1bma0`\x1b".to_vec()),
            TerminalEvent::Bytes(b"[C\r".to_vec()),
        ],
        vec![
            TerminalEvent::Bytes(b"hello\x1bhQ\x1b".to_vec()),
            TerminalEvent::Bytes(b"[C\r".to_vec()),
        ],
    ] {
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(
            "set editing-mode vi\nset sushline-vi-registers on\nset keymap vi-command\n\"Q\": vi-set-register",
        )
        .unwrap();
        assert_eq!(
            line.read_line(Prompt::new("vi> "), &mut ()).unwrap(),
            ReadlineResult::Line(b"hello".to_vec())
        );
    }
}

fn vi_name_arrow_macro(body: &str) -> ReadlineResult {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"z".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let inputrc = format!(
        "set editing-mode vi\nset sushline-vi-registers on\nset keymap vi-command\n\"Q\": vi-set-register\nset keymap vi-insert\n\"z\": \"{body}\""
    );
    line.load_inputrc_str(&inputrc).unwrap();
    line.read_line(Prompt::new("vi> "), &mut ()).unwrap()
}

#[test]
fn vi_name_arrow_keyboard_macros_keep_the_sequence_intact() {
    for (name, body) in [("mark", r"hello\em\e[C"), ("register", r"hello\ehQ\e[C")] {
        assert_eq!(
            vi_name_arrow_macro(body),
            ReadlineResult::Line(b"hello".to_vec()),
            "{name}"
        );
    }
}
