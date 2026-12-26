//! Basic and general editing cases split from the parent editing oracle.

use super::*;

/// Basic no-inputrc acceptance cases: shared ASCII rows pin accepted lines on
/// both editors in one read loop. The UTF-8 cursor case stays separate because
/// the multi-read helper fixes `LC_ALL=C`; row names retain failure identity.
#[test]
fn bash_readline_and_sushline_accept_same_plain_edits() {
    let cases = [
        ("basic", b"abc\x01X\r".as_slice(), b"Xabc".as_slice()),
        ("backspace", b"abc\x7fd\r".as_slice(), b"abd".as_slice()),
        (
            "kill-line",
            b"abc def\x01\x06\x06\x0bX\r".as_slice(),
            b"abX".as_slice(),
        ),
        (
            "transpose",
            b"one two\x1bt\r".as_slice(),
            b"two one".as_slice(),
        ),
        (
            "backward-kill",
            b"abc def\x1bb\x18\x7fX\r".as_slice(),
            b"Xdef".as_slice(),
        ),
        ("revert", b"abc\x1brX\r".as_slice(), b"X".as_slice()),
        (
            "exchange",
            b"abc\x01\x00\x05\x18\x18X\r".as_slice(),
            b"Xabc".as_slice(),
        ),
        (
            "macro",
            b"\x18(abc\x18)\x18e\r".as_slice(),
            b"abca".as_slice(),
        ),
        (
            "macro-command",
            b"ab\x18(\x01X\x18)\x18e\r".as_slice(),
            b"XXab".as_slice(),
        ),
        ("numeric-insert", b"\x1b3x\r".as_slice(), b"xxx".as_slice()),
        (
            "zero-delete",
            b"abc\x01\x1b0\x04\r".as_slice(),
            b"abc".as_slice(),
        ),
        (
            "numeric-motion",
            b"abcdef\x1b3\x02X\r".as_slice(),
            b"abcXdef".as_slice(),
        ),
        (
            "zero-motion",
            b"abc\x1b0\x02X\r".as_slice(),
            b"abcX".as_slice(),
        ),
        (
            "undo-insert",
            b"abc\x02X\x1f\r".as_slice(),
            b"abc".as_slice(),
        ),
        (
            "kill-coalescing",
            b"abc def\x01\x1bd\x1bdX\x19\r".as_slice(),
            b"Xabc def".as_slice(),
        ),
        ("undo", b"abc\x1f\r".as_slice(), b"".as_slice()),
        ("zero-insert", b"\x1b0x\r".as_slice(), b"".as_slice()),
    ]
    .map(|(context, keys, expected)| BatchedEditingCase {
        context,
        keys: keys.to_vec(),
        expected,
        expected_bells: None,
    });
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases_unpinned_bells(&cwd, "", &[], &cases);

    // The multi-read helper uses LC_ALL=C; keep the UTF-8 cursor case on its
    // original runner so it retains the host locale behavior.
    assert_plain_accept_case("wide-character", "あb\u{2}X\r".as_bytes(), "あXb");
}

#[test]
fn bash_and_sushline_ctrl_c_signal_path_wins_over_inputrc_macro() {
    let inputrc = "set bind-tty-special-chars on\n\"\\C-c\": \"Q\"\n";
    let keys = b"abc\x03X\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_until(keys, inputrc, "SUSHLINE_INTERRUPTED");

    assert!(bash.contains("^C"), "{bash}");
    assert_eq!(accepted_line(&bash), None);
    assert!(sushline.contains("^C"), "{sushline}");
    assert!(sushline.contains("SUSHLINE_INTERRUPTED"), "{sushline}");
    assert_eq!(accepted_line(&sushline), None);
}

#[test]
fn bash_drops_the_input_that_arrived_with_the_interrupt_while_sushline_keeps_it() {
    // This harness explicitly selects SigintPolicy::Interrupted. It keeps
    // suffix bytes for the next read; the Bash host drops them. This is not
    // a comparison of the built-in default with the direct GNU library.
    let bash = run_bash_interactive_after_ctrl_c_with_keys(b"abc\x03X\r");
    let sushline = run_sushline_harness_after_ctrl_c_with_keys(b"abc\x03X\r");

    // The Bash host drops the trailing input and accepts the line that
    // follows it.
    assert!(bash.contains("SUSHLINE_ACCEPTED:ok"), "{bash}");
    assert!(!bash.contains("X: command not found"), "{bash}");
    // Sushline's explicit Interrupted policy keeps the trailing input.
    assert!(sushline.contains("SUSHLINE_ACCEPTED_2:X"), "{sushline}");
}

#[test]
fn sushline_ctrl_c_signal_interrupts_readline_without_io_error() {
    require_oracle_host();
    let sushline = run_sushline_harness_until(b"abc\x03", "", "SUSHLINE_INTERRUPTED");

    assert!(sushline.contains("^C"), "{sushline}");
    assert!(sushline.contains("SUSHLINE_INTERRUPTED"), "{sushline}");
    assert!(!sushline.contains("Interrupted system call"), "{sushline}");
    assert!(!sushline.contains("SUSHLINE_ERROR"), "{sushline}");
}

#[test]
fn bash_echo_control_characters_measures_interrupt_echo() {
    require_oracle_host();
    for setting in ["on", "off"] {
        let inputrc = format!("set echo-control-characters {setting}\n");
        let bash = run_bash_interactive_after_ctrl_c_with_inputrc(&inputrc, b"abc\x03");
        let sushline = run_sushline_harness_after_ctrl_c_with_inputrc(&inputrc, b"abc\x03");

        assert!(
            bash.contains("SUSHLINE_ACCEPTED:ok"),
            "Bash {setting}: {bash:?}"
        );
        assert!(
            sushline.contains("SUSHLINE_ACCEPTED_2:ok"),
            "Sushline {setting}: {sushline:?}"
        );
        eprintln!(
            "p6 echo-control-characters={setting}: Bash ctrl_c_echo={}, Sushline ctrl_c_echo={}; Bash={bash:?}; Sushline={sushline:?}",
            bash.contains("^C"),
            sushline.contains("^C")
        );
        let expect_caret = setting == "on";
        assert_eq!(
            bash.contains("^C"),
            expect_caret,
            "Bash echo-control-characters {setting}: {bash:?}"
        );
        assert_eq!(
            sushline.contains("^C"),
            expect_caret,
            "Sushline echo-control-characters {setting}: {sushline:?}"
        );
    }
}

#[test]
fn bash_and_sushline_ctrl_c_return_to_next_prompt_without_partial_line() {
    let bash = run_bash_interactive_after_ctrl_c();
    let sushline = run_sushline_harness_after_ctrl_c();

    assert!(bash.contains("^C"), "{bash}");
    assert!(sushline.contains("^C"), "{sushline}");
    assert!(bash.contains("SUSHLINE_READY1>^C"), "{bash}");
    assert!(bash.contains("SUSHLINE_READY2>"), "{bash}");
    assert!(sushline.contains("SUSHLINE_READY1:^C"), "{sushline}");
    assert!(sushline.contains("SUSHLINE_READY2:"), "{sushline}");
    assert!(bash.contains("SUSHLINE_ACCEPTED:ok"), "{bash}");
    assert_eq!(accepted_numbered_line(&sushline, 2), Some("ok".to_string()));
    assert!(!sushline.contains("Interrupted system call"), "{sushline}");
    assert!(!sushline.contains("SUSHLINE_ERROR"), "{sushline}");
}

#[test]
fn bash_and_sushline_del_inputrc_macro_precedence_matches_with_tty_binding_on_and_off() {
    let keys = b"ab\x7f\r";
    for enabled in ["on", "off"] {
        let inputrc = format!("set bind-tty-special-chars {enabled}\n\"\\x7f\": \"Q\"\n");
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);

        assert_eq!(accepted_line(&bash).as_deref(), Some("abQ"));
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some("abQ"),
            "bind-tty-special-chars {enabled}"
        );
    }
}

#[cfg(any(target_os = "macos", target_os = "ios", target_os = "linux"))]
#[test]
fn bash_and_sushline_tty_special_binding_precedence_covers_tty_specials() {
    let cases = [
        ("kill", b"ab\x15X\r".as_slice(), "\"\\C-u\": \"Q\"", "abQX"),
        (
            "word erase",
            b"alpha beta\x17X\r".as_slice(),
            "\"\\C-w\": \"Q\"",
            "alpha betaQX",
        ),
        ("eof", b"ab\x04X\r".as_slice(), "\"\\C-d\": \"Q\"", "abQX"),
    ];
    for (label, keys, binding, expected) in cases {
        let inputrc = format!("set bind-tty-special-chars on\n{binding}\n");
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);

        assert_eq!(accepted_line(&bash).as_deref(), Some(expected), "{label}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "{label}"
        );
    }
}

