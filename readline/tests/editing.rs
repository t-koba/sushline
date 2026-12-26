mod common;

use common::MemoryTerminal;
use readline::{
    CommandContext, CommandEditor, Config, Edit, EditingMode, Editor, History, HookAccess,
    HookEditor, Hooks, InputrcPath, KeyMapName, LineExpansionContext, Prompt, ReadlineResult,
    SpellCorrectionContext, StartupEditor, TerminalEvent,
};

fn isolated_config() -> Config {
    Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    }
}

struct EditingHook;

impl Hooks for EditingHook {
    fn version(&mut self, _editor: &mut HookEditor<'_>) -> Option<String> {
        Some("GNU bash, version test".to_string())
    }

    fn edit_and_execute(&mut self, line: &[u8], _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
        let mut out = line.to_vec();
        out.extend_from_slice(b" edited");
        Some(out)
    }

    fn expand_line(
        &mut self,
        context: LineExpansionContext<'_>,
        _editor: &mut HookEditor<'_>,
    ) -> Option<Edit> {
        let mut out = b"expanded ".to_vec();
        out.extend_from_slice(context.line);
        Some(Edit {
            line: Some(out),
            point: None,
            mark: None,
        })
    }

    fn tty_status(&mut self, _editor: &mut HookEditor<'_>) -> Option<String> {
        Some("speed 9600 baud".to_string())
    }

    fn spell_correct(
        &mut self,
        context: SpellCorrectionContext<'_>,
        _editor: &mut HookEditor<'_>,
    ) -> Option<Vec<u8>> {
        (context.word == b"teh").then(|| b"the".to_vec())
    }
}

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
fn bind_x_hook_can_update_line_point_and_mark() {
    struct BoundCommandHook;

    impl Hooks for BoundCommandHook {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(context.command, "rewrite");
            assert_eq!(context.line, b"abc");
            assert_eq!(context.point, 3);
            assert_eq!(context.mark, None);
            editor.apply_edit(Edit {
                line: Some(b"aXYZc".to_vec()),
                point: Some(4),
                mark: Some(Some(1)),
            });
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\x17\r".to_vec()),
    ]);
    let mut hooks = BoundCommandHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.bind_api()
        .bind_application_command("\"\\C-o\"", "rewrite")
        .unwrap();
    line.load_inputrc_str(r#""\C-w": kill-region"#).unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"ac".to_vec()));
}

#[test]
fn bound_command_message_placement_cases() {
    struct Widget(bool);
    impl Hooks for Widget {
        fn on_command(&mut self, _context: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.message("first note");
            if self.0 {
                editor.list_completions();
            } else {
                editor.force_display_update();
            }
            editor.message("second note");
            editor.accept_line();
        }
    }
    for (name, listing) in [("noop-listing", true), ("forced-redisplay", false)] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f\r".to_vec())]);
        let config = Config {
            auto_add_history: true,
            ..isolated_config()
        };
        let mut line = Editor::new(config, terminal, History::new());
        line.load_inputrc_str("set disable-completion on").unwrap();
        line.bind_api()
            .bind_application_command(r#""\C-o""#, "widget")
            .unwrap();
        let mut widget = Widget(listing);
        let result = line.read_line(Prompt::new("> "), &mut widget).unwrap();
        assert_eq!(result, ReadlineResult::Line(Vec::new()), "{name}");
        let output = &line.terminal().out;
        assert!(output.contains("first note\r\n"), "{output:?} {name}");
        if listing {
            assert!(
                output.contains("second note\r\n")
                    && !output.contains("\x07\r\nsecond note")
                    && !output.contains("first note\r\n\r\n"),
                "a no-op listing between messages must not insert a blank line: {output:?}"
            );
        } else {
            assert!(
                output.contains("second note\r\n") && !output.contains("> second note"),
                "after a forced redisplay the second message must move below the line again, not append to the prompt: {output:?}"
            );
        }
    }
}

#[test]
fn bound_command_inserts_displays_and_accepts() {
    struct Widget;

    impl Hooks for Widget {
        fn on_command(&mut self, _context: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.insert_text(b"b");
            editor.message("Completed the line");
            editor.accept_line();
            editor.insert_text(b"ignored");
            editor.message("Ignored message");
        }
    }

    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"ac\x02\x0fZ\r".to_vec())]);
    let config = Config {
        auto_add_history: true,
        ..isolated_config()
    };
    let mut line = Editor::new(config, terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "widget")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut Widget).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"abc".to_vec()));
    assert_eq!(line.history().len(), 1);
    assert_eq!(line.history().entries()[0].line_bytes, b"abc");
    let output = &line.terminal().out;
    assert!(
        output.ends_with("> ac\r\nCompleted the line\r\n> abc\r\n"),
        "{output:?}"
    );
    assert!(!output.contains("Ignored message"));
}

