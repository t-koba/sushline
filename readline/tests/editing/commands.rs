use super::*;

#[test]
fn batched_input_after_an_accepted_line_continues_in_the_next_read() {
    // GNU Readline keeps the bytes that follow an accepted line in its input
    // stream, so a batch that carries two lines feeds the next read.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"one\rtwo\r".to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"one".to_vec())
    );
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"two".to_vec())
    );
}

#[test]
fn batched_text_is_drawn_once() {
    // GNU Readline processes the input that is available as one batch and
    // redisplays once, so a pasted line is drawn in one step.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"abc\r".to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    assert_eq!(
        line.read_line(Prompt::new("P>"), &mut ()).unwrap(),
        ReadlineResult::Line(b"abc".to_vec())
    );
    assert_eq!(
        line.terminal().out.matches("P>").count(),
        2,
        "the batch is drawn once: {:?}",
        line.terminal().out
    );
}

#[test]
fn copy_forward_word_excludes_skipped_leading_whitespace() {
    let mut keys = b"one/two three four\x01".to_vec();
    keys.extend_from_slice(&[0x06; 7]);
    keys.extend_from_slice(b"\x0f\x05\x19X\r");
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str(r#""\C-o": copy-forward-word"#)
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(
        result,
        ReadlineResult::Line(b"one/two three fourthreeX".to_vec())
    );
}

#[test]
fn copy_word_commands_honor_signed_numeric_arguments() {
    let cases: &[(&str, &str, &[u8], &str, usize)] = &[
        (
            "backward plain",
            "copy-backward-word",
            b"",
            "one/two three fourtwoX",
            0,
        ),
        (
            "backward positive two",
            "copy-backward-word",
            b"\x1b2",
            "one/two three fourone/twoX",
            0,
        ),
        (
            "backward negative one",
            "copy-backward-word",
            b"\x1b-1",
            "one/two three fourthreeX",
            0,
        ),
        (
            "backward zero",
            "copy-backward-word",
            b"\x1b0",
            "one/two three fourX",
            1,
        ),
        (
            "forward positive two",
            "copy-forward-word",
            b"\x1b2",
            "one/two three fourthree fourX",
            0,
        ),
        (
            "forward negative one",
            "copy-forward-word",
            b"\x1b-1",
            "one/two three fourtwoX",
            0,
        ),
        (
            "forward zero",
            "copy-forward-word",
            b"\x1b0",
            "one/two three fourX",
            1,
        ),
    ];

    for (name, command, argument, expected, expected_bells) in cases {
        let mut keys = b"one/two three four\x01".to_vec();
        keys.extend_from_slice(&[0x06; 7]);
        keys.extend_from_slice(argument);
        keys.extend_from_slice(b"\x0f\x05\x19X\r");
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(&format!(r#""\C-o": {command}"#))
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();

        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{name}"
        );
        assert_eq!(
            line.terminal().out.matches('\u{7}').count(),
            *expected_bells,
            "{name}"
        );
    }
}

#[test]
fn negative_arguments_match_readline_line_kill_case_and_transpose_rules() {
    for (name, reads, kill_line, expected) in [
        (
            "kill-line",
            &[
                &b"abcde"[..],
                &b"\x02\x02"[..],
                &b"\x1b-\x0b"[..],
                &b"\r"[..],
            ][..],
            false,
            &b"de"[..],
        ),
        (
            "backward-kill",
            &[
                &b"abcde"[..],
                &b"\x02\x02"[..],
                &b"\x1b-"[..],
                &[0x0f][..],
                &b"\r"[..],
            ][..],
            true,
            &b"abc"[..],
        ),
        (
            "upcase",
            &[&b"foo bar"[..], &b"\x1b-\x1bu"[..], &b"\r"[..]][..],
            false,
            &b"foo BAR"[..],
        ),
        (
            "transpose",
            &[&b"ab"[..], &b"\x1b-\x14"[..], &b"\r"[..]][..],
            false,
            &b"ba"[..],
        ),
    ] {
        let events = reads
            .iter()
            .map(|read| TerminalEvent::Bytes(read.to_vec()))
            .collect();
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        if kill_line {
            line.load_inputrc_str(r#""\C-o": backward-kill-line"#)
                .unwrap();
        }
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()), "{name}");
    }
}

#[test]
fn overwrite_mode_argument_and_backspace_matches_gnu_boundaries() {
    for (name, keys, expected) in [
        (
            "counted backspace and yank",
            b"abcd\x02\x0f\x1b2\x7f\x19\r".as_slice(),
            "abc  d",
        ),
        (
            "undo blank over blank",
            b"a  bc\x01\x06\x06\x0f\x7f\x1fX\r".as_slice(),
            "a Xbc",
        ),
        ("undo past end", b"a\x01\x0fXYZ\x1f\r".as_slice(), "XY"),
        (
            "undo counted replacement",
            b"abcd\x01\x0fX\x1b3Y\x1fZ\r".as_slice(),
            "XZcd",
        ),
        ("at end", b"ab\x0f\x7f\x1b0\x0fc\r".as_slice(), "ac"),
        (
            "interior",
            b"ab\x01\x06\x0f\x7f\x1b0\x0fc\r".as_slice(),
            "c b",
        ),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str("\"\\C-o\": overwrite-mode").unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{name}"
        );
    }
}

