use super::*;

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
