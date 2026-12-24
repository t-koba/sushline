//! Remaining search-query and prompt editing cases split from the parent editing oracle.

use super::*;

#[test]
fn bash_readline_and_sushline_keep_replace_undo_point_across_history_recall() {
    let rc = "set editing-mode vi\n";
    let history = ["abcd", "zzzz"];
    for count in *b"23" {
        let mut keys = b"\x1b\x1b[A\x1b[A0".to_vec();
        keys.extend_from_slice(&[
            count, b'r', b'X', 0x1b, b'[', b'B', 0x1b, b'[', b'A', b'u', b'i', b'Y', b'\r',
        ]);
        let bash = run_bash_readline_with_inputrc_file_and_history(&keys, rc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(&keys, rc, &history);

        assert_eq!(accepted_line(&bash), Some("aYbcd".to_string()), "{bash}");
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "count={count}\nbash={bash}\nsushline={sushline}"
        );
        assert_eq!(bell_count(&sushline), bell_count(&bash));
    }
}

#[test]
fn incremental_search_quoted_escape_uses_printable_caret_notation() {
    let keys = b"\x12\x16\x1b[2J\r\r";
    let output = run_sushline_harness_with_inputrc_and_env(keys, "", &[("LC_ALL", "C.UTF-8")]);

    assert!(
        output.contains("(failed reverse-i-search)`^[[2J': "),
        "{output}"
    );
    assert!(!output.contains("\u{1b}[2J'"), "raw query escape: {output}");
}

#[test]
fn search_prompt_does_not_duplicate_genuine_raw_byte_marker() {
    let keys = b"\x1b/\xe2\x80\x8b\r\r";
    let output = run_sushline_harness_with_inputrc_and_env(
        keys,
        "set editing-mode vi\n",
        &[("LC_ALL", "C.UTF-8")],
    );

    assert_eq!(
        output.matches("\u{200b}\u{1b}[K\u{1b}[2G").count(),
        1,
        "one typed zero-width space must render once: {output}"
    );
}

#[cfg(unix)]
#[test]
fn sushline_search_matches_pinned_invalid_history_byte_fixtures() {
    if !c_utf8_locale_available() {
        return;
    }

    // The pinned Readline 8.3-p6 direct probes preserve these raw history
    // entries through incremental and prefix search.
    type InvalidHistoryCase<'a> = (&'a str, &'a [u8], &'a str, &'a [u8], &'a str);
    let cases: &[InvalidHistoryCase<'_>] = &[
        (
            "incremental",
            b"\x12alpha\n\n",
            "set search-ignore-case on",
            b"pre\xffALPHA\n",
            "707265ff414c504841",
        ),
        (
            "prefix",
            b"alpha\x0f\n",
            "set search-ignore-case on\n\"\\C-o\": history-search-backward",
            b"ALPHA\xfftail\n",
            "414c504841ff7461696c",
        ),
    ];
    for (mode, keys, inputrc, history, accepted_hex) in cases {
        let output = run_sushline_harness_with_raw_history_bytes_and_env(
            keys,
            inputrc,
            history,
            &[("LC_ALL", "C.UTF-8")],
        );
        let expected = format!("SUSHLINE_ACCEPTED_HEX:{accepted_hex}");
        assert!(
            output.lines().any(|line| line == expected),
            "{mode} accepted bytes must match the pinned fixture: {output:?}"
        );
    }
}

#[test]
fn incremental_search_preserves_quoted_invalid_bytes() {
    let keys = b"\x12\x16\xff\r\r";
    let output = run_sushline_harness_with_inputrc_and_env_raw(keys, "", &[("LC_ALL", "C.UTF-8")]);

    let mut needle = b"(failed reverse-i-search)`".to_vec();
    needle.push(0xff);
    needle.extend_from_slice(b"': ");
    assert!(
        output.windows(needle.len()).any(|window| window == needle),
        "the query byte must survive redisplay: {output:?}"
    );
    assert!(
        !output.windows(3).any(|window| window == [0xef, 0xbf, 0xbd]),
        "a replacement character must not stand in for the raw byte: {output:?}"
    );
}

/// A plain query must not gain the physical-column bias that a literal TAB
/// query needs; GNU expands the matched line's TAB from the ordinary prompt
/// width in that case.
#[test]
fn bash_and_sushline_plain_search_query_keeps_prompt_column() {
    require_oracle_host();
    let keys = b"\x12a\r\r";
    let history = ["a\there"];
    let env = [("LC_ALL", "C.UTF-8")];
    let bash = run_bash_readline_with_inputrc_file_and_history_and_env(keys, "", &history, &env);
    let sushline = run_sushline_harness_with_inputrc_and_history_and_env(keys, "", &history, &env);
    for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
        let marker = "a': ";
        let start = output
            .find(marker)
            .unwrap_or_else(|| panic!("{editor} has no search match: {output:?}"))
            + marker.len();
        let end = output[start..]
            .find("here")
            .unwrap_or_else(|| panic!("{editor} has no match suffix: {output:?}"))
            + start;
        let spaces = output[start..end]
            .bytes()
            .filter(|byte| *byte == b' ')
            .count();
        assert_eq!(spaces, 8, "{editor}: {output:?}");
        assert_eq!(
            accepted_line(output).as_deref(),
            Some("a\there"),
            "{editor}: {output:?}"
        );
    }
}

/// Bash 5.3 PTY evidence: a literal TAB in a reverse-search query advances
/// the physical prompt column by one beyond the query terminator it leaves
/// drawn. A TAB in the matched history line then expands from that physical
/// column, so one-, two-, three- and four-byte prefixes expand to 8, 7, 6
/// and 5 spaces. Counting the query's logical width here would drift by one.
#[test]
fn bash_and_sushline_search_match_tab_uses_physical_prompt_column() {
    require_oracle_host();
    let keys = b"\x12\x16\t\r\r";
    let env = [("LC_ALL", "C.UTF-8")];
    for prefix_len in 1..=4 {
        let entry = format!("{}\there", "a".repeat(prefix_len));
        let history = [entry.as_str()];
        let bash =
            run_bash_readline_with_inputrc_file_and_history_and_env(keys, "", &history, &env);
        let sushline =
            run_sushline_harness_with_inputrc_and_history_and_env(keys, "", &history, &env);
        for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            let marker = format!("': {}", "a".repeat(prefix_len));
            let start = output
                .find(&marker)
                .unwrap_or_else(|| panic!("{editor} has no search match: {output:?}"))
                + marker.len();
            let end = output[start..]
                .find("here")
                .unwrap_or_else(|| panic!("{editor} has no match suffix: {output:?}"))
                + start;
            let spaces = output[start..end]
                .bytes()
                .filter(|byte| *byte == b' ')
                .count();
            assert_eq!(
                spaces,
                9 - prefix_len,
                "{editor} prefix_len={prefix_len}: {output:?}"
            );
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(entry.as_str()),
                "{editor} prefix_len={prefix_len}: {output:?}"
            );
        }
    }
}

#[test]
fn horizontal_search_prompt_keeps_one_raw_byte_marker() {
    let output = run_sushline_harness_with_inputrc_and_env_raw(
        b"\x12\xe2\x80\x8b\r\r",
        "set horizontal-scroll-mode on\n",
        &[("LC_ALL", "C.UTF-8")],
    );

    let count = output
        .windows(3)
        .filter(|window| *window == [0xe2, 0x80, 0x8b])
        .count();
    assert_eq!(count, 1, "one typed marker must render once: {output:?}");
}

#[test]
fn settled_failed_search_frame_prefers_the_last_prompt_frame() {
    let prompt = "(failed reverse-i-search)`':  ";
    let output = format!("\r{prompt}\x1b[C\x1b[C\x1b[D");
    let (_, _, cursor) = settled_failed_search_frame(&output, output.len());
    assert_eq!(
        cursor,
        prompt.len() + 1,
        "the final left move must settle the cursor, not the furthest excursion"
    );
}

/// Bash 5.3 PTY evidence (Readline 8.3): for `\x12\x16\t\r\r` under
/// C.UTF-8, the failed reverse-i-search redraw writes the quoted TAB as a
/// raw byte followed by three CSI-C moves, not as spaces at the tab stop.
#[test]
fn settled_failed_search_frame_keeps_a_column_zero_frame() {
    let prompt = "(failed reverse-i-search)`':  ";
    let output = format!("\r{prompt}\x1b[C\x1b[C\x1b[1G");
    let (_, _, cursor) = settled_failed_search_frame(&output, output.len());
    assert_eq!(cursor, 0, "a home move is part of the settled frame");
}

#[test]
#[should_panic(expected = "a settled failed-search frame")]
fn settled_failed_search_frame_rejects_an_erased_prompt() {
    let prompt = "(failed reverse-i-search)`':  ";
    let output = format!("\r{prompt}\x1b[C\r\x1b[2K\r\x1b[15P");
    settled_failed_search_frame(&output, output.len());
}

#[test]
fn settled_failed_search_frame_ignores_a_post_enter_home_move() {
    let prompt = "(failed reverse-i-search)`':  ";
    let output = format!("\r{prompt}\x1b[C\r\x1b[15P\x1b[1G");
    let pre_enter_end = output.find("\r\x1b[15P").expect("erase marker");
    let (_, _, cursor) = settled_failed_search_frame(&output, pre_enter_end);
    assert_eq!(
        cursor,
        prompt.len() + 1,
        "Enter response is outside the frame"
    );
}

#[test]
fn bash_readline_and_sushline_keep_a_literal_tab_in_the_search_query() {
    require_oracle_host();
    let env = [("LC_ALL", "C.UTF-8")];
    // This fixture measures search-query rendering and Enter bytes, not the
    // terminal meta-key capability; keep that independent mode disabled.
    let inputrc = "set enable-meta-key off\n";
    let fragment: &[u8] = b"failed reverse-i-search)`\t\x1b[C\x1b[C\x1b[C";
    let (bash_output, bash_end) = run_bash_quoted_tab_search(inputrc, &env);
    let (sushline_output, sushline_end) = run_sushline_quoted_tab_search(inputrc, &env);
    for (editor, output, pre_enter_end, quote_column, cursor_column) in [
        ("Bash", bash_output, bash_end, 27, 35),
        ("Sushline", sushline_output, sushline_end, 35, 39),
    ] {
        assert!(
            output
                .as_bytes()
                .windows(fragment.len())
                .any(|window| window == fragment),
            "{editor} must write the raw query TAB and three cursor moves: {output:?}"
        );
        assert_eq!(
            bell_count(&output[..pre_enter_end]),
            1,
            "{editor} must emit exactly one bell before Enter: {output:?}"
        );
        // The response is measured byte-for-byte, so a redraw emitted after
        // Enter was queued cannot hide in an ambiguous response prefix.
        let enter_response: &[u8] = if editor == "Bash" {
            b"\r\x1b[15PSUSHLINE_READY>\r\n\x1b[?2004l\rSUSHLINE_ACCEPTED:\r\n"
        } else {
            b"\r\r\n\x1b[?2004lSUSHLINE_ACCEPTED:\r\n"
        };
        assert_eq!(
            &output.as_bytes()[pre_enter_end..],
            enter_response,
            "{editor} Enter response must match the measured bytes exactly: {output:?}"
        );
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some(""),
            "{editor} must accept the empty line, not a completion: {output:?}"
        );
        let (row, quote, cursor) = settled_failed_search_frame(&output, pre_enter_end);
        assert_eq!(
            quote, quote_column,
            "{editor} must settle the terminator quote at column {quote_column}: {row:?}"
        );
        assert_eq!(
            cursor, cursor_column,
            "{editor} must settle the cursor at column {cursor_column}: {row:?}"
        );
    }
}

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
fn bash_and_sushline_emit_different_bytes_for_quoted_escape_in_incremental_search() {
    let keys = b"\x12\x16\x1b\r\r";
    let env = [("LC_ALL", "C.UTF-8")];
    let bash = run_bash_readline_with_bindings_and_env(keys, "", &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(keys, "", &env);
    let contains = |output: &str, needle: &[u8]| {
        output
            .as_bytes()
            .windows(needle.len())
            .any(|window| window == needle)
    };

    // Readline echoes the quoted ESC as raw bytes followed by cursor motion;
    // printing that into Sushline's prompt would inject a terminal escape.
    assert!(
        contains(&bash, b"reverse-i-search)`\x1b\x1b[C"),
        "GNU query bytes: {bash:?}"
    );
    assert!(
        contains(&sushline, b"reverse-i-search)`^[': "),
        "Sushline query bytes: {sushline:?}"
    );
    assert!(
        !contains(&sushline, b"reverse-i-search)`\x1b"),
        "Sushline must not inject a raw escape: {sushline:?}"
    );
}

#[test]
fn bash_and_sushline_emit_one_zero_width_space_in_incremental_query() {
    let keys = b"\x12\xe2\x80\x8b\r\r";
    let env = [("LC_ALL", "C.UTF-8")];
    let bash = run_bash_readline_with_bindings_and_env(keys, "", &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(keys, "", &env);
    let contains = |output: &str, needle: &[u8]| {
        output
            .as_bytes()
            .windows(needle.len())
            .any(|window| window == needle)
    };
    let marker = b"\xe2\x80\x8b";
    let prompt_marker = [b"reverse-i-search)`".as_slice(), marker.as_slice()].concat();

    assert!(contains(&bash, &prompt_marker), "GNU query bytes: {bash:?}");
    assert!(
        contains(&sushline, &[marker.as_slice(), b"': ".as_slice()].concat()),
        "Sushline query bytes: {sushline:?}"
    );

    // GNU ends the query with cursor motion; Sushline ends it with `': `.
    let gnu_query = final_search_query_markers(bash.as_bytes(), b"\x1b");
    let sushline_query = final_search_query_markers(sushline.as_bytes(), b"': ");
    assert_eq!(gnu_query, marker, "GNU final query: {bash:?}");
    assert_eq!(sushline_query, marker, "Sushline final query: {sushline:?}");

    // A doubled marker in the query must be counted twice, unlike the old
    // prefix-inclusive count that could only match the first marker.
    let doubled = [
        b"(failed reverse-i-search)`".as_slice(),
        marker.as_slice(),
        marker.as_slice(),
        b"\x1b[C".as_slice(),
    ]
    .concat();
    assert_eq!(
        final_search_query_markers(&doubled, b"\x1b").len(),
        marker.len() * 2
    );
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

/// Ctrl-U ends the search before applying its measured binding rule; Ctrl-W
/// clears the incremental-search query only when
/// it is a single word, not the line already selected by the current match.
/// Multi-word retention is covered by a separate fixture. The bell counts
/// include the failed query extensions for a needle that never matches; a
/// word rubout also rings once more when no match is active.
#[test]
fn bash_readline_and_sushline_apply_search_kills_to_query() {
    if !host_carries_measured_release() {
        eprintln!(
            "Search kill keys were measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    for (name, keys, bells, accepted) in [
        (
            "ctrl_u_match",
            b"abc

"
            .as_slice(),
            1,
            Some("abc"),
        ),
        (
            "ctrl_u_no_match",
            b"zzz

"
            .as_slice(),
            4,
            Some(""),
        ),
        (
            "ctrl_u_empty",
            b"

"
            .as_slice(),
            1,
            Some(""),
        ),
        (
            "ctrl_w_match",
            b"abc

"
            .as_slice(),
            1,
            Some("abc"),
        ),
        (
            "ctrl_w_no_match",
            b"zzz

"
            .as_slice(),
            5,
            Some(""),
        ),
        (
            "ctrl_w_empty",
            b"

"
            .as_slice(),
            2,
            Some(""),
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", &["alpha", "abc"]),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", &["alpha", "abc"]),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), bells, "{context}");
            assert_eq!(accepted_line(&output).as_deref(), accepted, "{context}");
        }
    }
}

/// On the measured Readline 8.3 host, Ctrl-W retains a query containing one
/// of the measured separators (ASCII whitespace, `-`, `,`, `_`, `.`) instead
/// of clearing it. The four traces here cover whitespace alone: a retained
/// query rings once, except when trailing whitespace follows a query with no
/// other separator and a match is active, and a later failing key shows the
/// failed prompt while the selected match is accepted. These are measured
/// cases, not a general GNU word-rubout model.
#[test]
fn bash_readline_and_sushline_retain_multiword_search_query_on_ctrl_w() {
    if !host_carries_measured_release() {
        eprintln!(
            "Multi-word search Ctrl-W was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    for (name, keys, bells, accepted, failed_prompt) in [
        (
            "multiword_then_q",
            b"\x12abc xyz\x17Q\r\r".as_slice(),
            2,
            Some("abc xyz"),
            true,
        ),
        (
            "two_ctrl_w_then_q",
            b"\x12abc xyz\x17\x17Q\r\r".as_slice(),
            3,
            Some("abc xyz"),
            true,
        ),
        (
            "trailing_space_then_q",
            b"\x12abc \x17Q\r\r".as_slice(),
            1,
            Some("abc xyz"),
            true,
        ),
        (
            "single_word_then_q",
            b"\x12abc\x17Q\r\r".as_slice(),
            1,
            Some("abcQ"),
            false,
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", &["abcQ", "abc xyz"]),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", &["abcQ", "abc xyz"]),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), bells, "{context}");
            assert_eq!(accepted_line(&output).as_deref(), accepted, "{context}");
            assert_eq!(
                output.contains("failed reverse-i-search"),
                failed_prompt,
                "{context}"
            );
        }
    }
}

