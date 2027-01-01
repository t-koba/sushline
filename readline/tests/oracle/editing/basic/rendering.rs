use super::*;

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
