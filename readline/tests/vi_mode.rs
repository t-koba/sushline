mod common;

use common::MemoryTerminal;
use readline::{Config, Editor, History, Prompt, ReadlineResult, TerminalEvent};

#[test]
fn named_vi_operator_commands_delete_motion_range() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"one two".to_vec()),
        TerminalEvent::Bytes(b"\x1b0dw".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("two".as_bytes().to_vec()));
}

#[test]
fn vi_command_unbound_keys_do_not_self_insert() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"q".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abc".as_bytes().to_vec()));
}

#[test]
fn vi_forward_char_operator_deletes_one_character() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"d".to_vec()),
        TerminalEvent::Bytes(b"l".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("bc".as_bytes().to_vec()));
}

#[test]
fn vi_char_search_consumes_pending_operator() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc,def".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"d".to_vec()),
        TerminalEvent::Bytes(b"f".to_vec()),
        TerminalEvent::Bytes(b",".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("def".as_bytes().to_vec()));
}

#[test]
fn vi_invalid_motion_cancels_pending_operator() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"d".to_vec()),
        TerminalEvent::Bytes(b"q".to_vec()),
        TerminalEvent::Bytes(b"l".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abc".as_bytes().to_vec()));
}

#[test]
fn vi_overstrike_repeats_replacements_but_inserts_literal_text() {
    for (bytewise, input, expected) in [
        (false, "é", "éécdef"),
        (false, "XY\x7f", "XXcdef"),
        (true, "X", "XXcdef"),
        (false, "\x16Z", "ZZabcdef"),
        (false, "X\x1b[200~YZ\x1b[201~", "XYZXYZcdef"),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"abcdef\x1b0R".to_vec()),
            TerminalEvent::Bytes(input.as_bytes().to_vec()),
            TerminalEvent::Bytes(b"\x1b".to_vec()),
            TerminalEvent::Bytes(b"l.\r".to_vec()),
        ])
        .with_utf8_byte_io();
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("set editing-mode vi\nset convert-meta off")
            .unwrap();
        if bytewise {
            line.load_inputrc_str("set byte-oriented on").unwrap();
        }
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{input:?}"
        );
    }
}

#[test]
fn vi_change_to_end_redo_replays_insert_text() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc def".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"C".to_vec()),
        TerminalEvent::Bytes(b"X".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b".".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("X".as_bytes().to_vec()));
}

#[test]
fn vi_substitute_line_updates_kill_register() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"S".to_vec()),
        TerminalEvent::Bytes(b"X".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"p".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("Xabc".as_bytes().to_vec()));
}

#[test]
fn vi_unix_word_rubout_uses_readline_word_boundary() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"foo/bar".to_vec()),
        TerminalEvent::Bytes(vec![0x17]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("foo/".as_bytes().to_vec()));
}

#[test]
fn vi_unix_word_rubout_erases_boundary_and_word_runs() {
    // GNU Readline 8.3 deletes one run per press and can delete nothing at
    // a word/boundary point; sushline deletes the boundary run and the word
    // run behind point together, so C-w never sticks. The single-press
    // outcomes (foo/bar -> foo/) match GNU; multi-press spans are the
    // documented deliberate difference. Each case types a prefix, presses
    // C-w, then types the suffix, so the accepted line pins the span.
    for (typed, presses, suffix, expected) in [
        ("echo \"ciao\" \"mondo", 1, "", "echo \"ciao\" \""),
        ("echo \"ciao\" \"mondo", 2, "", "echo \""),
        ("echo \"ciao\" \"mondo", 3, "", ""),
        ("echo hello| world", 1, "", "echo hello| "),
        ("echo hello| world", 2, "", "echo "),
        ("echo hello| world", 3, "", ""),
        ("foo/bar", 2, "", ""),
        ("foo/", 1, "", ""),
        // Point right after `ciao"`: the position where GNU 8.3 deletes
        // nothing. The boundary run `"` and the word `ciao` go.
        ("echo \"ciao\"", 1, " \"mondo", "echo \" \"mondo"),
    ] {
        let mut events = vec![TerminalEvent::Bytes(typed.as_bytes().to_vec())];
        for _ in 0..presses {
            events.push(TerminalEvent::Bytes(vec![0x17]));
        }
        if !suffix.is_empty() {
            events.push(TerminalEvent::Bytes(suffix.as_bytes().to_vec()));
        }
        events.push(TerminalEvent::Bytes(b"\r".to_vec()));
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("set editing-mode vi").unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "typed={typed:?} presses={presses} suffix={suffix:?}"
        );
    }
}

