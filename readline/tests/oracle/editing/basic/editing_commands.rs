use super::*;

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