/// Paired measurements for the retained-query bell and acceptance rules on
/// the Readline 8.3 host: a query with a measured separator keeps the
/// displayed line even when no key ever matched, a no-match Ctrl-W rings
/// twice, and the measured punctuation separators (`-`, `,`, `_`, `.`) retain
/// the query just as whitespace does. These traces only pin the listed keys
/// and histories; they do not claim a general GNU word-rubout model.
#[test]
fn bash_readline_and_sushline_ctrl_w_measured_separators_and_no_match() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!(
            "Search Ctrl-W separators and no-match cases were measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    for (name, keys, history, bells, accepted, failed_prompt) in [
        (
            "no_match_after_match",
            b"\x12zzz www\x17\r\r".as_slice(),
            &["abc xyz"][..],
            8,
            Some("abc xyz"),
            true,
        ),
        (
            "no_match_empty_history",
            b"\x12abc xyz\x17\r\r".as_slice(),
            &[][..],
            9,
            Some(""),
            true,
        ),
        (
            "no_match_trailing_space",
            b"\x12zzz \x17\r\r".as_slice(),
            &["abc xyz"][..],
            5,
            Some("abc xyz"),
            true,
        ),
        (
            "match_trailing_space_two_words",
            b"\x12abc xyz \x17\r\r".as_slice(),
            &["abc xyz "][..],
            1,
            Some("abc xyz "),
            false,
        ),
        (
            "hyphen_then_q",
            b"\x12foo-bar\x17Q\r\r".as_slice(),
            &["foo-bar", "foo bar"][..],
            2,
            Some("foo-bar"),
            true,
        ),
        (
            "comma_then_q",
            b"\x12abc,xyz\x17Q\r\r".as_slice(),
            &["abc,xyz", "foo bar"][..],
            2,
            Some("abc,xyz"),
            true,
        ),
        (
            "underscore_then_q",
            b"\x12abc_xyz\x17Q\r\r".as_slice(),
            &["abc_xyz", "foo bar"][..],
            2,
            Some("abc_xyz"),
            true,
        ),
        (
            "dot_then_q",
            b"\x12abc.xyz\x17Q\r\r".as_slice(),
            &["abc.xyz", "foo bar"][..],
            2,
            Some("abc.xyz"),
            true,
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", history),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?} history={history:?}: {output:?}");
            assert_eq!(bell_count(&output), bells, "{context}");
            assert_eq!(accepted_line(&output).as_deref(), accepted, "{context}");
            assert_eq!(
                output.contains("failed reverse-i-search"),
                failed_prompt,
                "{context}"
            );
        }
    }
}

/// A query extension that fails after a match was displayed keeps that
/// match on the measured Readline 8.3 host: Enter accepts the line the search
/// showed and rings once for the failed extension.
#[test]
fn bash_readline_and_sushline_accept_last_match_after_failed_query() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!(
            "Failed-query acceptance was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let keys = b"\x12ab\r";
    let history = ["alpha one", "beta two", "alpha three"];
    for (editor, output) in [
        (
            "Bash",
            run_bash_readline_with_bindings_and_history(keys, "", &history),
        ),
        (
            "Sushline",
            run_sushline_harness_with_inputrc_and_history(keys, "", &history),
        ),
    ] {
        let context = format!("{editor} keys={keys:?}: {output:?}");
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("alpha three"),
            "{context}"
        );
        assert_eq!(bell_count(&output), 1, "{context}");
    }
}

/// Deleting a query byte after a reverse-search repeat keeps the reached
/// entry: GNU does not jump back to the newer history line when the shortened
/// query still matches the displayed one. A failed extension keeps that entry
/// too, so its recovery deletion and the next extension both stay there; a
/// deletion that makes the query empty keeps the repeated line. The paired
/// rows pin accepted lines and bell counts, not redisplay bytes.
#[test]
fn bash_readline_and_sushline_delete_query_after_repeat_keeps_reached_match() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!(
            "Query deletion after repeat was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    for (name, keys, history, accepted, bells) in [
        (
            "empty_at_match",
            &b"\x12b\x7f\nX\r"[..],
            &["abc"][..],
            "aXbc",
            2,
        ),
        (
            "empty_before_command",
            b"foo\x12c\x08\x02X\r",
            &["abc"],
            "aXbc",
            2,
        ),
        (
            "empty_after_failure",
            b"foo\x12z\x7f\nX\r",
            &["abc"],
            "Xfoo",
            3,
        ),
        ("fresh_empty", b"foo\x02\x12\nX\r", &["abc"], "foXo", 0),
        (
            "initial_match_control",
            &b"\x12abc\x7f\r\r"[..],
            &["alpha", "abc"][..],
            "abc",
            0,
        ),
        (
            "failed_extension_recovery",
            &b"\x12a\x12b\x7f\r\r"[..],
            &["alpha", "abc"][..],
            "alpha",
            1,
        ),
        (
            "failed_extension_then_del",
            &b"\x12a\x12bx\x7f\r\r"[..],
            &["alpha", "abc"][..],
            "alpha",
            3,
        ),
        (
            "failed_abc_extension_then_del",
            &b"\x12a\x12bc\x7f\r\r"[..],
            &["alpha", "abc"][..],
            "alpha",
            3,
        ),
        (
            "repeat_then_empty_query",
            &b"\x12a\x12\x7f\r\r"[..],
            &["alpha", "abc"][..],
            "alpha",
            2,
        ),
        (
            "two_repeats_successful_extension_then_del",
            &b"\x12a\x12\x12l\x7f\r\r"[..],
            &["alpha", "abeta", "abc"][..],
            "alpha",
            0,
        ),
        (
            "two_repeats_failed_extension_then_del",
            &b"\x12a\x12\x12z\x7f\r\r"[..],
            &["alpha", "abeta", "abc"][..],
            "abeta",
            1,
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", history),
            ),
        ] {
            let context = format!("{name}: {editor} keys={keys:?} history={history:?}: {output:?}");
            assert_eq!(bell_count(&output), bells, "{context}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
        }
    }
}

/// Paired Bash 5.3 / Readline 8.3 PTY measurements (empty INPUTRC, 80x24): a
/// repeated reverse search first walks earlier occurrences inside the
/// displayed entry, then moves to the previous matching entry and starts at
/// its last occurrence. A repeat that exhausts both keeps the line and rings;
/// the next repeat rings again. In-line occurrences may overlap by one byte.
/// Each row lists the query and the accepted line with the exact bell count
/// after zero or more repeats.
#[test]
fn bash_readline_and_sushline_repeat_reverse_search_occurrences() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!(
            "Within-entry search repeats were measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    type RepeatCase<'a> = (&'a [&'a str], &'a str, &'a [(&'a str, usize)]);
    let cases: &[RepeatCase<'_>] = &[
        (
            &["aaa"],
            "a",
            &[("aaa", 0), ("aaa", 0), ("aaa", 0), ("aaa", 1), ("aaa", 2)],
        ),
        (
            &["beta", "alpha"],
            "a",
            &[
                ("alpha", 0),
                ("alpha", 0),
                ("beta", 0),
                ("beta", 1),
                ("beta", 2),
            ],
        ),
        (
            &["alpha one", "beta two", "alpha three"],
            "a",
            &[
                ("alpha three", 0),
                ("alpha three", 0),
                ("beta two", 0),
                ("alpha one", 0),
                ("alpha one", 0),
            ],
        ),
        (
            &["xalpha", "beta"],
            "a",
            &[("beta", 0), ("xalpha", 0), ("xalpha", 0), ("xalpha", 1)],
        ),
        (
            &["a1", "x2", "a3", "x4", "a5"],
            "a",
            &[("a5", 0), ("a3", 0), ("a1", 0), ("a1", 1)],
        ),
        (
            &["aaaa"],
            "aa",
            &[
                ("aaaa", 0),
                ("aaaa", 0),
                ("aaaa", 0),
                ("aaaa", 1),
                ("aaaa", 2),
            ],
        ),
        (
            &["aXaXa"],
            "aXa",
            &[("aXaXa", 0), ("aXaXa", 0), ("aXaXa", 1), ("aXaXa", 2)],
        ),
    ];
    for (history, query, steps) in cases {
        for (repeats, (expected, bells)) in steps.iter().enumerate() {
            let mut keys = b"\x12".to_vec();
            keys.extend_from_slice(query.as_bytes());
            keys.extend(std::iter::repeat_n(0x12, repeats));
            keys.push(b'\r');
            for (editor, output) in [
                (
                    "Bash",
                    run_bash_readline_with_bindings_and_history(&keys, "", history),
                ),
                (
                    "Sushline",
                    run_sushline_harness_with_inputrc_and_history(&keys, "", history),
                ),
            ] {
                let context = format!(
                    "{editor} history={history:?} query={query:?} repeats={repeats}: {output:?}"
                );
                assert_eq!(
                    accepted_line(&output).as_deref(),
                    Some(*expected),
                    "{context}"
                );
                assert_eq!(bell_count(&output), *bells, "{context}");
            }
        }
    }
}

/// Bash 5.3 / Readline 8.3 PTY finding: Ctrl-R selects the last `a` in
/// `xayazaw`, and one repeat steps to the previous occurrence. LF terminates
/// the search without executing it, so the following `!` lands at that
/// selected byte offset. Both cases were measured with zero bells on the
/// oracle host.
#[test]
fn bash_readline_and_sushline_isearch_termination_keeps_selected_occurrence() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Search termination was measured on Readline 8.3");
        return;
    }
    let history = ["xayazaw"];
    for (repeats, expected) in [(0, "xayaz!aw"), (1, "xay!azaw")] {
        let mut keys = b"\x12a".to_vec();
        keys.extend(std::iter::repeat_n(b'\x12', repeats));
        keys.extend_from_slice(b"\n!\r");
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(&keys, "", &history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(&keys, "", &history),
            ),
        ] {
            let context = format!("{editor} repeats={repeats} keys={keys:?}: {output:?}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(expected),
                "{context}"
            );
            assert_eq!(bell_count(&output), 0, "{context}");
        }
    }
}

/// GNU Readline 8.3 selects the later `abc` in the stored `abcabc`, but the
/// live buffer was shortened to `abc`; LF terminates at the query in the
/// accepted buffer, so the following `!` lands before it. Both hosts ring no
/// bell.
#[test]
fn bash_readline_and_sushline_isearch_termination_after_shortened_live_edit() {
    assert_isearch_termination_case(
        "shortened live edit",
        &["abcabc"],
        b"\x10\x7f\x7f\x7f\x12abc\n!\r",
        "!abc",
        0,
    );
}