#[test]
fn vi_unix_word_rubout_bytewise_keeps_multibyte_words_whole() {
    for (inputrc, expected) in [
        ("set editing-mode vi", ""),
        ("set editing-mode vi\nset byte-oriented on", ""),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes("foo café".as_bytes().to_vec()),
            TerminalEvent::Bytes(vec![0x17]),
            TerminalEvent::Bytes(vec![0x17]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "inputrc={inputrc:?}"
        );
    }
}

#[test]
fn named_vi_operator_commands_handle_double_operator() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"one two".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"y".to_vec()),
        TerminalEvent::Bytes(b"y".to_vec()),
        TerminalEvent::Bytes(b"$".to_vec()),
        TerminalEvent::Bytes(b"p".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("one twoone two".as_bytes().to_vec())
    );

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"one two".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"d".to_vec()),
        TerminalEvent::Bytes(b"d".to_vec()),
        TerminalEvent::Bytes(b"i".to_vec()),
        TerminalEvent::Bytes(b"X".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("X".as_bytes().to_vec()));
}

#[test]
fn vi_character_marks_round_trip() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"m".to_vec()),
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(b"$".to_vec()),
        TerminalEvent::Bytes(b"`".to_vec()),
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(b"i".to_vec()),
        TerminalEvent::Bytes(b"X".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("Xabc".as_bytes().to_vec()));
}

#[test]
fn vi_character_search_uses_next_key_and_repeats() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcabc".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"f".to_vec()),
        TerminalEvent::Bytes(b"c".to_vec()),
        TerminalEvent::Bytes(b";".to_vec()),
        TerminalEvent::Bytes(b"i".to_vec()),
        TerminalEvent::Bytes(b"X".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abcabXc".as_bytes().to_vec()));
}

#[test]
fn vi_till_search_repeats_in_reverse_with_comma() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcabc".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"t".to_vec()),
        TerminalEvent::Bytes(b"c".to_vec()),
        TerminalEvent::Bytes(b";".to_vec()),
        TerminalEvent::Bytes(b",".to_vec()),
        TerminalEvent::Bytes(b"i".to_vec()),
        TerminalEvent::Bytes(b"X".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    // GNU counts the target already reached by `t` as the first match of `;`,
    // so both repeats here fail; pinned by
    // bash_and_sushline_vi_char_search_counts_and_repeats.
    assert_eq!(result, ReadlineResult::Line("aXbcabc".as_bytes().to_vec()));
}

#[test]
fn vi_redo_replays_insert_change_group() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"i".to_vec()),
        TerminalEvent::Bytes(b"X".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"$".to_vec()),
        TerminalEvent::Bytes(b".".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    // GNU inserts at the last character after `$`, not past it; the paired
    // bash_and_sushline_vi_dollar_keeps_point_on_last_character fixture pins it.
    assert_eq!(result, ReadlineResult::Line("XabXc".as_bytes().to_vec()));
}

#[test]
fn vi_redo_replays_operator_motion_change() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"one two three".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"d".to_vec()),
        TerminalEvent::Bytes(b"w".to_vec()),
        TerminalEvent::Bytes(b".".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("three".as_bytes().to_vec()));
}

#[test]
fn vi_operator_pending_state_is_visible_in_prompt() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"one two".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"d".to_vec()),
        TerminalEvent::Bytes(b"w".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str(
        "set editing-mode vi\nset show-mode-in-prompt on\nset vi-cmd-mode-string CMD:",
    )
    .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("two".as_bytes().to_vec()));
    assert!(line.terminal().out.contains("CMD:d> "));
}

#[test]
fn vi_zero_width_change_enters_insert() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"c".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"i".to_vec()),
        TerminalEvent::Bytes(b"X".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    // GNU enters insert mode for a zero-width change, so `i` is literal text.
    assert_eq!(result, ReadlineResult::Line("iXabc".as_bytes().to_vec()));
}