#[cfg(any(target_os = "macos", target_os = "ios", target_os = "linux"))]
#[test]
fn bash_and_sushline_ctrl_r_enters_reverse_search_with_bind_tty_special_chars_on_and_off() {
    let keys = b"ab\x12X\r";
    for enabled in ["on", "off"] {
        let inputrc = format!("set bind-tty-special-chars {enabled}\n");
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);

        for (implementation, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert!(
                output.contains("reverse-i-search"),
                "{implementation}, bind-tty-special-chars {enabled}: {output}"
            );
            assert_eq!(
                accepted_line(output).as_deref(),
                Some("ab"),
                "{implementation}, bind-tty-special-chars {enabled}"
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_keep_ixon_flow_control_for_ctrl_s_ctrl_q() {
    let keys = b"ab\x13X\x11\r";
    let inputrc = "set bind-tty-special-chars on\n";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_eq!(accepted_line(&bash).as_deref(), Some("abX"), "{bash}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("abX"),
        "{sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_word_motion_honors_numeric_argument() {
    let interior = b"one two three\x01\x06\x06\x06\x06\x06";
    // Expected lines for Meta-f from line start and inside "two", then
    // for Meta-b from line end and inside "two". Labels describe the keys:
    // `negative_one` sends M-- M-1, which composes an argument of -11.
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (desc, prefix, forward, backward) in [
        (
            "uncounted",
            b"".as_slice(),
            ["oneX two three", "one twoX three"],
            ["one two Xthree", "one Xtwo three"],
        ),
        (
            "zero",
            b"\x1b0".as_slice(),
            ["Xone two three", "one tXwo three"],
            ["one two threeX", "one tXwo three"],
        ),
        (
            "one",
            b"\x1b1".as_slice(),
            ["oneX two three", "one twoX three"],
            ["one two Xthree", "one Xtwo three"],
        ),
        (
            "two",
            b"\x1b2".as_slice(),
            ["one twoX three", "one two threeX"],
            ["one Xtwo three", "Xone two three"],
        ),
        (
            "three",
            b"\x1b3".as_slice(),
            ["one two threeX", "one two threeX"],
            ["Xone two three", "Xone two three"],
        ),
        (
            "negative_one",
            b"\x1b-\x1b1".as_slice(),
            ["Xone two three", "Xone two three"],
            ["one two threeX", "one two threeX"],
        ),
        (
            "nine",
            b"\x1b9".as_slice(),
            ["one two threeX", "one two threeX"],
            ["Xone two three", "Xone two three"],
        ),
    ] {
        for (position, start, motion, expected) in [
            (
                "start",
                b"one two three\x01".as_slice(),
                b"\x1bfX\r",
                forward[0],
            ),
            ("end", b"one two three".as_slice(), b"\x1bbX\r", backward[0]),
            (
                "interior forward",
                interior.as_slice(),
                b"\x1bfX\r",
                forward[1],
            ),
            (
                "interior backward",
                interior.as_slice(),
                b"\x1bbX\r",
                backward[1],
            ),
        ] {
            let mut keys = start.to_vec();
            keys.extend_from_slice(prefix);
            keys.extend_from_slice(motion);
            contexts.push(format!("{position}, {desc}"));
            cases.push((keys, expected));
        }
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
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_compose_meta_minus_and_meta_digits() {
    if !host_carries_measured_release() {
        eprintln!(
            "Meta-minus composition was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    // Point 13 distinguishes -1, -11, -12 and -10 without clamping. A
    // Meta-digit establishes an explicit magnitude, so a later bare digit
    // appends instead of replacing; -101 reaches the start of the line and
    // rings once when the following C-f cannot move.
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (prefix, expected, bells) in [
        (b"\x1b-".as_slice(), "abcdefghijklXmnopqrstuvwxyz", 0),
        (b"\x1b-\x1b1".as_slice(), "abXcdefghijklmnopqrstuvwxyz", 0),
        (b"\x1b-\x1b2".as_slice(), "aXbcdefghijklmnopqrstuvwxyz", 0),
        (b"\x1b-\x1b0".as_slice(), "abcXdefghijklmnopqrstuvwxyz", 0),
        (
            b"\x1b-\x1b-\x1b1".as_slice(),
            "abcdefghijklmnXopqrstuvwxyz",
            0,
        ),
        (b"\x1b-\x1b01".as_slice(), "Xabcdefghijklmnopqrstuvwxyz", 1),
        (
            b"\x1b-\x1b0\x1b1".as_slice(),
            "Xabcdefghijklmnopqrstuvwxyz",
            1,
        ),
        (b"\x1b-01".as_slice(), "abcdefghijklXmnopqrstuvwxyz", 0),
        (b"\x1b-0\x1b1".as_slice(), "abcdefghijklXmnopqrstuvwxyz", 0),
    ] {
        let mut keys = b"abcdefghijklmnopqrstuvwxyz\x01".to_vec();
        keys.extend_from_slice(&[0x06; 13]);
        keys.extend_from_slice(prefix);
        keys.extend_from_slice(b"\x06X\r");
        contexts.push(format!("{prefix:?}"));
        cases.push((keys, expected, bells));
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected, bells))| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

/// The default Emacs word class follows measured glibc C.UTF-8 `iswalnum`:
/// newer Rust alphabetic scalars stay outside a word, while accented letters
/// and decimal digits remain inside it.
#[test]
fn emacs_word_motion_and_case_follow_utf8_boundaries() {
    let inputrc = "set input-meta on\nset output-meta on\nset convert-meta off\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        (
            "downcase_shortens_word",
            "İZ xyz\x01\x1blX\r".as_bytes(),
            b"izX xyz".as_slice(),
        ),
        (
            "backward_downcase_lengthens_word",
            "ȺZ\x1b-1\x1blX\r".as_bytes(),
            "ⱥzX".as_bytes(),
        ),
        (
            "newer_cyrillic_is_separator",
            "a\u{1c89}b\x01\x1b\x66X\r".as_bytes(),
            b"\x61\x58\xe1\xb2\x89\x62".as_slice(),
        ),
        (
            "accented_letter_is_word",
            "a\u{e9}b\x01\x1b\x66X\r".as_bytes(),
            b"\x61\xc3\xa9\x62\x58".as_slice(),
        ),
        (
            "arabic_digit_is_word",
            "a\u{662}b\x01\x1b\x66X\r".as_bytes(),
            b"\x61\xd9\xa2\x62\x58".as_slice(),
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected,
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &env, &batched);
}

#[test]
fn bash_and_sushline_c_locale_character_motion_is_bytewise() {
    for (keys, scalar_hex) in [
        ("中x\x02\x02Y\r".as_bytes(), "59e4b8ad78"),
        ("中x\x01\x06\x06Y\r".as_bytes(), "e4b8ad7859"),
    ] {
        assert_character_motion_bytes(keys, scalar_hex);
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_combining_character_edit() {
    let keys = "e\u{301}b\u{2}X\r".as_bytes();
    let bash = run_bash_readline(keys);
    let sushline = run_sushline_harness(keys);

    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

/// Bindings/inputrc acceptance cases: each row pins the same accepted line on
/// both editors. Grouped from single-case tests with identical setup/assert
/// structure; the row name keeps per-case failure identity.
#[test]
fn bash_readline_and_sushline_accept_same_bound_edits() {
    let cases = [
        (
            "bash_readline_and_sushline_accept_same_kill_and_yank_edit",
            b"abc def\x15X\x18\x01\r".as_slice(),
            r#""\C-x\C-a": yank"#,
            "Xabc def",
        ),
        (
            "bash_readline_and_sushline_accept_same_hex_inputrc_key_binding",
            b"abc\x18\x01X\r".as_slice(),
            r#""\x18\x01": beginning-of-line"#,
            "Xabc",
        ),
        (
            "bash_readline_and_sushline_accept_same_octal_inputrc_key_binding",
            b"abc\x18\x01X\r".as_slice(),
            r#""\030\001": beginning-of-line"#,
            "Xabc",
        ),
        (
            "bash_readline_and_sushline_accept_same_transpose_edit",
            b"ab\x18\x01\r".as_slice(),
            r#""\C-x\C-a": transpose-chars"#,
            "ba",
        ),
        (
            "bash_readline_and_sushline_accept_same_kill_whole_line_edit",
            b"abc\x18\x01X\r".as_slice(),
            r#""\C-x\C-a": kill-whole-line"#,
            "X",
        ),
        (
            "bash_readline_and_sushline_accept_same_kill_region_edit",
            b"abc\x01\x00\x06\x06\x18\x02X\r".as_slice(),
            "\"\\C-x\\C-b\": kill-region",
            "Xc",
        ),
        (
            "bash_readline_and_sushline_accept_same_copy_region_as_kill_edit",
            b"abc\x01\x00\x06\x06\x18\x02\x05\x19\r".as_slice(),
            "\"\\C-x\\C-b\": copy-region-as-kill",
            "abcab",
        ),
        (
            "bash_readline_and_sushline_accept_same_yank_pop_edit",
            b"one\x15two\x15X\x19\x1d\r".as_slice(),
            r#""\C-]": yank-pop"#,
            "Xtwoone",
        ),
        (
            "bash_readline_and_sushline_accept_same_vi_character_search",
            b"abcabc\x1b0fcix\r".as_slice(),
            "set editing-mode vi",
            "abxcabc",
        ),
        (
            "bash_readline_and_sushline_accept_same_vi_delete_motion",
            b"abc def\x1b0dw\r".as_slice(),
            "set editing-mode vi",
            "def",
        ),
        (
            "bash_readline_and_sushline_vi_insert_at_beginning",
            b"abc\x1b0iX\r".as_slice(),
            "set editing-mode vi",
            "Xabc",
        ),
        (
            "bash_readline_and_sushline_vi_delete_under_cursor",
            b"abc\x1bhx\r".as_slice(),
            "set editing-mode vi",
            "ac",
        ),
    ];
    let mut inputrcs: Vec<&str> = Vec::new();
    for &(_, _, inputrc, _) in &cases {
        if !inputrcs.contains(&inputrc) {
            inputrcs.push(inputrc);
        }
    }
    for inputrc in inputrcs {
        let mut batched = Vec::new();
        for &(context, keys, case_inputrc, expected) in &cases {
            if case_inputrc == inputrc {
                batched.push(BatchedEditingCase {
                    context,
                    keys: keys.to_vec(),
                    expected: expected.as_bytes(),
                    expected_bells: None,
                });
            }
        }
        assert_batched_editing_cases_unpinned_bells(
            std::path::Path::new("/"),
            inputrc,
            &[],
            &batched,
        );
    }
}

#[test]
fn bash_readline_and_sushline_yank_sets_mark_before_exchange() {
    // Killing `tail`, setting the mark at byte 1, yanking at byte 3 and
    // exchanging point and mark must leave point at the start of the yank in
    // both editors. Without the exchange, both simply keep typing at the end.
    let with_exchange = b"tail\x15pre\x01\x06\x00\x05\x19\x18\x18X\r";
    let control = b"tail\x15pre\x01\x06\x00\x05\x19X\r";

    let bash = run_bash_readline_with_bindings(with_exchange, "");
    let sushline = run_sushline_harness_with_inputrc(with_exchange, "");
    assert_eq!(accepted_line(&bash), Some("preXtail".to_string()), "{bash}");
    assert_eq!(accepted_line(&sushline), accepted_line(&bash), "{sushline}");

    let bash = run_bash_readline_with_bindings(control, "");
    let sushline = run_sushline_harness_with_inputrc(control, "");
    assert_eq!(accepted_line(&bash), Some("pretailX".to_string()), "{bash}");
    assert_eq!(accepted_line(&sushline), accepted_line(&bash), "{sushline}");
}

/// Two-read mirror cases: each row requires Sushline to mirror both Bash
/// reads and pins both accepted lines. Grouped from single-case tests with
/// identical setup/assert structure; the row name keeps per-case failure
/// identity.
#[test]
fn bash_readline_and_sushline_mirror_two_reads() {
    for (case, keys, inputrc, first, second) in [
        (
            "bash_readline_and_sushline_keep_last_macro_across_reads",
            b"\x18(ab\x18)\r\x18e\r".as_slice(),
            "",
            "ab",
            "a",
        ),
        (
            "bash_readline_and_sushline_repeat_vi_char_search_across_reads",
            b"abcde\x1b0fc\rabcde\x1b0;x\r".as_slice(),
            "set editing-mode vi",
            "abcde",
            "abde",
        ),
    ] {
        let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(keys, inputrc, &[]);
        let sushline = run_sushline_harness_two_reads_with_inputrc_and_history(keys, inputrc, &[]);
        assert_eq!(
            accepted_numbered_line(&sushline, 1),
            accepted_numbered_line(&bash, 1),
            "{case} first read\nbash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            accepted_numbered_line(&bash, 1),
            Some(first.to_string()),
            "{case}: {bash}"
        );
        assert_eq!(
            accepted_numbered_line(&sushline, 2),
            accepted_numbered_line(&bash, 2),
            "{case} second read\nbash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            accepted_numbered_line(&bash, 2),
            Some(second.to_string()),
            "{case}: {bash}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_keep_keyboard_macro_recording_across_prompts() {
    // GNU Readline keeps an unfinished keyboard-macro recording across
    // prompts: the definition started in the first read continues in the
    // next one, and the accept-line that ended the first read is part of
    // the recorded macro.
    let keys = b"\x18(ABC\rDEF\x18)\x18e\r";
    let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(keys, "", &[]);
    let sushline = run_sushline_harness_two_reads_with_inputrc_and_history(keys, "", &[]);

    for number in 1..=2 {
        assert_eq!(
            accepted_numbered_line(&sushline, number),
            accepted_numbered_line(&bash, number),
            "read {number}\nbash={bash}\nsushline={sushline}"
        );
    }
    assert_eq!(
        accepted_numbered_line(&bash, 1),
        Some("ABC".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_numbered_line(&bash, 2),
        Some("DEFA".to_string()),
        "{bash}"
    );
}

#[test]
fn bash_readline_and_sushline_continue_keyboard_macro_replay_across_prompts() {
    // GNU Readline keeps macro bytes in the input stream, so a replay that
    // accepts a line continues in the next prompt.
    let keys = b"\x18(ABC\rDEF\x18)\x18e\r\r";
    let bash = run_bash_readline_three_reads_with_inputrc_file(keys, "");
    let sushline = run_sushline_harness_three_reads_with_inputrc(keys, "");

    for number in 1..=3 {
        assert_eq!(
            accepted_numbered_line(&sushline, number),
            accepted_numbered_line(&bash, number),
            "read {number}\nbash={bash}\nsushline={sushline}"
        );
    }
    assert_eq!(
        accepted_numbered_line(&bash, 1),
        Some("ABC".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_numbered_line(&bash, 2),
        Some("DEFA".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_numbered_line(&bash, 3),
        Some("D".to_string()),
        "{bash}"
    );
}

#[test]
fn bash_readline_and_sushline_keep_killed_text_across_reads() {
    let keys = b"abc\x15\r\x19\r";
    let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(keys, "", &[]);
    let sushline = run_sushline_harness_two_reads_with_inputrc_and_history(keys, "", &[]);

    assert_eq!(
        accepted_numbered_line(&bash, 1),
        Some(String::new()),
        "{bash}"
    );
    assert_eq!(
        accepted_numbered_line(&sushline, 1),
        accepted_numbered_line(&bash, 1),
        "first read\nbash={bash}\nsushline={sushline}"
    );
    assert_eq!(
        accepted_numbered_line(&bash, 2),
        Some("abc".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_numbered_line(&sushline, 2),
        accepted_numbered_line(&bash, 2),
        "second read\nbash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_kill_line_resets_mark() {
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (keys, line) in [
        (
            b"abcdef\x01\x06\x06\x00\x06\x06\x0b\x18\x18X\r".as_slice(),
            "abcdX",
        ),
        (b"abc\x01\x00\x05\x0b\x18\x18X\r".as_slice(), "abcX"),
    ] {
        contexts.push(format!("{keys:?}"));
        cases.push((keys.to_vec(), line));
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, line))| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: line.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_backward_and_unix_line_kill_mark_parity() {
    // Pinned Bash 5.3 / Readline 8.3 observations: the non-negative no-ops
    // retain the mark; the negative backward-kill-line no-op and these real
    // kills reset it. No other kills are covered.
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (keys, line, bells) in [
        (b"abc\x05\x00\x01\x18\x7f\x18\x18X\r".as_slice(), "abcX", 1),
        (
            b"abcdef\x01\x06\x06\x00\x05\x1b-\x18\x7f\x18\x18X\r".as_slice(),
            "abcdefX",
            0,
        ),
        (
            b"abcdef\x05\x00\x01\x06\x06\x06\x15\x18\x18X\r".as_slice(),
            "Xdef",
            0,
        ),
        (b"abc\x05\x00\x01\x15\x18\x18X\r".as_slice(), "abcX", 1),
        (b"abcdef\x01\x00\x05\x18\x7f\x18\x18X\r".as_slice(), "X", 0),
    ] {
        contexts.push(format!("{keys:?}"));
        cases.push((keys.to_vec(), line, bells));
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, line, bells))| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: line.as_bytes(),
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_word_kill_mark_parity() {
    // Pin only these word kills followed by exchange-point-and-mark.
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for keys in [
        b"abcdef\x05\x00\x01\x1b\x64\x18\x18X\r".as_slice(),
        b"abcdef\x00\x05\x1b\x7f\x18\x18X\r".as_slice(),
    ] {
        contexts.push(format!("{keys:?}"));
        cases.push(keys.to_vec());
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, keys)| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: b"X",
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_negative_kill_line_bell_parity() {
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (keys, expected, bells) in [
        (b"\x1b-\x0b\r".as_slice(), "", 1),
        (b"abc\x01\x1b-\x0bX\r".as_slice(), "Xabc", 1),
        (b"abc\x1b-\x0bX\r".as_slice(), "X", 0),
        (b"abc\x01\x0bX\r".as_slice(), "X", 0),
        (b"abc\x01\x18\x7fX\r".as_slice(), "Xabc", 1),
    ] {
        contexts.push(format!("{keys:?}"));
        cases.push((keys.to_vec(), expected, bells));
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected, bells))| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_delete_horizontal_space_ignores_numeric_argument() {
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (desc, prefix) in [
        ("uncounted", b"".as_slice()),
        ("zero", b"\x1b0".as_slice()),
        ("one", b"\x1b1".as_slice()),
        ("two", b"\x1b2".as_slice()),
        ("negative_one", b"\x1b-\x1b1".as_slice()),
    ] {
        let mut keys = b"one   two\x1bb".to_vec();
        keys.extend_from_slice(prefix);
        keys.extend_from_slice(b"\x1b\\X\r");
        contexts.push(desc.to_string());
        cases.push(keys);
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, keys)| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: b"oneXtwo",
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_accept_same_case_word_edits() {
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (keys, expected) in [
        (b"one two\x01\x1bu\x1bc\r".as_slice(), "ONE Two"),
        (b"foo-bar baz\x01\x1b2\x1bu\r".as_slice(), "FOO-BAR baz"),
        (b"FOO BAR\x1b-1\x1bl\r".as_slice(), "FOO bar"),
        (b"foo BAR\x1b-1\x1bc\r".as_slice(), "foo Bar"),
    ] {
        contexts.push(format!("{keys:?}"));
        cases.push((keys.to_vec(), expected));
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases_unpinned_bells(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_case_word_counts_from_inside_word() {
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (command, [negative_one, negative_multiple, positive_two]) in [
        (
            b'u',
            [
                "one TXwo three four",
                "ONE TXwo three four",
                "one tWO THREEX four",
            ],
        ),
        (
            b'c',
            [
                "one TXwo three four",
                "One TXwo three four",
                "one tWo ThreeX four",
            ],
        ),
        (
            b'l',
            [
                "one tXwo three four",
                "one tXwo three four",
                "one two threeX four",
            ],
        ),
    ] {
        for (prefix, expected) in [
            (b"\x1b-1".as_slice(), negative_one),
            (b"\x1b-2".as_slice(), negative_multiple),
            (b"\x1b-3".as_slice(), negative_multiple),
            (b"\x1b2".as_slice(), positive_two),
        ] {
            let keys = [
                b"one two three four\x01\x06\x06\x06\x06\x06".as_slice(),
                prefix,
                &[0x1b, command],
                b"X\r",
            ]
            .concat();
            contexts.push(format!("{keys:?}"));
            cases.push((keys, expected));
        }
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
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_negative_case_word_counts_reach_earlier_uppercase_word() {
    // A lowercase earlier word hides whether a negative count reached it;
    // with `ONE TWO` GNU downcases the earlier word at counts -2 and -3.
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (command, expected) in [(b'l', "one tXWO three four"), (b'u', "ONE TXWO three four")] {
        for prefix in [b"\x1b-2".as_slice(), b"\x1b-3".as_slice()] {
            let keys = [
                b"ONE TWO three four\x01\x06\x06\x06\x06\x06".as_slice(),
                prefix,
                &[0x1b, command],
                b"X\r",
            ]
            .concat();
            contexts.push(format!("{keys:?}"));
            cases.push((keys, expected));
        }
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
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_transpose_chars_numeric_arguments() {
    // Paired Bash 5.3 numeric PTY cases assert accepted lines only; they do
    // not claim redisplay or bell parity. Selected bell cases are covered
    // by bash_readline_and_sushline_noop_deletions_ring_like_bash.
    let inputrc = r#""\C-o": transpose-chars"#;
    type Case = (
        &'static str,
        &'static str,
        &'static [u8],
        &'static [u8],
        &'static str,
    );
    let cases: &[Case] = &[
        (
            "interior_plain",
            "one two three four",
            b"\x01\x06\x06\x06",
            b"",
            "on eXtwo three four",
        ),
        (
            "interior_positive_2",
            "one two three four",
            b"\x01\x06\x06\x06",
            b"\x1b2",
            "on teXwo three four",
        ),
        (
            "interior_positive_3",
            "one two three four",
            b"\x01\x06\x06\x06",
            b"\x1b3",
            "on tweXo three four",
        ),
        (
            "interior_negative_1",
            "one two three four",
            b"\x01\x06\x06\x06",
            b"\x1b-1",
            "oneX two three four",
        ),
        (
            "interior_zero",
            "one two three four",
            b"\x01\x06\x06\x06",
            b"\x1b0",
            "oneX two three four",
        ),
        (
            "eol_plain",
            "one two three four",
            b"",
            b"",
            "one two three foruX",
        ),
        (
            "eol_positive_2",
            "one two three four",
            b"",
            b"\x1b2",
            "one two three foruX",
        ),
        (
            "eol_sign_only_negative",
            "one two three four",
            b"",
            b"\x1b-",
            "one two three foruX",
        ),
        (
            "eol_negative_1",
            "one two three four",
            b"",
            b"\x1b-1",
            "one two three foruX",
        ),
        (
            "eol_negative_2",
            "one two three four",
            b"",
            b"\x1b-2",
            "one two three foruX",
        ),
        (
            "eol_zero",
            "one two three four",
            b"",
            b"\x1b0",
            "one two three fourX",
        ),
        (
            "positive_count_clamped_at_end",
            "abcdefghij",
            b"\x01\x06\x06\x06\x06\x06\x06\x06\x06",
            b"\x1b4",
            "abcdefgijhX",
        ),
    ];
    let batched = cases
        .iter()
        .map(|(name, line, point_keys, argument, expected)| {
            let mut keys = line.as_bytes().to_vec();
            keys.extend_from_slice(point_keys);
            keys.extend_from_slice(argument);
            keys.extend_from_slice(b"\x0fX\r");
            BatchedEditingCase {
                context: name,
                keys,
                expected: expected.as_bytes(),
                expected_bells: None,
            }
        })
        .collect::<Vec<_>>();
    // C.UTF-8 preserves the per-row runners' inherited host locale; the
    // batched runner otherwise defaults both editors to LC_ALL=C.
    assert_batched_editing_cases_unpinned_bells(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

#[test]
fn bash_readline_and_sushline_transpose_words_from_inside_word() {
    // GNU Readline 8.3 patch level 6 paired PTY on `alpha three`: offset 1 keeps the line and
    // rings, offset 7 swaps whole words without a bell.
    let mut batched = Vec::new();
    for (name, forward, expected, bells) in [
        ("inside_first", 1, "alpha three", 1),
        ("inside_second", 7, "three alpha", 0),
    ] {
        let mut keys = b"alpha three\x01".to_vec();
        keys.extend(std::iter::repeat_n(0x06, forward));
        keys.extend_from_slice(b"\x1bt\r");
        batched.push(BatchedEditingCase {
            context: name,
            keys,
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        });
    }
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_transpose_words_numeric_arguments() {
    // The inserted X exposes accepted-line cursor placement; display and bell
    // behavior are not asserted by these numeric cases.
    let inputrc = r#""\C-o": transpose-words"#;
    type Case = (&'static str, Option<usize>, &'static [u8], &'static str);
    let cases: &[Case] = &[
        ("interior_plain", Some(3), b"", "two oneX three four"),
        (
            "interior_positive_2",
            Some(3),
            b"\x1b2",
            "three two oneX four",
        ),
        (
            "interior_positive_3",
            Some(3),
            b"\x1b3",
            "four two three oneX",
        ),
        (
            "interior_negative_1",
            Some(3),
            b"\x1b-1",
            "oneX two three four",
        ),
        (
            "interior_negative_2",
            Some(3),
            b"\x1b-2",
            "oneX two three four",
        ),
        ("interior_zero", Some(3), b"\x1b0", "oneX two three four"),
        (
            "after_two_positive_2",
            Some(7),
            b"\x1b2",
            "one four three twoX",
        ),
        (
            "after_two_negative_1",
            Some(7),
            b"\x1b-1",
            "one twoX three four",
        ),
        (
            "after_three_negative_1",
            Some(13),
            b"\x1b-1",
            "one two threeX four",
        ),
        ("eol_plain", None, b"", "one two four threeX"),
        ("eol_positive_2", None, b"\x1b2", "one four three twoX"),
        ("eol_positive_3", None, b"\x1b3", "four two three oneX"),
        ("eol_negative_1", None, b"\x1b-1", "one two three fourX"),
        ("eol_negative_2", None, b"\x1b-2", "one two three fourX"),
        ("eol_zero", None, b"\x1b0", "one two three fourX"),
    ];
    let batched = cases
        .iter()
        .map(|(name, position, argument, expected)| {
            let mut keys = b"one two three four".to_vec();
            if let Some(forward_chars) = position {
                keys.push(0x01);
                keys.extend(std::iter::repeat_n(0x06, *forward_chars));
            }
            keys.extend_from_slice(argument);
            keys.extend_from_slice(b"\x0fX\r");
            BatchedEditingCase {
                context: name,
                keys,
                expected: expected.as_bytes(),
                expected_bells: None,
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_readline_and_sushline_kill_whole_line_ignores_numeric_prefix() {
    let inputrc = r#""\C-o": kill-whole-line"#;
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for keys in [
        b"abc def\x1b2\x0fX\r".as_slice(),
        b"abc def\x1b0\x0fX\r".as_slice(),
        b"abc def\x1b-1\x0fX\r".as_slice(),
        b"abc def\x1b2\x0f\x0bX\r".as_slice(),
        b"abc def\x1b2\x0f\x01\x0bX\r".as_slice(),
    ] {
        contexts.push(format!("{keys:?}"));
        cases.push(keys.to_vec());
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, keys)| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: b"X",
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn emacs_revert_line_clears_the_undo_list_even_when_the_line_is_unchanged() {
    let inputrc = r#"set editing-mode emacs
set bell-style none
"\C-xr": revert-line
"\C-xu": undo"#;
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for keys in [
        b"abc\x18r\x18uX\r".as_slice(),
        b"abc\x7fc\x18r\x18uX\r".as_slice(),
    ] {
        contexts.push(format!("{keys:?}"));
        cases.push(keys.to_vec());
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, keys)| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: b"X",
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn emacs_revert_line_clears_undo_after_a_no_op_on_a_recalled_history_line() {
    let inputrc = r#"set editing-mode emacs
set bell-style none
"\C-xr": revert-line
"\C-xu": undo"#;
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for keys in [
        b"\x10X\x7f\x18r\x18uY\r".as_slice(),
        b"\x10X\x1fX\x18r\x18uY\r".as_slice(),
        b"\x10\x7f\x18r\x18uY\r".as_slice(),
    ] {
        contexts.push(format!("{keys:?}"));
        cases.push(keys.to_vec());
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, keys)| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: b"abcY",
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases_seeded(&cwd, inputrc, &[], &["abc"], &batched);
}

#[test]
fn kill_word_leaves_the_mark_at_point() {
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (keys, expected) in [
        (
            b"abcdef\x01\x00\x06\x06\x06\x1bd\x18\x18X\r".as_slice(),
            "abcX",
        ),
        (b"abcdef\x01\x00\x05\x1bd\x18\x18X\r".as_slice(), "abcdefX"),
        (b"a-b\x01\x00\x06\x1bd\x18\x18X\r".as_slice(), "aX"),
        (
            b"one two\x05\x00\x01\x1b-\x1b1\x1bd\x18\x18X\r".as_slice(),
            "Xone two",
        ),
        (
            b"one two\x05\x00\x01\x1b-\x1bd\x18\x18X\r".as_slice(),
            "Xone two",
        ),
        (
            b"one two\x05\x00\x01\x1b\x7f\x18\x18X\r".as_slice(),
            "Xone two",
        ),
        (
            b"one two\x01\x00\x05\x1b\x7f\x18\x18X\r".as_slice(),
            "one X",
        ),
        (
            b"one two\x01\x00\x06\x1b-\x1b1\x1b\x7f\x18\x18X\r".as_slice(),
            "oX",
        ),
    ] {
        contexts.push(format!("{keys:?}"));
        cases.push((keys.to_vec(), expected));
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases_unpinned_bells(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_accept_same_copy_word_commands() {
    for (command, keys) in [
        ("copy-backward-word", b"one two\x0f\x19\r".as_slice()),
        ("copy-forward-word", b"one two\x01\x0f\x05\x19\r".as_slice()),
    ] {
        let inputrc = format!(r#""\C-o": {command}"#);
        let bash = run_bash_readline_with_bindings(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "command={command}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_numeric_argument_insert_opens_own_undo_entry() {
    // A numeric-argument insert opens its own entry: one undo leaves `ab`,
    // and a second undo removes the earlier grouped insert.
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (keys, expected) in [
        (b"ab\x1b5a\x1f\r".as_slice(), "ab"),
        (b"ab\x1b5a\x1f\x1f\r".as_slice(), ""),
    ] {
        contexts.push(format!("{keys:?}"));
        cases.push((keys.to_vec(), expected));
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases_unpinned_bells(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_match_single_byte_undo_group_boundaries() {
    // GNU groups at most 20 single-byte self-inserts: one undo removes all
    // 20, but after 21 it removes only the final insert. Multibyte inserts
    // split that group, so undoing `aé` removes only `é`.
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (count, expected) in [(20, ""), (21, "aaaaaaaaaaaaaaaaaaaa")] {
        let mut keys = vec![b'a'; count];
        keys.extend_from_slice(b"\x1f\r");
        contexts.push(format!("{keys:?}"));
        cases.push((keys, expected));
    }

    let mut keys = Vec::from("aé".as_bytes());
    keys.extend_from_slice(b"\x1f\r");
    contexts.push(format!("{keys:?}"));
    cases.push((keys, "a"));

    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, (keys, expected)) in contexts.iter().zip(cases) {
        let case = BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: expected.as_bytes(),
            expected_bells: None,
        };
        if case.keys.is_ascii() {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases_unpinned_bells(&cwd, "", &[], &ascii);
    assert_batched_editing_cases_unpinned_bells(&cwd, "", &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_append_the_previous_macro_for_explicit_start_arguments() {
    let universal_inputrc = "set bind-tty-special-chars off\n\"\\C-o\": universal-argument\n";
    let cases = [
        (
            "no argument starts a fresh definition",
            b"\x18(a\x18)\x18(b\x18)\x18e\r".as_slice(),
            "",
            "abb",
        ),
        (
            "explicit one",
            b"\x18(a\x18)\x1b1\x18(b\x18)\x18e\r".as_slice(),
            "",
            "aabaab",
        ),
        (
            "explicit two",
            b"\x18(a\x18)\x1b2\x18(b\x18)\x18e\r".as_slice(),
            "",
            "aabaab",
        ),
        (
            "explicit zero",
            b"\x18(a\x18)\x1b0\x18(b\x18)\x18e\r".as_slice(),
            "",
            "aabaab",
        ),
        (
            "sign-only negative argument",
            b"\x18(a\x18)\x1b-\x18(b\x18)\x18e\r".as_slice(),
            "",
            "aabaab",
        ),
        (
            "universal argument only",
            b"\x18(a\x18)\x0f\x18(b\x18)\x18e\r".as_slice(),
            universal_inputrc,
            "abb",
        ),
        (
            "explicit count followed by universal argument",
            b"\x18(a\x18)\x1b1\x0f\x18(b\x18)\x18e\r".as_slice(),
            universal_inputrc,
            "aabaab",
        ),
    ];
    for inputrc in ["", universal_inputrc] {
        let batched = cases
            .iter()
            .filter(|case| case.2 == inputrc)
            .map(|(context, keys, _, expected)| BatchedEditingCase {
                context,
                keys: keys.to_vec(),
                expected: expected.as_bytes(),
                expected_bells: None,
            })
            .collect::<Vec<_>>();
        assert_batched_editing_cases_unpinned_bells(
            std::path::Path::new("/"),
            inputrc,
            &[],
            &batched,
        );
    }
}

#[test]
fn bash_and_sushline_apply_numeric_arguments_to_keyboard_macros() {
    let universal_inputrc = "set bind-tty-special-chars off\n\"\\C-o\": universal-argument\n";
    let diagnostic = "readline: maximum macro execution nesting level exceeded";
    for (name, keys, inputrc, expected, bells, diagnostics) in [
        (
            "repeat whole body twice",
            b"\x18(a\x01b\x18)\x1b2\x18e\r".as_slice(),
            "",
            "bbabaa",
            0,
            0,
        ),
        (
            "zero repetitions",
            b"\x18(a\x01b\x18)\x1b0\x18eZ\r".as_slice(),
            "",
            "bZa",
            0,
            0,
        ),
        (
            "negative repetitions",
            b"\x18(a\x01b\x18)\x1b-\x18eZ\r".as_slice(),
            "",
            "bZa",
            1,
            1,
        ),
        (
            "repeat backward-edit body three times",
            b"\x18(a\x02b\x18)\x1b3\x18e\r".as_slice(),
            "",
            "bbbbaaaa",
            0,
            0,
        ),
        (
            "default count",
            b"\x18(a\x18)Z\r".as_slice(),
            "",
            "aZ",
            0,
            0,
        ),
        (
            "explicit one",
            b"\x18(a\x1b1\x18)Z\r".as_slice(),
            "",
            "aZ",
            0,
            0,
        ),
        (
            "explicit two",
            b"\x18(a\x1b2\x18)Z\r".as_slice(),
            "",
            "aaZ",
            0,
            0,
        ),
        (
            "explicit three",
            b"\x18(a\x1b3\x18)Z\r".as_slice(),
            "",
            "aaaZ",
            0,
            0,
        ),
        (
            "zero count",
            b"\x18(a\x1b0\x18)Z\r".as_slice(),
            "",
            "aZ",
            1,
            1,
        ),
        (
            "sign-only negative count",
            b"\x18(a\x1b-\x18)Z\r".as_slice(),
            "",
            "aZ",
            1,
            1,
        ),
        (
            "whole-body replay",
            b"\x18(a\x01b\x1b2\x18)Z\r".as_slice(),
            "",
            "bZbaa",
            0,
            0,
        ),
        (
            "whole-body replay twice",
            b"\x18(a\x01b\x1b3\x18)Z\r".as_slice(),
            "",
            "bZbabaa",
            0,
            0,
        ),
        (
            "universal argument",
            b"\x18(a\x0f\x18)Z\r".as_slice(),
            universal_inputrc,
            "aaaaZ",
            0,
            0,
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "Bash {name}: {bash:?}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "Sushline {name}: {sushline:?}"
        );
        assert_eq!(bell_count(&bash), bells, "Bash {name}: {bash:?}");
        assert_eq!(
            bell_count(&sushline),
            bells,
            "Sushline {name}: {sushline:?}"
        );
        assert_eq!(
            bash.matches(diagnostic).count(),
            diagnostics,
            "Bash {name}: {bash:?}"
        );
        assert_eq!(
            sushline.matches(diagnostic).count(),
            diagnostics,
            "Sushline {name}: {sushline:?}"
        );
    }
}

#[test]
fn bash_and_sushline_invalidate_keyboard_macro_definitions() {
    let diagnostic = "readline: maximum macro execution nesting level exceeded";
    for (name, keys, expected, bells, diagnostics) in [
        ("M-0", b"\x18(a\x1b0\x18)\x18eZ\r".as_slice(), "aZ", 2, 1),
        (
            "sign-only M-minus",
            b"\x18(a\x1b-\x18)\x18eZ\r".as_slice(),
            "aZ",
            2,
            1,
        ),
        (
            "stray end",
            b"\x18(a\x18)b\x18)\x18eZ\r".as_slice(),
            "abZ",
            2,
            0,
        ),
        (
            "nested start",
            b"\x18(a\x18(b\x18)\x18eZ\r".as_slice(),
            "abZ",
            3,
            0,
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, "");
        let sushline = run_sushline_harness_with_inputrc(keys, "");
        for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{editor} {name}: {output:?}"
            );
            assert_eq!(bell_count(output), bells, "{editor} {name}: {output}");
            assert_eq!(
                output.matches(diagnostic).count(),
                diagnostics,
                "{editor} {name}: {output}"
            );
        }
    }
}

#[test]
fn bash_and_sushline_abort_keyboard_macro_recording() {
    let diagnostic = "readline: maximum macro execution nesting level exceeded";
    for (name, keys, expected, bells) in [
        (
            "abort without a previous definition",
            b"\x18(a\x07b\x18)\x18eZ\r".as_slice(),
            "abZ",
            3,
        ),
        (
            "abort after a previous definition",
            b"\x18(a\x18)\x18(b\x07c\x18)\x18eZ\r".as_slice(),
            "abcZ",
            3,
        ),
        (
            "abort active recording after a previous definition",
            b"\x18(a\x18)\x18(b\x07\x18eZ\r".as_slice(),
            "abZ",
            2,
        ),
        (
            "abort without an active recording after a previous definition",
            b"\x18(a\x18)\x07\x18eZ\r".as_slice(),
            "aZ",
            2,
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, "");
        let sushline = run_sushline_harness_with_inputrc(keys, "");
        for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{editor} {name}: {output:?}"
            );
            assert_eq!(bell_count(output), bells, "{editor} {name}: {output}");
            assert!(!output.contains(diagnostic));
        }
    }
}

#[test]
fn bash_and_sushline_ring_once_when_calling_last_macro_without_a_definition() {
    let keys = [b"\x18eZ\r".as_slice(), b"\x1b3\x18eZ\r".as_slice()];
    let contexts = keys
        .iter()
        .map(|keys| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(keys)
        .map(|(context, keys)| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.to_vec(),
            expected: b"Z",
            expected_bells: Some(1),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_replay_same_keyboard_macro_edge_cases() {
    for keys in [
        b"\x18(a\x18)\x1b3\x18e\r".as_slice(),
        b"\x18(a\x18)\x18ee\r".as_slice(),
        b"\x18(a\x01b\x18)\x18e\r".as_slice(),
        b"\x18(a\x18(\x18)b\x18)\x18e\r".as_slice(),
        b"\x18(\x1b3x\x18)\x18e\r".as_slice(),
        b"\x18(\x18)\x18eZ\r".as_slice(),
    ] {
        let bash = run_bash_readline(keys);
        let sushline = run_sushline_harness(keys);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

/// Inputrc mirror cases: each row requires Sushline to accept what Bash
/// accepts. Grouped from single-case tests with identical setup/assert
/// structure; the row name keeps per-case failure identity.
#[test]
fn bash_readline_and_sushline_mirror_inputrc_edits() {
    for (case, keys, inputrc) in [
        (
            "bash_readline_and_sushline_record_inputrc_macro_binding_same_way",
            b"\x18(\x10\x18)\x18e\r".as_slice(),
            r#""\C-p": "xy""#,
        ),
        (
            "bash_readline_and_sushline_accept_same_vi_unix_word_rubout",
            b"foo/bar\x0f\r".as_slice(),
            "set editing-mode vi\n\"\\C-o\": vi-unix-word-rubout",
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{case}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_record_nested_inputrc_macro_in_execution_order() {
    let inputrc = "\"\\C-o\": \"\\C-pz\"\n\"\\C-p\": \"xy\"\n";
    for (name, keys, expected) in [
        (
            "nested execution order",
            b"\x18(\x0f\x18)\x18e\r".as_slice(),
            "xyzxyzxyxyz",
        ),
        (
            "nested around movement",
            b"\x18(\x0f\x01Q\x18)\x18e\r".as_slice(),
            "QQxyzxyxyzxyz",
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{editor} {name}: {output:?}"
            );
            assert_eq!(bell_count(output), 0, "{editor} {name}: {output:?}");
        }
    }
}

#[test]
fn bash_and_sushline_execute_vi_word_alias_groups_as_bigword_motions() {
    // GNU alias groups share one identity executing the big-word motion,
    // whatever spelling the binding spec used; singleton small-word
    // names keep their own motion. Backward case: from the last char of
    // "foo bar.baz", big lands at index 4, small at index 8.
    let backward_cases = [
        ("vi-bword", "foo Xbar.baz"),
        ("vi-bWord", "foo Xbar.baz"),
        ("vi-backward-bigword", "foo Xbar.baz"),
        ("VI-BWORD", "foo Xbar.baz"),
        ("vi-backward-word", "foo bar.Xbaz"),
    ];
    for (spec, expected) in backward_cases {
        let inputrc = format!("set editing-mode vi\nset keymap vi-command\n\"\\C-o\": {spec}\n");
        let keys = b"foo bar.baz\x1b\x0fiX\r";
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
        for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{spec} {editor}: {output:?}"
            );
        }
    }
    // End case: from index 0 of "baz.bar foo", big ends at index 6,
    // small at index 2; `aX` inserts after the landing char.
    let end_cases = [
        ("vi-eword", "baz.barX foo"),
        ("vi-eWord", "baz.barX foo"),
        ("vi-end-bigword", "baz.barX foo"),
        ("vi-end-word", "bazX.bar foo"),
    ];
    for (spec, expected) in end_cases {
        let inputrc = format!("set editing-mode vi\nset keymap vi-command\n\"\\C-o\": {spec}\n");
        let keys = b"baz.bar foo\x1b0\x0faX\r";
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
        for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{spec} {editor}: {output:?}"
            );
        }
    }
    // Forward case: from index 0, big lands at index 8, small at index 4.
    let forward_cases = [
        ("vi-fword", "baz.bar Xfoo"),
        ("vi-fWord", "baz.bar Xfoo"),
        ("vi-forward-bigword", "baz.bar Xfoo"),
        // GNU small forward-word stops at the punctuation run (index 3).
        ("vi-forward-word", "bazX.bar foo"),
    ];
    for (spec, expected) in forward_cases {
        let inputrc = format!("set editing-mode vi\nset keymap vi-command\n\"\\C-o\": {spec}\n");
        let keys = b"baz.bar foo\x1b0\x0fiX\r";
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
        for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{spec} {editor}: {output:?}"
            );
        }
    }
}

#[test]
fn bash_and_sushline_record_vi_change_from_inputrc_macro() {
    // Measured Bash 5.3 PTY behavior: C-o's `iX ESC` expansion becomes the
    // latest vi change, so dot repeats X rather than the earlier physical A.
    let inputrc = "set editing-mode vi\nset keymap vi-command\n\"\\C-o\": \"iX\\C-[\"\n";
    let keys = b"A\x1b\x0f.\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
        assert_eq!(
            accepted_line(output).as_deref(),
            Some("XXA"),
            "{editor}: {output:?}"
        );
        assert_eq!(bell_count(output), 0, "{editor}: {output:?}");
    }
}

#[test]
fn bash_and_sushline_ignore_numeric_arguments_before_inputrc_macro_expansion() {
    let macros = [
        ("simple", r#""\C-xm": "ab""#, "abZ"),
        ("compound", r#""\C-xm": "a\C-bX""#, "XZa"),
    ];
    let arguments = [
        ("M-2", b"\x1b2".as_slice()),
        ("M-0", b"\x1b0".as_slice()),
        ("sign-only M-minus", b"\x1b-".as_slice()),
    ];

    for (macro_name, inputrc, expected) in macros {
        let mut contexts = Vec::new();
        let mut keys_rows = Vec::new();
        for (argument_name, argument) in arguments {
            let mut keys = argument.to_vec();
            keys.extend_from_slice(b"\x18mZ\r");
            contexts.push(format!("{macro_name} {argument_name}"));
            keys_rows.push(keys);
        }
        let batched = contexts
            .iter()
            .zip(keys_rows)
            .map(|(context, keys)| BatchedEditingCase {
                context: context.as_str(),
                keys,
                expected: expected.as_bytes(),
                expected_bells: Some(0),
            })
            .collect::<Vec<_>>();
        assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
    }
}

#[test]
fn sushline_keyboard_macro_call_while_recording_does_not_recurse() {
    require_oracle_host();
    for (keys, expected) in [
        (b"\x18(a\x18e\x18)\x18e\r".as_slice(), "a"),
        (b"\x18(a\x18)\x18(\x18eB\x18)\x18e\r".as_slice(), "aB"),
    ] {
        let sushline = run_sushline_harness(keys);

        assert_eq!(
            accepted_line(&sushline),
            Some(expected.to_string()),
            "keys={keys:?}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_execute_named_command() {
    let inputrc = r#""\C-o": execute-named-command"#;
    let keys = b"abc\x0fbeginning-of-line\rX\r";
    let bash = run_bash_readline_with_bindings(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_eq!(
        accepted_line(&bash),
        Some("Xabc".to_string()),
        "Bash: {bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabc".to_string()),
        "Sushline: {sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_complete_named_command_names() {
    if !host_carries_measured_release() {
        eprintln!(
            "Named command completion was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let cases = [
        b"abc\x1bxbegin\tline\rX\r".as_slice(),
        b"abc\x1bxbegin line\rX\r".as_slice(),
    ];
    let contexts = cases
        .iter()
        .map(|keys| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, keys)| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.to_vec(),
            expected: b"Xabc",
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_list_named_command_candidates() {
    for (label, keys, accepted, prefix, expected_rows) in [
        (
            "Ambiguous named-command listing",
            b"abc\x1bxbeginning-of-\tline\rX\r".as_slice(),
            "Xabc",
            "beginning-of-",
            &["beginning-of-history  beginning-of-line"][..],
        ),
        (
            "Named-command end-of listing",
            b"abc\x1bxend-of-\tline\rX\r".as_slice(),
            "abcX",
            "end-of-",
            &["end-of-history  end-of-line"][..],
        ),
    ] {
        assert_named_command_listing_case(label, keys, accepted, prefix, expected_rows);
    }
}

#[test]
fn bash_readline_and_sushline_complete_export_named_command_prefix() {
    if !host_carries_measured_release() {
        eprintln!("Export named-command completion was measured on Readline 8.3");
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    let keys = b"\x0fexport-\t";
    let row = "SUSHLINE_READY>!export-completions";
    for (editor, output) in named_query_outputs(keys, inputrc, &[], row) {
        assert_screen_row(editor, &output, row);
        assert_eq!(bell_count(&output), 0, "{editor} keys={keys:?}: {output:?}");
        assert!(
            !output.contains("--More--"),
            "{editor} unexpectedly paged export- completion: {output:?}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_list_named_command_prefix_candidates() {
    if !host_carries_measured_release() {
        eprintln!("Named-command prefix listing was measured on Readline 8.3");
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    for (keys, prefix, expected) in [
        (
            b"\x0fforward-\tx".as_slice(),
            "forward-",
            &[
                "forward-backward-delete-char  forward-search-history",
                "forward-byte                  forward-word",
                "forward-char",
            ][..],
        ),
        (
            b"\x0fhistory-search-\tx".as_slice(),
            "history-search-",
            &["history-search-backward  history-search-forward"][..],
        ),
    ] {
        let stop_row = format!("{READY_PROMPT}!{prefix}x");
        for (editor, output) in named_query_outputs(keys, inputrc, &[], &stop_row) {
            assert_screen_row(editor, &output, &stop_row);
            assert_named_command_listing_rows(editor, &output, keys, prefix, expected);
        }
    }
}

#[test]
fn bash_readline_and_sushline_list_empty_named_command_candidates_without_confirmation() {
    if !host_carries_measured_release() {
        eprintln!("Empty named-command listing was measured on Readline 8.3");
        return;
    }
    let keys = b"abc\x1bx\t\rX\r";
    let inputrc = "set page-completions off\n";
    for (name, output) in [
        ("Bash", run_bash_readline_with_inputrc_file(keys, inputrc)),
        ("Sushline", run_sushline_harness_with_inputrc(keys, inputrc)),
    ] {
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("abcX"),
            "{name} keys={keys:?}: {output:?}"
        );
        assert_eq!(bell_count(&output), 0, "{name} keys={keys:?}: {output:?}");
        assert!(
            !output.contains("Display all"),
            "{name} asked to confirm the candidate list: {output:?}"
        );
        for candidate in ["beginning-of-history", "beginning-of-line"] {
            assert!(
                output.contains(candidate),
                "{name} did not list {candidate}: {output:?}"
            );
        }
    }
}

/// GNU's completion pager treats `n` and `q` alike: both stop listing and
/// leave the caller ready for the next input. Sushline used to advance pages
/// on `n`, which kept the pager alive until the PTY deadline.
#[test]
fn bash_readline_and_sushline_stop_completion_pager_on_n_or_q() {
    if !host_carries_measured_release() {
        eprintln!("Completion pager quit keys were measured on Readline 8.3");
        return;
    }
    for answer in [b"n".as_slice(), b"q".as_slice()] {
        let mut after_answer = answer.to_vec();
        after_answer.extend_from_slice(b"\rX\r");
        let steps = [
            ("SUSHLINE_READY>", b"\x1bx\t".as_slice()),
            ("--More--", after_answer.as_slice()),
        ];
        for (name, output) in [
            ("Bash", run_bash_readline_steps_with_inputrc(&steps, "")),
            (
                "Sushline",
                run_sushline_harness_steps_with_inputrc(&steps, ""),
            ),
        ] {
            let context = format!("{name} answer={answer:?}: {output:?}");
            assert_eq!(accepted_line(&output).as_deref(), Some("X"), "{context}");
            assert_eq!(output.matches("--More--").count(), 1, "{context}");
            assert_eq!(bell_count(&output), 0, "{context}");
        }
    }
}

/// A command-name completion with no match rings once per TAB/SPACE on both
/// editors; the later unknown-name submission rings once more. Accepted lines
/// are identical; only the paired bell counts distinguish the behavior.
#[test]
fn bash_readline_and_sushline_ring_on_failed_named_command_completion() {
    if !host_carries_measured_release() {
        eprintln!("Failed named-completion bells were measured on Readline 8.3");
        return;
    }
    let cases = [
        (b"abc\x1bxzzz\t\rX\r".as_slice(), 2),
        (b"abc\x1bxzzz\t\t\t\rX\r".as_slice(), 4),
        (b"abc\x1bxzzz \t\rX\r".as_slice(), 3),
    ];
    let contexts = cases
        .iter()
        .map(|(keys, _)| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, bells))| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.to_vec(),
            expected: b"abcX",
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_redispatch_named_invoking_keys() {
    assert_named_invoking_key_cases(
        "",
        &[
            (b"\x1bxdigit-argument\rX\r", "xX"),
            (b"\x1bxdigit-argument\r\r", "x"),
            (b"\x1bxdigit-argument\r3X\r", "x3X"),
            (b"\x1bxdigit-argument\r-X\r", "x-X"),
            (b"\x1b0\x1bxdigit-argument\rX\r", "X"),
            (b"\x1b2\x1bxdigit-argument\rX\r", "xxX"),
            (b"\x1b3\x1bxdigit-argument\rY\r", "xxxY"),
            (b"\x1bxself-insert\rY\r", "xY"),
            (b"\x1bxself-insert\r\r", "x"),
            (b"\x1bxself-insert\r3Y\r", "x3Y"),
            (b"\x1bxself-insert\r-Y\r", "x-Y"),
            (b"\x1b2\x1bxself-insert\rY\r", "xxY"),
            (b"\x1b-\x1bxself-insert\rY\r", "Y"),
            (b"\x1b0\x1bxself-insert\rY\r", "Y"),
            (b"\x1b3\x1bxself-insert\rYZ\r", "xxxYZ"),
        ],
    );
    let digit_inputrc = r#""5": execute-named-command
"0": execute-named-command"#;
    assert_named_invoking_key_cases(
        digit_inputrc,
        &[
            (b"5digit-argument\rX\r", "XXXXX"),
            (b"0digit-argument\rX\r", ""),
            (b"5digit-argument\r3X\r", &"X".repeat(53)),
        ],
    );
}

/// An empty execute-named-command name is a silent no-op on Readline 8.3:
/// the original line is accepted with no bell, while an unknown non-empty name
/// rings exactly once. Both editors are compared on accepted line and bells.
#[test]
fn bash_readline_and_sushline_empty_named_command_name_is_silent() {
    if !host_carries_measured_release() {
        eprintln!(
            "Named command empty name was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let cases = [
        (b"abc\x1bx\r\r".as_slice(), "abc", 0),
        (b"abc\x1bxno-such-cmd-xyz\r\r".as_slice(), "abc", 1),
        (b"\x1bx\rX\r".as_slice(), "X", 0),
    ];
    let contexts = cases
        .iter()
        .map(|(keys, _, _)| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected, bells))| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), "", &[], &batched);
}

/// A named self-insert inserts the byte that opened the prompt literally,
/// even when that byte is bound to another command. Pinned on Readline 8.3
/// with Ctrl-O bound to execute-named-command: 0x0f is the invoking byte.
#[test]
fn bash_readline_and_sushline_insert_bound_named_self_insert_key_literally() {
    if !host_carries_measured_release() {
        eprintln!(
            "Bound named self-insert was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    let cases = [
        (b"\x0fself-insert\rY\r".as_slice(), "\u{f}Y"),
        (b"\x0fself-insert\r\r".as_slice(), "\u{f}"),
    ];
    let contexts = cases
        .iter()
        .map(|(keys, _)| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

/// Dismissing the execute-named-command prompt without submitting a command
/// drops a pending count. Pinned on Readline 8.3 with Ctrl-G as the cancel key:
/// Ctrl-G is used as the abort key here; Escape stays in the query as raw
/// text. Both editors ring once and drop the pending count; the accepted line
/// and bell count are compared.
#[test]
fn bash_readline_and_sushline_drop_count_when_named_command_is_cancelled() {
    if !host_carries_measured_release() {
        eprintln!(
            "Named command cancel was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let cases = [
        (b"\x1b3\x1bx\x07X\r".as_slice(), "X"),
        (b"\x1b2\x1bx\x07Y\r".as_slice(), "Y"),
    ];
    let contexts = cases
        .iter()
        .map(|(keys, _)| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(1),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), "", &[], &batched);
}

#[test]
fn sushline_prefix_meta_inputrc_extension_preserves_literal_fallback() {
    require_oracle_host();
    let inputrc = "set convert-meta off\nset force-meta-prefix off\n\"\\C-o\": prefix-meta\n\"\\M-a\": beginning-of-line";
    let keys = b"abc\x0faX\r";
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_eq!(
        accepted_line(&sushline),
        Some("abcaX".to_string()),
        "{sushline}"
    );

    let overlapping_inputrc = "set convert-meta off\nset force-meta-prefix off\n\"\\C-o\": prefix-meta\n\"\\ea\\C-b\": beginning-of-line";
    let overlapping_keys = b"abc\x0facX\r";
    let sushline = run_sushline_harness_with_inputrc(overlapping_keys, overlapping_inputrc);
    assert_eq!(
        accepted_line(&sushline),
        Some("abcacX".to_string()),
        "synthetic prefix fallback should preserve its literal bytes: {sushline}"
    );

    let physical_meta_keys = b"abc\x0fa\x1bbX\r";
    let sushline = run_sushline_harness_with_inputrc(physical_meta_keys, overlapping_inputrc);
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabca".to_string()),
        "physical Meta input after the synthetic fallback should dispatch normally: {sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_match_bell_preference_directives() {
    for (case, directives, expected_visible, expected_bells) in [
        ("defaults", "", false, 1),
        ("style_none", "set bell-style none\n", false, 0),
        ("style_audible", "set bell-style audible\n", false, 1),
        ("style_visible", "set bell-style visible\n", true, 0),
        ("prefer_on", "set prefer-visible-bell on\n", true, 0),
        ("prefer_off", "set prefer-visible-bell off\n", false, 1),
        (
            "none_then_on",
            "set bell-style none\nset prefer-visible-bell on\n",
            true,
            0,
        ),
        (
            "on_then_none",
            "set prefer-visible-bell on\nset bell-style none\n",
            false,
            0,
        ),
        (
            "none_then_off",
            "set bell-style none\nset prefer-visible-bell off\n",
            false,
            1,
        ),
        (
            "off_then_none",
            "set prefer-visible-bell off\nset bell-style none\n",
            false,
            0,
        ),
        (
            "visible_then_off",
            "set bell-style visible\nset prefer-visible-bell off\n",
            false,
            1,
        ),
        (
            "off_then_visible",
            "set prefer-visible-bell off\nset bell-style visible\n",
            true,
            0,
        ),
    ] {
        let inputrc = [directives, "\"1\": do-lowercase-version\n"].concat();
        let keys = b"1\r";
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);

        for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert_eq!(
                accepted_line(output),
                Some(String::new()),
                "{editor} {case}: {output}"
            );
            assert_eq!(
                output.contains("\x1b[?5h"),
                expected_visible,
                "{editor} {case}: {output}"
            );
            assert_eq!(
                bell_count(output),
                expected_bells,
                "{editor} {case}: {output}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_match_lowercase_version_case_variant() {
    let inputrc = r#""A": do-lowercase-version"#;
    let keys = b"A\r";
    let bash = run_bash_readline_with_bindings(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_eq!(accepted_line(&bash).as_deref(), Some("a"), "Bash: {bash}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("a"),
        "Sushline: {sushline}"
    );
    assert_eq!(bell_count(&bash), 0, "Bash: {bash}");
    assert_eq!(bell_count(&sushline), 0, "Sushline: {sushline}");
}

#[test]
fn bash_readline_and_sushline_match_lowercase_version_meta_dispatch() {
    let inputrc = "set bell-style audible\nset prefer-visible-bell off\n";
    let cases = [
        (
            "meta_capitalize",
            b"hello\x01\x1bC\r".as_slice(),
            "Hello",
            0,
        ),
        ("meta_unbound", b"\x1bA\r".as_slice(), "", 1),
        ("ctrl_x_unbound", b"abc\x18UX\r".as_slice(), "abcX", 1),
        (
            "ctrl_x_direct_unbound",
            b"abc\x18qX\r".as_slice(),
            "abcX",
            1,
        ),
    ];
    let batched = cases
        .iter()
        .map(
            |(context, keys, expected, expected_bells)| BatchedEditingCase {
                context,
                keys: keys.to_vec(),
                expected: expected.as_bytes(),
                expected_bells: Some(*expected_bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_readline_and_sushline_accept_same_abort_command() {
    let inputrc = r#""\C-o": abort"#;
    let keys = b"abc\x0fX\r";
    let bash = run_bash_readline_with_bindings(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
    assert_eq!(
        bell_count(&sushline),
        bell_count(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_preserve_line_through_clear_and_redraw_commands() {
    for command in ["clear-screen", "clear-display", "redraw-current-line"] {
        let inputrc = format!(r#""\C-o": {command}"#);
        let keys = b"abc\x0fX\r";
        let bash = run_bash_readline_with_bindings(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "command={command}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_editing_mode_switch_commands() {
    let vi_inputrc = r#""\C-o": vi-editing-mode"#;
    let vi_keys = b"abc\x0f\x1b0iX\r";
    let bash = run_bash_readline_with_bindings(vi_keys, vi_inputrc);
    let sushline = run_sushline_harness_with_inputrc(vi_keys, vi_inputrc);
    assert_eq!(
        accepted_line(&bash),
        Some("Xabc".to_string()),
        "Bash vi switch: {bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabc".to_string()),
        "Sushline vi switch: {sushline}"
    );

    let emacs_inputrc = r#"set editing-mode vi
"\C-o": emacs-editing-mode"#;
    let emacs_keys = b"abc\x0f\x01X\r";
    let bash = run_bash_readline_with_inputrc_file(emacs_keys, emacs_inputrc);
    let sushline = run_sushline_harness_with_inputrc(emacs_keys, emacs_inputrc);
    assert_eq!(
        accepted_line(&bash),
        Some("Xabc".to_string()),
        "Bash emacs switch: {bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabc".to_string()),
        "Sushline emacs switch: {sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_csi_skip_commands_consume_the_sequence() {
    // GNU binds `\e[` to skip-csi-sequence and `\eO` to arrow-key-prefix by
    // default. Feed each editor a full escape sequence under those defaults:
    // both must discard it and accept the following text.
    let cases = [
        ("skip-csi-sequence", &b"\x1b[1;5CX\r"[..]),
        ("arrow-key-prefix", &b"\x1bOAX\r"[..]),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: b"X",
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases_unpinned_bells(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_unbound_csi_sequences_consume_the_keymap_miss() {
    // A CSI prefix that is live in the keymap but has no matching leaf is a
    // keymap miss: GNU rings once, discards the live prefix and the first
    // byte that failed lookup, then processes the remaining input normally.
    let cases = [
        ("two_digits", &b"\x1b[99~"[..], "abc9~X"),
        ("double_z", &b"\x1b[ZZ"[..], "abcZX"),
        ("one_one_tilde", &b"\x1b[11~"[..], "abc~X"),
        ("semicolon", &b"\x1b[;"[..], "abcX"),
    ];
    let batched = cases
        .iter()
        .map(|(context, seq, expected)| {
            let mut keys = b"abc".to_vec();
            keys.extend_from_slice(seq);
            keys.extend_from_slice(b"X\r");
            BatchedEditingCase {
                context,
                keys,
                expected: expected.as_bytes(),
                expected_bells: Some(1),
            }
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_forward_backward_delete_char_numeric_arguments_match_bash_5_3() {
    // Bash 5.3 PTY accepted-line observations at an interior point and EOL.
    let inputrc = r#""\C-o": forward-backward-delete-char"#;
    let cases = [
        (
            "interior_positive",
            b"abcdef\x01\x06\x06\x1b3\x0f\r".as_slice(),
            "abf",
        ),
        (
            "interior_zero",
            b"abcdef\x01\x06\x06\x1b0\x0f\r".as_slice(),
            "abcdef",
        ),
        (
            "interior_negative",
            b"abcdef\x01\x06\x06\x1b-1\x0f\r".as_slice(),
            "acdef",
        ),
        (
            "interior_overrun",
            b"abcdef\x01\x06\x06\x1b5\x0f\r".as_slice(),
            "ab",
        ),
        (
            "interior_uncounted",
            b"abcdef\x01\x06\x06\x0f\r".as_slice(),
            "abdef",
        ),
        ("eol_positive", b"abcdef\x1b3\x0f\r".as_slice(), "abc"),
        ("eol_zero", b"abcdef\x1b0\x0f\r".as_slice(), "abcdef"),
        ("eol_negative", b"abcdef\x1b-1\x0f\r".as_slice(), "abcdef"),
        ("eol_uncounted", b"abcdef\x0f\r".as_slice(), "abcde"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_readline_and_sushline_forward_backward_delete_char_counted_kills_for_yank() {
    // Bash 5.3 PTY observations measure counted kill-ring restoration separately
    // from accepted-line deletion, with uncounted interior and EOL controls.
    let inputrc = r#""\C-o": forward-backward-delete-char"#;
    for (name, keys, expected) in [
        (
            "interior_positive",
            b"abcdef\x01\x06\x06\x1b3\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "interior_negative",
            b"abcdef\x01\x06\x06\x1b-1\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "eol_positive",
            b"abcdef\x1b3\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "eol_negative",
            b"abcdef\x1b-1\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "zero",
            b"abcdef\x01\x06\x06\x1b0\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "interior_uncounted",
            b"abcdef\x01\x06\x06\x0f\x19\r".as_slice(),
            "abdef",
        ),
        ("eol_uncounted", b"abcdef\x0f\x19\r".as_slice(), "abcde"),
    ] {
        let bash = run_bash_readline_with_bindings(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "Bash {name}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "Sushline {name}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_forward_backward_delete_char_deletes_backward_in_overwrite_mode() {
    let inputrc = r#""\C-o": forward-backward-delete-char
"\C-p": overwrite-mode"#;
    let cases = [
        (
            "overwrite_mode_sanity",
            b"abcd\x01\x10X\r".as_slice(),
            "Xbcd",
        ),
        ("uncounted_eol", b"abcd\x10\x0f\r".as_slice(), "abc"),
        ("counted_eol", b"abcd\x10\x1b2\x0f\r".as_slice(), "ab"),
        (
            "negative_interior",
            b"abcd\x01\x06\x06\x10\x1b-1\x0f\r".as_slice(),
            "acd",
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_readline_and_sushline_tab_insert_numeric_arguments_match_bash_5_3() {
    // Bash 5.3 PTY comparison checks accepted bytes, not TAB display expansion.
    let inputrc = r#""\C-o": tab-insert"#;
    let cases = [
        ("positive", b"a\x1b3\x0fb\r".as_slice(), "a\t\t\tb"),
        ("zero", b"a\x1b0\x0fb\r".as_slice(), "ab"),
        ("negative", b"a\x1b-\x0fb\r".as_slice(), "ab"),
        ("uncounted", b"a\x0fb\r".as_slice(), "a\tb"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_readline_and_sushline_accept_same_multidigit_numeric_self_insert() {
    // A multi-digit argument (M-1 M-0) repeats like the single-digit form in
    // the tested Bash 5.3 PTY fixtures: the second meta-digit chains onto
    // the pending argument instead of breaking dispatch. Runtime observation,
    // not GNU source proof.
    let keys = b"\x1b1\x1b0x\r";
    let bash = run_bash_readline(keys);
    let sushline = run_sushline_harness(keys);

    assert_bash_sushline_line_and_bells(
        stringify!(bash_readline_and_sushline_accept_same_multidigit_numeric_self_insert),
        "xxxxxxxxxx",
        0,
        &bash,
        &sushline,
    );
}

#[test]
fn bash_and_sushline_draw_the_pending_numeric_argument_in_place_of_the_prompt() {
    assert_pending_argument_case(
        b"\x1b3\r",
        None,
        "(arg: 3)",
        "(arg: 3)",
        "the indicator must take the place of the prompt",
    );
}

/// A leading zero is an argument of its own.
///
/// The digit zero starts an argument of zero, and the indicator carries it
/// like any other value.
#[test]
fn bash_and_sushline_draw_the_zero_pending_numeric_argument() {
    assert_pending_argument_case(
        b"\x1b0\r",
        None,
        "(arg: 0)",
        "(arg: 0)",
        "the indicator must carry the pending argument",
    );
}

/// The indicator grows with the pending argument.
#[test]
fn bash_and_sushline_draw_the_growing_pending_numeric_argument() {
    assert_pending_argument_case(
        b"\x1b3\x1b4\r",
        None,
        "(arg: 34)",
        "(arg: 34)",
        "the indicator must carry the pending argument",
    );
}

/// Pending-argument rendering: the indicator replaces the prompt or the mode
/// indicator, carries the argument's sign, and precedes the line text.
/// Grouped from single-case tests with identical setup/assert structure; each
/// row message keeps per-case failure identity.
#[test]
fn bash_and_sushline_draw_pending_arguments() {
    for (keys, inputrc, indicator, expected_row, message) in [
        (
            b"\x0f\r".as_slice(),
            Some("set bind-tty-special-chars off\n\"\\C-o\": universal-argument\n"),
            "(arg: 4)",
            "(arg: 4)",
            "the indicator must carry the universal argument",
        ),
        (
            b"\x0f\r".as_slice(),
            Some(
                "set editing-mode vi\nset show-mode-in-prompt on\n\"\\C-o\": universal-argument\n",
            ),
            "(arg: 4)",
            "(arg: 4)",
            "the indicator must take the place of the prompt",
        ),
        (
            b"abc\x1b3\r".as_slice(),
            None,
            "(arg: 3)",
            "(arg: 3) abc",
            "the line's text must follow the indicator",
        ),
        (
            b"\x1b-\r".as_slice(),
            None,
            "(arg: -1)",
            "(arg: -1)",
            "the indicator must carry the sign of the pending argument",
        ),
    ] {
        assert_pending_argument_case(keys, inputrc, indicator, expected_row, message);
    }
}

/// Numeric-argument semantics: the count saturates below 1000000 and resets on
/// overflow, universal arguments share that limit, and a negative count
/// inserts nothing in the tested Bash 5.3 PTY fixtures. Runtime observation
/// against the tested host, not GNU source proof.
#[test]
fn bash_readline_and_sushline_apply_numeric_argument_semantics() {
    let universal_inputrc = "set bind-tty-special-chars off\n\"\\C-o\": universal-argument\n";
    let mut universal_keys = vec![0x0f; 10];
    universal_keys.extend_from_slice(b"a\r");
    let cases = [
        (
            "digit argument above the limit",
            b"\x1b9999999999999\r".as_slice(),
            None,
            "999999",
            1usize,
        ),
        (
            "universal argument above the limit",
            universal_keys.as_slice(),
            Some(universal_inputrc),
            "a",
            1,
        ),
        (
            "negative numeric self insert",
            b"\x1b-\x1b1\x1b0x\r".as_slice(),
            None,
            "",
            0,
        ),
    ];
    for &(name, keys, inputrc, expected, bells) in &cases {
        let (bash, sushline) = match inputrc {
            Some(inputrc) => (
                run_bash_readline_with_inputrc_file(keys, inputrc),
                run_sushline_harness_with_inputrc(keys, inputrc),
            ),
            None => (run_bash_readline(keys), run_sushline_harness(keys)),
        };
        assert_bash_sushline_line_and_bells(name, expected, bells, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_preserve_negative_numeric_argument_after_leading_zero_digits() {
    let cases = [
        ("bare digits", b"abc\x01\x1b-01\x06X\r".as_slice(), "Xabc"),
        (
            "separate meta-digit events",
            b"abc\x05\x1b-\x1b0\x1b1\x02X\r".as_slice(),
            "abcX",
        ),
    ];
    let batched = cases
        .iter()
        .map(|&(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), "", &[], &batched);
}

#[test]
fn bash_and_sushline_match_universal_argument_digit_composition() {
    let inputrc = "set bind-tty-special-chars off\n\"\\C-o\": universal-argument\n";
    for (name, prefix, expected) in [
        (
            "universal then digit",
            b"\x0f3".as_slice(),
            "abcXdefghijklmnopqrstuvwxyz",
        ),
        (
            "repeated universal then digit",
            b"\x0f\x0f3".as_slice(),
            "abcXdefghijklmnopqrstuvwxyz",
        ),
        (
            "explicit digit then universal",
            b"\x1b3\x0f".as_slice(),
            "abcXdefghijklmnopqrstuvwxyz",
        ),
        (
            "digit after universal then universal",
            b"\x0f3\x0f".as_slice(),
            "abcXdefghijklmnopqrstuvwxyz",
        ),
        (
            "negative universal count control",
            b"\x0f-2".as_slice(),
            "Xabcdefghijklmnopqrstuvwxyz",
        ),
    ] {
        let mut keys = b"abcdefghijklmnopqrstuvwxyz\x01".to_vec();
        keys.extend_from_slice(prefix);
        keys.extend_from_slice(b"\x06X\r");
        let bash = run_bash_readline_with_inputrc_file(&keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(&keys, inputrc);

        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "Bash {name}: {bash:?}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "Sushline {name}: {sushline:?}"
        );
        if name == "explicit digit then universal" {
            assert_eq!(bell_count(&bash), 0, "Bash {name}: {bash:?}");
            assert_eq!(bell_count(&sushline), 0, "Sushline {name}: {sushline:?}");
        }
    }
}

#[test]
fn bash_and_sushline_keep_explicit_meta_zero_count_through_universal_argument() {
    let inputrc = "set bind-tty-special-chars off\n\"\\C-o\": universal-argument\n";
    // Point starts at byte 60; the count selects where C-f leaves the sentinel.
    let cases = [
        ("explicit meta zero", b"\x1b-\x1b0".as_slice(), 50),
        ("sign only", b"\x1b-".as_slice(), 56),
        ("explicit meta digit", b"\x1b-\x1b1".as_slice(), 49),
        ("bare leading zero", b"\x1b-0".as_slice(), 60),
    ];
    let expected = cases
        .iter()
        .map(|&(_, _, position)| format!("{}X{}", "a".repeat(position), "a".repeat(60 - position)))
        .collect::<Vec<_>>();
    let batched = cases
        .iter()
        .zip(&expected)
        .map(|(&(context, prefix, _), expected)| {
            let mut keys = vec![b'a'; 60];
            keys.extend_from_slice(prefix);
            keys.extend_from_slice(b"\x0f\x06X\r");
            BatchedEditingCase {
                context,
                keys,
                expected: expected.as_bytes(),
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_reset_universal_count_on_following_minus() {
    let inputrc = "set bind-tty-special-chars off\n\"\\C-o\": universal-argument\n";
    // Point starts at byte 60; C-f applies the resulting numeric argument.
    let cases = [
        ("minus only", b"\x1b-".as_slice(), 59, 0),
        ("minus then meta zero", b"\x1b-\x1b0".as_slice(), 50, 0),
        (
            "minus meta zero then digit",
            b"\x1b-\x1b03".as_slice(),
            0,
            1,
        ),
        ("minus then bare digit", b"\x1b-3".as_slice(), 57, 0),
    ];
    let expected = cases
        .iter()
        .map(|&(_, _, position, _)| {
            format!("{}X{}", "a".repeat(position), "a".repeat(60 - position))
        })
        .collect::<Vec<_>>();
    let batched = cases
        .iter()
        .zip(&expected)
        .map(|(&(context, suffix, _, bells), expected)| {
            let mut keys = vec![b'a'; 60];
            keys.push(b'\x0f');
            keys.extend_from_slice(suffix);
            keys.extend_from_slice(b"\x06X\r");
            BatchedEditingCase {
                context,
                keys,
                expected: expected.as_bytes(),
                expected_bells: Some(bells),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_ring_for_blocked_character_motion_by_direction() {
    let inputrc = "set bind-tty-special-chars off\n\"\\C-o\": universal-argument\n";
    let a = "a".repeat(60);
    for (desc, keys, expected, bells) in [
        (
            "forward overshoot from start",
            b"\x01\x0f\x0f\x0f\x06X\r".as_slice(),
            format!("{a}X"),
            0,
        ),
        (
            "forward overshoot partway",
            b"\x02\x02\x0f\x06X\r".as_slice(),
            format!("{a}X"),
            0,
        ),
        (
            "forward fully blocked",
            b"\x0f\x06X\r".as_slice(),
            format!("{a}X"),
            1,
        ),
        (
            "backward overshoot",
            b"\x1b-\x0f\x0f\x0f\x06X\r".as_slice(),
            format!("X{a}"),
            1,
        ),
    ] {
        let mut input = a.as_bytes().to_vec();
        input.extend_from_slice(keys);
        let bash = run_bash_readline_with_inputrc_file(&input, inputrc);
        let sushline = run_sushline_harness_with_inputrc(&input, inputrc);
        for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected.as_str()),
                "{editor} {desc}: {output}"
            );
            assert_eq!(bell_count(output), bells, "{editor} {desc}: {output}");
        }
    }
}

/// Bindings/inputrc mirror cases: each row requires Sushline to accept what
/// Bash accepts. Grouped from single-case tests with identical setup/assert
/// structure; the row name keeps per-case failure identity.
#[test]
fn bash_readline_and_sushline_mirror_bound_edits() {
    for (case, keys, inputrc) in [
        (
            "bash_readline_and_sushline_accept_same_forward_byte_inside_utf8",
            "éZ\u{1}\u{f}X\r".as_bytes(),
            r#""\C-o": forward-byte"#,
        ),
        (
            "bash_readline_and_sushline_accept_same_backward_byte_inside_utf8",
            "e\u{301}x\u{2}\u{f}Y\r".as_bytes(),
            r#""\C-o": backward-byte"#,
        ),
        (
            "bash_readline_and_sushline_accept_same_vi_counted_motion",
            b"one two three\x1b03wX\r".as_slice(),
            "set editing-mode vi",
        ),
        (
            "bash_readline_and_sushline_accept_same_vi_counted_delete_motion",
            b"one two three\x1b0d2w\r".as_slice(),
            "set editing-mode vi",
        ),
        (
            "bash_readline_and_sushline_accept_same_vi_put_after_yank",
            b"abc\x1b0yyp\r".as_slice(),
            "set editing-mode vi",
        ),
        (
            "bash_readline_and_sushline_leave_vi_register_key_unbound_by_default",
            b"abc def\x1b0\"ayw\r".as_slice(),
            "set editing-mode vi",
        ),
        (
            "bash_readline_and_sushline_accept_same_vi_mark_round_trip",
            b"abc def\x1b0mlw`liX\r".as_slice(),
            "set editing-mode vi",
        ),
    ] {
        assert_bindings_mirror_case(case, keys, inputrc);
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_numeric_kill_word() {
    for keys in [
        b"one two three\x01\x1b2\x1bdX\x19\r".as_slice(),
        b"one two three\x1b-1\x1bdX\x19\r".as_slice(),
    ] {
        let bash = run_bash_readline(keys);
        let sushline = run_sushline_harness(keys);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_restore_point_after_undo_with_identical_trailing_text() {
    let cases = [
        (b"foo foo Z\x01\x1bf\x1bd\x1fX\r".as_slice(), "foo fooX Z"),
        (b"aaaZ\x01\x1b1\x04\x19\x1fX\r".as_slice(), "XaaZ"),
        (b"aaaaZ\x01\x04\x1fX\r".as_slice(), "aXaaaZ"),
        (b"aaaaZ\x01\x06\x06\x1b2\x7f\x1fX\r".as_slice(), "aaXaaZ"),
        (b"aaa\x01a\x1fX\r".as_slice(), "Xaaa"),
        (b"aba\x02a\x1fX\r".as_slice(), "abXa"),
    ];
    let contexts = cases
        .iter()
        .map(|&(keys, _)| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), "", &[], &batched);
}

#[test]
fn bash_and_sushline_group_insert_across_cursor_motion_at_group_end() {
    // GNU keeps the pending single-byte insert entry across cursor motions
    // when the next insert resumes at the end of that entry's inserted span.
    let cases = [
        ("end_motion_then_insert", b"aaa\x05a\x1fX\r".as_slice(), "X"),
        (
            "motion_out_and_back_then_insert",
            b"aaa\x01\x05a\x1fX\r".as_slice(),
            "X",
        ),
        (
            "back_and_forward_then_insert",
            b"aaa\x02\x06a\x1fX\r".as_slice(),
            "X",
        ),
        (
            "repeated_end_motion_then_insert",
            b"aaa\x05\x05a\x1fX\r".as_slice(),
            "X",
        ),
        (
            "insert_motion_insert",
            b"aaa\x05a\x05a\x1fX\r".as_slice(),
            "X",
        ),
        (
            "control_insert_away_from_group_end",
            b"aaa\x05a\x02a\x1fX\r".as_slice(),
            "aaaXa",
        ),
        (
            "control_insert_at_line_start",
            b"aaa\x05\x01a\x1fX\r".as_slice(),
            "Xaaa",
        ),
    ];
    let batched = cases
        .iter()
        .map(|&(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), "", &[], &batched);
}

#[test]
fn bash_and_sushline_match_overwrite_undo_and_paste() {
    // Overwriting bytes replaces text instead of extending the pending insert
    // run, so each overwrite keeps its own undo entry even when point returns
    // to the run's end. Plain inserts at that point still join the run.
    let inputrc = "\"\\C-p\": overwrite-mode\n";
    let cases = [
        (
            "undo_capitalize_keeps_unchanged_suffix",
            b"abcd x\x01\x1bc\x1f!\r".as_slice(),
            "abcd! x",
        ),
        (
            "undo_already_uppercase_word",
            b"ABCD x\x01\x1bu\x1f!\r".as_slice(),
            "ABCD! x",
        ),
        (
            "quoted_key_extends_insert_run",
            b"ab\x16XY\x1f\r".as_slice(),
            "",
        ),
        (
            "overwrite_undo_restores_point_before_last_key",
            b"abcdef\x01\x10XY\x1fZ\r".as_slice(),
            "XZcdef",
        ),
        (
            "overwrite_then_undo_keeps_first_replacement",
            b"abcdef\x01\x06\x06\x06\x10X\x02\x06Y\x1f\r".as_slice(),
            "abcXef",
        ),
        (
            "plain_insert_control_joins_run_after_motion",
            b"abcdef\x01\x06\x06\x06X\x02\x06Y\x1f\r".as_slice(),
            "abcdef",
        ),
        (
            "paste_inserts_once_then_overwrite_resumes",
            b"abcdef\x01\x10\x1b3\x1b[200~XY\x1b[201~z\r",
            "XYzbcdef",
        ),
    ];
    let batched = cases
        .iter()
        .map(|&(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_readline_and_sushline_yank_ignores_numeric_argument() {
    // Consecutive C-u kills coalesce into one kill-ring entry here; this
    // fixture pins that coalesced-text yank, not multi-entry ring selection.
    for (desc, prefix) in [
        ("uncounted", b"".as_slice()),
        ("zero", b"\x1b0".as_slice()),
        ("one", b"\x1b1".as_slice()),
        ("two", b"\x1b2".as_slice()),
        ("negative_one", b"\x1b-\x1b1".as_slice()),
    ] {
        let mut keys = b"one\x15two\x15".to_vec();
        keys.extend_from_slice(prefix);
        keys.push(0x19);
        keys.push(b'\r');
        let bash = run_bash_readline(&keys);
        let sushline = run_sushline_harness(&keys);

        assert_eq!(
            accepted_line(&bash),
            Some("twoone".to_string()),
            "{desc}: {bash}"
        );
        println!(
            "{desc}: bash bells={} sush bells={}",
            bell_count(&bash),
            bell_count(&sushline)
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_yank_ignores_numeric_argument_with_distinct_kill_entries() {
    // C-f at end of `two` separates the two C-u kills, making their ring
    // entries distinct; Bash rings once for that failed forward motion.
    // Every tested C-y prefix yanks only the newest entry, `two`.
    let cases = [
        ("uncounted", b"".as_slice()),
        ("zero", b"\x1b0".as_slice()),
        ("one", b"\x1b1".as_slice()),
        ("two", b"\x1b2".as_slice()),
        ("negative_one", b"\x1b-\x1b1".as_slice()),
    ];
    let batched = cases
        .iter()
        .map(|&(context, prefix)| {
            let mut keys = b"one\x15two\x06\x15".to_vec();
            keys.extend_from_slice(prefix);
            keys.extend_from_slice(b"\x19X\r");
            BatchedEditingCase {
                context,
                keys,
                expected: b"twoX",
                expected_bells: Some(1),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_yank_pop_ignores_numeric_argument() {
    // The two failed C-f motions separate the C-u kills and ring twice.
    // C-y yanks `three`; Meta-y must rotate to `two`, not leave `Xthree`.
    let cases = [
        ("uncounted", b"".as_slice()),
        ("zero", b"\x1b0".as_slice()),
        ("two", b"\x1b2".as_slice()),
        ("nine", b"\x1b9".as_slice()),
        ("negative_one", b"\x1b-\x1b1".as_slice()),
    ];
    let batched = cases
        .iter()
        .map(|&(context, prefix)| {
            let mut keys = b"one\x15two\x06\x15three\x06\x15X\x19".to_vec();
            keys.extend_from_slice(prefix);
            keys.extend_from_slice(b"\x1by\r");
            BatchedEditingCase {
                context,
                keys,
                expected: b"Xtwo",
                expected_bells: Some(2),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), "", &[], &batched);
}

/// Yank-pop cycles the kill ring, invalidates at its boundaries, and handles
/// an empty ring exactly as Bash does.
#[test]
fn bash_readline_and_sushline_yank_pop_matches_bash() {
    let inputrc = r#""\C-]": yank-pop"#;
    for keys in [
        b"one\x15two\x15three\x15X\x19\x1d\x1d\r".as_slice(),
        b"one\x15two\x15X\x19\x02\x1d\r".as_slice(),
        b"one\x15two\x15X\x19Y\x1d\r".as_slice(),
        b"one\x15two\x15X\x19\x1b2\x1d\r".as_slice(),
        b"abc\x15\x0bX\x19\r".as_slice(),
        b"abc\x15X\x0bY\x19\r".as_slice(),
        b"abc\x15X\x19\x0b\x1d\r".as_slice(),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_coalesce_mixed_direction_kills() {
    for keys in [
        b"one two three\x1bb\x1b\x7f\x1bdX\x19\r".as_slice(),
        b"one two three\x01\x1bd\x1b\x7fX\x19\r".as_slice(),
        b"abc def\x01\x06\x06\x0b\x18\x7fX\x19\r".as_slice(),
        b"abc def\x1bb\x18\x7f\x0bX\x19\r".as_slice(),
    ] {
        let bash = run_bash_readline(keys);
        let sushline = run_sushline_harness(keys);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_copy_commands_update_kill_ring_same_way() {
    for (inputrc, keys) in [
        (
            r#""\C-o": copy-forward-word"#,
            b"one two three\x01\x0f\x0fX\x19\r".as_slice(),
        ),
        (
            r#""\C-o": copy-backward-word"#,
            b"one two three\x0f\x0fX\x19\r".as_slice(),
        ),
        (
            r#""\C-o": copy-backward-word"#,
            b"one two three\x02\x0fX\x19\r".as_slice(),
        ),
        (
            r#""\C-o": copy-forward-word"#,
            b"one two three\x01\x0f\x06\x0fX\x19\r".as_slice(),
        ),
        (
            r#""\C-o": copy-forward-word"#,
            b"one two three\x01\x0fY\x0fX\x19\r".as_slice(),
        ),
        (
            "\"\\C-o\": copy-forward-word\n\"\\C-]\": yank-pop",
            b"one two three\x01\x0f\x15X\x19\x1d\r".as_slice(),
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_copy_word_commands_honor_signed_numeric_arguments() {
    let cases: &[(&str, &[u8], &str, &str, usize)] = &[
        (
            "copy-backward-word plain",
            b"",
            "copy-backward-word",
            "one/two three fourtwoX",
            0,
        ),
        (
            "copy-backward-word M-2",
            b"\x1b2",
            "copy-backward-word",
            "one/two three fourone/twoX",
            0,
        ),
        (
            "copy-backward-word M--1",
            b"\x1b-1",
            "copy-backward-word",
            "one/two three fourthreeX",
            0,
        ),
        (
            "copy-backward-word M-0",
            b"\x1b0",
            "copy-backward-word",
            "one/two three fourX",
            1,
        ),
        (
            "copy-forward-word plain",
            b"",
            "copy-forward-word",
            "one/two three fourthreeX",
            0,
        ),
        (
            "copy-forward-word M-2",
            b"\x1b2",
            "copy-forward-word",
            "one/two three fourthree fourX",
            0,
        ),
        (
            "copy-forward-word M--1",
            b"\x1b-1",
            "copy-forward-word",
            "one/two three fourtwoX",
            0,
        ),
        (
            "copy-forward-word M-0",
            b"\x1b0",
            "copy-forward-word",
            "one/two three fourX",
            1,
        ),
    ];
    for (name, argument, command, expected, expected_bells) in cases {
        let mut keys = b"one/two three four\x01".to_vec();
        keys.extend_from_slice(&[0x06; 7]);
        keys.extend_from_slice(argument);
        keys.extend_from_slice(b"\x0f\x05\x19X\r");
        let inputrc = format!(r#""\C-o": {command}"#);
        let bash = run_bash_readline_with_bindings(&keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(&keys, &inputrc);
        let expected = Some((*expected).to_string());

        assert_eq!(accepted_line(&bash), expected, "{name}: Bash");
        assert_eq!(accepted_line(&sushline), expected, "{name}: Sushline");
        assert_eq!(bell_count(&bash), *expected_bells, "{name}: Bash");
        assert_eq!(bell_count(&sushline), *expected_bells, "{name}: Sushline");
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_character_search_commands() {
    for (command, keys) in [
        ("character-search", b"abcabc\x01\x0fcX\r".as_slice()),
        ("character-search-backward", b"abcabc\x0fbX\r".as_slice()),
    ] {
        let inputrc = format!(r#""\C-o": {command}"#);
        let bash = run_bash_readline_with_bindings(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "command={command}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_vi_completion_bindings() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("alpha"), "").expect("write alpha fixture");
    fs::write(dir.path().join("alpine"), "").expect("write alpine fixture");
    let inputrc = "set editing-mode vi\nset completion-query-items 999";

    for key in *b"*=\\" {
        let typed = format!("{}/al\x1b{}\r", dir.path().display(), key as char);
        let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "key={key:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_direct_vi_complete_binding() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("alpha"), "").expect("write alpha fixture");
    fs::write(dir.path().join("alpine"), "").expect("write alpine fixture");
    let inputrc = "set editing-mode vi\nset completion-query-items 999\nset keymap vi-command\n\"*\": vi-complete";
    let typed = format!("{}/al\x1b*\r", dir.path().display());
    let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), inputrc);
    let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);
    let path = dir.path().display();
    let expected = format!("{path}/alpha {path}/alpine ");

    assert_eq!(
        accepted_line(&bash).as_deref(),
        Some(expected.as_str()),
        "Bash: {bash}"
    );
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some(expected.as_str()),
        "Sushline: {sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_repeat_vi_change_across_reads() {
    // GNU replays the completed change across reads: `x` on the first line
    // arms `.` for the next line instead of leaving it unbound.
    let keys = b"abc\x1b0x\rdef\x1b0.\r";
    let inputrc = "set editing-mode vi";
    let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(keys, inputrc, &[]);
    let sushline = run_sushline_harness_two_reads_with_inputrc_and_history(keys, inputrc, &[]);

    assert_eq!(
        accepted_numbered_line(&sushline, 1),
        accepted_numbered_line(&bash, 1),
        "first read\nbash={bash}\nsushline={sushline}"
    );
    assert_eq!(
        accepted_numbered_line(&bash, 1),
        Some("bc".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_numbered_line(&sushline, 2),
        accepted_numbered_line(&bash, 2),
        "second read\nbash={bash}\nsushline={sushline}"
    );
    assert_eq!(
        accepted_numbered_line(&bash, 2),
        Some("ef".to_string()),
        "{bash}"
    );
}

#[test]
fn bash_readline_and_sushline_accept_same_named_word_rubout_commands() {
    for (command, keys) in [
        ("backward-kill-word", b"one/two three\x0f\r".as_slice()),
        ("unix-word-rubout", b"one/two three\x0f\r".as_slice()),
        ("unix-filename-rubout", b"one/two three\x0f\r".as_slice()),
    ] {
        let inputrc = format!(r#""\C-o": {command}"#);
        let bash = run_bash_readline_with_bindings(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "command={command}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_unix_word_rubout_numeric_arguments_match_bash_5_3() {
    let inputrc = r#""\C-o": unix-word-rubout"#;
    let prefix = b"one two three four\x01\x06\x06\x06\x06\x06\x06\x06";
    let cases: &[(&str, &[u8], &[u8], &str)] = &[
        ("plain", b"", b"\x0fX\r", "one X three four"),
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
        let bash = run_bash_readline_with_bindings(keys.as_slice(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_slice(), inputrc);
        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_string()),
            "{name}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some(expected.to_string()),
            "{name}: {sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bell_count(&bash),
            "{name}: {bash}\n{sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_unix_filename_rubout_numeric_arguments_match_bash_5_3() {
    let inputrc = r#""\C-o": unix-filename-rubout"#;
    let prefix = b"one/two three four\x01\x06\x06\x06\x06\x06\x06\x06";
    let cases: &[(&str, &[u8], &str)] = &[
        ("plain", b"", "one/ three fourtwoX"),
        ("positive_two", b"\x1b2", " three fourone/twoX"),
        ("explicit_zero", b"\x1b0", "one/ three fourtwoX"),
        ("negative_one", b"\x1b-1", "one/ three fourtwoX"),
    ];
    let batched = cases
        .iter()
        .map(|(name, argument, expected)| {
            let mut keys = prefix.to_vec();
            keys.extend_from_slice(argument);
            keys.extend_from_slice(b"\x0f\x05\x19X\r");
            BatchedEditingCase {
                context: name,
                keys,
                expected: expected.as_bytes(),
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

/// Vi word and match motions, composed counts, and the cursor left after an
/// operator all mirror Bash.
#[test]
fn bash_readline_and_sushline_accept_same_vi_motions_and_operators() {
    let inputrc = "set editing-mode vi";
    for keys in [
        b"one two\x1b0wiX\r".as_slice(),
        b"one-two three\x1b0wiX\r".as_slice(),
        b"one-two three\x1b0eiX\r".as_slice(),
        b"one-two three\x1b$b iX\r".as_slice(),
        b"one-two three\x1b0WiX\r".as_slice(),
        b"one-two three\x1b0EiX\r".as_slice(),
        b"one-two three\x1b$BiX\r".as_slice(),
        b"  one two\x1b0^iX\r".as_slice(),
        b"abcdef\x1b03|iX\r".as_slice(),
        b"a(b[c]d)e\x1b0f(%iX\r".as_slice(),
        b"a(b[c]d)e\x1b0f[%iX\r".as_slice(),
        b"one two three four\x1b02d2w\r".as_slice(),
        b"one two three\x1b0dwiX\r".as_slice(),
        b"one two\x1b0cWXY\x1b\r".as_slice(),
        b"one two\x1b0ywp\r".as_slice(),
        b"one two\x1b0yWp\r".as_slice(),
    ] {
        let bash = run_bash_readline_with_bindings(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

/// Paired Bash 5.3 PTY cases for GNU numeric counts on vi `r`.
///
/// These pin the counted replacements, end-of-line clamping, the point left on
/// the last replaced character, the empty-line bell, and one undo entry.
#[test]
fn bash_readline_and_sushline_accept_same_vi_counted_replace() {
    let inputrc = "set editing-mode vi";
    let cases: &[(&str, &[u8], &str, usize)] = &[
        ("count_three", b"abcdef\x1b03rX\r", "XXXdef", 0),
        ("count_past_end", b"abcdef\x1b010rX\r", "XXXXXX", 0),
        (
            "count_past_end_after_motion",
            b"abcde\x1b0l10rX\r",
            "aXXXX",
            0,
        ),
        ("clamped_at_eol", b"abcde\x1b$3rX\r", "abcdX", 0),
        ("eol_uncounted", b"abcde\x1b$rX\r", "abcdX", 0),
        ("point_on_last_replaced", b"abcdef\x1b03rXx\r", "XXdef", 0),
        (
            "point_after_last_replaced",
            b"abcdef\x1b03rXlx\r",
            "XXXef",
            0,
        ),
        ("empty_line", b"\x1b3rX\r", "", 1),
        ("failed_then_undo", b"\x1b3rXu\r", "", 1),
        ("failed_then_two_undos", b"\x1b3rXuu\r", "", 2),
        ("failed_then_undo_all", b"\x1b3rXU\r", "", 1),
        ("failed_uncounted_then_undo", b"\x1brXu\r", "", 1),
        ("redo", b"abc\x1b0rx.\r", "xbc", 0),
        ("undo", b"abcdef\x1b03rXu\r", "abcdef", 0),
    ];
    let batched = cases
        .iter()
        .map(|(name, keys, expected, bells)| BatchedEditingCase {
            context: name,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_replace_whole_multibyte_character() {
    // GNU vi `r` consumes one whole character as the replacement key and
    // replaces whole characters in the line, even when the PTY delivers the
    // replacement bytes one at a time. These pin only the measured forms.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("single", "abc\x1b0rあ\r", "あbc", 0),
        ("counted_two", "abc\x1b02rあ\r", "ああc", 0),
        ("at_eol", "abc\x1b$rあ\r", "abあ", 0),
        ("redo", "abc\x1b0rあ.\r", "あbc", 0),
        ("undo", "abc\x1b02rあu\r", "abc", 0),
        ("four_byte", "abc\x1b0r𝄞\r", "𝄞bc", 0),
        ("mixed_width", "aéllo\x1b0r日\r", "日éllo", 0),
        ("ascii_replacement", "aéllo\x1b0rX\r", "Xéllo", 0),
    ];
    let batched = cases
        .iter()
        .map(|(desc, keys, expected, bells)| BatchedEditingCase {
            context: desc,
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

/// Paired Bash 5.3 PTY cases for GNU numeric counts on vi `s`.
///
/// These pin the counted deletions, end-of-line clamping, the empty-line bell,
/// and one undo entry for the deletion and its following insert.
#[test]
fn bash_readline_and_sushline_accept_same_vi_counted_subst() {
    let inputrc = "set editing-mode vi";
    let cases: &[(&str, &[u8], &str, usize)] = &[
        ("count_three", b"abcdef\x1b03sXY\x1b\r", "XYdef", 0),
        (
            "count_past_end_after_motion",
            b"abcde\x1b0l10sXY\x1b\r",
            "aXY",
            0,
        ),
        ("clamped_at_eol", b"abcde\x1b$3sXY\x1b\r", "abcdXY", 0),
        ("eol_uncounted", b"abcde\x1b$sXY\x1b\r", "abcdXY", 0),
        ("empty_line", b"\x1b3sXY\x1b\r", "XY", 1),
        ("undo", b"abcdef\x1b03sXY\x1bu\r", "abcdef", 0),
    ];
    for (name, keys, expected_line, expected_bells) in cases {
        let bash = run_bash_readline_with_bindings(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        let expected_line = Some((*expected_line).to_string());

        assert_eq!(accepted_line(&bash), expected_line, "{name}: Bash: {bash}");
        assert_eq!(
            accepted_line(&sushline),
            expected_line,
            "{name}: Sushline: {sushline}"
        );
        assert_eq!(bell_count(&bash), *expected_bells, "{name}: Bash: {bash}");
        assert_eq!(
            bell_count(&sushline),
            *expected_bells,
            "{name}: Sushline: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_vi_compound_redo_and_mark_failure() {
    let inputrc = "set editing-mode vi";
    for keys in [&b"abc def\x1b0cwXY\x1b.\r"[..], &b"abc\x1b`zx\r"[..]] {
        let bash = run_bash_readline_with_bindings(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_vi_put_honors_numeric_argument() {
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected) in [
        ("put_two", b"abc\x1b0yy2p\r".as_slice(), "aabcabcbc"),
        ("put_three", b"abc\x1b0yy3p\r".as_slice(), "aabcabcabcbc"),
        (
            "put_word_two",
            b"abc def\x1b0dw2p\r".as_slice(),
            "dabc abc ef",
        ),
    ] {
        let bash = run_bash_readline_with_bindings(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
    }
    let keys = b"abc\x1b0yy2P\r";
    let bash = run_bash_readline_with_bindings(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "put_before_two: bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_accept_same_vi_command_defaults() {
    let inputrc = "set editing-mode vi";
    for keys in [
        b"abc\x1b0rX\r".as_slice(),
        b"abc\x1b0RXY\x1b\r".as_slice(),
        b"abc def\x1b0D\r".as_slice(),
        b"abc def\x1b0CXY\x1b\r".as_slice(),
        b"abc def\x1b0SXY\x1b\r".as_slice(),
        b"abc def\x1b0Y$p\r".as_slice(),
        b"abc\x1b0~\r".as_slice(),
        b"abc\x1b0rXu\r".as_slice(),
        b"abc\x1b0#\r".as_slice(),
    ] {
        let bash = run_bash_readline_with_bindings(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_vi_insert_self_insert_controls() {
    let inputrc = "set editing-mode vi";
    for keys in [b"\x01\r".as_slice(), b"A\x02B\r".as_slice()] {
        let bash = run_bash_readline_with_bindings(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_reject_hidden_vi_register_named_command() {
    let inputrc = "set editing-mode vi\nset keymap vi-command\n\"Q\": execute-named-command";
    let keys = b"abc\x1b0Qvi-set-register\rax\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_eq!(accepted_line(&bash), Some("axbc".to_string()), "{bash}");
    assert_eq!(
        accepted_line(&sushline),
        Some("axbc".to_string()),
        "{sushline}"
    );
    assert_eq!(bell_count(&bash), 1, "{bash}");
    assert_eq!(bell_count(&sushline), 1, "{sushline}");
}

#[test]
fn bash_readline_and_sushline_accept_same_vi_search_from_cursor() {
    // Vi `/` (backward) and `?` (forward) skip the history cursor entry with
    // a literal query (patch 0 Bash 5.3 PTY oracle): `ESC k k` lands on
    // `beta`, so `/alpha` finds `alpha one` while `?alpha` finds `alpha
    // two`; from the end `/alpha` finds `alpha two` and `?alpha` finds
    // nothing and keeps the empty line. Emacs incremental search stays
    // inclusive; vi skips the cursor so a matching cursor finds its
    // neighbor (`ESC k k` on `alpha two` skips it: `/alpha` finds `alpha
    // one`, `?alpha` finds `alpha three`).
    let history = ["alpha one", "beta", "alpha two"];
    let inputrc = "set editing-mode vi\n";
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (keys, expected) in [
        (b"\x1b/alpha\r\r".as_slice(), "alpha two"),
        (b"\x1b/^alpha\rn\r".as_slice(), "alpha one"),
        (b"\x1b?alpha\r\r".as_slice(), ""),
        (b"\x1bkk/alpha\r\r".as_slice(), "alpha one"),
        (b"\x1bkk?alpha\r\r".as_slice(), "alpha two"),
    ] {
        contexts.push(format!("{keys:?}"));
        cases.push((keys.to_vec(), expected));
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases_seeded(&cwd, inputrc, &[], &history, &batched);
    let history = ["alpha one", "alpha two", "alpha three"];
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (keys, expected) in [
        (b"\x1bkk/alpha\r\r".as_slice(), "alpha one"),
        (b"\x1bkk?alpha\r\r".as_slice(), "alpha three"),
    ] {
        contexts.push(format!("{keys:?}"));
        cases.push((keys.to_vec(), expected));
    }
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context: context.as_str(),
            keys,
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_seeded(&cwd, inputrc, &[], &history, &batched);
}

#[test]
fn bash_readline_and_sushline_accept_same_vi_history_search() {
    let keys = b"\x0falpha\r\r";
    let inputrc = "\"\\C-o\": vi-search";
    let history = ["alpha one", "beta two"];
    let bash = run_bash_readline_with_bindings_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);

    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn vi_search_ignore_case_is_ignored_like_bash_in_utf8_locale() {
    if !c_utf8_locale_available() {
        return;
    }

    let inputrc = "set editing-mode vi\nset search-ignore-case on";
    let locale_env = [("LC_ALL", "C.UTF-8")];
    type ViSearchCase<'a> = (&'a [&'a str], &'a [u8], &'a str, bool, &'a str);
    let cases: &[ViSearchCase<'_>] = &[
        (&["ALPHA old"], b"\x1b/", "alpha", false, ""),
        (&["ÄLPHA old"], b"\x1b/", "Älpha", false, ""),
        (
            &["ALPHA old", "alpha new"],
            b"\x1b/",
            "alpha",
            true,
            "alpha new",
        ),
        (
            &["alpha old", "ALPHA new"],
            b"\x1bkk?",
            "alpha",
            false,
            "alpha old",
        ),
    ];

    for (history, prefix, query, repeat, expected) in cases {
        let mut keys = prefix.to_vec();
        keys.extend_from_slice(query.as_bytes());
        keys.push(b'\r');
        if *repeat {
            keys.push(b'n');
        }
        keys.push(b'\r');

        let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
            &keys,
            inputrc,
            history,
            &locale_env,
        );
        let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
            &keys,
            inputrc,
            history,
            &locale_env,
        );
        assert_eq!(
            accepted_line(&bash),
            Some((*expected).to_string()),
            "query={query:?} repeat={repeat}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some((*expected).to_string()),
            "query={query:?} repeat={repeat}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_vi_named_history_and_expansion_helpers() {
    let history = ["cmd one two", "cmd alpha beta"];
    for (inputrc, keys) in [
        (r#""\C-o": vi-fetch-history"#, b"\x1b2\x0f\r".as_slice()),
        (r#""\C-o": vi-yank-arg"#, b"\x0f\r".as_slice()),
        (r#""\C-o": vi-yank-arg"#, b"\x1b1\x0f\r".as_slice()),
        (r#""\C-o": vi-yank-arg"#, b"\x1b2\x0f\r".as_slice()),
    ] {
        let bash = run_bash_readline_with_bindings_and_history(keys, inputrc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "inputrc={inputrc:?}\nkeys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().to_string_lossy().into_owned();
    let env = [("HOME", home.as_str())];
    let inputrc = r#""\C-o": vi-tilde-expand"#;
    let keys = b"~/sub\x0f\r";
    let bash = run_bash_readline_with_bindings_and_env(keys, inputrc, &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(keys, inputrc, &env);

    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_handle_same_vi_eof_maybe() {
    let inputrc = "set editing-mode vi";
    let bash = run_bash_readline_eof_with_inputrc(b"\x04", inputrc);
    let sushline = run_sushline_harness_until(b"\x04", inputrc, "SUSHLINE_EOF");
    assert!(bash.contains("SUSHLINE_EOF"), "{bash}");
    assert!(sushline.contains("SUSHLINE_EOF"), "{sushline}");

    let keys = b"abc\x1b\x04\r";
    let bash = run_bash_readline_with_bindings(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_yank_pop_bell_matches() {
    let inputrc = r#""\C-]": yank-pop"#;
    for keys in [
        b"abcX\x19\x1d\r".as_slice(),
        b"one\x15two\x15X\x19\x02\x1d\r".as_slice(),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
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
        assert!(bell_count(&bash) > 0, "bash={bash}");
    }
    let keys = b"one\x15two\x15X\x19\x1d\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
    assert_eq!(
        bell_count(&sushline),
        bell_count(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_render_byte_oriented_with_output_meta() {
    if !c_utf8_locale_available() {
        return;
    }

    let valid_utf8 = b"\xc3\xa9\r";
    let invalid_byte = b"\xff\r";
    for locale in ["C", "C.UTF-8"] {
        for byte_oriented in ["off", "on"] {
            for output_meta in ["off", "on"] {
                let inputrc = format!(
                    "set convert-meta off\nset input-meta off\nset meta-flag off\nset byte-oriented {byte_oriented}\nset output-meta {output_meta}"
                );
                let env = [("LC_ALL", locale)];
                let valid_bash =
                    run_bash_readline_with_inputrc_file_and_env(valid_utf8, &inputrc, &env);
                let valid_sushline =
                    run_sushline_harness_with_inputrc_and_env(valid_utf8, &inputrc, &env);
                let escaped_valid =
                    output_meta == "off" && (locale == "C" || byte_oriented == "on");
                let expected_valid = if escaped_valid { "\\303\\251" } else { "é" };
                let expected_valid_render = format!("{READY_PROMPT}{expected_valid}");
                assert!(
                    valid_bash.contains(&expected_valid_render),
                    "Bash 5.3 {locale}, byte-oriented {byte_oriented}, output-meta {output_meta}: {valid_bash:?}"
                );
                assert!(
                    valid_sushline.contains(&expected_valid_render),
                    "Sushline {locale}, byte-oriented {byte_oriented}, output-meta {output_meta}: {valid_sushline:?}"
                );

                let expected_invalid = if output_meta == "off" { "\\377" } else { "�" };
                let invalid_bash =
                    run_bash_readline_with_inputrc_file_and_env(invalid_byte, &inputrc, &env);
                let invalid_sushline =
                    run_sushline_harness_with_inputrc_and_env(invalid_byte, &inputrc, &env);
                let expected_invalid_render = format!("{READY_PROMPT}{expected_invalid}");
                assert!(
                    invalid_bash.contains(&expected_invalid_render),
                    "Bash 5.3 {locale}, byte-oriented {byte_oriented}, output-meta {output_meta}, invalid byte: {invalid_bash:?}"
                );
                assert!(
                    invalid_sushline.contains(&expected_invalid_render),
                    "Sushline {locale}, byte-oriented {byte_oriented}, output-meta {output_meta}, invalid byte: {invalid_sushline:?}"
                );
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_quoted_insert_repeats_by_numeric_argument() {
    let cwd = tempfile::tempdir().expect("quoted insert cwd");
    let cases = [
        ("uncounted", b"".as_slice(), "a"),
        ("zero", b"\x1b0".as_slice(), ""),
        ("one", b"\x1b1".as_slice(), "a"),
        ("two", b"\x1b2".as_slice(), "aa"),
        ("three", b"\x1b3".as_slice(), "aaa"),
    ]
    .into_iter()
    .map(|(desc, prefix, expected)| {
        let mut keys = prefix.to_vec();
        keys.extend_from_slice(b"\x16a\r");
        BatchedEditingCase {
            context: desc,
            keys,
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        }
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(cwd.path(), "", &[], &cases);
}

#[test]
fn bash_readline_and_sushline_render_quoted_controls_independent_of_echo_control_setting() {
    if !c_utf8_locale_available() {
        return;
    }

    // Quoted-insert places SOH, DEL, and TAB in the line buffer without
    // dispatching them as editing commands. Bash keeps controls visible even
    // when echo-control-characters is off; TAB remains expanded at its stop.
    let keys = b"\x16\x01\x16\x7f\x16\t\r";
    for locale in ["C", "C.UTF-8"] {
        for echo_control in ["off", "on"] {
            let inputrc =
                format!("set byte-oriented off\nset echo-control-characters {echo_control}");
            let env = [("LC_ALL", locale)];
            let bash = run_bash_readline_with_inputrc_file_and_env(keys, &inputrc, &env);
            let sushline = run_sushline_harness_with_inputrc_and_env(keys, &inputrc, &env);
            let expected = format!("{READY_PROMPT}^A^?     ");
            assert!(
                bash.contains(&expected),
                "Bash 5.3 {locale}, echo-control-characters {echo_control}: {bash:?}"
            );
            assert!(
                sushline.contains(&expected),
                "Sushline {locale}, echo-control-characters {echo_control}: {sushline:?}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_blink_offscreen_matching_paren_with_horizontal_scroll() {
    use portable_pty::CommandBuilder;

    let inputrc = "set horizontal-scroll-mode on\nset blink-matching-paren on\n";
    // Type the long prefix first so the matching opener is offscreen in the
    // default 80-column PTY before the closing parenthesis triggers its blink.
    let mut before = vec![b'('];
    before.resize(101, b'a');
    let accepted = format!("({})", "a".repeat(100));
    let after = b")\r";
    let dir = tempfile::tempdir().expect("offscreen blink root");
    let inputrc_path = dir.path().join("inputrc");
    fs::write(&inputrc_path, inputrc).expect("write offscreen blink inputrc");
    let mut bash_command = CommandBuilder::new("bash");
    bash_command.env("HOME", dir.path());
    bash_command.env("HISTFILE", dir.path().join("history"));
    bash_command.env("INPUTRC", &inputrc_path);
    bash_command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#,
            READY_PROMPT
        ),
    ]);
    let bash = run_pty_paused_until(
        bash_command,
        &before,
        Duration::from_millis(100),
        after,
        "SUSHLINE_ACCEPTED:",
    );
    let mut sushline_command = sushline_harness_command();
    sushline_command.env("SUSHLINE_INPUTRC", inputrc);
    sushline_command.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline_command.env("SUSHLINE_HISTORY", "");
    let sushline = run_pty_paused_until(
        sushline_command,
        &before,
        Duration::from_millis(100),
        after,
        "SUSHLINE_ACCEPTED:",
    );

    assert_eq!(
        accepted_line(&bash).as_deref(),
        Some(accepted.as_str()),
        "{bash:?}"
    );
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some(accepted.as_str()),
        "{sushline:?}"
    );
    let bash_before_accept = bash.split("SUSHLINE_ACCEPTED:").next().unwrap_or(&bash);
    let sushline_before_accept = sushline
        .split("SUSHLINE_ACCEPTED:")
        .next()
        .unwrap_or(&sushline);
    let bash_opener = bash_before_accept
        .find("SUSHLINE_READY>(a")
        .expect("GNU renders the offscreen opener during the blink");
    let sushline_opener = sushline_before_accept
        .find("SUSHLINE_READY>(a")
        .expect("Sushline renders the offscreen opener during the blink");
    assert!(
        bash_before_accept.rfind(")\x1b[K").unwrap_or(0) > bash_opener,
        "GNU does not restore the trailing viewport after the blink: {bash:?}"
    );
    assert!(
        sushline_before_accept.rfind(")\x1b[K").unwrap_or(0) > sushline_opener,
        "Sushline does not restore the trailing viewport after the blink: {sushline:?}"
    );
    #[cfg(target_os = "linux")]
    for (editor, output, opener, restore_start) in [
        ("GNU", bash_before_accept, bash_opener, "\r"),
        (
            "Sushline",
            sushline_before_accept,
            sushline_opener,
            "\x1b[1G",
        ),
    ] {
        let restore_end = output
            .rfind(")\x1b[K")
            .expect("trailing viewport restoration");
        let restore_start = output[..restore_end]
            .rfind(restore_start)
            .unwrap_or_else(|| {
                panic!(
                    "{editor} has no cursor restoration before the trailing viewport: {output:?}"
                )
            });
        assert!(
            restore_start > opener,
            "{editor} restores after blinking: {output:?}"
        );
        let mut screen = Screen::new(24, 80);
        screen.feed(&output.as_bytes()[..restore_start]);
        assert_eq!(
            screen.cursor(),
            (0, READY_PROMPT.len()),
            "{editor} must place the transient blink cursor on the opener before restoration: {output:?}"
        );
        assert_eq!(
            screen.rows_text()[0].chars().nth(READY_PROMPT.len()),
            Some('('),
            "{editor}'s transient cursor position must identify the opener: {output:?}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_blink_offscreen_matching_paren_on_wrapped_line() {
    let size = pty_size(4, 20);
    let inputrc = "set horizontal-scroll-mode off\nset blink-matching-paren on\n";
    let accepted = format!("({})", "a".repeat(100));
    let keys = format!("{accepted}\r");
    let term = Some("xterm");
    let bash = run_bash_readline_with_term_and_size(keys.as_bytes(), inputrc, term, size);
    let sushline = run_sushline_harness_with_term_and_size(keys.as_bytes(), inputrc, term, size);

    // A full-line repaint also contains the screenful prefix but continues
    // with 'a'. During the blink the cursor moves to the opener before the
    // trailing viewport is restored.
    let start = format!("{READY_PROMPT}({}\x1b", "a".repeat(64));
    let full = format!("{READY_PROMPT}{accepted}");
    for (editor, output) in [("GNU", bash), ("Sushline", sushline)] {
        assert_eq!(
            accepted_line(&output).as_deref().map(str::as_bytes),
            Some(accepted.as_bytes()),
            "{editor}: {output:?}"
        );
        let display = output.split_once("SUSHLINE_ACCEPTED:").unwrap().0;
        let blink_start = display
            .find(&start)
            .unwrap_or_else(|| panic!("{editor} does not redraw the opener: {output:?}"));
        let blink_after_prefix = blink_start + start.len();
        let blink = &display[blink_after_prefix..];
        assert!(
            blink.contains(&full),
            "{editor} does not restore the trailing viewport: {output:?}"
        );
        #[cfg(target_os = "linux")]
        {
            let restoration = match editor {
                "GNU" => "\x1b[H\x1b[2J",
                "Sushline" => "\x1b[1G\x1b[J",
                _ => unreachable!(),
            };
            let restoration_start = display[blink_after_prefix..]
                .find(restoration)
                .map(|offset| blink_after_prefix + offset)
                .unwrap_or_else(|| {
                    panic!("{editor} does not restore the trailing viewport: {output:?}")
                });
            let mut screen = Screen::new(4, 20);
            screen.feed(&display.as_bytes()[..restoration_start]);
            assert_eq!(
                screen.cursor(),
                (0, READY_PROMPT.len()),
                "{editor} must place the transient blink cursor on the opener before restoration: {output:?}"
            );
            assert_eq!(
                screen.rows_text()[0].chars().nth(READY_PROMPT.len()),
                Some('('),
                "{editor}'s transient cursor position must identify the opener: {output:?}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_blink_matching_paren_on_self_insert() {
    let env = [("LC_ALL", "C"), ("TERM", "xterm")];
    let keys = b"()\r";
    let on = "set blink-matching-paren on";
    let off = "set blink-matching-paren off";
    let bash_on = run_bash_readline_with_inputrc_file_and_env(keys, on, &env);
    let bash_off = run_bash_readline_with_inputrc_file_and_env(keys, off, &env);
    let sushline_on = run_sushline_harness_with_inputrc_and_env(keys, on, &env);
    let sushline_off = run_sushline_harness_with_inputrc_and_env(keys, off, &env);
    let bash_motion = ")\x08\x08";
    let sushline_motion = "\x1b[s\x1b[16G\x1b[u";

    assert_eq!(accepted_line(&bash_on), Some("()".to_string()), "{bash_on}");
    assert_eq!(
        accepted_line(&bash_off),
        Some("()".to_string()),
        "{bash_off}"
    );
    assert_eq!(
        accepted_line(&sushline_on),
        Some("()".to_string()),
        "{sushline_on}"
    );
    assert_eq!(
        accepted_line(&sushline_off),
        Some("()".to_string()),
        "{sushline_off}"
    );
    assert!(bash_on.contains(bash_motion), "{bash_on:?}");
    assert!(!bash_off.contains(bash_motion), "{bash_off:?}");
    assert!(sushline_on.contains(sushline_motion), "{sushline_on:?}");
    assert!(!sushline_off.contains(sushline_motion), "{sushline_off:?}");

    let unmatched = b")\r";
    let bash_unmatched = run_bash_readline_with_inputrc_file_and_env(unmatched, on, &env);
    let sushline_unmatched = run_sushline_harness_with_inputrc_and_env(unmatched, on, &env);
    assert_eq!(accepted_line(&bash_unmatched), Some(")".to_string()));
    assert_eq!(accepted_line(&sushline_unmatched), Some(")".to_string()));
    assert!(!bash_unmatched.contains("\x08\x08"), "{bash_unmatched:?}");
    assert!(
        !sushline_unmatched.contains("\x1b[s"),
        "{sushline_unmatched:?}"
    );
}

#[test]
fn bash_readline_and_sushline_unix_discard_empty_line_rings() {
    // C-u with nothing to kill rings once in the tested Bash 5.3 PTY
    // fixtures; killing a line stays silent. Runtime observation, not GNU
    // source proof.
    let cases = [
        ("empty", b"\x15\r".as_slice(), "", 1),
        ("kills_line", b"abc\x15\r".as_slice(), "", 0),
        ("point_at_start", b"abc\x01\x15\r".as_slice(), "abc", 1),
        ("twice_empty", b"\x15\x15\r".as_slice(), "", 2),
        ("neg_point0", b"abc\x01\x1b-\x15\r".as_slice(), "abc", 1),
        ("count_ignored", b"abc\x1b2\x15\r".as_slice(), "", 0),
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
fn bash_readline_and_sushline_noop_deletions_ring_like_bash() {
    // Backward delete, transpose, and word rubout with nothing to act on
    // ring once in the tested Bash 5.3 PTY fixtures; successful edits stay
    // silent. Runtime observation, not GNU source proof.
    let cases = [
        ("bdel_empty", b"\x7f\r".as_slice(), "", 1),
        ("bdel_point0", b"ab\x01\x7f\r".as_slice(), "ab", 1),
        ("bdel_deletes", b"ab\x7f\r".as_slice(), "a", 0),
        ("transpose_empty", b"\x14\r".as_slice(), "", 1),
        ("transpose_point0", b"ab\x01\x14\r".as_slice(), "ab", 1),
        ("transpose_swaps", b"ab\x14\r".as_slice(), "ba", 0),
        ("transpose_zero_empty", b"\x1b0\x14\r".as_slice(), "", 0),
        ("transpose_zero_ab", b"ab\x1b0\x14\r".as_slice(), "ab", 0),
        ("wrubout_empty", b"\x17\r".as_slice(), "", 1),
        ("wrubout_point0", b"ab\x01\x17\r".as_slice(), "ab", 1),
        ("wrubout_rubs", b"ab\x17\r".as_slice(), "", 0),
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
fn bash_readline_and_sushline_forward_delete_noop_rings_like_bash() {
    // Forward delete with nothing under the cursor rings once in the tested
    // Bash 5.3 PTY fixtures, including an explicit zero count; deleting a
    // character stays silent. Runtime observation, not GNU source proof.
    let cases = [
        ("eol", b"abc\x04\r".as_slice(), "abc", 1),
        ("zero_empty", b"\x1b0\x04\r".as_slice(), "", 1),
        ("deletes", b"abc\x01\x04\r".as_slice(), "bc", 0),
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
fn bash_readline_and_sushline_numeric_delete_char_kills_for_yank() {
    // Bash 5.3 PTY comparisons for counted forward/backward deletion and plain deletion.
    for (desc, keys, expected) in [
        (
            "positive_count",
            b"abcd\x01\x1b2\x04\x19\r".as_slice(),
            "abcd",
        ),
        ("negative_count", b"abcd\x1b-\x04\x19\r".as_slice(), "abcd"),
        (
            "adjacent_forward_counts",
            b"abcd\x01\x1b1\x04\x1b1\x04\x19\r".as_slice(),
            "abcd",
        ),
        (
            "adjacent_backward_counts",
            b"abcd\x1b-\x04\x1b-\x04\x19\r".as_slice(),
            "abcd",
        ),
        ("uncounted", b"abcd\x01\x04\x19\r".as_slice(), "bcd"),
    ] {
        let bash = run_bash_readline(keys);
        let sushline = run_sushline_harness(keys);
        let expected = Some(expected.to_string());
        assert_eq!(accepted_line(&bash), expected.clone(), "{desc}: {bash}");
        assert_eq!(accepted_line(&sushline), expected, "{desc}: {sushline}");
    }
}

#[test]
fn bash_readline_and_sushline_noop_transpose_words_rings_like_bash() {
    // transpose-words with nothing to swap rings once in the tested Bash 5.3
    // PTY fixtures; an explicit zero count and a successful swap stay
    // silent. Runtime observation, not GNU source proof.
    let cases = [
        ("empty", b"\x1bt\r".as_slice(), "", 1),
        ("single_word", b"ab\x1bt\r".as_slice(), "ab", 1),
        ("point_at_start", b"ab cd\x01\x1bt\r".as_slice(), "ab cd", 1),
        ("swaps", b"ab cd\x1bt\r".as_slice(), "cd ab", 0),
        ("zero_empty", b"\x1b0\x1bt\r".as_slice(), "", 0),
        (
            "zero_words",
            b"ab cd\x01\x1b0\x1bt\r".as_slice(),
            "ab cd",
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
fn bash_readline_and_sushline_empty_undo_rings_like_bash() {
    // Undo with nothing to undo rings once in the tested Bash 5.3 PTY
    // fixtures, in emacs and vi command mode; a successful undo stays
    // silent. Runtime observation, not GNU source proof.
    for (desc, inputrc, keys, expected, bells) in [
        (
            "emacs_empty",
            "".to_string(),
            b"\x1f\r".as_slice(),
            "".to_string(),
            1,
        ),
        (
            "emacs_undoes",
            "".to_string(),
            b"abc\x1f\r".as_slice(),
            "".to_string(),
            0,
        ),
        (
            "emacs_exhausted",
            "".to_string(),
            b"abc\x1f\x1f\r".as_slice(),
            "".to_string(),
            1,
        ),
        (
            // Leading ESC forces vi command mode deterministically: a bare
            // `u` first key is subject to initial-mode flake in this harness.
            "vi_empty",
            "set editing-mode vi".to_string(),
            b"\x1bu\r".as_slice(),
            "".to_string(),
            1,
        ),
    ] {
        let inputrc: &str = &inputrc;
        let history: &[&str] = &[];
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, history);
        assert_bash_sushline_line_and_bells(desc, expected.as_ref(), bells, &bash, &sushline);
    }
}

#[test]
fn bash_readline_and_sushline_empty_yank_rings_like_bash() {
    // yank and yank-pop with nothing to yank ring once in the tested Bash
    // 5.3 PTY fixtures. Runtime observation, not GNU source proof.
    let cases = [
        ("yank_empty", b"\x19\r".as_slice()),
        ("yankpop_empty", b"\x1by\r".as_slice()),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: b"",
            expected_bells: Some(1),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_character_search_bells_like_bash() {
    // character-search with no match rings once in the tested Bash 5.3 PTY
    // fixtures; a successful search stays silent. Runtime observation, not
    // GNU source proof.
    let cases = [
        ("fwd_no_match", b"abc\x1dx\r".as_slice(), 1),
        ("fwd_match", b"abc\x01\x1dc\r".as_slice(), 0),
        ("bwd_no_match", b"abc\x01\x1b\x1dz\r".as_slice(), 1),
        ("bwd_match", b"abc\x1b\x1da\r".as_slice(), 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: b"abc",
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_abort_rings_like_bash() {
    // abort rings and preserves the line in the tested Bash 5.3 PTY
    // fixtures. Runtime observation, not GNU source proof.
    let cases = [
        ("empty", b"\x07\r".as_slice(), ""),
        ("with_text", b"abc\x07\r".as_slice(), "abc"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(1),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_kill_line_variants_ring_like_bash() {
    // kill-line and kill-whole-line stay silent with nothing to kill, while
    // backward-kill-line and revert-line with nothing to act on ring once;
    // successful kills and reverts stay silent, in the tested Bash 5.3 PTY
    // fixtures. Runtime observation, not GNU source proof.
    let kwh = "\"\\C-o\": kill-whole-line";
    let cases = [
        ("kill_line_empty", "", b"\x0b\r".as_slice(), "", 0),
        ("kwhole_empty", kwh, b"\x0f\r".as_slice(), "", 0),
        ("kwhole_nonempty", kwh, b"abc\x0f\r".as_slice(), "", 0),
        ("bkill_empty", "", b"\x18\x7f\r".as_slice(), "", 1),
        ("bkill_bol", "", b"abc\x01\x18\x7f\r".as_slice(), "abc", 1),
        ("kill_line_bol", "", b"abc\x01\x0b\r".as_slice(), "", 0),
        ("revert_empty", "", b"\x1br\r".as_slice(), "", 1),
        ("revert_restores", "", b"abc\x1br\r".as_slice(), "", 0),
    ];
    for inputrc in ["", kwh] {
        let batched = cases
            .iter()
            .filter(|case| case.1 == inputrc)
            .map(|(context, _, keys, expected, bells)| BatchedEditingCase {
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
fn bash_readline_and_sushline_region_without_mark_uses_line_start_like_bash() {
    // With no mark set, region commands use line start as the mark in the
    // tested Bash 5.3 PTY fixtures; a degenerate empty region stays a silent
    // no-op. Runtime observation, not GNU source proof.
    let kill = "\"\\C-o\": kill-region";
    let copy = "\"\\C-o\": copy-region-as-kill";
    for (desc, inputrc, keys, expected, bells) in [
        ("kill_end", kill, b"abc\x0f\r".as_slice(), "", 0),
        ("kill_mid", kill, b"abc\x01\x06\x0f\r".as_slice(), "bc", 0),
        ("kill_point0", kill, b"abc\x01\x0f\r".as_slice(), "abc", 0),
        (
            "copy_then_yank",
            copy,
            b"abc\x0f\x01\x19\r".as_slice(),
            "abcabc",
            0,
        ),
    ] {
        let inputrc: &str = inputrc;
        let history: &[&str] = &[];
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, history);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

#[test]
fn bash_readline_and_sushline_set_mark_region_matches() {
    let inputrc = "\"\\C-o\": set-mark\n\"\\C-w\": kill-region";
    let keys = b"abc\x01\x0f\x06\x17\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_bash_sushline_line_and_bells(
        stringify!(bash_readline_and_sushline_set_mark_region_matches),
        "bc",
        0,
        &bash,
        &sushline,
    );
}

#[test]
fn bash_readline_and_sushline_numeric_mark_prefix_parity() {
    // Pin only these numeric prefixes before exchange-point-and-mark and
    // set-mark. Runtime observation, not a general numeric rule.
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (desc, keys, expected) in [
        (
            "exchange_uncounted",
            b"abcdef\x01\x06\x06\x00\x05\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "exchange_m1",
            b"abcdef\x01\x06\x06\x00\x05\x1b1\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "exchange_m2",
            b"abcdef\x01\x06\x06\x00\x05\x1b2\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "exchange_m0",
            b"abcdef\x01\x06\x06\x00\x05\x1b0\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "exchange_negative_m1",
            b"abcdef\x01\x06\x06\x00\x05\x1b-\x31\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "set_mark_uncounted",
            b"abcdef\x01\x06\x06\x00\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "set_mark_m2",
            b"abcdef\x01\x06\x06\x1b2\x00\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "set_mark_m0",
            b"abcdef\x01\x06\x06\x1b0\x00\x18\x18X\r".as_slice(),
            "Xabcdef",
        ),
        (
            "set_mark_negative_m1",
            b"abcdef\x01\x06\x06\x1b-\x31\x00\x18\x18X\r".as_slice(),
            "Xabcdef",
        ),
    ] {
        contexts.push(desc);
        cases.push((keys.to_vec(), expected));
    }
    let batched = contexts
        .iter()
        .copied()
        .zip(cases)
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context,
            keys,
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_named_set_mark_counted_out_of_range_is_noop() {
    // Mark byte 2 and point byte 1 survive a counted set-mark whose argument
    // is outside the buffer, so kill-region removes only "b"; the in-range
    // counts move the mark. Runtime observation with GNU Readline 8.3, not a
    // general numeric rule.
    let inputrc = "\"\\C-o\": set-mark\n\"\\C-w\": kill-region\nset bind-tty-special-chars off\n";
    let prefix = b"abcdef\x01\x06\x06\x0f\x02";
    let mut cases = Vec::new();
    for (desc, arg, expected) in [
        ("negative", b"\x1b-\x31".as_slice(), "acdef"),
        ("past_end", b"\x1b7".as_slice(), "acdef"),
        ("far_past_end", b"\x1b99".as_slice(), "acdef"),
        ("in_range_3", b"\x1b3".as_slice(), "adef"),
        ("in_range_0", b"\x1b0".as_slice(), "bcdef"),
        ("in_range_6", b"\x1b6".as_slice(), "a"),
    ] {
        let mut keys = prefix.to_vec();
        keys.extend_from_slice(arg);
        keys.extend_from_slice(b"\x0f\x17\r");
        cases.push((desc, keys, expected));
    }
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.clone(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, inputrc, &[], &batched);
}

#[test]
fn bash_readline_and_sushline_mark_bells_match_like_bash() {
    // exchange-point-and-mark with no mark set stays silent while
    // vi-goto-mark with no mark rings once in the tested Bash 5.3 PTY
    // fixtures. Runtime observation, not GNU source proof.
    let keys = b"\x18\x18\r";
    let bash = run_bash_readline(keys);
    let sushline = run_sushline_harness(keys);
    assert_bash_sushline_line_and_bells(
        stringify!(bash_readline_and_sushline_mark_bells_match_like_bash),
        "",
        0,
        &bash,
        &sushline,
    );

    let inputrc = "set editing-mode vi";
    let keys = b"\x1b`a\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
    assert_bash_sushline_line_and_bells(
        stringify!(bash_readline_and_sushline_mark_bells_match_like_bash),
        "",
        1,
        &bash,
        &sushline,
    );
}

#[test]
fn bash_readline_and_sushline_backward_kill_word_matches_like_bash() {
    // backward-kill-word stays silent with nothing behind point and kills
    // the previous word otherwise in the tested Bash 5.3 PTY fixtures.
    // Runtime observation, not GNU source proof.
    let cases = [
        ("empty", b"\x1b\x7f\r".as_slice(), "", 0),
        ("point0", b"ab cd\x01\x1b\x7f\r".as_slice(), "ab cd", 0),
        (
            "kills_word",
            b"ab cd\x01\x06\x06\x06\x1b\x7f\r".as_slice(),
            "cd",
            0,
        ),
        ("kill_word_eol", b"abc\x1bd\r".as_slice(), "abc", 0),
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
fn bash_readline_and_sushline_vi_put_empty_rings_like_bash() {
    // vi put with an empty kill ring rings once in the tested Bash 5.3 PTY
    // fixtures; command mode is entered explicitly for determinism.
    // Runtime observation, not GNU source proof.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("put", b"\x1bp\r".as_slice()),
        ("put_before", b"\x1bP\r".as_slice()),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: b"",
            expected_bells: Some(1),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, inputrc, &[], &batched);
}