/// The stored match is the last `abc` in `abcabcabc` (byte 6), but the live
/// buffer was shortened to `abcabc`. GNU resumes at the last occurrence of
/// the query in that buffer (byte 3), so LF followed by `!` accepts
/// `abc!abc`. Both hosts ring no bell.
#[test]
fn bash_readline_and_sushline_isearch_termination_after_shortened_live_edit_last_occurrence() {
    assert_isearch_termination_case(
        "shortened live edit at the last occurrence",
        &["abcabcabc"],
        b"\x10\x7f\x7f\x7f\x12abc\n!\r",
        "abc!abc",
        0,
    );
}

/// One repeat steps from the stored last `abc` (byte 6) to byte 3 in
/// `abcabcabc`, while the live buffer was shortened to `abcabc`. GNU rebases
/// that selection to byte 0 of the accepted buffer, so `!` lands at its start.
#[test]
fn bash_readline_and_sushline_isearch_termination_after_shortened_live_edit_one_repeat() {
    assert_isearch_termination_case(
        "one repeat after a shortened live edit",
        &["abcabcabc"],
        b"\x10\x7f\x7f\x7f\x12abc\x12\n!\r",
        "!abcabc",
        0,
    );
}

/// A second repeat exhausts the occurrences in the history entry committed
/// at search entry: both hosts accept the buffer at byte 0 and ring once.
/// Only the accepted line and the measured bell counts are pinned.
#[test]
fn bash_readline_and_sushline_isearch_termination_after_shortened_live_edit_two_repeats() {
    assert_isearch_termination_case(
        "two repeats after a shortened live edit",
        &["abcabcabc"],
        b"\x10\x7f\x7f\x7f\x12abc\x12\x12\n!\r",
        "!abcabc",
        1,
    );
}

/// With a prefix, the selected stored byte 4 shifts to byte 1 of the
/// shortened live `xabcabc`, and `!` lands after the prefix on both hosts.
#[test]
fn bash_readline_and_sushline_isearch_termination_after_shortened_live_edit_one_repeat_with_prefix()
{
    assert_isearch_termination_case(
        "one repeat after a shortened live edit with prefix",
        &["xabcabcabc"],
        b"\x10\x7f\x7f\x7f\x12abc\x12\n!\r",
        "x!abcabc",
        0,
    );
}

/// A prefix with the point moved to the end starts the reverse search at the
/// last occurrence in the edited line; GNU and Sushline both accept
/// `xabc!abc` with no bell.
#[test]
fn bash_readline_and_sushline_isearch_termination_after_prepend_and_end() {
    assert_isearch_termination_case(
        "prepend and end point",
        &["abcabc"],
        b"\x10\x01x\x1b[F\x12abc\n!\r",
        "xabc!abc",
        0,
    );
}

/// GNU's reverse byte scan starts at the search point and finds the
/// overlapping `aa` beginning at byte 1, while a first-occurrence shortcut
/// would select byte 0. Both hosts accept `a!aaX` with no bell.
#[test]
fn bash_readline_and_sushline_isearch_termination_keeps_an_overlapping_occurrence() {
    assert_isearch_termination_case(
        "overlapping occurrence",
        &["aaa"],
        b"\x10X\x01\x06\x12aa\n!\r",
        "a!aaX",
        0,
    );
}

/// GNU's reverse byte scan steps backwards from the search point. When the
/// point lies strictly inside an overlapping occurrence, the occurrence that
/// starts before the point wins; a point inside a later extent selects that
/// later start. Both hosts accept the same lines with no bell.
#[test]
fn bash_readline_and_sushline_isearch_termination_inside_an_overlap() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Overlapping search point was measured on Readline 8.3");
        return;
    }
    let cases: &[(&[&str], &[u8], &str)] = &[
        (&["ababab"], b"\x10X\x01\x06\x12abab\n!\r", "!abababX"),
        (&["abababa"], b"\x10X\x01\x06\x12aba\n!\r", "!abababaX"),
        (
            &["ababab"],
            b"\x10X\x01\x06\x06\x06\x12abab\n!\r",
            "ab!ababX",
        ),
    ];
    for (history, keys, expected) in cases {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", history),
            ),
        ] {
            let context = format!("{editor} keys={keys:?}: {output:?}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(*expected),
                "{context}"
            );
            assert_eq!(bell_count(&output), 0, "{context}");
        }
    }
}

/// A forward query can resolve in a newer history entry than the one whose
/// point started the search. That point says nothing about the newer entry,
/// so GNU rings nothing there; the accepted line already agrees.
#[test]
fn bash_readline_and_sushline_forward_search_bells_in_a_newer_entry() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Forward search bells were measured on Readline 8.3");
        return;
    }
    let history = ["abcabc", "mid", "xxxabc"];
    let bindings = r#""\C-t": forward-search-history"#;
    let keys = b"\x10\x10\x10\x1b[F\x14x\n!\r";
    for (editor, output) in [
        (
            "Bash",
            run_bash_readline_with_bindings_and_history(keys, bindings, &history),
        ),
        (
            "Sushline",
            run_sushline_harness_with_inputrc_and_history(keys, bindings, &history),
        ),
    ] {
        let context = format!("{editor} keys={keys:?}: {output:?}");
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("!xxxabc"),
            "{context}"
        );
        assert_eq!(bell_count(&output), 0, "{context}");
    }
}

/// GNU's first forward search ignores occurrences behind the start point in
/// the cursor entry: when none lie at or after the point it selects the first
/// newer matching entry, falling back to the cursor entry only when no newer
/// entry matches. A match in a newer entry keeps its own occurrence rank; the
/// cursor's point does not filter it or ring the bell. Ctrl-T stands in for
/// Ctrl-S because the PTY's XOFF flow control swallows that byte.
#[test]
fn bash_readline_and_sushline_forward_isearch_skips_the_point_entry_without_a_later_match() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Forward search entry skip was measured on Readline 8.3");
        return;
    }
    let bindings = r#""\C-t": forward-search-history"#;
    let end = b"\x1b[F".as_slice();
    let after_three = b"\x01\x1b[C\x1b[C\x1b[C".as_slice();
    let after_four = b"\x01\x1b[C\x1b[C\x1b[C\x1b[C".as_slice();
    let after_five = b"\x01\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C".as_slice();
    struct Case<'a> {
        name: &'a str,
        history: &'a [&'a str],
        backs: usize,
        point: &'a [u8],
        query: &'a [u8],
        accepted: &'a str,
        bells: usize,
    }
    let cases = [
        Case {
            name: "newer entry from the end",
            history: &["abcabc", "mid", "xxxabc"],
            backs: 3,
            point: end,
            query: b"abc",
            accepted: "xxx!abc",
            bells: 0,
        },
        Case {
            name: "matching occurrence at the point",
            history: &["abcabc", "mid", "xxxabc"],
            backs: 3,
            point: after_three,
            query: b"abc",
            accepted: "abc!abc",
            bells: 0,
        },
        Case {
            name: "point past both cursor occurrences",
            history: &["abcabc", "mid", "xxxabc"],
            backs: 3,
            point: after_four,
            query: b"abc",
            accepted: "xxx!abc",
            bells: 0,
        },
        Case {
            name: "point inside the last cursor occurrence",
            history: &["abcabc", "mid", "xxxabc"],
            backs: 3,
            point: after_five,
            query: b"abc",
            accepted: "xxx!abc",
            bells: 0,
        },
        Case {
            name: "no newer match falls back to the cursor entry",
            history: &["abcabc", "mid"],
            backs: 2,
            point: end,
            query: b"abc",
            accepted: "!abcabc",
            bells: 3,
        },
        Case {
            name: "first newer matching entry wins",
            history: &["abcabc", "mid", "yyyabc", "zzzabc"],
            backs: 4,
            point: end,
            query: b"abc",
            accepted: "yyy!abc",
            bells: 0,
        },
        Case {
            name: "shorter query in a newer entry",
            history: &["aaa", "mid", "xaa"],
            backs: 3,
            point: end,
            query: b"aa",
            accepted: "x!aa",
            bells: 0,
        },
    ];
    for case in &cases {
        let mut keys = vec![0x10; case.backs];
        keys.extend_from_slice(case.point);
        keys.extend_from_slice(b"\x14");
        keys.extend_from_slice(case.query);
        keys.extend_from_slice(b"\n!\r");
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(&keys, bindings, case.history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(&keys, bindings, case.history),
            ),
        ] {
            let context = format!("{} {editor} keys={keys:?}: {output:?}", case.name);
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(case.accepted),
                "{context}"
            );
            assert_eq!(bell_count(&output), case.bells, "{context}");
        }
    }
}

/// GNU's forward incremental search starts at the point where the search
/// began and advances one occurrence per repeat. Ctrl-T stands in for Ctrl-S
/// because the PTY's XOFF flow control otherwise swallows that byte. The
/// last cases also pin that each failed forward query byte rings once on
/// both hosts, while a successful query rings nothing.
#[test]
fn bash_readline_and_sushline_forward_isearch_termination_uses_the_start_point() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Forward search termination was measured on Readline 8.3");
        return;
    }
    let history = ["abcabc"];
    let bindings = r#""\C-t": forward-search-history"#;
    let cases: &[(&str, &[u8], &str, usize, usize)] = &[
        (
            "point before the second occurrence",
            b"\x10\x01\x1b[C\x1b[C\x1b[C\x14abc\n!\r",
            "abc!abc",
            0,
            0,
        ),
        (
            "one repeat after a prefix",
            b"\x10\x01x\x14abc\x14\n!\r",
            "xabc!abc",
            0,
            0,
        ),
        (
            "one failing byte after end",
            b"\x10\x01x\x1b[F\x14a\n!\r",
            "!xabcabc",
            1,
            1,
        ),
        (
            "two failing bytes after end",
            b"\x10\x01x\x1b[F\x14ab\n!\r",
            "!xabcabc",
            2,
            2,
        ),
        (
            "three failing bytes after end",
            b"\x10\x01x\x1b[F\x14abc\n!\r",
            "!xabcabc",
            3,
            3,
        ),
        (
            "failing query from line start",
            b"\x10\x01\x14zzz\n!\r",
            "!abcabc",
            3,
            3,
        ),
    ];
    for (name, keys, expected, bash_bells, sushline_bells) in cases {
        for (editor, output, bells) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, bindings, &history),
                *bash_bells,
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, bindings, &history),
                *sushline_bells,
            ),
        ] {
            let context = format!("{name} {editor} keys={keys:?}: {output:?}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(*expected),
                "{context}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
        }
    }
}

/// Appending the query itself makes the live line end with the stored entry.
/// The selected last occurrence stays last, so `!` lands before the appended
/// copy on both hosts with no bell.
#[test]
fn bash_readline_and_sushline_isearch_termination_after_appended_query_copy() {
    assert_isearch_termination_case(
        "appended query copy",
        &["abcabc"],
        b"\x10\x1b[Fabc\x12abc\n!\r",
        "abcabc!abc",
        0,
    );
}

/// A repeated reverse search on an edited multibyte line steps to the middle
/// occurrence in the stored entry and in the accepted buffer.
#[test]
fn bash_readline_and_sushline_isearch_termination_after_multibyte_appended_suffix() {
    assert_isearch_termination_case(
        "multibyte appended suffix",
        &["äxäxäx"],
        b"\x10\x1b[FZ\x12\xc3\xa4\x12\n!\r",
        "äx!äxäxZ",
        0,
    );
}

/// Single reverse searches after one- and two-byte tail removals, and after a
/// prefixed tail removal, keep the last occurrence in the edited buffer. These
/// shapes are where a first-occurrence fallback or a suffix guard diverge from
/// GNU; all three accept with no bell on both hosts.
#[test]
fn bash_readline_and_sushline_isearch_termination_after_partial_tail_edits() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Partial tail edits were measured on Readline 8.3");
        return;
    }
    for (shape, entry, keys, expected) in [
        (
            "one byte removed",
            "abcabcabc",
            b"\x10\x7f\x12abc\n!\r".as_slice(),
            "abc!abcab",
        ),
        (
            "two bytes removed",
            "abcabcabc",
            b"\x10\x7f\x7f\x12abc\n!\r".as_slice(),
            "abc!abca",
        ),
        (
            "three bytes removed with a prefix",
            "xabcabcabc",
            b"\x10\x7f\x7f\x7f\x12abc\n!\r".as_slice(),
            "xabc!abc",
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", &[entry]),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", &[entry]),
            ),
        ] {
            let context = format!("{shape} {editor} keys={keys:?}: {output:?}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(expected),
                "{context}"
            );
            assert_eq!(bell_count(&output), 0, "{context}");
        }
    }
}

/// A suffix appended to the recalled history line leaves the stored last
/// `abc` as the last occurrence of the accepted `abcabcabcX` buffer too, so
/// termination resumes at byte 6 and `!` lands before the final group.
#[test]
fn bash_readline_and_sushline_isearch_termination_after_appended_live_edit_last_occurrence() {
    assert_isearch_termination_case(
        "appended live edit at the last occurrence",
        &["abcabcabc"],
        b"\x10\x1b[FX\x12abc\n!\r",
        "abcabc!abcX",
        0,
    );
}

/// One repeat steps to the middle `abc` of the stored entry and of the
/// accepted line with its appended suffix: both hosts accept `abc!abcabcX`
/// with no bell.
#[test]
fn bash_readline_and_sushline_isearch_termination_after_appended_live_edit_one_repeat() {
    assert_isearch_termination_case(
        "one repeat after an appended live edit",
        &["abcabcabc"],
        b"\x10\x1b[FX\x12abc\x12\n!\r",
        "abc!abcabcX",
        0,
    );
}

/// Prepending a byte keeps the first `abc` of the accepted line selected on
/// both hosts; the stored last occurrence is not rebased across the prefix.
#[test]
fn bash_readline_and_sushline_isearch_termination_after_prepended_live_edit() {
    assert_isearch_termination_case(
        "prepended live edit",
        &["abcabcabc"],
        b"\x10\x01X\x12abc\n!\r",
        "X!abcabcabc",
        0,
    );
}