#[test]
fn application_commands_can_invoke_named_commands_in_order_with_current_context() {
    #[derive(Debug, PartialEq, Eq)]
    struct SeenCommand {
        command: String,
        line: Vec<u8>,
        point: usize,
        mark: Option<usize>,
        argument: Option<i32>,
        key: Vec<u8>,
        editing_mode: EditingMode,
        keymap: KeyMapName,
    }

    #[derive(Default)]
    struct CommandChain {
        seen: Vec<SeenCommand>,
    }

    impl Hooks for CommandChain {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            self.seen.push(SeenCommand {
                command: context.command.to_owned(),
                line: context.line.to_vec(),
                point: context.point,
                mark: context.mark,
                argument: context.argument,
                key: context.key.to_vec(),
                editing_mode: context.editing_mode,
                keymap: context.keymap,
            });
            match context.command {
                "outer" => {
                    editor.apply_edit(Edit {
                        line: None,
                        point: Some(0),
                        mark: Some(Some(0)),
                    });
                    editor.insert_text(b"A");
                    editor.invoke_application_command("middle");
                    editor.insert_text(b"D");
                }
                "middle" => {
                    editor.insert_text(b"B");
                    editor.invoke_application_command("inner");
                }
                "inner" => {
                    editor.insert_text(b"C");
                }
                _ => unreachable!("unexpected application command"),
            }
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x1b2\x0f\r".to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "outer")
        .unwrap();
    let mut hooks = CommandChain::default();

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"ABCD".to_vec())
    );
    assert_eq!(
        hooks.seen,
        vec![
            SeenCommand {
                command: "outer".to_owned(),
                line: Vec::new(),
                point: 0,
                mark: None,
                argument: Some(2),
                key: vec![0x0f],
                editing_mode: EditingMode::Emacs,
                keymap: KeyMapName::EmacsStandard,
            },
            SeenCommand {
                command: "middle".to_owned(),
                line: b"A".to_vec(),
                point: 1,
                mark: Some(0),
                argument: None,
                key: Vec::new(),
                editing_mode: EditingMode::Emacs,
                keymap: KeyMapName::EmacsStandard,
            },
            SeenCommand {
                command: "inner".to_owned(),
                line: b"AB".to_vec(),
                point: 2,
                mark: Some(0),
                argument: None,
                key: Vec::new(),
                editing_mode: EditingMode::Emacs,
                keymap: KeyMapName::EmacsStandard,
            },
        ]
    );
}

#[test]
fn application_command_context_reports_vi_editing_mode() {
    struct ModeCapture(Option<EditingMode>);

    impl Hooks for ModeCapture {
        fn on_command(&mut self, context: CommandContext<'_>, _editor: &mut CommandEditor) {
            self.0 = Some(context.editing_mode);
        }
    }

    let config = isolated_config();
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f\r".to_vec())]);
    let mut line = Editor::new(config, terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    line.bind_api_for_keymap(&KeyMapName::ViInsert)
        .unwrap()
        .bind_application_command(r#""\C-o""#, "observe-mode")
        .unwrap();
    let mut hooks = ModeCapture(None);

    assert_eq!(
        line.read_line(Prompt::new("vi> "), &mut hooks).unwrap(),
        ReadlineResult::Line(Vec::new())
    );
    assert_eq!(hooks.0, Some(EditingMode::Vi));
}

#[test]
fn application_command_reentry_handles_deep_terminating_self_chain() {
    const COMMAND_COUNT: usize = 20_000;

    struct Chain {
        calls: usize,
    }

    impl Hooks for Chain {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(context.command, "chain");
            self.calls += 1;
            if self.calls < COMMAND_COUNT {
                editor.invoke_application_command("chain");
            }
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f\r".to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "chain")
        .unwrap();
    let mut hooks = Chain { calls: 0 };

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(Vec::new())
    );
    assert_eq!(hooks.calls, COMMAND_COUNT);
}

#[test]
fn nested_application_command_acceptance_stops_the_whole_operation_chain() {
    struct CommandChain;

    impl Hooks for CommandChain {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            match context.command {
                "outer" => {
                    editor.insert_text(b"A");
                    editor.invoke_application_command("inner");
                    editor.insert_text(b"ignored outer text");
                }
                "inner" => {
                    editor.insert_text(b"B");
                    editor.accept_line();
                    editor.insert_text(b"ignored inner text");
                }
                _ => unreachable!("unexpected application command"),
            }
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x0f".to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "outer")
        .unwrap();

    assert_eq!(
        line.read_line(Prompt::new("> "), &mut CommandChain)
            .unwrap(),
        ReadlineResult::Line(b"AB".to_vec())
    );
}

#[test]
fn undo_restores_point_and_bytes_before_bound_command_insertion() {
    struct Insert;

    impl Hooks for Insert {
        fn on_command(&mut self, _context: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.insert_text(b"a");
        }
    }

    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"aaa\x01\x0f\x1fX\r".to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "insert")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut Insert).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"Xaaa".to_vec()));
}

#[test]
fn shell_word_commands_use_hook_token_spans() {
    struct ColonTokenHook;

    impl Hooks for ColonTokenHook {
        fn shell_word_spans(
            &mut self,
            line: &[u8],
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<(usize, usize)>> {
            Some(test_word_spans(line))
        }
    }

    let inputrc = r#"
"\C-o": shell-transpose-words
"\C-p": shell-backward-kill-word
"\C-t": shell-forward-word
"#;
    type Case = (&'static [u8], Option<usize>, &'static [u8], &'static str);
    let cases: &[Case] = &[
        (b"aa:bb", Some(0), b"\x14X\r", "aaX:bb"),
        (b"aa:bb", None, b"\x10\r", "aa:"),
        (b"aa:bb", None, b"\x0f\r", "bb:aa"),
        (b"aa:bb:cc", None, b"\x1b2\x10X\x19\r", "aa:Xbb:cc"),
        (b"aa:bb:cc:dd", None, b"\x1b2\x0fX\r", "aa:dd:cc:bbX"),
        (b"aa:bb:cc:dd", Some(2), b"\x1b2\x0fX\r", "cc:bb:aaX:dd"),
        (b"aa:bb:cc:dd", Some(2), b"\x1b-1\x0fX\r", "aaX:bb:cc:dd"),
        (b"aa:bb:cc:dd", None, b"\x1b-1\x0fX\r", "aa:bb:cc:ddX"),
        (b"aa:bb:cc:dd", None, b"\x1b0\x0fX\r", "aa:bb:cc:ddX"),
    ];
    for (initial, position, command_keys, expected) in cases {
        let mut keys = initial.to_vec();
        if let Some(forward_chars) = position {
            keys.push(0x01);
            keys.extend(std::iter::repeat_n(0x06, *forward_chars));
        }
        keys.extend_from_slice(command_keys);
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line
            .read_line(Prompt::new("> "), &mut ColonTokenHook)
            .unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.as_bytes().to_vec()));
    }
}

