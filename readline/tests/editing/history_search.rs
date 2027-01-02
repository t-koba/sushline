use super::*;

#[test]
fn reverse_search_repeats_and_aborts_with_original_line() {
    for (name, reads, expected, prompt) in [
        (
            "repeat",
            &[&b"\x12"[..], &b"alpha"[..], &b"\x12"[..], &b"\r"[..]][..],
            &b"alpha one"[..],
            true,
        ),
        (
            "abort",
            &[
                &b"draft"[..],
                &b"\x12"[..],
                &b"alpha"[..],
                &[0x07][..],
                &b"\r"[..],
            ][..],
            &b"draft"[..],
            false,
        ),
    ] {
        let mut history = History::new();
        history.push("alpha one");
        history.push("alpha two");
        let events = reads
            .iter()
            .map(|read| TerminalEvent::Bytes(read.to_vec()))
            .collect();
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(isolated_config(), terminal, history);
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()), "{name}");
        if prompt {
            assert!(
                line.terminal()
                    .out
                    .contains("(reverse-i-search)`alpha': alpha one"),
                "{name}"
            );
        }
    }
}

#[test]
fn reverse_search_ctrl_c_byte_interrupts_instead_of_staying_in_search() {
    let mut history = History::new();
    history.push("alpha one");
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"draft".to_vec()),
        TerminalEvent::Bytes(b"\x12".to_vec()),
        TerminalEvent::Bytes(b"alpha".to_vec()),
        TerminalEvent::Bytes(b"\x03".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, history);
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Interrupted);
    assert!(line.terminal().out.contains("^C\r\n"));
    assert!(line.terminal().cleared_screen > 0);
}

#[test]
fn sigint_interrupts_reverse_search_and_next_read_starts_clean() {
    let mut history = History::new();
    history.push("alpha one");
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"draft".to_vec()),
        TerminalEvent::Bytes(b"\x12".to_vec()),
        TerminalEvent::Bytes(b"alpha".to_vec()),
        TerminalEvent::Signal(2),
        TerminalEvent::Bytes(b"safe\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, history);
    line.set_sigint_policy(readline::SigintPolicy::Interrupted);

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Interrupted
    );
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"safe".to_vec())
    );
}

#[test]
fn history_preserve_point_keeps_cursor_column_on_history_navigation() {
    let mut history = History::new();
    history.push("abcdef");
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"xx".to_vec()),
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(b"Z".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, history);
    line.load_inputrc_str("set history-preserve-point on")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abZcdef".as_bytes().to_vec()));
}

#[test]
fn search_exits_consume_numeric_argument() {
    // M-2 before incremental/non-incremental search is consumed on entry,
    // so no exit branch (accept or abort) may leak it: the following
    // backward-char moves one step and Q lands before f.
    // Reverse search: ESC accepts the line, C-g aborts to the original line.
    for exit in [vec![0x1b], vec![0x07]] {
        let name = if exit == vec![0x1b] {
            "reverse-accept"
        } else {
            "reverse-abort"
        };
        let mut history = History::new();
        history.push("alpha one");
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"abcdef".to_vec()),
            TerminalEvent::Bytes(b"\x1b2\x12".to_vec()),
            TerminalEvent::Bytes(exit),
            TerminalEvent::Bytes(vec![0x02]),
            TerminalEvent::Bytes(b"Q\r".to_vec()),
        ]);
        let mut line = Editor::new(isolated_config(), terminal, history);
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(b"abcdeQf".to_vec()),
            "case {name} leaked its numeric argument"
        );
    }
    // Non-incremental search bound to C-o: ESC/C-g abort, Enter accepts.
    for exit in [vec![0x1b], vec![0x07], b"\r".to_vec()] {
        let name = match exit.as_slice() {
            [0x1b] => "nonincremental-abort-esc",
            [0x07] => "nonincremental-abort",
            _ => "nonincremental-accept",
        };
        let mut history = History::new();
        history.push("alpha one");
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"abcdef".to_vec()),
            TerminalEvent::Bytes(b"\x1b2".to_vec()),
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(exit),
            TerminalEvent::Bytes(vec![0x02]),
            TerminalEvent::Bytes(b"Q\r".to_vec()),
        ]);
        let mut line = Editor::new(isolated_config(), terminal, history);
        line.load_inputrc_str("\"\\C-o\": non-incremental-reverse-search-history")
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(b"abcdeQf".to_vec()),
            "case {name} leaked its numeric argument"
        );
    }
}