#[test]
fn byte_oriented_editing_uses_raw_byte_boundaries() {
    let emacs_delete_or_list = "set byte-oriented on\n\"\\C-o\": delete-char-or-list";
    let emacs_forward_backward = "set byte-oriented on\n\"\\C-o\": forward-backward-delete-char";
    let emacs_overwrite = "set byte-oriented on\n\"\\C-o\": overwrite-mode";
    let vi = "set editing-mode vi\nset byte-oriented on";
    let cases: Vec<(&str, &str, Vec<u8>, Vec<u8>)> = vec![
        (
            "emacs delete-char-or-list",
            emacs_delete_or_list,
            b"a\xc3\xa9\x01\x06\x0f\r".to_vec(),
            vec![0x61, 0xa9],
        ),
        (
            "emacs forward-backward-delete-char",
            emacs_forward_backward,
            b"a\xc3\xa9\x0f\r".to_vec(),
            vec![0x61, 0xc3],
        ),
        (
            "emacs overwrite backspace at end",
            emacs_overwrite,
            b"a\xc3\xa9\x0f\x7f\r".to_vec(),
            vec![0x61, 0xc3],
        ),
        (
            "emacs overwrite backspace interior",
            emacs_overwrite,
            b"a\xc3\xa9 b\x01\x06\x06\x0f\x7f\r".to_vec(),
            vec![0x61, 0x20, 0xa9, 0x20, 0x62],
        ),
        (
            "vi append",
            vi,
            b"\xc3\xa9a\x1b0aZ\r".to_vec(),
            vec![0xc3, 0x5a, 0xa9, 0x61],
        ),
        (
            "vi delete to end",
            vi,
            b"\xc3\xa9a\x1bDiZ\r".to_vec(),
            vec![0xc3, 0x5a, 0xa9],
        ),
        (
            "vi redo append and clamp",
            vi,
            b"\xc3\xa9\x1b0a\xe3\x81\x82\x1b0.iY\r".to_vec(),
            vec![0xc3, 0xe3, 0x81, 0x59, 0x82, 0xe3, 0x81, 0x82, 0xa9],
        ),
        (
            "vi undo clamp",
            vi,
            b"a\xc3\xa9\x1bxuiY\r".to_vec(),
            vec![0x61, 0xc3, 0x59, 0xa9],
        ),
    ];
    for (name, inputrc, keys, expected) in cases {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected), "{name}");
    }
}