#[test]
fn vi_char_search_target_persists_across_reads_for_repeat() {
    // GNU remembers the completed `f` search across prompts: `;` repeats it
    // on the next line instead of dinging, so `x` removes the found `c`.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcde".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"f".to_vec()),
        TerminalEvent::Bytes(b"c".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let first = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(first, ReadlineResult::Line(b"abcde".to_vec()));

    *line.terminal_mut() = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcde".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b";".to_vec()),
        TerminalEvent::Bytes(b"x".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let second = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(second, ReadlineResult::Line(b"abde".to_vec()));
}

#[test]
fn vi_last_change_persists_across_reads_for_dot_repeat() {
    // GNU replays the completed change across prompts: `x` on the first line
    // arms `.` for the next line instead of leaving it unbound.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"x".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let first = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(first, ReadlineResult::Line(b"bc".to_vec()));

    *line.terminal_mut() = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"def".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b".".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let second = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(second, ReadlineResult::Line(b"ef".to_vec()));
}

#[test]
fn vi_mark_name_must_be_a_lowercase_letter() {
    // GNU Readline names a vi mark by a lowercase ASCII letter, and rings
    // for any other name.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"m".to_vec()),
        TerminalEvent::Bytes(b"A".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abc".as_bytes().to_vec()));
    assert!(
        line.terminal().out.contains('\x07'),
        "a mark name that is not a lowercase letter must ring"
    );
}

#[test]
fn vi_replace_dot_width_follows_undo_inside_replace_mode() {
    for (keys, expected) in [
        ("abcdef\x1b0RXY\x1fZ\x1bl.\r", "abZZef"),
        ("abcdef\x1b0RX\x7f\x1f\x1bl.\r", "XXcdef"),
    ] {
        let terminal =
            MemoryTerminal::with_events(vec![TerminalEvent::Bytes(keys.as_bytes().to_vec())]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("set editing-mode vi").unwrap();
        assert_eq!(
            line.read_line(Prompt::new("> "), &mut ()).unwrap(),
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{keys:?}"
        );
    }
}

#[test]
fn vi_multibyte_character_search_takes_the_whole_character() {
    // The search target is one character, so the bytes of a multibyte
    // character wait for the rest of it and the search matches it.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"a\xC3\xA9b".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"0".to_vec()),
        TerminalEvent::Bytes(b"f".to_vec()),
        TerminalEvent::Bytes(vec![0xC3]),
        // The suffix starts an insert command, not part of the target.
        TerminalEvent::Bytes(b"\xA9iX".to_vec()),
        TerminalEvent::Bytes(b"\x1b".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set editing-mode vi").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("aXéb".as_bytes().to_vec()));
}

#[test]
fn vi_dot_repeats_the_complete_corrected_insertion() {
    // GNU repeats only the last undo chunk here; sushline deliberately
    // repeats the net insertion, including corrections.
    for (keys, expected) in [
        ("a\u{e9}\x1b.\r", "aa\u{e9}\u{e9}"),
        ("XY\x7fZ\x1b.\r", "XXZZ"),
        // Undo inside an explicit session drops its entry from the fold.
        ("z\x1b0ibc\u{1f}d\x1b0.\r", "ddz"),
        // A motion change folds only its own entry, not earlier edits.
        ("ab cd\x1b0iX\x1bwcwY\x1b.\r", "Xab Y"),
        (
            "12345678901234567890ABC\x1b0.\r",
            "12345678901234567890ABC12345678901234567890ABC",
        ),
        ("abc\x1bAXY\x7fZ\x1b0.\r", "abcXZXZ"),
        ("abc def\x1bAX Y\x17Z\x1b0.\r", "abc defX ZX Z"),
        (
            "foo bar\x1b0cwna\u{ef}vet\u{e9}\x1bw.\r",
            "na\u{ef}vet\u{e9} na\u{ef}vet\u{e9}",
        ),
        // Corrections away from the insertion end remove and splice at
        // their buffer position, not at the tail of the repeated text.
        ("abc\x1b[D\x7f\x1b0.\r", "acac"),
        ("z\x1b0iabc\x1b[D\x7f\x1b0.\r", "acacz"),
        ("abc\x1b[D\x1b[D\x1b[3~\x1b0.\r", "acac"),
        ("z\x1b0iabc\x1b[D\x1b[DZ\x1b0.\r", "aZbcaZbcz"),
        // Insert in two separate line regions, then delete from the first
        // region: dot follows the surviving inserted bytes in buffer order.
        (
            "wxyz\x1b0lliAB\x1b[D\x1b[D\x1b[D\x1b[DQ\x1b[C\x1b[C\x1b[C\x7f\x1b0.\r",
            "QBQwxByz",
        ),
    ] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(keys.as_bytes().to_vec()),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("set editing-mode vi").unwrap();
        assert_eq!(
            line.read_line(Prompt::new("> "), &mut ()).unwrap(),
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{keys:?}"
        );
    }
}

#[test]
fn vi_dot_repeats_completed_explicit_insertion() {
    // Completion inside an explicit session lands as one undo entry, so dot
    // repeats the completed word rather than the typed prefix.
    let mut history = History::new();
    history.push("foobar");
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        b"z\x1b0ifo\x0f\x1b0.\r".to_vec(),
    )]);
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("set editing-mode vi\nset keymap vi-insert\n\"\\C-o\": dabbrev-expand")
        .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"foobarfoobarz".to_vec())
    );
}