/// Folded multibyte query characters arrive one at a time through a PTY. The
/// paired C.UTF-8 measurements cover equal-length folding (each Ä lowers to
/// ä) and overlapping matches inside one history entry; no general Unicode
/// folding claim is made.
#[test]
fn bash_readline_and_sushline_repeat_folded_multibyte_search_occurrences() {
    require_oracle_host();
    if !c_utf8_locale_available() || !host_carries_measured_release() {
        eprintln!("Folded multibyte repeats were measured on Readline 8.3 in C.UTF-8");
        return;
    }
    let inputrc = "set search-ignore-case on";
    let locale_env = [("LC_ALL", "C.UTF-8")];
    for (history, bells) in [("äää", [0, 0, 1, 2]), ("ääää", [0, 0, 0, 1])] {
        for (repeats, bells) in bells.into_iter().enumerate() {
            let mut keys = b"\x12".to_vec();
            keys.extend_from_slice("ÄÄ".as_bytes());
            keys.extend(std::iter::repeat_n(0x12, repeats));
            keys.push(b'\r');
            let history = [history];
            for (editor, output) in [
                (
                    "Bash",
                    run_bash_readline_with_inputrc_file_and_history_and_env(
                        &keys,
                        inputrc,
                        &history,
                        &locale_env,
                    ),
                ),
                (
                    "Sushline",
                    run_sushline_harness_with_inputrc_and_history_and_env(
                        &keys,
                        inputrc,
                        &history,
                        &locale_env,
                    ),
                ),
            ] {
                let context = format!("{editor} history={history:?} repeats={repeats}: {output:?}");
                assert_eq!(
                    accepted_line(&output).as_deref(),
                    Some(history[0]),
                    "{context}"
                );
                assert_eq!(bell_count(&output), bells, "{context}");
            }
        }
    }
}

/// Paired C.UTF-8 measurements pin accepted lines and bell sequences for
/// cross-width folds whose raw query is longer than the match line. These
/// cases do not establish a general Unicode-folding rule.
#[test]
fn bash_readline_and_sushline_shrinking_fold_search_repeats() {
    require_oracle_host();
    if !c_utf8_locale_available() || !host_carries_measured_release() {
        eprintln!("Shrinking-fold repeats were measured on Readline 8.3 in C.UTF-8");
        return;
    }
    let inputrc = "set search-ignore-case on";
    let locale_env = [("LC_ALL", "C.UTF-8")];
    for (query, history, bells) in [
        ("İİ", "iii", [1, 2, 3, 4]),
        ("İİ", "iiii", [0, 0, 1, 2]),
        ("KK", "kkkk", [0, 1, 2, 3]),
    ] {
        for (repeats, bells) in bells.into_iter().enumerate() {
            let mut keys = b"\x12".to_vec();
            keys.extend_from_slice(query.as_bytes());
            keys.extend(std::iter::repeat_n(0x12, repeats));
            keys.push(b'\r');
            let history = [history];
            for (editor, output) in [
                (
                    "Bash",
                    run_bash_readline_with_inputrc_file_and_history_and_env(
                        &keys,
                        inputrc,
                        &history,
                        &locale_env,
                    ),
                ),
                (
                    "Sushline",
                    run_sushline_harness_with_inputrc_and_history_and_env(
                        &keys,
                        inputrc,
                        &history,
                        &locale_env,
                    ),
                ),
            ] {
                let context = format!(
                    "{editor} query={query:?} history={history:?} repeats={repeats}: {output:?}"
                );
                assert_eq!(
                    accepted_line(&output).as_deref(),
                    Some(history[0]),
                    "{context}"
                );
                assert_eq!(bell_count(&output), bells, "{context}");
            }
        }
    }
}

/// Paired C.UTF-8 measurements for incremental search with a history entry
/// shorter than the first query character. Moved-to rows pin the skip; cursor
/// rows start on the short entry and pin that it stays reachable. Only these
/// measured shapes are pinned; no general Unicode-folding rule follows from them.
#[test]
fn bash_readline_and_sushline_short_history_fold_search() {
    require_oracle_host();
    if !c_utf8_locale_available() || !host_carries_measured_release() {
        eprintln!("Short-history folds were measured on Readline 8.3 in C.UTF-8");
        return;
    }
    let inputrc = "set search-ignore-case on";
    let locale_env = [("LC_ALL", "C.UTF-8")];
    for (prefix, query, history, accepted, bells) in [
        (b"" as &[u8], "K", &["k", "zzzzzzzzzz"][..], "", 1),
        (b"", "KK", &["kkkk", "zzzzzzzzzz"][..], "kkkk", 0),
        (b"", "İ", &["i", "zzzzzzzzzz"][..], "", 1),
        (b"\x10\x10", "K", &["k", "zzzzzzzzzz"][..], "k", 0),
        (b"\x10\x10", "KK", &["k", "zzzzzzzzzz"][..], "k", 1),
        (b"", "K", &["k"][..], "", 1),
        (b"", "K", &["k", "k"][..], "", 1),
    ] {
        let mut keys = prefix.to_vec();
        keys.push(0x12);
        keys.extend_from_slice(query.as_bytes());
        keys.push(b'\r');
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_inputrc_file_and_history_and_env(
                    &keys,
                    inputrc,
                    history,
                    &locale_env,
                ),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history_and_env(
                    &keys,
                    inputrc,
                    history,
                    &locale_env,
                ),
            ),
        ] {
            let context = format!(
                "{editor} prefix={prefix:?} query={query:?} history={history:?}: {output:?}"
            );
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
        }
    }
}

/// The query is valid ASCII, but the last match is not valid UTF-8.
#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_retain_raw_history_match_after_failed_extension() {
    require_oracle_host();
    if !host_carries_measured_release() || !c_utf8_locale_available() {
        return;
    }
    let keys = b"\x12ab\r";
    let mut bash = portable_pty::CommandBuilder::new("bash");
    bash.env("LC_ALL", "C.UTF-8");
    bash.args([
        "--noprofile", "--norc", "-i", "-c",
        &format!(r#"history -c; history -s $'\xffa'; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'BASH_ACCEPTED_HEX:%s\n' "$(printf '%s' "$line" | od -An -v -tx1 | tr -d ' \n')""#),
    ]);
    for (editor, marker, output) in [
        (
            "Bash",
            "BASH_ACCEPTED_HEX:",
            run_pty_until(bash, keys, "BASH_ACCEPTED_HEX:"),
        ),
        (
            "Sushline",
            "SUSHLINE_ACCEPTED_HEX:",
            run_sushline_harness_with_raw_history_bytes_and_env(
                keys,
                "",
                b"\xffa\n",
                &[("LC_ALL", "C.UTF-8")],
            ),
        ),
    ] {
        assert_editor_bytewise_bytes(
            output.as_bytes(),
            marker,
            editor,
            "ff61",
            1,
            "raw history match",
            keys,
        );
    }
}

/// Quoting a raw byte into a query after a displayed match still leaves the
/// match on the accepted line. The match line is valid UTF-8 even though the
/// query is not; the byte validity of the query must not decide retention.
#[test]
fn bash_readline_and_sushline_retain_match_after_invalid_query_bytes() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Invalid-byte retention was measured on Readline 8.3");
        return;
    }
    let history = ["alpha one", "beta two", "alpha three"];
    for (name, keys, bells) in [
        ("one_quoted_byte", b"\x12a\x16\xffb\r".as_slice(), 2),
        (
            "two_quoted_bytes",
            b"\x12a\x16\xff\x16\xfeb\r".as_slice(),
            3,
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", &history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", &history),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some("alpha three"),
                "{context}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
        }
    }
}

/// Ctrl-H and DEL inside an incremental search delete the last query
/// character on the measured Readline 8.3 host and recompute the match. A
/// failed deletion rings once, with another bell when the shortened query is
/// empty and a third when the original query was empty; the displayed line
/// stays on the accepted line even when the shortened query has no match.
#[test]
fn bash_readline_and_sushline_keep_search_line_on_ctrl_h() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Ctrl-H search behavior was measured on Readline 8.3");
        return;
    }
    let history = ["alpha one", "beta two", "alpha three"];
    for (name, keys, accepted, bells) in [
        ("match", b"\x12a\x08\r".as_slice(), Some("alpha three"), 2),
        ("empty", b"\x12\x08\r".as_slice(), Some(""), 3),
        (
            "match_twice",
            b"\x12a\x08\x08\r".as_slice(),
            Some("alpha three"),
            5,
        ),
        ("empty_twice", b"\x12\x08\x08\r".as_slice(), Some(""), 6),
        ("empty_then_d", b"\x12\x08d\r".as_slice(), Some(""), 4),
        ("failed_then_ctrl_h", b"\x12d\x08\r".as_slice(), Some(""), 3),
        (
            "match_then_d",
            b"\x12a\x08d\r".as_slice(),
            Some("alpha three"),
            3,
        ),
        (
            "failed_query_then_ctrl_h",
            b"\x12ab\x08\r".as_slice(),
            Some("alpha three"),
            1,
        ),
        (
            "ctrl_h_then_new_query",
            b"\x12a\x08b\r".as_slice(),
            Some("beta two"),
            2,
        ),
        (
            "ctrl_h_then_del",
            b"\x12a\x08\x7f\r".as_slice(),
            Some("alpha three"),
            5,
        ),
        ("empty_del", b"\x12\x7f\r".as_slice(), Some(""), 3),
        (
            "match_del",
            b"\x12a\x7f\r".as_slice(),
            Some("alpha three"),
            2,
        ),
        ("failed_del", b"\x12d\x7f\r".as_slice(), Some(""), 3),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", &history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", &history),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(accepted_line(&output).as_deref(), accepted, "{context}");
            assert_eq!(bell_count(&output), bells, "{context}");
        }
    }
}

/// Deleting a still-unmatched query byte or character keeps GNU's single
/// bell when the shortened query remains non-empty, and a multibyte query
/// character is removed as a whole.
#[test]
fn bash_readline_and_sushline_delete_unmatched_search_query() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Search query deletion was measured on Readline 8.3");
        return;
    }
    let ascii: &[&str] = &["alpha one", "beta two", "alpha three"];
    let multibyte: &[&str] = &["ab", "aéb"];
    for (name, history, keys, accepted, bells) in [
        (
            "ctrl_h_unmatched",
            &ascii,
            b"\x12abc\x08\r".as_slice(),
            "alpha three",
            3,
        ),
        (
            "del_unmatched",
            &ascii,
            b"\x12abc\x7f\r".as_slice(),
            "alpha three",
            3,
        ),
        (
            "ctrl_h_twice_unmatched",
            &ascii,
            b"\x12abc\x08\x08\r".as_slice(),
            "alpha three",
            3,
        ),
        (
            "ctrl_h_thrice_unmatched",
            &ascii,
            b"\x12abc\x08\x08\x08\r".as_slice(),
            "alpha three",
            5,
        ),
        (
            "ctrl_h_then_failed",
            &ascii,
            b"\x12abd\x08\x08\r".as_slice(),
            "alpha three",
            3,
        ),
        (
            "ctrl_h_multibyte",
            &multibyte,
            b"\x12a\xc3\xa9\x08b\r".as_slice(),
            "ab",
            0,
        ),
        (
            "del_multibyte",
            &multibyte,
            b"\x12a\xc3\xa9\x7fb\r".as_slice(),
            "ab",
            0,
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", history),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
        }
    }
}

#[test]
fn search_delete_to_empty_marks_the_retained_match_failed() {
    require_oracle_host();
    if !host_carries_measured_release() {
        return;
    }
    // Bind Ctrl-T to the Ctrl-S command so PTY flow control cannot eat it.
    let bindings = r#""\C-t": forward-search-history"#;
    let history = &["alpha", "abc"];
    let reverse = "(failed reverse-i-search)`': ";
    let forward = "(failed i-search)`': ";
    for (suffix, prompt, line, offset, bells) in [
        (b"a\x7f".as_slice(), reverse, "abc", 0, 2),
        (b"b\x7f", reverse, "abc", 1, 2),
        (b"a\x7f\x12", reverse, "abc", 0, 2),
        (b"a\x7f\x14", forward, "abc", 0, 3),
        (b"\x12", "(reverse-i-search)`': ", "", 0, 0),
        (b"\x14", forward, "", 0, 1),
    ] {
        // The final empty DEL rings three times. Its first bell fences the
        // settled redraw, not the earlier failed frame before the repeat.
        let keys = &[b"\x12".as_slice(), suffix, b"\x7f\r"].concat();
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, bindings, history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, bindings, history),
            ),
        ] {
            let context = format!("{editor} {keys:?}: {output:?}");
            assert_eq!(bell_count(&output), bells + 3, "{context}");
            let fence = output.match_indices('\x07').nth(bells).unwrap().0;
            let mut screen = Screen::new(24, 80);
            screen.feed(&output.as_bytes()[..fence]);
            assert_eq!(
                screen.rows_text()[0],
                format!("{prompt}{line}").trim_end(),
                "{context}"
            );
            assert_eq!(screen.cursor(), (0, prompt.len() + offset), "{context}");
            assert_eq!(accepted_line(&output).as_deref(), Some(line), "{context}");
        }
    }
}