#[test]
fn negative_numeric_argument_reverses_motion_direction() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"ab".to_vec()),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(vec![0x1b, b'-']),
        TerminalEvent::Bytes(vec![0x06]),
        TerminalEvent::Bytes(b"X\r".to_vec()),
    ]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("Xab".as_bytes().to_vec()));
}

#[test]
fn unix_word_rubout_honors_positive_numeric_count() {
    let inputrc = r#""\C-o": unix-word-rubout"#;
    let prefix = b"one two three four\x01\x06\x06\x06\x06\x06\x06\x06";
    type Case = (&'static str, &'static [u8], &'static [u8], &'static str);
    let cases: &[Case] = &[
        ("positive_two", b"\x1b2", b"\x0fX\r", "X three four"),
        ("explicit_zero", b"\x1b0", b"\x0fX\r", "one X three four"),
        ("negative_one", b"\x1b-1", b"\x0fX\r", "one X three four"),
        (
            "positive_two_yank_at_eol",
            b"\x1b2",
            b"\x0f\x05\x19X\r",
            " three fourone twoX",
        ),
    ];
    for (name, argument, suffix, expected) in cases {
        let mut keys = prefix.to_vec();
        keys.extend_from_slice(argument);
        keys.extend_from_slice(suffix);
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{name}"
        );
    }
}

#[test]
fn unix_filename_rubout_honors_positive_numeric_count() {
    let inputrc = r#""\C-o": unix-filename-rubout"#;
    let prefix = b"one/two three four\x01\x06\x06\x06\x06\x06\x06\x06";
    let cases: &[(&str, &[u8], &str)] = &[
        ("plain", b"", "one/ three fourtwoX"),
        ("positive_two", b"\x1b2", " three fourone/twoX"),
        ("explicit_zero", b"\x1b0", "one/ three fourtwoX"),
        ("negative_one", b"\x1b-1", "one/ three fourtwoX"),
    ];
    for (name, argument, expected) in cases {
        let mut keys = prefix.to_vec();
        keys.extend_from_slice(argument);
        keys.extend_from_slice(b"\x0f\x05\x19X\r");
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys)]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{name}"
        );
        assert_eq!(line.terminal().out.matches('\u{7}').count(), 0, "{name}");
    }
}

#[test]
fn editing_word_breaks_hook_controls_word_commands() {
    struct WordBreakHook;

    impl Hooks for WordBreakHook {
        fn editing_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(b" \t\n".to_vec())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"one two-three".to_vec()),
        TerminalEvent::Bytes(vec![0x17]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = WordBreakHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line("one ".as_bytes().to_vec()));
}

#[test]
fn editing_word_breaks_hook_preserves_special_break_bytes() {
    struct BreakHook(Vec<u8>);
    impl Hooks for BreakHook {
        fn editing_word_breaks(&mut self, _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            Some(self.0.clone())
        }
    }
    for (name, input, breaks, expected) in [
        (
            "non-utf8",
            vec![b'a', 0xff, b'b'],
            vec![0xff],
            vec![b'a', 0xff],
        ),
        (
            "multibyte",
            vec![b'a', 0xc3, 0xa9, b'b'],
            "é".as_bytes().to_vec(),
            vec![b'a', 0xc3, 0xa9],
        ),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(input),
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut hooks = BreakHook(breaks);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(r#""\C-o": backward-kill-word"#)
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected), "{name}");
    }
}

#[test]
fn editing_word_breaks_edit_cancels_word_motion() {
    struct EditingBreaksHook;
    impl Hooks for EditingBreaksHook {
        fn editing_word_breaks(&mut self, editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            editor.insert_text(b"!");
            Some(b" ".to_vec())
        }
    }
    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"one two\x1bbX\r".to_vec())]);
    let mut hooks = EditingBreaksHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"one two!X".to_vec()));
}

#[test]
fn spell_correct_edit_cancels_replacement() {
    struct EditingSpellHook;
    impl Hooks for EditingSpellHook {
        fn spell_correct(
            &mut self,
            _context: SpellCorrectionContext<'_>,
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            editor.insert_text(b"!");
            Some(b"the".to_vec())
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"teh".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingSpellHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": spell-correct-word")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"teh!".to_vec()));
}

#[test]
fn tty_status_edit_cancels_status_display() {
    struct EditingTtyHook;
    impl Hooks for EditingTtyHook {
        fn tty_status(&mut self, editor: &mut HookEditor<'_>) -> Option<String> {
            editor.insert_text(b"!");
            Some("speed 9600 baud".to_string())
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingTtyHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": tty-status").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"abc!".to_vec()));
    assert!(!line.terminal().out.contains("speed 9600 baud"));
}

