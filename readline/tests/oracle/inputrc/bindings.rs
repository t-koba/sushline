use super::*;

#[test]
fn bash_bind_x_rebinds_the_active_read_keymap() {
    use super::host::require_oracle_host;

    require_oracle_host();
    let setup = r#"__sushline_reconfigure() { bind '"\C-a": end-of-line'; }; bind -x '"\C-o": __sushline_reconfigure'"#;
    let bash = run_bash_readline_with_setup(b"ab\x0f\x01c\r", setup);

    assert_eq!(accepted_line(&bash).as_deref(), Some("abc"), "{bash}");
}

#[test]
fn sushline_normalizes_crlf_backward_char_binding() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    for (inputrc, gnu_expected, sushline_expected) in [
        ("\"\\C-o\": backward-char\r\n", "abcX", "abXc"),
        ("\"\\C-o\": backward-char\n", "abXc", "abXc"),
    ] {
        let keys = b"abc\x0fX\r";
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(gnu_expected),
            "{inputrc:?}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(sushline_expected),
            "{inputrc:?}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_match_unterminated_final_bare_cr_binding() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    for (inputrc, expected) in [
        ("\"\\C-o\": backward-char\r", "abcX"),
        ("\"\\C-o\": backward-char", "abXc"),
    ] {
        let keys = b"abc\x0fX\r";
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "{inputrc:?}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "{inputrc:?}: {sushline}"
        );
    }
}

