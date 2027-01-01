use super::*;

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