#[test]
fn numeric_backward_delete_char_kills_for_yank() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcd".to_vec()),
        TerminalEvent::Bytes(b"\x1b2\x7f".to_vec()),
        TerminalEvent::Bytes(b"\x19".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abcd".as_bytes().to_vec()));

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcd".to_vec()),
        TerminalEvent::Bytes(b"\x02\x02".to_vec()),
        TerminalEvent::Bytes(b"\x1b-\x7f".to_vec()),
        TerminalEvent::Bytes(b"\x19".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abcd".as_bytes().to_vec()));
}

#[test]
fn numeric_argument_char_deletion_cases() {
    for (name, command, keys, expected) in [
        (
            "forward_backward interior positive",
            "forward-backward-delete-char",
            b"abcdef\x01\x06\x06\x1b3\x0f\r".as_slice(),
            "abf",
        ),
        (
            "forward_backward interior zero",
            "forward-backward-delete-char",
            b"abcdef\x01\x06\x06\x1b0\x0f\r".as_slice(),
            "abcdef",
        ),
        (
            "forward_backward interior negative",
            "forward-backward-delete-char",
            b"abcdef\x01\x06\x06\x1b-1\x0f\r".as_slice(),
            "acdef",
        ),
        (
            "forward_backward interior overrun",
            "forward-backward-delete-char",
            b"abcdef\x01\x06\x06\x1b5\x0f\r".as_slice(),
            "ab",
        ),
        (
            "forward_backward interior uncounted",
            "forward-backward-delete-char",
            b"abcdef\x01\x06\x06\x0f\r".as_slice(),
            "abdef",
        ),
        (
            "forward_backward eol positive",
            "forward-backward-delete-char",
            b"abcdef\x1b3\x0f\r".as_slice(),
            "abc",
        ),
        (
            "forward_backward eol zero",
            "forward-backward-delete-char",
            b"abcdef\x1b0\x0f\r".as_slice(),
            "abcdef",
        ),
        (
            "forward_backward eol negative",
            "forward-backward-delete-char",
            b"abcdef\x1b-1\x0f\r".as_slice(),
            "abcdef",
        ),
        (
            "forward_backward eol uncounted",
            "forward-backward-delete-char",
            b"abcdef\x0f\r".as_slice(),
            "abcde",
        ),
        (
            "forward_backward interior positive yank",
            "forward-backward-delete-char",
            b"abcdef\x01\x06\x06\x1b3\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "forward_backward interior negative yank",
            "forward-backward-delete-char",
            b"abcdef\x01\x06\x06\x1b-1\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "forward_backward eol positive yank",
            "forward-backward-delete-char",
            b"abcdef\x1b3\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "forward_backward eol negative yank",
            "forward-backward-delete-char",
            b"abcdef\x1b-1\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "forward_backward zero yank",
            "forward-backward-delete-char",
            b"abcdef\x01\x06\x06\x1b0\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "forward_backward interior uncounted yank",
            "forward-backward-delete-char",
            b"abcdef\x01\x06\x06\x0f\x19\r".as_slice(),
            "abdef",
        ),
        (
            "forward_backward eol uncounted yank",
            "forward-backward-delete-char",
            b"abcdef\x0f\x19\r".as_slice(),
            "abcde",
        ),
        (
            "delete_char_or_list positive",
            "delete-char-or-list",
            b"abcdef\x01\x06\x06\x1b3\x0f\r".as_slice(),
            "abf",
        ),
        (
            "delete_char_or_list zero",
            "delete-char-or-list",
            b"abcdef\x01\x06\x06\x1b0\x0f\r".as_slice(),
            "abcdef",
        ),
        (
            "delete_char_or_list negative",
            "delete-char-or-list",
            b"abcdef\x01\x06\x06\x1b-1\x0f\r".as_slice(),
            "acdef",
        ),
        (
            "delete_char_or_list uncounted",
            "delete-char-or-list",
            b"abcdef\x01\x06\x06\x0f\r".as_slice(),
            "abdef",
        ),
        (
            "delete_char_or_list positive yank",
            "delete-char-or-list",
            b"abcdef\x01\x06\x06\x1b3\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "delete_char_or_list negative yank",
            "delete-char-or-list",
            b"abcdef\x01\x06\x06\x1b-1\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "delete_char_or_list zero yank",
            "delete-char-or-list",
            b"abcdef\x01\x06\x06\x1b0\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "delete_char_or_list uncounted yank",
            "delete-char-or-list",
            b"abcdef\x01\x06\x06\x0f\x19\r".as_slice(),
            "abdef",
        ),
    ] {
        let inputrc = format!("\"\\C-o\": {command}");
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(&inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{name}"
        );
    }
}

#[test]
fn numeric_delete_char_kills_for_yank() {
    // Explicit positive count deletes forward and saves the text for yank.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcd".to_vec()),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(b"\x1b2\x04".to_vec()),
        TerminalEvent::Bytes(b"\x19".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abcd".as_bytes().to_vec()));

    // Explicit negative count deletes backward and saves the text for yank.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcd".to_vec()),
        TerminalEvent::Bytes(b"\x02\x02".to_vec()),
        TerminalEvent::Bytes(b"\x1b-\x04".to_vec()),
        TerminalEvent::Bytes(b"\x19".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abcd".as_bytes().to_vec()));

    // Consecutive counted kills concatenate in both directions before yank.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcd".to_vec()),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(b"\x1b1\x04\x1b1\x04".to_vec()),
        TerminalEvent::Bytes(b"\x19".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abcd".as_bytes().to_vec()));

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcd".to_vec()),
        TerminalEvent::Bytes(b"\x1b-\x04\x1b-\x04".to_vec()),
        TerminalEvent::Bytes(b"\x19".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abcd".as_bytes().to_vec()));

    // Uncounted delete-char stays a plain deletion: yank finds no kill.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcd".to_vec()),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(vec![0x04]),
        TerminalEvent::Bytes(b"\x19".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("bcd".as_bytes().to_vec()));
}

#[test]
fn byte_commands_move_over_utf8_codepoints_inside_grapheme_clusters() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes("e\u{301}x".as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x02]),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"Y".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": backward-byte").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(vec![101, 204, 89, 129, 120]));
}

#[test]
fn yank_bell_and_replace_cases() {
    for (name, reads, inputrc, expected, expect_bell, message) in [
        (
            "stray-yank-pop",
            &[&b"abc"[..], &[0x1d][..], &b"\r"[..]][..],
            Some(r#""\C-]": yank-pop"#),
            &b"abc"[..],
            true,
            "stray yank-pop must bell",
        ),
        (
            "valid-yank-pop",
            &[&b"one\x15two\x15X\x19\x1d\r"[..]][..],
            Some(r#""\C-]": yank-pop"#),
            &b"Xtwoone"[..],
            false,
            "valid yank-pop must not bell",
        ),
        (
            "empty-yank",
            &[&[0x19][..], &b"\r"[..]][..],
            None,
            &b""[..],
            true,
            "empty yank must bell",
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
        assert_eq!(
            line.terminal().out.contains('\x07'),
            expect_bell,
            "{message}: {name}"
        );
    }
}

#[test]
fn transpose_chars_uses_counted_target_and_endpoint_rules() {
    // MemoryTerminal cases complement the paired PTY fixtures by exercising
    // the editor's numeric target and cursor movement locally.
    let cases: &[(&str, &[u8], &[u8], &str)] = &[
        ("abcd", b"\x01\x06", b"\x1b3\x0f\x1fX\r", "aXbcd"),
        ("aaa", b"", b"\x0f\x1fX\r", "aaXa"),
        (
            "one two three four",
            b"\x01\x06\x06\x06",
            b"\x1b2\x0fX\r",
            "on teXwo three four",
        ),
        (
            "one two three four",
            b"\x01\x06\x06\x06",
            b"\x1b-1\x0fX\r",
            "oneX two three four",
        ),
        (
            "one two three four",
            b"",
            b"\x1b-1\x0fX\r",
            "one two three foruX",
        ),
        (
            "one two three four",
            b"",
            b"\x1b0\x0fX\r",
            "one two three fourX",
        ),
        (
            "abcdefghij",
            b"\x01\x06\x06\x06\x06\x06\x06\x06\x06",
            b"\x1b4\x0fX\r",
            "abcdefgijhX",
        ),
    ];
    for (initial, point_keys, command_keys, expected) in cases {
        let mut keys = initial.as_bytes().to_vec();
        keys.extend_from_slice(point_keys);
        keys.extend_from_slice(command_keys);
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str("\"\\C-o\": transpose-chars").unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.as_bytes().to_vec()));
    }
}

#[test]
fn transpose_words_uses_counted_targets_and_signed_arguments() {
    let cases: &[(&str, Option<usize>, &[u8], &str)] = &[
        ("one one", None, b"\x0f\x1fX\r", "one oneX"),
        (
            "one two three four",
            Some(3),
            b"\x1b2\x0fX\r",
            "three two oneX four",
        ),
        (
            "one two three four",
            Some(3),
            b"\x1b-1\x0fX\r",
            "oneX two three four",
        ),
        (
            "one two three four",
            Some(7),
            b"\x1b2\x0fX\r",
            "one four three twoX",
        ),
        (
            "one two three four",
            None,
            b"\x1b2\x0fX\r",
            "one four three twoX",
        ),
        (
            "one two three four",
            None,
            b"\x1b-1\x0fX\r",
            "one two three fourX",
        ),
        (
            "one two three four",
            None,
            b"\x1b0\x0fX\r",
            "one two three fourX",
        ),
    ];
    for (initial, position, command_keys, expected) in cases {
        let mut keys = initial.as_bytes().to_vec();
        if let Some(forward_chars) = position {
            keys.push(0x01);
            keys.extend(std::iter::repeat_n(0x06, *forward_chars));
        }
        keys.extend_from_slice(command_keys);
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str("\"\\C-o\": transpose-words").unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.as_bytes().to_vec()));
    }
}