#[test]
fn quoted_ctrl_c_is_query_input_not_an_interrupt() {
    for (keys, expected) in [
        (b"\x12\x16\x03\r".as_slice(), "foo\x03bar"),
        (b"\x1bp\x16\x03\r\r", "foo\x03bar"),
        (b"abc\x0f\x16\x03\x7fbeginning-of-line\rX\r", "Xabc"),
    ] {
        for chunk in [1, keys.len()] {
            let mut history = History::new();
            history.push("foo\x03bar");
            let terminal = MemoryTerminal::with_events(
                keys.chunks(chunk)
                    .map(|bytes| TerminalEvent::Bytes(bytes.to_vec()))
                    .collect(),
            );
            let mut line = Editor::new(isolated_config(), terminal, history);
            line.load_inputrc_str("\"\\ep\": non-incremental-reverse-search-history\n\"\\C-o\": execute-named-command").unwrap();
            let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
            assert_eq!(
                result,
                ReadlineResult::Line(expected.as_bytes().to_vec()),
                "{keys:?}, chunk={chunk}"
            );
        }
    }
}

#[test]
fn incremental_search_remapped_quoted_insert_quotes() {
    for (entry, keys) in [
        (b"foo\x01bar".as_slice(), b"\x12foo\x0f\x01bar\r".as_slice()),
        (b"foo\0bar".as_slice(), b"\x12foo\x0f\0bar\r".as_slice()),
    ] {
        let mut history = History::new();
        history.push_bytes(entry.to_vec());
        let events = keys
            .iter()
            .map(|&byte| TerminalEvent::Bytes(vec![byte]))
            .collect();
        let terminal = MemoryTerminal::with_events(events).with_utf8_byte_io();
        let mut line = Editor::new(isolated_config(), terminal, history);
        line.load_inputrc_str("\"\\\\C-o\": quoted-insert").unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(entry.to_vec()), "{entry:?}");
    }
}

#[test]
fn incremental_search_ignores_unquoted_nul_and_extends_query() {
    // Sushline deliberate difference from GNU Readline 8.3: an unquoted NUL
    // does not freeze the incremental-search query. The search stays active
    // so later printable input extends the query normally in either direction.
    for (entries, keys) in [
        (&["abx", "ax"][..], b"\x12a\x00b\r".as_slice()),
        (
            &["start", "ax", "abx"][..],
            b"\x10\x10\x10\x13a\x00b\r".as_slice(),
        ),
    ] {
        let mut history = History::new();
        for entry in entries {
            history.push(*entry);
        }
        history.reset_cursor();
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())])
            .with_utf8_byte_io();
        let mut line = Editor::new(isolated_config(), terminal, history);
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(b"abx".to_vec()), "{keys:?}");
    }
}

#[test]
fn non_incremental_search_remapped_quote_does_not_quote() {
    let mut history = History::new();
    history.push("foo\x01bar");
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1bp".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(b"\r".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, history);
    line.load_inputrc_str(
        "\"\\ep\": non-incremental-reverse-search-history\n\"\\C-o\": quoted-insert",
    )
    .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"".to_vec()));
}

#[test]
fn non_incremental_search_backspace_deletes_one_utf8_character() {
    for (name, inputrc, prefix, delete) in [
        (
            "non-incremental-del",
            "\"\\C-o\": non-incremental-reverse-search-history\n",
            b"\x0f".as_slice(),
            0x7f,
        ),
        (
            "non-incremental-ctrl-h",
            "\"\\C-o\": non-incremental-reverse-search-history\n",
            b"\x0f".as_slice(),
            0x08,
        ),
        (
            "vi-search-del",
            "set editing-mode vi\n",
            b"\x1b/".as_slice(),
            0x7f,
        ),
    ] {
        let mut history = History::new();
        history.push("echo A-あ");
        // A raw byte before the scalar must not force bytewise deletion.
        let raw = if delete == 0x08 {
            b"\xff".as_slice()
        } else {
            b""
        };
        let expected = [b"echo B-".as_slice(), raw, "い".as_bytes()].concat();
        history.push_bytes(expected.clone());
        history.reset_cursor();
        let mut keys = [prefix, raw].concat();
        keys.extend_from_slice("あ".as_bytes());
        keys.push(delete);
        keys.extend_from_slice("い".as_bytes());
        keys.extend_from_slice(b"\r\r");
        let terminal =
            MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]).with_utf8_byte_io();
        let mut line = Editor::new(isolated_config(), terminal, history);
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected), "{name}");
    }
}

