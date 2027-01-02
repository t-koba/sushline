use super::*;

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
fn bash_readline_and_sushline_vi_insert_arrow_keys_navigate_history() {
    let inputrc = "set editing-mode vi\nset keymap vi-insert";
    let history = ["older", "newer"];
    let cases = [BatchedEditingCase {
        context: "vi-insert up then down restores the draft",
        keys: b"draft\x1b[A\x1b[B\r".to_vec(),
        expected: b"draft",
        expected_bells: Some(0),
    }];
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases_seeded(&cwd, inputrc, &[], &history, &cases);
}