#[test]
fn argument_consuming_commands_leave_no_prefix_for_next_command() {
    // M-2 <command> must not leak the prefix into the next command:
    // the following backward-char moves one step, so Q lands before f.
    for (name, middle, inputrc, expect_bell) in [
        ("delete-horizontal-space", &b"\x1b2\x1b\\"[..], None, false),
        (
            "yank-pop",
            &b"\x1b2\x1d"[..],
            Some("\"\\C-]\": yank-pop"),
            false,
        ),
        ("yank-empty", &b"\x1b2\x19"[..], None, true),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"abcdef".to_vec()),
            TerminalEvent::Bytes(middle.to_vec()),
            TerminalEvent::Bytes(vec![0x02]),
            TerminalEvent::Bytes(b"Q\r".to_vec()),
        ]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        if let Some(bindings) = inputrc {
            line.load_inputrc_str(bindings).unwrap();
        }
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(b"abcdeQf".to_vec()), "{name}");
        if expect_bell {
            assert!(
                line.terminal().out.contains('\x07'),
                "empty yank must bell: {name}"
            );
        }
    }
}

#[test]
fn ignored_prefix_commands_consume_numeric_argument() {
    // One probe per ignored-argument class (movement/kill/history/editing):
    // each command must consume M-2 so the following backward-char moves
    // one step, regardless of whether the command itself moves point.
    type Case<'a> = (&'a str, Vec<u8>, Option<&'a str>, &'a [u8]);
    let cases: &[Case<'_>] = &[
        // C-x C-x with no explicit mark defaults the mark to buffer start.
        ("exchange", b"\x1b2\x18\x18".to_vec(), None, b"Qabcdef"),
        // M-& tilde-expand with no tilde word (editing).
        ("tilde", b"\x1b2\x1b&".to_vec(), None, b"abcdeQf"),
        // M-< history-beginning with empty history (history nav).
        ("history", b"\x1b2\x1b<".to_vec(), None, b"abcdeQf"),
        // M-w copy-region-as-kill with no region (kill).
        (
            "copy-region",
            b"\x1b2\x1bw".to_vec(),
            Some("\"\\ew\": copy-region-as-kill"),
            b"abcdeQf",
        ),
    ];
    for (name, prefix, inputrc, expected) in cases {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"abcdef".to_vec()),
            TerminalEvent::Bytes(prefix.clone()),
            TerminalEvent::Bytes(vec![0x02]),
            TerminalEvent::Bytes(b"Q\r".to_vec()),
        ]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        if let Some(bindings) = inputrc {
            line.load_inputrc_str(bindings).unwrap();
        }
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.to_vec()),
            "case {name} leaked its numeric argument"
        );
    }
}