#[test]
fn isearch_empty_query_resumes_at_the_reached_point() {
    for (keys, expected) in [
        (&b"\x12c\x7f\nX\r"[..], "abXc"),
        (b"foo\x12b\x08\x7f\x06X\r", "abXc"),
        (b"foo\x12o\x7f\nX\r", "foXo"),
        (b"foo\x12z\x7f\nX\r", "Xfoo"),
        (b"foo\x02\x12\x7f\nX\r", "foXo"),
    ] {
        let mut history = History::new();
        history.push("abc");
        history.reset_cursor();
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        let mut editor = Editor::new(isolated_config(), terminal, history);
        let result = editor.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.into()), "{keys:?}");
    }
}

#[test]
fn isearch_terminators_terminate_without_execute_and_cr_accepts() {
    // Default C-J (LF) terminates the search without executing; RET (CR)
    // accepts. Verified against the patch 0 baseline (Bash 5.3 PTY oracle):
    // the match becomes the line, the terminator inserts nothing, and a
    // trailing edit applies before RET accepts. Custom isearch-terminators
    // terminate without inserting themselves; batched and split reads agree.
    for (name, reads, inputrc, expected) in [
        (
            "default-split",
            &[
                b"\x12".as_slice(),
                b"alpha".as_slice(),
                b"\n".as_slice(),
                b"!".as_slice(),
                b"\r".as_slice(),
            ][..],
            None,
            &b"!alpha two"[..],
        ),
        (
            "default-batched",
            &[b"\x12".as_slice(), b"alpha\n!".as_slice(), b"\r".as_slice()][..],
            None,
            &b"!alpha two"[..],
        ),
        (
            "custom-split",
            &[
                b"\x12".as_slice(),
                b"alp".as_slice(),
                b"z".as_slice(),
                b"!".as_slice(),
                b"\r".as_slice(),
            ][..],
            Some("set isearch-terminators z"),
            &b"!alpha two"[..],
        ),
        (
            "custom-batched",
            &[b"\x12".as_slice(), b"alpz!".as_slice(), b"\r".as_slice()][..],
            Some("set isearch-terminators z"),
            &b"!alpha two"[..],
        ),
        (
            "mid-line",
            &[
                b"\x12".as_slice(),
                b"two".as_slice(),
                b"\n".as_slice(),
                b"!".as_slice(),
                b"\r".as_slice(),
            ][..],
            None,
            &b"alpha !two"[..],
        ),
        (
            "ret-accepts",
            &[b"\x12".as_slice(), b"two".as_slice(), b"\r".as_slice()][..],
            None,
            &b"alpha two"[..],
        ),
        (
            "empty-query",
            &[
                b"draft".as_slice(),
                b"\x12".as_slice(),
                b"\n".as_slice(),
                b"!".as_slice(),
                b"\r".as_slice(),
            ][..],
            None,
            &b"draft!"[..],
        ),
        (
            "no-match",
            &[
                b"draft".as_slice(),
                b"\x12".as_slice(),
                b"zzz".as_slice(),
                b"\n".as_slice(),
                b"!".as_slice(),
                b"\r".as_slice(),
            ][..],
            None,
            &b"!draft"[..],
        ),
    ] {
        let mut history = History::new();
        history.push("alpha one");
        history.push("alpha two");
        history.reset_cursor();
        let events = reads
            .iter()
            .map(|read| TerminalEvent::Bytes(read.to_vec()))
            .collect();
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(isolated_config(), terminal, history);
        if let Some(bindings) = inputrc {
            line.load_inputrc_str(bindings).unwrap();
        }
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()), "{name}");
    }
}

