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