/// Deleting a failed extension back to a shorter query reproduces GNU's
/// stale-search-line behavior: the re-search first probes the query at offset
/// zero of the exhausted oldest entry, then steps below the retained match.
/// Both the extra SF_FAILED bell and the selected entry are paired, including
/// the case where the retained match is not the newest match for the shorter
/// query. Measurement scope is those exact key traces and histories.
#[test]
fn bash_readline_and_sushline_search_delete_to_earlier_match() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Search delete behavior was measured on Readline 8.3");
        return;
    }
    let first: &[&str] = &["alpha one", "beta two", "alpha three"];
    let reordered: &[&str] = &["beta two", "alpha one", "alpha three"];
    let fourth: &[&str] = &["alpha one", "beta two", "gamma three", "beta four"];
    let three: &[&str] = &["alpha one", "beta two", "beta three"];
    let retained_index0: &[&str] = &["abzeta", "beta two"];
    let retained_index0_offset0: &[&str] = &["bzeta", "beta two"];
    for (name, history, keys, accepted, bells) in [
        (
            "ctrl_h_earlier_match",
            first,
            b"\x12ba\x08\r".as_slice(),
            "beta two",
            2,
        ),
        (
            "del_earlier_match",
            first,
            b"\x12ba\x7f\r".as_slice(),
            "beta two",
            2,
        ),
        (
            "ctrl_h_first_entry",
            reordered,
            b"\x12ba\x08\r".as_slice(),
            "beta two",
            1,
        ),
        (
            "ctrl_h_unmatched_shorter",
            fourth,
            b"\x12gax\x08\r".as_slice(),
            "gamma three",
            2,
        ),
        (
            "two_deletes_to_last_match",
            fourth,
            b"\x12baxx\x08\x08\r".as_slice(),
            "beta four",
            5,
        ),
        (
            "newer_match_shorter_query",
            three,
            b"\x12bq\x08\r".as_slice(),
            "beta two",
            1,
        ),
        (
            "retained_index0_at_offset",
            retained_index0,
            b"\x12bzz\x08\r".as_slice(),
            "abzeta",
            2,
        ),
        (
            "retained_index0_at_offset0_control",
            retained_index0_offset0,
            b"\x12bzz\x08\r".as_slice(),
            "bzeta",
            1,
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", history),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
        }
    }
}

/// GNU's failed-search re-search is direction-independent: a forward search
/// whose extension fails re-searches strictly above the retained last-found
/// index when the query is deleted back. Forward-search-history is bound to
/// \C-t because the PTY reserves Ctrl-S for IXON flow control, and three
/// Ctrl-P presses start the search at the oldest entry. Measurement scope is
/// these exact key traces and histories; accepted lines are paired too.
#[test]
fn bash_readline_and_sushline_forward_search_delete_to_earlier_match() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Forward search delete behavior was measured on Readline 8.3");
        return;
    }
    let bindings = r#""\C-t": forward-search-history"#;
    let first: &[&str] = &["alpha one", "beta two", "alpha three"];
    let newest: &[&str] = &["alpha one", "alpha three", "beta two"];
    let oldest: &[&str] = &["beta two", "alpha one", "alpha three"];
    let disc: &[&str] = &["beta one", "alpha two", "beta three"];
    for (name, history, keys, accepted, bells) in [
        (
            "del",
            first,
            b"\x10\x10\x10\x14ba\x08\r".as_slice(),
            "beta two",
            2,
        ),
        (
            "newest_match",
            newest,
            b"\x10\x10\x10\x14ba\x08\r".as_slice(),
            "beta two",
            2,
        ),
        (
            "two_deletes",
            first,
            b"\x10\x10\x10\x14baxx\x08\x08\r".as_slice(),
            "beta two",
            5,
        ),
        (
            "oldest_match",
            oldest,
            b"\x10\x10\x10\x14ba\x08\r".as_slice(),
            "beta two",
            3,
        ),
        (
            "offset_zero_stale",
            disc,
            b"\x10\x10\x10\x14ba\x08\r".as_slice(),
            "beta three",
            2,
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, bindings, history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, bindings, history),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
        }
    }
}

/// GNU's forward isearch repeat after a failed extension rings twice: once
/// because the prior failure left the scan at the end of the displayed line
/// (the repeat cannot advance there) and once for the failed re-search. The
/// accepted line still follows the retained match. Forward-search-history is
/// bound to `C-t` because the PTY reserves Ctrl-S for IXON flow control, and
/// three Ctrl-P presses start the search at the oldest entry. Successful
/// repeats stay silent, and a repeat after a successful match then a failure
/// rings only on the failed repeat. A repeat that switches direction after a
/// failed search rings only the failed re-search bell. Backward failed repeats
/// and non-repeat deletions are unchanged controls. Both editors are asserted to the same
/// GNU-measured accepted lines and bell counts for these exact key traces.
#[test]
fn bash_readline_and_sushline_forward_repeat_after_failed_extension() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Forward repeat behavior was measured on Readline 8.3");
        return;
    }
    let bindings = r#""\C-t": forward-search-history"#;
    let zzzb: &[&str] = &["beta one", "gamma", "zzzb"];
    let disc: &[&str] = &["beta one", "alpha two", "beta three"];
    let succ: &[&str] = &["beta one", "beta two", "beta three"];
    let succ_fail: &[&str] = &["alpha", "beta one", "zzz"];
    for (name, history, keys, accepted, bells) in [
        (
            "repeat_after_failed_extension",
            zzzb,
            b"\x10\x10\x10\x14bz\x14\x08\r".as_slice(),
            "zzzb",
            4,
        ),
        (
            "other_history",
            disc,
            b"\x10\x10\x10\x14bz\x14\x08\r".as_slice(),
            "beta three",
            4,
        ),
        (
            "two_repeats",
            zzzb,
            b"\x10\x10\x10\x14bz\x14\x14\x08\r".as_slice(),
            "zzzb",
            6,
        ),
        (
            "longer_failed_extension",
            zzzb,
            b"\x10\x10\x10\x14bzbz\x14\x08\r".as_slice(),
            "zzzb",
            6,
        ),
        (
            "repeat_without_delete",
            zzzb,
            b"\x10\x10\x10\x14bz\x14\r".as_slice(),
            "zzzb",
            3,
        ),
        (
            "successful_repeat",
            succ,
            b"\x10\x10\x10\x14b\x14\r".as_slice(),
            "beta three",
            0,
        ),
        (
            "repeat_after_success_then_fail",
            succ_fail,
            b"\x10\x10\x10\x14b\x14\x14\r".as_slice(),
            "beta one",
            3,
        ),
        (
            "non_repeat_control",
            zzzb,
            b"\x10\x10\x10\x14bz\x08\r".as_slice(),
            "zzzb",
            2,
        ),
        (
            "switch_after_failed_reverse",
            zzzb,
            b"\x10\x10\x10\x12bq\x14\r".as_slice(),
            "beta one",
            2,
        ),
        (
            "switch_then_same_direction_repeat",
            zzzb,
            b"\x10\x10\x10\x12bq\x14\x14\r".as_slice(),
            "beta one",
            4,
        ),
        (
            "switch_from_unsaved_line",
            zzzb,
            b"\x12bq\x14\r".as_slice(),
            "zzzb",
            2,
        ),
        (
            "switch_from_unsaved_line_then_repeat",
            zzzb,
            b"\x12bq\x14\x14\r".as_slice(),
            "zzzb",
            4,
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, bindings, history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, bindings, history),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
        }
    }
}

/// On the measured GNU Readline 8.3 host, a direction-switch repeat that
/// follows a successful match keeps the currently displayed entry: GNU's
/// case -2 flips the search direction and re-checks the query at the unchanged
/// sline_index, so the match re-matches immediately without advancing in line
/// or stepping into history, and it rings nothing. This holds whether the
/// match came from a stored cursor or the unsaved line. A switch after a
/// failed extension instead re-searches and rings, already pinned by
/// `bash_readline_and_sushline_forward_repeat_after_failed_extension`; those
/// controls are repeated here to keep the distinction discriminating. Each
/// case is paired on the same oracle host with `C-t` bound to
/// `forward-search-history`.
#[test]
fn bash_readline_and_sushline_direction_switch_keeps_successful_match() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Direction-switch match behavior was measured on Readline 8.3");
        return;
    }
    let bindings = r#""\C-t": forward-search-history"#;
    let zzzb: &[&str] = &["beta one", "gamma", "zzzb"];
    for (name, keys, accepted, bells) in [
        // Stored cursor at the oldest entry; forward "b" matches "zzzb".
        (
            "stored_fwd_then_rev",
            b"\x10\x10\x10\x14b\x12\r".as_slice(),
            "zzzb",
            0,
        ),
        (
            "stored_rev_then_fwd",
            b"\x10\x10\x10\x12b\x14\r".as_slice(),
            "beta one",
            0,
        ),
        // A same-direction repeat after the switch still advances/keeps as GNU.
        (
            "stored_fwd_then_rev_repeat",
            b"\x10\x10\x10\x14b\x12\x12\r".as_slice(),
            "beta one",
            0,
        ),
        (
            "stored_rev_then_fwd_repeat",
            b"\x10\x10\x10\x12b\x14\x14\r".as_slice(),
            "zzzb",
            0,
        ),
        // A switch that keeps a live match confirms it for GNU case -2, so a
        // later switch back keeps it too rather than re-searching: the
        // displayed "beta one" is live in both directions at its point.
        (
            "stored_rev_fwd_rev",
            b"\x10\x10\x10\x12b\x14\x12\r".as_slice(),
            "beta one",
            0,
        ),
        (
            "stored_rev_fwd_rev_fwd",
            b"\x10\x10\x10\x12b\x14\x12\x14\r".as_slice(),
            "beta one",
            0,
        ),
        // Failed-extension switches must still re-search and ring.
        (
            "stored_fwd_fail_then_rev",
            b"\x10\x10\x10\x14bq\x12\r".as_slice(),
            "zzzb",
            2,
        ),
        (
            "stored_rev_fail_then_fwd",
            b"\x10\x10\x10\x12bq\x14\r".as_slice(),
            "beta one",
            2,
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, bindings, zzzb),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, bindings, zzzb),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
        }
    }
}

/// A forward search that exhausts the newer entries and falls back to the
/// cursor entry still rings one bell per query byte: GNU treats that query as
/// failed even though a `match_line` stays displayed. A direction switch from
/// that state must re-search, stepping back to the older matching entry, not
/// keep the displayed cursor entry. The control switches from a forward
/// search that genuinely matched a newer entry and must keep that match.
/// Both are paired on the same GNU 8.3 host with `C-t` bound to
/// `forward-search-history`.
#[test]
fn bash_readline_and_sushline_direction_switch_after_failed_forward_query() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Direction-switch match behavior was measured on Readline 8.3");
        return;
    }
    let bindings = r#""\C-t": forward-search-history"#;
    let history: &[&str] = &["abcabc", "abcabc2"];
    for (name, keys, accepted, bells) in [
        // One C-p leaves the cursor on "abcabc2"; forward "abc" has no
        // occurrence at or after the end point, so GNU rings per byte and
        // falls back to the cursor entry. C-r then steps back to "abcabc".
        (
            "bell_yet_live_fwd_then_rev",
            b"\x10\x14abc\x12\r".as_slice(),
            "abcabc",
            3,
        ),
        // Two C-p leave the cursor on "abcabc"; forward "abcabc2" genuinely
        // matches the newer entry, so C-r keeps that match and rings nothing.
        (
            "genuine_newer_match_fwd_then_rev",
            b"\x10\x10\x14abcabc2\x12\r".as_slice(),
            "abcabc2",
            0,
        ),
        // The re-search after the switch steps back once, then a same-direction
        // repeat stays on that older entry with no further bells.
        (
            "bell_yet_live_fwd_then_rev_repeat",
            b"\x10\x14abc\x12\x12\r".as_slice(),
            "abcabc",
            3,
        ),
        // The mirror switch from the oldest entry keeps the displayed entry:
        // search_query_failed is a forward-search state only.
        (
            "bwd_cursor_oldest_fallback_then_fwd",
            b"\x10\x10\x12abc\x14\r".as_slice(),
            "abcabc",
            0,
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, bindings, history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, bindings, history),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
        }
    }
}

/// On the measured GNU Readline 8.3 host, Ctrl-U in an incremental search
/// ends the search, establishes the selected line and then applies
/// unix-line-discard from the match start. A typed key after Ctrl-U exposes
/// the point; when nothing precedes the point GNU rings instead. An empty
/// query leaves an empty line and a failed query keeps the displayed line.
/// Each case is paired on the same oracle host.
#[test]
fn bash_readline_and_sushline_commit_search_line_on_ctrl_u() {
    for (name, keys, history, bells, accepted) in [
        (
            "matching_query_at_start",
            b"\x12abc xyz\x15Q\r".as_slice(),
            &["abcQ", "abc xyz"][..],
            1,
            Some("Qabc xyz"),
        ),
        (
            "empty_query",
            b"\x12\x15Q\r".as_slice(),
            &["abcQ", "abc xyz"][..],
            1,
            Some("Q"),
        ),
        (
            "failed_query",
            b"\x12zzz\x15Q\r".as_slice(),
            &["abcQ", "abc xyz"][..],
            3,
            Some("Qabc xyz"),
        ),
        (
            "no_following_key",
            b"\x12abc xyz\x15\r".as_slice(),
            &["abcQ", "abc xyz"][..],
            1,
            Some("abc xyz"),
        ),
        (
            "matching_query_after_prefix",
            b"\x12cd\x15Q\r".as_slice(),
            &["abcdef"][..],
            0,
            Some("Qcdef"),
        ),
        (
            "matching_query_after_prefix_no_follow",
            b"\x12cd\x15\r".as_slice(),
            &["abcdef"][..],
            0,
            Some("cdef"),
        ),
        (
            "prefix_before_space",
            b"\x12abc\x15Q\r".as_slice(),
            &["xxabc yy"][..],
            0,
            Some("Qabc yy"),
        ),
        (
            "match_at_start_kills_nothing",
            b"\x12ab\x15\r".as_slice(),
            &["abcdef"][..],
            1,
            Some("abcdef"),
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", history),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), bells, "{context}");
            assert_eq!(accepted_line(&output).as_deref(), accepted, "{context}");
        }
    }
}