#[test]
fn isearch_terminator_point_respects_search_ignore_case() {
    // Case-insensitive terminator point (patch 0 Bash 5.3 PTY oracle):
    // uppercase `TWO` matches `two` at 6, so `!` inserts mid-line.
    let mut history = History::new();
    history.push("alpha one");
    history.push("alpha two");
    history.reset_cursor();
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x12".to_vec()),
        TerminalEvent::Bytes(b"TWO".to_vec()),
        TerminalEvent::Bytes(b"\n".to_vec()),
        TerminalEvent::Bytes(b"!".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, history);
    line.load_inputrc_str("set search-ignore-case on").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"alpha !two".to_vec()));
}

#[test]
fn accepting_incremental_search_selects_match_and_remembers_query_across_prompts() {
    let mut history = History::new();
    for entry in ["foo old", "bar old", "foo new", "bar new"] {
        history.push(entry);
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x12foo\r".to_vec()),
        TerminalEvent::Bytes(b"\x10\x10\x10\x0f\x0f\r".to_vec()),
    ]);
    let mut editor = Editor::new(isolated_config(), terminal, history);
    editor
        .load_inputrc_str(r#""\C-o": forward-search-history"#)
        .unwrap();
    // The second search starts on bar old, three steps from the draft.
    for _ in 0..2 {
        assert_eq!(
            editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
            ReadlineResult::Line(b"foo new".to_vec())
        );
        assert_eq!(editor.history().where_history(), 2);
    }
}

#[test]
fn consecutive_reads_start_history_navigation_at_the_unsaved_end() {
    // GNU readline() starts every read at the unsaved end, before startup
    // hooks run: the second read sees position 4 in pre_input and Ctrl-P
    // selects the newest entry even though the first read left the cursor
    // on entry 2. No manual cursor reset between the reads.
    struct CursorRecorder {
        positions: Vec<usize>,
    }
    impl Hooks for CursorRecorder {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            self.positions.push(editor.history().where_history());
        }
    }
    let mut history = History::new();
    for entry in ["foo old", "bar old", "foo new", "bar new"] {
        history.push(entry);
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x12foo\r".to_vec()),
        TerminalEvent::Bytes(b"\x10\r".to_vec()),
    ]);
    let mut editor = Editor::new(isolated_config(), terminal, history);
    let mut hooks = CursorRecorder {
        positions: Vec::new(),
    };
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"foo new".to_vec())
    );
    assert_eq!(editor.history().where_history(), 2);
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"bar new".to_vec())
    );
    assert_eq!(hooks.positions, vec![4, 4]);
}

#[test]
fn incremental_search_starts_from_history_cursor() {
    // Backward from the middle searches before the cursor (patch 0 Bash 5.3
    // PTY oracle): Up Up lands on `beta`, so `C-r alpha RET` finds
    // `alpha one`, not `alpha two` from the end. Forward cases share the
    // same oracle.
    for (name, reads, inputrc, expected) in [
        (
            "backward-from-middle",
            &[
                b"\x10\x10".as_slice(),
                b"\x12".as_slice(),
                b"alpha".as_slice(),
                b"\r".as_slice(),
            ][..],
            None,
            &b"alpha one"[..],
        ),
        (
            "forward-from-end",
            &[b"\x0f".as_slice(), b"alpha".as_slice(), b"\r".as_slice()][..],
            Some(r#""\C-o": forward-search-history"#),
            &b""[..],
        ),
        (
            "forward-from-middle",
            &[
                b"\x10\x10".as_slice(),
                b"\x0f".as_slice(),
                b"alpha".as_slice(),
                b"\r".as_slice(),
            ][..],
            Some(r#""\C-o": forward-search-history"#),
            &b"alpha two"[..],
        ),
    ] {
        let mut history = History::new();
        history.push("alpha one");
        history.push("beta");
        history.push("alpha two");
        history.reset_cursor();
        let events = reads
            .iter()
            .map(|read| TerminalEvent::Bytes(read.to_vec()))
            .collect();
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(isolated_config(), terminal, history);
        if let Some(bindings) = inputrc {
            line.load_inputrc_str(bindings).unwrap();
        }
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()), "{name}");
    }
}