#[test]
fn undo_groups_single_byte_inserts_up_to_twenty_chars() {
    // GNU rl_insert_text concatenates only single-byte inserts up to 20 chars;
    // verified against the patch 0 baseline (Bash 5.3 PTY oracle): 21/25 a's
    // leave 20 after one undo, 20a+é leaves 20 because the complete multibyte
    // char opens its own entry (past the 20-byte cap either way).
    for (typed, after_one_undo) in [
        ("a".repeat(20), "".to_string()),
        ("a".repeat(21), "a".repeat(20)),
        ("a".repeat(25), "a".repeat(20)),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(typed.as_bytes().to_vec()),
            TerminalEvent::Bytes(vec![0x1f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(after_one_undo.as_bytes().to_vec()),
            "typed {typed:?}"
        );
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a".repeat(25).to_vec()),
        TerminalEvent::Bytes(vec![0x1f]),
        TerminalEvent::Bytes(vec![0x1f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"".to_vec()));

    let typed = format!("{}é", "a".repeat(20));
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(typed.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![0x1f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("a".repeat(20).as_bytes().to_vec())
    );
}

#[test]
fn undo_point_and_grouping_cases() {
    for (name, keys, inputrc, expected) in [
        (
            "earlier-insert",
            &b"aaa\x01a\x1fX\r"[..],
            None,
            &b"Xaaa"[..],
        ),
        ("insert-after-end", &b"aaa\x05a\x1fX\r"[..], None, &b"X"[..]),
        (
            "overwrite-after-motion",
            &b"abcdef\x01\x06\x06\x06\x10X\x02\x06Y\x1f\r"[..],
            Some(r#""\C-p": overwrite-mode"#),
            &b"abcXef"[..],
        ),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        if let Some(bindings) = inputrc {
            line.load_inputrc_str(bindings).unwrap();
        }
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()), "{name}");
    }
}

#[test]
fn undo_short_multibyte_run_splits_like_gnu() {
    // GNU `rl_insert_text` groups only single-byte inserts: `a` stays in one
    // entry while the complete `é` char opens its own, so one undo leaves
    // `a`. Verified against the patch 0 baseline (Bash 5.3 PTY oracle).
    // Incomplete UTF-8 leads buffer across events like a keymap prefix, so
    // torn reads assemble before grouping and agree with batched reads.
    for (name, reads) in [
        (
            "batched",
            &["a\u{e9}".as_bytes(), &[0x1f][..], &b"\r"[..]][..],
        ),
        (
            "split",
            &[&b"a"[..], "\u{e9}".as_bytes(), &[0x1f][..], &b"\r"[..]][..],
        ),
        (
            "torn",
            &[&b"a"[..], &[0xc3][..], &[0xa9][..], &[0x1f][..], &b"\r"[..]][..],
        ),
    ] {
        let events = reads
            .iter()
            .map(|read| TerminalEvent::Bytes(read.to_vec()))
            .collect();
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str("set input-meta on").unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(b"a".to_vec()), "{name}");
    }
}

#[test]
fn undo_numeric_arg_multi_insert_opens_own_entry() {
    // `ab` groups, `M-5 a` (count != 1) commits it first, so one undo leaves
    // `ab` and a second undo leaves the empty line.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"ab".to_vec()),
        TerminalEvent::Bytes(b"\x1b5a".to_vec()),
        TerminalEvent::Bytes(vec![0x1f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"ab".to_vec()));

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"ab".to_vec()),
        TerminalEvent::Bytes(b"\x1b5a".to_vec()),
        TerminalEvent::Bytes(vec![0x1f]),
        TerminalEvent::Bytes(vec![0x1f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"".to_vec()));
}

