use super::*;

#[test]
fn bash_readline_and_sushline_keep_escape_in_named_command_query() {
    let inputrc = r#""\C-o": execute-named-command"#;
    for (keys, row) in [
        (b"\x0f\x1b5abc".as_slice(), "SUSHLINE_READY>!^[5abc"),
        (b"\x0f\x1b\x1babc".as_slice(), "SUSHLINE_READY>!^[^[abc"),
    ] {
        for (editor, output) in named_query_outputs(keys, inputrc, &[], row) {
            assert_screen_row(editor, &output, row);
        }
    }
}

#[test]
fn bash_readline_and_sushline_echo_named_command_control_bytes() {
    let inputrc = r#""\C-o": execute-named-command"#;
    for (controls, caret) in [
        (&b"\x01\x02\x04\x05"[..], "^A^B^D^E"),
        (&b"\x0f"[..], "^O"),
        (&b"\x0b\x0c\x0e\x10\x14\x18"[..], "^K^L^N^P^T^X"),
        (&b"\x06\x12\x19\x1d\x1e\x1f"[..], "^F^R^Y^]^^^_"),
    ] {
        let mut keys = vec![0x0f];
        keys.extend_from_slice(controls);
        keys.extend_from_slice(b"abc");
        let row = format!("SUSHLINE_READY>!{caret}abc");
        for (editor, output) in named_query_outputs(&keys, inputrc, &[], &row) {
            assert_screen_row(editor, &output, &row);
        }
    }
}