#[test]
fn shell_word_spans_edit_cancels_shell_word_motion() {
    struct EditingSpansHook;
    impl Hooks for EditingSpansHook {
        fn shell_word_spans(
            &mut self,
            _line: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<(usize, usize)>> {
            editor.insert_text(b"!");
            Some(vec![(0, 3), (4, 7)])
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"one two".to_vec()),
        TerminalEvent::Bytes(vec![0x01, 0x0f]),
        TerminalEvent::Bytes(b"X\r".to_vec()),
    ]);
    let mut hooks = EditingSpansHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": shell-forward-word")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"!Xone two".to_vec()));
}

fn test_word_spans(line: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = None;
    for (index, byte) in line.iter().enumerate() {
        if matches!(*byte, b' ' | b':') {
            if let Some(start) = start.take() {
                spans.push((start, index));
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(start) = start {
        spans.push((start, line.len()));
    }
    spans
}

#[test]
fn counted_shell_hook_sees_current_draft_per_step() {
    struct RecordingSpansHook {
        calls: Vec<(Vec<u8>, Vec<u8>, usize)>,
    }
    impl Hooks for RecordingSpansHook {
        fn shell_word_spans(
            &mut self,
            line: &[u8],
            editor: &mut HookEditor<'_>,
        ) -> Option<Vec<(usize, usize)>> {
            let snapshot = editor.snapshot();
            self.calls
                .push((line.to_vec(), snapshot.line.to_vec(), snapshot.point));
            Some(test_word_spans(line))
        }
    }
    for (name, keys, inputrc, expected_line, expected_calls) in [
        (
            "kill",
            &b"one two three\x1b2\x0f\r"[..],
            r#""\C-o": shell-backward-kill-word"#,
            &b"one "[..],
            &[
                (&b"one two three"[..], &b"one two three"[..], 13usize),
                (&b"one two "[..], &b"one two "[..], 8usize),
            ][..],
        ),
        (
            "motion",
            &b"one two three\x01\x1b2\x0fX\r"[..],
            r#""\C-o": shell-forward-word"#,
            &b"one twoX three"[..],
            &[
                (&b"one two three"[..], &b"one two three"[..], 0usize),
                (&b"one two three"[..], &b"one two three"[..], 3usize),
            ][..],
        ),
        (
            "stop at boundary",
            &b"one\x1b9\x0f\r"[..],
            r#""\C-o": shell-forward-word"#,
            &b"one"[..],
            &[(&b"one"[..], &b"one"[..], 3usize)][..],
        ),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
        let mut hooks = RecordingSpansHook { calls: Vec::new() };
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected_line.to_vec()),
            "{name}"
        );
        let expected: Vec<(Vec<u8>, Vec<u8>, usize)> = expected_calls
            .iter()
            .map(|(a, b, c)| (a.to_vec(), b.to_vec(), *c))
            .collect();
        assert_eq!(hooks.calls, expected, "{name}");
    }
}

#[test]
fn expand_line_edit_cancels_returned_edit() {
    struct EditingExpandLineHook;
    impl Hooks for EditingExpandLineHook {
        fn expand_line(
            &mut self,
            _context: LineExpansionContext<'_>,
            editor: &mut HookEditor<'_>,
        ) -> Option<Edit> {
            editor.insert_text(b"!");
            Some(Edit {
                line: Some(b"replaced".to_vec()),
                point: None,
                mark: None,
            })
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingExpandLineHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": shell-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"abc!".to_vec()));
}

#[test]
fn version_edit_cancels_version_display() {
    struct EditingVersionHook;
    impl Hooks for EditingVersionHook {
        fn version(&mut self, editor: &mut HookEditor<'_>) -> Option<String> {
            editor.insert_text(b"!");
            Some("version-nine".to_string())
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingVersionHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": display-shell-version")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"abc!".to_vec()));
    assert!(!line.terminal().out.contains("version-nine"));
}

#[test]
fn expand_aliases_edit_cancels_expansion() {
    struct EditingAliasesHook;
    impl Hooks for EditingAliasesHook {
        fn expand_aliases(&mut self, _line: &[u8], editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
            editor.insert_text(b"!");
            Some(b"expanded".to_vec())
        }
    }
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = EditingAliasesHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": alias-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"abc!".to_vec()));
}

#[test]
fn hook_backed_commands_use_application_supplied_behavior() {
    for (name, reads, inputrc, expected) in [
        (
            "edit-execute",
            &[&b"echo"[..], &[0x0f][..], &b"\r"[..]][..],
            "\"\\C-o\": edit-and-execute-command",
            &b"echo edited"[..],
        ),
        (
            "expand-line",
            &[&b"~/src"[..], &[0x0f][..], &b"\r"[..]][..],
            "\"\\C-o\": shell-expand-line",
            &b"expanded ~/src"[..],
        ),
        (
            "spell-correct",
            &[&b"teh"[..], &[0x0f][..], &b"\r"[..]][..],
            "\"\\C-o\": spell-correct-word",
            &b"the"[..],
        ),
        (
            "vi-edit-execute",
            &[&b"echo"[..], &[0x1b, 0x0f][..]][..],
            "set editing-mode vi\nset keymap vi-command\n\"\\C-o\": vi-edit-and-execute-command",
            &b"echo edited"[..],
        ),
    ] {
        let events = reads
            .iter()
            .map(|read| TerminalEvent::Bytes(read.to_vec()))
            .collect();
        let terminal = MemoryTerminal::with_events(events);
        let mut hooks = EditingHook;
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()), "{name}");
    }
    for (name, inputrc, output) in [
        (
            "version",
            "\"\\C-o\": display-shell-version",
            "GNU bash, version test",
        ),
        ("tty-status", "\"\\C-o\": tty-status", "speed 9600 baud"),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut hooks = EditingHook;
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let _ = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
        assert!(line.terminal().out.contains(output), "{name}");
    }
}