#[test]
fn forward_isearch_terminator_point_matches_oracle() {
    // Forward match leaves point at the match start (patch 0 Bash 5.3 PTY
    // oracle via remapped C-o to avoid PTY XOFF): Up Up lands on `beta`,
    // `C-o two C-J !` yields `alpha !two`.
    for (name, reads, expected) in [
        (
            "match",
            &[
                b"\x10\x10".as_slice(),
                b"\x0f".as_slice(),
                b"two".as_slice(),
                b"\n".as_slice(),
                b"!".as_slice(),
                b"\r".as_slice(),
            ][..],
            &b"alpha !two"[..],
        ),
        (
            "no-match",
            &[
                b"draft".as_slice(),
                b"\x0f".as_slice(),
                b"zzz".as_slice(),
                b"\n".as_slice(),
                b"!".as_slice(),
                b"\r".as_slice(),
            ][..],
            &b"draft!"[..],
        ),
    ] {
        let mut history = History::new();
        history.push("alpha one");
        history.push("beta");
        history.push("alpha two");
        history.reset_cursor();
        let events = reads
            .iter()
            .map(|read| TerminalEvent::Bytes(read.to_vec()))
            .collect();
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(isolated_config(), terminal, history);
        line.load_inputrc_str(r#""\C-o": forward-search-history"#)
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()), "{name}");
    }
}

#[test]
fn vi_search_starts_from_history_cursor_with_literal_query() {
    // GNU vi `/` searches backward and `?` searches forward as
    // non-incremental search (patch 0 Bash 5.3 PTY oracle): the prompt
    // shows `/query`/`?query`, Enter executes, and backward search skips
    // the history cursor. `kk` lands on `beta`, so `/alpha` finds
    // `alpha one` while
    // `?alpha` finds `alpha two`; from the end `/alpha` finds `alpha two`
    // and `?alpha` finds nothing and keeps the empty line.
    for (key, from_mid, expected) in [
        ("/", false, "alpha two"),
        ("?", false, ""),
        ("/", true, "alpha one"),
        ("?", true, "alpha two"),
    ] {
        let mut history = History::new();
        history.push("alpha one");
        history.push("beta");
        history.push("alpha two");
        history.reset_cursor();
        let mut events = vec![TerminalEvent::Bytes(b"\x1b".to_vec())];
        if from_mid {
            events.push(TerminalEvent::Bytes(b"kk".to_vec()));
        }
        events.push(TerminalEvent::Bytes(key.as_bytes().to_vec()));
        events.push(TerminalEvent::Bytes(b"alpha".to_vec()));
        events.push(TerminalEvent::Bytes(b"\r".to_vec()));
        events.push(TerminalEvent::Bytes(b"\r".to_vec()));
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(isolated_config(), terminal, history);
        line.load_inputrc_str("set editing-mode vi").unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "key={key:?} from_mid={from_mid}"
        );
    }
}

#[test]
fn non_incremental_search_again_uses_completed_search_across_reads() {
    // GNU retains the completed search across prompts: searching for `foo`
    // finds `foo new`, and repeating the search on the next prompt finds the
    // older `foo old` instead of dinging on an empty line.
    let mut history = History::new();
    history.push("foo old");
    history.push("foo new");
    history.reset_cursor();
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"foo".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, history);
    line.load_inputrc_str(
        "\"\\C-o\": non-incremental-reverse-search-history\n\"\\C-]\": non-incremental-reverse-search-history-again",
    )
    .unwrap();
    let first = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(first, ReadlineResult::Line(b"foo new".to_vec()));

    *line.terminal_mut() = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x1d]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let second = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(second, ReadlineResult::Line(b"foo old".to_vec()));
}

#[test]
fn excessive_forward_search_rollback_preserves_point() {
    let mut history = History::new();
    history.push("alpha one");
    history.push("alpha two");
    history.push("alpha three");
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10, 0x10, 0x10]),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(vec![0x0b]),
        TerminalEvent::Bytes(b"alpha".to_vec()),
        TerminalEvent::Bytes(vec![0x02]),
        TerminalEvent::Bytes(vec![0x1b, b'5', 0x1e]),
        TerminalEvent::Bytes(b"Z".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, history);
    line.load_inputrc_str("set history-preserve-point on\n\"\\C-^\": history-search-forward")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("alphZa three".as_bytes().to_vec())
    );
}