/// Ctrl-U and Ctrl-W clear the whole query and ring only when there was no
/// query to clear. The rows and their bells were measured with Ctrl-O bound to
/// execute-named-command on the Readline 8.3 host.
#[test]
fn bash_readline_and_sushline_clear_named_command_query_with_ctrl_u() {
    if !host_carries_measured_release() {
        eprintln!(
            "Named-command Ctrl-U was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    for (keys, row, bells) in [
        (b"\x0f\x15".as_slice(), "SUSHLINE_READY>!", 1),
        (b"\x0fabc\x15def".as_slice(), "SUSHLINE_READY>!def", 0),
        (b"\x0f\x17".as_slice(), "SUSHLINE_READY>!", 1),
        (b"\x0fabc-def\x17XYZ".as_slice(), "SUSHLINE_READY>!XYZ", 0),
    ] {
        for (editor, output) in named_query_outputs(keys, inputrc, &[], row) {
            assert_screen_row(editor, &output, row);
            assert_eq!(
                bell_count(&output),
                bells,
                "{editor} keys={keys:?}: {output:?}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_delete_empty_named_command_query_with_backspace_or_del() {
    if !host_carries_measured_release() {
        eprintln!("Named-command empty-query erase behavior was measured on Readline 8.3");
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    let row = "SUSHLINE_READY>abc";
    for (key, label) in [(0x08, "Ctrl-H"), (0x7f, "DEL")] {
        let mut keys = vec![0x0f, key];
        keys.extend_from_slice(b"abc");
        for (editor, output) in named_query_outputs(&keys, inputrc, &[], row) {
            assert_screen_row(editor, &output, row);
            assert_eq!(
                bell_count(&output),
                0,
                "{label} on an empty named-command query must be silent for {editor}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_ring_on_repeated_empty_named_query_erase() {
    if !host_carries_measured_release() {
        eprintln!("Repeated empty-query erasure was measured on Readline 8.3");
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    let row = "SUSHLINE_READY>abc";
    for (key, label) in [(0x7f, "DEL"), (0x08, "Ctrl-H")] {
        let mut keys = vec![0x0f, key, key];
        keys.extend_from_slice(b"abc");
        for (editor, output) in named_query_outputs(&keys, inputrc, &[], row) {
            assert_screen_row(editor, &output, row);
            assert_eq!(
                bell_count(&output),
                1,
                "repeated {label} on an empty named-command query rings once for {editor}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_keep_erased_marker_hidden_after_empty_clear() {
    if !host_carries_measured_release() {
        eprintln!("Clearing a hidden named-command marker was measured on Readline 8.3");
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    let row = "SUSHLINE_READY>abc";
    for (erase, erase_label) in [(0x7f, "DEL"), (0x08, "Ctrl-H")] {
        for (clear, clear_label) in [(0x15, "Ctrl-U"), (0x17, "Ctrl-W")] {
            let mut keys = vec![0x0f, erase, clear];
            keys.extend_from_slice(b"abc");
            for (editor, output) in named_query_outputs(&keys, inputrc, &[], row) {
                assert_screen_row(editor, &output, row);
                assert_eq!(
                    bell_count(&output),
                    1,
                    "{erase_label} then empty {clear_label} rings once and keeps the marker hidden for {editor}"
                );
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_delete_named_command_query_with_ctrl_h() {
    if !host_carries_measured_release() {
        eprintln!("Named-command Ctrl-H editing was measured on Readline 8.3");
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    let keys = b"\x0fabc\x08d";
    let row = "SUSHLINE_READY>!abd";
    for (editor, output) in named_query_outputs(keys, inputrc, &[], row) {
        assert_screen_row(editor, &output, row);
        assert_eq!(bell_count(&output), 0, "{editor} keys={keys:?}: {output:?}");
    }
}

/// A quoted byte bypasses the query's command controls and is drawn in caret
/// notation. Quoted NUL is the measured exception that is not echoed; a
/// quoted LF still follows the existing Enter path.
#[test]
fn bash_readline_and_sushline_echo_quoted_control_bytes_in_named_query() {
    if !host_carries_measured_release() {
        eprintln!(
            "Named-command quoted insert was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    for (prefix, quoted, row) in [
        (b"".as_slice(), b"\x07".as_slice(), "SUSHLINE_READY>!^Gabc"),
        (b"".as_slice(), b"\x08".as_slice(), "SUSHLINE_READY>!^Habc"),
        (b"".as_slice(), b"\x15".as_slice(), "SUSHLINE_READY>!^Uabc"),
        (b"".as_slice(), b"\x16".as_slice(), "SUSHLINE_READY>!^Vabc"),
        (b"".as_slice(), b"\x0d".as_slice(), "SUSHLINE_READY>!^Mabc"),
        (b"".as_slice(), b"\x7f".as_slice(), "SUSHLINE_READY>!^?abc"),
        (
            b"xyz".as_slice(),
            b"\x15".as_slice(),
            "SUSHLINE_READY>!^Uabc",
        ),
        (b"".as_slice(), b"\x00".as_slice(), "SUSHLINE_READY>!abc"),
    ] {
        let mut keys = Vec::new();
        keys.extend_from_slice(prefix);
        keys.extend_from_slice(b"\x0f\x16");
        keys.extend_from_slice(quoted);
        keys.extend_from_slice(b"abc");
        for (editor, output) in named_query_outputs(&keys, inputrc, &[], row) {
            assert_screen_row(editor, &output, row);
            assert_eq!(bell_count(&output), 0, "{editor} keys={keys:?}: {output:?}");
        }
    }
}

#[test]
fn bash_readline_and_sushline_show_named_command_query_in_prompt() {
    let inputrc = r#""\C-o": execute-named-command"#;
    for keys in [
        b"\x0fabc".as_slice(),
        b"\x1b5\x0fabc".as_slice(),
        b"xyz\x0fabc".as_slice(),
    ] {
        for (editor, output) in named_query_outputs(keys, inputrc, &[], "SUSHLINE_READY>!abc") {
            assert_screen_row(editor, &output, "SUSHLINE_READY>!abc");
        }
    }
}

/// In horizontal-scroll mode the named-command query is one scrolled row:
/// a short query stays after the prompt, and a long one scrolls the prompt
/// out of view, leaving the same tail in both editors.
#[test]
fn bash_readline_and_sushline_keep_named_command_query_on_one_row() {
    let size = pty_size(24, 24);
    let inputrc = "set horizontal-scroll-mode on\n\"\\C-o\": execute-named-command\n";
    for (label, keys, row) in [
        ("short", b"\x0fabc".as_slice(), "SUSHLINE_READY>!abc"),
        (
            "long",
            b"\x0fabcdefghijklmnopqrstuvwxyzabcdefgh".as_slice(),
            "<rstuvwxyzabcdefgh",
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_inputrc_until_screen_row(keys, inputrc, &[], size, row, &[]),
            ),
            (
                "Sushline",
                run_sushline_harness_until_screen_row(keys, inputrc, &[], size, row, &[]),
            ),
        ] {
            let mut screen = Screen::new(24, 24);
            screen.feed(output.as_bytes());
            let rows: Vec<_> = screen
                .rows_text()
                .into_iter()
                .filter(|text| !text.is_empty())
                .collect();
            assert_eq!(
                rows,
                vec![row.to_string()],
                "{label} {editor} keys={keys:?}: {output:?}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_keep_named_command_decorations() {
    let inputrc = concat!(
        "set mark-modified-lines on\n",
        "set show-mode-in-prompt on\n",
        "set editing-mode vi\n",
        "set vi-ins-mode-string \"(ins)\"\n",
        "\"\\C-o\": execute-named-command\n"
    );
    let keys = b"\x1b[AX\x0fabc";
    for (editor, output) in named_query_outputs(keys, inputrc, &["abcdef"], "*SUSHLINE_READY>!abc")
    {
        assert_screen_row(editor, &output, "*SUSHLINE_READY>!abc");
    }
}

#[test]
fn bash_readline_and_sushline_keep_multibyte_named_command_query() {
    let inputrc = r#""\C-o": execute-named-command"#;
    for (keys, expected, row) in [
        (
            b"\x0f\xe2\x80\x8bab".as_slice(),
            "!\u{200b}ab",
            "SUSHLINE_READY>!\u{200b}ab",
        ),
        (
            b"\x0f\xe2\x80\x8b\x7fc".as_slice(),
            "!c",
            "SUSHLINE_READY>!c",
        ),
    ] {
        for (editor, output) in
            named_query_outputs_with_env(keys, inputrc, &[], row, &[("LC_ALL", "C.UTF-8")])
        {
            assert!(
                output.contains(expected),
                "keys={keys:?} {editor}: {output}"
            );
            assert_screen_row(editor, &output, row);
        }
    }
}

#[test]
fn bash_readline_and_sushline_fail_non_ascii_named_completion_once() {
    if !host_carries_measured_release() {
        eprintln!("Non-ASCII named completion was measured on Readline 8.3");
        return;
    }
    let keys = b"\x0f\xe2\x80\x8b\tX\r\r";
    let inputrc = r#""\C-o": execute-named-command"#;
    let marker = [b"SUSHLINE_READY>!".as_slice(), &[0xe2, 0x80, 0x8b]].concat();
    for (editor, output) in [
        ("Bash", run_bash_readline_with_bindings(keys, inputrc)),
        ("Sushline", run_sushline_harness_with_inputrc(keys, inputrc)),
    ] {
        assert_eq!(bell_count(&output), 2, "{editor} keys={keys:?}: {output:?}");
        assert!(
            output.as_bytes().windows(marker.len()).any(|w| w == marker),
            "{editor} must echo the zero-width-space query: {output:?}"
        );
        assert_eq!(
            accepted_line(&output),
            Some(String::new()),
            "{editor}: {output:?}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_page_named_command_completions() {
    if !host_carries_measured_release() {
        eprintln!("Named completion paging was measured on Readline 8.3");
        return;
    }
    let steps = [
        ("SUSHLINE_READY>", b"\x0f\t".as_slice()),
        ("--More--", b"q\rX\r".as_slice()),
    ];
    let inputrc = r#""\C-o": execute-named-command"#;
    for (editor, output) in [
        (
            "Bash",
            run_bash_readline_steps_with_inputrc(&steps, inputrc),
        ),
        (
            "Sushline",
            run_sushline_harness_steps_with_inputrc(&steps, inputrc),
        ),
    ] {
        assert_eq!(
            output.matches("--More--").count(),
            1,
            "{editor}: {output:?}"
        );
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("X"),
            "{editor}: {output:?}"
        );
        assert_eq!(bell_count(&output), 0, "{editor}: {output:?}");
    }
}

#[test]
fn bash_readline_and_sushline_ring_on_named_command_abort() {
    if !host_carries_measured_release() {
        eprintln!("Named-command abort bells were measured on Readline 8.3");
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    for (name, keys, accepted) in [
        ("query", b"abc\x0fdef\x07X\r".as_slice(), Some("abcX")),
        ("empty", b"abc\x0f\x07X\r".as_slice(), Some("abcX")),
        ("submit", b"abc\x0fdef\x07\r".as_slice(), Some("abc")),
        ("count", b"\x1b3\x0fdef\x07X\r".as_slice(), Some("X")),
    ] {
        for (editor, output) in [
            ("Bash", run_bash_readline_with_bindings(keys, inputrc)),
            ("Sushline", run_sushline_harness_with_inputrc(keys, inputrc)),
        ] {
            let context = format!("{name} {editor} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), 1, "{context}");
            assert_eq!(accepted_line(&output).as_deref(), accepted, "{context}");
        }
    }
}

/// An unquoted NUL inside the query submits the name just like Enter on the
/// measured Readline 8.3 host: preceding text is dispatched as the command
/// name, and later bytes edit the restored main line.
#[test]
fn bash_readline_and_sushline_submit_named_command_on_nul() {
    if !host_carries_measured_release() {
        eprintln!(
            "Named-command NUL was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    for (keys, bells, accepted) in [
        (b"\x0f\x00abc\r".as_slice(), 0, Some("abc")),
        (b"\x0fa\x00bc\r".as_slice(), 1, Some("bc")),
        (b"\x0fabc\x00\r".as_slice(), 1, Some("")),
        (b"\x0f\x00\r".as_slice(), 0, Some("")),
    ] {
        for (editor, output) in [
            ("Bash", run_bash_readline_with_bindings(keys, inputrc)),
            ("Sushline", run_sushline_harness_with_inputrc(keys, inputrc)),
        ] {
            let context = format!("{editor} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), bells, "{context}");
            assert_eq!(accepted_line(&output).as_deref(), accepted, "{context}");
        }
    }
}

/// In byte-oriented mode, high bytes typed into the query stay query text:
/// GNU does not turn them into Meta-prefixed editing commands. Prepending an
/// invalid byte to `accept-line` makes the distinction observable: stripping
/// the byte would dispatch the known command silently, while retaining it
/// leaves an unknown name that rings and restores the original line. The
/// valid multibyte case additionally pins the echoed name.
#[test]
fn bash_readline_and_sushline_keep_byte_oriented_named_query_text() {
    if !host_carries_measured_release() {
        eprintln!(
            "Byte-oriented named-command text was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    let env = [("LC_ALL", "C")];
    for (name, bytes) in [
        ("invalid_ff", &b"\xff"[..]),
        ("overlong", &b"\xc0\x80"[..]),
        ("lone_continuation", &b"\x80"[..]),
        ("truncated", &b"\xe2\x80"[..]),
        ("multibyte", &b"\xc3\xa9"[..]),
    ] {
        let mut keys = vec![b'X', 0x0f];
        keys.extend_from_slice(bytes);
        keys.extend_from_slice(b"accept-line\r\r");
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_env(&keys, inputrc, &env),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_env(&keys, inputrc, &env),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), 1, "{context}");
            assert_eq!(accepted_line(&output).as_deref(), Some("X"), "{context}");
            if name == "multibyte" {
                assert!(
                    output.contains("!éaccept-line"),
                    "the raw multibyte query must be echoed: {context}"
                );
            }
        }
    }
}

/// The same discriminating check under C.UTF-8: invalid bytes are not
/// silently dropped from a named-command query in either editor.
#[test]
fn bash_readline_and_sushline_keep_utf8_locale_named_query_bytes() {
    if !host_carries_measured_release() {
        eprintln!(
            "UTF-8 locale named-command text was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    let env = [("LC_ALL", "C.UTF-8")];
    for (name, bytes) in [
        ("invalid_ff", &b"\xff"[..]),
        ("lone_continuation", &b"\x80"[..]),
        ("truncated", &b"\xe2\x80"[..]),
    ] {
        let mut keys = vec![b'X', 0x0f];
        keys.extend_from_slice(bytes);
        keys.extend_from_slice(b"accept-line\r\r");
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_env(&keys, inputrc, &env),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_env(&keys, inputrc, &env),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), 1, "{context}");
            assert_eq!(accepted_line(&output).as_deref(), Some("X"), "{context}");
        }
    }
}