#[test]
fn vi_default_v_invokes_edit_and_execute_hook() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x1b, b'v']),
    ]);
    let mut hooks = EditingHook;
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("abc edited".as_bytes().to_vec())
    );
}

#[test]
fn contextual_shell_expand_hook_can_set_line_and_point() {
    struct ContextShellExpandHook {
        seen: bool,
    }

    impl Hooks for ContextShellExpandHook {
        fn expand_line(
            &mut self,
            context: LineExpansionContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Edit> {
            assert_eq!(context.line, b"abc");
            assert_eq!(context.point, 1);
            self.seen = true;
            Some(Edit {
                line: Some(b"abcd".to_vec()),
                point: Some(2),
                mark: None,
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x02, 0x02, 0x0f]),
        TerminalEvent::Bytes(b"X\r".to_vec()),
    ]);
    let mut hooks = ContextShellExpandHook { seen: false };
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": shell-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"abXcd".to_vec()));
    assert!(hooks.seen);
}

#[test]
fn contextual_spell_correct_hook_receives_line_and_word_range() {
    struct ContextSpellHook {
        seen: bool,
    }

    impl Hooks for ContextSpellHook {
        fn spell_correct(
            &mut self,
            context: SpellCorrectionContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Option<Vec<u8>> {
            assert_eq!(context.line, b"say teh");
            assert_eq!(context.point, 7);
            assert_eq!(context.word_start, 4);
            assert_eq!(context.word_end, 7);
            assert_eq!(context.word, b"teh");
            self.seen = true;
            Some(b"the".to_vec())
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"say teh".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = ContextSpellHook { seen: false };
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": spell-correct-word")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"say the".to_vec()));
    assert!(hooks.seen);
}

#[test]
fn editing_command_dispatch_cases() {
    for (name, reads, inputrc, expected, expect_bell) in [
        (
            "edit-and-execute",
            &[&b"original"[..], &[0x0f][..], &b"\r"[..]][..],
            "\"\\C-o\": edit-and-execute-command",
            &b"original"[..],
            Some(true),
        ),
        (
            "execute-named",
            &[
                &b"abc"[..],
                &[0x0f][..],
                &b"beginning-of-line"[..],
                &b"\r"[..],
                &b"X"[..],
                &b"\r"[..],
            ][..],
            "\"\\C-o\": execute-named-command",
            &b"Xabc"[..],
            None,
        ),
        (
            "prefix-meta",
            &[&b"ab"[..], &[0x18][..], &b"a"[..], &b"X"[..], &b"\r"[..]][..],
            "set convert-meta on\n\"\\C-x\": prefix-meta\n\"\\M-a\": beginning-of-line",
            &b"Xab"[..],
            None,
        ),
        (
            "set-mark",
            &[
                &b"abcdef"[..],
                &[0x01][..],
                &b"\x1b3"[..],
                &[0x18][..],
                &[0x17][..],
                &b"\r"[..],
            ][..],
            "\"\\C-x\": set-mark\n\"\\C-w\": kill-region",
            &b"def"[..],
            None,
        ),
        (
            "insert-comment",
            &[&b"#abc"[..], &b"\x1b1"[..], &[0x0f][..]][..],
            "\"\\C-o\": insert-comment",
            &b"abc"[..],
            None,
        ),
    ] {
        let events = reads
            .iter()
            .map(|read| TerminalEvent::Bytes(read.to_vec()))
            .collect();
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(expected.to_vec()), "{name}");
        if let Some(expect) = expect_bell {
            assert_eq!(line.terminal().out.contains('\x07'), expect, "{name}");
        }
    }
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

#[cfg(unix)]
fn current_account_name_and_home() -> Option<(String, Vec<u8>)> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let uid = unsafe { libc::geteuid() };
    let passwd = std::fs::read("/etc/passwd").ok()?;
    passwd.split(|byte| *byte == b'\n').find_map(|line| {
        let fields = line.split(|byte| *byte == b':').collect::<Vec<_>>();
        if fields.len() < 6
            || std::str::from_utf8(fields[2])
                .ok()?
                .parse::<libc::uid_t>()
                .ok()?
                != uid
        {
            return None;
        }
        let name = std::str::from_utf8(fields[0]).ok()?.to_string();
        let home = std::path::PathBuf::from(std::ffi::OsString::from_vec(fields[5].to_vec()));
        home.is_dir()
            .then(|| (name, home.as_os_str().as_bytes().to_vec()))
    })
}