/// Ending an incremental search with Ctrl-U dispatches a macro/string
/// rebinding on the established line. With Ctrl-U rebound to a literal `Q`,
/// the inserted text lands at the match point; command and named-command
/// rebindings still perform unix-line-discard in both editors.
#[test]
fn bash_readline_and_sushline_honor_ctrl_u_binding_in_isearch() {
    let keys = b"\x12cd\x15X\r".as_slice();
    let history = &["abcdef"][..];
    // GNU honors a macro/string rebinding of Ctrl-U during isearch, but a
    // command or named-command rebinding still performs unix-line-discard.
    for (label, bindings, expected) in [
        (r#"macro Q"#, r#""\C-u": "Q""#, "abQXcdef"),
        ("forward-char", r#""\C-u": forward-char"#, "Xcdef"),
        ("beginning-of-line", r#""\C-u": beginning-of-line"#, "Xcdef"),
        (
            "do-lowercase-version",
            r#""\C-u": do-lowercase-version"#,
            "Xcdef",
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, bindings, history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, bindings, history),
            ),
        ] {
            let context = format!("{label} {editor} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), 0, "{context}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(expected),
                "{context}"
            );
        }
    }
}

/// A macro rebinding of Ctrl-Y during incremental search is dispatched rather
/// than extending the query, while the measured command and named-command
/// rebindings keep the query-extension path and accept the original line
/// silently. With history `alpha beta`, `xyz` and keys `abc C-r b C-y Enter`,
/// the fixture pins each editor's own accepted line and bell count for these
/// INPUTRC forms only. It does not claim macro-text parity: GNU's trailing
/// quote in the originally measured INPUTRC variant is a separate
/// macro-parsing difference, and no general binding model is asserted.
#[test]
fn bash_readline_and_sushline_honor_ctrl_y_binding_in_isearch() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!(
            "Ctrl-Y binding in incremental search was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let keys = b"abc\x12b\x19\r".as_slice();
    let history = &["alpha beta", "xyz"][..];
    for (label, inputrc, bash_accepted, sushline_accepted) in [
        ("macro", "\"\\C-y\": \"XY\"\n", "aXYbc", "aXYbc"),
        ("forward-char", r#""\C-y": forward-char"#, "abc", "abc"),
        ("yank-pop", r#""\C-y": yank-pop"#, "abc", "abc"),
        ("yank", r#""\C-y": yank"#, "abc", "abc"),
        (
            "beginning-of-line",
            r#""\C-y": beginning-of-line"#,
            "abc",
            "abc",
        ),
    ] {
        for (editor, bells, accepted, output) in [
            (
                "Bash",
                0,
                bash_accepted,
                run_bash_readline_with_inputrc_file_and_history(keys, inputrc, history),
            ),
            (
                "Sushline",
                0,
                sushline_accepted,
                run_sushline_harness_with_inputrc_and_history(keys, inputrc, history),
            ),
        ] {
            let context = format!("{label} {editor} inputrc={inputrc:?} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), bells, "{context}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
        }
    }
}

/// An ordinary Readline command that terminates a successful incremental
/// search runs at the stored match offset in GNU Readline: _rl_isearch_fini
/// restores rl_point = sline_index after executing the command. These paired
/// fixtures pin that point for forward-char and end-of-line insertions in both
/// directions and after a direction switch; they do not establish a general
/// bound-command point rule.
#[test]
fn bash_readline_and_sushline_bound_command_keeps_isearch_match_point() {
    require_oracle_host();
    if !host_carries_measured_release() {
        return;
    }
    let bindings = r#""\C-t": forward-search-history"#;
    let history: &[&str] = &["other", "beta one", "zzzb"];
    let cases: &[(&str, &[u8], &str)] = &[
        (
            "switch then forward insert",
            b"\x10\x12b\x12\x14\x06Q\r",
            "bQeta one",
        ),
        (
            "switch then end insert",
            b"\x10\x12b\x12\x14\x05Q\r",
            "beta oneQ",
        ),
        ("switch then enter", b"\x10\x12b\x12\x14\r", "beta one"),
        ("reverse then forward insert", b"\x10\x12b\x06Q\r", "zzzbQ"),
        (
            "forward then forward insert",
            b"\x10\x12b\x14\x06Q\r",
            "zzzbQ",
        ),
        ("reverse then enter", b"\x10\x12b\r", "zzzb"),
    ];
    for (label, keys, accepted) in cases {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, bindings, history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, bindings, history),
            ),
        ] {
            let context = format!("{label} {editor} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), 0, "{context}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(*accepted),
                "{context}"
            );
        }
    }
}

/// Ctrl-Y after a failed cross-width fold query rings once when GNU treats the
/// skipped short history line as the extension point, and twice for the other
/// measured failed queries. These C.UTF-8 traces pin bell counts and accepted
/// lines for the listed queries, histories and Ctrl-Y counts only; they do not
/// establish a general Unicode-folding or Ctrl-Y bell rule.
#[test]
fn bash_readline_and_sushline_ctrl_y_cross_width_fold_bells() {
    require_oracle_host();
    if !c_utf8_locale_available() || !host_carries_measured_release() {
        eprintln!("Cross-width fold Ctrl-Y was measured on Readline 8.3 in C.UTF-8");
        return;
    }
    let inputrc = "set search-ignore-case on";
    let env = [("LC_ALL", "C.UTF-8")];
    for (query, history, ctrl_y_count, bells, accepted) in [
        ("K", &["k", "zzzzzzzzzz"][..], 1, 2, ""),
        ("K", &["k", "kk"][..], 1, 2, ""),
        ("K", &["k"][..], 2, 3, ""),
        // Controls: a one-byte-short line and a failed ASCII query keep the
        // ordinary two-bell no-match path; a matching fold stays silent.
        ("K", &["kk"][..], 1, 3, ""),
        ("i", &["k", "zzzzzzzzzz"][..], 1, 3, ""),
        ("K", &["kkkk"][..], 1, 1, "kkkk"),
    ] {
        let mut keys = b"\x12".to_vec();
        keys.extend_from_slice(query.as_bytes());
        keys.extend(std::iter::repeat_n(0x19, ctrl_y_count));
        keys.push(b'\r');
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_inputrc_file_and_history_and_env(
                    &keys, inputrc, history, &env,
                ),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history_and_env(
                    &keys, inputrc, history, &env,
                ),
            ),
        ] {
            let context = format!(
                "{editor} query={query:?} history={history:?} ctrl_y={ctrl_y_count}: {output:?}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
        }
    }
}

/// An ESC-prefixed key sequence in one input chunk ends incremental search as
/// a meta command: its binding runs at the match point, and an unbound meta
/// key rings once instead of inserting its character. The bell count for each
/// measured key sequence is included in the fixture.
#[test]
fn bash_readline_and_sushline_dispatch_esc_key_after_isearch() {
    let history = &["abcdef"][..];
    for (label, keys, bells, line) in [
        ("unbound meta-Q", b"\x12abc\x1bQ\r".as_slice(), 1, "abcdef"),
        ("meta-C-a", b"\x12abc\x1b\x01Q\r".as_slice(), 1, "Qabcdef"),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", history),
            ),
        ] {
            let context = format!("{label} {editor} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), bells, "{context}");
            assert_eq!(accepted_line(&output).as_deref(), Some(line), "{context}");
        }
    }
}

/// A lone UTF-8 lead byte followed by ESC ends an incremental search in a
/// UTF-8 locale; after the key-sequence timeout the next key edits the
/// established line.
#[test]
fn bash_and_sushline_end_search_on_escape_after_incomplete_utf8_prefix() {
    require_oracle_host();
    if !c_utf8_locale_available() {
        return;
    }

    let mut bash = portable_pty::CommandBuilder::new("bash");
    bash.env("LC_ALL", "C.UTF-8");
    bash.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    let mut sushline = sushline_harness_command();
    sushline.env("LC_ALL", "C.UTF-8");
    sushline.env("SUSHLINE_INPUTRC", "");
    sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline.env("SUSHLINE_HISTORY", "");

    for (editor, command) in [("Bash", bash), ("Sushline", sushline)] {
        let output = run_pty_paused_until(
            command,
            b"\x12\xc3\x1b",
            Duration::from_millis(700),
            b"X\r",
            "SUSHLINE_ACCEPTED:",
        );
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("X"),
            "{editor} keys=[0x12, 0xc3, ESC] then X: {output:?}"
        );
    }
}