#[test]
fn undo_distinguishes_a_quoted_key_from_a_multi_byte_paste() {
    // A terminal event is not an edit boundary. Ctrl-V quotes only X;
    // the following Y is typed normally, even when both arrive together.
    for (prefix, suffix, expected) in [
        (b"\x16".as_slice(), b"".as_slice(), ""),
        (b"\x1b[200~", b"\x1b[201~", "ab"),
    ] {
        let events = [b"ab", prefix, b"XY", suffix, b"\x1f\r"]
            .into_iter()
            .filter(|bytes| !bytes.is_empty())
            .map(|bytes| TerminalEvent::Bytes(bytes.to_vec()))
            .collect();
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.as_bytes().to_vec()));
    }
}

#[test]
fn tab_insert_honors_numeric_argument() {
    for (keys, expected) in [
        (b"a\x1b3\x0fb\r".as_slice(), "a\t\t\tb"),
        (b"a\x1b0\x0fb\r".as_slice(), "ab"),
        (b"a\x1b-\x0fb\r".as_slice(), "ab"),
        (b"a\x0fb\r".as_slice(), "a\tb"),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str("\"\\C-o\": tab-insert").unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.as_bytes().to_vec()));
    }
}

#[test]
fn explicit_inserts_group_together_but_not_with_overwrites() {
    for (keys, expected) in [
        (b"ab\t\x16X\x1f\r".as_slice(), ""),
        (b"ab\x01\x10X\t\x16Y\x1f\r", "Xb"),
        (b"ab\x01\x10\t\x16YX\x1f\r", "\tYab"),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str("\"\\C-i\": tab-insert\n\"\\C-p\": overwrite-mode")
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.as_bytes().to_vec()));
    }
}

#[test]
fn clearing_prefix_commands_consume_numeric_argument() {
    // revert-line and undo empty the line; a leaked M-2 would double the
    // following self-insert (QQ instead of Q).
    for (name, keys) in [
        ("revert-line", &b"\x1b2\x1br"[..]),
        ("undo", &b"\x1b2\x1f"[..]),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"abcdef".to_vec()),
            TerminalEvent::Bytes(keys.to_vec()),
            TerminalEvent::Bytes(b"Q\r".to_vec()),
        ]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(b"Q".to_vec()), "{name}");
    }
}

#[test]
fn numeric_argument_survives_prefix_commands() {
    // M-2 C-q x repeats the quoted literal.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1b2\x11".to_vec()),
        TerminalEvent::Bytes(b"x".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"xx".to_vec()));

    // M-2 C-f still moves two steps.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcdef".to_vec()),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(b"\x1b2\x06".to_vec()),
        TerminalEvent::Bytes(b"Q\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"abQcdef".to_vec()));
}