// Measurement-only fixtures: their driver supplies a child-only interposer,
// fresh test-owned homes and sanitized comparison with pinned GNU output.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum ControlledTildeHome {
    Unset,
    Empty,
    Nonempty,
    NamedUser,
    NamedUserVi,
    UnsetVi,
    EmptyVi,
    NonemptyVi,
    NamedFilename,
    NamedOffFilename,
    UnsetFilename,
    NonemptyFilename,
    NonemptyBareFilename,
    EmptyBareFilename,
    NonemptyOffFilename,
    NonemptyBareOffFilename,
    UnsetBareOffFilename,
    EmptyBareOffFilename,
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-unset measurement driver"]
fn tilde_expand_home_unset_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::Unset);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-empty measurement driver"]
fn tilde_expand_home_empty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::Empty);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-nonempty measurement driver"]
fn tilde_expand_home_nonempty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::Nonempty);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled named-user measurement driver"]
fn tilde_expand_named_user_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NamedUser);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled named-user vi measurement driver"]
fn vi_tilde_expand_named_user_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NamedUserVi);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-unset current-user vi measurement driver"]
fn vi_tilde_expand_home_unset_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::UnsetVi);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-empty current-user vi measurement driver"]
fn vi_tilde_expand_home_empty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::EmptyVi);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-nonempty current-user vi measurement driver"]
fn vi_tilde_expand_home_nonempty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NonemptyVi);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled named-user filename measurement driver"]
fn complete_filename_named_user_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NamedFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled named-user expand-tilde off filename measurement driver"]
fn complete_filename_named_user_tilde_off_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NamedOffFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-unset filename measurement driver"]
fn complete_filename_home_unset_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::UnsetFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-nonempty filename measurement driver"]
fn complete_filename_home_nonempty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NonemptyFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-nonempty bare-tilde filename measurement driver"]
fn complete_filename_bare_tilde_home_nonempty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NonemptyBareFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-empty bare-tilde filename measurement driver"]
fn complete_filename_bare_tilde_home_empty_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::EmptyBareFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-nonempty expand-tilde off filename measurement driver"]
fn complete_filename_home_nonempty_tilde_off_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NonemptyOffFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-nonempty bare-tilde expand-tilde off filename driver"]
fn complete_filename_bare_tilde_home_nonempty_tilde_off_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::NonemptyBareOffFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-unset bare-tilde expand-tilde off filename driver"]
fn complete_filename_bare_tilde_home_unset_tilde_off_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::UnsetBareOffFilename);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the controlled HOME-empty bare-tilde expand-tilde off filename driver"]
fn complete_filename_bare_tilde_home_empty_tilde_off_fixture() {
    tilde_expand_controlled_home_fixture(ControlledTildeHome::EmptyBareOffFilename);
}