/// A stale UTF-8 prefix before ESC keeps the prior successful match on the
/// measured Readline 8.3 host: ESC ends the search without the stale byte
/// and without a bell, so Enter accepts the matched line. The point after
/// terminate-without-execute is a separate pre-existing deviation, so this
/// fixture stops at Enter instead of inserting after ESC like the finding's
/// Z case does.
#[test]
fn bash_and_sushline_end_search_on_stale_prefix_escape_with_match() {
    require_oracle_host();
    if !c_utf8_locale_available() {
        return;
    }
    if !host_carries_measured_release() {
        eprintln!(
            "Stale-prefix ESC was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let history = &["alpha", "alphabet"][..];
    let history_commands = history
        .iter()
        .map(|entry| format!("history -s {}", shell_single_quote(entry)))
        .collect::<Vec<_>>()
        .join("; ");

    let mut bash = portable_pty::CommandBuilder::new("bash");
    bash.env("LC_ALL", "C.UTF-8");
    bash.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; {history_commands}; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    let mut sushline = sushline_harness_command();
    sushline.env("LC_ALL", "C.UTF-8");
    sushline.env("SUSHLINE_INPUTRC", "");
    sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline.env("SUSHLINE_HISTORY", history.join("\n"));

    for (editor, command) in [("Bash", bash), ("Sushline", sushline)] {
        let output = run_pty_paused_until(
            command,
            b"\x12a\xc3\x1b",
            Duration::from_millis(700),
            b"\r",
            "SUSHLINE_ACCEPTED:",
        );
        let context = format!("{editor} keys=[0x12, b'a', 0xc3, ESC] then Enter: {output:?}");
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("alphabet"),
            "{context}"
        );
        assert_eq!(bell_count(&output), 0, "{context}");
    }
}

/// After an incomplete UTF-8 prefix, Ctrl-W and Ctrl-Y discard the stale
/// byte and keep the prior query. GNU rings twice for a failed query, once
/// when the selected match ends at the line's end, and not at all for an
/// interior match. Enter then accepts the original or matched line.
#[test]
fn bash_readline_and_sushline_discard_stale_prefix_on_ctrl_w_and_ctrl_y() {
    require_oracle_host();
    if !c_utf8_locale_available() {
        return;
    }
    if !host_carries_measured_release() {
        eprintln!(
            "Stale-prefix Ctrl-W/Ctrl-Y was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let single = &["alpha"][..];
    let interior = &["alpha", "alphabet"][..];
    let env = [("LC_ALL", "C.UTF-8")];
    for (name, keys, history, bells, accepted) in [
        (
            "ctrl_w_empty",
            b"\x12\xc3\x17\n\n".as_slice(),
            single,
            2,
            "",
        ),
        (
            "ctrl_w_terminal",
            b"\x12a\xc3\x17\n\n".as_slice(),
            single,
            1,
            "alpha",
        ),
        (
            "ctrl_y_empty",
            b"\x12\xc3\x19\n\n".as_slice(),
            single,
            2,
            "",
        ),
        (
            "ctrl_y_terminal",
            b"\x12a\xc3\x19\n\n".as_slice(),
            single,
            1,
            "alpha",
        ),
        (
            "ctrl_w_interior",
            b"\x12a\xc3\x17\n\n".as_slice(),
            interior,
            0,
            "alphabet",
        ),
        (
            "ctrl_y_interior",
            b"\x12a\xc3\x19\n\n".as_slice(),
            interior,
            0,
            "alphabet",
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_inputrc_file_and_history_and_env(keys, "", history, &env),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history_and_env(keys, "", history, &env),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), bells, "{context}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
        }
    }
}

/// Ctrl-Y inside an emacs reverse incremental search keeps the query and the
/// selected match active instead of yanking into the line. These eight traces
/// pin the accepted line and bell count for both editors with history
/// `alpha beta`, `xyz`, `alphabet gamma`; they cover a failed query, a match
/// ending at end-of-line, an interior match, a failed query extension before
/// Ctrl-Y, a following C-r, and two Ctrl-Y in a row.
#[test]
fn bash_readline_and_sushline_keep_ctrl_y_in_incremental_search() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!(
            "Ctrl-Y in incremental search was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let history = &["alpha beta", "xyz", "alphabet gamma"][..];
    // Keys are literal bytes: 0x15 Ctrl-U, 0x12 Ctrl-R/C-r, 0x19 Ctrl-Y,
    // 0x0d Enter; `Z` extends the query that Ctrl-Y left active.
    for (name, keys, bells, accepted) in [
        (
            "unsaved_line_empty_query",
            b"abc\x15\x12\x19\r".as_slice(),
            2,
            "",
        ),
        (
            "unsaved_line_query_extended",
            b"abc\x15\x12\x19Z\r".as_slice(),
            3,
            "",
        ),
        ("empty_query", b"\x12\x19\r".as_slice(), 2, ""),
        (
            "terminal_match",
            b"\x12a\x19\r".as_slice(),
            1,
            "alphabet gamma",
        ),
        (
            "interior_match",
            b"\x12alph\x19\r".as_slice(),
            0,
            "alphabet gamma",
        ),
        (
            "failed_query_extension",
            b"\x12alphQ\x19\r".as_slice(),
            2,
            "alphabet gamma",
        ),
        (
            "ctrl_y_then_ctrl_r",
            b"\x12alph\x19\x12\r".as_slice(),
            1,
            "alphabet gamma",
        ),
        (
            "two_ctrl_y",
            b"\x12alph\x19\x19\r".as_slice(),
            1,
            "alphabet gamma",
        ),
        (
            "failed_query_then_two_ctrl_y",
            b"\x12alphQ\x19\x19\r".as_slice(),
            4,
            "alphabet gamma",
        ),
        (
            "failed_query_then_three_ctrl_y",
            b"\x12alphQ\x19\x19\x19\r".as_slice(),
            6,
            "alphabet gamma",
        ),
        (
            "failed_query_then_two_ctrl_y_then_z",
            b"\x12alphQ\x19\x19Z\r".as_slice(),
            5,
            "alphabet gamma",
        ),
        (
            "failed_short_query_then_two_ctrl_y",
            b"\x12alpQ\x19\x19\r".as_slice(),
            4,
            "alphabet gamma",
        ),
        (
            "failed_query_backspace_then_ctrl_y",
            b"\x12alphQ\x08\x19\r".as_slice(),
            2,
            "alphabet gamma",
        ),
        (
            "failed_query_backspace_then_ctrl_y_then_ctrl_r",
            b"\x12alphQ\x08\x19\x12\r".as_slice(),
            3,
            "alphabet gamma",
        ),
        (
            "failed_query_two_backspaces_then_ctrl_y",
            b"\x12alphQ\x08\x08\x19\r".as_slice(),
            2,
            "alphabet gamma",
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, "", history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, "", history),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(bell_count(&output), bells, "{context}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
        }
    }
}

/// Readline 8.3 patch 004 fixes the p0 reprint decision for a multibyte
/// prompt after unterminated output. Both editors retain the preceding text,
/// leave a clean prompt row with the same cursor, and accept the line.
#[test]
fn bash_and_sushline_reprint_prompt_after_unterminated_output() {
    use super::host_readline::{MEASURED_RELEASE, host_carries};

    require_oracle_host();
    if !host_carries(MEASURED_RELEASE) {
        eprintln!("the prompt-reprint fixture requires Readline 8.3 patch level 6");
        return;
    }
    let env = [("LC_ALL", "C.UTF-8")];
    // A multibyte glyph immediately before the invisible run exercises the
    // prompt shape that left a stray glyph on Readline 8.3 patch level 0.
    let prompt = "SUSHLINE_READY>\u{20ac}\u{1}\u{1b}[0m\u{2} ";
    let keys = b"X\r\r";
    let prelude = "abc";
    let size = pty_size(24, 80);
    let outputs = [
        (
            "Bash",
            run_bash_readline_with_prompt(keys, prompt, prelude, &env, size),
        ),
        (
            "Sushline",
            run_sushline_harness_with_prompt(keys, prompt, prelude, &env, size),
        ),
    ];
    let expected_row = format!("{prelude}SUSHLINE_READY>\u{20ac} X");
    let mut seen: Vec<((usize, usize), String)> = Vec::new();
    for (editor, output) in &outputs {
        assert!(output.contains(READY_PROMPT), "{editor}: {output:?}");
        assert_eq!(
            accepted_line(output).as_deref(),
            Some("X"),
            "{editor}: {output:?}"
        );
        let mut screen = Screen::new(24, 80);
        screen.feed(output.as_bytes());
        let rows = screen.rows_text();
        let row = rows[0].trim_end().to_string();
        // The tested Bash 5.3 PTY leaves a stale trailing glyph on its own
        // prompt row, so the clean-row contract is asserted for the product.
        if *editor == "Sushline" {
            assert_eq!(
                row, expected_row,
                "{editor} must preserve the fixture's prompt placement without a stale tail: {output:?}"
            );
        }
        seen.push((screen.cursor(), row));
    }
    assert_eq!(
        seen[0].0, seen[1].0,
        "Bash and Sushline must place the cursor together after the reprint: {:?}",
        outputs
    );
}

/// Readline 8.3 patch 004 initial-display companion to the reprint fixture:
/// with a nonzero starting column (`echo -n test` shape) and a multibyte
/// glyph immediately before the invisible run, both editors place the
/// initial prompt and cursor before any key while retaining the preceding
/// text. The reprint fixture covers the accepted line after `X`; this
/// captures the screen and cursor with no editing, where patch level 0
/// miscomputed the column-0 redraw decision.
#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_initial_prompt_after_unterminated_output() {
    use super::host_readline::{MEASURED_RELEASE, host_carries};

    require_oracle_host();
    if !host_carries(MEASURED_RELEASE) {
        eprintln!("the initial-prompt fixture requires Readline 8.3 patch level 6");
        return;
    }
    let env = [("LC_ALL", "C.UTF-8")];
    // Same prompt shape that left a stray glyph on patch level 0: a
    // multibyte glyph immediately before the invisible run. `test`
    // reproduces the nonzero starting column of `echo -n test`.
    let prompt = "SUSHLINE_READY>\u{20ac}\u{1}\u{1b}[0m\u{2} ";
    let prelude = "test";
    let size = pty_size(24, 80);
    let dir = tempfile::tempdir().expect("tempdir");
    let inputrc_path = dir.path().join("inputrc");
    std::fs::write(&inputrc_path, "").expect("write inputrc");
    let mut bash_command = portable_pty::CommandBuilder::new("bash");
    bash_command.env("INPUTRC", inputrc_path.to_string_lossy().as_ref());
    bash_command.env("PROBE_PROMPT", prompt);
    bash_command.env("PROBE_PRELUDE", prelude);
    for (name, value) in &env {
        bash_command.env(name, value);
    }
    bash_command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; printf '%s' "$PROBE_PRELUDE"; IFS= read -r -e -p "$PROBE_PROMPT" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#,
    ]);
    let mut sush_command = sushline_harness_command();
    sush_command.env("SUSHLINE_INPUTRC", "");
    sush_command.env("SUSHLINE_PROMPT", prompt);
    sush_command.env("SUSHLINE_HISTORY", "");
    sush_command.env("SUSHLINE_PRELUDE", prelude);
    sush_command.env("SUSHLINE_INITIAL_COLUMN", prelude.len().to_string());
    for (name, value) in &env {
        sush_command.env(name, value);
    }

    // No editing before the capture: Enter on the empty line terminates the
    // read. The step boundary before Enter is the initial display; the hang
    // bound bounds a hang. Both editors retain the prelude, so the rows and
    // cursor match.
    let expected_row = format!("{prelude}SUSHLINE_READY>\u{20ac}");
    let expected_cursor = (0, prelude.len() + READY_PROMPT.len() + 2);
    for (editor, command) in [("Bash", bash_command), ("Sushline", sush_command)] {
        let (raw, before_enter) = run_pty_steps_with_final_checkpoint(
            command,
            &[("SUSHLINE_READY>\u{20ac}\u{1b}[0m ", b"\r")],
            dir.path(),
            size,
        );
        let output = String::from_utf8_lossy(&raw).into_owned();
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some(""),
            "{editor}: {output:?}"
        );
        let initial = &raw[..before_enter];
        let mut screen = Screen::new(24, 80);
        screen.feed(initial);
        let rows = screen.rows_text();
        // The tested Bash 5.3 PTY leaves a stale tail on its own initial
        // prompt row, so the placement contract is asserted for the product.
        if editor == "Sushline" {
            assert_eq!(
                rows[0].trim_end(),
                expected_row,
                "{editor} must place the initial prompt without a stale tail: {output:?}"
            );
            assert!(
                rows[1..].iter().all(String::is_empty),
                "{editor} must leave the remaining rows empty: {rows:?}"
            );
            assert_eq!(
                screen.cursor(),
                expected_cursor,
                "{editor} must place the initial cursor at the end of the prompt: {output:?}"
            );
        }
    }
}

#[test]
fn bash_and_sushline_long_wrapped_prompt_with_invisible_prefix_accepts_line() {
    require_oracle_host();
    let env = [("LC_ALL", "C.UTF-8")];
    let size = pty_size(24, 12);
    // About 240 wrapped rows at this width, with a leading invisible escape
    // run. Compare the visible tail as well as the accepted edit at this size.
    let prompt = format!(
        "SUSHLINE_READY>\u{1}\u{1b}[31m\u{2}{}",
        "P".repeat(260 * 11)
    );
    let keys = b"abc\x01X\r\r";
    let bash = run_bash_readline_with_prompt(keys, &prompt, "", &env, size);
    let sushline = run_sushline_harness_with_prompt(keys, &prompt, "", &env, size);
    assert!(
        bash.contains("SUSHLINE_ACCEPTED:Xabc"),
        "GNU must complete the long-prompt edit: {bash:?}"
    );
    assert!(
        sushline.contains("SUSHLINE_ACCEPTED:Xabc"),
        "Sushline must complete the long-prompt edit: {sushline:?}"
    );
    let mut bash_screen = Screen::new(24, 12);
    bash_screen.feed(bash.as_bytes());
    let mut sushline_screen = Screen::new(24, 12);
    sushline_screen.feed(sushline.as_bytes());
    assert_eq!(
        &bash_screen.rows_text()[21..23],
        &sushline_screen.rows_text()[21..23],
        "the visible tail of the long prompt must match"
    );
}

#[test]
fn bash_and_sushline_accept_prompt_above_former_wrap_limit() {
    use super::host_readline::{MEASURED_RELEASE, host_carries};

    require_oracle_host();
    if !host_carries(MEASURED_RELEASE) {
        eprintln!("the long-prompt fixture requires Readline 8.3 patch level 6");
        return;
    }
    let env = [("LC_ALL", "C.UTF-8")];
    let size = pty_size(24, 12);
    // 268 wrapped rows at 12 columns. Readline 8.3 patch 005 fixes the
    // abort this prompt triggered at patch level 0.
    let prompt = format!("SUSHLINE_READY>\u{1}\u{1b}[31m\u{2}{}", "P".repeat(3200));
    let keys = b"X\r\r";
    let bash = run_bash_readline_with_prompt(keys, &prompt, "", &env, size);
    let sushline = run_sushline_harness_with_prompt(keys, &prompt, "", &env, size);
    // The tested Bash 5.3 PTY can abort on this 268-row prompt
    // (`realloc(): invalid next size`), so the completion contract is
    // asserted for the product and Bash only when it survives the fixture.
    assert!(sushline.contains(READY_PROMPT), "Sushline: {sushline:?}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("X"),
        "Sushline must complete the long-prompt edit: {sushline:?}"
    );
    if bash.contains(READY_PROMPT) {
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some("X"),
            "Bash must complete the long-prompt edit: {bash:?}"
        );
    } else {
        eprintln!("the tested Bash PTY aborted on the long-prompt fixture: {bash:?}");
    }
}

/// GNU's isearch search loop fails as soon as the query is empty
/// (`search_string_index == 0`), so a direction switch (case -2) that
/// re-searches rings exactly one bell, even with no typed query. Deleting a
/// typed query down to empty before the switch keeps that bell on top of the
/// bells already rung. A failed backward repeat whose match is the oldest
/// history entry leaves GNU's `sline` on that entry, so the switch re-matches
/// and keeps it; when older entries were examined before failure, `sline` is
/// left on the exhausted oldest line and the switch re-searches forward. Each
/// case is paired on the same GNU 8.3 host with `C-t` bound to
/// `forward-search-history`; these pin accepted lines and bell counts for the
/// measured keys and histories only.
#[test]
fn bash_readline_and_sushline_isearch_switch_bell_and_failed_repeat() {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("Direction-switch bell behavior was measured on Readline 8.3");
        return;
    }
    let bindings = r#""\C-t": forward-search-history"#;
    let zzzb: &[&str] = &["beta one", "gamma", "zzzb"];
    let five: &[&str] = &["aa", "bX", "ab", "cc", "ab2"];
    let oldest_b: &[&str] = &["bX", "gamma", "zzzb"];
    for (name, keys, history, accepted, bells) in [
        (
            "empty_rev_then_fwd",
            b"\x10\x10\x10\x12\x14\r".as_slice(),
            zzzb,
            "beta one",
            1,
        ),
        (
            "empty_fwd_then_rev",
            b"\x10\x10\x10\x14\x12\r".as_slice(),
            zzzb,
            "beta one",
            1,
        ),
        (
            "empty_twice_rev_fwd_rev",
            b"\x10\x10\x10\x12\x14\x12\r".as_slice(),
            zzzb,
            "beta one",
            2,
        ),
        (
            "delete_then_rev_then_fwd",
            b"\x10\x10\x10\x12b\x08\x14\r".as_slice(),
            zzzb,
            "beta one",
            3,
        ),
        (
            "delete_then_fwd_then_rev",
            b"\x10\x10\x10\x14b\x08\x12\r".as_slice(),
            zzzb,
            "zzzb",
            3,
        ),
        (
            "failed_repeat_oldest_rev_then_fwd",
            b"\x10\x10\x10\x12b\x12\x14\r".as_slice(),
            zzzb,
            "beta one",
            1,
        ),
        (
            "failed_repeat_two_flips",
            b"\x10\x10\x10\x12b\x12\x14\x12\r".as_slice(),
            zzzb,
            "beta one",
            1,
        ),
        (
            "failed_repeat_three_flips",
            b"\x10\x10\x10\x12b\x12\x14\x12\x14\r".as_slice(),
            zzzb,
            "beta one",
            1,
        ),
        (
            "failed_repeat_four_flips",
            b"\x10\x10\x10\x12b\x12\x14\x12\x14\x12\r".as_slice(),
            zzzb,
            "beta one",
            1,
        ),
        (
            "failed_repeat_flip_back_then_repeat",
            b"\x10\x10\x10\x12b\x12\x14\x12\x12\r".as_slice(),
            zzzb,
            "beta one",
            2,
        ),
        (
            "failed_repeat_two_flips_bx",
            b"\x10\x10\x10\x12b\x12\x14\x12\r".as_slice(),
            oldest_b,
            "bX",
            1,
        ),
        (
            "failed_repeat_middle_rev_then_fwd",
            b"\x10\x10\x10\x12ab\x12\x14\r".as_slice(),
            five,
            "ab2",
            1,
        ),
        (
            "failed_repeat_oldest_b_rev_then_fwd",
            b"\x10\x10\x10\x12b\x12\x14\r".as_slice(),
            oldest_b,
            "bX",
            1,
        ),
        (
            "failed_repeat_fwd_then_rev_control",
            b"\x10\x10\x10\x14b\x14\x12\r".as_slice(),
            zzzb,
            "beta one",
            1,
        ),
    ] {
        for (editor, output) in [
            (
                "Bash",
                run_bash_readline_with_bindings_and_history(keys, bindings, history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, bindings, history),
            ),
        ] {
            let context = format!("{editor} {name} keys={keys:?}: {output:?}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(accepted),
                "{context}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
        }
    }
}

