//! Vi, byte-oriented, and grapheme editing cases split from the parent editing oracle.

use super::*;

#[test]
fn bash_readline_and_sushline_vi_redo_empty_stays_silent_like_bash() {
    // vi redo with nothing to redo stays silent in the tested Bash 5.3 PTY
    // fixtures. Runtime observation, not GNU source proof.
    let inputrc = "set editing-mode vi";
    let keys = b"\x1b.\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
    assert_bash_sushline_line_and_bells(
        stringify!(bash_readline_and_sushline_vi_redo_empty_stays_silent_like_bash),
        "",
        0,
        &bash,
        &sushline,
    );
}

#[test]
fn bash_readline_and_sushline_vi_char_search_bells_like_bash() {
    // vi character search with no match rings once in the tested Bash 5.3
    // PTY fixtures; a successful search stays silent. Runtime observation,
    // not GNU source proof.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("fwd_no_match", b"ab\x1bfx\r".as_slice(), "ab", 1),
        ("bwd_no_match", b"ab\x1bFx\r".as_slice(), "ab", 1),
        ("bwd_match", b"abx\x1bFb\r".as_slice(), "abx", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, inputrc, &[], &batched);
}

#[test]
fn bash_readline_and_sushline_numeric_kill_line_matches_like_bash() {
    // A numeric argument on kill-line, backward-kill-line and revert-line
    // behaves the same in the tested Bash 5.3 PTY fixtures: kills happen
    // silently, and revert-line ignores the count. Runtime observation, not
    // GNU source proof.
    let cases = [
        ("kill_line_m2", b"abcdef\x1b2\x0b\r".as_slice(), "abcdef", 0),
        ("bkill_line_m2", b"abcdef\x1b2\x18\x7f\r".as_slice(), "", 0),
        ("revert_m2", b"abc\x1b2\x1br\r".as_slice(), "", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_numeric_backward_kill_line_parity() {
    let cases = [
        (
            "negative_one_eol",
            b"abc def\x1b-1\x18\x7fX\r".as_slice(),
            "abc defX",
        ),
        (
            "negative_one_midline",
            b"abc def\x1bb\x1b-1\x18\x7fX\r".as_slice(),
            "abc X",
        ),
        (
            "negative_one_bol",
            b"abc def\x01\x1b-1\x18\x7fX\r".as_slice(),
            "X",
        ),
        (
            "negative_two_eol",
            b"abc def\x1b-2\x18\x7fX\r".as_slice(),
            "abc defX",
        ),
        (
            "negative_two_midline",
            b"abc def\x1bb\x1b-2\x18\x7fX\r".as_slice(),
            "abc X",
        ),
        (
            "negative_two_bol",
            b"abc def\x01\x1b-2\x18\x7fX\r".as_slice(),
            "X",
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_numeric_unix_line_discard_parity() {
    let cases = [
        ("zero", b"abc def\x1b0\x15X\r".as_slice()),
        ("negative_one", b"abc def\x1b-\x31\x15X\r".as_slice()),
        ("negative_two", b"abc def\x1b-\x32\x15X\r".as_slice()),
        ("two", b"abc def\x1b2\x15X\r".as_slice()),
        ("uncounted", b"abc def\x15X\r".as_slice()),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: b"X",
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_zero_prefix_delete_bell_parity() {
    let cases = [
        (
            "delete_two",
            b"abcdef\x01\x1b2\x04X\r".as_slice(),
            "Xcdef",
            0,
        ),
        (
            "delete_three",
            b"abcdef\x01\x1b3\x04X\r".as_slice(),
            "Xdef",
            0,
        ),
        (
            "delete_zero",
            b"abcdef\x01\x1b0\x04X\r".as_slice(),
            "Xabcdef",
            0,
        ),
        ("delete_zero_empty", b"\x1b0\x04X\r".as_slice(), "X", 1),
        (
            "delete_negative_one",
            b"abcdef\x01\x1b-\x31\x04X\r".as_slice(),
            "Xabcdef",
            1,
        ),
        (
            "delete_uncounted",
            b"abcdef\x01\x04X\r".as_slice(),
            "Xbcdef",
            0,
        ),
        (
            "backward_delete_two",
            b"abcdef\x1b2\x7fX\r".as_slice(),
            "abcdX",
            0,
        ),
        (
            "backward_delete_zero",
            b"abcdef\x1b0\x7fX\r".as_slice(),
            "abcdefX",
            0,
        ),
        (
            "backward_delete_zero_empty",
            b"\x1b0\x7fX\r".as_slice(),
            "X",
            1,
        ),
        (
            "backward_delete_zero_at_beginning",
            b"abc\x01\x1b0\x7fX\r".as_slice(),
            "Xabc",
            1,
        ),
        (
            "backward_delete_negative_one",
            b"abcdef\x1b-\x31\x7fX\r".as_slice(),
            "abcdefX",
            1,
        ),
        (
            "backward_delete_uncounted",
            b"abcdef\x7fX\r".as_slice(),
            "abcdeX",
            0,
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_numeric_word_kill_prefix_parity() {
    let cases = [
        (
            "kill_word_two",
            b"abc def\x01\x1b2\x1b\x64X\r".as_slice(),
            "X",
        ),
        (
            "kill_word_zero",
            b"abc def\x01\x1b0\x1b\x64X\r".as_slice(),
            "Xabc def",
        ),
        (
            "kill_word_negative_one",
            b"abc def\x01\x1b-\x31\x1b\x64X\r".as_slice(),
            "Xabc def",
        ),
        (
            "backward_kill_word_two",
            b"abc def\x1b2\x1b\x7fX\r".as_slice(),
            "X",
        ),
        (
            "backward_kill_word_zero",
            b"abc def\x1b0\x1b\x7fX\r".as_slice(),
            "abc defX",
        ),
        (
            "backward_kill_word_negative_one",
            b"abc def\x1b-\x31\x1b\x7fX\r".as_slice(),
            "abc defX",
        ),
        (
            "kill_word_uncounted",
            b"abc def\x01\x1b\x64X\r".as_slice(),
            "X def",
        ),
        (
            "backward_kill_word_uncounted",
            b"abc def\x1b\x7fX\r".as_slice(),
            "abc X",
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_numeric_transpose_prefix_parity() {
    let cases = [
        (
            "transpose_chars_two",
            b"abcdef\x01\x06\x06\x1b2\x14X\r".as_slice(),
            "acdbXef",
            0,
        ),
        (
            "transpose_chars_three",
            b"abcdef\x01\x06\x06\x1b3\x14X\r".as_slice(),
            "acdebXf",
            0,
        ),
        (
            "transpose_chars_zero",
            b"abcdef\x01\x06\x06\x1b0\x14X\r".as_slice(),
            "abXcdef",
            0,
        ),
        (
            "transpose_chars_negative_one",
            b"abcdef\x01\x06\x06\x1b-\x31\x14X\r".as_slice(),
            "abXcdef",
            0,
        ),
        (
            "transpose_chars_uncounted",
            b"abcdef\x01\x06\x06\x14X\r".as_slice(),
            "acbXdef",
            0,
        ),
        (
            "transpose_words_two",
            b"abc def ghi\x1b2\x1b\x74X\r".as_slice(),
            "ghi def abcX",
            0,
        ),
        (
            "transpose_words_zero",
            b"abc def ghi\x1b0\x1b\x74X\r".as_slice(),
            "abc def ghiX",
            0,
        ),
        (
            "transpose_words_negative_one",
            b"abc def ghi\x1b-\x31\x1b\x74X\r".as_slice(),
            "abc def ghiX",
            1,
        ),
        (
            "transpose_words_uncounted",
            b"abc def ghi\x1b\x74X\r".as_slice(),
            "abc ghi defX",
            0,
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_numeric_word_case_prefix_parity() {
    let cases = [
        (
            "upcase_word_two",
            b"abc def ghi\x01\x1b2\x1b\x75X\r".as_slice(),
            "ABC DEFX ghi",
        ),
        (
            "upcase_word_zero",
            b"abc def ghi\x01\x1b0\x1b\x75X\r".as_slice(),
            "Xabc def ghi",
        ),
        (
            "upcase_word_negative_one",
            b"abc def ghi\x01\x1b-\x31\x1b\x75X\r".as_slice(),
            "Xabc def ghi",
        ),
        (
            "upcase_word_uncounted",
            b"abc def ghi\x01\x1b\x75X\r".as_slice(),
            "ABCX def ghi",
        ),
        (
            "downcase_word_two",
            b"ABC DEF GHI\x01\x1b2\x1b\x6cX\r".as_slice(),
            "abc defX GHI",
        ),
        (
            "downcase_word_zero",
            b"ABC DEF GHI\x01\x1b0\x1b\x6cX\r".as_slice(),
            "XABC DEF GHI",
        ),
        (
            "downcase_word_negative_one",
            b"ABC DEF GHI\x01\x1b-\x31\x1b\x6cX\r".as_slice(),
            "XABC DEF GHI",
        ),
        (
            "downcase_word_uncounted",
            b"ABC DEF GHI\x01\x1b\x6cX\r".as_slice(),
            "abcX DEF GHI",
        ),
        (
            "capitalize_word_two",
            b"abc def ghi\x01\x1b2\x1b\x63X\r".as_slice(),
            "Abc DefX ghi",
        ),
        (
            "capitalize_word_zero",
            b"abc def ghi\x01\x1b0\x1b\x63X\r".as_slice(),
            "Xabc def ghi",
        ),
        (
            "capitalize_word_negative_one",
            b"abc def ghi\x01\x1b-\x31\x1b\x63X\r".as_slice(),
            "Xabc def ghi",
        ),
        (
            "capitalize_word_uncounted",
            b"abc def ghi\x01\x1b\x63X\r".as_slice(),
            "AbcX def ghi",
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_unbound_esc_matches_like_bash() {
    let vi = "set editing-mode vi";
    let em_pair: &[u8] = b"\x1b\x1babc\r";
    let em_meta: &[u8] = b"\x1bqabc\r";
    let vi_double: &[u8] = b"\x1b\x1b\r";
    let vi_triple: &[u8] = b"\x1b\x1b\x1b\r";
    let vi_meta: &[u8] = b"\x1b\x1bqabc\r";
    let cases = [
        ("vi_double", vi_double, vi, "", 0),
        ("vi_triple", vi_triple, vi, "", 0),
        ("vi_meta", vi_meta, vi, "bc", 1),
        ("em_pair", em_pair, "", "abc", 1),
        ("em_meta", em_meta, "", "abc", 1),
    ];
    for inputrc in [vi, ""] {
        let batched = cases
            .iter()
            .filter(|case| case.2 == inputrc)
            .map(|(context, keys, _, expected, bells)| BatchedEditingCase {
                context,
                keys: keys.to_vec(),
                expected: expected.as_bytes(),
                expected_bells: Some(*bells),
            })
            .collect::<Vec<_>>();
        let cwd = std::env::current_dir().expect("current directory");
        assert_batched_editing_cases(&cwd, inputrc, &[], &batched);
    }
}

#[test]
fn bash_readline_and_sushline_char_move_edges_ring_like_bash() {
    let cases = [
        ("back_at_start", b"abc\x01\x02\r".as_slice(), "abc", 1),
        ("fwd_at_end", b"abc\x06\r".as_slice(), "abc", 1),
        ("back_over_count", b"abc\x1b5\x02\r".as_slice(), "abc", 1),
        ("fwd_over_count", b"abc\x1b5\x06\r".as_slice(), "abc", 1),
        ("back_exact_count", b"abc\x1b2\x02\r".as_slice(), "abc", 0),
        ("back_zero_count", b"abc\x1b0\x02\r".as_slice(), "abc", 0),
        ("back_negative", b"abc\x1b-\x02\r".as_slice(), "abc", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_match_lone_bracketed_paste_end() {
    let keys = b"\x1b[201~abc\r";
    for inputrc in ["", "set enable-bracketed-paste off\n"] {
        let bash = run_bash_readline_with_term(keys, inputrc, Some("xterm-256color"));
        let sushline = run_sushline_harness_with_term(keys, inputrc, Some("xterm-256color"));
        for (name, output) in [("bash", &bash), ("sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some("~abc"),
                "{name}, inputrc={inputrc:?}: {output:?}"
            );
            assert_eq!(
                bell_count(output),
                1,
                "{name}, inputrc={inputrc:?}: {output:?}"
            );
        }
    }
}

#[test]
fn bash_and_sushline_match_bracketed_paste_terminal_mode_matrix() {
    let cases = [
        (Some("xterm-256color"), "", true),
        (Some("vt100"), "", true),
        (Some("vt52"), "", false),
        (Some("dumb"), "", false),
        (None, "", false),
        (Some("dumb"), "set enable-bracketed-paste on\n", true),
        (Some("vt52"), "set enable-bracketed-paste on\n", true),
        (
            Some("xterm-256color"),
            "set enable-bracketed-paste off\n",
            false,
        ),
    ];

    for (term, inputrc, expected) in cases {
        let bash = run_bash_readline_with_term(b"\r", inputrc, term);
        let sushline = run_sushline_harness_with_term(b"\r", inputrc, term);
        for (name, output) in [("bash", &bash), ("sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(""),
                "{name}, TERM={term:?}, inputrc={inputrc:?}: {output:?}"
            );
            assert_eq!(
                output.contains("\x1b[?2004h"),
                expected,
                "{name}, TERM={term:?}, inputrc={inputrc:?}: {output:?}"
            );
            assert_eq!(
                output.contains("\x1b[?2004l"),
                expected,
                "{name}, TERM={term:?}, inputrc={inputrc:?}: {output:?}"
            );
        }
    }
}

#[test]
fn bash_and_sushline_insert_complete_bracketed_paste_before_enter() {
    let (bash_frames, sushline_frames) =
        run_bracketed_paste_checkpoints(b"\x1b[200~abcdefghijklmnop\x1b[201~", false);

    for (name, frames) in [("Bash", &bash_frames), ("Sushline", &sushline_frames)] {
        assert!(
            !frames[0].contains("SUSHLINE_ACCEPTED:"),
            "{name} accepted before Enter: {frames:?}"
        );
        assert!(
            frames[0].contains("abcdefghijklmnop"),
            "{name} did not insert the full paste after its terminator: {frames:?}"
        );
        assert_eq!(
            accepted_line(&frames[1]).as_deref(),
            Some("abcdefghijklmnop"),
            "{name}: {frames:?}"
        );
    }
}

#[test]
fn bash_read_e_and_sushline_expose_bracketed_paste_cr_boundary() {
    // In this fixture, Readline maps pasted CR to LF; Bash `read -e` reports
    // only the first line while Sushline exposes the full editor byte buffer.
    let (bash_frames, sushline_frames) =
        run_bracketed_paste_checkpoints(b"\x1b[200~a\rb\x1b[201~", true);

    for (name, frames) in [("bash", &bash_frames), ("sushline", &sushline_frames)] {
        assert!(
            !frames[0].contains("SUSHLINE_ACCEPTED:"),
            "{name} accepted before the later CR: {frames:?}"
        );
    }
    let bash_line = bash_frames[1]
        .split_once("SUSHLINE_ACCEPTED:")
        .expect("Bash accepted marker")
        .1;
    let sushline_line = sushline_frames[1]
        .split_once("SUSHLINE_ACCEPTED:")
        .expect("Sushline accepted marker")
        .1;
    assert!(bash_line.starts_with("a\r\n"), "{bash_line:?}");
    assert!(sushline_line.starts_with("a\r\nb\r\n"), "{sushline_line:?}");
    let accepted_hex = |frames: &[String]| {
        frames[1]
            .split_once("SUSHLINE_ACCEPTED_HEX:")
            .expect("accepted line hex")
            .1
            .split(['\r', '\n'])
            .next()
            .unwrap()
            .to_owned()
    };
    assert_eq!(accepted_hex(&bash_frames), "61");
    assert_eq!(accepted_hex(&sushline_frames), "610a62");
}

#[test]
fn bash_and_sushline_insert_control_bytes_literally_in_bracketed_paste() {
    let inputrc = "set enable-bracketed-paste on\nset bell-style audible\n";
    for term in [Some("xterm-256color"), Some("dumb")] {
        for (byte, expected) in [
            (0x01, "a\u{1}b"),
            (0x09, "a\u{9}b"),
            (0x0b, "a\u{b}b"),
            (0x12, "a\u{12}b"),
            (0x1b, "a\u{1b}b"),
            (0x7f, "a\u{7f}b"),
        ] {
            let mut keys = b"\x1b[200~a".to_vec();
            keys.push(byte);
            keys.extend_from_slice(b"b\x1b[201~\r");
            let bash = run_bash_readline_with_term(&keys, inputrc, term);
            let sushline = run_sushline_harness_with_term(&keys, inputrc, term);
            for (name, output) in [("Bash", &bash), ("Sushline", &sushline)] {
                assert_eq!(
                    accepted_line(output).as_deref(),
                    Some(expected),
                    "{name} TERM={term:?} byte={byte:#04x}: {output:?}"
                );
                assert_eq!(
                    bell_count(output),
                    0,
                    "{name} TERM={term:?} byte={byte:#04x}: {output:?}"
                );
            }
        }
    }
}

#[test]
fn bash_and_sushline_insert_multibyte_payload_literally_in_bracketed_paste() {
    if !c_utf8_locale_available() {
        return;
    }

    let inputrc = "set enable-bracketed-paste on\n";
    let env = [("LC_ALL", "C.UTF-8")];
    for payload in ["é", "中", "🦀"] {
        let keys = format!("\x1b[200~a{payload}b\x1b[201~\r").into_bytes();
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(&keys, inputrc, &env);
        let expected = format!("a{payload}b");
        for (name, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert!(
                output.contains("\x1b[?2004h"),
                "{name} payload={payload:?} did not enable bracketed paste: {output:?}"
            );
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected.as_str()),
                "{name} payload={payload:?}: {output:?}"
            );
            assert_eq!(
                bell_count(output),
                0,
                "{name} payload={payload:?}: {output:?}"
            );
        }
    }
}

#[test]
fn bash_and_sushline_match_cr_splitting_partial_paste_end_marker() {
    let keys = b"\x1b[200~abc\x1b[201\r~\x1b[201~\r";
    let inputrc = "set enable-bracketed-paste on\nset bell-style audible\n";
    let bash = run_bash_readline_with_term(keys, inputrc, Some("xterm-256color"));
    let sushline = run_sushline_harness_with_term(keys, inputrc, Some("xterm-256color"));

    assert_eq!(
        accepted_line(&bash).as_deref(),
        Some("abc\x1b[201"),
        "{bash:?}"
    );
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("abc\x1b[201"),
        "{sushline:?}"
    );
}

#[test]
fn bash_and_sushline_match_complete_bracketed_paste_fixtures() {
    let framed_paste = b"\x1b[200~abc\x1b[201~\r";
    for (term, inputrc) in [
        (Some("xterm-256color"), ""),
        (Some("xterm-256color"), "set enable-bracketed-paste off\n"),
        (Some("dumb"), "set enable-bracketed-paste on\n"),
    ] {
        let bash = run_bash_readline_with_term(framed_paste, inputrc, term);
        let sushline = run_sushline_harness_with_term(framed_paste, inputrc, term);
        assert_eq!(accepted_line(&bash).as_deref(), Some("abc"), "{bash:?}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some("abc"),
            "{sushline:?}"
        );
        assert_eq!(bell_count(&bash), 0, "{bash:?}");
        assert_eq!(bell_count(&sushline), 0, "{sushline:?}");
    }

    // Pasted text sets the mark at its starting point in both editors.
    let mark_keys = b"\x1b[200~abc\x1b[201~\x18\x18X\r";
    let bash = run_bash_readline_with_term(mark_keys, "", Some("xterm-256color"));
    let sushline = run_sushline_harness_with_term(mark_keys, "", Some("xterm-256color"));
    assert_eq!(accepted_line(&bash).as_deref(), Some("Xabc"), "{bash:?}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("Xabc"),
        "{sushline:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_insert_partial_bracketed_paste_at_true_pty_eof() {
    // The PTY master stays open. Canonical VEOF releases the partial paste and
    // produces a zero-byte read; the child must remain alive until the later LF.
    for (suffix, expected) in [(&b""[..], "partial"), (&b"\x1b[201"[..], "partial\x1b[201")] {
        let bash = run_bash_readline_with_canonical_paste_eof(suffix);
        let sushline = run_sushline_harness_with_canonical_paste_eof(suffix);

        assert_eq!(accepted_line(&bash).as_deref(), Some(expected), "{bash}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "{sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_multibyte_character_search_matches_like_bash() {
    // A character search takes a character, so a multibyte target is one
    // character: the search matches it and consumes the whole character,
    // like GNU. The vi mark commands take one byte, so a multibyte mark
    // name is not a name and the rest of the character arrives as ordinary
    // input. Measured against Bash 5.3 in a PTY. Runtime observation, not
    // GNU source proof.
    let vi = "set editing-mode vi";
    for (desc, keys, inputrc, expected, bells) in [
        (
            "emacs_no_match",
            b"abc\x01\x1d\xC3\xA9\r".as_slice(),
            "",
            "abc",
            1,
        ),
        (
            "emacs_match",
            b"a\xC3\xA9bc\x01\x1d\xC3\xA9\x04\r".as_slice(),
            "",
            "abc",
            0,
        ),
        (
            "emacs_backward_match",
            b"a\xC3\xA9bc\x1b\x1d\xC3\xA9\x04\r".as_slice(),
            "",
            "abc",
            0,
        ),
        (
            "emacs_no_match_wide",
            b"abc\x01\x1d\xE2\x82\xAC\r".as_slice(),
            "",
            "abc",
            1,
        ),
        ("vi_no_match", b"ab\x1b0f\xC3\xA9\r".as_slice(), vi, "ab", 1),
        (
            "vi_match",
            b"a\xC3\xA9b\x1b0f\xC3\xA9\x1biX\x1b\r".as_slice(),
            vi,
            "aXéb",
            0,
        ),
        (
            "vi_backward_match",
            b"a\xC3\xA9b\x1b$F\xC3\xA9\x1biX\x1b\r".as_slice(),
            vi,
            "aXéb",
            0,
        ),
        (
            "vi_no_match_wide",
            b"abc\x1b0f\xE2\x82\xAC\r".as_slice(),
            vi,
            "abc",
            1,
        ),
        (
            "vi_mark_name_is_one_byte",
            b"abc\x1b0m\xE2\x82\xAC\r".as_slice(),
            vi,
            "abc",
            3,
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

#[test]
fn bash_readline_and_sushline_vi_mark_names_are_lowercase_letters_like_bash() {
    // GNU Readline names a vi mark by a lowercase ASCII letter and rings
    // for any other name. Measured against Bash 5.3 in a PTY. Runtime
    // observation, not GNU source proof.
    let vi = "set editing-mode vi";
    for (desc, keys, bells) in [
        ("lower", b"abc\x1b0ma\r".as_slice(), 0),
        ("upper", b"abc\x1b0mA\r".as_slice(), 1),
        ("digit", b"abc\x1b0m1\r".as_slice(), 1),
        ("goto_unset_lower", b"abc\x1b0`a\r".as_slice(), 1),
        ("goto_unset_upper", b"abc\x1b0`A\r".as_slice(), 1),
        ("set_then_goto", b"abc\x1b0ma\x1b0`a\r".as_slice(), 0),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, vi);
        let sushline = run_sushline_harness_with_inputrc(keys, vi);
        assert_bash_sushline_line_and_bells(desc, "abc", bells, &bash, &sushline);
    }
}

#[test]
fn bash_readline_and_sushline_byte_motions_land_on_utf8_boundaries() {
    if !c_utf8_locale_available() {
        return;
    }

    let locale_env = [("LC_ALL", "C.UTF-8")];
    let forward = r#""\C-o": forward-byte"#;
    let backward = r#""\C-o": backward-byte"#;
    for (inputrc, keys, expected) in [
        (forward, "αβγ\u{1}\u{f}\u{f}X\r".as_bytes(), "αXβγ"),
        (backward, "αβγ\u{2}\u{f}\u{f}Y\r".as_bytes(), "αYβγ"),
    ] {
        let bash = run_bash_readline_with_bindings_and_env(keys, inputrc, &locale_env);
        let sushline = run_sushline_harness_with_inputrc_and_env(keys, inputrc, &locale_env);
        let context = format!("keys={keys:?}\nbash={bash}\nsushline={sushline}");
        assert_eq!(accepted_line(&bash).as_deref(), Some(expected), "{context}");
        assert_eq!(accepted_line(&sushline), accepted_line(&bash), "{context}");
    }
}

#[test]
fn bash_and_sushline_keep_negative_sign_after_bare_minus() {
    let inputrc = "set bind-tty-special-chars off\n\"\\C-o\": universal-argument\n";
    // A bare minus after a sign-only argument is not a second sign on GNU:
    // the argument stays negative and the following self-insert is dropped.
    // Meta-prefixed minuses still toggle the sign.
    let cases = [
        ("meta minus then bare minus", b"\x1b--X\r".as_slice(), ""),
        (
            "meta minus then two bare minuses",
            b"\x1b---X\r".as_slice(),
            "",
        ),
        (
            "universal then two bare minuses",
            b"\x0f--X\r".as_slice(),
            "",
        ),
        ("bare minus then digit", b"\x1b--1X\r".as_slice(), ""),
        ("two meta minuses", b"\x1b-\x1b-X\r".as_slice(), "X"),
        (
            "universal minus then meta minus",
            b"\x0f-\x1b-X\r".as_slice(),
            "X",
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_read_consecutive_bytes_for_negative_quoted_insert() {
    let cases = [
        (
            "minus meta one",
            b"\x1b-\x1b1\x16abcdefghijk\r".as_slice(),
            Some("abcdefghijk"),
        ),
        (
            "minus meta two",
            b"\x1b-\x1b2\x16abcdefghijkl\r".as_slice(),
            Some("abcdefghijkl"),
        ),
        (
            "enter as the last quoted byte",
            b"\x1b-\x1b1\x16abcdefghij\r\x7fX\r".as_slice(),
            Some("abcdefghijX"),
        ),
        (
            "positive count repeats one byte",
            b"\x1b2\x16abc\r".as_slice(),
            Some("aabc"),
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.expect("accepted line pinned").as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases_unpinned_bells(&cwd, "", &[], &batched);
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_pin_multiline_bracketed_paste_across_resize() {
    use portable_pty::CommandBuilder;

    let dir = tempfile::tempdir().expect("paste resize dir");
    let inputrc = "set enable-bracketed-paste on\nset bell-style audible\n";
    let inputrc_path = dir.path().join("inputrc");
    fs::write(&inputrc_path, inputrc).expect("write inputrc");
    let mut bash_command = CommandBuilder::new("bash");
    bash_command.env("INPUTRC", inputrc_path.as_os_str());
    bash_command.env("HISTFILE", dir.path().join("history").as_os_str());
    bash_command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    let mut sushline_command = sushline_harness_command();
    sushline_command.env("SUSHLINE_INPUTRC", inputrc);
    sushline_command.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline_command.env("SUSHLINE_HISTORY", "");

    for (editor, command) in [("Bash", bash_command), ("Sushline", sushline_command)] {
        let (output, post_resize) = run_pty_steps_then_resize_until_with_post_resize(
            command,
            &[(READY_PROMPT, &b"\x1b[200~first\nsecond\x1b[201~"[..])],
            dir.path(),
            pty_size(30, 100),
            PtyResizeAction {
                marker: "second",
                size: pty_size(12, 20),
                post_resize_marker: Some(READY_PROMPT),
                after_keys: b"\r",
            },
            "SUSHLINE_ACCEPTED:",
        );
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("first"),
            "{editor}: resize changed multiline paste acceptance\n{output:?}"
        );
        let redrawn = post_resize.split("SUSHLINE_ACCEPTED:").next().unwrap_or("");
        assert!(
            redrawn.contains("second"),
            "{editor}: second pasted line was not repainted after resize\n{post_resize:?}"
        );
        assert!(
            !output.contains("--More--"),
            "{editor}: unexpected pager prompt\n{output:?}"
        );
        assert_eq!(
            bell_count(&output),
            0,
            "{editor}: unexpected bell\n{output:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_pin_bracketed_paste_across_resize_before_end_marker() {
    use portable_pty::CommandBuilder;

    let dir = tempfile::tempdir().expect("paste resize dir");
    let inputrc = "set enable-bracketed-paste on\nset bell-style audible\n";
    let inputrc_path = dir.path().join("inputrc");
    fs::write(&inputrc_path, inputrc).expect("write inputrc");
    // Readline does not echo a paste payload before its end marker, so the
    // two pre-resize gates are short shell writes to the same terminal.
    let markers = r#"( sleep 1; printf '\rPASTE_NOW\n'; sleep 1; printf '\rRESIZE_NOW\n' ) & "#;
    let mut bash_command = CommandBuilder::new("bash");
    bash_command.env("INPUTRC", inputrc_path.as_os_str());
    bash_command.env("HISTFILE", dir.path().join("history").as_os_str());
    bash_command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"{markers}stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    let mut sushline_command = CommandBuilder::new("bash");
    isolate_startup_inputrc(&mut sushline_command);
    sushline_command.env("SUSHLINE_HARNESS", env!("CARGO_BIN_EXE_sushline-harness"));
    sushline_command.env("SUSHLINE_INPUTRC", inputrc);
    sushline_command.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline_command.env("SUSHLINE_HISTORY", "");
    sushline_command.args(["-c", &format!(r#"{markers}exec "$SUSHLINE_HARNESS""#)]);

    for (desc, second_step, after_keys) in [
        ("open frame", &b"def"[..], &b"\x1b[201~\r"[..]),
        ("partial end marker", &b"def\x1b[201"[..], &b"~\r"[..]),
    ] {
        for (editor, command) in [
            ("Bash", bash_command.clone()),
            ("Sushline", sushline_command.clone()),
        ] {
            let (output, post_resize) = run_pty_steps_then_resize_until_with_post_resize(
                command,
                &[
                    (READY_PROMPT, &b"\x1b[200~abc"[..]),
                    ("PASTE_NOW", second_step),
                ],
                dir.path(),
                pty_size(30, 100),
                PtyResizeAction {
                    marker: "RESIZE_NOW",
                    size: pty_size(12, 20),
                    post_resize_marker: None,
                    after_keys,
                },
                "SUSHLINE_ACCEPTED:",
            );
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some("abcdef"),
                "{editor} {desc}: {output:?}"
            );
            assert_eq!(bell_count(&output), 0, "{editor} {desc}: {output:?}");
            assert!(
                post_resize.contains("SUSHLINE_ACCEPTED:abcdef"),
                "{editor} {desc}: acceptance did not follow the resize\n{post_resize:?}"
            );
        }
    }
}

#[test]
fn bash_and_sushline_pin_insert_comment_default_and_numeric_toggle() {
    for (label, inputrc, keys, expected) in [
        ("default", "", b"alpha\x1b#".as_slice(), "#alpha"),
        (
            "explicit",
            "set comment-begin \"## \"",
            b"alpha\x1b#".as_slice(),
            "## alpha",
        ),
        (
            "numeric_insert",
            "",
            b"alpha\x1b3\x1b#".as_slice(),
            "#alpha",
        ),
        (
            "numeric_remove",
            "",
            b"#alpha\x1b3\x1b#".as_slice(),
            "alpha",
        ),
        (
            "explicit_remove",
            "set comment-begin \"## \"",
            b"## alpha\x1b3\x1b#".as_slice(),
            "alpha",
        ),
        (
            "partial_prefix",
            "set comment-begin \"## \"",
            b"#alpha\x1b3\x1b#".as_slice(),
            "## #alpha",
        ),
        ("empty_line", "", b"\x1b#".as_slice(), "#"),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        let context = format!("{label}: bash={bash} sushline={sushline}");
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "Bash accepted line differs\n{context}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "Sushline accepted line differs\n{context}"
        );
        assert_eq!(bell_count(&bash), 0, "Bash rang a bell\n{context}");
        assert_eq!(bell_count(&sushline), 0, "Sushline rang a bell\n{context}");
    }
}

#[test]
fn bash_readline_and_sushline_skip_csi_sequence_discards_the_tail() {
    // skip-csi-sequence discards the sequence tail through its final byte
    // after the binding that invoked it: an explicitly bound `\e[` or `\eO`
    // introducer is already consumed, while a bare introducer restarts on a
    // matching introducer. Both editors must then accept the following text.
    for (name, inputrc, keys, expected) in [
        (
            "csi_parameters",
            "\"\\e[\": skip-csi-sequence\n",
            &b"abc\x1b[99~X\r"[..],
            "abcX",
        ),
        (
            "csi_final_byte_only",
            "\"\\e[\": skip-csi-sequence\n",
            &b"abc\x1b[ZZX\r"[..],
            "abcZX",
        ),
        (
            "ss3_parameters",
            "\"\\eO\": skip-csi-sequence\n",
            &b"abc\x1bO99~X\r"[..],
            "abcX",
        ),
        (
            "ss3_final_byte",
            "\"\\eO\": skip-csi-sequence\n",
            &b"abc\x1bO[A X\r"[..],
            "abcA X",
        ),
        (
            "bare_bracket",
            "\"[\": skip-csi-sequence\n",
            &b"abc[99~X\r"[..],
            "abcX",
        ),
        (
            "bare_letter_o",
            "\"O\": skip-csi-sequence\n",
            &b"abcO99~X\r"[..],
            "abcX",
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "Bash {name}: {bash}"
        );
        assert_eq!(bell_count(&bash), 0, "Bash {name}: {bash}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "Sushline {name}: {sushline}"
        );
        assert_eq!(bell_count(&sushline), 0, "Sushline {name}: {sushline}");
    }
}

#[test]
fn bash_readline_and_sushline_arrow_key_prefix_rings_on_unbound_tail() {
    // GNU's arrow-key-prefix accepts a bound arrow code after the consumed
    // introducer. Any other tail rings once and consumes exactly one byte;
    // it is not a full CSI sequence, so a following final byte stays input.
    for (name, inputrc, seq, expected) in [
        (
            "ss3_digit",
            "\"\\eO\": arrow-key-prefix\n",
            &b"\x1bO99~"[..],
            "abc9~X",
        ),
        (
            "ss3_unbound_code",
            "\"\\eO\": arrow-key-prefix\n",
            &b"\x1bOP"[..],
            "abcX",
        ),
        (
            "ss3_second_introducer",
            "\"\\eO\": arrow-key-prefix\n",
            &b"\x1bO[A"[..],
            "abcAX",
        ),
        (
            "csi_digit",
            "\"\\e[\": arrow-key-prefix\n",
            &b"\x1b[1"[..],
            "abcX",
        ),
    ] {
        let mut keys = b"abc".to_vec();
        keys.extend_from_slice(seq);
        keys.extend_from_slice(b"X\r");
        let bash = run_bash_readline_with_inputrc_file(&keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(&keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "Bash {name}: {bash}"
        );
        assert_eq!(bell_count(&bash), 1, "Bash {name}: {bash}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "Sushline {name}: {sushline}"
        );
        assert_eq!(bell_count(&sushline), 1, "Sushline {name}: {sushline}");
    }
}

#[test]
fn bash_readline_and_sushline_full_key_skip_starts_in_the_tail() {
    for (name, inputrc, seq) in [
        (
            "csi_key",
            "\"\\e[1~\": skip-csi-sequence\n",
            &b"\x1b[1~99~"[..],
        ),
        (
            "ss3_key",
            "\"\\eOA\": skip-csi-sequence\n",
            &b"\x1bOA99~"[..],
        ),
    ] {
        let mut keys = b"abc".to_vec();
        keys.extend_from_slice(seq);
        keys.extend_from_slice(b"X\r");
        let bash = run_bash_readline_with_inputrc_file(&keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(&keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some("abcX"),
            "Bash {name}: {bash}"
        );
        assert_eq!(bell_count(&bash), 0, "Bash {name}: {bash}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some("abcX"),
            "Sushline {name}: {sushline}"
        );
        assert_eq!(bell_count(&sushline), 0, "Sushline {name}: {sushline}");
    }
}

#[test]
fn bash_readline_and_sushline_arrow_key_prefix_consumes_numeric_argument() {
    let inputrc = "\"\\eO\": arrow-key-prefix\n";
    for (name, count) in [("two", b'2'), ("three", b'3')] {
        let keys = [b"abc\x1b".as_slice(), &[count], b"\x1bO9X\r"].concat();
        let bash = run_bash_readline_with_inputrc_file(&keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(&keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some("abcX"),
            "Bash {name}: {bash}"
        );
        assert_eq!(bell_count(&bash), 1, "Bash {name}: {bash}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some("abcX"),
            "Sushline {name}: {sushline}"
        );
        assert_eq!(bell_count(&sushline), 1, "Sushline {name}: {sushline}");
    }
}

#[test]
fn bash_readline_and_sushline_custom_skip_starts_at_the_next_byte() {
    // GNU starts skipping at the next byte after any skip-csi-sequence
    // binding, not only after an ESC [ or ESC O introducer. It consumes
    // parameter/intermediate bytes through the first final byte; a nested
    // ESC ends the skip after being consumed.
    for (name, inputrc, keys, expected) in [
        (
            "single_byte_csi_final",
            "\"y\": skip-csi-sequence\n",
            &b"abcy[D X\r"[..],
            "abcD X",
        ),
        (
            "single_byte_parameters",
            "\"y\": skip-csi-sequence\n",
            &b"abcy[99~X\r"[..],
            "abc99~X",
        ),
        (
            "single_byte_without_introducer",
            "\"y\": skip-csi-sequence\n",
            &b"abcy9Z\r"[..],
            "abc",
        ),
        (
            "single_byte_space_parameter",
            "\"y\": skip-csi-sequence\n",
            &b"abcy Z\r"[..],
            "abc",
        ),
        (
            "single_byte_final_byte",
            "\"y\": skip-csi-sequence\n",
            &b"abcyZZ\r"[..],
            "abcZ",
        ),
        (
            "single_byte_ss3_final",
            "\"y\": skip-csi-sequence\n",
            &b"abcyOA X\r"[..],
            "abcA X",
        ),
        (
            "single_byte_nested_escape",
            "\"y\": skip-csi-sequence\n",
            &b"abcy\x1b[D X\r"[..],
            "abc[D X",
        ),
        (
            "escape_binding",
            "\"\\eY\": skip-csi-sequence\n",
            &b"abc\x1bY[D X\r"[..],
            "abcD X",
        ),
        (
            "multi_byte_binding",
            "\"y1\": skip-csi-sequence\n",
            &b"abcy1[D X\r"[..],
            "abcD X",
        ),
        (
            "control_byte_tabs",
            "\"y\": skip-csi-sequence\n",
            &b"abcy\x0931~X\r"[..],
            "abc31~X",
        ),
        (
            "control_byte_nul",
            "\"y\": skip-csi-sequence\n",
            &b"abcy\x0031~X\r"[..],
            "abc31~X",
        ),
        (
            "control_byte_del",
            "\"y\": skip-csi-sequence\n",
            &b"abcy\x7f31~X\r"[..],
            "abc31~X",
        ),
        (
            "control_byte_ctrl_a",
            "\"y\": skip-csi-sequence\n",
            &b"abcy\x01X\r"[..],
            "abcX",
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "Bash {name}: {bash}"
        );
        assert_eq!(bell_count(&bash), 0, "Bash {name}: {bash}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "Sushline {name}: {sushline}"
        );
        assert_eq!(bell_count(&sushline), 0, "Sushline {name}: {sushline}");
    }
}

#[test]
fn bash_readline_and_sushline_bare_arrow_prefix_uses_arrow_keymap() {
    let history = ["one", "two"];
    for (name, inputrc, keys, expected, bells) in [
        (
            "bracket_history",
            "\"[\": arrow-key-prefix\n",
            &b"abc[A\r"[..],
            Some("two"),
            0,
        ),
        (
            "bracket_history_twice",
            "\"[\": arrow-key-prefix\n",
            &b"abc[A[A\r"[..],
            Some("one"),
            0,
        ),
        (
            "bracket_history_return",
            "\"[\": arrow-key-prefix\n",
            &b"abc[A[B\r"[..],
            Some("abc"),
            0,
        ),
        (
            "bracket_backward",
            "\"[\": arrow-key-prefix\n",
            &b"abc[D X\r"[..],
            Some("ab Xc"),
            0,
        ),
        (
            "bracket_forward",
            "\"[\": arrow-key-prefix\n",
            &b"abc[D[C X\r"[..],
            Some("abc X"),
            0,
        ),
        (
            "bracket_unbound",
            "\"[\": arrow-key-prefix\n",
            &b"abc[D[H X\r"[..],
            Some("ab Xc"),
            1,
        ),
        (
            "ss3_history",
            "\"O\": arrow-key-prefix\n",
            &b"abcOA\r"[..],
            Some("two"),
            0,
        ),
        (
            "ss3_backward",
            "\"O\": arrow-key-prefix\n",
            &b"abcOD X\r"[..],
            Some("ab Xc"),
            0,
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            expected,
            "Bash {name}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "Bash {name}: {bash}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            expected,
            "Sushline {name}: {sushline}"
        );
        assert_eq!(bell_count(&sushline), bells, "Sushline {name}: {sushline}");
    }
}

#[test]
fn bash_readline_and_sushline_counted_bare_arrow_prefix() {
    let inputrc = "\"[\": arrow-key-prefix\n";
    let history = ["one", "two", "three"];
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (name, keys, expected, bells) in [
        ("history", &b"abc\x1b2[A\r"[..], "two", 0usize),
        ("movement", &b"abc\x1b2[D X\r"[..], "a Xbc", 0),
        ("unbound", &b"abc\x1b2[H X\r"[..], "abc X", 1),
    ] {
        contexts.push(name);
        cases.push((keys.to_vec(), expected, bells));
    }
    let batched = contexts
        .iter()
        .copied()
        .zip(cases)
        .map(|(context, (keys, expected, bells))| BatchedEditingCase {
            context,
            keys,
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases_seeded(&cwd, inputrc, &[], &history, &batched);
}

#[test]
fn bash_readline_and_sushline_skip_csi_sequence_introducers() {
    // A bare introducer restarts the skip when the tail begins with a matching
    // introducer; an explicitly bound `\e[`/`\eO` sequence ends at a nested ESC
    // after consuming it. Both editors accept the following text.
    for (name, binding, intro, tail, expected) in [
        ("bracket_csi", "[", &b"["[..], &b"\x1b[A"[..], Some("abcX")),
        (
            "bracket_ss3",
            "[",
            &b"["[..],
            &b"\x1bOA"[..],
            Some("abcOAX"),
        ),
        (
            "bracket_other",
            "[",
            &b"["[..],
            &b"\x1bX Z"[..],
            Some("abcX ZX"),
        ),
        ("letter_o_ss3", "O", &b"O"[..], &b"\x1bOA"[..], Some("abcX")),
        (
            "letter_o_csi",
            "O",
            &b"O"[..],
            &b"\x1b[A"[..],
            Some("abc[AX"),
        ),
        (
            "letter_o_other",
            "O",
            &b"O"[..],
            &b"\x1bX Z"[..],
            Some("abcX ZX"),
        ),
        (
            "csi_then_csi",
            "\\e[",
            &b"\x1b["[..],
            &b"\x1b[A"[..],
            Some("abc[AX"),
        ),
        (
            "csi_then_ss3",
            "\\e[",
            &b"\x1b["[..],
            &b"\x1bOA"[..],
            Some("abcOAX"),
        ),
        (
            "csi_then_other",
            "\\e[",
            &b"\x1b["[..],
            &b"\x1bX Z"[..],
            Some("abcX ZX"),
        ),
        (
            "ss3_then_csi",
            "\\eO",
            &b"\x1bO"[..],
            &b"\x1b[A"[..],
            Some("abc[AX"),
        ),
        (
            "ss3_then_ss3",
            "\\eO",
            &b"\x1bO"[..],
            &b"\x1bOA"[..],
            Some("abcOAX"),
        ),
    ] {
        let inputrc = format!("\"{binding}\": skip-csi-sequence\n");
        let mut keys = b"abc".to_vec();
        keys.extend_from_slice(intro);
        keys.extend_from_slice(tail);
        keys.extend_from_slice(b"X\r");
        let bash = run_bash_readline_with_inputrc_file(&keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(&keys, &inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            expected,
            "Bash {name}: {bash}"
        );
        assert_eq!(bell_count(&bash), 0, "Bash {name}: {bash}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            expected,
            "Sushline {name}: {sushline}"
        );
        assert_eq!(bell_count(&sushline), 0, "Sushline {name}: {sushline}");
    }
}

#[test]
fn bash_readline_and_sushline_arrow_prefix_lowercase_tails() {
    let cases: [(&str, &[u8], &[u8], &str); 8] = [
        ("[a at end", b"[", b"a!", "xyz!"),
        ("[a in middle", b"[", b"a!", "xy!z"),
        ("[d at end", b"[", b"d!", "xy!z"),
        ("Oa at end", b"O", b"a!", "xyz!"),
        ("Od at end", b"O", b"d!", "xy!z"),
        ("[d counted", b"[", b"d!", "ab!cd"),
        ("[a counted", b"[", b"a!", "abcd!"),
        ("[A counted", b"[", b"A!", "abcd!"),
    ];
    for (name, intro, tail, expected) in cases {
        let inputrc = format!(
            "\"{}\": arrow-key-prefix\n",
            if intro[0] == b'[' { "[" } else { "O" }
        );
        let mut keys = if name.contains("counted") {
            b"abcd".to_vec()
        } else {
            b"xyz".to_vec()
        };
        if name.contains("counted") {
            keys.extend_from_slice(b"\x1b2");
        }
        if name.contains("in middle") {
            keys.push(2);
        }
        keys.extend_from_slice(intro);
        keys.extend_from_slice(tail);
        keys.push(b'\r');
        let bash = run_bash_readline_with_inputrc_file(&keys, &inputrc);
        let sush = run_sushline_harness_with_inputrc(&keys, &inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "Bash {name}: {bash}"
        );
        assert_eq!(bell_count(&bash), 0, "Bash {name}: {bash}");
        assert_eq!(
            accepted_line(&sush).as_deref(),
            Some(expected),
            "Sushline {name}: {sush}"
        );
        assert_eq!(bell_count(&sush), 0, "Sushline {name}: {sush}");
    }
}

#[test]
fn bash_readline_and_sushline_lowercase_arrow_prefix_with_history() {
    let history: &[&str] = &["one", "two"];
    for (intro, inputrc) in [
        ("[", "\"[\": arrow-key-prefix\n"),
        ("O", "\"O\": arrow-key-prefix\n"),
    ] {
        let intro = intro.as_bytes()[0];
        let mut contexts = Vec::new();
        let mut cases = Vec::new();
        for (tail, expected) in [(b'a', "two!"), (b'b', "xyz!"), (b'c', "xyz!")] {
            let mut keys = b"xyz".to_vec();
            if tail == b'b' {
                keys.extend_from_slice(&[intro, b'A']);
            } else {
                keys.push(2);
            }
            keys.extend_from_slice(&[intro, tail]);
            keys.extend_from_slice(b"!\r");
            contexts.push(format!("intro {intro:?} tail {tail:?}"));
            cases.push((keys, expected));
        }
        let batched = contexts
            .iter()
            .zip(cases)
            .map(|(context, (keys, expected))| BatchedEditingCase {
                context: context.as_str(),
                keys,
                expected: expected.as_bytes(),
                expected_bells: Some(0),
            })
            .collect::<Vec<_>>();
        let cwd = std::env::current_dir().expect("current directory");
        assert_batched_editing_cases_seeded(&cwd, inputrc, &[], history, &batched);
    }
}

#[test]
fn bash_and_sushline_end_of_file_signals_only_for_eof_key() {
    // GNU Readline ties end-of-file to the terminal EOF character (Ctrl-D by
    // default), not to the `delete-char` command: a Delete key or any other
    // key bound to `delete-char` rings once on an empty line and keeps
    // reading. The `end-of-file` command signals EOF only when the terminal
    // EOF byte is invoked on an empty line; otherwise it rings once and does
    // not edit the line. Bash 5.3 PTY observation, not GNU source proof.
    for (desc, inputrc, keys, accepted, bells, eof) in [
        (
            "delete_key",
            "\"\\e[3~\": delete-char\n",
            b"\x1b[3~X\r".as_slice(),
            Some("X"),
            1,
            false,
        ),
        (
            "delete_key_tty_off",
            "set bind-tty-special-chars off\n\"\\e[3~\": delete-char\n",
            b"\x1b[3~X\r".as_slice(),
            Some("X"),
            1,
            false,
        ),
        (
            "custom_delete_char",
            "\"X\": delete-char\n",
            b"XY\r".as_slice(),
            Some("Y"),
            1,
            false,
        ),
        ("ctrl_d", "", b"\x04\r".as_slice(), None, 0, true),
        (
            "ctrl_d_tty_off",
            "set bind-tty-special-chars off\n",
            b"\x04\r".as_slice(),
            None,
            0,
            true,
        ),
        (
            "eof_key_empty",
            "\"X\": end-of-file\n",
            b"XY\r".as_slice(),
            Some("Y"),
            1,
            false,
        ),
        (
            "eof_key_eol",
            "\"X\": end-of-file\n",
            b"abcX\r".as_slice(),
            Some("abc"),
            1,
            false,
        ),
        (
            "eof_key_interior",
            "\"X\": end-of-file\n",
            b"abc\x1b[DX\r".as_slice(),
            Some("abc"),
            1,
            false,
        ),
        (
            "ctrl_d_empty",
            "\"\\C-d\": end-of-file\n",
            b"\x04\r".as_slice(),
            None,
            0,
            true,
        ),
        (
            "ctrl_d_eol",
            "\"\\C-d\": end-of-file\n",
            b"abc\x04\r".as_slice(),
            Some("abc"),
            1,
            false,
        ),
        (
            "ctrl_d_interior",
            "\"\\C-d\": end-of-file\n",
            b"abc\x1b[D\x04\r".as_slice(),
            Some("abc"),
            1,
            false,
        ),
    ] {
        let bash = run_bash_readline_eof_with_inputrc(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        for (side, output) in [("bash", &bash), ("sushline", &sushline)] {
            assert_eq!(
                output.contains("SUSHLINE_EOF"),
                eof,
                "{desc} {side}: {output}"
            );
            assert_eq!(
                accepted_line(output),
                accepted.map(str::to_string),
                "{desc} {side}: {output}"
            );
            assert_eq!(bell_count(output), bells, "{desc} {side}: {output}");
        }
    }
}

#[test]
fn bash_and_sushline_vi_backward_word_moves() {
    // GNU Readline's vi `b` treats a contiguous punctuation run as its own
    // word class: from inside or just after the run it lands at the run's
    // start, and only the next `b` reaches the preceding word. It reads the
    // NUL at end of line as non-whitespace, so `b` from the end crosses
    // trailing whitespace to the previous word. Bash 5.3 PTY observations for
    // these fixtures, not GNU source proof.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("after_run", "one--two three", 5, "biX", "oneX--two three"),
        ("run_end", "one--two three", 4, "biX", "oneX--two three"),
        ("run_start", "one--two three", 3, "biX", "Xone--two three"),
        ("at_space", "one--two three", 8, "biX", "one--Xtwo three"),
        ("next_word", "one--two three", 9, "biX", "one--Xtwo three"),
        ("one_space", "ab ", 3, "biX", "Xab "),
        ("two_spaces", "ab  ", 4, "biX", "Xab  "),
        (
            "long_line",
            "one--two three ",
            15,
            "biX",
            "one--two Xthree ",
        ),
        (
            "long_line_two_spaces",
            "one--two three  ",
            16,
            "biX",
            "one--two Xthree  ",
        ),
        ("no_trailing_space", "ab", 2, "biX", "Xab"),
        (
            "punctuation_line",
            "one--two three",
            14,
            "biX",
            "one--two Xthree",
        ),
        ("delete_from_end", "ab ", 3, "bdwiX", "X"),
    ];
    let batched = cases
        .iter()
        .map(|(context, text, left, motion, expected)| {
            let keys = format!("{text}\x1b0{}{motion}\r", "l".repeat(*left));
            BatchedEditingCase {
                context,
                keys: keys.into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: None,
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_end_word_moves() {
    // GNU Readline's vi `e` keeps a contiguous punctuation run as its own word
    // class: from inside a run it stops at the run's end, from the end of a run
    // it advances to the next run's end across whitespace, and from whitespace
    // it skips the gap to the end of the following run. Bash 5.3 PTY
    // observations for these fixtures, not GNU source proof.
    let inputrc = "set editing-mode vi";
    let cases = [
        (
            "word_interior",
            "one--two three",
            0,
            "eiX",
            "onXe--two three",
        ),
        ("word_end", "one--two three", 2, "eiX", "one-X-two three"),
        ("run_start", "one--two three", 3, "eiX", "one-X-two three"),
        ("run_end", "one--two three", 4, "eiX", "one--twXo three"),
        (
            "across_space",
            "one--two three",
            7,
            "eiX",
            "one--two threXe",
        ),
        ("change_run", "one--two three", 2, "ceX", "onXtwo three"),
        (
            "change_after_run",
            "one--two three",
            4,
            "ceX",
            "one-X three",
        ),
        (
            "big_end_unchanged",
            "one--two three",
            2,
            "EiX",
            "one--twXo three",
        ),
        ("space", "ab cd", 2, "eiX", "ab cXd"),
        ("space_run", "ab   cd", 2, "eiX", "ab   cXd"),
        ("counted", "ab cd ef", 2, "2eiX", "ab cd eXf"),
        ("delete", "ab cd", 2, "de", "ab"),
        ("change", "one !!!two", 4, "ceX", "one Xtwo"),
        ("punctuation", "one--two three", 8, "eiX", "one--two threXe"),
    ];
    let batched = cases
        .iter()
        .map(|(context, text, left, motion, expected)| {
            let keys = format!("{text}\x1b0{}{motion}\r", "l".repeat(*left));
            BatchedEditingCase {
                context,
                keys: keys.into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: None,
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_delete_moves() {
    // GNU backs the cursor up after a delete reaches the end of the line.
    // The inserted X shows the point: these counts start inside a word or
    // punctuation run and delete across the rest of the line. Text removed by
    // `x` or a counted `x` is stored for `p`/`P`. Bash 5.3 PTY observations.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("dollar", "one two three", 3, "d$iX", "onXe"),
        ("D", "one two three", 3, "DiX", "onXe"),
        ("last_word", "one two three", 8, "dwiX", "one twoX "),
        ("two_words", "one two three", 5, "d2wiX", "one Xt"),
        ("punctuation", "one--two three", 5, "d2wiX", "one-X-"),
        ("punctuation_late", "one--two three", 6, "d2wiX", "one--Xt"),
        ("three_words", "one--two three", 3, "d3wiX", "onXe"),
        ("x", "abc", 2, "xiX", "aXb"),
        ("two_x", "abc", 2, "2xiX", "aXb"),
        ("three_x", "abcd", 3, "3xiX", "abXc"),
        ("x_multibyte", "aéb", 2, "xiX", "aXé"),
        ("put_after", "abc", 2, "xp", "abc"),
        ("put_before", "abc", 2, "xP", "acb"),
        ("counted_from_start", "abc", 0, "2xp", "cab"),
        ("count_overrun", "abc", 2, "3xp", "abc"),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, line, left, motion, expected) in cases {
        let keys = format!("{line}\x1b0{}{motion}\r", "l".repeat(left));
        let is_ascii = keys.is_ascii();
        let case = BatchedEditingCase {
            context,
            keys: keys.into_bytes(),
            expected: expected.as_bytes(),
            expected_bells: None,
        };
        if is_ascii {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases_unpinned_bells(cwd, inputrc, &[], &ascii);
    assert_batched_editing_cases_unpinned_bells(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_vi_change_word_moves() {
    // GNU Readline's vi `cw` changes one word-class run, treating a
    // punctuation run as its own class and preserving whitespace after a word;
    // `dw` crosses that whitespace. Whitespace under the cursor changes one
    // character, and trailing whitespace is handled with GNU's temporary
    // blank. Bash 5.3 PTY observations for these fixtures and counts, not a
    // general vi word-class rule.
    let inputrc = "set editing-mode vi";
    let cases = [
        (
            "change_run_start",
            "one--two three",
            3,
            "cwX",
            "oneXtwo three",
        ),
        (
            "change_run_end",
            "one--two three",
            4,
            "cwX",
            "one-Xtwo three",
        ),
        (
            "change_word_space",
            "one--two three",
            5,
            "cwX",
            "one--X three",
        ),
        (
            "change_word_end",
            "one--two three",
            7,
            "cwX",
            "one--twX three",
        ),
        (
            "change_whitespace",
            "one--two three",
            8,
            "cwX",
            "one--twoXthree",
        ),
        (
            "delete_run_start",
            "one--two three",
            3,
            "dwiX",
            "oneXtwo three",
        ),
        (
            "delete_run_end",
            "one--two three",
            4,
            "dwiX",
            "one-Xtwo three",
        ),
        (
            "delete_word_space",
            "one--two three",
            5,
            "dwiX",
            "one--Xthree",
        ),
        (
            "change_twice_word",
            "one--two three",
            0,
            "c2wX",
            "Xtwo three",
        ),
        (
            "change_twice_run",
            "one--two three",
            2,
            "c2wX",
            "onXtwo three",
        ),
        ("change_twice_space", "one--two three", 5, "c2wX", "one--X"),
        ("delete_twice", "one--two three", 3, "d2wiX", "oneXthree"),
        ("change_bigword", "one--two three", 0, "cWX", "X three"),
        ("delete_bigword", "one--two three", 0, "dWiX", "Xthree"),
        ("interior_run", "one  two", 3, "cwX", "oneX two"),
        ("interior_run_middle", "one  two", 4, "cwX", "one Xtwo"),
        ("leading_run", "  leading", 0, "cwX", "X leading"),
        ("longer_run", "one   two", 3, "cwX", "oneX  two"),
        ("longer_run_middle", "one   two", 4, "cwX", "one X two"),
        ("last_trailing_space", "one ", 2, "cwX", "onX"),
        ("at_end_after_space", "one ", 3, "cwX", "oneX"),
        ("last_of_trailing_run", "one  ", 4, "cwX", "one X"),
        ("first_of_trailing_run", "one  ", 3, "cwX", "oneX"),
        (
            "counted_from_space",
            "one  two three",
            3,
            "c2wX",
            "oneX three",
        ),
        ("counted_from_leading", "  leading two", 0, "c2wX", "X two"),
        ("word_at_end", "one", 2, "cwX", "onX"),
    ];
    let batched = cases
        .iter()
        .map(|(context, text, left, motion, expected)| {
            let keys = format!("{text}\x1b0{}{motion}\r", "l".repeat(*left));
            BatchedEditingCase {
                context,
                keys: keys.into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: None,
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_backward_word_follows_gnu_boundaries() {
    // GNU Readline's `rl_vi_bword` algorithm stops at the boundary
    // between an identifier run and a punctuation run, but backtracks over a
    // short run when the next class boundary belongs to a one-character
    // word. Bash 5.3 PTY observations for these line shapes and counts.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("one_char_word", "a-b", 2, "b", "@a-b"),
        ("one_char_word_long_run", "a--b", 3, "b", "@a--b"),
        ("long_word", "aa-b", 3, "b", "aa@-b"),
        ("long_word_long_run", "aa--b", 4, "b", "aa@--b"),
        ("one_char_two_letter_target", "a-bb", 2, "b", "@a-bb"),
        ("inside_target", "a-bb", 3, "b", "a-@bb"),
        ("long_words", "one--two", 5, "b", "one@--two"),
        ("across_space", "a b", 2, "b", "@a b"),
        ("previous_one_char_word", "a b c", 4, "b", "a @b c"),
        ("count_two", "one--two three", 5, "2b", "@one--two three"),
        ("one_char_eol", "one--b", 6, "b", "one@--b"),
        ("one_char_after_space_eol", "abc d", 5, "b", "@abc d"),
        ("two_char_eol", "one-bb", 6, "b", "one-@bb"),
        ("one_char_only", "b", 1, "b", "@b"),
    ];
    let batched = cases
        .iter()
        .map(|(context, text, left, motion, expected)| {
            let keys = format!("{text}\x1b0{}{motion}i@\r", "l".repeat(*left));
            BatchedEditingCase {
                context,
                keys: keys.into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: None,
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

#[test]
fn bash_readline_and_sushline_custom_arrow_key_prefix_bindings() {
    // GNU selects the arrow keymap from the command, not from whether the
    // binding ends in `[` or `O`. Bash 5.3 PTY observations for a single-byte
    // custom prefix and for a bare ESC binding, with bound and unbound tails.
    // The unbound tail row ends with a second accept, because the first one is
    // consumed by the pending arrow sequence: the read still completes and the
    // line shows that the tail inserted nothing.
    let custom = "\"x\": arrow-key-prefix\n";
    let escape = "\"\\e\": arrow-key-prefix\n";
    let ctrl_o = "\"\\C-o\": arrow-key-prefix\n";
    for (desc, inputrc, keys, expected, bells) in [
        ("backward", custom, &b"abcxDX\r"[..], Some("abXc"), 0),
        ("lowercase_tail", custom, &b"abcxDx\r\r"[..], Some("abc"), 1),
        ("forward", custom, &b"abcxCX\r"[..], Some("abcX"), 1),
        ("unbound_tail", custom, &b"abcxHX\r"[..], Some("abcX"), 1),
        (
            "escape_csi",
            escape,
            &b"abc\x1b[D X\r"[..],
            Some("ab Xc"),
            0,
        ),
        (
            "escape_ss3",
            escape,
            &b"abc\x1bOD X\r"[..],
            Some("ab Xc"),
            0,
        ),
        (
            "ctrl_o_csi",
            ctrl_o,
            &b"abc\x0f\x1b[1;5CX\r"[..],
            Some("abc[1;5CX"),
            1,
        ),
        (
            "ctrl_o_backward",
            ctrl_o,
            &b"abc\x0fDX\r"[..],
            Some("abXc"),
            0,
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            expected,
            "Bash {desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "Bash {desc}: {bash}");
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "Sushline {desc}: {sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bell_count(&bash),
            "Sushline {desc}: {sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_vi_undo_entries() {
    // GNU frees the undo list on the first ESC into vi command mode, so `u`
    // leaves text typed before that ESC alone; later edits remain undoable.
    // A change operator's deletion and inserted replacement are one entry,
    // while `r` already had one. Bash 5.3 PTY observations.
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("typed", "abc\x1b0llu\r", "abc", 1),
        ("typed_then_put", "abc\x1b0llu\x1bp\r", "abc", 2),
        ("repeated", "abc\x1b0llu\x1bu\r", "abc", 2),
        ("later_insert", "abc\x1b0iXYZ\x1bu\r", "abc", 0),
        ("after_delete", "abc\x1b0llx\x1bu\r", "abc", 0),
        ("change_word", "abc\x1b0llcwX\x1bu\r", "abc", 0),
        ("change_two_chars", "abc\x1b0llcwXY\x1bu\r", "abc", 0),
        ("counted_change_word", "abc\x1b0ll2cwX\x1bu\r", "abc", 0),
        ("change_line", "abc\x1b0llccX\x1bu\r", "abc", 0),
        ("change_to_end", "abc\x1b0llCx\x1bu\r", "abc", 0),
        ("substitute", "abc\x1b0llsX\x1bu\r", "abc", 0),
        ("replace_char", "abc\x1b0llrx\x1bu\r", "abc", 0),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_line(&sushline),
            Some(expected.to_string()),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(bell_count(&sushline), bells, "{desc}: {sushline}");
    }
}

#[test]
fn bash_and_sushline_vi_uppercase_u_undoes_the_whole_undo_list() {
    // GNU binds U to revert-line, but in vi mode that command undoes every
    // undo entry, rings on an empty list and leaves point at byte zero. The
    // emacs revert-line behavior stays unchanged.
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("after_insert", "abc\x1biX\x1bU\r", "abc", 0),
        ("two_inserts", "abc\x1biX\x1biY\x1bU\r", "abc", 0),
        ("after_delete", "abc\x1b0llx\x1bU\r", "abc", 0),
        ("after_change", "abc\x1b0llcwX\x1bU\r", "abc", 0),
        ("empty_after_undo", "abc\x1b0llcwX\x1bu\x1bU\r", "abc", 1),
        ("empty_on_fresh_line", "abc\x1bU\r", "abc", 1),
        ("point_at_start", "abc\x1b0llx\x1bUiZ\x1b\r", "Zabc", 0),
        ("empty_keeps_point_mid_line", "abc\x1bUiZ\r", "abZc", 1),
        (
            "empty_keeps_point_after_motion",
            "abcdef\x1b0lllUiZ\r",
            "abcZdef",
            1,
        ),
        ("two_empty_keep_point", "abc\x1bUUiZ\r", "abZc", 2),
        ("two_empty_commands", "abc\x1bU\x1bu\r", "abc", 2),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_vi_redo_initial_insert() {
    // GNU saves the text typed before the first ESC as the vi redo change.
    // It is replayed at the current point even when a failed `p`/`P` in
    // between did not establish an explicit change.
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("at_end_once", "abc\x1b.\r", "ababcc", 0),
        ("at_end_twice", "abc\x1b..\r", "abababccc", 0),
        ("at_start", "abc\x1b0.\r", "abcabc", 0),
        ("after_motion", "abc\x1b0ll..\r", "abababccc", 0),
        ("failed_put", "abc\x1b0llp.\r", "abcabc", 1),
        ("failed_put_before", "abc\x1b0llP.\r", "ababcc", 1),
        (
            "explicit_insert_overrides",
            "abc\x1biZ\x1b..\r",
            "abZZZc",
            0,
        ),
        ("last_multibyte", "a\u{e9}\x1b.\r", "a\u{e9}\u{e9}", 0),
        (
            "two_multibyte",
            "\u{65e5}\u{672c}\x1b.\r",
            "\u{65e5}\u{672c}\u{672c}",
            0,
        ),
        ("mixed_width", "h\u{e9}llo\x1b.\r", "h\u{e9}ll\u{e9}lloo", 0),
        (
            "mixed_width_tail",
            "ab\u{e9}cd\x1b.\r",
            "ab\u{e9}c\u{e9}cdd",
            0,
        ),
        ("corrected_initial", "XY\x7fZ\x1b.\r", "XZZ", 0),
        (
            "last_insert_group",
            "12345678901234567890ABC\x1b0.\r",
            "ABC12345678901234567890ABC",
            0,
        ),
        ("backspace_breaks_initial", "abcd\x08\x1b.\r", "abc", 0),
        ("word_kill_breaks_initial", "abc def\x17\x1b.\r", "abc ", 0),
    ] {
        // GNU repeats only the last undo chunk (or nothing after a
        // correction); sushline repeats the complete net insertion.
        let sushline_expected = match desc {
            "last_multibyte" => "aa\u{e9}\u{e9}",
            "two_multibyte" => "\u{65e5}\u{65e5}\u{672c}\u{672c}",
            "mixed_width" => "h\u{e9}llh\u{e9}lloo",
            "mixed_width_tail" => "ab\u{e9}cab\u{e9}cdd",
            "corrected_initial" => "XXZZ",
            "last_insert_group" => "12345678901234567890ABC12345678901234567890ABC",
            "backspace_breaks_initial" => "ababcc",
            "word_kill_breaks_initial" => "abcabc  ",
            _ => expected,
        };
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_divergent_line_and_bells(
            desc,
            expected,
            sushline_expected,
            bells,
            &bash,
            &sushline,
        );
    }
}

#[test]
fn bash_and_sushline_vi_undo_honors_count() {
    // GNU vi-undo repeats up to the typed count and rings once when it runs
    // out of undo entries. A zero or absent count undoes one entry.
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("uncounted", "abc\x1biX\x1biY\x1b0u\r", "abXc", 0),
        ("count_two", "abc\x1biX\x1biY\x1b02u\r", "abc", 0),
        ("count_overrun", "abc\x1biX\x1biY\x1b03u\r", "abc", 1),
        ("then_count_two", "abc\x1biX\x1biY\x1b0u2u\r", "abc", 1),
        ("zero_count", "abc\x1biX\x1biY\x1b00u\r", "abXc", 0),
        ("single_overrun", "abc\x1biX\x1b02u\r", "abc", 1),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_vi_redo_initial_insert_per_read() {
    // GNU refreshes the initial-insert redo change on each read when the
    // persisted redo command was an insertion. A persisted operator such as
    // `x` stays the redo command instead.
    let inputrc = "set editing-mode vi";
    for (desc, keys, first, second, bells) in [
        ("no_prior_change", "abc\x1b\rxyz\x1b.\r", "abc", "xyxyzz", 0),
        (
            "prior_insert",
            "abc\x1biX\x1b\rdef\x1b.\r",
            "abXc",
            "dedeff",
            0,
        ),
        ("prior_operator", "abc\x1b0x\rdef\x1b.\r", "bc", "de", 0),
        (
            "prior_insert_empty_read",
            "abc\x1biX\x1b\r\x1b.\r",
            "abXc",
            "",
            0,
        ),
        (
            "prior_insert_backspace",
            "abc\x1biX\x1b\rdef\x08\x1b.\r",
            "abXc",
            "de",
            0,
        ),
        (
            "prior_insert_word_kill",
            "abc\x1biX\x1b\rdef \x17\x1b.\r",
            "abXc",
            "",
            0,
        ),
        (
            "synthesized_insert_empty_read",
            "abc\x1b\r\x1b.\r",
            "abc",
            "abc",
            0,
        ),
        (
            "synthesized_insert_backspace",
            "abc\x1b\rdef\x08\x1b.\r",
            "abc",
            "de",
            0,
        ),
        (
            "prior_append_empty_read",
            "abc\x1bA X \x1b\r\x1b.\r",
            "abc X ",
            "",
            0,
        ),
    ] {
        let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(
            keys.as_bytes(),
            inputrc,
            &[],
        );
        let sushline =
            run_sushline_harness_two_reads_with_inputrc_and_history(keys.as_bytes(), inputrc, &[]);
        assert_eq!(
            accepted_numbered_line(&bash, 1),
            Some(first.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(
            accepted_numbered_line(&bash, 2),
            Some(second.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_numbered_line(&sushline, 1),
            accepted_numbered_line(&bash, 1),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        // Sushline repeats the complete corrected insertion where GNU
        // repeats only its last undo chunk.
        let sushline_second = match desc {
            "prior_insert_backspace" | "synthesized_insert_backspace" => Some("ddee"),
            _ => None,
        };
        assert_eq!(
            accepted_numbered_line(&sushline, 2),
            Some(sushline_second.unwrap_or(second).to_string()),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(bell_count(&sushline), bells, "{desc}: {sushline}");
    }
}

#[test]
fn bash_and_sushline_vi_delete_rings_on_empty_line() {
    // A `vi-delete` with no character to remove rings once, both when typed
    // directly and when replayed as a persisted `vi-redo` change. Other
    // operators that do nothing on an empty line stay silent. Each case ends
    // with an accept for the second read, so both reads always finish instead
    // of waiting for input that never comes.
    let inputrc = "set editing-mode vi";
    for (desc, keys, first, second, bells) in [
        ("empty_line", "\x1bx\r", "", Some(""), 1),
        ("zero_count", "\x1b00x\r", "", Some(""), 1),
        ("large_count", "\x1b10x\r", "", Some(""), 1),
        ("after_emptying_line", "abc\x1b0xxx.\r", "", Some(""), 1),
        (
            "redo_after_empty_read",
            "abc\x1b0x\r\x1b.\r",
            "bc",
            Some(""),
            1,
        ),
        (
            "counted_redo_after_empty_read",
            "abc\x1b0x\r\x1b2.\r",
            "bc",
            Some(""),
            1,
        ),
        (
            "two_redos_after_empty_read",
            "abc\x1b0x\r\x1b..\r",
            "bc",
            Some(""),
            2,
        ),
        (
            "redo_on_nonempty_read",
            "abc\x1b0x\rdef\x1b.\r",
            "bc",
            Some("de"),
            0,
        ),
        ("redo_of_delete_line", "abc\x1bdd\r\x1b.\r", "", Some(""), 0),
        ("redo_of_delete_to", "abc\x1bD\r\x1b.\r", "ab", Some(""), 0),
        (
            "redo_of_insert",
            "abc\x1biX\x1b\r\x1b.\r",
            "abXc",
            Some(""),
            0,
        ),
        ("no_redo", "\x1b.\r", "", Some(""), 0),
    ] {
        let keys = format!("{keys}\r");
        let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(
            keys.as_bytes(),
            inputrc,
            &[],
        );
        let sushline =
            run_sushline_harness_two_reads_with_inputrc_and_history(keys.as_bytes(), inputrc, &[]);
        let expected_second = Some(second.unwrap_or("").to_string());
        assert_eq!(
            accepted_numbered_line(&bash, 1),
            Some(first.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(
            accepted_numbered_line(&bash, 2),
            expected_second,
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_numbered_line(&sushline, 1),
            accepted_numbered_line(&bash, 1),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            accepted_numbered_line(&sushline, 2),
            accepted_numbered_line(&bash, 2),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bells,
            "{desc}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_vi_forward_char_stays_on_last_character() {
    // In vi command mode, forward-char cannot leave point past the final
    // character. Starting there rings once; a counted motion that only runs
    // out partway is silent. Space and right-arrow share the binding.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("one_short", "abc\x1b0ll\r", "abc", 0),
        ("past_end", "abc\x1b0lll\r", "abc", 1),
        ("twice_past_end", "abc\x1b0llll\r", "abc", 2),
        ("count_reaches_end", "abc\x1b03l\r", "abc", 0),
        ("count_exceeds_end", "abc\x1b05l\r", "abc", 0),
        ("count_then_single", "abc\x1b02ll\r", "abc", 1),
        ("count_from_end", "abc\x1b2l\r", "abc", 1),
        ("multibyte_past_end", "a\u{e9}\x1b0lll\r", "a\u{e9}", 2),
        ("multibyte_then_delete", "a\u{e9}\x1b0llx\r", "a", 1),
        ("space_past_end", "abc\x1b0   \r", "abc", 1),
        ("arrow_past_end", "abc\x1b0\x1b[C\x1b[C\x1b[C\r", "abc", 1),
        ("backward_at_start", "abc\x1b0h\r", "abc", 1),
        ("empty_line", "\x1bl\r", "", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_dollar_keeps_point_on_last_character() {
    // GNU leaves vi command-mode point on the final character after `$`, so
    // the next character operator acts on it. End-of-line operators keep their
    // inclusive behavior; insert-mode append after `$` still starts at end.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("change_case", "abc\x1b$~\r", "abC", 0),
        ("delete", "abc\x1b$x\r", "ab", 0),
        ("change_case_then_delete", "abc\x1b$~x\r", "ab", 0),
        ("counted_change_case", "abc\x1b$2~\r", "abc", 0),
        ("replace", "abc\x1b$rX\r", "abX", 0),
        ("forward_at_end", "abc\x1b$l\r", "abc", 1),
        ("forward_then_delete", "abc\x1b$lx\r", "ab", 1),
        ("multibyte_delete", "a\u{e9}\x1b$x\r", "a", 0),
        ("empty_line_delete", "\x1b$x\r", "", 1),
        ("backward", "abc\x1b$h\r", "abc", 0),
        ("delete_to_end", "abc def\x1b0llD\r", "ab", 0),
        ("change_to_end", "abc def\x1b0llCXY\x1b\r", "abXY", 0),
        ("yank_to_end", "abc def\x1b0llY$p\r", "abc defc def", 0),
        (
            "dollar_motion_delete",
            "abc def\x1b0ll$\x1bx\r",
            "abc de",
            0,
        ),
        (
            "dollar_motion_change",
            "abc def\x1b0llc$XY\x1b\r",
            "abXY",
            0,
        ),
        (
            "dollar_motion_yank",
            "abc def\x1b0lly$p\r",
            "abcc def def",
            0,
        ),
        ("append_after_dollar", "abc\x1b$A X\r", "abc X", 0),
        ("counted_dollar", "abc def\x1b2$\r", "abc def", 0),
        ("single_character", "a\x1b$x\r", "", 0),
        ("empty_line", "\x1b$\r", "", 0),
        ("redo_after_insert", "abc\x1b0iX\x1b$.\r", "XabXc", 0),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, keys, expected, bells) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        };
        if keys.is_ascii() {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[], &ascii);
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_vi_forward_char_operator_reaches_line_end() {
    // A pending operator needs `l` to reach the end-of-line position, while
    // plain `l` alone stays on the final character.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("delete_last", "abc\x1b0lldl\r", "ab", 0),
        ("change_last", "abc\x1b0llclZ\r", "abZ", 0),
        ("yank_last", "abc\x1b0llylp\r", "abcc", 0),
        ("delete_only_character", "a\x1b0dl\r", "", 0),
        ("delete_count_to_end", "abc\x1b0d3l\r", "", 0),
        ("delete_count_past_end", "abc\x1b0d5l\r", "", 0),
        ("counted_from_middle", "abc\x1b0ld2l\r", "a", 0),
        ("multibyte_delete_last", "a\u{e9}\x1b0ldl\r", "a", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_backward_delete_honors_count_and_rings() {
    // GNU X deletes up to count characters before point and rings when the
    // count cannot be satisfied, including at column zero and on empty lines.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("at_column_zero", "abc\x1b0X\r", "abc", 1),
        ("twice_at_column_zero", "abc\x1b0XX\r", "abc", 2),
        ("zero_count", "abc\x1b00X\r", "abc", 1),
        ("count_exceeds_available", "abc\x1b0l3X\r", "bc", 1),
        ("exact_count", "abc\x1b0ll2X\r", "c", 0),
        ("count_one_past_available", "abc\x1b0ll3X\r", "c", 1),
        ("at_end", "abc\x1bX\r", "ac", 0),
        ("empty_line", "\x1bX\r", "", 1),
        ("counted_from_end", "abc def\x1b$5X\r", "af", 0),
        ("multibyte_exact", "a\u{e9}\x1b$2X\r", "\u{e9}", 1),
        ("multibyte_overshoot", "a\u{e9}\u{e9}\x1b$3X\r", "\u{e9}", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_backward_delete_redo_replays_count() {
    // GNU records X (and its count) as the redo command even when it rings.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("no_op_then_redo", "abc\x1b0X.\r", "abc", 2),
        ("after_delete_then_redo", "abc\x1b0xX.\r", "bc", 2),
        ("after_replace_then_redo", "abc\x1b0rZX.\r", "Zbc", 2),
        ("no_op_then_replace_redo", "abc\x1b0XrZ.\r", "Zbc", 1),
        ("counted_redo", "abc def\x1b$2X.\r", "abf", 0),
        ("counted_redo_twice", "abc def\x1b$2X..\r", "f", 0),
        ("undo_then_redo", "abc def\x1b$2Xu.\r", "abc f", 0),
        ("redo_after_motion", "abc def\x1b$2X0.\r", "abc f", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_c_locale_vi_replace_pins_raw_bytes_and_bells() {
    // C/POSIX bytewise mode consumes one replacement byte; UTF-8 mode consumes
    // the whole character. Assert raw accepted bytes, not lossy strings.
    let inputrc =
        "set editing-mode vi\nset input-meta on\nset output-meta on\nset convert-meta off\n";
    let c_cases = [
        BatchedEditingCase {
            context: "c_replace_one_byte",
            keys: b"abc\x1b0r\xe3\x81\x82\r".to_vec(),
            expected: b"\xe3bc",
            expected_bells: Some(2),
        },
        BatchedEditingCase {
            context: "c_redo_one_byte",
            keys: b"abc\x1b0r\xe3\x81\x82l.\r".to_vec(),
            expected: b"\xe3\xe3c",
            expected_bells: Some(2),
        },
        BatchedEditingCase {
            context: "c_ascii_redo",
            keys: b"abc\x1b0rZl.\r".to_vec(),
            expected: b"ZZc",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "c_destination_byte",
            keys: b"\xe3\x81\x82bc\x1b0rX\r".to_vec(),
            expected: b"X\x81\x82bc",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "c_destination_counted",
            keys: b"\xe3\x81\x82bc\x1b02rXY\r".to_vec(),
            expected: b"XX\x82bc",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "c_destination_dot",
            keys: b"\xe3\x81\x82bc\x1b0rXl.\r".to_vec(),
            expected: b"XX\x82bc",
            expected_bells: Some(0),
        },
    ];
    let utf8_cases = [
        BatchedEditingCase {
            context: "utf8_replace_whole_char",
            keys: b"abc\x1b0r\xe3\x81\x82\r".to_vec(),
            expected: b"\xe3\x81\x82bc",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "utf8_redo_whole_char",
            keys: b"abc\x1b0r\xe3\x81\x82l.\r".to_vec(),
            expected: b"\xe3\x81\x82\xe3\x81\x82c",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "utf8_ascii_redo",
            keys: b"abc\x1b0rZl.\r".to_vec(),
            expected: b"ZZc",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "utf8_destination_whole_char",
            keys: b"\xe3\x81\x82bc\x1b0rX\r".to_vec(),
            expected: b"Xbc",
            expected_bells: Some(0),
        },
    ];
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C")], &c_cases);
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &utf8_cases);
}

#[test]
fn bash_and_sushline_vi_operator_motions_distinguish_arrow_from_l() {
    // GNU cancels a pending operator when a right arrow reaches the final
    // character, while `l` and space extend the operator range to it.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("delete_arrow", "abc\x1b0lld\x1b[C\r", "abc", 1),
        ("change_arrow", "abc\x1b0llc\x1b[CZ\r", "abc", 2),
        ("yank_arrow", "abc\x1b0lly\x1b[Cp\r", "abc", 2),
        ("delete_l", "abc\x1b0lldl\r", "ab", 0),
        ("delete_space", "abc\x1b0lld \r", "ab", 0),
        ("plain_arrow", "abc\x1b0ll\x1b[Cx\r", "ab", 1),
        ("delete_ss3_arrow", "abc\x1b0lld\x1bOC\r", "abc", 1),
        ("delete_arrow_from_start", "abc\x1b0d\x1b[C\r", "abc", 0),
        (
            "delete_arrow_long_line",
            "abcdefghi\x1b0ld\x1b[C\r",
            "abcdefghi",
            0,
        ),
        (
            "delete_arrow_after_blocked_l",
            "abc\x1b0hld\x1b[C\r",
            "abc",
            1,
        ),
        (
            "delete_arrow_count_3",
            "abc def\x1b0d3\x1b[C\r",
            "abc def",
            0,
        ),
        (
            "delete_arrow_count_9",
            "abc def\x1b0d9\x1b[C\r",
            "abc def",
            0,
        ),
        ("change_arrow_mid_line", "abc\x1b0hlc\x1b[CZ\r", "abc", 2),
        ("yank_arrow_mid_line", "abc\x1b0hly\x1b[Cp\r", "abc", 2),
        ("delete_ss3_arrow_from_start", "abc\x1b0d\x1bOC\r", "abc", 0),
        (
            "arrow_moves_point_after_cancel",
            "abc\x1b0ld\x1b[CX\r",
            "ac",
            0,
        ),
        ("operator_space_still_applies", "abc\x1b0hld \r", "ac", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    // `p` after a failed yank sees any register left by an earlier read, so
    // keep that row in a batch whose first read starts with an empty register.
    let split = batched
        .iter()
        .position(|case| case.context == "yank_arrow_mid_line")
        .expect("yank case present");
    let (early, late) = batched.split_at(split);
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[], early);
    assert_batched_editing_cases(cwd, inputrc, &[], late);
}

#[test]
fn bash_and_sushline_vi_operators_cancel_on_non_motion_keys() {
    // GNU applies a pending vi operator only to the vi motion bound to the
    // movement command. Arrow/Home/End keys and unbound keys cancel it
    // silently, while h/l/space/0/$ and word motions still apply it. The
    // Ctrl-H case measures cancellation without moving point, unlike h.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("left_from_zero", "abc\x1b0d\x1b[D\r", "abc", 1),
        ("left_from_one", "abc\x1b0ld\x1b[D\r", "abc", 0),
        ("left_ss3", "abc\x1b0ld\x1bOD\r", "abc", 0),
        ("left_count", "abc\x1b0l2d\x1b[D\r", "abc", 0),
        ("left_multibyte", "a\u{e9}\x1bld\x1b[D\r", "a\u{e9}", 1),
        ("change_left", "abc\x1b0lc\x1b[DZ\r", "abc", 1),
        ("yank_left", "abc\x1b0ly\x1b[Dp\r", "abc", 1),
        ("ctrl_b", "abc\x1b0ld\x02\r", "abc", 0),
        ("ctrl_f", "abc\x1b0ld\x06\r", "abc", 0),
        ("ctrl_a", "abc\x1b0ld\x01\r", "abc", 0),
        ("ctrl_e", "abc\x1b0ld\x05\r", "abc", 0),
        ("unbound_printable", "abc\x1b0ldQ\r", "abc", 0),
        ("unbound_csi", "abc\x1b0ld\x1b[Z\r", "abc", 2),
        ("end_key", "abc def\x1b0ld\x1b[F\r", "abc def", 0),
        ("home_key", "abc def\x1bld\x1b[H\r", "abc def", 1),
        ("h", "abc\x1b0ldh\r", "bc", 0),
        ("backspace", "abc\x1b0ld\x08x\r", "ac", 0),
        ("l", "abc\x1b0lldl\r", "ab", 0),
        ("space", "abc\x1b0lld \r", "ab", 0),
        ("backward_word", "abc def\x1b$db\r", "abc f", 0),
        ("forward_word", "abc def\x1b$dw\r", "abc de", 0),
        ("end_word", "abc def\x1b0de\r", " def", 0),
        ("first_non_blank", "abc\x1bd^\r", "c", 0),
        ("zero", "abc\x1bd0\r", "c", 0),
        ("dollar", "abc\x1b0d$\r", "", 0),
        ("find", "abc def\x1b0dfd\r", "ef", 0),
        ("find_backward", "abc def\x1b$dFd\r", "abc f", 0),
        ("till", "abc def\x1b0dte\r", "ef", 0),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, keys, expected, bells) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        };
        if keys.is_ascii() {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[], &ascii);
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_vi_operators_skip_non_motion_commands() {
    // GNU drops a pending operator and ignores a bound command that is not a
    // vi motion. Movement keys still move point after cancellation.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("delete_char", "abc\x1b0dx\r", "abc", 0),
        ("backward_delete_char", "abc\x1b0dX\r", "abc", 0),
        ("put", "abc\x1b0dp\r", "abc", 0),
        ("undo", "abc\x1b0du\r", "abc", 0),
        ("change_case", "abc\x1b0ld~\r", "abc", 0),
        ("redo", "abc def\x1b0ld.\r", "abc def", 0),
        ("delete_to_end", "abc def\x1b0ldD\r", "abc def", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_char_search_keeps_esc_prefix() {
    // When ESC is the failed search target, GNU still uses it to start a key
    // sequence, so a following CSI/SS3 arrow moves the cursor.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("forward_csi", "abc def\x1b0f\x1b[Cx\r", "ac def", 1),
        ("forward_ss3", "abc def\x1b0f\x1bOCx\r", "ac def", 1),
        ("forward_csi_only", "abc def\x1b0f\x1b[C\r", "abc def", 1),
        ("backward_csi", "abc def\x1b$f\x1b[Dx\r", "abc df", 1),
        ("till_csi", "abc def\x1b0t\x1b[Cx\r", "ac def", 1),
        ("backward_till_csi", "abc def\x1b$T\x1b[Dx\r", "abc df", 1),
        ("esc_x", "abc def\x1b0f\x1bx\r", "bc def", 1),
        ("esc_bracket", "abc def\x1b0f\x1b[x\r", "bc def", 2),
        ("multibyte_target", "a\u{e9}b\x1b0f\u{e9}x\r", "ab", 0),
        ("failed_search_operator", "abc def\x1b0fqdx\r", "abc def", 1),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, keys, expected, bells) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        };
        if keys.is_ascii() {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[], &ascii);
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_vi_replace_esc_keeps_key_prefix() {
    // An ESC used as the replacement character is ignored, but GNU still
    // treats it as the start of the next key sequence.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("csi_arrow", "abc\x1b0r\x1b[Cx\r", "ac", 0),
        ("ss3_arrow", "abc\x1b0r\x1bOCx\r", "ac", 0),
        ("meta_x", "abc\x1b0r\x1bxx\r", "c", 0),
        ("bare_esc", "abc\x1b0r\x1bx\r", "bc", 0),
        ("ordinary_target", "abc\x1b0rZx\r", "bc", 0),
        ("multibyte_target", "a\u{e9}b\x1b0r\u{e9}x\r", "\u{e9}b", 0),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, keys, expected, bells) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        };
        if keys.is_ascii() {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[], &ascii);
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_vi_csi_word_motions_cancel_operator() {
    // A CSI word-motion key cancels a pending operator at the motion itself;
    // the next command is executed normally instead of being dropped.
    let inputrc = "set editing-mode vi";
    let cases = [
        (
            "alt_left_insert",
            "abc def\x1b0ld\x1b[1;3DiZ\x1b\r",
            "Zabc def",
            0,
        ),
        (
            "ctrl_right_insert",
            "abc def\x1b0ld\x1b[1;5CiZ\x1b\r",
            "abcZ def",
            0,
        ),
        ("vi_backward_word", "abc def\x1b0ldbZ\r", "bc def", 1),
        ("vi_forward_word", "abc def\x1b0ldwZ\r", "adef", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_redo_after_cancelled_operator() {
    // GNU replaces the redo change when a pending operator is cancelled: `.`
    // then appends one blank at the end of the line and rings.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("unbound_key", "abc\x1b0xdq.\r", "bc ", 1),
        ("cancelled_by_l", "abc\x1b0xdx.\r", "bc ", 1),
        ("right_arrow", "abc\x1b0xd\x1b[C.\r", "bc ", 1),
        ("csi_word_motion", "abc\x1b0xd\x1b[1;5C.\r", "bc ", 1),
        ("mid_line", "abc def\x1b0llldq.\r", "abc def ", 1),
        ("without_prior_edit", "abc\x1b0dq.\r", "abc ", 1),
        ("after_insert", "abc\x1b0iZ\x1bdq.\r", "Zabc ", 1),
        ("after_undo", "abc\x1b0xdqu.\r", "abc ", 1),
        ("undo_after_redo", "abc\x1b0xdq.u\r", "abc ", 1),
        ("undo_after_repeated_redo", "abc\x1b0xdq.u.\r", "abc  ", 2),
        ("repeated", "abc\x1b0xd\x1b[C..\r", "bc  ", 2),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    // Redo and undo state carries across reads in one Bash shell; every row
    // needs a fresh read so each observes only its own cancellation.
    for case in &batched {
        assert_batched_editing_cases(
            std::path::Path::new("/"),
            inputrc,
            &[("LC_ALL", "C.UTF-8")],
            std::slice::from_ref(case),
        );
    }
}

#[test]
fn bash_and_sushline_vi_redo_after_failed_search() {
    let inputrc = "set editing-mode vi";
    for (desc, keys) in [
        ("undo", "abc\x1b0xfqu\r"),
        ("redo", "abc\x1b0xfq.\r"),
        ("undo_whole_line", "abc\x1b0xfqU\r"),
        ("after_cw", "abc\x1b0cwZ\x1bfqu\r"),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bell_count(&bash),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_vi_replace_ignored_esc_runs() {
    // After an ignored replacement ESC, GNU consumes any redundant bare ESC
    // run and starts a fresh sequence for the following CSI/SS3 key. Retaining
    // the replacement ESC in that run resolves to a destructive vi command.
    let inputrc = "set editing-mode vi";
    for escapes in 1..=5 {
        for (desc, tail, expected, bells) in [
            ("csi_right", "[C", "ac", 0),
            ("csi_left", "[D", "bc", 1),
            ("ss3_right", "OC", "ac", 0),
            ("plain_key", "x", "c", 0),
        ] {
            let keys = format!("abc\x1b0r{}{}x\r", "\x1b".repeat(escapes), tail);
            let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
            let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
            let case = format!("{desc} after {escapes} ESCs");
            assert_bash_sushline_line_and_bells(case.as_ref(), expected, bells, &bash, &sushline);
        }
    }
}

#[test]
fn bash_and_sushline_vi_dot_replay_count() {
    // An explicit count before `.` replaces the saved count and becomes the
    // new saved count for later replays.
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected) in [
        ("replace_then_dot", "abcdefghij\x1b03ry0fe.\r", "yyydyyyhij"),
        (
            "replace_then_counted_dot",
            "abcdefghij\x1b03ry02.\r",
            "yyydefghij",
        ),
        (
            "counted_dot_then_dot",
            "abcdefghij\x1b03ry02.0fe.\r",
            "yyydyyghij",
        ),
        (
            "replace_char_then_counted_dot",
            "abcdefghij\x1b03rx2.\r",
            "xxxxefghij",
        ),
        (
            "multi_digit_change",
            "abcdefghijklmnop\x1b010ry2.\r",
            "yyyyyyyyyyylmnop",
        ),
        ("delete_then_counted_dot", "abcdefghij\x1b02x3.\r", "fghij"),
        ("delete_then_dot", "abcdefghij\x1b02x.\r", "efghij"),
        ("delete_line_then_counted_dot", "abcdefghij\x1b02dd3.\r", ""),
        ("zero_before_dot", "abcdefghij\x1b03ry0.\r", "yyydefghij"),
        ("no_saved_count", "abcdefghij\x1b0x3.\r", "efghij"),
        ("insert_count2", "abc\x1biZ\x1b2.\r", "abZZZc"),
        ("insert_count3", "abc\x1biZ\x1b3.\r", "abZZZZc"),
        ("insert_multi_count2", "abc\x1biYZ\x1b2.\r", "abYYZYZZc"),
        ("insert_saved_count", "abc\x1b2iZ\x1b.\r", "abZZc"),
        ("insert_count_then_plain", "abc\x1biZ\x1b2..\r", "abZZZZc"),
        ("put_plain", "abc\x1b0xp2.\r", "baaac"),
        ("put_counted", "abc\x1b0x3p2.\r", "baaaaac"),
        ("put_before_word", "abcd\x1b02xP3.iX\r", "aababaXbbcd"),
        ("put_before", "abc\x1b0xP2.\r", "aaabc"),
        ("put_count_then_plain_dot", "abc\x1b0xp2..\r", "baaaaac"),
        (
            "put_counted_then_count_then_plain",
            "abc\x1b0x3p2..\r",
            "baaaaaaac",
        ),
        (
            "put_before_count_then_plain_dot",
            "abc\x1b0xP2..\r",
            "aaaaabc",
        ),
        (
            "two_digit_leading_zero",
            "abcdefghijklmnopqrstuvwxyz\x1b023rx.\r",
            "xxxxxxxxxxxxxxxxxxxxxxxxxx",
        ),
        (
            "two_digit_saved",
            "abcdefghijklmnopqrstuvwxyz\x1b012rx.\r",
            "xxxxxxxxxxxxxxxxxxxxxxxxyz",
        ),
        (
            "two_digit_plain",
            "abcdefghijklmnopqrstuvwxyz\x1b010rx.\r",
            "xxxxxxxxxxxxxxxxxxxtuvwxyz",
        ),
        (
            "negative_count",
            "abcdefghij\x1b03ry\x1b-2.\r",
            "yyyyefghij",
        ),
        (
            "counted_dot_then_plain_dot",
            "abcdefghij\x1b03ry02..2.\r",
            "yyyyefghij",
        ),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_line_and_bells(desc, expected, 0, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_vi_cancelled_redo_survives_reads() {
    // A cancelled operator remains the redo change into the next read, where
    // GNU's initial-insert refresh does not replace it.
    let inputrc = "set editing-mode vi";
    for (desc, keys, first, second, bells) in [
        (
            "with_initial_text",
            "abc\x1b0dq\rdef\x1b.\r",
            "abc",
            "def ",
            1,
        ),
        ("empty_read", "abc\x1b0dq\r\x1b.\r", "abc", " ", 1),
        ("after_deletion", "abc\x1b0xdq\rdef\x1b.\r", "bc", "def ", 1),
        (
            "motion_before_redo",
            "abc\x1b0dq\rdef\x1b0.\r",
            "abc",
            "def ",
            1,
        ),
    ] {
        let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(
            keys.as_bytes(),
            inputrc,
            &[],
        );
        let sushline =
            run_sushline_harness_two_reads_with_inputrc_and_history(keys.as_bytes(), inputrc, &[]);
        assert_eq!(
            accepted_numbered_line(&bash, 1),
            Some(first.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(
            accepted_numbered_line(&bash, 2),
            Some(second.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_numbered_line(&sushline, 1),
            accepted_numbered_line(&bash, 1),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            accepted_numbered_line(&sushline, 2),
            accepted_numbered_line(&bash, 2),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bells,
            "{desc}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_exact_prefix_binding_uses_timeout_or_longer_sequence() {
    use portable_pty::CommandBuilder;

    let inputrc = concat!(
        "set keyseq-timeout 100\n",
        "\"\\C-x\": backward-char\n",
        "\"\\C-x\\C-a\": accept-line\n",
    );

    let before = b"ab\x18";
    let after = b"X\r";
    let pause = Duration::from_millis(900);
    let dir = tempfile::tempdir().expect("prefix timeout inputrc root");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write prefix timeout inputrc");
    let mut bash = CommandBuilder::new("bash");
    bash.env("HOME", dir.path());
    bash.env("HISTFILE", dir.path().join("history"));
    bash.env("INPUTRC", &path);
    bash.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#,
            READY_PROMPT
        ),
    ]);
    let bash = run_pty_paused_until(bash, before, pause, after, "SUSHLINE_ACCEPTED:");
    let mut sushline = sushline_harness_command();
    sushline.env("SUSHLINE_INPUTRC", inputrc);
    sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline.env("SUSHLINE_HISTORY", "");
    let sushline = run_pty_paused_until(sushline, before, pause, after, "SUSHLINE_ACCEPTED:");
    assert_eq!(accepted_line(&bash).as_deref(), Some("aXb"), "{bash:?}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("aXb"),
        "{sushline:?}"
    );

    let keys = b"ab\x18\x01";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
    assert_eq!(accepted_line(&bash).as_deref(), Some("ab"), "{bash:?}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("ab"),
        "{sushline:?}"
    );
}

#[test]
fn bash_and_sushline_vi_insert_escape_dispatches_after_keyseq_timeout() {
    let inputrc = concat!(
        "set editing-mode vi\n",
        "set show-mode-in-prompt on\n",
        "set keyseq-timeout 100\n",
    );
    let before = b"a\x1b";
    let after = b"aX\r";
    let pause = Duration::from_millis(900);
    let bash = run_bash_readline_paused_with_bindings(inputrc, before, pause, after);
    let sushline = run_sushline_harness_paused_with_inputrc(inputrc, before, pause, after);

    for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
        assert_eq!(
            accepted_line(output).as_deref(),
            Some("aX"),
            "{editor}: {output:?}"
        );
        assert_eq!(bell_count(output), 0, "{editor}: {output:?}");
    }
}

#[test]
fn bash_and_sushline_vi_replacement_esc_expires_on_keyseq_timeout() {
    // The ignored replacement ESC still introduces the next sequence when it
    // arrives promptly. After keyseq-timeout, GNU has expired that prefix and
    // the following CSI sequence is an unbound command.
    let before = b"abc\x1b0r\x1b";
    let after = b"[Cx\r";
    for (desc, pause, line, bells) in [
        ("prompt", Duration::from_millis(20), "ac", 0),
        ("expired", Duration::from_millis(900), "x", 1),
    ] {
        let bash =
            run_bash_readline_paused_with_bindings("set editing-mode vi", before, pause, after);
        let sushline = run_sushline_harness_paused_with_inputrc(
            "set editing-mode vi\nset keyseq-timeout 100",
            before,
            pause,
            after,
        );
        assert_bash_sushline_line_and_bells(desc, line, bells, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_vi_undo_after_cancelled_redo_survives_reads() {
    // A cancelled redo persists, but GNU still frees the undo list on the
    // next read's first entry to command mode.
    let inputrc = "set editing-mode vi";
    for (desc, keys, second, bells) in [
        ("undo", "abc\x1b0dq\rdef\x1bu\r", "def", 1),
        ("redo_then_undo", "abc\x1b0dq\rdef\x1b.u\r", "def ", 2),
        ("undo_all", "abc\x1b0dq\rdef\x1bU\r", "def", 1),
        ("redo_then_undo_all", "abc\x1b0dq\rdef\x1b.U\r", "def ", 2),
    ] {
        let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(
            keys.as_bytes(),
            inputrc,
            &[],
        );
        let sushline =
            run_sushline_harness_two_reads_with_inputrc_and_history(keys.as_bytes(), inputrc, &[]);
        assert_eq!(
            accepted_numbered_line(&bash, 1),
            Some("abc".to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(
            accepted_numbered_line(&bash, 2),
            Some(second.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_numbered_line(&sushline, 1),
            accepted_numbered_line(&bash, 1),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            accepted_numbered_line(&sushline, 2),
            accepted_numbered_line(&bash, 2),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bells,
            "{desc}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_vi_undo_restores_point_and_backs_off_at_end() {
    let inputrc = "set editing-mode vi";
    let cases = [
        ("delete_before_equal_text", "aaaaZ\x1b0xuiX\r", "aXaaaZ"),
        ("delete_at_end_then_insert", "abcdef\x1bxuiX\r", "abcdeXf"),
        ("delete_at_end_then_delete", "abcdef\x1bxux\r", "abcde"),
        (
            "change_then_undo_then_dot",
            "abcdef\x1bcwZ\x1bu.\r",
            "abcdeZ",
        ),
        (
            "change_then_undo_then_insert",
            "abcdef\x1bcwZ\x1buiX\r",
            "abcdeXf",
        ),
        ("insert_at_end_then_insert", "abc\x1bAX\x1buiY\r", "abYc"),
        ("insert_at_end_then_delete", "abc\x1bAX\x1bux\r", "ab"),
        (
            "insert_in_middle_then_insert",
            "abc\x1b0lxX\x1buiY\r",
            "aYc",
        ),
        ("last_character_then_delete", "a\x1bxux\r", ""),
        ("two_undos", "abcdef\x1bxxuux\r", "abcde"),
        ("counted_undo", "abcdef\x1bxx2ux\r", "abcde"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_put_dot_undo_group() {
    let inputrc = "set editing-mode vi";
    let cases = [
        ("put_dot_undo", "abc\x1b0xp.u\r", "bc"),
        ("put_two_dots_undo", "abc\x1b0xp..u\r", "bc"),
        ("put_dot_two_undos", "abc\x1b0xp.uu\r", "abc"),
        ("put_counted_dot_undo", "abc\x1b0xp2.u\r", "bc"),
        ("two_puts_undo", "abc\x1b0xppu\r", "bc"),
        ("put_dot_put_undo", "abc\x1b0xp.pu\r", "bc"),
        ("put_dot_upper_put_undo", "abc\x1b0xp.Pu\r", "baac"),
        ("put_before_equal_text", "aaaaZ\x1b0xPuiX\r", "XaaaZ"),
        ("upper_put_dot_undo", "abc\x1b0xP.u\r", "abc"),
        ("put_dot_delete_undo", "abc\x1b0xp.xu\r", "baac"),
        ("put_then_insert_undo", "abc\x1b0xpiX\x1bu\r", "bac"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_emacs_undo_keeps_end_point() {
    for (desc, keys, expected) in [
        ("undo_rubout_then_insert", "abc\x7f\x1fX\r", "abcX"),
        ("undo_rubout_then_rubout", "abc\x7f\x1f\x7f\r", "ab"),
        ("undo_rubout_left_insert", "abc\x7f\x1f\x1b[DX\r", "abXc"),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), "");
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), "");
        assert_bash_sushline_line_and_bells(desc, expected, 0, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_vi_put_leaves_point_on_last_character() {
    let cases = [
        ("lower_insert", "abc\x1b0xpiX\x1b\r", "bXac"),
        ("lower_delete", "abc\x1b0xpx\r", "bc"),
        ("lower_forward", "abc\x1b0xpl\r", "bac"),
        ("upper_insert", "abc\x1b0xPiX\x1b\r", "Xabc"),
        ("upper_delete", "abc\x1b0xPx\r", "bc"),
        ("counted_insert", "abc\x1b0x2piX\x1b\r", "baXac"),
        ("yanked_insert", "abc\x1byl0p iX\x1b\r", "acXbc"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi",
        &[],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_put_dot_replay_moves_forward() {
    let cases = [
        ("dot_insert", "abc\x1b0xp.iX\x1b\r", "baXac"),
        ("double_dot_insert", "abc\x1b0xp..iX\x1b\r", "baaXac"),
        ("counted_dot_insert", "abc\x1b0x2p.iX\x1b\r", "baaaXac"),
        ("upper_dot_insert", "abc\x1b0xP.iX\x1b\r", "Xaabc"),
        ("put_undo_dot", "abc\x1b0xpu.\r", "bca"),
        ("put_dot_undo_dot", "abc\x1b0xp.u.\r", "bca"),
        ("counted_put_undo_dot", "abc\x1b0x2pu.\r", "bcaa"),
        ("put_undo_double_dot", "abc\x1b0xpu..\r", "bcaa"),
        ("lower_put_after_l", "abc\x1b0xplp\r", "baca"),
        ("put_after_l_undo", "abc\x1b0xplpu\r", "bac"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi",
        &[],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_put_undo_group_uses_one_byte_yanks() {
    let cases = [
        ("yank_two", "abcd\x1b02xp.u\r", "cabd"),
        ("yank_three", "abcdef\x1b03xp.u\r", "dabcef"),
        ("yank_two_two_undos", "abcd\x1b02xp.uu\r", "cd"),
        ("single_byte_control", "abc\x1b0xp.u\r", "bc"),
        ("single_byte_count_control", "abc\x1b0x2pu\r", "bc"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi",
        &[],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_put_undo_group_splits_on_motion() {
    let cases = [
        ("backward", "abc\x1b0xph.u\r", "bac"),
        ("line_start", "abc\x1b0xp0.u\r", "bac"),
        ("line_end", "abc\x1b0xp$.u\r", "bac"),
        ("after_dot", "abc\x1b0xp.0.u\r", "baac"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi",
        &[],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_put_undo_respects_byte_cap() {
    let cases = [
        ("twenty_puts", "pppppppppppppppppppp", "bc"),
        (
            "twenty_one_puts",
            "ppppppppppppppppppppp",
            "baaaaaaaaaaaaaaaaaaaac",
        ),
        (
            "twenty_two_puts",
            "pppppppppppppppppppppp",
            "baaaaaaaaaaaaaaaaaaaac",
        ),
        ("put_and_nineteen_dots", "p...................", "bc"),
        (
            "put_and_twenty_dots",
            "p....................",
            "baaaaaaaaaaaaaaaaaaaac",
        ),
        (
            "put_and_twenty_one_dots",
            "p.....................",
            "baaaaaaaaaaaaaaaaaaaac",
        ),
        (
            "counted_crosses_cap",
            "ppppppppppppppppppp2p",
            "baaaaaaaaaaaaaaaaaaaac",
        ),
        (
            "counted_then_dot_crosses",
            "pppppppppppppppppp2p.",
            "baaaaaaaaaaaaaaaaaaaac",
        ),
        ("counted_early", "2ppppppppppppppppppp", "bc"),
    ];
    let batched = cases
        .iter()
        .map(|(context, ops, expected)| {
            let keys = format!("abc\x1b0x{ops}u\r");
            BatchedEditingCase {
                context,
                keys: keys.into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi",
        &[],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_insert_undo_keeps_long_run() {
    let cases = [
        (
            "insert_twenty",
            "abc\x1b0iaaaaaaaaaaaaaaaaaaaa\x1bu\r",
            "abc",
            "vi",
        ),
        (
            "insert_twenty_one",
            "abc\x1b0iaaaaaaaaaaaaaaaaaaaaa\x1bu\r",
            "abc",
            "vi",
        ),
        (
            "insert_forty",
            "abc\x1b0iaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\x1bu\r",
            "abc",
            "vi",
        ),
        (
            "insert_multibyte_twenty_two",
            "abc\x1b0iééééééééééé\x1bu\r",
            "abc",
            "vi",
        ),
        (
            "replace_twenty_one",
            "abc\x1b0RXXXXXXXXXXXXXXXXXXXXX\x1bu\r",
            "abc",
            "vi",
        ),
        (
            "insert_dot_twenty_one",
            "abc\x1biX\x1b.....................u\r",
            "abXXXXXXXXXXXXXXXXXXXXXc",
            "vi",
        ),
        (
            "emacs_twenty_one",
            "aaaaaaaaaaaaaaaaaaaaa\x1fX\r",
            "aaaaaaaaaaaaaaaaaaaaX",
            "emacs",
        ),
    ];
    let mut vi_ascii = Vec::new();
    let mut vi_utf8 = Vec::new();
    let mut emacs = Vec::new();
    for (context, keys, expected, mode) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        };
        if mode == "emacs" {
            emacs.push(case);
        } else if keys.is_ascii() {
            vi_ascii.push(case);
        } else {
            vi_utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, "set editing-mode vi", &[], &vi_ascii);
    assert_batched_editing_cases(
        cwd,
        "set editing-mode vi",
        &[("LC_ALL", "C.UTF-8")],
        &vi_utf8,
    );
    assert_batched_editing_cases(cwd, "", &[], &emacs);
}

#[test]
fn bash_and_sushline_first_counted_vi_put_respects_byte_cap() {
    let cases = [
        ("p_twenty", "abc\x1b0x20pu\r", "bc"),
        ("p_twenty_one", "abc\x1b0x21pu\r", "baaaaaaaaaaaaaaaaaaaac"),
        ("p_twenty_five", "abc\x1b0x25pu\r", "baaaaaaaaaaaaaaaaaaaac"),
        ("p_twenty_five_two_undos", "abc\x1b0x25puu\r", "bc"),
        ("P_twenty_five", "abc\x1b0x25Pu\r", "aaaaaaaaaaaaaaaaaaaabc"),
        ("P_twenty_five_two_undos", "abc\x1b0x25Puu\r", "bc"),
        (
            "insert_dot_twenty_five_control",
            "abc\x1b0xiX\x1b25.uu\r",
            "bc",
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi",
        &[],
        &batched,
    );
}

#[test]
fn bash_and_sushline_counted_vi_put_undo_chunks() {
    let cases = [
        ("count_forty", "xab\x1b0lx40pu\r", "xbaaaaaaaaaaaaaaaaaaaa"),
        (
            "count_forty_five",
            "xab\x1b0lx45pu\r",
            "xbaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ),
        (
            "count_forty_five_two_undos",
            "xab\x1b0lx45puu\r",
            "xbaaaaaaaaaaaaaaaaaaaa",
        ),
        ("count_forty_five_three_undos", "xab\x1b0lx45puuu\r", "xb"),
        ("count_sixty_three_undos", "xab\x1b0lx60puuu\r", "xb"),
        (
            "dot_after_count_forty_five",
            "xab\x1b0lx45p.u\r",
            "xbaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ),
        ("multibyte_two_yank", "xéb\x1b0lx10pu\r", "xbééééééééé"),
        (
            "multibyte_two_yank_two_undos",
            "xéb\x1b0lx10puu\r",
            "xbéééééééé",
        ),
        (
            "multibyte_three_yank",
            "x漢b\x1b0lx10pu\r",
            "xb漢漢漢漢漢漢漢漢漢",
        ),
        ("multibyte_uppercase_put", "xéb\x1b0lx10Pu\r", "xéééééééééb"),
        (
            "upper_dot_one_undo",
            "xab\x1b0lx45P.u\r",
            "xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab",
        ),
        (
            "upper_dot_two_undos",
            "xab\x1b0lx45P.uu\r",
            "xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab",
        ),
        (
            "upper_dot_three_undos",
            "xab\x1b0lx45P.uuu\r",
            "xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab",
        ),
        (
            "multibyte_dot_one_undo",
            "xéb\x1b0lx10p.u\r",
            "xbééééééééééééééééééé",
        ),
        (
            "multibyte_dot_two_undos",
            "xéb\x1b0lx10p.uu\r",
            "xbéééééééééééééééééé",
        ),
        (
            "multibyte_dot_three_undos",
            "xéb\x1b0lx10p.uuu\r",
            "xbééééééééééééééééé",
        ),
        (
            "three_byte_dot_one_undo",
            "x漢b\x1b0lx10p.u\r",
            "xb漢漢漢漢漢漢漢漢漢漢漢漢漢漢漢漢漢漢漢",
        ),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, keys, expected) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        };
        if keys.is_ascii() {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, "set editing-mode vi", &[], &ascii);
    assert_batched_editing_cases(cwd, "set editing-mode vi", &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_emacs_undo_cap_after_vi_mode_switch() {
    let inputrc = concat!(
        "set editing-mode vi\n",
        "set keymap vi-insert\n",
        "\"\\C-t\": emacs-editing-mode"
    );
    for (desc, inserted) in [("twenty_one", 21), ("twenty_five", 25)] {
        let keys = "abc\x1bA\x14".to_owned() + &"a".repeat(inserted) + "\x1f\r";
        let expected = "abc".to_owned() + &"a".repeat(20);
        let bash = run_bash_readline_with_inputrc_file(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_line_and_bells(desc, expected.as_ref(), 0, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_long_vi_edit_undo_entries() {
    let inputrc = "set editing-mode vi";
    let thirty_a = "a".repeat(30);
    let thirty_six = "abcdefghijklmnopqrstuvwxyz0123456789".to_string();
    for (desc, keys, expected, bells) in [
        (
            "delete_line",
            format!("{thirty_a}\x1bddu\r"),
            thirty_a.clone(),
            0,
        ),
        (
            "change_line",
            format!("{thirty_a}\x1bccbbbbb\x1bu\r"),
            thirty_a.clone(),
            0,
        ),
        (
            "counted_x",
            format!("{thirty_six}\x1b030xu\r"),
            thirty_six.clone(),
            0,
        ),
        (
            "counted_r",
            format!("{thirty_six}\x1b030rxu\r"),
            thirty_six.clone(),
            0,
        ),
        (
            "counted_r_dot_one_undo",
            "abcdefghij\x1b03rx.u\r".to_string(),
            "xxxdefghij".to_string(),
            0,
        ),
        (
            "counted_r_dot_two_undos",
            "abcdefghij\x1b03rx.uu\r".to_string(),
            "abcdefghij".to_string(),
            0,
        ),
        (
            "two_dot_replays_one_undo",
            "abcdefghij\x1b03rx..u\r".to_string(),
            "xxxxxfghij".to_string(),
            0,
        ),
        (
            "multibyte_counted_r",
            "xéééé\x1b03rxu\r".to_string(),
            "xéééé".to_string(),
            0,
        ),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_line_and_bells(desc, expected.as_ref(), bells, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_vi_insert_redo_chains_and_counts() {
    let inputrc = "set editing-mode vi";
    let cases = [
        ("append_then_append_dot", "a1\x1ba2\x1b.\r", "a122", 0),
        ("insert_then_append_dot", "i1\x1ba2\x1b.\r", "i122", 0),
        (
            "counted_insert_dot",
            "abc\x1b05ihello\x1b.\r",
            "hellhellooabc",
            0,
        ),
        (
            "counted_insert_explicit_dot",
            "abc\x1b05ihello\x1b3..\r",
            "hellhellohellohellhelloooabc",
            0,
        ),
        (
            "counted_append_dot",
            "abc\x1b05ahello\x1b.\r",
            "ahellohellobc",
            0,
        ),
        (
            "undo_dot_before_equal_bytes",
            "aaa\x1b0ia\x1b.uiX\r",
            "Xaaaa",
            0,
        ),
        ("append_then_append_dot_undo", "a1\x1ba2\x1b.u\r", "a12", 0),
        ("append_then_two_dots", "a1\x1ba2\x1b..\r", "a1222", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
    // GNU drops the pre-correction text from the repeated insertion;
    // sushline repeats the complete corrected insertion.
    for (desc, keys, bash_expected, sushline_expected) in [
        (
            "append_after_rubout",
            "abc\x1bAXY\x7fZ\x1b0.\r",
            "abcXZZ",
            "abcXZXZ",
        ),
        (
            "append_after_word_kill",
            "abc def\x1bAX Y\x17Z\x1b0.\r",
            "abc defX ZZ",
            "abc defX ZX Z",
        ),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_divergent_line_and_bells(
            desc,
            bash_expected,
            sushline_expected,
            0,
            &bash,
            &sushline,
        );
    }
}

#[test]
fn bash_and_sushline_vi_explicit_dot_counts() {
    let inputrc = "set editing-mode vi";
    let cases = [
        (
            "replace_explicit",
            "abcdefghij\x1b03rx3.\r",
            "xxxxxfghij",
            0,
        ),
        (
            "replace_explicit_then_plain",
            "abcdefghij\x1b03rx2..\r",
            "xxxxxfghij",
            0,
        ),
        (
            "replace_plain_then_explicit",
            "abcdefghij\x1b03rx.3.\r",
            "xxxxxxxhij",
            0,
        ),
        ("delete_explicit", "abcdefghij\x1b03x3.\r", "ghij", 0),
        (
            "delete_plain_then_explicit",
            "abcdefghij\x1b03x.2.\r",
            "ij",
            0,
        ),
        ("change_explicit", "abc def ghi\x1b0cwZ\x1b3.\r", "Z", 0),
        (
            "replace_explicit_then_undo",
            "abcdefghij\x1b03rx3.u\r",
            "xxxdefghij",
            0,
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_insert_yank_pop_matches_gnu() {
    let inputrc =
        "set editing-mode vi\nset keymap vi-insert\n\"Q\": vi-yank-pop\n\"W\": yank-pop\n";
    let mut cases = vec![
        ("vi_no_yank", "", "Q", 2, 2),
        ("plain_no_yank", "", "W", 2, 2),
    ];
    for (name, cmd) in [("vi", "Q"), ("plain", "W")] {
        for count in 1..=4 {
            cases.push((
                name,
                "one\x17two\x17three\x17X\x19",
                cmd,
                count,
                if name == "vi" { count } else { 0 },
            ));
        }
    }
    for (name, prefix, cmd, count, bells) in cases {
        let keys = format!("{prefix}{}\r", cmd.repeat(count));
        let bash = run_bash_readline_with_inputrc_file(keys.as_bytes(), inputrc);
        let sush = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_eq!(
            accepted_line(&bash),
            accepted_line(&sush),
            "{name}: bash={bash:?} sushline={sush:?}"
        );
        assert_eq!(
            bell_count(&bash),
            bells,
            "{name}: bash={bash:?} sushline={sush:?}"
        );
        assert_eq!(
            bell_count(&sush),
            bell_count(&bash),
            "{name}: bash={bash:?} sushline={sush:?}"
        );
    }

    // A failed vi-yank-pop invalidates the yank state in GNU, so the next
    // plain yank-pop rings instead of staying silent.
    for (suffix, bells) in [
        ("QW", 2),
        ("QWWW", 4),
        ("WQW", 2),
        ("WWQWW", 3),
        ("QWQW", 4),
    ] {
        let keys = format!("one\x17two\x17three\x17X\x19{suffix}\r");
        let bash = run_bash_readline_with_inputrc_file(keys.as_bytes(), inputrc);
        let sush = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some("Xthree"),
            "{suffix}: bash={bash:?}"
        );
        assert_eq!(
            accepted_line(&sush),
            accepted_line(&bash),
            "{suffix}: bash={bash:?} sushline={sush:?}"
        );
        assert_eq!(bell_count(&bash), bells, "{suffix}: bash={bash:?}");
        assert_eq!(
            bell_count(&sush),
            bell_count(&bash),
            "{suffix}: bash={bash:?} sushline={sush:?}"
        );
    }
}

#[test]
fn bash_and_sushline_vi_command_yank_pop_matches_gnu() {
    let inputrc =
        "set editing-mode vi\nset keymap vi-command\n\"Q\": vi-yank-pop\n\"W\": yank-pop\n";
    let cases = [
        ("no_kill", "Q", "Q", 0),
        ("kills_without_put", "one\x17two\x17three\x17\x1bQ", "", 1),
        (
            "insert_yank_then_command",
            "one\x17two\x17three\x17X\x19\x1bQ",
            "Xthree",
            1,
        ),
        (
            "command_yank",
            "one\x17two\x17three\x17\x1b\x19Q",
            "three",
            1,
        ),
        ("put", "one\x17two\x17three\x17\x1bpQ", "three", 0),
        ("put_before", "one\x17two\x17three\x17\x1bPQ", "three", 0),
        (
            "put_repeated",
            "one\x17two\x17three\x17\x1bpQQQ",
            "three",
            0,
        ),
        (
            "put_then_motion_zero",
            "one\x17two\x17three\x17\x1bp0Q",
            "three",
            1,
        ),
        (
            "put_then_motion_back",
            "one\x17two\x17three\x17\x1bphQ",
            "three",
            1,
        ),
        (
            "put_then_failed_motion",
            "one\x17two\x17three\x17\x1bplQ",
            "three",
            2,
        ),
        ("single_byte_put", "a\x17b\x17c\x17\x1bpQ", "c", 0),
        (
            "single_byte_put_repeated",
            "a\x17b\x17c\x17\x1bpQQQ",
            "c",
            0,
        ),
        (
            "plain_pop_after_put",
            "one\x17two\x17three\x17\x1bpWWW",
            "three",
            3,
        ),
        (
            "plain_pop_then_vi_pop",
            "one\x17two\x17three\x17\x1bpWQ",
            "three",
            2,
        ),
        (
            "numeric_plain_pop",
            "one\x17two\x17three\x17\x1bp2W",
            "three",
            1,
        ),
        (
            "numeric_plain_pop_repeated",
            "one\x17two\x17three\x17\x1bp2WW",
            "three",
            2,
        ),
        (
            "numeric_vi_pop_after_put",
            "one\x17two\x17three\x17\x1bp2Q",
            "three",
            0,
        ),
        (
            "numeric_plain_pop_after_vi_pop",
            "one\x17two\x17three\x17\x1bp2QW",
            "three",
            1,
        ),
    ];
    for (name, keys, line, bells) in cases {
        let keys = format!("{keys}\r");
        let bash = run_bash_readline_with_inputrc_file(keys.as_bytes(), inputrc);
        let sush = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(line),
            "{name}: bash={bash:?}"
        );
        assert_eq!(
            accepted_line(&sush),
            accepted_line(&bash),
            "{name}: bash={bash:?} sushline={sush:?}"
        );
        assert_eq!(bell_count(&bash), bells, "{name}: bash={bash:?}");
        assert_eq!(
            bell_count(&sush),
            bell_count(&bash),
            "{name}: bash={bash:?} sushline={sush:?}"
        );
    }
}

#[test]
fn bash_and_sushline_vi_failed_word_motion_rings() {
    let inputrc = "set editing-mode vi\n";
    let ascii_cases = [
        ("eol_w", "abcdefghij\u{1b}w\r", "abcdefghij", 1),
        ("eol_W", "abcdefghij\u{1b}W\r", "abcdefghij", 1),
        ("empty_w", "\u{1b}w\r", "", 1),
        ("one_word_w", "abc def\u{1b}w\r", "abc def", 1),
        ("one_word_ww", "abc def\u{1b}ww\r", "abc def", 2),
        ("one_word_counted_w", "abc def\u{1b}2w\r", "abc def", 1),
        ("one_word_W", "abc def\u{1b}W\r", "abc def", 1),
        (
            "three_words_w_success",
            "abc def ghi\u{1b}0www\r",
            "abc def ghi",
            0,
        ),
        (
            "three_words_w_overshoot",
            "abc def ghi\u{1b}0wwww\r",
            "abc def ghi",
            1,
        ),
        (
            "three_words_W_overshoot",
            "abc def ghi\u{1b}0WWWW\r",
            "abc def ghi",
            1,
        ),
        ("delete_word", "abc def\u{1b}dw\r", "abc de", 0),
        ("delete_bigword", "abc def\u{1b}dW\r", "abc de", 0),
        ("delete_counted_word", "abc def\u{1b}d2w\r", "abc de", 0),
        ("change_word", "abc def\u{1b}cwXYZ\u{1b}\r", "abc deXYZ", 0),
        ("failed_motion_keeps_point", "abc\u{1b}wiX\r", "abXc", 1),
        ("failed_motion_append_point", "abc\u{1b}WaX\r", "abcX", 1),
        (
            "overshoot_keeps_point",
            "abc def\u{1b}0wwwiX\r",
            "abc deXf",
            1,
        ),
        (
            "counted_overshoot_silent",
            "abc def ghi\u{1b}04w\r",
            "abc def ghi",
            0,
        ),
        ("single_word_count_silent", "abc\u{1b}02w\r", "abc", 0),
    ];
    let multibyte_cases = [
        ("multibyte_w_point", "αβγ\u{1b}0wiX\r", "αβXγ", 0),
        ("multibyte_counted_w_point", "αβγδ\u{1b}02wiX\r", "αβγXδ", 0),
        ("multibyte_ww_point", "αβ γδ\u{1b}0wwiX\r", "αβ γXδ", 0),
    ];
    let ascii = ascii_cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let multibyte = multibyte_cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[], &ascii);
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &multibyte);
}

#[test]
fn bash_and_sushline_vi_failed_backward_word_motion_rings() {
    let inputrc = "set editing-mode vi\n";
    let cases = [
        ("empty_b", "\u{1b}b\r", "", 1),
        ("empty_B", "\u{1b}B\r", "", 1),
        ("column_zero_b", "abc\u{1b}0b\r", "abc", 1),
        ("column_zero_B", "abc\u{1b}0B\r", "abc", 1),
        (
            "column_zero_repeated_b",
            "abc def ghi\u{1b}0bbb\r",
            "abc def ghi",
            3,
        ),
        (
            "column_zero_counted_b",
            "abc def ghi\u{1b}02b\r",
            "abc def ghi",
            1,
        ),
        ("from_middle_b", "abc def ghi\u{1b}0lb\r", "abc def ghi", 0),
        (
            "from_middle_repeated_b",
            "abc def ghi\u{1b}0lbb\r",
            "abc def ghi",
            1,
        ),
        (
            "from_end_count_overshoots",
            "abc def ghi\u{1b}10b\r",
            "abc def ghi",
            0,
        ),
        (
            "delete_at_column_zero",
            "abc def ghi\u{1b}0db\r",
            "abc def ghi",
            1,
        ),
        (
            "delete_bigword_at_column_zero",
            "abc def ghi\u{1b}0dB\r",
            "abc def ghi",
            1,
        ),
        (
            "yank_at_column_zero",
            "abc def ghi\u{1b}0yb\r",
            "abc def ghi",
            1,
        ),
        ("delete_success", "abc def ghi\u{1b}db\r", "abc def i", 0),
        (
            "delete_bigword_success",
            "abc def ghi\u{1b}dB\r",
            "abc def i",
            0,
        ),
        (
            "failed_motion_keeps_point",
            "abc def ghi\u{1b}0biX\r",
            "Xabc def ghi",
            1,
        ),
        (
            "failed_bigword_keeps_point",
            "abc def ghi\u{1b}0BaX\r",
            "aXbc def ghi",
            1,
        ),
        (
            "back_off_then_failed_motion",
            "abc def ghi\u{1b}0hdb\r",
            "abc def ghi",
            2,
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_zero_width_change_enters_insert() {
    let inputrc = "set editing-mode vi\n";
    let cases = [
        ("c0_then_i", "abc\u{1b}0c0iX\u{1b}\r", "iXabc", 0),
        ("c0", "abc\u{1b}0c0XYZ\u{1b}\r", "XYZabc", 0),
        ("ch", "abc\u{1b}0chXYZ\u{1b}\r", "XYZabc", 1),
        ("c_caret", "abc\u{1b}0c^XYZ\u{1b}\r", "XYZabc", 0),
        ("c0_dot", "abc\u{1b}0c0XYZ\u{1b}.\r", "XYZZabc", 0),
        ("c0_undo", "abc\u{1b}0c0XYZ\u{1b}u\r", "abc", 0),
        ("c0_multibyte_insert", "abc\u{1b}0c0αβ\u{1b}\r", "αβabc", 0),
        ("cw_control", "abc def\u{1b}0cwXYZ\u{1b}\r", "XYZ def", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_non_ascii_word_motion_bells() {
    let inputrc = "set editing-mode vi\n";
    let cases = [
        ("non_ascii_w", "αβγ\u{1b}w\r", "αβγ", 0),
        ("non_ascii_ww", "αβγ\u{1b}ww\r", "αβγ", 0),
        ("longer_non_ascii_w", "αβγδ\u{1b}w\r", "αβγδ", 0),
        ("mixed_non_ascii_w", "αβ γδ\u{1b}w\r", "αβ γδ", 0),
        ("ascii_then_non_ascii_w", "abc αβ\u{1b}w\r", "abc αβ", 0),
        ("non_ascii_then_ascii_w", "αβ abc\u{1b}w\r", "αβ abc", 1),
        ("non_ascii_b", "αβγ\u{1b}b\r", "αβγ", 0),
        ("non_ascii_column_zero_b", "αβγ\u{1b}0b\r", "αβγ", 1),
        ("non_ascii_column_zero_B", "αβγ\u{1b}0B\r", "αβγ", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

/// Paired GNU 5.3 / Readline 8.3 pins for byte-wise insertion inside UTF-8.
///
/// `forward-byte` and `backward-byte` can leave point between the bytes of a
/// multibyte character. Both editors accept the same raw bytes; a lossy
/// string comparison would hide the difference between those bytes and
/// U+FFFD. The following checkpoint fixture pins the distinguishing
/// pre-acceptance redisplay fragments.
#[test]
fn bash_and_sushline_bytewise_insertion_inside_utf8_keeps_raw_bytes() {
    let inputrc = "\"\\C-xf\": forward-byte\n\"\\C-xb\": backward-byte\n";
    let batched = [
        BatchedEditingCase {
            context: "negative_forward_byte",
            keys: b"abcd\x1b-3\x18fX\r".to_vec(),
            expected: b"aXbcd",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "negative_backward_byte_overshoot",
            keys: b"abcd\x02\x02\x1b-3\x18bX\r".to_vec(),
            expected: b"abcdX",
            expected_bells: Some(1),
        },
        BatchedEditingCase {
            context: "insert_ascii_inside_utf8",
            keys: b"\xc3\xa4b\x01\x18f\x18b\x18fZ\r".to_vec(),
            expected: &[0xc3, 0x5a, 0xa4, 0x62],
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "insert_ascii_backward_inside_utf8",
            keys: b"\xc3\xa4b\x02\x18bZ\r".to_vec(),
            expected: &[0xc3, 0x5a, 0xa4, 0x62],
            expected_bells: Some(0),
        },
    ];
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

/// Paired pre-Enter checkpoint for the same insertion. Ctrl-G after each
/// complete key step makes the captured frame causal: the `Z` paint is present
/// or absent before `accept-line` can affect redisplay.
#[test]
fn bash_and_sushline_bytewise_insertion_paint_differs_before_enter() {
    require_oracle_host();
    let dir = tempfile::tempdir().expect("tempdir");
    let inputrc = "\"\\C-xf\": forward-byte\n\"\\C-xb\": backward-byte\n";
    let inputrc_path = dir.path().join("inputrc");
    fs::write(&inputrc_path, inputrc).expect("write inputrc");
    let script = r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "SUSHLINE_READY>" line; printf 'BASH_ACCEPTED_HEX:'; printf '%s' "$line" | od -An -v -tx1 | tr -d '[:space:]'; printf '\n'"#;
    let size = pty_size(24, 80);
    let steps: Vec<Vec<u8>> = vec![
        b"\xc3\xa4b".to_vec(),
        vec![0x01],
        b"\x18f".to_vec(),
        b"\x18b".to_vec(),
        b"\x18fZ".to_vec(),
    ];

    let mut bash_command = portable_pty::CommandBuilder::new("bash");
    bash_command.env("INPUTRC", inputrc_path.to_string_lossy().as_ref());
    bash_command.env("HOME", dir.path());
    bash_command.env("LC_ALL", "C.UTF-8");
    bash_command.args(["--noprofile", "--norc", "-i", "-c", script]);
    let bash_frames = run_pty_checkpoints_raw(bash_command, READY_PROMPT, &steps, size);

    let mut sush_command = sushline_harness_command();
    sush_command.env("SUSHLINE_INPUTRC", inputrc);
    sush_command.env("SUSHLINE_PROMPT", READY_PROMPT);
    sush_command.env("SUSHLINE_HISTORY", "");
    sush_command.env("LC_ALL", "C.UTF-8");
    let sush_frames = run_pty_checkpoints_raw(sush_command, READY_PROMPT, &steps, size);

    assert_eq!(bash_frames.len(), steps.len());
    assert_eq!(sush_frames.len(), steps.len());
    let bash = bash_frames.last().expect("bash final frame");
    let sush = sush_frames.last().expect("sushline final frame");
    assert!(
        bash.ends_with(b"\x08\x08\xc3\x1b[C"),
        "bash must stop at the partial-byte patch before Enter: {bash:?}"
    );
    assert!(
        !bash.contains(&b'Z'),
        "bash must not paint the inserted Z before Enter: {bash:?}"
    );
    assert!(
        sush.windows(READY_PROMPT.len() + 4)
            .any(|window| window == b"SUSHLINE_READY>\xc3\x5a\xa4\x62"),
        "sushline must repaint the inserted Z before Enter: {sush:?}"
    );
    assert_eq!(
        sush.iter().filter(|byte| **byte == b'Z').count(),
        1,
        "sushline must paint the inserted Z once before Enter: {sush:?}"
    );
    assert!(
        !sush
            .windows(6)
            .any(|window| window == b"\x08\x08\xc3\x1b[C"),
        "sushline must not use GNU's partial-byte patch before Enter: {sush:?}"
    );
}

/// Paired GNU 5.3 / Readline 8.3 pin for undo point after a mode switch.
///
/// Undo must use the active editing mode: a prior visit to vi command mode
/// must not keep the vi end-of-line back-off after `emacs-editing-mode`.
#[test]
fn bash_and_sushline_undo_point_follows_active_mode() {
    let rc = "set editing-mode vi\n\"\\C-o\": emacs-editing-mode\n";
    let cases = [
        ("abc\u{1b}A\u{f}\u{7f}\u{1f}X\r", "abcX", 0),
        ("abc\u{1b}A\u{f}\u{7f}\u{1f}\u{7f}\r", "ab", 0),
        ("abc\u{f}\u{7f}\u{1f}X\r", "abcX", 0),
        ("abc\u{1b}A\u{1f}X\r", "abcX", 1),
    ];
    for (keys, expected, bells) in cases {
        let bash = run_bash_readline_with_inputrc_file(keys.as_bytes(), rc);
        let sush = run_sushline_harness_with_inputrc(keys.as_bytes(), rc);
        assert_eq!(accepted_line(&bash), Some(expected.to_owned()), "{keys:?}");
        assert_eq!(accepted_line(&sush), Some(expected.to_owned()), "{keys:?}");
        assert_eq!(bell_count(&bash), bells, "{keys:?}");
        assert_eq!(bell_count(&sush), bells, "{keys:?}");
    }
}

/// Paired GNU 5.3 / Readline 8.3 pin for repeated zero-width change dot replay.
///
/// GNU leaves redo point after the inserted text, so a second dot edits the
/// next span; the trailing ESC of a recorded zero-width redo must not back it
/// up. The `cw` control keeps the nonzero-width replay point unchanged.
#[test]
fn bash_and_sushline_zero_width_change_repeated_dot_point() {
    let rc = "set editing-mode vi\n";
    let cases = [
        ("c0_repeat", "abc\u{1b}0c0X\u{1b}..\r", "XXabc", 0),
        ("c0_insert", "abc\u{1b}0c0X\u{1b}.iY\u{1b}\r", "XYXabc", 0),
        ("ch_repeat", "abc\u{1b}0chX\u{1b}..\r", "XXabc", 2),
        ("ch_insert", "abc\u{1b}0chX\u{1b}.iY\u{1b}\r", "XYXabc", 2),
        ("caret_repeat", "abc\u{1b}0c^X\u{1b}..\r", "XXabc", 0),
        (
            "caret_insert",
            "abc\u{1b}0c^X\u{1b}.iY\u{1b}\r",
            "XYXabc",
            0,
        ),
        (
            "multibyte_repeat_insert",
            "αβγ\u{1b}0c0X\u{1b}..iY\u{1b}\r",
            "XYXαβγ",
            0,
        ),
        ("cw_control", "abc\u{1b}0cwX\u{1b}..iY\u{1b}\r", "YX", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        rc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

/// Paired GNU 5.3 / Readline 8.3 pin for counted zero-width vi changes.
///
/// A count before `c0` must not absorb the zero motion as another count
/// digit; the change and its dot replay keep GNU's accepted line and point.
#[test]
fn bash_and_sushline_counted_zero_width_change_matches_gnu() {
    let rc = "set editing-mode vi\n";
    let cases = [
        ("counted_2c0", "abc\u{1b}02c0X\u{1b}\r", "Xabc", 0),
        ("counted_2ch", "abc\u{1b}02chX\u{1b}\r", "Xabc", 1),
        ("counted_2cb", "abc\u{1b}02cbX\u{1b}\r", "Xabc", 1),
        ("counted_3c0_xy", "abc\u{1b}03c0XY\u{1b}\r", "XYabc", 0),
        ("counted_2c0_xyz", "abc\u{1b}02c0XYZ\u{1b}\r", "XYZabc", 0),
        ("counted_2c0_insert", "abc\u{1b}02c0iY\u{1b}\r", "iYabc", 0),
        ("counted_2c0_dot", "abc\u{1b}02c0X\u{1b}.\r", "XXabc", 0),
        (
            "counted_2c0_two_dots",
            "abc\u{1b}02c0X\u{1b}..\r",
            "XXabc",
            0,
        ),
        (
            "counted_2c0_dot_insert",
            "abc\u{1b}02c0X\u{1b}.iY\u{1b}\r",
            "XYXabc",
            0,
        ),
        ("counted_2c0x", "abc\u{1b}2c0X\u{1b}\r", "Xc", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &[], &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for undo after repeated zero-width dots.
///
/// From the second dot onward GNU consumes one no-op undo entry per replay
/// before undoing the recorded edits; point still stays after the inserted
/// text. The `cw` nonzero-width path is deliberately left out of this claim.
#[test]
fn bash_and_sushline_zero_width_change_undo_steps() {
    let rc = "set editing-mode vi\n";
    let lines = [
        ("abc", "0c0", 0),
        ("abc", "0cb", 2),
        ("abc", "0ch", 2),
        ("abc", "0cB", 2),
        ("abc", "0c^", 0),
        ("αβγ", "0c0", 0),
    ];
    let suffixes = [
        ("..u", 2),
        ("..uu", 1),
        ("..uuu", 0),
        ("...uu", 2),
        ("...uuu", 1),
        (".u", 1),
    ];
    let mut rows = Vec::new();
    for (line, motion, bells) in lines {
        for (suffix, remaining_insertions) in suffixes {
            let keys = format!("{line}\x1b{motion}X\x1b{suffix}\r");
            let expected = format!("{}{line}", "X".repeat(remaining_insertions));
            rows.push((format!("{keys:?}"), keys.into_bytes(), expected, bells));
        }
    }
    let batched = rows
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.clone(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        rc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

/// Paired GNU 5.3 / Readline 8.3 pin for the Emacs word class.
///
/// GNU treats letters, decimal digits and letter-numbers as word characters,
/// but leaves underscores and other numeric symbols outside a word. The
/// accented-letter row is the control showing the Unicode word class still
/// applies.
#[test]
fn bash_and_sushline_emacs_word_class_excludes_underscores_and_number_symbols() {
    let rc = concat!(
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n"
    );
    let utf8 = [("LC_ALL", "C.UTF-8")];
    let utf8_cases: [(&str, &[u8]); 6] = [
        ("a\u{e9}b", b"a\xc3\xa9bX"),
        ("a\u{e9}b_cd", b"a\xc3\xa9bX_cd"),
        ("a_b", b"aX_b"),
        ("a\u{b2}b", b"aX\xc2\xb2b"),
        ("a\u{bc}b", b"aX\xc2\xbcb"),
        ("a\u{660}b", b"a\xd9\xa0bX"),
    ];
    let mut utf8_batched = utf8_cases
        .iter()
        .map(|(line, expected)| {
            let keys = format!("{line}\x01\x1bfX\r");
            BatchedEditingCase {
                context: line,
                keys: keys.into_bytes(),
                expected,
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    // The same word class must govern edits, not just motion: from line
    // start M-d deletes `aé b` and stops at the underscore.
    let keys = "a\u{e9}b_cd\x01\x1bdX\r";
    utf8_batched.push(BatchedEditingCase {
        context: "M-d at the accented word boundary",
        keys: keys.as_bytes().to_vec(),
        expected: b"X_cd",
        expected_bells: Some(0),
    });
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, rc, &utf8, &utf8_batched);

    let c_locale = [("LC_ALL", "C")];
    let c_cases = [("a_b", b"aX_b".as_slice()), ("a1b", b"a1bX")];
    let c_batched = c_cases
        .iter()
        .map(|(line, expected)| {
            let keys = format!("{line}\x01\x1bfX\r");
            BatchedEditingCase {
                context: line,
                keys: keys.into_bytes(),
                expected,
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(cwd, rc, &c_locale, &c_batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented uppercase `E`.
///
/// With `byte-oriented on`, `E` consumes raw non-whitespace bytes, so a final
/// multibyte scalar can be removed or traversed bytewise, unlike the UTF-8
/// grapheme path.
#[test]
fn bash_and_sushline_byte_oriented_end_bigword_is_bytewise() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C.UTF-8")];
    let cases: [(&str, &[u8], usize); 5] = [
        ("0dE", b"", 0),
        ("0cEZ", b"Z", 0),
        ("0yEP", b"a\xc3\xa9a\xc3\xa9", 0),
        ("0EiX", b"a\xc3X\xa9", 0),
        ("02EiX", b"a\xc3X\xa9", 0),
    ];
    let batched = cases
        .iter()
        .map(|(motion, expected, bells)| {
            let keys = format!("a\u{e9}\x1b{motion}\r");
            BatchedEditingCase {
                context: motion,
                keys: keys.into_bytes(),
                expected,
                expected_bells: Some(*bells),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented uppercase `B`.
///
/// In byte mode `B` treats raw non-whitespace bytes as one bigword, including
/// continuation bytes, and lands at the start of the line. The prefix cases
/// set the point on the last byte, a continuation byte and a lead byte; the
/// `0` prefix starts at the beginning so `B` fails with a bell.
#[test]
fn bash_and_sushline_byte_oriented_backward_bigword_is_bytewise() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C.UTF-8")];
    let expected: &[u8] = b"Xa\xc3\xa9a\xc3\xa9";
    let cases = [
        ("", "BiX", 0),
        ("h", "BiX", 0),
        ("hh", "BiX", 0),
        ("", "2BiX", 0),
        ("0", "BiX", 1),
    ];
    let contexts = cases
        .iter()
        .map(|(prefix, motion, _)| format!("{prefix}+{motion}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases.iter())
        .map(|(context, (prefix, motion, bells))| {
            let keys = format!("a\u{e9}a\u{e9}\x1b{prefix}{motion}\r");
            BatchedEditingCase {
                context: context.as_str(),
                keys: keys.into_bytes(),
                expected,
                expected_bells: Some(*bells),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented vi word-motion points.
///
/// Leaving insert mode steps one raw byte, so a typed multibyte character
/// leaves point on its last byte. The fixture covers the resulting insert
/// points, failed-word bells and repeated/counted word forms.
#[test]
fn bash_and_sushline_byte_oriented_vi_word_motion_points() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C")];
    let cases: [(&str, &str, &[u8], usize); 22] = [
        ("aé", "i", b"a\xc3X\xa9", 0),
        ("aé", "wi", b"a\xc3X\xa9", 1),
        ("aé", "Wi", b"a\xc3X\xa9", 1),
        ("aé", "0wi", b"aX\xc3\xa9", 0),
        ("aé", "0Wi", b"a\xc3X\xa9", 0),
        ("aé", "0wwi", b"a\xc3X\xa9", 0),
        ("aé", "02wi", b"a\xc3X\xa9", 0),
        ("aé", "0WWi", b"a\xc3X\xa9", 1),
        ("aé b", "wi", b"a\xc3\xa9 Xb", 1),
        ("aé b", "0wi", b"aX\xc3\xa9 b", 0),
        ("aé b", "0wwi", b"a\xc3\xa9 Xb", 0),
        ("aé b", "0Wi", b"a\xc3\xa9 Xb", 0),
        ("aé b", "02wi", b"a\xc3\xa9 Xb", 0),
        ("éa", "0wi", b"\xc3\xa9Xa", 0),
        ("éa", "wi", b"\xc3\xa9Xa", 1),
        ("éa b", "0wi", b"\xc3\xa9Xa b", 0),
        ("éa b", "0wwi", b"\xc3\xa9a Xb", 0),
        ("abc", "i", b"abXc", 0),
        ("abc", "wi", b"abXc", 1),
        ("abc", "0wwi", b"abXc", 1),
        ("abc def", "0wwi", b"abc deXf", 0),
        ("a! b", "0wi", b"aX! b", 0),
    ];
    let keys = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line}\x1b{motion}X\r"))
        .collect::<Vec<_>>();
    let contexts = keys
        .iter()
        .map(|keys| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(keys)
        .zip(cases.iter())
        .map(
            |((context, keys), (_, _, expected, bells))| BatchedEditingCase {
                context: context.as_str(),
                keys: keys.into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented backward word points.
///
/// In `LC_ALL=C` with `byte-oriented on`, `b`/`B` step one raw byte before
/// scanning and snap to a byte-sequence lead. High bytes are punctuation for
/// `b` and non-whitespace for `B`. Pending delete ranges and pure-ASCII
/// counted bells are measured elsewhere; this fixture pins insert points and
/// bells for the backward motions themselves.
#[test]
fn bash_and_sushline_byte_oriented_backward_word_points() {
    let rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let cases: [(&str, &str, &[u8], usize); 31] = [
        ("aé b", "b", b"Xa\xc3\xa9 b", 0),
        ("aé b", "B", b"Xa\xc3\xa9 b", 0),
        ("aé b", "bb", b"Xa\xc3\xa9 b", 1),
        ("aé b", "2b", b"Xa\xc3\xa9 b", 0),
        ("aé b", "$b", b"Xa\xc3\xa9 b", 0),
        ("aé b", "0b", b"Xa\xc3\xa9 b", 1),
        ("aé b", "3b", b"Xa\xc3\xa9 b", 0),
        ("aé b", "02b", b"Xa\xc3\xa9 b", 1),
        ("aé b", "0B", b"Xa\xc3\xa9 b", 1),
        ("éa b", "b", b"\xc3\xa9Xa b", 0),
        ("éa b", "B", b"X\xc3\xa9a b", 0),
        ("éa b", "bb", b"X\xc3\xa9a b", 0),
        ("éa b", "2b", b"X\xc3\xa9a b", 0),
        ("éa b", "$b", b"\xc3\xa9Xa b", 0),
        ("éa b", "0b", b"X\xc3\xa9a b", 1),
        ("éa b", "3b", b"X\xc3\xa9a b", 0),
        ("éa b", "02b", b"X\xc3\xa9a b", 1),
        ("ab é", "b", b"ab X\xc3\xa9", 0),
        ("ab é", "B", b"ab X\xc3\xa9", 0),
        ("ab é", "bb", b"Xab \xc3\xa9", 0),
        ("ab é", "$b", b"ab X\xc3\xa9", 0),
        ("ab é", "0b", b"Xab \xc3\xa9", 1),
        ("ab é", "3b", b"Xab \xc3\xa9", 0),
        ("ab é", "0B", b"Xab \xc3\xa9", 1),
        ("é", "b", b"X\xc3\xa9", 0),
        ("é", "B", b"X\xc3\xa9", 0),
        ("é a", "$b", b"X\xc3\xa9 a", 0),
        ("é a", "$B", b"X\xc3\xa9 a", 0),
        ("abc def", "$b", b"abc Xdef", 0),
        ("abc def", "$bb", b"Xabc def", 0),
        ("a! b", "$b", b"Xa! b", 0),
    ];
    let contexts = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let batched = cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}iX\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented backward operator ranges.
///
/// The backward motion point and the delete/yank range agree for these forms;
/// a following insert or put exposes the point left by the operator. Yanking
/// with `y` and putting with `p` has a separate point difference on both
/// byte-oriented and UTF-8 lines, so it is not part of this fixture.
#[test]
fn bash_and_sushline_byte_oriented_backward_operator_ranges() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C")];
    let cases: [(&str, &str, &[u8], usize); 16] = [
        ("abc def", "$db", b"abc f", 0),
        ("abc def", "$dBiX", b"abc Xf", 0),
        ("abc def", "$dbiX", b"abc Xf", 0),
        ("abc def", "$dbp", b"abc fde", 0),
        ("aé b", "db", b"b", 0),
        ("aé b", "dBiX", b"Xb", 0),
        ("aé b", "dbiX", b"Xb", 0),
        ("aé b", "dbp", b"ba\xc3\xa9 ", 0),
        ("éa b", "db", b"\xc3\xa9b", 0),
        ("éa b", "dBiX", b"Xb", 0),
        ("éa b", "dbiX", b"\xc3\xa9Xb", 0),
        ("éa b", "dbp", b"\xc3\xa9ba ", 0),
        ("ab é", "db", b"ab \xa9", 0),
        ("ab é", "dBiX", b"ab X\xa9", 0),
        ("ab é", "dbiX", b"ab X\xa9", 0),
        ("ab é", "dbp", b"ab \xa9\xc3", 0),
    ];
    let keys = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line}\x1b{motion}\r"))
        .collect::<Vec<_>>();
    let contexts = keys
        .iter()
        .map(|keys| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(keys)
        .zip(cases.iter())
        .map(
            |((context, keys), (_, _, expected, bells))| BatchedEditingCase {
                context: context.as_str(),
                keys: keys.into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented vi `x` and `X`.
///
/// In `LC_ALL=C` with `byte-oriented on`, each delete removes one raw byte
/// and leaves point on that byte. A delete at end of line backs off one raw
/// byte; `X` rings only when it removed nothing, while charwise mode rings
/// when a count cannot be satisfied. Following `p` has a separate yank-point
/// difference and is not part of this fixture.
#[test]
fn bash_and_sushline_byte_oriented_vi_delete_char() {
    let cases: [(&str, &str, &[u8], usize); 30] = [
        ("éa", "X", b"\xc3Za", 0),
        ("éa", "x", b"\xc3Z\xa9", 0),
        ("éa", "0X", b"Z\xc3\xa9a", 1),
        ("éa", "0x", b"Z\xa9a", 0),
        ("aé", "X", b"aZ\xa9", 0),
        ("aé", "x", b"aZ\xc3", 0),
        ("aé", "0X", b"Za\xc3\xa9", 1),
        ("aé", "0x", b"Z\xc3\xa9", 0),
        ("é", "X", b"Z\xa9", 0),
        ("é", "x", b"Z\xc3", 0),
        ("é", "0X", b"Z\xc3\xa9", 1),
        ("é", "0x", b"Z\xa9", 0),
        ("aé b", "0X", b"Za\xc3\xa9 b", 1),
        ("aé b", "0x", b"Z\xc3\xa9 b", 0),
        ("aé b", "0XX", b"Za\xc3\xa9 b", 2),
        ("aé b", "0xx", b"Z\xa9 b", 0),
        ("abc", "X", b"aZc", 0),
        ("abc", "x", b"aZb", 0),
        ("abc", "0X", b"Zabc", 1),
        ("abc", "0x", b"Zbc", 0),
        ("日本", "X", b"\xe6\x97\xa5\xe6Z\xac", 0),
        ("日本", "x", b"\xe6\x97\xa5\xe6Z\x9c", 0),
        ("日本", "0X", b"Z\xe6\x97\xa5\xe6\x9c\xac", 1),
        ("日本", "0x", b"Z\x97\xa5\xe6\x9c\xac", 0),
        ("abc", "3X", b"Zc", 0),
        ("a", "2X", b"Za", 1),
        ("", "X", b"Z", 1),
        ("abc", "3x", b"aZb", 0),
        ("éa b", "4X", b"Zb", 0),
        ("éa b", "4x", b"\xc3\xa9aZ ", 0),
    ];
    let contexts = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let batched = cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}iZ\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        BYTE_ORIENTED_VI_INPUTRC,
        &[("LC_ALL", "C")],
        &batched,
    );
}

/// Paired GNU 5.3 / Readline 8.3 pin for repeated byte-oriented `b` bells.
///
/// In `LC_ALL=C` with `byte-oriented on`, a failed first step rings, but later
/// counted or repeated steps that run out of line stay silent. The fixture
/// pins those bells with the insert point left by the successful steps, and
/// includes punctuation-run and single-character-word controls.
#[test]
fn bash_and_sushline_byte_oriented_repeated_backward_bells() {
    let cases: [(&str, &str, &[u8], usize); 13] = [
        ("abc def ghi", "$b", b"abc def Xghi", 0),
        ("abc def ghi", "$bb", b"abc Xdef ghi", 0),
        ("abc def ghi", "$bbb", b"Xabc def ghi", 0),
        ("abc def ghi", "4b", b"Xabc def ghi", 0),
        ("a! b c", "$b", b"a! Xb c", 0),
        ("a! b c", "$bbb", b"Xa! b c", 1),
        ("abc def", "$bbb", b"Xabc def", 1),
        ("a b", "$bb", b"Xa b", 1),
        ("a b", "$bbb", b"Xa b", 2),
        ("one", "$b", b"Xone", 0),
        ("one", "$bb", b"Xone", 1),
        ("one", "2b", b"Xone", 0),
        ("a! b", "$bb", b"Xa! b", 1),
    ];
    let contexts = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let batched = cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}iX\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        BYTE_ORIENTED_VI_INPUTRC,
        &[("LC_ALL", "C")],
        &batched,
    );
}

/// Paired GNU 5.3 / Readline 8.3 pin for the point left by vi yank.
///
/// GNU keeps point where the operator was armed: a forward yank leaves it
/// at the yank start, while a backward yank leaves it at the original
/// cursor. A following insert or put exposes that point. Delete and change
/// ranges are not affected by this point rule.
#[test]
fn bash_and_sushline_vi_backward_yank_point() {
    let rc = "set editing-mode vi\n";
    let cases = [
        ("abc def", "$ybiX", "abc deXf", 0),
        ("abc def", "$yBiX", "abc deXf", 0),
        ("abc def", "$ywiX", "abc deXf", 0),
        ("abc def", "$ybP", "abc dedef", 0),
        ("abc def", "$ybp", "abc defde", 0),
        ("abc def ghi", "$ybiX", "abc def ghXi", 0),
        ("abc def ghi", "$ybbiX", "abc def Xghi", 0),
        ("abc def ghi", "$2ybiX", "abc def ghXi", 0),
        ("abc def ghi", "$yBwiX", "abc def ghXi", 1),
        ("abc def ghi", "0ywiX", "Xabc def ghi", 0),
        ("abc def ghi", "0ywbp", "aabc bc def ghi", 1),
        ("abc def ghi", "$ybp", "abc def ghigh", 0),
        ("abc def ghi", "$ybP", "abc def ghghi", 0),
        ("a! b c", "$ybiX", "a! b Xc", 0),
        ("a! b c", "$ybbiX", "a! Xb c", 0),
        ("a! b c", "$ybp", "a! b cb ", 0),
        ("one", "$ybiX", "onXe", 0),
        ("one", "0ybiX", "Xone", 1),
        ("aé b", "ybiX", "aé Xb", 0),
        ("aé b", "ywiX", "aé Xb", 0),
        ("aé b", "ybp", "aé baé ", 0),
        ("aé b", "ybP", "aé aé b", 0),
        ("aé b c", "$ybiX", "aé b Xc", 0),
        ("aé b c", "$ybp", "aé b cb ", 0),
    ];
    let keys = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line}\x1b{motion}\r"))
        .collect::<Vec<_>>();
    let contexts = keys
        .iter()
        .map(|keys| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for ((context, keys), (_, _, expected, bells)) in contexts.iter().zip(keys).zip(cases.iter()) {
        let is_ascii = keys.is_ascii();
        let case = BatchedEditingCase {
            context: context.as_str(),
            keys: keys.into_bytes(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        };
        if is_ascii {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, rc, &[], &ascii);
    assert_batched_editing_cases(cwd, rc, &[("LC_ALL", "C.UTF-8")], &utf8);

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let byte_cases: [(&str, &str, &[u8], usize); 7] = [
        ("aé b", "ybiX", b"a\xc3\xa9 Xb", 0),
        ("aé b", "ybp", b"a\xc3\xa9 ba\xc3\xa9 ", 0),
        ("éa b", "ybiX", b"\xc3\xa9a Xb", 0),
        ("éa b", "ybp", b"\xc3\xa9a ba ", 0),
        ("ab é", "ybiX", b"ab \xc3X\xa9", 0),
        ("ab é", "ybp", b"ab \xc3\xa9\xc3", 0),
        ("abc def", "$ybp", b"abc defde", 0),
    ];
    let contexts = byte_cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let batched = byte_cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for vi put after `x` and `X`.
///
/// Both deletes fill the unnamed register: `X` kills the character before
/// point and `x` the character at point, so a following `p` restores it
/// before the inserted marker. In byte-oriented mode the put leaves point
/// on the last raw byte, even when that byte is a UTF-8 continuation byte.
#[test]
fn bash_and_sushline_vi_put_after_delete() {
    let rc = "set editing-mode vi\n";
    let cases = [
        ("abc", "xp", "abZc", 0),
        ("abc", "Xp", "acZb", 0),
        ("abc", "xP", "aZcb", 0),
        ("abc", "XP", "aZbc", 0),
        ("abc", "xxp", "aZb", 0),
        ("abc", "XXp", "cZa", 0),
        ("abc", "0xp", "bZac", 0),
        ("abc", "0Xp", "aZbc", 2),
        ("abc", "2xp", "abZc", 0),
        ("abc", "2Xp", "caZb", 0),
        ("abc def", "xp", "abc deZf", 0),
        ("abc def", "Xp", "abc dfZe", 0),
        ("éa", "xp", "éZa", 0),
        ("éa", "Xp", "aZé", 0),
        ("aé", "xp", "aZé", 0),
        ("aé", "Xp", "éZa", 0),
        ("é", "xp", "Zé", 0),
        ("é", "Xp", "éZ", 2),
        ("日本", "xp", "日Z本", 0),
        ("日本", "Xp", "本Z日", 0),
    ];
    let keys = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line}\x1b{motion}iZ\r"))
        .collect::<Vec<_>>();
    let contexts = keys
        .iter()
        .map(|keys| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let mut ascii = Vec::new();
    let mut ascii_split = None;
    let mut utf8 = Vec::new();
    let mut utf8_split = None;
    for ((context, keys), (line, motion, expected, bells)) in
        contexts.iter().zip(keys).zip(cases.iter())
    {
        let is_ascii = keys.is_ascii();
        if is_ascii && *line == "abc" && *motion == "0Xp" {
            ascii_split = Some(ascii.len());
        }
        if !is_ascii && *line == "é" && *motion == "Xp" {
            utf8_split = Some(utf8.len());
        }
        let case = BatchedEditingCase {
            context: context.as_str(),
            keys: keys.into_bytes(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        };
        if is_ascii {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    // `X` at column zero leaves the put register empty only in a fresh read.
    let ascii_split = ascii_split.expect("ascii X case present");
    let (ascii_early, ascii_late) = ascii.split_at(ascii_split);
    let utf8_split = utf8_split.expect("utf8 X case present");
    let (utf8_early, utf8_late) = utf8.split_at(utf8_split);
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, rc, &[], ascii_early);
    assert_batched_editing_cases(cwd, rc, &[], ascii_late);
    assert_batched_editing_cases(cwd, rc, &[("LC_ALL", "C.UTF-8")], utf8_early);
    assert_batched_editing_cases(cwd, rc, &[("LC_ALL", "C.UTF-8")], utf8_late);

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let byte_cases: [(&str, &str, &[u8], usize); 13] = [
        ("abc", "xp", b"abZc", 0),
        ("abc", "Xp", b"acZb", 0),
        ("abc", "xP", b"aZcb", 0),
        ("abc", "XP", b"aZbc", 0),
        ("abc", "2Xp", b"caZb", 0),
        ("éa", "xp", b"\xc3\xa9Za", 0),
        ("éa", "Xp", b"\xc3aZ\xa9", 0),
        ("aé", "xp", b"a\xc3Z\xa9", 0),
        ("aé", "Xp", b"a\xa9Z\xc3", 0),
        ("é", "xp", b"\xc3Z\xa9", 0),
        ("é", "Xp", b"\xa9Z\xc3", 0),
        ("日本", "xp", b"\xe6\x97\xa5\xe6\x9cZ\xac", 0),
        ("日本", "Xp", b"\xe6\x97\xa5\xe6\xacZ\x9c", 0),
    ];
    let contexts = byte_cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let batched = byte_cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}iZ\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for vi change case.
///
/// GNU rings once per application on an uncased character and leaves it
/// unchanged. A cased character with only a multi-character mapping, such as
/// `ß`, is also left alone but stays silent. Byte-oriented mode sees raw
/// bytes: only ASCII letters toggle, a high byte is never replaced, and a
/// successful toggle moves point one byte when the line continues.
#[test]
fn bash_and_sushline_vi_change_case() {
    let rc = "set editing-mode vi\n";
    let cases = [
        ("", "~", "Z", 0),
        ("a", "~", "ZA", 0),
        ("1", "~", "Z1", 1),
        ("!", "~", "Z!", 1),
        (" ", "~", "Z ", 1),
        ("abc", "~", "abZC", 0),
        ("abc", "2~", "abZc", 0),
        ("abc", "3~", "abZC", 0),
        ("abc", "4~", "abZc", 0),
        ("abc", "0~", "AZbc", 0),
        ("abc", "0l2~", "aBZC", 0),
        ("abc", "~x", "aZb", 0),
        ("abc", "02~u", "AbZc", 0),
        ("abc", "2~u", "abZC", 0),
        ("a-b", "03~uu", "aZ-b", 0),
        ("aéllo", "03~", "AÉLZlo", 0),
        ("abc", "0~.", "ABZc", 0),
        ("abc", "01~", "AZbc", 0),
        ("a1b", "0~", "AZ1b", 0),
        ("a1b", "2~", "a1Zb", 0),
        ("é", "~", "ZÉ", 0),
        ("é", "2~", "Zé", 0),
        ("é", "~~", "Zé", 0),
        ("é", "u~", "ZÉ", 1),
        ("aé", "~", "aZÉ", 0),
        ("aé", "0~", "AZé", 0),
        ("aé", "2~", "aZé", 0),
        ("ß", "~", "Zß", 0),
        ("ﬁ", "~", "Zﬁ", 0),
        ("Ä", "~", "Zä", 0),
        ("日本", "~", "日Z本", 1),
        ("日本", "3~", "日Z本", 3),
        ("ǅ", "~", "Zǆ", 0),
        ("ῼ", "~", "Zῳ", 0),
        ("α", "~", "ZΑ", 0),
        ("я", "~", "ZЯ", 0),
        ("א", "~", "Zא", 1),
        ("😀", "~", "Z😀", 1),
        ("ñ", "~", "ZÑ", 0),
    ];
    let contexts = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let batched = cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}iZ\r").into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        rc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let byte_cases: [(&str, &str, &[u8], usize); 33] = [
        ("", "~", b"Z", 0),
        ("a", "~", b"ZA", 0),
        ("1", "~", b"Z1", 1),
        ("!", "~", b"Z!", 1),
        (" ", "~", b"Z ", 1),
        ("abc", "~", b"abZC", 0),
        ("abc", "2~", b"abZc", 0),
        ("abc", "3~", b"abZC", 0),
        ("abc", "4~", b"abZc", 0),
        ("abc", "0~", b"AZbc", 0),
        ("abc", "0~.", b"ABZc", 0),
        ("abc", "01~", b"AZbc", 0),
        ("a1b", "0~", b"AZ1b", 0),
        ("a1b", "2~", b"a1Zb", 0),
        ("é", "~", b"\xc3Z\xa9", 1),
        ("é", "2~", b"\xc3Z\xa9", 2),
        ("é", "~~", b"\xc3Z\xa9", 2),
        ("é", "u~", b"\xc3Z\xa9", 2),
        ("aé", "~", b"a\xc3Z\xa9", 1),
        ("aé", "0~", b"AZ\xc3\xa9", 0),
        ("aé", "2~", b"a\xc3Z\xa9", 2),
        ("ß", "~", b"\xc3Z\x9f", 1),
        ("ﬁ", "~", b"\xef\xacZ\x81", 1),
        ("Ä", "~", b"\xc3Z\x84", 1),
        ("日本", "~", b"\xe6\x97\xa5\xe6\x9cZ\xac", 1),
        ("日本", "3~", b"\xe6\x97\xa5\xe6\x9cZ\xac", 3),
        ("ǅ", "~", b"\xc7Z\x85", 1),
        ("ῼ", "~", b"\xe1\xbfZ\xbc", 1),
        ("α", "~", b"\xceZ\xb1", 1),
        ("я", "~", b"\xd1Z\x8f", 1),
        ("א", "~", b"\xd7Z\x90", 1),
        ("😀", "~", b"\xf0\x9f\x98Z\x80", 1),
        ("ñ", "~", b"\xc3Z\xb1", 1),
    ];
    let byte_contexts = byte_cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let byte_batched = byte_cases
        .iter()
        .zip(&byte_contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}iZ\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &byte_batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for counted vi substitute bells.
///
/// In byte-oriented mode GNU rings once when a count exceeds the characters
/// that can be deleted, even though some were removed; UTF-8 mode stays
/// silent for the same forms. An empty line rings once in both modes.
#[test]
fn bash_and_sushline_byte_oriented_vi_subst_count_bell() {
    let rc = "set editing-mode vi\n";
    let cases = [
        ("abc", "sZZ\x1b", "abZZZ", 0),
        ("abc", "2sZZ\x1b", "abZZZ", 0),
        ("abc", "3sZZ\x1b", "abZZZ", 0),
        ("abc", "4sZZ\x1b", "abZZZ", 0),
        ("abc", "0sZZ\x1b", "ZZZbc", 0),
        ("abc def", "0sZZ\x1b", "ZZZbc def", 0),
        ("abc def", "sZZ\x1b", "abc deZZZ", 0),
        ("abc def", "2sZZ\x1b", "abc deZZZ", 0),
        ("abc def", "3sZZ\x1b", "abc deZZZ", 0),
        ("abc def", "7sZZ\x1b", "abc deZZZ", 0),
        ("abc def", "0lsZZ\x1b", "aZZZc def", 0),
        ("abc def", "0l2sZZ\x1b", "aZZZ def", 0),
        ("", "sZZ\x1b", "ZZZ", 1),
        ("", "2sZZ\x1b", "ZZZ", 1),
        ("", "0sZZ\x1b", "ZZZ", 1),
        ("é", "sZZ\x1b", "ZZZ", 0),
        ("é", "2sZZ\x1b", "ZZZ", 0),
        ("é", "3sZZ\x1b", "ZZZ", 0),
        ("aé", "sZZ\x1b", "aZZZ", 0),
        ("aé", "2sZZ\x1b", "aZZZ", 0),
        ("aé", "3sZZ\x1b", "aZZZ", 0),
        ("日本", "sZZ\x1b", "日ZZZ", 0),
        ("日本", "2sZZ\x1b", "日ZZZ", 0),
        ("日本", "3sZZ\x1b", "日ZZZ", 0),
    ];
    let contexts = cases
        .iter()
        .enumerate()
        .map(|(index, _)| format!("char_row_{}", index + 1))
        .collect::<Vec<_>>();
    let batched = cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context,
                keys: format!("{line}\x1b{motion}iZ\r").into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        rc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let byte_cases: [(&str, &str, &[u8], usize); 24] = [
        ("abc", "sZZ\x1b", b"abZZZ", 0),
        ("abc", "2sZZ\x1b", b"abZZZ", 1),
        ("abc", "3sZZ\x1b", b"abZZZ", 1),
        ("abc", "4sZZ\x1b", b"abZZZ", 1),
        ("abc", "0sZZ\x1b", b"ZZZbc", 0),
        ("abc def", "0sZZ\x1b", b"ZZZbc def", 0),
        ("abc def", "sZZ\x1b", b"abc deZZZ", 0),
        ("abc def", "2sZZ\x1b", b"abc deZZZ", 1),
        ("abc def", "3sZZ\x1b", b"abc deZZZ", 1),
        ("abc def", "7sZZ\x1b", b"abc deZZZ", 1),
        ("abc def", "0lsZZ\x1b", b"aZZZc def", 0),
        ("abc def", "0l2sZZ\x1b", b"aZZZ def", 0),
        ("", "sZZ\x1b", b"ZZZ", 1),
        ("", "2sZZ\x1b", b"ZZZ", 1),
        ("", "0sZZ\x1b", b"ZZZ", 1),
        ("é", "sZZ\x1b", b"\xc3ZZZ", 0),
        ("é", "2sZZ\x1b", b"\xc3ZZZ", 1),
        ("é", "3sZZ\x1b", b"\xc3ZZZ", 1),
        ("aé", "sZZ\x1b", b"a\xc3ZZZ", 0),
        ("aé", "2sZZ\x1b", b"a\xc3ZZZ", 1),
        ("aé", "3sZZ\x1b", b"a\xc3ZZZ", 1),
        ("日本", "sZZ\x1b", b"\xe6\x97\xa5\xe6\x9cZZZ", 0),
        ("日本", "2sZZ\x1b", b"\xe6\x97\xa5\xe6\x9cZZZ", 1),
        ("日本", "3sZZ\x1b", b"\xe6\x97\xa5\xe6\x9cZZZ", 1),
    ];
    let byte_contexts = byte_cases
        .iter()
        .enumerate()
        .map(|(index, _)| format!("byte_row_{}", index + 1))
        .collect::<Vec<_>>();
    let mut byte_batched = byte_cases
        .iter()
        .zip(&byte_contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context,
                keys: format!("{line}\x1b{motion}iZ\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();

    // An unmet bytewise count rings, but the deleted bytes must still be
    // available to `p`; an empty ring would ring on the paste as well.
    let paste_cases = [
        ("unmet_paste", "abcde\x1b010sX\x1bp\r", "Xabcde", 1),
        (
            "unmet_paste_twice",
            "abcde\x1b010sX\x1bpp\r",
            "Xabcdeabcde",
            1,
        ),
        ("met_paste_control", "abcde\x1b05sX\x1bp\r", "Xabcde", 0),
    ];
    for (context, keys, expected, bells) in paste_cases {
        byte_batched.push(BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        });
    }
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &byte_batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for the default vi `v` boundary.
///
/// GNU invokes the external editor on a temporary file holding the current
/// line; hookless Sushline only rings. The deterministic editor logs the
/// bytes it was handed and replaces them with `:`, so the fixture checks the
/// application boundary without adding a launcher to the library.
#[cfg(unix)]
#[test]
fn bash_and_sushline_vi_default_v_application_boundary() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("editor.sh");
    let log = dir.path().join("seen");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\ncat \"$1\" > \"{}\"\nprintf ':' > \"$1\"\n",
            log.display()
        ),
    )
    .expect("write editor");
    let mut perms = fs::metadata(&script)
        .expect("editor metadata")
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).expect("editor chmod");
    let editor = script.to_string_lossy().to_string();
    let env = [("VISUAL", editor.as_str()), ("EDITOR", editor.as_str())];
    let keys = b"abc\x1b0v\r";
    let inputrc = "set editing-mode vi\n";

    let bash = run_bash_readline_with_inputrc_file_and_env(keys, inputrc, &env);
    assert_eq!(accepted_line(&bash), Some(String::new()), "{bash}");
    assert_eq!(bell_count(&bash), 0, "{bash}");
    assert_eq!(
        fs::read_to_string(&log).expect("editor log"),
        "abc\n",
        "GNU should hand the current line to the editor"
    );

    let sushline = run_sushline_harness_with_inputrc_and_env(keys, inputrc, &env);
    assert_eq!(
        accepted_line(&sushline),
        Some("abc".to_owned()),
        "{sushline}"
    );
    assert_eq!(bell_count(&sushline), 1, "{sushline}");
}

/// Paired GNU 5.3 / Readline 8.3 pin for vi `f`/`F`/`t`/`T` counts, repeated
/// searches, and the direction alternation of `;` and `,`.
#[test]
fn bash_and_sushline_vi_char_search_counts_and_repeats() {
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("f", "abcabcabc\x1b0fcx\r", "ababcabc", 0),
        ("f_two", "abcabcabc\x1b02fcx\r", "abcababc", 0),
        ("f_three", "abcabcabc\x1b03fcx\r", "abcabcab", 0),
        ("f_short_count", "abcabcabc\x1b04fax\r", "abcabcbc", 1),
        ("F", "abcabcabc\x1b$Fcx\r", "abcababc", 0),
        ("F_two", "abcabcabc\x1b$2Fcx\r", "ababcabc", 0),
        ("F_short_count", "abcabcabc\x1b$3Fcx\r", "ababcabc", 1),
        ("t", "abcabcabc\x1b0tcx\r", "acabcabc", 0),
        ("t_two", "abcabcabc\x1b02tcx\r", "abcacabc", 0),
        ("t_three", "abcabcabc\x1b03tcx\r", "abcabcac", 0),
        ("t_short_count", "abcabcabc\x1b04tcx\r", "abcabcac", 1),
        ("T", "abcabcabc\x1b$Tcx\r", "abcabcbc", 0),
        ("T_two", "abcabcabc\x1b$2Tcx\r", "abcbcabc", 0),
        ("T_short_count", "abcabcabc\x1b$3Tcx\r", "abcbcabc", 1),
        ("f_semi", "abcabc\x1b0fa;x\r", "abcbc", 1),
        ("f_comma", "abcabc\x1b0fc,x\r", "ababc", 1),
        ("f_two_semis", "abcabcabc\x1b0fa2;x\r", "abcabcbc", 1),
        ("f_two_commas", "abcabcabc\x1b0fc2,x\r", "ababcabc", 1),
        ("t_semi", "abcabc\x1b0tax;x\r", "abbc", 1),
        ("t_semi_again", "abcabcabc\x1b0ta;x\r", "ababcabc", 0),
        ("t_semi_comma", "abcabc\x1b0tc;,iX\r", "aXbcabc", 1),
        ("t_two_semis", "abcabcabcabc\x1b0ta2;x\r", "abcababcabc", 0),
        ("t_two_semis_short", "abcabcabc\x1b0ta2;x\r", "abcababc", 0),
        (
            "t_three_semis",
            "abcabcabcabc\x1b0ta3;x\r",
            "abcabcababc",
            0,
        ),
        (
            "t_four_semis",
            "abcabcabcabcabc\x1b0ta4;x\r",
            "abcabcabcababc",
            0,
        ),
        (
            "t_counted_search_semi",
            "abcabcabc\x1b02ta;x\r",
            "abcababc",
            0,
        ),
        ("t_two_commas", "abcabcabcabc\x1b$ta2,x\r", "abcabcacabc", 1),
        ("T_two_semis", "abcabcabcabc\x1b$Ta2;x\r", "abcabcacabc", 0),
        (
            "f_two_semis_long",
            "abcabcabcabc\x1b0fa2;x\r",
            "abcabcabcbc",
            0,
        ),
        ("t_comma", "abcabc\x1b0tc,x\r", "acabc", 1),
        ("T_semi", "abcabc\x1b$Tax;x\r", "abca", 0),
        ("T_comma", "abcabc\x1b$Tcx,x\r", "abcc", 0),
        ("semi_no_search", "abc\x1b0;x\r", "bc", 0),
        ("comma_no_search", "abc\x1b0,x\r", "bc", 0),
        ("failed_f_then_semi", "abcabc\x1b0fq;x\r", "bcabc", 2),
        ("failed_f_then_comma", "abcqab\x1b$fq,x\r", "abcab", 1),
        ("failed_f_then_two_commas", "abcqab\x1b$fq,,x\r", "abcab", 2),
        ("failed_t_then_comma", "abcqab\x1b$tq,x\r", "abcqb", 1),
        ("counted_f_dot_replay", "abcabc\x1b02fax\x1b.\r", "abcc", 1),
        ("plain_f_dot_replay", "abcabc\x1b0fax\x1b.\r", "abcc", 0),
        ("delete_with_f", "abcabc\x1b0dfax\r", "c", 0),
        ("change_with_t", "abcabc\x1b0dtax\r", "bc", 0),
        ("yank_with_f_then_put", "abcabc\x1b0yfap\r", "aabcabcabc", 0),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

/// Paired GNU 5.3 / Readline 8.3 pin for character search over multibyte
/// characters and over byte-oriented lines with one-byte targets.
#[test]
fn bash_and_sushline_vi_char_search_multibyte_and_byte_modes() {
    let utf8_rc = "set editing-mode vi";
    let batched = [
        (
            "f_multibyte",
            "a\u{e9}b\u{e9}c\x1b0f\u{e9}x\r",
            "ab\u{e9}c",
            0,
        ),
        (
            "t_multibyte",
            "a\u{e9}b\u{e9}c\x1b0t\u{e9}x\r",
            "\u{e9}b\u{e9}c",
            0,
        ),
        (
            "f_count_multibyte",
            "a\u{e9}b\u{e9}c\u{e9}d\x1b02f\u{e9}x\r",
            "a\u{e9}bc\u{e9}d",
            0,
        ),
        (
            "t_first_multibyte",
            "\u{e9}a\u{e9}a\x1b0taiZ\r",
            "Z\u{e9}a\u{e9}a",
            0,
        ),
        (
            "t_first_x_multibyte",
            "\u{e9}a\u{e9}a\x1b0tax\r",
            "a\u{e9}a",
            0,
        ),
        (
            "t_semi_multibyte",
            "\u{e9}a\u{e9}a\x1b0ta;iZ\r",
            "Z\u{e9}a\u{e9}a",
            0,
        ),
        (
            "t_two_multibyte",
            "\u{e9}a\u{e9}a\x1b02ta iZ\r",
            "\u{e9}a\u{e9}Za",
            0,
        ),
        (
            "t_two_semis_multibyte",
            "\u{e9}a\u{e9}a\u{e9}a\x1b0ta2;iZ\r",
            "\u{e9}aZ\u{e9}a\u{e9}a",
            0,
        ),
        (
            "T_target_multibyte",
            "a\u{e9}a\u{e9}\x1b$T\u{e9} iZ\r",
            "a\u{e9}aZ\u{e9}",
            0,
        ),
        (
            "T_target_insert_multibyte",
            "a\u{e9}a\u{e9}\x1b$T\u{e9}iZ\r",
            "a\u{e9}Za\u{e9}",
            0,
        ),
        (
            "T_target_delete_multibyte",
            "a\u{e9}a\u{e9}\x1b$T\u{e9}x\r",
            "a\u{e9}\u{e9}",
            0,
        ),
        (
            "change_with_t_multibyte",
            "\u{e9}a\u{e9}a\x1b0dt\u{e9}\r",
            "\u{e9}a",
            0,
        ),
    ]
    .into_iter()
    .map(|(context, keys, expected, bells)| BatchedEditingCase {
        context,
        keys: keys.as_bytes().to_vec(),
        expected: expected.as_bytes(),
        expected_bells: Some(bells),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        utf8_rc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );

    // In byte-oriented mode a multibyte search target contributes only its
    // first raw byte; the remaining bytes are redispatched as input.
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let batched = [
        (
            "byte_f_ascii",
            "a\u{e9}bc\u{e9}d\x1b0fcx\r",
            &b"a\xc3\xa9b\xc3\xa9d"[..],
            0,
        ),
        (
            "byte_F_ascii",
            "a\u{e9}bc\u{e9}d\x1b$Fcx\r",
            &b"a\xc3\xa9b\xc3\xa9d"[..],
            0,
        ),
    ]
    .into_iter()
    .map(|(context, keys, expected, bells)| BatchedEditingCase {
        context,
        keys: keys.as_bytes().to_vec(),
        expected,
        expected_bells: Some(bells),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented multibyte search keys.
///
/// Readline consumes only the first raw byte of a multibyte search target;
/// the remaining bytes reach vi command mode as unbound keys and ring.
#[test]
fn bash_and_sushline_vi_char_search_byte_oriented_multibyte_keys() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let kanji = "日".as_bytes();
    let cases = [
        (
            "f_e_accent",
            [b"abc\x1b0f".as_slice(), e, b"X\r"].concat(),
            &b"abc"[..],
            3,
        ),
        (
            "f_kanji",
            [b"abc\x1b0f".as_slice(), kanji, b"X\r"].concat(),
            &b"abc"[..],
            4,
        ),
        (
            "F_e_accent",
            [b"abc\x1b$".as_slice(), e, b"\x1b0F", e, b"x\r"].concat(),
            &b"bc"[..],
            4,
        ),
        (
            "t_e_accent",
            [b"abc\x1b0t".as_slice(), e, b"x\r"].concat(),
            &b"bc"[..],
            2,
        ),
        (
            "T_e_accent",
            [b"abc\x1b$T".as_slice(), e, b"x\r"].concat(),
            &b"ab"[..],
            2,
        ),
        // A raw byte target finds that byte inside an otherwise valid scalar.
        (
            "f_first_raw_byte",
            [b"a".as_slice(), e, b"b\x1b0f", &[0xc3], b"x\r"].concat(),
            &b"a\xa9b"[..],
            0,
        ),
        (
            "f_second_raw_byte",
            [b"a".as_slice(), e, b"b\x1b0f", &[0xa9], b"x\r"].concat(),
            &b"a\xc3b"[..],
            0,
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys,
            expected,
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented multibyte input in
/// command-key paths other than character search. Numeric arguments, an
/// unbound quote prefix, quoted insert, incremental search, named commands
/// and macro prefixes already consume multibyte input byte by byte.
#[test]
fn bash_and_sushline_byte_oriented_command_key_boundary() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let kanji = "日".as_bytes();
    let cases: Vec<(&str, Vec<u8>, &[u8], usize)> = vec![
        (
            "count_then_e",
            [b"abc\x1b03".as_slice(), e, b"x\r"].concat(),
            &b"bc"[..],
            2,
        ),
        (
            "count_then_kanji",
            [b"abc\x1b03".as_slice(), kanji, b"x\r"].concat(),
            &b"bc"[..],
            3,
        ),
        (
            "plain_e_then_x",
            [b"abc\x1b0".as_slice(), e, b"x\r"].concat(),
            &b"bc"[..],
            2,
        ),
        (
            "unbound_quote_then_e",
            [b"abc\x1b\"".as_slice(), e, b"x\r"].concat(),
            &b"ab"[..],
            3,
        ),
        (
            "quoted_insert_e",
            [b"ab\x16".as_slice(), e, b"cd\r"].concat(),
            &b"ab\xc3\xa9cd"[..],
            0,
        ),
        (
            "quoted_insert_kanji",
            [b"ab\x16".as_slice(), kanji, b"cd\r"].concat(),
            &b"ab\xe6\x97\xa5cd"[..],
            0,
        ),
        (
            "isearch_e",
            [b"abc\x12".as_slice(), e, b"\r"].concat(),
            &b"abc\xc3\xa9"[..],
            0,
        ),
        (
            "named_command_e",
            [b"abc\x1bX".as_slice(), e, b"\r"].concat(),
            &b"ac"[..],
            2,
        ),
        (
            "minus_e",
            [b"abc\x1b0-".as_slice(), e, b"x\r"].concat(),
            &b"bc"[..],
            2,
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys,
            expected,
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);

    let macro_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n",
        "\"\\C-x\\303\": \"ZZ\"\n",
        "\"\\303\\251\": \"YY\"\n",
        "\"\\C-xe\": \"QQ\"\n"
    );
    let batched = [
        (
            "macro_prefix_first_byte",
            [b"ab\x1b0\x18".as_slice(), e, b"x\r"].concat(),
            &b"b"[..],
            3,
        ),
        (
            "macro_full_e",
            [b"ab\x1b0".as_slice(), e, b"x\r"].concat(),
            &b"b"[..],
            2,
        ),
        ("macro_ctrl_x_e", b"ab\x1b0\x18ex\r".to_vec(), &b"a"[..], 1),
    ]
    .into_iter()
    .map(|(context, keys, expected, bells)| BatchedEditingCase {
        context,
        keys,
        expected,
        expected_bells: Some(bells),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), macro_rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented edits after a search
/// lands on an interior byte of a multibyte scalar.
///
/// `x`, `r`, dot replay and undo already matched; `s` had to delete one raw
/// byte per count rather than the whole scalar at that point.
#[test]
fn bash_and_sushline_byte_oriented_search_edit_undo() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let c3 = [0xc3u8];
    let a9 = [0xa9u8];
    let batched = [
        (
            "x_dot",
            [b"a".as_slice(), e, b"b\x1b0f", &c3, b"x.\r"].concat(),
            &b"ab"[..],
            0,
        ),
        (
            "x_undo",
            [b"a".as_slice(), e, b"b\x1b0f", &c3, b"xu\r"].concat(),
            &b"a\xc3\xa9b"[..],
            0,
        ),
        (
            "x_dot_undo",
            [b"a".as_slice(), e, b"b\x1b0f", &c3, b"x.u\r"].concat(),
            &b"a\xa9b"[..],
            0,
        ),
        (
            "s_change",
            [b"a".as_slice(), e, b"b\x1b0f", &c3, b"sZ\x1b\r"].concat(),
            &b"aZ\xa9b"[..],
            0,
        ),
        (
            "s_dot",
            [b"a".as_slice(), e, b"b\x1b0f", &c3, b"sZ\x1b.\r"].concat(),
            &b"aZ\xa9b"[..],
            0,
        ),
        (
            "r_replace",
            [b"a".as_slice(), e, b"b\x1b0f", &a9, b"rA\r"].concat(),
            &b"a\xc3Ab"[..],
            0,
        ),
        (
            "s_lead_register_put",
            [b"a".as_slice(), e, b"b\x1b0f\xc3sZ\x1bp\r"].concat(),
            &b"a\x5a\xc3\xa9b"[..],
            0,
        ),
        (
            "s_lead_register_put_before",
            [b"a".as_slice(), e, b"b\x1b0f\xc3sZ\x1bP\r"].concat(),
            &b"a\xc3\x5a\xa9b"[..],
            0,
        ),
        (
            "s_continuation_register_put",
            [b"a".as_slice(), e, b"b\x1b0f\xa9sZ\x1bp\r"].concat(),
            &b"a\xc3\x5a\xa9b"[..],
            0,
        ),
        (
            "s_ascii_register_put",
            b"abc\x1b0fbsZ\x1bp\r".to_vec(),
            &b"a\x5abc"[..],
            0,
        ),
        (
            "t_x",
            [b"a".as_slice(), e, b"b\x1b0t", &c3, b"x\r"].concat(),
            &b"\xc3\xa9b"[..],
            0,
        ),
        (
            "count2_x",
            [b"ab".as_slice(), e, b"b\x1b02f", &c3, b"x\r"].concat(),
            &b"ab\xa9b"[..],
            1,
        ),
        (
            "x_undo_redo",
            [b"a".as_slice(), e, b"b\x1b0f", &c3, b"xu\x12\r"].concat(),
            &b"a\xc3\xa9b"[..],
            0,
        ),
    ]
    .into_iter()
    .map(|(context, keys, expected, bells)| BatchedEditingCase {
        context,
        keys,
        expected,
        expected_bells: Some(bells),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Bytewise operators after a raw-byte search agree for character, word and
/// to-end deletions, yanks and puts. The change-word and change-case paths
/// are measured separately because their endpoints are not the same here.
#[test]
fn bash_and_sushline_byte_oriented_operators_after_raw_byte_search() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let c3 = [0xc3u8];
    let prefix = || [b"a".as_slice(), e, b"b \x1b0f", &c3].concat();
    let continuation_prefix = || [b"a".as_slice(), e, b"b \x1b0f\xa9"].concat();
    let batched = [
        (
            "count_delete_to_end_at_lead",
            [prefix().as_slice(), b"2D\r"].concat(),
            &b"a"[..],
        ),
        (
            "count_change_to_end_at_lead",
            [prefix().as_slice(), b"2CZ\x1b\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "count_yank_put_at_lead",
            [prefix().as_slice(), b"2Y$p\r"].concat(),
            &b"a\xc3\xa9b \xc3\xa9b "[..],
        ),
        (
            "count_substitute_to_end_at_lead",
            [prefix().as_slice(), b"2SZ\x1b\r"].concat(),
            &b"Z"[..],
        ),
        (
            "count_delete_to_end_at_continuation",
            [continuation_prefix().as_slice(), b"2D\r"].concat(),
            &b"a\xc3"[..],
        ),
        (
            "count_change_to_end_at_continuation",
            [continuation_prefix().as_slice(), b"2CZ\x1b\r"].concat(),
            &b"a\xc3Z"[..],
        ),
        (
            "count_yank_put_at_continuation",
            [continuation_prefix().as_slice(), b"2Y$p\r"].concat(),
            &b"a\xc3\xa9b \xa9b "[..],
        ),
        (
            "count_substitute_to_end_at_continuation",
            [continuation_prefix().as_slice(), b"2SZ\x1b\r"].concat(),
            &b"Z"[..],
        ),
        (
            "change",
            [prefix().as_slice(), b"cZ\x1b\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
        (
            "change_count",
            [prefix().as_slice(), b"2cZ\x1b\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
        (
            "change_word_count",
            [prefix().as_slice(), b"c2wZ\x1b\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "delete",
            [prefix().as_slice(), b"dl\r"].concat(),
            &b"a\xa9b "[..],
        ),
        (
            "delete_count",
            [prefix().as_slice(), b"2dl\r"].concat(),
            &b"ab "[..],
        ),
        (
            "delete_word",
            [prefix().as_slice(), b"dw\r"].concat(),
            &b"ab "[..],
        ),
        (
            "delete_end",
            [prefix().as_slice(), b"d$\r"].concat(),
            &b"a"[..],
        ),
        (
            "yank_put",
            [prefix().as_slice(), b"ylp\r"].concat(),
            &b"a\xc3\xc3\xa9b "[..],
        ),
        (
            "yank_word_put",
            [prefix().as_slice(), b"ywp\r"].concat(),
            &b"a\xc3\xc3\xa9\xa9b "[..],
        ),
        (
            "change_to_end",
            [prefix().as_slice(), b"CZ\x1b\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "delete_to_end",
            [prefix().as_slice(), b"D\r"].concat(),
            &b"a"[..],
        ),
    ]
    .into_iter()
    .map(|(context, keys, expected)| BatchedEditingCase {
        context,
        keys,
        expected,
        expected_bells: Some(0),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Byte-oriented `~` skips an uncased byte when another byte follows, even
/// inside a multibyte scalar; only an uncased final byte rings. The marker
/// distinguishes a silent skip from a bell with point left in place.
#[test]
fn bash_and_sushline_byte_oriented_change_case_skips_uncased_bytes() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let cases = [
        ("colon", b"a:b\x1b0f:~iZ\r".to_vec(), &b"a:Zb"[..], 0),
        ("colon_count", b"a:b\x1b0f:2~iZ\r".to_vec(), &b"a:ZB"[..], 0),
        (
            "colon_count_from_end",
            b"a:b\x1b2~iZ\r".to_vec(),
            &b"a:Zb"[..],
            0,
        ),
        ("cased", b"aZb\x1b0fZ~iQ\r".to_vec(), &b"azQb"[..], 0),
        (
            "lead",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xc3u8], b"~iZ\r"].concat(),
            &b"a\xc3Z\xa9:b"[..],
            0,
        ),
        (
            "continuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xa9u8], b"~iZ\r"].concat(),
            &b"a\xc3\xa9Z:b"[..],
            0,
        ),
        (
            "final_byte",
            [e, b"\x1b~iZ\r"].concat(),
            &b"\xc3Z\xa9"[..],
            1,
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.clone(),
            expected,
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Byte-oriented `cw` and `ce` classify raw bytes: high bytes are
/// punctuation, so a scalar next to an ASCII word is changed separately and
/// a point inside it changes only the rest of that byte run. Counted `c2w`
/// keeps the same bytewise class boundaries.
#[test]
fn bash_and_sushline_byte_oriented_change_word_endpoints() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let batched = [
        (
            "scalar_next_to_word",
            [b"a".as_slice(), e, b"b \x1b0f", &[0xc3u8], b"cwZ\x1b\r"].concat(),
            &b"aZb "[..],
        ),
        (
            "one_space",
            [b"a".as_slice(), e, b" b \x1b0f", &[0xc3u8], b"cwZ\x1b\r"].concat(),
            &b"aZ b "[..],
        ),
        (
            "two_spaces",
            [b"a".as_slice(), e, b"  b \x1b0f", &[0xc3u8], b"cwZ\x1b\r"].concat(),
            &b"aZ  b "[..],
        ),
        (
            "scalar_next_to_punctuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xc3u8], b"cwZ\x1b\r"].concat(),
            &b"aZb"[..],
        ),
        (
            "continuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xa9u8], b"cwZ\x1b\r"].concat(),
            &b"a\xc3Zb"[..],
        ),
        (
            "before_scalar",
            [b"a".as_slice(), e, b"b \x1b0cwZ\x1b\r"].concat(),
            &b"Z\xc3\xa9b "[..],
        ),
        (
            "count_next_to_word",
            [b"a".as_slice(), e, b"b \x1b0f", &[0xc3u8], b"c2wZ\x1b\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "count_next_to_punctuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xc3u8], b"c2wZ\x1b\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "count_next_to_longer_word",
            [b"a".as_slice(), e, b"bc d\x1b0f", &[0xc3u8], b"c2wZ\x1b\r"].concat(),
            &b"aZ d"[..],
        ),
        (
            "count_from_continuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xa9u8], b"c2wZ\x1b\r"].concat(),
            &b"a\xc3Z"[..],
        ),
        (
            "ascii_punctuation",
            b"a:b c\x1b0f:cwZ\x1b\r".to_vec(),
            &b"aZb c"[..],
        ),
        (
            "ascii_word",
            b"abc def\x1b0cwZ\x1b\r".to_vec(),
            &b"Z def"[..],
        ),
        (
            "change_end_next_to_word",
            [b"a".as_slice(), e, b"b \x1b0f", &[0xc3u8], b"ceZ\x1b\r"].concat(),
            &b"aZb "[..],
        ),
        (
            "change_end_next_to_punctuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xc3u8], b"ceZ\x1b\r"].concat(),
            &b"aZb"[..],
        ),
        (
            "change_end_from_continuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xa9u8], b"ceZ\x1b\r"].concat(),
            &b"a\xc3Zb"[..],
        ),
    ]
    .into_iter()
    .map(|(context, keys, expected)| BatchedEditingCase {
        context,
        keys,
        expected,
        expected_bells: Some(0),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Undo, redo and dot replay keep the raw-byte ranges changed by bytewise
/// change-word commands, including a point on an interior byte of a scalar.
#[test]
fn bash_and_sushline_byte_oriented_change_word_undo_redo() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let c3 = [0xc3u8];
    let a9 = [0xa9u8];
    let search = |tail: &[u8], key: &[u8]| [b"a".as_slice(), e, tail, b"\x1b0f", key].concat();
    let cases = [
        (
            "cw_undo",
            [search(b"b ", &c3).as_slice(), b"cwZ\x1bu\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
        (
            "cw_dot",
            [search(b"b ", &c3).as_slice(), b"cwZ\x1b.\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "cw_redo",
            [search(b"b ", &c3).as_slice(), b"cwZ\x1bu\x12\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
        (
            "c2w_undo",
            [search(b"b ", &c3).as_slice(), b"c2wZ\x1bu\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
        (
            "c2w_dot",
            [search(b"b ", &c3).as_slice(), b"c2wZ\x1b.\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "ce_undo",
            [search(b"b ", &c3).as_slice(), b"ceZ\x1bu\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
        (
            "ce_dot",
            [search(b"b ", &c3).as_slice(), b"ceZ\x1b.\r"].concat(),
            &b"aZ "[..],
        ),
        (
            "continuation_undo",
            [search(b":b", &a9).as_slice(), b"cwZ\x1bu\r"].concat(),
            &b"a\xc3\xa9:b"[..],
        ),
        (
            "continuation_dot",
            [search(b":b", &a9).as_slice(), b"cwZ\x1b.\r"].concat(),
            &b"a\xc3Z"[..],
        ),
        (
            "before_scalar_undo",
            [b"a".as_slice(), e, b"b \x1b0cwZ\x1bu\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys,
            expected,
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Vi character-search motions used with operators keep raw-byte ranges in
/// byte-oriented mode. A count that cannot be met reaches the last match,
/// rings once and still lets the pending operator act on that point.
#[test]
fn bash_and_sushline_byte_oriented_operator_char_search() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let c3 = [0xc3u8];
    let a9 = [0xa9u8];
    let one = || [b"a".as_slice(), e, b"bc:d"].concat();
    let two = || [b"a".as_slice(), e, b"bc:d:e"].concat();
    let batched = [
        (
            "cf_lead",
            [one().as_slice(), b"\x1b0f", &c3, b"cf:Z\x1b\r"].concat(),
            &b"aZd"[..],
            0,
        ),
        (
            "df_lead",
            [one().as_slice(), b"\x1b0f", &c3, b"df:\r"].concat(),
            &b"ad"[..],
            0,
        ),
        (
            "yf_lead_put",
            [one().as_slice(), b"\x1b0f", &c3, b"yf:p\r"].concat(),
            &b"a\xc3\xc3\xa9bc:\xa9bc:d"[..],
            0,
        ),
        (
            "ct_lead",
            [one().as_slice(), b"\x1b0f", &c3, b"ct:Z\x1b\r"].concat(),
            &b"aZ:d"[..],
            0,
        ),
        (
            "dt_lead",
            [one().as_slice(), b"\x1b0f", &c3, b"dt:\r"].concat(),
            &b"a:d"[..],
            0,
        ),
        (
            "yt_lead_put",
            [one().as_slice(), b"\x1b0f", &c3, b"yt:p\r"].concat(),
            &b"a\xc3\xc3\xa9bc\xa9bc:d"[..],
            0,
        ),
        (
            "cf_cont",
            [one().as_slice(), b"\x1b0f", &a9, b"cf:Z\x1b\r"].concat(),
            &b"a\xc3Zd"[..],
            0,
        ),
        (
            "df_cont",
            [one().as_slice(), b"\x1b0f", &a9, b"df:\r"].concat(),
            &b"a\xc3d"[..],
            0,
        ),
        (
            "ct_cont",
            [one().as_slice(), b"\x1b0f", &a9, b"ct:Z\x1b\r"].concat(),
            &b"a\xc3Z:d"[..],
            0,
        ),
        (
            "cf_ascii",
            [one().as_slice(), b"\x1b0cf:Z\x1b\r"].concat(),
            &b"Zd"[..],
            0,
        ),
        (
            "df_ascii",
            [one().as_slice(), b"\x1b0df:\r"].concat(),
            &b"d"[..],
            0,
        ),
        (
            "df_raw_byte",
            [one().as_slice(), b"\x1b0df", &a9, b"\r"].concat(),
            &b"bc:d"[..],
            0,
        ),
        (
            "backward_search",
            [one().as_slice(), b"\x1b$f", &c3, b"dFa\r"].concat(),
            &b"d"[..],
            1,
        ),
        (
            "two_c2f",
            [two().as_slice(), b"\x1b0f", &c3, b"c2f:Z\x1b\r"].concat(),
            &b"aZe"[..],
            0,
        ),
        (
            "two_d2f",
            [two().as_slice(), b"\x1b0f", &c3, b"d2f:\r"].concat(),
            &b"ae"[..],
            0,
        ),
        (
            "one_c2f",
            [one().as_slice(), b"\x1b0f", &c3, b"c2f:Z\x1b\r"].concat(),
            &b"aZd"[..],
            1,
        ),
        (
            "one_d2f",
            [one().as_slice(), b"\x1b0f", &c3, b"d2f:\r"].concat(),
            &b"ad"[..],
            1,
        ),
        (
            "one_y2f_put",
            [one().as_slice(), b"\x1b0f", &c3, b"y2f:p\r"].concat(),
            &b"a\xc3\xc3\xa9bc:\xa9bc:d"[..],
            1,
        ),
        (
            "one_d2t",
            [one().as_slice(), b"\x1b0f", &c3, b"d2t:\r"].concat(),
            &b"a:d"[..],
            1,
        ),
        (
            "one_f2_plain",
            [one().as_slice(), b"\x1b0f", &c3, b"2f:x\r"].concat(),
            &b"a\xc3\xa9bcd"[..],
            1,
        ),
    ]
    .into_iter()
    .map(|(context, keys, expected, bells)| BatchedEditingCase {
        context,
        keys,
        expected,
        expected_bells: Some(bells),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// GNU rings once for a failed vi character search and again when a pending
/// operator loses its motion. A short count that reaches the last match only
/// rings once and still applies the operator. These cases hold in both
/// character and byte-oriented modes.
#[test]
fn bash_and_sushline_vi_failed_operator_search_rings_twice() {
    let plain = "set editing-mode vi\n";
    let byte = concat!("set editing-mode vi\n", "set byte-oriented on\n");
    let env = [("LC_ALL", "C")];
    for (mode, rc) in [("plain", plain), ("byte", byte)] {
        for (desc, keys, expected, bells) in [
            ("plain_search", b"abc\x1b0f:\r".to_vec(), Some("abc"), 1),
            ("delete", b"abc\x1b0df:\r".to_vec(), Some("abc"), 2),
            ("change", b"abc\x1b0cf:Z\r".to_vec(), Some("abc"), 3),
            ("till_delete", b"abc\x1b0dt:\r".to_vec(), Some("abc"), 2),
            ("till_yank", b"abc\x1b0yt:p\r".to_vec(), Some("abc"), 3),
            ("short_count", b"abc\x1b0d2fb\r".to_vec(), Some("c"), 1),
            ("repeat_delete", b"abc\x1b0fbd;\r".to_vec(), Some("abc"), 2),
            ("repeat_comma", b"abc\x1b0fbd,\r".to_vec(), Some("abc"), 2),
            (
                "delete_esc_target",
                b"abc def\x1b0df\x1b\r".to_vec(),
                Some("abc def"),
                2,
            ),
            (
                "delete_control_target",
                b"abc def\x1b0df\x01\r".to_vec(),
                Some("abc def"),
                2,
            ),
            (
                "change_esc_target",
                b"abc def\x1b0cf\x1b\r".to_vec(),
                Some("abc def"),
                2,
            ),
            (
                "yank_control_target",
                b"abc def\x1b0yf\x01\r".to_vec(),
                Some("abc def"),
                2,
            ),
            (
                "no_operator_esc_target",
                b"abc def\x1b0f\x1b\r".to_vec(),
                Some("abc def"),
                1,
            ),
            (
                "no_operator_control_target",
                b"abc def\x1b0f\x01\r".to_vec(),
                Some("abc def"),
                1,
            ),
        ] {
            let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, &env);
            let sush = run_sushline_harness_with_inputrc_and_env(&keys, rc, &env);
            assert_eq!(
                accepted_line(&bash),
                expected.map(str::to_owned),
                "{mode} {desc}: {bash}"
            );
            assert_eq!(bell_count(&bash), bells, "{mode} {desc}: {bash}");
            assert_eq!(
                accepted_line(&sush),
                accepted_line(&bash),
                "{mode} {desc}: bash={bash}\nsushline={sush}"
            );
            assert_eq!(
                bell_count(&sush),
                bell_count(&bash),
                "{mode} {desc}: bash={bash}\nsushline={sush}"
            );
        }
    }

    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let mut keys = b"\xc3\xa9a\x1b0f".to_vec();
    keys.push(0xc3);
    keys.extend(b"df:p\r");
    let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, &env);
    let sush = run_sushline_harness_with_inputrc_and_env(&keys, rc, &env);
    assert_eq!(accepted_line(&bash), Some("\u{e9}a".to_owned()), "{bash}");
    assert_eq!(bell_count(&bash), 4, "{bash}");
    assert_eq!(
        accepted_line(&sush),
        accepted_line(&bash),
        "bash={bash}\nsushline={sush}"
    );
    assert_eq!(
        bell_count(&sush),
        bell_count(&bash),
        "bash={bash}\nsushline={sush}"
    );
}

/// Byte-oriented deletes leave point on the deleted raw byte, so a following
/// `p` inserts there and `i` inserts before it. These cases match GNU.
#[test]
fn bash_and_sushline_byte_oriented_put_after_delete_points() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let a9 = [0xa9u8];
    let cases: [(&str, Vec<u8>, &[u8], usize); 6] = [
        ("x_lead_put", [e, b"a\x1b0xp\r"].concat(), b"\xa9\xc3a", 0),
        (
            "x_lead_put_insert",
            [e, b"a\x1b0xpiZ\r"].concat(),
            b"\xa9Z\xc3a",
            0,
        ),
        (
            "x_cont_put",
            [e, b"a\x1b0f", &a9, b"xp\r"].concat(),
            b"\xc3a\xa9",
            0,
        ),
        ("X_lead_put", [e, b"a\x1b0Xp\r"].concat(), b"\xc3\xa9a", 2),
        ("s_lead_put", [e, b"a\x1b0spZ\r"].concat(), b"pZ\xa9a", 0),
        ("x_lead_dot", [e, b"a\x1b0x.\r"].concat(), b"a", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.clone(),
            expected,
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    // `X` at column zero leaves the put register empty only in a fresh read.
    let split = batched
        .iter()
        .position(|case| case.context == "X_lead_put")
        .expect("X_lead_put case present");
    let (early, late) = batched.split_at(split);
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, rc, &env, early);
    assert_batched_editing_cases(cwd, rc, &env, late);
}

/// A `b`/`h`/arrow motion that cannot move rings once and leaves the line
/// unchanged; empty-line `$` and `x` are silent. A motion that does reach a
/// byte applies the operator normally, even at the last character.
#[test]
fn bash_and_sushline_vi_blocked_operator_motions() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C")];
    for (desc, keys, expected, bells) in [
        (
            "backward_word_at_start",
            b"abc\x1b0db\r".to_vec(),
            Some("abc"),
            1,
        ),
        (
            "backward_char_at_start",
            b"abc\x1b0dh\r".to_vec(),
            Some("abc"),
            1,
        ),
        (
            "forward_char_at_end",
            b"abc\x1bdl\r".to_vec(),
            Some("ab"),
            0,
        ),
        ("end_at_end", b"abc\x1bd$\r".to_vec(), Some("ab"), 0),
        (
            "beginning_at_start",
            b"abc\x1b0d0\r".to_vec(),
            Some("abc"),
            0,
        ),
        (
            "backward_word_after_move",
            b"abc\x1b0hdb\r".to_vec(),
            Some("abc"),
            2,
        ),
        (
            "left_arrow_at_start",
            b"abc\x1b0d\x1b[D\r".to_vec(),
            Some("abc"),
            1,
        ),
        (
            "right_arrow_at_end",
            b"abc\x1bd\x1b[C\r".to_vec(),
            Some("abc"),
            1,
        ),
        ("empty_backward_word", b"\x1bdb\r".to_vec(), Some(""), 1),
        ("empty_backward_char", b"\x1bdh\r".to_vec(), Some(""), 1),
        ("empty_end", b"\x1bd$\r".to_vec(), Some(""), 0),
        ("empty_delete_char", b"\x1bdx\r".to_vec(), Some(""), 0),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, &env);
        let sush = run_sushline_harness_with_inputrc_and_env(&keys, rc, &env);
        assert_eq!(
            accepted_line(&bash),
            expected.map(str::to_owned),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_line(&sush),
            accepted_line(&bash),
            "{desc}: bash={bash}\nsushline={sush}"
        );
        assert_eq!(
            bell_count(&sush),
            bell_count(&bash),
            "{desc}: bash={bash}\nsushline={sush}"
        );
    }
}

/// Vi replace mode (`R`) overwrites one raw byte per printable key when byte
/// motion is in effect, so replacing the lead or continuation byte of a
/// multibyte scalar leaves the other byte intact. Control and single-byte
/// quoted keys are inserted, while a quoted multibyte key inserts its lead
/// byte and overwrites raw bytes with its continuation bytes, as in GNU.
#[test]
fn bash_and_sushline_byte_oriented_vi_overwrite_mode() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let a = "\u{3042}".as_bytes();
    let c3 = [0xc3u8];
    let a9 = [0xa9u8];
    let mut contexts = Vec::new();
    let mut rows = Vec::new();
    for (label, start, cases) in [
        (
            "lead",
            &c3[..],
            vec![
                ("printable", b"RZ\x1b\r".to_vec(), &b"Z\xa9bc:d"[..], 1),
                ("two_printable", b"RZY\x1b\r".to_vec(), &b"ZYbc:d"[..], 1),
                ("counted", b"3RZ\x1b\r".to_vec(), &b"Z\xa9bc:d"[..], 1),
                (
                    "control",
                    b"R\x01\x1b\r".to_vec(),
                    &b"\x01\xc3\xa9bc:d"[..],
                    1,
                ),
                (
                    "multibyte_replacement",
                    [b"R".as_slice(), e, b"\x1b\r"].concat(),
                    &b"\xc3\xa9bc:d"[..],
                    1,
                ),
                (
                    "quoted_control",
                    b"R\x16\x01\x1b\r".to_vec(),
                    &b"\x01\xc3\xa9bc:d"[..],
                    1,
                ),
                (
                    "quoted_printable",
                    b"R\x16Z\x1b\r".to_vec(),
                    &b"Z\xc3\xa9bc:d"[..],
                    1,
                ),
                (
                    "quoted_multibyte",
                    [b"R\x16".as_slice(), e, b"\x1b\r"].concat(),
                    &b"\xc3\xa9\xa9bc:d"[..],
                    1,
                ),
                (
                    "quoted_three_byte",
                    [b"R\x16".as_slice(), a, b"\x1b\r"].concat(),
                    &b"\xe3\x81\x82bc:d"[..],
                    1,
                ),
            ],
        ),
        (
            "cont",
            &a9[..],
            vec![
                ("printable", b"RZ\x1b\r".to_vec(), &b"\xc3Zbc:d"[..], 0),
                ("two_printable", b"RZY\x1b\r".to_vec(), &b"\xc3ZYc:d"[..], 0),
                ("counted", b"3RZ\x1b\r".to_vec(), &b"\xc3Zbc:d"[..], 0),
                (
                    "control",
                    b"R\x01\x1b\r".to_vec(),
                    &b"\xc3\x01\xa9bc:d"[..],
                    0,
                ),
                (
                    "multibyte_replacement",
                    [b"R".as_slice(), e, b"\x1b\r"].concat(),
                    &b"\xc3\xc3\xa9c:d"[..],
                    0,
                ),
                (
                    "quoted_control",
                    b"R\x16\x01\x1b\r".to_vec(),
                    &b"\xc3\x01\xa9bc:d"[..],
                    0,
                ),
                (
                    "quoted_printable",
                    b"R\x16Z\x1b\r".to_vec(),
                    &b"\xc3Z\xa9bc:d"[..],
                    0,
                ),
                (
                    "quoted_multibyte",
                    [b"R\x16".as_slice(), e, b"\x1b\r"].concat(),
                    &b"\xc3\xc3\xa9bc:d"[..],
                    0,
                ),
                (
                    "quoted_three_byte",
                    [b"R\x16".as_slice(), a, b"\x1b\r"].concat(),
                    &b"\xc3\xe3\x81\x82c:d"[..],
                    0,
                ),
            ],
        ),
    ] {
        for (desc, tail, expected, bells) in cases {
            let mut keys = [e, b"bc:d\x1b0f".as_slice()].concat();
            keys.extend_from_slice(start);
            keys.extend(tail);
            contexts.push(format!("{label} {desc}"));
            rows.push((keys, expected, bells));
        }
    }
    let batched = contexts
        .iter()
        .zip(rows)
        .map(|(context, (keys, expected, bells))| BatchedEditingCase {
            context,
            keys,
            expected,
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Dot after an operator whose motion spanned no text repeats that motion,
/// not the change from before it. A ringing motion (`b`, `h`) rings again and
/// a silent one (`0`) stays silent; the line is unchanged either way. An
/// operator cancelled by an unbound key keeps GNU's blank-appending redo.
#[test]
fn bash_and_sushline_vi_redo_after_blocked_motion() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C")];
    for (desc, keys, expected, bells) in [
        ("backward_word", b"abc\x1b0db.\r".to_vec(), "abc", 2),
        ("backward_char", b"abc\x1b0dh.\r".to_vec(), "abc", 2),
        ("beginning_of_line", b"abc\x1b0d0.\r".to_vec(), "abc", 0),
        (
            "repeated_backward_word",
            b"abc\x1b0db..\r".to_vec(),
            "abc",
            3,
        ),
        (
            "repeated_backward_char",
            b"abc\x1b0dh..\r".to_vec(),
            "abc",
            3,
        ),
        ("empty_backward_word", b"\x1bdb.\r".to_vec(), "", 2),
        ("empty_backward_char", b"\x1bdh.\r".to_vec(), "", 2),
        ("cancelled_operator", b"abc\x1b0dq.\r".to_vec(), "abc ", 1),
        ("following_motion", b"abc\x1b0dbl\r".to_vec(), "abc", 1),
        ("following_delete", b"abc\x1b0dbx\r".to_vec(), "bc", 1),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, &env);
        let sush = run_sushline_harness_with_inputrc_and_env(&keys, rc, &env);
        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_owned()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_line(&sush),
            accepted_line(&bash),
            "{desc}: bash={bash}\nsushline={sush}"
        );
        assert_eq!(
            bell_count(&sush),
            bell_count(&bash),
            "{desc}: bash={bash}\nsushline={sush}"
        );
    }
}

/// In bytewise vi replace mode a raw high replacement key overwrites the
/// single raw byte at point, just like an ASCII key. The accepted bytes keep
/// the byte that was not overwritten, whether that is the continuation byte
/// after replacing the lead or the lead byte after replacing the continuation.
#[test]
fn bash_and_sushline_byte_oriented_vi_raw_replacement_keys() {
    let rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let mut contexts = Vec::new();
    let mut rows = Vec::new();
    for (label, start, cases) in [
        (
            "lead",
            0xc3u8,
            vec![
                ("lead_byte", 0xc3u8, b"\xc3\xa9bc:d" as &[u8], 1),
                ("continuation_byte", 0xa9u8, b"\xa9\xa9bc:d" as &[u8], 1),
                ("other_lead", 0xe3u8, b"\xe3\xa9bc:d", 1),
                ("invalid_byte", 0xffu8, b"\xff\xa9bc:d", 1),
                ("ascii", b'Z', b"Z\xa9bc:d", 1),
            ],
        ),
        (
            "continuation",
            0xa9u8,
            vec![
                ("lead_byte", 0xc3u8, b"\xc3\xc3bc:d", 0),
                ("continuation_byte", 0xa9u8, b"\xc3\xa9bc:d", 0),
                ("other_lead", 0xe3u8, b"\xc3\xe3bc:d", 0),
                ("invalid_byte", 0xffu8, b"\xc3\xffbc:d", 0),
                ("ascii", b'Z', b"\xc3Zbc:d", 0),
            ],
        ),
    ] {
        for (desc, key, expected, bells) in cases {
            let mut keys = [e, b"bc:d\x1b0f".as_slice()].concat();
            keys.extend([start, b'R', key, 0x1b, b'\r']);
            contexts.push(format!("{label} {desc}"));
            rows.push((keys, expected, bells));
        }
    }
    let batched = contexts
        .iter()
        .zip(rows)
        .map(|(context, (keys, expected, bells))| BatchedEditingCase {
            context,
            keys,
            expected,
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Backspace inside vi replace mode restores the byte that was overwritten
/// and steps back, instead of inserting a space. At the start of the replace
/// region it rings and leaves the line alone. The same rule holds for raw
/// bytes of a multibyte character in bytewise mode and for whole characters
/// in UTF-8 mode.
#[test]
fn bash_and_sushline_vi_overstrike_backspace_restores_overwritten_bytes() {
    let bytewise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let charwise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n"
    );
    let c = [("LC_ALL", "C")];
    let utf8 = [("LC_ALL", "C.UTF-8")];
    let e = "\u{e9}".as_bytes();
    for (desc, keys, expected, bells, rc, env) in [
        (
            "ascii_start",
            b"abcdef\x1b0fZRXY\x7f\x1b\r".to_vec(),
            "Xbcdef",
            1,
            bytewise_rc,
            &c[..],
        ),
        (
            "ascii_middle",
            b"abcdef\x1b0fcRXY\x7f\x1b\r".to_vec(),
            "abXdef",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "ascii_twice",
            b"abcdef\x1b0fcRXY\x7f\x7f\x1b\r".to_vec(),
            "abcdef",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "ascii_at_start_of_replace",
            b"abcdef\x1b0fcR\x7f\x1b\r".to_vec(),
            "abcdef",
            1,
            bytewise_rc,
            &c[..],
        ),
        (
            "ascii_ctrl_h",
            b"abcdef\x1b0fcRXY\x08Z\x1b\r".to_vec(),
            "abXZef",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "multibyte_lead",
            [e, b"bc:d\x1b0f".as_slice(), &[0xc3], b"RXY\x7f\x1b\r"].concat(),
            "X\u{fffd}bc:d",
            1,
            bytewise_rc,
            &c[..],
        ),
        (
            "multibyte_lead_twice",
            [e, b"bc:d\x1b0f".as_slice(), &[0xc3], b"RXY\x7f\x7f\x1b\r"].concat(),
            "\u{e9}bc:d",
            1,
            bytewise_rc,
            &c[..],
        ),
        (
            "multibyte_continuation",
            [e, b"bc:d\x1b0f".as_slice(), &[0xa9], b"RXY\x7fZ\x1b\r"].concat(),
            "\u{fffd}XZc:d",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "charwise_middle",
            b"abcdef\x1b0fcRXY\x7f\x1b\r".to_vec(),
            "abXdef",
            0,
            charwise_rc,
            &utf8[..],
        ),
        (
            "charwise_at_start_of_replace",
            b"abcdef\x1b0fcR\x7f\x1b\r".to_vec(),
            "abcdef",
            1,
            charwise_rc,
            &utf8[..],
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, env);
        let sushline = run_sushline_harness_with_inputrc_and_env(&keys, rc, env);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

/// An overwrite that writes the same raw byte leaves the bytes unchanged, but
/// GNU still records an undo entry: the following `u` is silent. Marking the
/// pending insert run as a no-op preserves one entry without splitting a later
/// real change into two.
#[test]
fn bash_and_sushline_byte_overwrite_identical_byte_undo() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    for (desc, target, tail, bells) in [
        ("lead", 0xc3u8, b"R\xc3\x1bu".as_slice(), 1),
        ("continuation", 0xa9u8, b"R\xa9\x1bu".as_slice(), 0),
        (
            "lead_paste",
            0xc3u8,
            b"R\x1b[200~\xc3\x1b[201~\x1bu".as_slice(),
            1,
        ),
        (
            "continuation_paste",
            0xa9u8,
            b"R\x1b[200~\xa9\x1b[201~\x1bu".as_slice(),
            0,
        ),
        ("different_byte", 0xc3u8, b"R\xe3\x1bu".as_slice(), 1),
        (
            "two_identical_bytes",
            0xc3u8,
            b"R\xc3\xc3\x1bu".as_slice(),
            1,
        ),
    ] {
        let mut keys = [e, b"bc:d\x1b0f".as_slice()].concat();
        keys.extend_from_slice(&[target]);
        keys.extend_from_slice(tail);
        keys.extend_from_slice(b"\r");
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(&keys, rc, &env);
        assert_bash_sushline_line_and_bells(desc, "\u{e9}bc:d", bells, &bash, &sushline);
    }

    let utf8 = [("LC_ALL", "C.UTF-8")];
    for (desc, tail, bells) in [
        ("identical_multibyte", b"R\xc3\xa9\x1bu".as_slice(), 0),
        ("different_multibyte", b"R\xc3\xa8\x1bu".as_slice(), 0),
        ("no_replacement", b"\x1bu".as_slice(), 1),
    ] {
        let mut keys = [e, b"bc:d\x1b0".as_slice()].concat();
        keys.extend_from_slice(tail);
        keys.extend_from_slice(b"\r");
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, &utf8);
        let sushline = run_sushline_harness_with_inputrc_and_env(&keys, rc, &utf8);
        assert_bash_sushline_line_and_bells(desc, "\u{e9}bc:d", bells, &bash, &sushline);
    }
}

/// Backspace in vi replace mode undoes the last typed unit, not an offset into
/// the line as it stood when `R` began. Appended bytes are deleted silently,
/// and a replacement that changes byte length is removed in full before the
/// original bytes are restored; another backspace then rings. In bytewise mode
/// each raw byte of a multibyte key is its own replace step.
#[test]
fn bash_and_sushline_vi_overstrike_backspace_tracks_typed_units() {
    let bytewise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let charwise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n"
    );
    let c = [("LC_ALL", "C")];
    let utf8 = [("LC_ALL", "C.UTF-8")];
    let euro = "\u{20ac}".as_bytes();
    for (desc, keys, expected, bells, rc, env) in [
        (
            "appended",
            b"abc\x1bRX Y\x7f\x1b\r".to_vec(),
            "abX ",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "appended_twice",
            b"abc\x1bRXY\x7f\x7f\x1b\r".to_vec(),
            "abc",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "ctrl_h",
            b"abc\x1bRXY\x08\x1b\r".to_vec(),
            "abX",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "wide_char",
            [b"abc\x1b0fbR".as_slice(), euro, b"\x7f\x1b\r"].concat(),
            "abc",
            0,
            charwise_rc,
            &utf8[..],
        ),
        (
            "wide_char_twice",
            [b"abc\x1b0fbR".as_slice(), euro, b"\x7f\x7f\x1b\r"].concat(),
            "abc",
            1,
            charwise_rc,
            &utf8[..],
        ),
        (
            "wide_char_then_insert",
            [b"abc\x1b0fbR".as_slice(), euro, b"\x7fX\x1b\r"].concat(),
            "aXc",
            0,
            charwise_rc,
            &utf8[..],
        ),
        (
            "bytewise_wide_char",
            [b"abc\x1b0fbR".as_slice(), euro, b"\x7f\x1b\r"].concat(),
            "a\u{fffd}",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "bytewise_wide_char_twice",
            [b"abc\x1b0fbR".as_slice(), euro, b"\x7f\x7f\x1b\r"].concat(),
            "a\u{fffd}c",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "combining_mark",
            "e\u{301}x\x1b0RX\x7f\x1b\r".as_bytes().to_vec(),
            "e\u{301}x",
            0,
            charwise_rc,
            &utf8[..],
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, env);
        let sushline = run_sushline_harness_with_inputrc_and_env(&keys, rc, env);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

/// CSI and SS3 arrows do not move the point inside vi replace mode. GNU
/// dispatches the ESC immediately as vi-movement-mode, so the following `[`
/// or `O` is an unbound command-mode key and the final letter runs as a vi
/// command (`D`, `C`, `A` or `B`). The replace-mode ESC also steps back onto
/// the last replaced character before command mode begins.
#[test]
fn bash_and_sushline_vi_replace_mode_arrow_sequences_end_replace_mode() {
    let charwise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n"
    );
    let bytewise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C.UTF-8")];
    for (desc, keys, expected, bells, rc) in [
        (
            "csi_left",
            b"abc\x1bRXY\x1b[DZ\x1b\r".as_slice(),
            "abX",
            2,
            charwise_rc,
        ),
        (
            "csi_right",
            b"abc\x1bRXY\x1b[CZ\x1b\r".as_slice(),
            "abXZ",
            1,
            charwise_rc,
        ),
        (
            "csi_up",
            b"abc\x1bRXY\x1b[AZ\x1b\r".as_slice(),
            "abXYZ",
            1,
            charwise_rc,
        ),
        (
            "csi_down",
            b"abc\x1bRXY\x1b[BZ\x1b\r".as_slice(),
            "abXY",
            2,
            charwise_rc,
        ),
        (
            "ss3_left",
            b"abc\x1bRXY\x1bODZ\x1b\r".as_slice(),
            "abX",
            2,
            charwise_rc,
        ),
        (
            "after_one_replacement",
            b"abc\x1bRX\x1b[DZ\x1b\r".as_slice(),
            "ab",
            2,
            charwise_rc,
        ),
        (
            "immediately_after_r",
            b"abc\x1bR\x1b[DZ\x1b\r".as_slice(),
            "a",
            2,
            charwise_rc,
        ),
        (
            "two_csi_lefts",
            b"abc\x1bRXY\x1b[D\x1b[DZ\x1b\r".as_slice(),
            "abX",
            2,
            charwise_rc,
        ),
        (
            "bytewise_csi_left",
            b"abc\x1bRXY\x1b[DZ\x1b\r".as_slice(),
            "abX",
            2,
            bytewise_rc,
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(keys, rc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(keys, rc, &env);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

/// Control bytes and quoted single bytes typed in vi replace mode insert
/// without displacing the text at point. Backspace rings at the replace origin
/// while no printable step exists; after printable steps GNU removes the
/// trailing inserted bytes and restores overwritten bytes with its undo
/// grouping.
#[test]
fn bash_and_sushline_vi_replace_inserts_control_and_quoted_bytes() {
    let charwise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n"
    );
    let bytewise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C.UTF-8")];
    let euro = "\u{20ac}".as_bytes();
    let cases = [
        (
            "control",
            b"abc\x1b0R\x01\x1b\r".to_vec(),
            "\u{1}abc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "control_backspace",
            b"abc\x1b0R\x01\x7f\x1b\r".to_vec(),
            "\u{1}abc".as_bytes(),
            1,
            charwise_rc,
        ),
        (
            "two_controls_backspace",
            b"abc\x1b0R\x01\x01\x7f\x1b\r".to_vec(),
            "\u{1}\u{1}abc".as_bytes(),
            1,
            charwise_rc,
        ),
        (
            "quoted",
            b"abc\x1b0R\x16X\x1b\r".to_vec(),
            "Xabc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "quoted_backspace",
            b"abc\x1b0R\x16X\x7f\x1b\r".to_vec(),
            "Xabc".as_bytes(),
            1,
            charwise_rc,
        ),
        (
            "quoted_then_printable_backspace",
            b"abc\x1b0R\x16XX\x7f\x1b\r".to_vec(),
            "Xabc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "control_then_printable_backspace",
            b"abc\x1b0R\x01X\x7f\x1b\r".to_vec(),
            "\u{1}abc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "combining_quoted_backspace",
            "e\u{301}x\x1b0R\x16X\x7f\x1b\r".as_bytes().to_vec(),
            "Xe\u{301}x".as_bytes(),
            1,
            charwise_rc,
        ),
        (
            "bytewise_control_backspace",
            b"abc\x1b0R\x01\x7f\x1b\r".to_vec(),
            "\u{1}abc".as_bytes(),
            1,
            bytewise_rc,
        ),
        (
            "bytewise_quoted_backspace",
            b"abc\x1b0R\x16X\x7f\x1b\r".to_vec(),
            "Xabc".as_bytes(),
            1,
            bytewise_rc,
        ),
        (
            "bytewise_quoted_high",
            [b"abc\x1b0R\x16\xc3\x7f\x1b\r".as_slice()].concat(),
            b"\xc3abc".as_slice(),
            1,
            bytewise_rc,
        ),
        (
            "bytewise_quoted_multibyte",
            [b"abc\x1b0R\x16".as_slice(), euro, b"\x7f\x1b\r"].concat(),
            b"\xe2\x82bc".as_slice(),
            0,
            bytewise_rc,
        ),
        (
            "one_printable_control_backspace",
            b"abc\x1b0RX\x01\x7f\x1b\r".to_vec(),
            "abc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "two_printable_control_backspace",
            b"abc\x1b0RXY\x01\x7f\x1b\r".to_vec(),
            "XYc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "two_printable_control_backspace_twice",
            b"abc\x1b0RXY\x01\x7f\x7f\x1b\r".to_vec(),
            "abc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "three_printable_control_backspace",
            b"abc\x1b0RXYZ\x01\x7f\x7f\x7f\x1b\r".to_vec(),
            "abc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "four_printable_control_backspace_once",
            b"abcdef\x1b0RWXYZ\x01\x7f\x1b\r".to_vec(),
            "WXYZef".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "four_printable_control_backspace_twice",
            b"abcdef\x1b0RWXYZ\x01\x7f\x7f\x1b\r".to_vec(),
            "WXYdef".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "four_printable_control_backspace_thrice",
            b"abcdef\x1b0RWXYZ\x01\x7f\x7f\x7f\x1b\r".to_vec(),
            "WXcdef".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "four_printable_control_backspace_four",
            b"abcdef\x1b0RWXYZ\x01\x7f\x7f\x7f\x7f\x1b\r".to_vec(),
            "abcdef".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "one_printable_quoted_backspace",
            b"abc\x1b0RX\x16Z\x7f\x1b\r".to_vec(),
            "abc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "two_printable_quoted_backspace",
            b"abc\x1b0RXY\x16Z\x7f\x1b\r".to_vec(),
            "XYc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "bytewise_two_printable_control_backspace",
            b"abc\x1b0RXY\x01\x7f\x1b\r".to_vec(),
            "XYc".as_bytes(),
            0,
            bytewise_rc,
        ),
        (
            "bytewise_two_printable_quoted_backspace",
            b"abc\x1b0RXY\x16Z\x7f\x1b\r".to_vec(),
            "XYc".as_bytes(),
            0,
            bytewise_rc,
        ),
    ];
    for inputrc in [charwise_rc, bytewise_rc] {
        let batch = cases
            .iter()
            .filter(|case| case.4 == inputrc)
            .map(|(context, keys, expected, bells, _)| BatchedEditingCase {
                context,
                keys: keys.clone(),
                expected,
                expected_bells: Some(*bells),
            })
            .collect::<Vec<_>>();
        let cwd = std::env::current_dir().expect("current directory");
        assert_batched_editing_cases(&cwd, inputrc, &env, &batch);
    }
}

/// At line end, a UTF-8 vi word motion must not stop between a base
/// character and its combining mark: the edit point stays before the whole
/// grapheme. Byte-oriented motion keeps its raw-byte endpoint.
#[test]
fn bash_and_sushline_vi_word_motion_final_combining_grapheme() {
    let charwise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n"
    );
    let bytewise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C.UTF-8")];
    let charwise_cases = [
        BatchedEditingCase {
            context: "w_insert",
            keys: "abe\u{301}\x1b0wiX\x1b\r".as_bytes().to_vec(),
            expected: "abXe\u{301}".as_bytes(),
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "bigword_insert",
            keys: "abe\u{301}\x1b0WiX\x1b\r".as_bytes().to_vec(),
            expected: "abXe\u{301}".as_bytes(),
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "w_delete_final_char",
            keys: "abe\u{301}\x1b0wx\x1b\r".as_bytes().to_vec(),
            expected: b"ab",
            expected_bells: Some(0),
        },
    ];
    let bytewise_cases = [BatchedEditingCase {
        context: "bytewise_w_insert",
        keys: "abe\u{301}\x1b0wiX\x1b\r".as_bytes().to_vec(),
        expected: "abeX\u{301}".as_bytes(),
        expected_bells: Some(0),
    }];

    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, charwise_rc, &env, &charwise_cases);
    assert_batched_editing_cases(cwd, bytewise_rc, &env, &bytewise_cases);
}

/// Paired GNU 5.3 / Readline 8.3 pin for the vi replace register: `r` makes
/// the displaced unit pasteable, a counted replace keeps only the last
/// displaced unit, and a register already filled by `x` is replaced before
/// a following `p` puts its new content.
#[test]
fn bash_and_sushline_vi_replace_updates_paste_register() {
    let charwise_rc = "set editing-mode vi";
    let charwise_cases = [
        ("put_before", "abc\x1b0raP\r", "aabc", 0),
        ("put_after", "abc\x1b0rap\r", "aabc", 0),
        ("counted_put_before", "abcd\x1b02raP\r", "abacd", 0),
        ("counted_put_after", "abcd\x1b02rap\r", "aabcd", 0),
        ("multibyte_put_before", "a\u{e9}b\x1b0rXP\r", "aX\u{e9}b", 0),
        (
            "multibyte_counted_put_before",
            "a\u{e9}b\u{e9}\x1b02rXP\r",
            "X\u{e9}Xb\u{e9}",
            0,
        ),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, keys, expected, bells) in charwise_cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        };
        if keys.is_ascii() {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, charwise_rc, &[], &ascii);
    assert_batched_editing_cases(cwd, charwise_rc, &[("LC_ALL", "C.UTF-8")], &utf8);

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let cases = [
        ("ascii_put_before", &b"abc\x1b0raP\r"[..], &b"aabc"[..], 0),
        (
            "counted_put_before",
            &b"abcd\x1b02raP\r"[..],
            &b"abacd"[..],
            0,
        ),
        (
            "counted_put_after",
            &b"abcd\x1b02rap\r"[..],
            &b"aabcd"[..],
            0,
        ),
        (
            "raw_continuation_put_before",
            b"a\xc3\xa9b\x1b0f\xa9rAp\r",
            b"\x61\xc3\x41\xa9\x62",
            0,
        ),
        (
            "x_seeds_register_then_replace_put",
            b"abcde\x1b0x02rQp\r",
            b"QQcde",
            0,
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected,
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for vi word motions and operators over
/// combining-mark and joined graphemes away from the line-end snap case.
#[test]
fn bash_and_sushline_vi_word_motion_combining_mark_graphemes() {
    let rc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("w_after_accent", "e\u{301} f\x1b0wiX\r", "e\u{301} Xf", 0),
        (
            "w_count_after_accent",
            "abe\u{301} z\x1b0w2iX\r",
            "abe\u{301} Xz",
            0,
        ),
        ("change_accent", "abe\u{301}\x1b0cwZ\r", "Z", 0),
        (
            "yank_accent",
            "abe\u{301} z\x1b0ywp\r",
            "aabe\u{301} be\u{301} z",
            0,
        ),
        ("delete_final_accent", "e\u{301}\x1b0dw\r", "", 0),
        (
            "w_after_hangul_jamo",
            "e\u{1160} f\x1b0wiX\r",
            "e\u{1160} Xf",
            0,
        ),
        ("w_after_zwj", "a\u{200d}b f\x1b0wiX\r", "a\u{200d}b Xf", 0),
        ("w_end_zwj", "a\u{200d}b\x1b0wiX\r", "a\u{200d}Xb", 0),
        ("x_end_zwj", "a\u{200d}b\x1b0wx\r", "a\u{200d}", 0),
        ("w_leading_zwj", "\u{200d}ab\x1b0wiX\r", "\u{200d}aXb", 0),
        (
            "w_end_double_zwj",
            "a\u{200d}\u{200d}b\x1b0wiX\r",
            "a\u{200d}\u{200d}Xb",
            0,
        ),
        ("w_end_trailing_zwj", "a\u{200d}\x1b0wiX\r", "Xa\u{200d}", 0),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), rc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), rc);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

/// Paired GNU 5.3 / Readline 8.3 pin for vi words that start with a grapheme
/// mark or joiner. The leading cluster is one vi word; `w` moves past it and
/// `cw` changes it, without stalling or panicking at byte 0.
#[test]
fn bash_and_sushline_vi_words_starting_with_grapheme_marks() {
    let rc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("mark_w", "\u{301}abc\x1b0wiX\r", "\u{301}aXbc", 0),
        ("mark_cw", "\u{301}abc\x1b0cwZ\r", "Zbc", 0),
        ("zwj_w", "\u{200d}abc\x1b0wiX\r", "\u{200d}aXbc", 0),
        ("zwj_cw", "\u{200d}abc\x1b0cwZ\r", "Zbc", 0),
        ("jamo_w", "\u{1160}abc\x1b0wiX\r", "\u{1160}aXbc", 0),
        ("jamo_cw", "\u{1160}abc\x1b0cwZ\r", "Zbc", 0),
        ("mark_counted_w", "\u{301}abc\x1b02wiX\r", "\u{301}abXc", 0),
        ("mark_2cw_a_b_c", "\u{301}a b c\x1b02cwZ\r", "Z c", 0),
        ("mark_3cw_a_b_c_d", "\u{301}a b c d\x1b03cwZ\r", "Z d", 0),
        ("mark_4cw", "\u{301}a b c d e\x1b04cwZ\r", "Z e", 0),
        ("mark_2cw_a_bc", "\u{301}a bc\x1b02cwZ\r", "Z", 0),
        ("zwj_2cw", "\u{200d}a b c\x1b02cwZ\r", "Z c", 0),
        ("jamo_2cw", "\u{1160}a b c\x1b02cwZ\r", "Z c", 0),
        ("mark_2cw_abc_def", "\u{301}abc def\x1b02cwZ\r", "Z def", 0),
        ("mark_only_cw", "\u{301}\x1b0cwZ\r", "Z", 0),
        ("zwj_only_cw", "\u{200d}\x1b0cwZ\r", "Z", 0),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), rc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), rc);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

/// Paired Bash 5.3 / Readline 8.3 pin for UTF-8 vi replace over a base with a
/// combining mark. The write, cursor advance and undo record must cover the
/// whole grapheme; hex acceptance markers reject invalid or lossy bytes.
#[test]
fn bash_and_sushline_vi_replace_combining_grapheme_exact_bytes() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("printable", "e\u{301}xy\x1b0RXY\r", "XYy", 0),
        (
            "grouped_backspace",
            "e\u{301}xy\x1b0RXY\x01\x7f\x7f\r",
            "e\u{301}xy",
            0,
        ),
        ("single", "e\u{301}xy\x1b0RX\r", "Xxy", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for `~` over grapheme clusters.
///
/// A cased scalar maps its whole GNU character, dropping trailing marks or a
/// joiner. A final uncased character rings.
#[test]
fn bash_and_sushline_vi_change_case_over_graphemes() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let pinned_glibc = host_glibc_is_236();
    let cases = [
        ("accent", "e\u{301}xy\x1b0~\r", "Exy", 0),
        ("accent_at_end", "e\u{301}\x1b0~\r", "E", 0),
        ("accent_twice", "e\u{301}\x1b02~\r", "e", 0),
        ("zwj", "a\u{200d}by\x1b0~\r", "Aby", 0),
        ("two_marks", "a\u{301}\u{301}b\x1b0~\r", "Ab", 0),
        ("accent_then_insert", "e\u{301}xy\x1b0~iX\r", "EXxy", 0),
        ("jamo_leading", "\u{1160}axy\x1b0~\r", "\u{1160}axy", 0),
        ("mark_leading", "\u{301}a\x1b0~\r", "\u{301}a", 0),
        ("jamo_final", "\u{1160}\x1b0~\r", "\u{1160}", 1),
        ("multichar_mapping", "ßx\x1b0~iX\r", "ßXx", 0),
        ("dotted_capital_i", "İx\x1b0~iX\r", "iXx", 0),
        ("identity_lower_mark", "ª\u{301}x\x1b0~iX\r", "ªXx", 0),
        ("lambda_final", "\u{19b}\x1b0~\r", "\u{19b}", 0),
        ("lambda_mark", "\u{19b}x\x1b0~iX\r", "\u{19b}Xx", 0),
        ("gamma_final", "\u{264}\x1b0~\r", "\u{264}", 0),
        ("gamma_mark", "\u{264}x\x1b0~iX\r", "\u{264}Xx", 0),
        ("kra_final", "\u{138}\x1b0~\r", "\u{138}", 0),
        ("kra_mark", "\u{138}\u{301}x\x1b0~iX\r", "\u{138}Xx", 0),
        ("curly_z_final", "\u{255}\x1b0~\r", "\u{255}", 0),
        ("curly_z_mark", "\u{255}\u{301}x\x1b0~iX\r", "\u{255}Xx", 0),
        ("glibc_uncased_final", "\u{10fc}\x1b0~\r", "\u{10fc}", 1),
        (
            "glibc_uncased_mark",
            "\u{10fc}\u{301}x\x1b0~iX\r",
            "\u{10fc}\u{301}Xx",
            0,
        ),
        ("modifier_capital_final", "\u{a7f2}\x1b0~\r", "\u{a7f2}", 1),
        (
            "modifier_capital_mark",
            "\u{a7f2}\u{301}x\x1b0~iX\r",
            "\u{a7f2}\u{301}Xx",
            0,
        ),
        ("multichar_lower_mark", "ß\u{301}x\x1b0~iX\r", "ßXx", 0),
        ("ligature_mark", "ﬀ\u{301}x\x1b0~iX\r", "ﬀXx", 0),
        ("dotted_capital_i_mark", "İ\u{301}x\x1b0~iX\r", "iXx", 0),
        ("greek_ypogegrammeni", "ᾀx\x1b0~iX\r", "ᾈXx", 0),
        ("greek_ypogegrammeni_mark", "ᾀ\u{301}x\x1b0~iX\r", "ᾈXx", 0),
        ("esc_leading_mark", "\u{301}a\x1biX\r", "\u{301}Xa", 0),
        ("esc_leading_jamo", "\u{1160}a\x1biX\r", "\u{1160}Xa", 0),
        ("change_leading_mark", "\u{301}a\x1b~iX\r", "\u{301}XA", 0),
        ("change_leading_jamo", "\u{1160}a\x1b~iX\r", "\u{1160}XA", 0),
        (
            "two_marks_final_insert",
            "\u{301}\u{301}a\x1b0~iZ\r",
            "\u{301}\u{301}Za",
            0,
        ),
        (
            "two_marks_only_insert",
            "\u{301}\u{301}\x1b0~iZ\r",
            "Z\u{301}\u{301}",
            1,
        ),
        (
            "two_marks_only_repeat",
            "\u{301}\u{301}\x1b0~0~\r",
            "\u{301}\u{301}",
            2,
        ),
        (
            "two_marks_final_delete",
            "\u{301}\u{301}a\x1b0~x\r",
            "\u{301}\u{301}",
            0,
        ),
        (
            "two_zwj_final_insert",
            "\u{200d}\u{200d}a\x1b0~iZ\r",
            "\u{200d}\u{200d}Za",
            0,
        ),
        (
            "skip_short_leading_jamo",
            "\u{1160}a\x1b0~iX\r",
            "\u{1160}Xa",
            0,
        ),
    ];
    let mut unpinned = Vec::new();
    let mut pinned = Vec::new();
    for (context, keys, expected, bells) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        };
        if matches!(
            context,
            "glibc_uncased_final"
                | "glibc_uncased_mark"
                | "modifier_capital_final"
                | "modifier_capital_mark"
        ) {
            pinned.push(case);
        } else {
            unpinned.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, rc, &env, &unpinned);
    if pinned_glibc {
        assert_batched_editing_cases(cwd, rc, &env, &pinned);
    } else {
        for case in pinned {
            assert_sushline_bytewise_editing_bytes(
                case.context,
                &case.keys,
                case.expected,
                case.expected_bells.expect("pinned bell count"),
                rc,
                &env,
            );
        }
    }
}

/// Paired GNU 5.3 / Readline 8.3 pin for command-mode `r` and `x` over
/// grapheme clusters where GNU and Unicode agree.
#[test]
fn bash_and_sushline_vi_character_operators_over_graphemes() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("r_accent", "e\u{301}xy\x1b0rZ\r", "Zxy", 0),
        ("r_zwj", "a\u{200d}by\x1b0rZ\r", "Zby", 0),
        ("r_multi_mark", "a\u{301}\u{301}b\x1b0rZ\r", "Zb", 0),
        ("r_counted", "e\u{301}xy\x1b02rZ\r", "ZZy", 0),
        ("r_at_end", "e\u{301}\x1b0rZ\r", "Z", 0),
        ("r_zwj_at_end", "a\u{200d}\x1b0rZ\r", "Z", 0),
        ("x_accent", "e\u{301}xy\x1b0x\r", "xy", 0),
        ("x_zwj", "a\u{200d}by\x1b0x\r", "by", 0),
        ("x_multi_mark", "a\u{301}\u{301}b\x1b0x\r", "b", 0),
        ("x_at_end", "e\u{301}\x1b0x\r", "", 0),
        ("x_zwj_at_end", "a\u{200d}\x1b0x\r", "", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// GNU includes a whitespace grapheme with trailing marks or a joiner in the
/// changed range of `cw`, while a plain space stays in place. The exact-byte
/// rows cover both the word-start and final-cluster forms.
#[test]
fn bash_and_sushline_vi_cw_whitespace_graphemes() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("whitespace_mark", "e \u{301}abc\x1b0cwZ\r", "Zabc", 0),
        ("whitespace_mark_single", "e \u{301}a\x1b0cwZ\r", "Za", 0),
        (
            "whitespace_two_spaces_mark",
            "e  \u{301}abc\x1b0cwZ\r",
            "Zabc",
            0,
        ),
        (
            "whitespace_mark_longer",
            "abc \u{301}def\x1b0cwZ\r",
            "Zdef",
            0,
        ),
        ("whitespace_joiner", "e \u{200d}abc\x1b0cwZ\r", "Zabc", 0),
        ("whitespace_mark_final", "e \u{301}\x1b0cwZ\r", "Z", 0),
        ("plain_space_control", "e abc\x1b0cwZ\r", "Z abc", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// GNU groups trailing marks and a base-following joiner with the word when
/// vi `e` scans, and rings when a following space motion is blocked at the
/// final character. Exact bytes pin both the point and the bell.
#[test]
fn bash_and_sushline_vi_end_word_grapheme_boundaries() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("mark_insert", "e\u{301}xy\x1b0eiX\r", "e\u{301}xXy", 0),
        (
            "mark_space_rings",
            "e\u{301}xy\x1b0e iX\r",
            "e\u{301}xXy",
            1,
        ),
        (
            "joiner_insert",
            "a\u{200d}bcd\x1b0eiX\r",
            "a\u{200d}bcXd",
            0,
        ),
        (
            "joiner_space_rings",
            "a\u{200d}bcd\x1b0e iX\r",
            "a\u{200d}bcXd",
            1,
        ),
        (
            "mark_before_space",
            "e\u{301} x y\x1b0eiX\r",
            "e\u{301} Xx y",
            0,
        ),
        (
            "two_marks_insert",
            "e\u{301}\u{301}xy\x1b0eiX\r",
            "e\u{301}\u{301}xXy",
            0,
        ),
        ("jamo_control", "\u{1160}ab\x1b0eiX\r", "\u{1160}aXb", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Vi end motions and backward word must treat trailing marks and joiners as
/// part of their word. A second `e`/`E` at the final character stays there,
/// and `b` from `$` returns to the first grapheme of the word.
#[test]
fn bash_and_sushline_vi_grapheme_word_motion_repeats() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("counted_e_mark", "e\u{301}xy\x1b2EiX\r", "e\u{301}xXy", 0),
        ("counted_E_mark", "e\u{301}xy\x1b0WEiX\r", "e\u{301}xXy", 0),
        (
            "counted_E_joiner",
            "a\u{200d}bcd\x1b2EiX\r",
            "a\u{200d}bcXd",
            0,
        ),
        ("counted_E_jamo", "\u{1160}ab\x1b2EiX\r", "\u{1160}aXb", 0),
        (
            "counted_E_before_space",
            "e\u{301} x y\x1b2EiX\r",
            "e\u{301} x Xy",
            0,
        ),
        (
            "counted_E_punctuation",
            "e\u{301}--x\x1b2EiX\r",
            "e\u{301}--Xx",
            0,
        ),
        ("backward_mark", "e\u{301}xy\x1b$biX\r", "Xe\u{301}xy", 0),
        (
            "backward_joiner",
            "a\u{200d}bcd\x1b$biX\r",
            "Xa\u{200d}bcd",
            0,
        ),
        (
            "backward_two_marks",
            "e\u{301}x\u{301}y\x1b$biX\r",
            "Xe\u{301}x\u{301}y",
            0,
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// An inclusive vi operator following a multibyte character search covers the
/// whole target character, including a combining mark that shares a grapheme
/// with its base. Exact bytes prevent accepting a truncated UTF-8 tail.
#[test]
fn bash_and_sushline_vi_char_search_operator_matches_whole_multibyte() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("delete_precomposed", "a\u{e9}b\x1b0df\u{e9}\r", "b", 0),
        ("change_precomposed", "a\u{e9}b\x1b0cf\u{e9}Z\r", "Zb", 0),
        (
            "yank_precomposed",
            "a\u{e9}b\x1b0yf\u{e9}p\r",
            "aa\u{e9}\u{e9}b",
            0,
        ),
        ("delete_combining", "e\u{301}x-y\x1b0df\u{301}\r", "x-y", 0),
        (
            "change_combining",
            "e\u{301}x-y\x1b0cf\u{301}Z\r",
            "Zx-y",
            0,
        ),
        (
            "delete_mid_combining",
            "e\u{301}x e\u{301}y\x1b0df\u{301}\r",
            "x e\u{301}y",
            0,
        ),
        (
            "counted_delete_precomposed",
            "x\u{e9}a\u{e9}b\x1b02df\u{e9}\r",
            "b",
            0,
        ),
        (
            "delete_second_combining",
            "a\u{301}b\u{301}c\x1b0df\u{301}\r",
            "b\u{301}c",
            0,
        ),
        (
            "backward_delete_precomposed",
            "a\u{e9}b\x1b$F\u{e9}x\r",
            "ab",
            0,
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Vi `e` invoked on the final character must leave point on that character,
/// not one position past it, including when the final grapheme carries marks
/// or a joiner. A following space motion still rings at the line edge.
#[test]
fn bash_and_sushline_vi_end_word_final_character_point() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("ascii", "abc\x1b0$eiX\r", "abXc", 0),
        ("final_mark", "ab\u{301}\x1b0$eiX\r", "aXb\u{301}", 0),
        ("final_joiner", "ab\u{200d}\x1b0$eiX\r", "aXb\u{200d}", 0),
        ("final_punctuation", "one--\x1b0$eiX\r", "one-X-", 0),
        ("ascii_space_rings", "abc\x1b0$e iX\r", "abXc", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// GNU's vi word commands classify only ASCII letters, digits and underscore
/// as word characters in these UTF-8 lines; precomposed non-ASCII letters
/// start a punctuation run. Exact bytes pin motions, operators and a yank/put.
#[test]
fn bash_and_sushline_vi_words_use_ascii_word_char_class() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("accented_motion", "a\u{e9}bc\x1b0wiX\r", "aX\u{e9}bc", 0),
        ("accented_delete", "a\u{e9}bc\x1b0dw\r", "\u{e9}bc", 0),
        ("accented_change", "a\u{e9}bc\x1b0cwZ\r", "Z\u{e9}bc", 0),
        ("accented_yank_put", "a\u{e9}bc\x1b0ywp\r", "aa\u{e9}bc", 0),
        ("leading_accented", "\u{e9}abc\x1b0wiX\r", "\u{e9}Xabc", 0),
        ("latin_capital", "a\u{c4}bc\x1b0wiX\r", "aX\u{c4}bc", 0),
        ("greek", "a\u{3b1}bc\x1b0wiX\r", "aX\u{3b1}bc", 0),
        ("cjk", "a\u{4e16}bc\x1b0wiX\r", "aX\u{4e16}bc", 0),
        ("underscore_control", "a_bc\x1b0wiX\r", "a_bXc", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// GNU vi end-word stops on the base that follows a leading mark, Jamo or
/// joiner run, including when that cluster ends the line. Exact bytes pin
/// both the point and the pending operator range.
#[test]
fn bash_and_sushline_vi_end_word_leading_grapheme_clusters() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("jamo", "\u{1160}a\x1b0EiX\r", "\u{1160}Xa", 0),
        ("mark", "\u{301}a\x1b0EiX\r", "\u{301}Xa", 0),
        ("joiner", "\u{200d}a\x1b0EiX\r", "\u{200d}Xa", 0),
        ("jamo_count", "\u{1160}a\x1b02EiX\r", "\u{1160}Xa", 0),
        ("mark_count", "\u{301}a\x1b02EiX\r", "\u{301}Xa", 0),
        ("joiner_count", "\u{200d}a\x1b02EiX\r", "\u{200d}Xa", 0),
        (
            "double_mark",
            "\u{301}\u{301}a\x1b0EiX\r",
            "\u{301}\u{301}Xa",
            0,
        ),
        ("mark_only", "\u{301}\x1b0EiX\r", "X\u{301}", 0),
        ("change", "\u{301}a\x1b0cEZ\r", "Z", 0),
        ("mark_space_e", "\u{301} \x1b0eiX\r", "\u{301}X ", 0),
        ("mark_space_E", "\u{301} \x1b0EiX\r", "\u{301}X ", 0),
        ("jamo_space_e", "\u{1160} \x1b0eiX\r", "\u{1160}X ", 0),
        ("joiner_space_E", "\u{200d} \x1b0EiX\r", "\u{200d}X ", 0),
        (
            "trailing_mark_e",
            "\u{301}a\u{301}\x1b0eiX\r",
            "\u{301}Xa\u{301}",
            0,
        ),
        (
            "trailing_mark_E",
            "\u{301}a\u{301}\x1b0EiX\r",
            "\u{301}Xa\u{301}",
            0,
        ),
        (
            "trailing_joiner_E",
            "\u{301}a\u{200d}\x1b0EiX\r",
            "\u{301}Xa\u{200d}",
            0,
        ),
        (
            "jamo_trailing_mark_E",
            "\u{1160}a\u{301}\x1b0EiX\r",
            "\u{1160}Xa\u{301}",
            0,
        ),
        (
            "double_trailing_mark_E",
            "\u{301}a\u{301}\u{301}\x1b0EiX\r",
            "\u{301}Xa\u{301}\u{301}",
            0,
        ),
        ("trailing_mark_change", "\u{301}a\u{301}\x1b0cEZ\r", "Z", 0),
        ("trailing_mark_delete", "\u{301}a\u{301}\x1b0dE\r", "", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// A remembered multibyte search target must only widen an operator whose
/// motion is that search (including its repeat), not a later ordinary motion.
#[test]
fn bash_and_sushline_vi_char_search_scopes_operator_adjustment() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        (
            "delete_after_search",
            "a\u{e9}bc d\x1b0f\u{e9}de\r",
            "a d",
            0,
        ),
        ("to_end_after_search", "a\u{e9}bc d\x1b0f\u{e9}d$\r", "a", 0),
        (
            "plain_end_after_search",
            "a\u{e9}bc d\x1b0f\u{e9}e\r",
            "a\u{e9}bc d",
            0,
        ),
        ("ascii_control", "abc d\x1b0fbde\r", "a d", 0),
        ("till_search", "\u{e9}a\u{e9}a\x1b0dt\u{e9}\r", "\u{e9}a", 0),
        ("repeat_delete", "a\u{e9}\u{e9}bc\x1b0f\u{e9}d;\r", "abc", 0),
        (
            "repeat_yank_put",
            "a\u{e9}\u{e9}bc\x1b0f\u{e9}y;p\r",
            "a\u{e9}\u{e9}\u{e9}\u{e9}bc",
            0,
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Emacs word commands keep GNU's Unicode word class in C.UTF-8, even though
/// vi word commands use the ASCII class. Exact bytes pin both directions,
/// kill and case conversion.
#[test]
fn bash_and_sushline_emacs_words_keep_unicode_classes() {
    let rc = "set output-meta on\nset convert-meta off\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("forward", "a\u{e9}b\x01\x1bfX\r", "a\u{e9}bX"),
        ("backward", "xx\u{e9}yy\x1bbX\r", "Xxx\u{e9}yy"),
        ("kill", "a\u{e9}b cd\x01\x1bd\r", " cd"),
        ("upcase", "a\u{e9}b cd\x01\x1bu\r", "A\u{c9}B cd"),
        ("downcase", "A\u{c9}B cd\x01\x1bl\r", "a\u{e9}b cd"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// In `LC_ALL=C` GNU's emacs word commands classify raw non-ASCII bytes as
/// punctuation, so a word stops at the first byte of a multibyte character.
/// The three cases mirror the C.UTF-8 control fixture above with exact bytes.
#[test]
fn bash_and_sushline_emacs_words_use_ascii_word_classes_in_c_locale() {
    let rc = "set output-meta on\nset convert-meta off\n";
    let env = [("LC_ALL", "C")];
    let cases = [
        (
            "forward",
            "a\u{e9}bc d\u{e9}fg\x01\x1bfX\r",
            "aX\u{e9}bc d\u{e9}fg",
        ),
        (
            "kill",
            "a\u{e9}bc d\u{e9}fg\x01\x1bd\r",
            "\u{e9}bc d\u{e9}fg",
        ),
        ("upcase", "a\u{e9}bc\x01\x1bu\r", "A\u{e9}bc"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Unlike GNU, character steps neither absorb the base after a leading mark
/// nor split a rendered cluster at an inclusive operator endpoint.
#[test]
fn sushline_vi_character_operations_follow_rendered_graphemes() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    for (desc, keys, expected, bells) in [
        ("delete_leading_mark", "\u{301}ab\x1b0x\r", "ab", 0),
        ("replace_leading_joiner", "\u{200d}ab\x1b0rZ\r", "Zab", 0),
        ("skip_leading_mark", "\u{301}ab\x1b0~iX\r", "\u{301}Xab", 0),
        ("final_jamo", "ab\u{1160}\x1b0$eiX\r", "abX\u{1160}", 0),
        ("yank_put", "\u{200d}a\x1b0yEp\r", "\u{200d}\u{200d}aa", 0),
        ("delete_mark_tail", "ab\u{301}\x1b0de\r", "", 0),
        ("delete_joiner_tail", "ab\u{200d}\x1b0de\r", "", 0),
        ("search_mark_tail", "ab\u{301}cd\x1b0dfb\r", "cd", 0),
    ] {
        assert_sushline_bytewise_editing_bytes(
            desc,
            keys.as_bytes(),
            expected.as_bytes(),
            bells,
            rc,
            &env,
        );
    }
}

#[test]
fn bash_and_sushline_bytewise_end_word_all_operators() {
    let rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e9 = b"\xc3\xa9";
    let a_e9_b = [b"a".as_slice(), e9, b"b"].concat();
    let e9_ab = [e9.as_slice(), b"ab"].concat();
    let cases = [
        (
            "plain_e_insert",
            a_e9_b.as_slice(),
            b"\x1b0eiX\r".as_slice(),
            [b"a\xc3".as_slice(), b"X", b"\xa9b"].concat(),
        ),
        (
            "plain_e_delete",
            a_e9_b.as_slice(),
            b"\x1b0de\r".as_slice(),
            b"b".to_vec(),
        ),
        (
            "plain_e_yank",
            a_e9_b.as_slice(),
            b"\x1b0yeP\r".as_slice(),
            [b"a".as_slice(), e9, b"a", e9, b"b"].concat(),
        ),
        (
            "leading_e_insert",
            e9_ab.as_slice(),
            b"\x1b0eiX\r".as_slice(),
            [b"\xc3".as_slice(), b"X", b"\xa9ab"].concat(),
        ),
        (
            "leading_e_delete",
            e9_ab.as_slice(),
            b"\x1b0de\r".as_slice(),
            b"ab".to_vec(),
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, line, keys_tail, expected)| {
            let mut keys = line.to_vec();
            keys.extend_from_slice(keys_tail);
            BatchedEditingCase {
                context,
                keys,
                expected: expected.as_slice(),
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

#[test]
fn bash_and_sushline_vi_yank_line_keeps_point_for_put() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let e9 = b"\xc3\xa9";
    let line = [b"a".as_slice(), e9, b"b"].concat();
    let oversized = b"abc".repeat(21);
    let multibyte_expected = [b"a".as_slice(), e9, b"ba", e9, b"b"].concat();
    let cases = [
        (
            "put_after_yank",
            b"abc".as_slice(),
            b"\x1byyp\r".as_slice(),
            b"abcabc".as_slice(),
        ),
        (
            "counted_put_after_yank",
            b"abc".as_slice(),
            b"\x1byy3p\r".as_slice(),
            b"abcabcabcabc".as_slice(),
        ),
        (
            "oversized_put_after_yank",
            b"abc".as_slice(),
            b"\x1byy20p\r".as_slice(),
            oversized.as_slice(),
        ),
        (
            "explicit_beginning_put",
            b"abcdef".as_slice(),
            b"\x1b0yy3p\r".as_slice(),
            b"aabcdefabcdefabcdefbcdef".as_slice(),
        ),
        (
            "multibyte_put_after_yank",
            line.as_slice(),
            b"\x1byyp\r".as_slice(),
            multibyte_expected.as_slice(),
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, initial, tail, expected)| {
            let mut keys = initial.to_vec();
            keys.extend_from_slice(tail);
            BatchedEditingCase {
                context,
                keys,
                expected,
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

#[test]
fn bash_and_sushline_vi_inclusive_operator_consumes_multibyte_endpoint() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let e9 = "\u{e9}".as_bytes();
    let shi = "\u{4e16}".as_bytes();
    let mark = "\u{301}".as_bytes();
    let mut dash_e9 = b"--".to_vec();
    dash_e9.extend_from_slice(e9);
    let mut dash_shi = b"--".to_vec();
    dash_shi.extend_from_slice(shi);
    let mut marked = b"ab".to_vec();
    marked.extend_from_slice(mark);
    let mut leading = mark.to_vec();
    leading.extend_from_slice(b"a");
    leading.extend_from_slice(mark);
    let yank_expected = [b"---".as_slice(), e9, b"-", e9].concat();
    let cases = [
        (
            "delete_e9",
            dash_e9.as_slice(),
            b"\x1b0de\r".as_slice(),
            b"".as_slice(),
        ),
        (
            "change_e9",
            dash_e9.as_slice(),
            b"\x1b0ceZ\r".as_slice(),
            b"Z".as_slice(),
        ),
        (
            "yank_e9",
            dash_e9.as_slice(),
            b"\x1b0yep\r".as_slice(),
            yank_expected.as_slice(),
        ),
        (
            "delete_shi",
            dash_shi.as_slice(),
            b"\x1b0de\r".as_slice(),
            b"".as_slice(),
        ),
        (
            "leading_cluster_dE",
            leading.as_slice(),
            b"\x1b0dE\r".as_slice(),
            b"".as_slice(),
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, initial, tail, expected)| {
            let mut keys = initial.to_vec();
            keys.extend_from_slice(tail);
            BatchedEditingCase {
                context,
                keys,
                expected,
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, rc, &env, &batched);

    // GNU leaves the combining mark behind, splitting the rendered grapheme.
    let mut keys = marked.clone();
    keys.extend_from_slice(b"\x1b0de\r");
    assert_sushline_bytewise_editing_bytes("whole_grapheme_endpoint", &keys, b"", 0, rc, &env);

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let byte_env = [("LC_ALL", "C.UTF-8")];
    let mut keys = dash_e9.clone();
    keys.extend_from_slice(b"\x1b0de\r");
    let byte_batched = [BatchedEditingCase {
        context: "bytewise_e9_endpoint",
        keys,
        expected: b"",
        expected_bells: Some(0),
    }];
    assert_batched_editing_cases(cwd, byte_rc, &byte_env, &byte_batched);
}

#[test]
fn bash_and_sushline_vi_identical_replace_keeps_undo_point() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        (
            "same_byte_replace_undo",
            b"xxbc\x1b0rxu\r".as_slice(),
            b"xxbc".as_slice(),
        ),
        (
            "same_byte_replace_undo_point",
            b"xxbc\x1b0rxuiX\r".as_slice(),
            b"xXxbc".as_slice(),
        ),
        (
            "dot_replace_undo",
            b"abcdef\x1b0rx.u\r".as_slice(),
            b"xbcdef".as_slice(),
        ),
        (
            "dot_replace_two_undos",
            b"abcdef\x1b0rx.uu\r".as_slice(),
            b"abcdef".as_slice(),
        ),
        (
            "dot_replace_two_undos_point",
            b"abcdef\x1b0rx.uuiX\r".as_slice(),
            b"aXbcdef".as_slice(),
        ),
        (
            "dot_replace_undo_then_dot",
            b"abcdef\x1b0rx..u.\r".as_slice(),
            b"xxcdef".as_slice(),
        ),
    ];
    let cwd = std::path::Path::new("/");
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected,
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(cwd, rc, &env, &batched);

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let byte_env = [("LC_ALL", "C")];
    let byte_cases = [
        (
            "byte_same_replace_undo",
            b"xxbc\x1b0rxu\r".as_slice(),
            b"xxbc".as_slice(),
        ),
        (
            "byte_dot_replace_undo",
            b"abcdef\x1b0rx.u\r".as_slice(),
            b"xbcdef".as_slice(),
        ),
    ];
    let byte_batched = byte_cases
        .into_iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected,
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(cwd, byte_rc, &byte_env, &byte_batched);
}

#[test]
fn bash_readline_and_sushline_vi_search_keeps_escape_in_query() {
    let rc = "set editing-mode vi\n";
    let history = ["a\u{1b}b"];
    let keys = b"\x1b/a\x1bb\r\r";
    let bash = run_bash_readline_with_inputrc_file_and_history(keys, rc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, rc, &history);

    assert_bash_sushline_line_and_bells(
        stringify!(bash_readline_and_sushline_vi_search_keeps_escape_in_query),
        "a\u{1b}b",
        0,
        &bash,
        &sushline,
    );
}

#[test]
fn bash_readline_and_sushline_vi_search_abort_bells() {
    let rc = "set editing-mode vi\n";
    let history = ["abc", "a\u{e9}", "zero"];
    for keys in [
        b"\x1b/a\x1b\r\r".as_slice(),
        b"\x1b/a\x07\r\r".as_slice(),
        b"\x1b/\x07\xc3\xa9\r\r".as_slice(),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, rc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, rc, &history);

        assert_eq!(
            accepted_line(&bash),
            Some(String::new()),
            "keys={keys:?}\n{bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bell_count(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bytewise_counted_vi_replace_undo_restores_first_character_point() {
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        (b"xxxx\x1b03rxuiX\r".as_slice(), b"xXxxx".as_slice()),
        (b"xxxx\x1b02rxuiX\r".as_slice(), b"xXxxx".as_slice()),
        (b"xxxx\x1b04rxuiX\r".as_slice(), b"xXxxx".as_slice()),
        (b"yxxx\x1b0l3rxuiX\r".as_slice(), b"yxXxx".as_slice()),
        (b"abcde\x1b03rXuiX\r".as_slice(), b"aXbcde".as_slice()),
        ("ééé\x1b02réuiX\r".as_bytes(), "éXéé".as_bytes()),
    ];
    let contexts = (0..cases.len())
        .map(|index| format!("counted vi replace undo point {index}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases.iter())
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context: context.as_str(),
            keys: (*keys).to_vec(),
            expected,
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi\n",
        &env,
        &batched,
    );
}

#[test]
fn vi_search_query_control_bytes_are_printable_not_raw_escapes() {
    let rc = "set editing-mode vi\n";
    for (history, keys, query, raw) in [
        (
            vec!["abc"],
            b"\x1b/a\x1b[2J\r\r".as_slice(),
            "/a^[[2J",
            "a\u{1b}[2J",
        ),
        (
            vec!["a\u{1b}b"],
            b"\x1b/a\x1bb\r\r".as_slice(),
            "/a^[b",
            "a\u{1b}b",
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, rc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, rc, &history);

        assert!(bash.contains(query), "keys={keys:?}\nbash={bash}");
        assert!(
            sushline.contains(query),
            "keys={keys:?}\nsushline={sushline}"
        );
        let transcript = sushline
            .split("SUSHLINE_ACCEPTED:")
            .next()
            .unwrap_or(&sushline);
        assert!(
            !transcript.contains(raw),
            "raw query escape in sushline: keys={keys:?}\n{sushline}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bell_count(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn vi_search_query_caret_width_advances_the_sushline_cursor() {
    let rc = "set editing-mode vi\n";
    let history = ["a\u{1b}b"];
    let keys = b"\x1b/a\x1bb\r\r";
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, rc, &history);

    assert!(
        sushline.contains("/a^[b\u{1b}[K\u{1b}[6G"),
        "caret notation must count as two cells: {sushline}"
    );
}