#[cfg(target_os = "linux")]
fn tilde_expand_controlled_home_fixture(home_mode: ControlledTildeHome) {
    use std::os::unix::ffi::OsStrExt;

    // SAFETY: the driver loads these no-argument C functions from its own
    // interposer. Check every symbol before converting its function pointer.
    unsafe fn probe_function(name: &std::ffi::CStr) -> extern "C" fn() -> u32 {
        let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        assert!(!symbol.is_null(), "controlled interposer missing");
        unsafe { std::mem::transmute(symbol) }
    }
    let home = std::env::var_os("HOME");
    let expected_home = std::env::var_os("SUSHLINE_TILDE_HOME");
    let home_empty = matches!(
        home_mode,
        ControlledTildeHome::Empty
            | ControlledTildeHome::EmptyVi
            | ControlledTildeHome::EmptyBareFilename
            | ControlledTildeHome::EmptyBareOffFilename
    );
    let home_nonempty = matches!(
        home_mode,
        ControlledTildeHome::Nonempty
            | ControlledTildeHome::NonemptyFilename
            | ControlledTildeHome::NonemptyBareFilename
            | ControlledTildeHome::NonemptyOffFilename
            | ControlledTildeHome::NonemptyBareOffFilename
            | ControlledTildeHome::NamedOffFilename
            | ControlledTildeHome::NonemptyVi
    );
    let named = matches!(
        home_mode,
        ControlledTildeHome::NamedUser
            | ControlledTildeHome::NamedUserVi
            | ControlledTildeHome::NamedFilename
            | ControlledTildeHome::NamedOffFilename
    );
    let filename = matches!(
        home_mode,
        ControlledTildeHome::NamedFilename
            | ControlledTildeHome::NamedOffFilename
            | ControlledTildeHome::UnsetFilename
            | ControlledTildeHome::EmptyBareFilename
            | ControlledTildeHome::EmptyBareOffFilename
            | ControlledTildeHome::NonemptyFilename
            | ControlledTildeHome::NonemptyBareFilename
            | ControlledTildeHome::NonemptyOffFilename
            | ControlledTildeHome::NonemptyBareOffFilename
            | ControlledTildeHome::UnsetBareOffFilename
    );
    assert_eq!(
        std::env::var_os("SUSHLINE_FILENAME_PROBE").is_some(),
        filename
    );
    let off = matches!(
        home_mode,
        ControlledTildeHome::NonemptyOffFilename
            | ControlledTildeHome::NonemptyBareOffFilename
            | ControlledTildeHome::UnsetBareOffFilename
            | ControlledTildeHome::EmptyBareOffFilename
            | ControlledTildeHome::NamedOffFilename
    );
    assert_eq!(
        std::env::var_os("SUSHLINE_FILENAME_TILDE_OFF").is_some(),
        off
    );
    let bare = matches!(
        home_mode,
        ControlledTildeHome::NonemptyBareFilename
            | ControlledTildeHome::NonemptyBareOffFilename
            | ControlledTildeHome::UnsetBareOffFilename
            | ControlledTildeHome::EmptyBareFilename
            | ControlledTildeHome::EmptyBareOffFilename
    );
    assert_eq!(
        std::env::var_os("SUSHLINE_FILENAME_BARE_TILDE").is_some(),
        bare
    );
    let vi = matches!(
        home_mode,
        ControlledTildeHome::NamedUserVi
            | ControlledTildeHome::UnsetVi
            | ControlledTildeHome::EmptyVi
            | ControlledTildeHome::NonemptyVi
    );
    assert_eq!(std::env::var_os("SUSHLINE_TILDE_VI").is_some(), vi);
    assert_eq!(
        std::env::var_os("SUSHLINE_TILDE_NAMED_USER").is_some(),
        named
    );
    match home_mode {
        ControlledTildeHome::Unset
        | ControlledTildeHome::UnsetFilename
        | ControlledTildeHome::UnsetBareOffFilename
        | ControlledTildeHome::UnsetVi => {
            assert!(home.is_none(), "HOME must be absent");
            assert!(std::env::var_os("SUSHLINE_TILDE_HOME_EMPTY").is_none());
            assert!(std::env::var_os("SUSHLINE_TILDE_HOME_NONEMPTY").is_none());
            assert!(expected_home.is_none());
        }
        ControlledTildeHome::Empty
        | ControlledTildeHome::EmptyVi
        | ControlledTildeHome::EmptyBareFilename
        | ControlledTildeHome::EmptyBareOffFilename => {
            assert!(
                home.as_ref().is_some_and(|home| home.is_empty()),
                "HOME must be present and empty"
            );
            assert!(std::env::var_os("SUSHLINE_TILDE_HOME_EMPTY").is_some());
            assert!(std::env::var_os("SUSHLINE_TILDE_HOME_NONEMPTY").is_none());
            assert!(expected_home.is_none());
        }
        ControlledTildeHome::Nonempty
        | ControlledTildeHome::NonemptyVi
        | ControlledTildeHome::NonemptyFilename
        | ControlledTildeHome::NonemptyBareFilename
        | ControlledTildeHome::NonemptyOffFilename
        | ControlledTildeHome::NonemptyBareOffFilename
        | ControlledTildeHome::NamedUser
        | ControlledTildeHome::NamedUserVi
        | ControlledTildeHome::NamedFilename
        | ControlledTildeHome::NamedOffFilename => {
            let expected = expected_home.as_ref().expect("synthetic HOME required");
            assert!(
                home.as_ref()
                    .is_some_and(|home| !home.is_empty() && home == expected),
                "HOME must match the test-owned synthetic value"
            );
            assert!(std::env::var_os("SUSHLINE_TILDE_HOME_NONEMPTY").is_some());
            assert!(std::env::var_os("SUSHLINE_TILDE_HOME_EMPTY").is_none());
        }
    }
    let target = std::env::var_os("SUSHLINE_PASSWD_HOME").expect("fixture passwd home required");
    let (arm, hits, safe) = unsafe {
        (
            probe_function(c"sushline_tilde_guard"),
            probe_function(if named {
                c"sushline_named_home_hits"
            } else {
                c"sushline_passwd_home_hits"
            }),
            probe_function(c"sushline_tilde_safe"),
        )
    };
    assert!(arm() == 1, "file guard must be armed");
    let keys: &[u8] = if bare {
        b"~\x0f\r"
    } else if filename {
        if named {
            b"~sushline-audit-user/audit-c\x0f\r"
        } else {
            b"~/audit-c\x0f\r"
        }
    } else if named {
        b"~sushline-audit-user/\x0f\r"
    } else {
        b"~\x0f\r"
    };
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.to_vec())]);
    let mut line = Editor::new(isolated_config(), terminal, History::new());
    line.load_inputrc_str(if off {
        "set expand-tilde off\n\"\\C-o\": complete-filename"
    } else if filename {
        "set expand-tilde on\n\"\\C-o\": complete-filename"
    } else if vi {
        r#""\C-o": vi-tilde-expand"#
    } else {
        r#""\C-o": tilde-expand"#
    })
    .unwrap();
    let result = line.read_line(Prompt::new(""), &mut ()).unwrap();
    let matches_passwd_home = matches!(&result, ReadlineResult::Line(actual)
        if actual == target.as_os_str().as_bytes());
    let matches_home = expected_home.as_ref().is_some_and(|home| {
        matches!(&result, ReadlineResult::Line(actual) if actual == home.as_os_str().as_bytes())
    });
    let empty = matches!(&result, ReadlineResult::Line(actual) if actual.is_empty());
    // Never format either target, line, terminal output, or account data.
    // Leave comparison acceptance to the measurement driver so a mismatch or
    // missing lookup remains available as sanitized evidence in the artifact.
    if filename {
        let ReadlineResult::Line(mut actual) = result else {
            panic!("line required");
        };
        if actual.last() == Some(&b' ') {
            actual.pop();
        }
        if home_nonempty || (home_empty && bare) || (off && bare) {
            let trailing_slash = bare && actual.ends_with(b"/");
            if trailing_slash {
                actual.pop();
            }
            let mut classifications = [false; 2];
            let mut candidate = false;
            for (index, home) in [home.as_ref(), Some(&target)].iter().enumerate() {
                let Some(home) = home else { continue };
                let bytes = home.as_os_str().as_bytes();
                if let Some(suffix) = actual.strip_prefix(bytes).filter(|_| !bytes.is_empty()) {
                    let completed = suffix
                        == if off && bare && index == 1 {
                            b"/audit-passwd-candidate".as_slice()
                        } else {
                            b"/audit-candidate".as_slice()
                        };
                    classifications[index] = completed
                        || if bare {
                            suffix.is_empty()
                        } else {
                            suffix == b"/audit-c"
                        };
                    candidate |= completed;
                }
            }
            let tilde_relative = if named {
                b"~sushline-audit-user/audit-cwd-candidate".as_slice()
            } else {
                b"~/audit-cwd-candidate".as_slice()
            };
            if off && home_nonempty && !named && actual == b"~/audit-candidate" {
                classifications[0] = true;
                candidate = true;
            }
            if off && named && actual == b"~sushline-audit-user/audit-candidate" {
                classifications[1] = true;
                candidate = true;
            }
            if off
                && bare
                && (home.is_none() || home_empty)
                && actual == b"~/audit-passwd-candidate"
            {
                classifications[1] = true;
                candidate = true;
            }
            let mut relative = off
                && (actual == tilde_relative
                    || std::env::var_os("SUSHLINE_FILENAME_LITERAL_HOME").is_some_and(|home| {
                        actual.strip_prefix(home.as_os_str().as_bytes())
                            == Some(b"/audit-cwd-candidate".as_slice())
                    }));
            candidate |= relative;
            if off && bare {
                relative |= std::env::var_os("SUSHLINE_FILENAME_LITERAL_HOME")
                    .is_some_and(|home| actual == home.as_os_str().as_bytes());
            }
            if home.is_none() {
                println!("home_absent=1");
            } else {
                println!("home_present=1");
                println!(
                    "{}=1",
                    if home_empty {
                        "home_empty"
                    } else {
                        "home_nonempty"
                    }
                );
            }
            let lookup = if named { "named" } else { "passwd" };
            println!("{lookup}_home_lookup_hits={}", hits());
            println!("result_home={}", u8::from(classifications[0]));
            println!("result_passwd_home={}", u8::from(classifications[1]));
            let escaped_prefix = off && bare && actual == b"\\~";
            let literal_prefix = escaped_prefix
                || actual
                    == if named {
                        b"~sushline-audit-user/audit-c".as_slice()
                    } else if bare {
                        b"~".as_slice()
                    } else {
                        b"~/audit-c".as_slice()
                    };
            let empty = actual.is_empty();
            let other =
                !(classifications[0] || classifications[1] || relative || literal_prefix || empty);
            println!("result_candidate={}", u8::from(candidate));
            println!("result_literal_prefix={}", u8::from(literal_prefix));
            println!("result_empty={}", u8::from(empty));
            println!("result_other={}", u8::from(other));
            if off {
                println!("result_relative={}", u8::from(relative));
            }
            if bare {
                println!("result_trailing_slash={}", u8::from(trailing_slash));
            }
            if off && bare {
                println!("result_escaped_literal_prefix={}", u8::from(escaped_prefix));
            }
            println!("guards_ok={}", safe());
            return;
        }
        let mut prefix = target.as_os_str().as_bytes().to_vec();
        prefix.push(b'/');
        println!(
            "{}_home_lookup_hits={}",
            if named { "named" } else { "passwd" },
            hits()
        );
        println!(
            "result_synthetic_home={}",
            u8::from(actual.starts_with(&prefix))
        );
        println!(
            "result_synthetic_candidate={}",
            u8::from(actual.ends_with(b"/audit-candidate"))
        );
        println!("guards_ok={}", safe());
        return;
    }
    if named {
        assert!(matches!(&result, ReadlineResult::Line(_)), "line required");
        let mut expected = target.as_os_str().as_bytes().to_vec();
        expected.push(b'/');
        let synthetic_home = matches!(&result, ReadlineResult::Line(actual) if actual == target.as_os_str().as_bytes() || *actual == expected);
        let trailing_slash =
            matches!(&result, ReadlineResult::Line(actual) if actual.ends_with(b"/"));
        println!("named_home_lookup_hits={}", hits());
        println!("result_synthetic_home={}", u8::from(synthetic_home));
        println!("result_trailing_slash={}", u8::from(trailing_slash));
        println!("guards_ok={}", safe());
        return;
    }
    if vi && home_nonempty {
        let ReadlineResult::Line(actual) = result else {
            panic!("line required");
        };
        let trailing_slash = actual.ends_with(b"/");
        let normalized = actual.strip_suffix(b"/").unwrap_or(&actual);
        let result_home = normalized == expected_home.as_ref().unwrap().as_os_str().as_bytes();
        let result_passwd = normalized == target.as_os_str().as_bytes();
        let empty = actual.is_empty();
        let other = !(result_home || result_passwd || empty);
        println!("home_present=1\nhome_nonempty=1");
        println!("passwd_home_lookup_hits={}", hits());
        println!("result_home={}", u8::from(result_home));
        println!("result_passwd_home={}", u8::from(result_passwd));
        println!("result_empty={}", u8::from(empty));
        println!("result_other={}", u8::from(other));
        println!("result_trailing_slash={}", u8::from(trailing_slash));
        println!("guards_ok={}", safe());
        return;
    }
    if home_empty {
        println!("home_present=1");
        println!("home_empty=1");
    } else if home_nonempty {
        println!("home_present=1");
        println!("home_empty=0");
        println!("home_nonempty=1");
    } else {
        println!("home_absent=1");
    }
    println!("passwd_home_lookup_hits={}", hits());
    if home_empty {
        println!("result_empty={}", u8::from(empty));
        println!("result_passwd_home={}", u8::from(matches_passwd_home));
    } else if home_nonempty {
        println!("result_home={}", u8::from(matches_home));
        println!("result_passwd_home={}", u8::from(matches_passwd_home));
    } else {
        println!("result_match={}", u8::from(matches_passwd_home));
    }
    println!("guards_ok={}", safe());
}

#[cfg(unix)]
#[test]
fn tilde_expand_preserves_named_user_trailing_slash() {
    let Some((username, home)) = current_account_name_and_home() else {
        return;
    };
    let mut expected = home;
    expected.extend_from_slice(b"/X");
    let mut keys = format!("~{username}/").into_bytes();
    keys.extend_from_slice(b"\x0fX\r");

    for command in ["tilde-expand", "vi-tilde-expand"] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.clone())]);
        let mut line = Editor::new(isolated_config(), terminal, History::new());
        line.load_inputrc_str(&format!("\"\\C-o\": {command}"))
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert!(
            matches!(result, ReadlineResult::Line(actual) if actual == expected),
            "{command} must preserve the explicitly typed slash"
        );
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