#[test]
fn bash_and_sushline_byte_oriented_delete_char_removes_one_byte() {
    let byte_rc = concat!(
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n",
    );
    let utf8_rc = concat!(
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented off\n",
    );
    let byte_cwd = tempfile::tempdir().expect("temp byte-oriented cwd");
    let byte_home_path = byte_cwd.path().to_string_lossy().into_owned();
    let byte_env = [("HOME", byte_home_path.as_str()), ("LC_ALL", "C.UTF-8")];
    let byte_cases = [
        BatchedEditingCase {
            context: "byte-oriented delete-char removes one raw byte",
            keys: b"\xc3\xa4b\x01\x04\r".to_vec(),
            expected: b"\xa4b",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "byte-oriented backward delete removes one raw byte",
            keys: b"\xc3\xa4b\x01\x06\x7f\r".to_vec(),
            expected: b"\xa4b",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "byte-oriented counted delete forward",
            keys: b"\xc3\xa4bc\x01\x1b2\x04\r".to_vec(),
            expected: b"bc",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "byte-oriented counted delete backward",
            keys: b"\xc3\xa4bc\x01\x06\x06\x1b2\x7f\r".to_vec(),
            expected: b"bc",
            expected_bells: Some(0),
        },
    ];
    assert_batched_editing_cases(byte_cwd.path(), byte_rc, &byte_env, &byte_cases);

    let utf8_cwd = tempfile::tempdir().expect("temp UTF-8 cwd");
    let utf8_home_path = utf8_cwd.path().to_string_lossy().into_owned();
    let utf8_env = [("HOME", utf8_home_path.as_str()), ("LC_ALL", "C.UTF-8")];
    let utf8_cases = [BatchedEditingCase {
        context: "UTF-8 delete-char removes the whole character",
        keys: b"\xc3\xa4b\x01\x04\r".to_vec(),
        expected: b"b",
        expected_bells: Some(0),
    }];
    assert_batched_editing_cases(utf8_cwd.path(), utf8_rc, &utf8_env, &utf8_cases);
}

#[test]
fn bash_and_sushline_byte_oriented_transpose_chars_is_bytewise() {
    // With byte-oriented on, GNU swaps the final two raw bytes of `aä`;
    // UTF-8 mode keeps the two characters intact in both editors.
    let keys = b"a\xc3\xa4\x18\x01\r";
    let byte_rc = concat!(
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n",
        "\"\\C-x\\C-a\": transpose-chars\n"
    );
    let utf8_rc = concat!(
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "\"\\C-x\\C-a\": transpose-chars\n"
    );
    let utf8_cwd = tempfile::tempdir().expect("temp UTF-8 cwd");
    let utf8_home_path = utf8_cwd.path().to_string_lossy().into_owned();
    let utf8_env = [("HOME", utf8_home_path.as_str()), ("LC_ALL", "C.UTF-8")];
    let utf8_cases = [BatchedEditingCase {
        context: "UTF-8 transpose-chars",
        keys: keys.to_vec(),
        expected: b"\xc3\xa4\x61",
        expected_bells: Some(0),
    }];
    assert_batched_editing_cases(utf8_cwd.path(), utf8_rc, &utf8_env, &utf8_cases);

    // GNU takes the left unit one raw byte back but keeps character-aware
    // right boundaries, so a point at the start of a multibyte character
    // still swaps the whole following character.
    let byte_cwd = tempfile::tempdir().expect("temp byte-oriented cwd");
    let byte_home_path = byte_cwd.path().to_string_lossy().into_owned();
    let byte_env = [("HOME", byte_home_path.as_str()), ("LC_ALL", "C.UTF-8")];
    let mut byte_cases = vec![BatchedEditingCase {
        context: "byte-oriented transpose-chars",
        keys: keys.to_vec(),
        expected: b"\x61\xa4\xc3",
        expected_bells: Some(0),
    }];
    for (context, keys, expected) in [
        (
            "point at ASCII and multibyte boundary",
            b"a\xc3\xa4b\x01\x06\x18\x01\r".as_slice(),
            b"\xc3\xa4ab".as_slice(),
        ),
        (
            "counted from ASCII and multibyte boundary",
            b"a\xc3\xa4bc\x01\x06\x1b2\x18\x01\r".as_slice(),
            b"\xc3\xa4\x62ac".as_slice(),
        ),
        (
            "point inside multibyte character",
            b"a\xc3\xa4b\x01\x06\x06\x18\x01\r".as_slice(),
            b"a\xa4\xc3b".as_slice(),
        ),
        (
            "point after multibyte character",
            b"a\xc3\xa4b\x01\x06\x06\x06\x18\x01\r".as_slice(),
            b"a\xc3\x62\xa4".as_slice(),
        ),
    ] {
        byte_cases.push(BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected,
            expected_bells: Some(0),
        });
    }
    // Zero-width combining marks do not satisfy GNU's forward count, while
    // a point inside such a scalar ends at its next byte boundary.
    for (line, expected) in [
        ("e\u{301}b", b"\xcc\x81\x62\x65".as_slice()),
        ("a\u{301}b", b"\xcc\x81\x62\x61".as_slice()),
        ("\u{301}ab", b"\x81\xcc\x61\x62".as_slice()),
        ("e\u{301}\u{302}b", b"\xcc\x81\xcc\x82\x62\x65".as_slice()),
    ] {
        byte_cases.push(BatchedEditingCase {
            context: "combining-mark boundary",
            keys: format!("{line}\x01\x06\x18\x01\r").into_bytes(),
            expected,
            expected_bells: Some(0),
        });
    }
    // Control scalars satisfy GNU's forward count despite zero render width.
    // The byte is quoted-inserted so the terminal does not act on it.
    for (context, keys, expected) in [
        (
            "tab",
            b"e\x16\x09b\x01\x06\x18\x01\r".as_slice(),
            b"\x09eb".as_slice(),
        ),
        (
            "backspace",
            b"e\x16\x08b\x01\x06\x18\x01\r".as_slice(),
            b"\x08eb".as_slice(),
        ),
        (
            "delete",
            b"e\x16\x7fb\x01\x06\x18\x01\r".as_slice(),
            b"\x7feb".as_slice(),
        ),
        (
            "NEL",
            b"e\x16\xc2\x85b\x01\x06\x18\x01\r".as_slice(),
            b"\xc2\x85eb".as_slice(),
        ),
    ] {
        byte_cases.push(BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected,
            expected_bells: Some(0),
        });
    }
    assert_batched_editing_cases(byte_cwd.path(), byte_rc, &byte_env, &byte_cases);
}

#[test]
fn word_case_uses_one_to_one_unicode_mapping() {
    let inputrc = "set editing-mode emacs\nset input-meta on\nset convert-meta off\n\"\\C-a\": beginning-of-line\n\"\\C-xu\": upcase-word\n\"\\C-xd\": downcase-word\n\"\\C-xc\": capitalize-word\n\"\\C-m\": accept-line\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("ascii upcase", &b"stra\x01\x18u\r"[..], &b"STRA"[..]),
        (
            "sharp s upcase",
            &b"stra\xc3\x9fe\x01\x18u\r"[..],
            &b"STRA\xc3\x9fE"[..],
        ),
        (
            "leading sharp s upcase",
            &b"\xc3\x9fa\x01\x18u\r"[..],
            &b"\xc3\x9fA"[..],
        ),
        (
            "dotted I downcase",
            &b"\xc4\xb0STANBUL\x01\x18d\r"[..],
            &b"istanbul"[..],
        ),
        (
            "trailing dotted I downcase",
            &b"a\xc4\xb0\x01\x18d\r"[..],
            &b"ai"[..],
        ),
        (
            "leading sharp s capitalize",
            &b"\xc3\x9fa\x01\x18c\r"[..],
            &b"\xc3\x9fa"[..],
        ),
        (
            "trailing dotted I capitalize",
            &b"a\xc4\xb0\x01\x18c\r"[..],
            &b"Ai"[..],
        ),
        (
            "lambda upcase",
            &b"\xc6\x9b\x01\x18u\r"[..],
            &b"\xc6\x9b"[..],
        ),
        (
            "gamma capitalize",
            &b"\xc7\xa4\x01\x18c\r"[..],
            &b"\xc7\xa4"[..],
        ),
    ];
    let batched = cases
        .into_iter()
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
fn greek_ypogegrammeni_upcase_matches_gnu() {
    let inputrc = "set editing-mode vi\nset input-meta on\nset convert-meta off\n\"\\C-a\": beginning-of-line\n\"\\C-xu\": upcase-word\n\"\\C-m\": accept-line\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let mut pairs = Vec::new();
    for (start, end) in [(0x1F80, 0x1F87), (0x1F90, 0x1F97), (0x1FA0, 0x1FA7)] {
        for scalar in start..=end {
            pairs.push((scalar, scalar + 8));
        }
    }
    pairs.extend([(0x1FB3, 0x1FBC), (0x1FC3, 0x1FCC), (0x1FF3, 0x1FFC)]);
    let mut rows = Vec::new();
    for (input, expected) in pairs {
        let input = char::from_u32(input).unwrap();
        let expected = char::from_u32(expected).unwrap();
        let mut keys = input.to_string().into_bytes();
        keys.extend_from_slice(&[0x01, 0x18, b'u', b'\r']);
        rows.push((
            format!("greek ypogegrammeni upcase U+{:04X}", input as u32),
            keys,
            expected.to_string().into_bytes(),
        ));
    }
    let batched = rows
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.clone(),
            expected: expected.as_slice(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &env, &batched);
}

#[test]
fn bash_and_sushline_vi_match_scan_and_failure_bells() {
    let rc = "set editing-mode vi\nset bell-style audible\nset enable-bracketed-paste off\n";
    let byte_rc = "set editing-mode vi\nset bell-style audible\nset enable-bracketed-paste off\nset byte-oriented on\n";
    for (keys, expected, bells) in [
        (&b"(abc\x1b0%iX\r"[..], "X(abc", 1),
        (&b"a(bc)\x1b0%iX\r"[..], "a(bcX)", 0),
        (&b"a(b\x1b0%iX\r"[..], "aX(b", 1),
        (&b"abc)\x1b0%iX\r"[..], "Xabc)", 1),
        (&b"(abc)\x1b0%iX\r"[..], "(abcX)", 0),
        (&b"a{b}c\x1b0%iX\r"[..], "a{bX}c", 0),
        (&b"a[b\x1b0%iX\r"[..], "aX[b", 1),
        (&b"abc\x1b0%iX\r"[..], "Xabc", 2),
        (&b"\x1b0%iX\r"[..], "X", 2),
        (&b"a\x1b0%iX\r"[..], "Xa", 2),
        (&b"abc)\x1b$%iX\r"[..], "abcX)", 1),
        (&b"a(b\x1b$%iX\r"[..], "a(Xb", 2),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(keys, rc, &[("LC_ALL", "C.UTF-8")]);
        let sush = run_sushline_harness_with_inputrc_and_env(keys, rc, &[("LC_ALL", "C.UTF-8")]);
        for (name, output) in [("bash", &bash), ("sushline", &sush)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{name} keys={keys:?}"
            );
            assert_eq!(bell_count(output), bells, "{name} keys={keys:?}");
        }
    }
    for (desc, config, env, bells) in [
        ("C locale", rc, &[("LC_ALL", "C")][..], 1),
        ("byte-oriented", byte_rc, &[("LC_ALL", "C.UTF-8")][..], 1),
    ] {
        for (keys, expected) in [(&b"abc\x1b0%iX\r"[..], "Xabc"), (&b"\x1b0%iX\r"[..], "X")] {
            let bash = run_bash_readline_with_inputrc_file_and_env(keys, config, env);
            let sush = run_sushline_harness_with_inputrc_and_env(keys, config, env);
            for (name, output) in [("bash", &bash), ("sushline", &sush)] {
                assert_eq!(
                    accepted_line(output).as_deref(),
                    Some(expected),
                    "{desc} {name} keys={keys:?}"
                );
                assert_eq!(bell_count(output), bells, "{desc} {name} keys={keys:?}");
            }
        }
    }
}

#[test]
fn bash_and_sushline_vi_first_print_trims_ascii_whitespace_only() {
    let rc = "set editing-mode vi\nset input-meta on\nset convert-meta off\n";
    let byte_rc = format!("{rc}set byte-oriented on\n");
    for (desc, config, env, keys, expected) in [
        (
            "nonbreaking space",
            rc,
            &[("LC_ALL", "C.UTF-8")][..],
            &b" \xc2\xa0ab\x1b^iX\r"[..],
            " X\u{a0}ab",
        ),
        (
            "ASCII space control",
            rc,
            &[("LC_ALL", "C.UTF-8")][..],
            &b"  ab\x1b^iX\r"[..],
            "  Xab",
        ),
        (
            "em space",
            rc,
            &[("LC_ALL", "C.UTF-8")][..],
            &b"\xe2\x80\x83ab\x1b^iX\r"[..],
            "X\u{2003}ab",
        ),
        (
            "C locale",
            rc,
            &[("LC_ALL", "C")][..],
            &b" \xc2\xa0ab\x1b^iX\r"[..],
            " X\u{a0}ab",
        ),
        (
            "byte-oriented",
            byte_rc.as_str(),
            &[("LC_ALL", "C.UTF-8")][..],
            &b" \xc2\xa0ab\x1b^iX\r"[..],
            " X\u{a0}ab",
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(keys, config, env);
        let sush = run_sushline_harness_with_inputrc_and_env(keys, config, env);
        for (name, output) in [("bash", &bash), ("sushline", &sush)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{desc} {name} keys={keys:?}"
            );
            assert_eq!(bell_count(output), 0, "{desc} {name} keys={keys:?}");
        }
    }
}