#[test]
fn sushline_normalizes_crlf_quoted_macro() {
    // Pinned GNU keeps the CR after the quoted macro, while Sushline treats
    // it as a line ending. LF behavior agrees.
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    for (inputrc, bash_keys, sushline_keys, gnu_expected, sushline_expected) in [
        (
            "\"\\C-o\": \"TRUE\"\r\n",
            b"abc\x0f".as_slice(),
            b"abc\x0f\r".as_slice(),
            "abcTRUE\"",
            "abcTRUE",
        ),
        (
            "\"\\C-o\": \"TRUE\"\n",
            b"abc\x0f\r".as_slice(),
            b"abc\x0f\r".as_slice(),
            "abcTRUE",
            "abcTRUE",
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(bash_keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(sushline_keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(gnu_expected),
            "{inputrc:?}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(sushline_expected),
            "{inputrc:?}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_match_unterminated_final_bare_cr_quoted_macro() {
    // Only these exact bytes were measured on Bash 5.3 / Readline 8.3.
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let inputrc = "\"\\C-o\": \"TRUE\"\r";
    let keys = b"abc\x0f\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_eq!(accepted_line(&bash).as_deref(), Some("abcTRUE\""), "{bash}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("abcTRUE\""),
        "{sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_bind_same_named_inputrc_key_sequences() {
    let inputrc = r#"
set force-meta-prefix on
Control-o: beginning-of-line
Meta-p: end-of-line
"#;

    for keys in [b"abc\x0fX\r".as_slice(), b"abc\x01\x1bpX\r".as_slice()] {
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
fn bash_readline_and_sushline_match_meta_prefix_input_across_locales() {
    if !c_utf8_locale_available() {
        return;
    }

    let high_bit = b"\xe1\r";
    let escape_prefix = b"\x1ba\r";
    let cases = [
        (
            "C",
            "",
            high_bit.as_slice(),
            "X",
            false,
            "C converts high-bit input",
        ),
        (
            "C.UTF-8",
            "",
            high_bit.as_slice(),
            "X",
            false,
            "UTF-8 keeps 8-bit Meta input",
        ),
        (
            "C.UTF-8",
            "",
            escape_prefix.as_slice(),
            "",
            true,
            "unforced ESC-prefixed Meta is unbound",
        ),
        (
            "C.UTF-8",
            "set force-meta-prefix on\n",
            escape_prefix.as_slice(),
            "X",
            false,
            "forced Meta prefix uses ESC",
        ),
        (
            "C.UTF-8",
            "set force-meta-prefix on\n",
            high_bit.as_slice(),
            "\u{fffd}",
            false,
            "forced Meta prefix leaves a raw high bit literal",
        ),
        (
            "C.UTF-8",
            "set convert-meta off\nset input-meta off\nset meta-flag off\n",
            high_bit.as_slice(),
            "X",
            false,
            "input flags do not strip the received high bit",
        ),
    ];

    for (locale, settings, keys, expected, expect_bell, case) in cases {
        let inputrc = format!("{settings}\"\\M-a\": \"X\"\n");
        let env = [("LC_ALL", locale)];
        let bash = run_bash_readline_with_inputrc_file_and_env(keys, &inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(keys, &inputrc, &env);

        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "{case}: {bash:?}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "{case}: bash={bash:?} sushline={sushline:?}"
        );
        assert_eq!(bell_count(&bash) > 0, expect_bell, "{case}: {bash:?}");
        assert_eq!(
            bell_count(&sushline) > 0,
            expect_bell,
            "{case}: {sushline:?}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_apply_same_inputrc_keymap_targets() {
    let inputrc = r#"
set editing-mode vi
set keymap vi-insert
"\C-o": beginning-of-line
set keymap vi-command
q: accept-line
"#;

    for keys in [b"abc\x0fX\r".as_slice(), b"abc\x1bq".as_slice()] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

/// A lowercase CSI arrow tail with an explicit inputrc binding resolves through
/// the active keymap, just like its uppercase form.
#[test]
fn bash_readline_and_sushline_bind_lowercase_arrow_tail_in_the_active_keymap() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    for (mode, expected) in [("emacs", "X"), ("vi", "Y")] {
        let inputrc = format!(
            "set editing-mode {mode}\nset keymap emacs\n\"\\e[a\": \"X\"\nset keymap vi-insert\n\"\\e[a\": \"Y\"\n"
        );
        let keys = b"\x1b[a\r";
        for (name, output) in [
            ("Bash", run_bash_readline_with_inputrc_file(keys, &inputrc)),
            (
                "Sushline",
                run_sushline_harness_with_inputrc(keys, &inputrc),
            ),
        ] {
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(expected),
                "mode={mode}, {name}: {output}"
            );
            assert_eq!(bell_count(&output), 0, "mode={mode}, {name}: {output}");
        }
    }
}

#[test]

fn bash_readline_and_sushline_re_read_init_file_reload_same_bindings() {
    let initial = r#""\C-o": re-read-init-file"#;
    let reloaded = r#""\C-o": re-read-init-file
"\C-p": beginning-of-line"#;
    let keys = b"abc\x0f\x10X\r";

    let bash = run_bash_readline_with_reloaded_inputrc(keys, initial, reloaded);
    let sushline = run_sushline_harness_with_reloaded_inputrc(keys, initial, reloaded);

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
fn bash_readline_and_sushline_re_read_init_file_rebinds_existing_key() {
    for (case, initial, reloaded, keys, expected) in [
        (
            "end_to_beginning",
            r#""\C-o": re-read-init-file
"\C-p": end-of-line
"#,
            r#""\C-o": re-read-init-file
"\C-p": beginning-of-line
"#,
            b"abc\x0f\x10X\r".as_slice(),
            "Xabc",
        ),
        (
            "beginning_to_end",
            r#""\C-o": re-read-init-file
"\C-p": beginning-of-line
"#,
            r#""\C-o": re-read-init-file
"\C-p": end-of-line
"#,
            b"abc\x01\x0f\x10X\r".as_slice(),
            "abcX",
        ),
    ] {
        let bash = run_bash_readline_with_reloaded_inputrc(keys, initial, reloaded);
        let sushline = run_sushline_harness_with_reloaded_inputrc(keys, initial, reloaded);

        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "Bash {case}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "Sushline {case}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_dump_same_functions_variables_and_macros() {
    for (command, inputrc, expected) in [
        (
            "dump-functions",
            r#""\C-o": dump-functions"#,
            "beginning-of-line can be found",
        ),
        (
            "dump-variables",
            r#""\C-o": dump-variables"#,
            "editing-mode is set to",
        ),
        (
            "dump-macros",
            "\"\\C-o\": dump-macros\n\"\\C-p\": \"macro\"",
            "outputs macro",
        ),
    ] {
        let keys = b"abc\x0f\r";
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "command={command}\nbash={bash}\nsushline={sushline}"
        );
        assert!(bash.contains(expected), "command={command}\nbash={bash}");
        assert!(
            sushline.contains(expected),
            "command={command}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_print_same_last_keyboard_macro() {
    let inputrc = r#""\C-o": print-last-kbd-macro"#;
    let keys = b"\x18(\x01X\x18)\x0f\r";
    let bash = run_bash_readline_with_bindings(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
    assert!(bash.contains("\\C-aX"), "{bash}");
    assert!(sushline.contains("\\C-aX"), "{sushline}");
    assert!(!sushline.contains("\"\\C-aX\""), "{sushline}");
}

#[test]
fn bash_readline_and_sushline_keypad_sequences_follow_runtime_boundary() {
    let keys = b"\r";
    let inputrc = "set enable-keypad on\n";
    let terms = [
        Some("xterm-256color"),
        Some("vt100"),
        Some("vt52"),
        Some("dumb"),
        Some("unknown"),
        Some(""),
        None,
    ];

    for term in terms {
        let bash = run_bash_readline_with_term(keys, inputrc, term);
        let sushline = run_sushline_harness_with_term(keys, inputrc, term);
        assert_eq!(
            accepted_line(&bash),
            Some(String::new()),
            "TERM={term:?}: {bash:?}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some(String::new()),
            "TERM={term:?}: bash={bash:?} sushline={sushline:?}"
        );

        let sequences: &[&str] = match term {
            Some("xterm-256color") | Some("vt100") => &["\x1b[?1h\x1b=", "\x1b[?1l\x1b>"],
            Some("vt52") => &["\x1b=", "\x1b>"],
            _ => &[],
        };
        for sequence in sequences {
            assert!(
                bash.contains(sequence),
                "Bash 5.3 should emit terminfo keypad sequence {sequence:?} for TERM={term:?}: {bash:?}"
            );
            assert!(
                sushline.contains(sequence),
                "Sushline should emit terminfo keypad sequence {sequence:?} for TERM={term:?}: {sushline:?}"
            );
        }
        if let [entry, exit] = sequences {
            for (name, output) in [("Bash 5.3", &bash), ("Sushline", &sushline)] {
                let entry_pos = output.find(entry).unwrap();
                let prompt_pos = output.find(READY_PROMPT).expect("ready prompt");
                let exit_pos = output.find(exit).unwrap();
                let accepted_pos = output.find("SUSHLINE_ACCEPTED:").expect("accepted marker");
                assert!(
                    entry_pos < prompt_pos && prompt_pos < exit_pos && exit_pos < accepted_pos,
                    "{name} should enter keypad mode before the prompt and leave before acceptance, TERM={term:?}: {output:?}"
                );
            }
        }
        if sequences.is_empty() {
            for forbidden in ["\x1b=", "\x1b>"] {
                assert!(
                    !bash.contains(forbidden),
                    "Bash 5.3 unexpectedly emitted keypad sequence {forbidden:?} for TERM={term:?}: {bash:?}"
                );
                assert!(
                    !sushline.contains(forbidden),
                    "Sushline emitted keypad sequence {forbidden:?} without terminfo capability for TERM={term:?}: {sushline:?}"
                );
            }
        }
        for (disabled_inputrc, behavior) in [
            ("set enable-keypad off\n", "explicit off"),
            ("", "default off"),
        ] {
            let bash = run_bash_readline_with_term(keys, disabled_inputrc, term);
            let sushline = run_sushline_harness_with_term(keys, disabled_inputrc, term);
            assert_eq!(
                accepted_line(&bash),
                Some(String::new()),
                "{behavior}, TERM={term:?}: {bash:?}"
            );
            assert_eq!(
                accepted_line(&sushline),
                Some(String::new()),
                "{behavior}, TERM={term:?}: bash={bash:?} sushline={sushline:?}"
            );
            for forbidden in ["\x1b=", "\x1b>"] {
                assert!(
                    !bash.contains(forbidden),
                    "Bash 5.3 emitted keypad sequence {forbidden:?} with {behavior}, TERM={term:?}: {bash:?}"
                );
                assert!(
                    !sushline.contains(forbidden),
                    "Sushline emitted keypad sequence {forbidden:?} with {behavior}, TERM={term:?}: {sushline:?}"
                );
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_apply_binding_before_non_utf8_inputrc_comment() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    let mut inputrc = br##""\C-o": beginning-of-line # comment "##.to_vec();
    inputrc.push(0xff);
    inputrc.push(b'\n');
    fs::write(&path, inputrc).expect("write inputrc");
    let keys = [b"abc".as_slice(), &[0x0f, b'X', b'\r']].concat();

    let bash = run_bash_readline_with_inputrc_path(&keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(&keys, &path);

    assert_eq!(accepted_line(&bash), Some("Xabc".to_string()), "{bash}");
    assert_eq!(bell_count(&bash), 0, "{bash}");
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabc".to_string()),
        "{sushline}"
    );
    assert_eq!(bell_count(&sushline), 0, "{sushline}");
}

#[test]
fn bash_readline_and_sushline_match_raw_0xff_inputrc_key_and_escape() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    let prefix = b"set convert-meta off\nset input-meta on\nset meta-flag off\n";
    let mut raw_inputrc = prefix.to_vec();
    raw_inputrc.push(b'"');
    raw_inputrc.push(0xff);
    raw_inputrc.extend_from_slice(b"\": beginning-of-line\n");
    fs::write(&path, raw_inputrc).expect("write raw inputrc");
    let keys = [b"abc".as_slice(), &[0xff, b'X', b'\r']].concat();

    let bash = run_bash_readline_with_inputrc_path(&keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(&keys, &path);
    assert_eq!(accepted_line(&bash), Some("Xabc".to_string()), "{bash}");
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabc".to_string()),
        "{sushline}"
    );

    let mut escaped_inputrc = prefix.to_vec();
    escaped_inputrc.extend_from_slice(b"\"\\377\": beginning-of-line\n");
    fs::write(&path, escaped_inputrc).expect("write escaped inputrc");
    let bash = run_bash_readline_with_inputrc_path(&keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(&keys, &path);
    assert_eq!(accepted_line(&bash), Some("Xabc".to_string()), "{bash}");
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabc".to_string()),
        "{sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_match_raw_0x80_inputrc_function_name() {
    assert_raw_inputrc_binding_value(b"beginning-of-line", "Xabc");
    assert_raw_inputrc_binding_value(b"beginning-\x80of-line", "Xabc");
}

#[test]
fn bash_readline_and_sushline_match_raw_0x80_inputrc_macro_body() {
    assert_raw_inputrc_binding_value(b"\"hello\"", "helloXabc");
    assert_raw_inputrc_binding_value(b"\"he\x80llo\"", "he\u{fffd}lloXabc");
}

#[test]
fn bash_readline_and_sushline_match_raw_0xfe_inputrc_function_name() {
    assert_raw_inputrc_binding_value(b"beginning-of-line", "Xabc");
    assert_raw_inputrc_binding_value(b"beginning-\xfeof-line", "Xabc");
}

#[test]
fn bash_readline_and_sushline_match_raw_0xfe_inputrc_macro_body() {
    assert_raw_inputrc_binding_value(b"\"hello\"", "helloXabc");
    assert_raw_inputrc_binding_value(b"\"he\xfello\"", "he\u{fffd}lloXabc");
}

#[test]
fn bash_readline_and_sushline_match_raw_0xff_inputrc_function_name() {
    assert_raw_inputrc_binding_value(b"beginning-of-line", "Xabc");
    assert_raw_inputrc_binding_value(b"beginning-\xffof-line", "Xabc");
}

#[test]
fn bash_readline_and_sushline_match_raw_0xff_inputrc_macro_body() {
    assert_raw_inputrc_binding_value(b"\"he\xffllo\"", "he\u{fffd}lloXabc");
}

#[test]
fn bash_readline_and_sushline_apply_binding_before_bare_invalid_trailing_bytes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    let mut inputrc = br##""\C-o": beginning-of-line trailing "##.to_vec();
    inputrc.push(0xff);
    inputrc.push(b'\n');
    fs::write(&path, inputrc).expect("write inputrc");
    let keys = b"abc\x0fX\r";
    let bash = run_bash_readline_with_inputrc_path(keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(keys, &path);

    assert_eq!(accepted_line(&bash), Some("Xabc".to_string()), "{bash}");
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabc".to_string()),
        "{sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_apply_quoted_macros_before_non_utf8_trailing_bytes() {
    for line in [
        br##""\C-o": "hello" trailing "##.as_slice(),
        br##""\C-o": 'hello' # comment "##.as_slice(),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("inputrc");
        let mut inputrc = line.to_vec();
        inputrc.push(0xff);
        inputrc.push(b'\n');
        fs::write(&path, inputrc).expect("write inputrc");
        let keys = b"\x0f\r";
        let bash = run_bash_readline_with_inputrc_path(keys, &path);
        let sushline = run_sushline_harness_with_inputrc_path(keys, &path);

        assert_eq!(accepted_line(&bash).as_deref(), Some("hello"), "{bash:?}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some("hello"),
            "{sushline:?}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_decode_single_quoted_macro_escapes() {
    let inputrc = br##""\C-o": '\C-aX'"##;
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let keys = b"abc\x0f\r";
    let bash = run_bash_readline_with_inputrc_path(keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(keys, &path);

    assert_eq!(accepted_line(&bash).as_deref(), Some("Xabc"), "{bash:?}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("Xabc"),
        "{sushline:?}"
    );
}

#[test]
fn bash_readline_and_sushline_apply_quoted_macros_before_valid_trailing_text() {
    for inputrc in [
        "\"\\C-o\": \"hello\" trailing\n",
        "\"\\C-o\": \"hello\" # comment\n",
        "\"\\C-o\": 'hello' # comment\n",
    ] {
        let keys = b"\x0f\r";
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

        assert_eq!(accepted_line(&bash).as_deref(), Some("hello"), "{bash:?}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some("hello"),
            "{sushline:?}"
        );
    }
}

#[test]
fn bash_and_sushline_bound_direct_inputrc_macro_recursion() {
    let inputrc = "\"\\C-o\": \"x\\C-oS\"\n\"\\C-p\": \"Q\"\n";
    // The active macro suffix `S` is discarded; physical `Z` and later
    // ordinary macros survive in this batch and the following read.
    let keys = b"\x0fZ\x10R\r\x10\r";
    let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(keys, inputrc, &[]);
    let sushline = run_sushline_harness_two_reads_with_inputrc_and_history(keys, inputrc, &[]);
    let expected_first = format!("{}ZQR", "x".repeat(17));

    assert_eq!(
        accepted_numbered_line(&bash, 1).as_deref(),
        Some(expected_first.as_str()),
        "{bash}"
    );
    assert_eq!(
        accepted_numbered_line(&sushline, 1).as_deref(),
        Some(expected_first.as_str()),
        "{sushline}"
    );
    assert_eq!(
        accepted_numbered_line(&bash, 2).as_deref(),
        Some("Q"),
        "{bash}"
    );
    assert_eq!(
        accepted_numbered_line(&sushline, 2).as_deref(),
        Some("Q"),
        "{sushline}"
    );
    for output in [&bash, &sushline] {
        assert_eq!(
            output
                .matches("readline: maximum macro execution nesting level exceeded")
                .count(),
            1,
            "{output}"
        );
        assert_eq!(bell_count(output), 1, "{output}");
    }
}

#[test]
fn bash_and_sushline_write_the_macro_nesting_diagnostic_to_standard_error() {
    // GNU writes the readline error message to standard error, so an
    // embedder's standard output stays free of it.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, "\"\\C-o\": \"x\\C-oS\"\n").expect("write inputrc");
    let keys = b"\x0fZ\r";
    let message = "readline: maximum macro execution nesting level exceeded";

    let bash_stderr = dir.path().join("bash-stderr");
    let mut bash = CommandBuilder::new("bash");
    isolate_startup_inputrc(&mut bash);
    bash.args([
        "-c",
        &format!(
            "exec 2>{}; exec bash --noprofile --norc -i -c {}",
            shell_single_quote(&bash_stderr.display().to_string()),
            shell_single_quote(&format!(
                "printf \"{READY_PROMPT}\"; IFS= read -r -e line; printf \"SUSHLINE_ACCEPTED:%s\\n\" \"$line\""
            )),
        ),
    ]);
    bash.env("INPUTRC", path.to_string_lossy().as_ref());
    let bash_output = run_pty(bash, keys);
    let bash_diagnostics = fs::read_to_string(&bash_stderr).unwrap_or_default();

    let sushline_stderr = dir.path().join("sushline-stderr");
    let mut sushline = CommandBuilder::new("bash");
    isolate_startup_inputrc(&mut sushline);
    sushline.args([
        "-c",
        &format!(
            "exec 2>{}; exec {}",
            shell_single_quote(&sushline_stderr.display().to_string()),
            shell_single_quote(env!("CARGO_BIN_EXE_sushline-harness")),
        ),
    ]);
    sushline.env("SUSHLINE_INPUTRC_FILE", path.to_string_lossy().as_ref());
    sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline.env("SUSHLINE_HISTORY", "");
    let sushline_output = run_pty(sushline, keys);
    let sushline_diagnostics = fs::read_to_string(&sushline_stderr).unwrap_or_default();

    assert!(
        bash_diagnostics.contains(&format!("{message}\n")),
        "bash stderr: {bash_diagnostics}"
    );
    assert!(
        sushline_diagnostics.contains(&format!("{message}\n")),
        "sushline stderr: {sushline_diagnostics}"
    );
    assert!(!bash_output.contains(message), "bash output: {bash_output}");
    assert!(
        !sushline_output.contains(message),
        "sushline output: {sushline_output}"
    );
}

#[test]
fn bash_and_sushline_bound_indirect_inputrc_macro_recursion() {
    let inputrc = "\"\\C-o\": \"x\\C-p\"\n\"\\C-p\": \"\\C-o\"\n";
    // Single-batch input proves the physical suffix survives the unwind.
    let keys = b"\x0fZ\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
    let expected = format!("{}Z", "x".repeat(9));

    assert_eq!(
        accepted_line(&bash).as_deref(),
        Some(expected.as_str()),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some(expected.as_str()),
        "{sushline}"
    );
    for output in [&bash, &sushline] {
        assert_eq!(
            output
                .matches("readline: maximum macro execution nesting level exceeded")
                .count(),
            1,
            "{output}"
        );
        assert_eq!(bell_count(output), 1, "{output}");
    }
}

#[test]
fn bash_and_sushline_abort_discards_remaining_inputrc_macro_expansion() {
    let inputrc = "\"\\C-t\": \"a\\C-gb\"\n";
    let keys = b"\x14Z\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    for output in [&bash, &sushline] {
        assert_eq!(accepted_line(output).as_deref(), Some("aZ"), "{output}");
        assert_eq!(bell_count(output), 1, "{output}");
        assert_eq!(
            output
                .matches("readline: maximum macro execution nesting level exceeded")
                .count(),
            0,
            "{output}"
        );
    }
}

#[test]
fn bash_and_sushline_abort_discards_nested_inputrc_macro_expansions() {
    let inputrc = "\"\\C-t\": \"a\\C-oZ\"\n\"\\C-o\": \"b\\C-gc\"\n";
    let keys = b"\x14X\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    for output in [&bash, &sushline] {
        assert_eq!(accepted_line(output).as_deref(), Some("abX"), "{output}");
        assert_eq!(bell_count(output), 1, "{output}");
        assert_eq!(
            output
                .matches("readline: maximum macro execution nesting level exceeded")
                .count(),
            0,
            "{output}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_dispatch_explicit_emacs_submaps() {
    // These are unconditional bindings: map installation/dispatch is independent
    // of inputrc condition parsing. Each fixture starts a fresh pair of editors.
    let cases: &[(&str, &str, &[u8], &str)] = &[
        (
            "simple meta macro",
            "set keymap emacs-meta\n\"a\": \"SIMPLE\"",
            b"\x1ba\r",
            "SIMPLE",
        ),
        (
            "nested meta macro",
            "set keymap emacs-meta\n\"\\C-xa\": \"NESTED\"",
            b"\x1b\x18a\r",
            "NESTED",
        ),
        (
            "meta function",
            "set keymap emacs-meta\n\"a\": beginning-of-line",
            b"abc\x1baX\r",
            "Xabc",
        ),
        (
            "nested meta function",
            "set keymap emacs-meta\n\"\\C-xa\": beginning-of-line",
            b"abc\x1b\x18aX\r",
            "Xabc",
        ),
        (
            "ctlx macro",
            "set keymap emacs-ctlx\n\"a\": \"CTLX\"",
            b"\x18a\r",
            "CTLX",
        ),
        (
            "ctlx function",
            "set keymap emacs-ctlx\n\"a\": beginning-of-line",
            b"abc\x18aX\r",
            "Xabc",
        ),
        (
            "root overwrites meta",
            "set keymap emacs-meta\n\"a\": \"META\"\nset keymap emacs\n\"\\ea\": \"ROOT\"",
            b"\x1ba\r",
            "ROOT",
        ),
        (
            "meta overwrites root",
            "set keymap emacs\n\"\\ea\": \"ROOT\"\nset keymap emacs-meta\n\"a\": \"META\"",
            b"\x1ba\r",
            "META",
        ),
        (
            "meta overwrites default",
            "set keymap emacs-meta\n\"b\": \"CUSTOM\"",
            b"\x1bb\r",
            "CUSTOM",
        ),
        ("default meta function", "", b"one two\x1bbX\r", "one Xtwo"),
        (
            "ESC binding preserves meta",
            "set keymap emacs-meta\n\"a\": \"META\"\nset keymap emacs\n\"\\e\": \"ESC\"",
            b"\x1ba\r",
            "META",
        ),
        (
            "C-x binding preserves ctlx",
            "set keymap emacs-ctlx\n\"a\": \"CTLX\"\nset keymap emacs\n\"\\C-x\": \"PREFIX\"",
            b"\x18a\r",
            "CTLX",
        ),
        (
            "nested prefix binding preserves descendants",
            "set keymap emacs-meta\n\"\\C-xa\": \"NESTED\"\n\"\\C-x\": \"PREFIX\"",
            b"\x1b\x18a\r",
            "NESTED",
        ),
        (
            "ESC fallback",
            "set keymap emacs\n\"\\e\": \"ESC\"",
            b"\x1bz\r",
            "ESCz",
        ),
        (
            "C-x fallback",
            "set keymap emacs\n\"\\C-x\": \"CTLX\"",
            b"\x18z\r",
            "CTLXz",
        ),
    ];
    for (name, bindings, keys, expected) in cases {
        let inputrc = format!("set editing-mode emacs\n{bindings}\nset keymap emacs\n");
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let rust = run_sushline_harness_with_inputrc(keys, &inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(*expected),
            "{name}: bash={bash:?}"
        );
        assert_eq!(
            accepted_line(&rust).as_deref(),
            Some(*expected),
            "{name}: rust={rust:?}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_share_inputrc_keymap_state_across_includes() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let keys = b"abc\x0fX\r";
    for (label, child, expected) in [
        ("child keymap", "set keymap vi-insert\n", "abc"),
        ("child editing-mode", "set editing-mode vi\n", "Xabc"),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let included = dir.path().join("included.inputrc");
        let main = dir.path().join("inputrc");
        fs::write(&included, child).expect("write child inputrc");
        fs::write(
            &main,
            format!(
                "$include {}\n\"\\C-o\": beginning-of-line\n",
                included.display()
            ),
        )
        .expect("write main inputrc");
        let bash = run_bash_readline_with_inputrc_path(keys, &main);
        let sushline = run_sushline_harness_with_inputrc_path(keys, &main);
        for output in [&bash, &sushline] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{label}: {output}"
            );
        }
    }
}
