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
