use super::*;

/// Vi command-mode recall puts the cursor on the first byte, so an immediate
/// `x` deletes it. Emacs recall and `history-preserve-point` keep their own
/// placement rules; neither is changed by this case.

#[test]
fn bash_readline_and_sushline_start_edits_at_the_first_byte_of_vi_recall() {
    let history = ["one", "two", "three", "four", "five"];
    for (inputrc, keys, expected) in [
        ("set editing-mode vi\n", b"\x1bkxAX\r".as_slice(), "iveX"),
        ("set editing-mode vi\n", b"\x1b2GxAX\r".as_slice(), "woX"),
        (
            "set editing-mode vi\n",
            b"\x1b\x1b[AxAX\r".as_slice(),
            "iveX",
        ),
        (
            "set editing-mode vi\nset history-preserve-point on\n",
            b"\x1bkxAX\r".as_slice(),
            "iveX",
        ),
        (
            "set editing-mode vi\nset history-preserve-point on\n",
            b"abc\x1b0lkxAX\r".as_slice(),
            "iveX",
        ),
        ("", b"\x10AX\r".as_slice(), "fiveAX"),
    ] {
        for (name, output) in [
            (
                "Bash",
                run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history),
            ),
        ] {
            let context = format!("{name} inputrc={inputrc:?} keys={keys:?}: {output}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(expected),
                "{context}"
            );
            assert_eq!(bell_count(&output), 0, "{context}");
        }
    }
}

#[test]
fn bash_readline_and_sushline_failed_isearch_exits() {
    let history = ["abcdef"];
    // After `cd` matched at byte two, `z` fails. Both C-J and a batched
    // Meta prefix resume editing at byte zero; unbound M-Q also rings.
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        (b"\x12cdz\nX\r".as_slice(), "Xabcdef", 1),
        (b"\x12cdz\x1bQX\r", "Xabcdef", 2),
        (b"\x12cdz\r", "abcdef", 1),
        (b"draft\x12z\nX\r", "Xdraft", 1),
        (b"draft\x12cdz\x07\r", "draft", 1),
    ]
    .into_iter()
    .map(|(keys, expected, bells)| {
        BatchedHistoryCase::shared(format!("keys={keys:?}"), keys, expected, Some(bells))
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), "", &[], &history, &cases);
}

#[test]
fn bash_readline_and_sushline_isearch_terminators_terminate_without_execute() {
    let history = ["alpha one", "beta", "alpha two"];
    // Default C-J (LF) terminates without executing; the match becomes the
    // line, the terminator inserts nothing, and a trailing edit applies
    // before RET (CR) accepts. RET stays distinct from C-J on the live PTY
    // via unconditional ICRNL/INLCR clearing.
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        ("default_cj", b"\x12alpha\n!\r".as_slice(), "!alpha two"),
        ("empty_query", b"draft\x12\n!\r".as_slice(), "draft!"),
        ("no_match", b"draft\x12zzz\n!\r".as_slice(), "!draft"),
    ]
    .into_iter()
    .map(|(desc, keys, expected)| BatchedHistoryCase::shared(desc, keys, expected, None))
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), "", &[], &history, &cases);

    // Custom isearch-terminators terminate without executing either.
    let inputrc = "set isearch-terminators z";
    let keys = b"\x12alpz!\r";
    let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);
    assert_eq!(
        accepted_line(&bash),
        Some("!alpha two".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );

    // A case-insensitive match leaves point at the match start.
    let inputrc = "set search-ignore-case on";
    let keys = b"\x12TWO\n!\r";
    let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);
    assert_eq!(
        accepted_line(&bash),
        Some("alpha !two".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_and_sushline_keep_nul_as_a_bytewise_isearch_terminator() {
    require_oracle_host();
    assert!(c_utf8_locale_available(), "search controls require C.UTF-8");
    let history = ["abcdef"];
    let at = "set isearch-terminators @";
    let bytewise = "set byte-oriented on";
    // Keep the bytewise NUL terminator contract in both its C-locale default
    // and the explicit UTF-8 byte-oriented setting.
    for (locale, inputrc, keys, expected) in [
        ("C", at, b"\x12cd\x00@X\r".as_slice(), "ab@Xcdef"),
        ("C.UTF-8", bytewise, b"\x12ef\x00zX\r", "abcdzXef"),
    ] {
        let env = [("LC_ALL", locale)];
        for (editor, output) in [
            (
                "bash",
                run_bash_readline_with_inputrc_file_and_history_and_env(
                    keys, inputrc, &history, &env,
                ),
            ),
            (
                "sushline",
                run_sushline_harness_with_inputrc_and_history_and_env(
                    keys, inputrc, &history, &env,
                ),
            ),
        ] {
            assert_eq!(
                (accepted_line(&output), bell_count(&output)),
                (Some(expected.to_string()), 0),
                "{editor}: LC_ALL={locale} keys={keys:?} inputrc={inputrc:?} history={history:?}: {output:?}"
            );
        }
    }
}

#[test]
fn bash_and_sushline_pin_quoted_terminator_in_incremental_search() {
    let history = ["alpzone one", "alptwo"];
    let inputrc = "set isearch-terminators z";
    // Although `z` is a terminator, C-v inserts it into the query;
    // the scoped display fragment shows the quoted byte reached the query.
    let keys = b"\x12alp\x16z\r";
    let query_fragment = "(reverse-i-search)`alpz'";
    for (editor, output) in [
        (
            "bash",
            run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history),
        ),
        (
            "sushline",
            run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history),
        ),
    ] {
        let context =
            format!("{editor}: inputrc={inputrc:?} keys={keys:?} history={history:?}: {output}");
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("alpzone one"),
            "unexpected accepted line: {context}"
        );
        assert_eq!(bell_count(&output), 0, "unexpected bell: {context}");
        // Readline redraws the query with inline cursor motion, so the
        // fragment is visible in the rendered screen, not contiguous bytes.
        let screen = super::super::screen::Screen::new(24, 80);
        let search_rows = screen.last_rows_starting_with(output.as_bytes(), "(");
        assert!(
            search_rows
                .as_ref()
                .is_some_and(|rows| rows.iter().any(|row| row.contains(query_fragment))),
            "query display lacks {query_fragment:?}: rows={search_rows:?}: {context}"
        );
    }
}

#[test]
fn bash_and_sushline_pin_quoted_control_in_nonincremental_search() {
    let inputrc = r#""\C-o": non-incremental-reverse-search-history"#;
    let history = ["alp\u{16}zone one", "alptwo"];
    // Ctrl-V quotes the next Ctrl-V byte into the query; the first Return
    // completes the search and the second accepts the matched entry.
    let keys = b"\x0falp\x16\x16\r\r";
    for (editor, output) in [
        (
            "bash",
            run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history),
        ),
        (
            "sushline",
            run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history),
        ),
    ] {
        let context =
            format!("{editor}: inputrc={inputrc:?} keys={keys:?} history={history:?}: {output}");
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("alp\u{16}zone one"),
            "unexpected accepted line: {context}"
        );
        assert_eq!(bell_count(&output), 0, "unexpected bell: {context}");
        // Bash renders the quoted byte as ^V while Sushline emits the raw
        // control byte; display rendering is outside this fixture's scope.
    }
}

#[test]
fn bash_readline_and_sushline_treat_return_as_custom_isearch_terminator() {
    if !super::super::host_readline::host_carries(super::super::host_readline::MEASURED_RELEASE) {
        eprintln!("Custom isearch terminator behavior was measured on Readline 8.3");
        return;
    }
    let history = ["alpha one", "beta", "alpha two"];
    let inputrc = r#"set isearch-terminators "\r\033""#;
    for (keys, expected, bells) in [
        (b"\x12alpha\r!\r".as_slice(), "!alpha two", 0),
        (b"\x12alpha\r\r".as_slice(), "alpha two", 0),
    ] {
        for (name, output) in [
            (
                "Bash",
                run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history),
            ),
            (
                "Sushline",
                run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history),
            ),
        ] {
            let context = format!("{name} keys={keys:?}: {output}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(expected),
                "{context}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
        }
    }
}

#[test]
fn bash_readline_and_sushline_forward_isearch_starts_from_cursor() {
    let history = ["alpha one", "beta", "alpha two"];
    // Backward from the middle searches before the cursor: Up Up lands on
    // `beta`, so reverse `alpha` finds `alpha one`.
    let keys = b"\x10\x10\x12alpha\r";
    let bash = run_bash_readline_with_bindings_and_history(keys, "", &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, "", &history);
    assert_eq!(
        accepted_line(&bash),
        Some("alpha one".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );

    // Forward uses a remapped C-o so the PTY does not swallow C-s as XOFF.
    let bindings = r#""\C-o": forward-search-history"#;
    // Forward from the end has nothing ahead and keeps the empty line; from
    // the middle it searches ahead inclusively. A forward match leaves point
    // at the match start, and a failed forward search keeps the original point.
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        ("from_end", &b"\x0falpha\r"[..], ""),
        ("from_middle", &b"\x10\x10\x0falpha\r"[..], "alpha two"),
        ("match_point", &b"\x10\x10\x0ftwo\n!\r"[..], "alpha !two"),
        ("no_match_keeps_point", &b"draft\x0fzzz\n!\r"[..], "draft!"),
    ]
    .into_iter()
    .map(|(desc, keys, expected)| BatchedHistoryCase::shared(desc, keys, expected, None))
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), bindings, &[], &history, &cases);
}

#[test]
fn history_navigation_search_bell_matches_like_bash() {
    if !c_utf8_locale_available() {
        return;
    }

    // Failed prefix/substring navigation rings once while successful
    // ignore-case navigation stays silent in the tested Bash 5.3 PTY
    // fixtures. Runtime observation, not GNU source proof.
    let locale_env = [("LC_ALL", "C.UTF-8")];
    for (desc, prefix, expected_back, expected_fwd, bells) in [
        ("miss", "", "alpha", "alpha", 1),
        (
            "hit",
            "set search-ignore-case on\n",
            "ALPHA old",
            "ALPHA new",
            0,
        ),
    ] {
        for command in [
            "history-search-backward",
            "history-substring-search-backward",
        ] {
            let inputrc = format!("{prefix}\"\\C-o\": {command}");
            let history = ["ALPHA old"];
            let mut keys = b"alpha".to_vec();
            keys.extend_from_slice(b"\x0f\r");
            let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
                &keys,
                &inputrc,
                &history,
                &locale_env,
            );
            let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
                &keys,
                &inputrc,
                &history,
                &locale_env,
            );
            assert_eq!(
                accepted_line(&bash),
                Some(expected_back.to_string()),
                "{desc}/{command}: {bash}"
            );
            assert_eq!(bell_count(&bash), bells, "{desc}/{command}: {bash}");
            assert_eq!(
                accepted_line(&sushline),
                accepted_line(&bash),
                "{desc}/{command}: bash={bash}\nsushline={sushline}"
            );
            assert_eq!(bell_count(&sushline), bells, "{desc}/{command}: {sushline}");
        }

        for (binding, command, key) in [
            ("\"\\C-^\"", "history-search-forward", 0x1eu8),
            ("\"\\C-o\"", "history-substring-search-forward", 0x0fu8),
        ] {
            let inputrc = format!("{prefix}{binding}: {command}");
            let history = ["alpha old", "ALPHA new"];
            let mut keys = b"\x10\x10\x01\x0balpha".to_vec();
            keys.push(key);
            keys.push(b'\r');
            let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
                &keys,
                &inputrc,
                &history,
                &locale_env,
            );
            let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
                &keys,
                &inputrc,
                &history,
                &locale_env,
            );
            assert_eq!(
                accepted_line(&bash),
                Some(expected_fwd.to_string()),
                "{desc}/{command}: {bash}"
            );
            assert_eq!(bell_count(&bash), bells, "{desc}/{command}: {bash}");
            assert_eq!(
                accepted_line(&sushline),
                accepted_line(&bash),
                "{desc}/{command}: bash={bash}\nsushline={sushline}"
            );
            assert_eq!(bell_count(&sushline), bells, "{desc}/{command}: {sushline}");
        }
    }
}

#[test]
fn empty_history_substring_search_matches_like_bash() {
    // Empty substring matches every entry like an empty prefix in the tested
    // Bash 5.3 PTY fixtures: from the end backward finds the newest, from the
    // oldest forward finds the newer; at a dead end it rings once and
    // preserves the empty line. Runtime observation, not GNU source proof.
    for (desc, inputrc, keys, history, expected, bells) in [
        (
            "back_from_end",
            "\"\\C-o\": history-substring-search-backward",
            b"\x0f\r".as_slice(),
            &["alpha one", "beta"][..],
            "beta",
            0,
        ),
        (
            "back_from_oldest",
            "\"\\C-o\": history-substring-search-backward",
            b"\x10\x10\x01\x0b\x0f\r".as_slice(),
            &["alpha one", "beta"][..],
            "",
            1,
        ),
        (
            "fwd_from_oldest",
            "\"\\C-o\": history-substring-search-forward",
            b"\x10\x10\x01\x0b\x0f\r".as_slice(),
            &["alpha one", "beta"][..],
            "beta",
            0,
        ),
        (
            "fwd_from_end",
            "\"\\C-o\": history-substring-search-forward",
            b"\x0f\r".as_slice(),
            &["alpha one", "beta"][..],
            "",
            1,
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, history);
        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(bell_count(&sushline), bells, "{desc}: {sushline}");
    }
}

#[test]
fn history_navigation_search_uses_text_before_cursor_like_bash() {
    if !c_utf8_locale_available() {
        return;
    }

    // With point after "alpha" in "alphax", navigation uses the
    // before-cursor "alpha" in the tested Bash 5.3 PTY fixtures with
    // ignore-case on. Runtime observation, not GNU source proof.
    let locale_env = [("LC_ALL", "C.UTF-8")];
    for command in [
        "history-search-backward",
        "history-substring-search-backward",
    ] {
        let inputrc = format!("set search-ignore-case on\n\"\\C-o\": {command}");
        let history = ["ALPHA old"];
        let keys = b"alphax\x02\x0f\r";
        let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
            keys,
            &inputrc,
            &history,
            &locale_env,
        );
        let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
            keys,
            &inputrc,
            &history,
            &locale_env,
        );
        assert_eq!(
            accepted_line(&bash),
            Some("ALPHA old".to_string()),
            "{command}: {bash}"
        );
        assert_eq!(bell_count(&bash), 0, "{command}: {bash}");
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{command}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(bell_count(&sushline), 0, "{command}: {sushline}");
    }

    for (binding, command, key) in [
        ("\"\\C-^\"", "history-search-forward", 0x1eu8),
        ("\"\\C-o\"", "history-substring-search-forward", 0x0fu8),
    ] {
        let inputrc = format!("set search-ignore-case on\n{binding}: {command}");
        let history = ["alpha old", "ALPHA new"];
        let mut keys = b"\x10\x10\x01\x0balphax\x02".to_vec();
        keys.push(key);
        keys.push(b'\r');
        let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
            &keys,
            &inputrc,
            &history,
            &locale_env,
        );
        let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
            &keys,
            &inputrc,
            &history,
            &locale_env,
        );
        assert_eq!(
            accepted_line(&bash),
            Some("ALPHA new".to_string()),
            "{command}: {bash}"
        );
        assert_eq!(bell_count(&bash), 0, "{command}: {bash}");
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{command}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(bell_count(&sushline), 0, "{command}: {sushline}");
    }
}

#[test]
fn history_navigation_search_counts_and_out_of_range_match_like_bash() {
    // Numeric arguments repeat prefix/substring navigation, excessive counts
    // stop at the oldest/newest match without ringing, negative counts run
    // the opposite direction, zero counts are silent no-ops, and out-of-range
    // fetch-history numbers fetch the first entry in the tested Bash 5.3 PTY
    // fixtures. Runtime observation, not GNU source proof.
    let rows = [
        (
            "honors/back_prefix",
            "\"\\C-o\": history-search-backward",
            b"alpha\x1b2\x0f\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha two",
            0,
        ),
        (
            "honors/back_substring",
            "\"\\C-o\": history-substring-search-backward",
            b"alpha\x1b2\x0f\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha two",
            0,
        ),
        (
            "honors/fwd_prefix",
            "\"\\C-^\": history-search-forward",
            b"\x10\x10\x10\x01\x0balpha\x1b2\x1e\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha three",
            0,
        ),
        (
            "honors/fwd_substring",
            "\"\\C-o\": history-substring-search-forward",
            b"\x10\x10\x10\x01\x0balpha\x1b2\x0f\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha three",
            0,
        ),
        (
            "excessive/back_excess",
            "\"\\C-o\": history-search-backward",
            b"alpha\x1b5\x0f\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha one",
            0,
        ),
        (
            "excessive/back_partial",
            "\"\\C-o\": history-search-backward",
            b"alpha\x1b2\x0f\r".as_slice(),
            &["alpha one", "beta"][..],
            "alpha one",
            0,
        ),
        (
            "excessive/fwd_excess",
            "\"\\C-^\": history-search-forward",
            b"\x10\x10\x10\x01\x0balpha\x1b5\x1e\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha three",
            0,
        ),
        (
            "excessive/back_substring_excess",
            "\"\\C-o\": history-substring-search-backward",
            b"alpha\x1b5\x0f\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha one",
            0,
        ),
        (
            "excessive/fwd_substring_excess",
            "\"\\C-o\": history-substring-search-forward",
            b"\x10\x10\x10\x01\x0balpha\x1b5\x0f\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha three",
            0,
        ),
        (
            "negative/back_prefix_neg1_from_oldest_finds_newer",
            "\"\\C-o\": history-search-backward",
            b"\x10\x10\x10\x01\x0balpha\x1b-1\x0f\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha two",
            0,
        ),
        (
            "negative/back_prefix_from_newest_rejects_unrelated_draft",
            "\"\\C-o\": history-search-backward",
            b"draft\x10\x1b-1\x0f\r".as_slice(),
            &["alpha", "beta"][..],
            "beta",
            1,
        ),
        (
            "negative/back_prefix_neg2_from_end_bells",
            "\"\\C-o\": history-search-backward",
            b"alpha\x1b-2\x0f\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha",
            1,
        ),
        (
            "negative/back_substring_neg1_from_oldest_finds_newer",
            "\"\\C-o\": history-substring-search-backward",
            b"\x10\x10\x10\x01\x0balpha\x1b-1\x0f\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha two",
            0,
        ),
        (
            "negative/back_substring_neg2_from_end_bells",
            "\"\\C-o\": history-substring-search-backward",
            b"alpha\x1b-2\x0f\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha",
            1,
        ),
        (
            "negative/fwd_prefix_neg1_from_end_finds_newer",
            "\"\\C-^\": history-search-forward",
            b"alpha\x1b-1\x1e\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha three",
            0,
        ),
        (
            "negative/fwd_substring_neg1_from_end_finds_newer",
            "\"\\C-o\": history-substring-search-forward",
            b"alpha\x1b-1\x0f\r".as_slice(),
            &["alpha one", "alpha two", "alpha three"][..],
            "alpha three",
            0,
        ),
        (
            "zero/back_prefix",
            "\"\\C-o\": history-search-backward",
            b"alpha\x1b0\x0f\r".as_slice(),
            &["alpha one", "beta"][..],
            "alpha",
            0,
        ),
        (
            "zero/back_substring",
            "\"\\C-o\": history-substring-search-backward",
            b"alpha\x1b0\x0f\r".as_slice(),
            &["alpha one", "beta"][..],
            "alpha",
            0,
        ),
        (
            "zero/fwd_prefix",
            "\"\\C-^\": history-search-forward",
            b"\x10\x10\x01\x0balpha\x1b0\x1e\r".as_slice(),
            &["alpha one", "beta"][..],
            "alpha",
            0,
        ),
        (
            "zero/fwd_substring",
            "\"\\C-o\": history-substring-search-forward",
            b"\x10\x10\x01\x0balpha\x1b0\x0f\r".as_slice(),
            &["alpha one", "beta"][..],
            "alpha",
            0,
        ),
        (
            "fetch/arg0",
            "\"\\C-o\": fetch-history",
            b"\x1b0\x0f\r".as_slice(),
            &["one", "two", "three"][..],
            "one",
            0,
        ),
        (
            "fetch/arg4",
            "\"\\C-o\": fetch-history",
            b"\x1b4\x0f\r".as_slice(),
            &["one", "two", "three"][..],
            "one",
            0,
        ),
        (
            "fetch/arg6",
            "\"\\C-o\": fetch-history",
            b"\x1b6\x0f\r".as_slice(),
            &["one", "two", "three"][..],
            "one",
            0,
        ),
        (
            "fetch/empty",
            "\"\\C-o\": fetch-history",
            b"\x1b1\x0f\r".as_slice(),
            &[][..],
            "",
            0,
        ),
    ];
    type Group<'a> = (
        &'a str,
        &'a [&'a str],
        Vec<(&'a str, &'a [u8], &'a str, usize)>,
    );
    let mut groups: Vec<Group<'_>> = Vec::new();
    for (desc, inputrc, keys, history, expected, bells) in rows {
        if let Some((_, _, cases)) = groups
            .iter_mut()
            .find(|(i, h, _)| *i == inputrc && *h == history)
        {
            cases.push((desc, keys, expected, bells));
        } else {
            groups.push((inputrc, history, vec![(desc, keys, expected, bells)]));
        }
    }
    let cwd = tempfile::tempdir().expect("history batch cwd");
    for (inputrc, history, rows) in groups {
        if rows.len() == 1 {
            let (desc, keys, expected, bells) = rows[0];
            let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, history);
            let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, history);
            assert_eq!(
                accepted_line(&bash),
                Some(expected.to_string()),
                "{desc}: {bash}"
            );
            assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
            assert_eq!(
                accepted_line(&sushline),
                accepted_line(&bash),
                "{desc}: bash={bash}\nsushline={sushline}"
            );
            assert_eq!(bell_count(&sushline), bells, "{desc}: {sushline}");
        } else {
            let cases = rows
                .into_iter()
                .map(|(desc, keys, expected, bells)| {
                    BatchedHistoryCase::shared(
                        format!("{desc}: keys={keys:?}"),
                        keys,
                        expected,
                        Some(bells),
                    )
                })
                .collect::<Vec<_>>();
            assert_batched_history_cases(cwd.path(), inputrc, &[], history, &cases);
        }
    }
}

#[test]
fn bash_readline_and_sushline_yank_last_arg_empty_rings_like_bash() {
    // yank-last-arg with nothing to yank rings once in the tested Bash 5.3
    // PTY fixtures: empty history or a wordless newest entry. A successful
    // yank stays silent. Runtime observation, not GNU source proof.
    for (desc, history, expected, bells) in [
        ("empty", &[][..], "", 1),
        ("wordless", &["   "][..], "", 1),
        ("yanks", &["cmd one two"][..], "two", 0),
    ] {
        let keys = b"\x1b.\r";
        let bash = run_bash_readline_with_bindings_and_history(keys, "", history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, "", history);
        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(bell_count(&sushline), bells, "{desc}: {sushline}");
    }
}

#[test]
fn bash_readline_and_sushline_yank_nth_arg_out_of_range_rings_like_bash() {
    // yank-nth-arg with no such word rings once in the tested Bash 5.3 PTY
    // fixtures instead of clamping to the last word; an in-range number or
    // 0 (the command word itself) stays silent. Runtime observation, not GNU
    // source proof.
    let inputrc = "\"\\C-o\": yank-nth-arg";
    let history = ["cmd one two"];
    for (desc, keys, expected, bells) in [
        ("out_of_range", b"\x1b5\x0f\r".as_slice(), "", 1),
        ("in_range", b"\x1b2\x0f\r".as_slice(), "two", 0),
        ("zero_is_command", b"\x1b0\x0f\r".as_slice(), "cmd", 0),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);
        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(bell_count(&sushline), bells, "{desc}: {sushline}");
    }
}

#[test]
fn bash_readline_and_sushline_negative_yank_word_number_rings_like_bash() {
    // An explicitly negative word number rings instead of yanking in the
    // tested Bash 5.3 PTY fixtures; only the default (no argument) means
    // the last word. An in-range number still yanks silently. Runtime
    // observation, not GNU source proof.
    let cases = &[
        (
            "nth_neg1",
            "\"\\C-o\": yank-nth-arg",
            b"\x1b-\x1b1\x0f\r".as_slice(),
            &["cmd one two"][..],
            "",
            1,
        ),
        (
            "nth_neg2",
            "\"\\C-o\": yank-nth-arg",
            b"\x1b-\x1b2\x0f\r".as_slice(),
            &["cmd one two"][..],
            "",
            1,
        ),
        (
            "nth_in_range",
            "\"\\C-o\": yank-nth-arg",
            b"\x1b2\x0f\r".as_slice(),
            &["cmd one two"][..],
            "two",
            0,
        ),
        (
            "last_neg",
            "",
            b"\x1b-\x1b2\x1b.\r".as_slice(),
            &["cmd one two", "cmd alpha beta"][..],
            "",
            1,
        ),
        (
            // vi-yank-arg shares the helper: exercise it in emacs mode to
            // avoid vi initial-mode flake in this harness.
            "vi_neg",
            "\"\\C-o\": vi-yank-arg",
            b"\x1b-\x1b2\x0f\r".as_slice(),
            &["cmd one two", "cmd alpha beta"][..],
            "",
            1,
        ),
    ];
    for (desc, inputrc, keys, history, expected, bells) in cases {
        let keys: &[u8] = keys;
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, history);
        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), *bells, "{desc}: {bash}");
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(bell_count(&sushline), *bells, "{desc}: {sushline}");
    }
}

#[test]
fn bash_host_reports_a_failing_expansion_on_standard_error() {
    // The Bash host's `history-expand-line` command is the interaction the
    // editor mirrors: it leaves the line unchanged and reports the failure
    // on standard error, the sink the built-in terminal uses. The host's
    // command is only bound in an interactive shell, so the case drives one
    // and keeps its standard error in a file.
    let dir = tempfile::tempdir().expect("tempdir");
    let inputrc = dir.path().join("inputrc");
    fs::write(
        &inputrc,
        "set enable-bracketed-paste off\n\"\\C-o\": history-expand-line\n",
    )
    .expect("write inputrc");
    let sink = dir.path().join("sink");
    let sink = run_bash_interactive_with_sink(
        b"!missing\x0f",
        &inputrc,
        &sink,
        "!missing: event not found",
    );
    assert!(
        sink.contains("!missing: event not found"),
        "bash sink: {sink}"
    );
    // The command left the line unchanged, so the host redraws it after the
    // failure. The shell's own expansion runs when the line is accepted and
    // consumes the line instead, so the prompt that follows the failure
    // would be empty. The redrawn line is therefore what tells the host's
    // command apart from the shell's own expansion, and the case fails when
    // the binding is dropped.
    let after_failure = sink
        .split_once("!missing: event not found")
        .expect("the failure text must be on the sink")
        .1;
    let redrawn = after_failure.trim_start_matches(['\r', '\n']);
    assert!(
        redrawn.trim_end().ends_with("!missing"),
        "the failed expansion must leave the line unchanged: bash sink: {sink}"
    );
}

#[test]
fn bash_reports_a_failing_history_expansion_on_standard_error() {
    // The shell's own history expansion reports the failure on standard
    // error and writes nothing to standard output. The Bash host's
    // `history-expand-line` command, the interaction the editor mirrors,
    // leaves the line unchanged and reports the failure on the same stream.
    let (stdout, stderr) = run_bash_history_expand_failure("!missing", &["echo one"]);
    assert!(stdout.is_empty(), "bash stdout: {stdout}");
    assert!(
        stderr.contains("!missing: history expansion failed"),
        "bash stderr: {stderr}"
    );
}

#[test]
fn history_search_preserves_origin_edit_after_overlay_navigation_like_bash() {
    let inputrc = "set revert-all-at-newline off\n\"\\C-o\": non-incremental-forward-search-history\n\"\\C-]\": forward-search-history";
    let history = ["AAA", "BBB"];
    for (case, search_keys) in [
        ("incremental", &b"\x1dBBB\n\x10"[..]),
        ("nonincremental", &b"\x0fBBB\r\x1b<"[..]),
        ("incremental abort", &b"\x1dBBB\x07\x0e\x10"[..]),
        ("nonincremental abort", &b"\x0fBBB\x07\x0e\x10"[..]),
        ("failed incremental command", &b"\x1dBBBZ\x06\x1b<"[..]),
    ] {
        let keys = [b"\x10\x10\x05 EDIT".as_slice(), search_keys, b"\r"].concat();
        let bash = run_bash_readline_with_inputrc_file_and_history(&keys, inputrc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(&keys, inputrc, &history);
        assert_eq!(
            accepted_line(&bash),
            Some("AAA EDIT".to_string()),
            "{case}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{case}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_beginning_of_history_selects_the_oldest_entry() {
    let history = ["AAA", "BBB"];
    for (case, keys, expected) in [
        ("from current line", &b"\x1b<\r"[..], "AAA"),
        ("after one Ctrl-P", &b"\x10\x1b<\r"[..], "AAA"),
        ("after two Ctrl-P", &b"\x10\x10\x1b<\r"[..], "AAA"),
        ("edited oldest entry", &b"\x1b< EDIT\r"[..], "AAA EDIT"),
        ("edit before beginning", &b"\x10 EDIT\x1b<\r"[..], "AAA"),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, "", &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, "", &history);
        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_string()),
            "{case}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{case}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_end_of_history_returns_to_the_empty_current_line() {
    let inputrc = "";
    let history = ["AAA", "BBB"];
    for (case, keys) in [
        ("two previous entries", &b"\x10\x10\x1b>\r"[..]),
        ("one previous entry", &b"\x10\x1b>\r"[..]),
        ("edited previous entry", &b"\x10 EDIT\x1b>\r"[..]),
        ("beginning then end", &b"\x10\x10\x1b<\x1b>\r"[..]),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);
        assert_eq!(accepted_line(&bash), Some(String::new()), "{case}: {bash}");
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{case}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn incremental_history_search_keeps_the_edit_when_matching_its_own_entry_like_bash() {
    let inputrc = "set revert-all-at-newline off";
    for terminator in *b"\n\x06\r" {
        let keys = [b"\x10\x05 EDIT\x12A".as_slice(), &[terminator], b"\r"].concat();
        let bash = run_bash_readline_with_inputrc_file_and_history(&keys, inputrc, &["AAA"]);
        let sushline = run_sushline_harness_with_inputrc_and_history(&keys, inputrc, &["AAA"]);
        assert_eq!(accepted_line(&bash), Some("AAA EDIT".to_string()), "{bash}");
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_magic_space_expands_on_space() {
    // The shared `read -e -c` harness does not engage Bash's history
    // expansion, so this fixture drives a real interactive shell. It covers
    // a bound Space that inserts a literal space, expands common event and
    // word forms, and preserves text typed after the expansion. Failing
    // expansions and quoted designators are outside this fixture.
    let inputrc = r#"" ": magic-space"#;
    let history = ["echo alpha", "beta gamma"];
    for (typed, expected) in [
        ("abc ", "abc "),
        ("!! ", "beta gamma "),
        ("!!:1 ", "gamma "),
        ("echo !$ ", "echo gamma "),
        ("!ec ", "echo alpha "),
        ("!! more", "beta gamma more"),
        ("!!  ", "beta gamma  "),
        ("! ", "! "),
        ("\\!! ", "\\!! "),
        ("!?beta? ", "beta gamma "),
        ("!-1 ", "beta gamma "),
        ("!* ", "gamma "),
    ] {
        let bash = run_bash_interactive_magic_space(typed.as_bytes(), inputrc, &history);
        let keys = format!("{typed}\r");
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);
        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_string()),
            "{typed}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{typed}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(bell_count(&bash), 0, "{typed}: {bash}");
        assert_eq!(bell_count(&sushline), 0, "{typed}: {sushline}");
    }
}

#[test]
fn bash_readline_and_sushline_history_search_abort_keeps_the_selected_line() {
    let backward = r#""\C-]": history-search-backward"#;
    let history = ["alpha one", "beta", "alpha two"];
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        (&b"alp\x1d\x07\r"[..], "alpha two"),
        (&b"missing\x1d\x07\r"[..], "missing"),
        (&b"alp\x1d\x1d\x07\r"[..], "alpha one"),
        (&b"\x1d\x07\r"[..], "alpha two"),
    ]
    .into_iter()
    .map(|(keys, expected)| {
        BatchedHistoryCase::shared(
            format!("keys={keys:?} history={history:?}"),
            keys,
            expected,
            None,
        )
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), backward, &[], &history, &cases);
}

#[test]
fn bash_readline_and_sushline_numeric_prefix_search_point_and_mark() {
    let history = ["alpha aa", "alpha bb", "alpha cc"];
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let rows = [
        (
            "\"\\C-o\": history-search-backward",
            [
                ("back2", &b"alpha\x1b2\x0f"[..], "alphaX bb", "alpha bbX"),
                ("back3", &b"alpha\x1b3\x0f"[..], "alphaX aa", "alpha aaX"),
                ("back4", &b"alpha\x1b4\x0f"[..], "alphaX aa", "alpha aaX"),
                (
                    "backneg1",
                    &b"\x10\x10\x10\x01\x0balpha\x1b-1\x0f"[..],
                    "alphaX bb",
                    "alpha bbX",
                ),
            ],
        ),
        (
            "\"\\C-^\": history-search-forward",
            [
                (
                    "fwd2",
                    &b"\x10\x10\x10\x01\x0balpha\x1b2\x1e"[..],
                    "alphaX cc",
                    "alpha ccX",
                ),
                (
                    "fwd3",
                    &b"\x10\x10\x10\x01\x0balpha\x1b3\x1e"[..],
                    "alphaX cc",
                    "alpha ccX",
                ),
                (
                    "fwd4",
                    &b"\x10\x10\x10\x01\x0balpha\x1b4\x1e"[..],
                    "alphaX cc",
                    "alpha ccX",
                ),
                ("fwdneg1", &b"alpha\x1b-1\x1e"[..], "alphaX cc", "alpha ccX"),
            ],
        ),
    ];
    for (inputrc, rows) in rows {
        let mut cases = Vec::new();
        for (desc, keys, expected_prefix, expected_mark) in rows {
            for (finish, expected) in [
                (&b"X\r"[..], expected_prefix),
                (&b"\x18\x18X\r"[..], expected_mark),
            ] {
                let keys = [keys, finish].concat();
                cases.push(BatchedHistoryCase::shared(
                    format!("{desc} finish={finish:?} keys={keys:?}"),
                    &keys,
                    expected,
                    Some(0),
                ));
            }
        }
        assert_batched_history_cases(cwd.path(), inputrc, &[], &history, &cases);
    }
}

#[test]
fn bash_readline_and_sushline_preserve_point_substring_search_point_and_mark() {
    let history = ["xxneedle old", "xxneedle mid", "xxneedle new"];
    for (setting, binding) in [("off", ""), ("on", "set history-preserve-point on\n")] {
        for (direction, inputrc, key, prefix, first, second) in [
            (
                "backward",
                format!("{binding}\"\\C-]\": history-substring-search-backward"),
                0x1du8,
                &b""[..],
                "xxXneedle new",
                "xxXneedle mid",
            ),
            (
                "forward",
                format!("{binding}\"\\C-^\": history-substring-search-forward"),
                0x1eu8,
                &b"\x10\x10\x10\x01\x0b"[..],
                "xxXneedle mid",
                "xxXneedle new",
            ),
        ] {
            for (count, arg, expected) in [("one", "", first), ("two", "\x1b2", second)] {
                for (finish, line_end) in [(&b"X\r"[..], false), (&b"\x18\x18X\r"[..], true)] {
                    let keys = [
                        prefix,
                        b"needle".as_slice(),
                        arg.as_bytes(),
                        &[key][..],
                        finish,
                    ]
                    .concat();
                    let bash =
                        run_bash_readline_with_inputrc_file_and_history(&keys, &inputrc, &history);
                    let sushline =
                        run_sushline_harness_with_inputrc_and_history(&keys, &inputrc, &history);
                    let expected = if line_end {
                        expected.replacen("xxX", "xx", 1) + "X"
                    } else {
                        expected.to_string()
                    };
                    for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
                        let context = format!(
                            "{editor} setting={setting} direction={direction} count={count} finish={finish:?} keys={keys:?}\n{output}"
                        );
                        assert_eq!(
                            accepted_line(output).as_deref(),
                            Some(expected.as_str()),
                            "{context}"
                        );
                        assert_eq!(bell_count(output), 0, "{context}");
                    }
                }
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_preserve_point_numeric_history_navigation() {
    let history = ["alpha one", "alpha two", "alpha three"];
    for (setting, inputrc) in [("off", ""), ("on", "set history-preserve-point on\n")] {
        for (desc, keys, expected, bells) in [
            (
                "back2",
                &b"xxxx\x1b[D\x1b[D\x1b2\x10X\r"[..],
                if setting == "on" {
                    "alXpha two"
                } else {
                    "alpha twoX"
                },
                0,
            ),
            (
                "fwd2",
                &b"\x10\x10\x10\x01\x0bxxxx\x1b[D\x1b[D\x1b2\x0eX\r"[..],
                if setting == "on" {
                    "alXpha three"
                } else {
                    "alpha threeX"
                },
                0,
            ),
            (
                "savededit",
                &b"alpha\x10\x05 EDIT\x01\x1b[D\x1b[D\x1b[D\x1b2\x10\x1b2\x0eX\r"[..],
                if setting == "on" {
                    "Xalpha three EDIT"
                } else {
                    "alpha three EDITX"
                },
                3,
            ),
        ] {
            let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
            let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);
            for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
                let context = format!("{editor} setting={setting} {desc} keys={keys:?}\n{output}");
                assert_eq!(
                    accepted_line(output).as_deref(),
                    Some(expected),
                    "{context}"
                );
                assert_eq!(bell_count(output), bells, "{context}");
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_ignore_case_numeric_substring_search() {
    let history = [
        "Alpha aa alpha old",
        "ALPHA bb Alpha mid",
        "alpha cc ALPHA new",
    ];
    for (setting, on) in [("off", ""), ("on", "set search-ignore-case on\n")] {
        for (direction, command, key, prefix) in [
            (
                "backward",
                "history-substring-search-backward",
                0x1du8,
                &b""[..],
            ),
            (
                "forward",
                "history-substring-search-forward",
                0x1eu8,
                &b"\x10\x10\x10\x01\x0b"[..],
            ),
        ] {
            let inputrc = format!(
                "{on}\"\\C-{}\": {command}",
                if key == 0x1d { "]" } else { "^" }
            );
            for (count, arg, point, mark) in match (setting, direction) {
                ("off", "backward") => [
                    ("one", "", "Xalpha cc ALPHA new", "alpha cc ALPHA newX"),
                    ("two", "\x1b2", "Alpha aa Xalpha old", "Alpha aa alpha oldX"),
                    (
                        "three",
                        "\x1b3",
                        "Alpha aa Xalpha old",
                        "Alpha aa alpha oldX",
                    ),
                ],
                ("off", "forward") => [
                    ("one", "", "Xalpha cc ALPHA new", "alpha cc ALPHA newX"),
                    ("two", "\x1b2", "alpha cc ALPHA newX", "alpha cc ALPHA newX"),
                    (
                        "three",
                        "\x1b3",
                        "alpha cc ALPHA newX",
                        "alpha cc ALPHA newX",
                    ),
                ],
                ("on", "backward") => [
                    ("one", "", "alpha cc XALPHA new", "alpha cc ALPHA newX"),
                    ("two", "\x1b2", "ALPHA bb XAlpha mid", "ALPHA bb Alpha midX"),
                    (
                        "three",
                        "\x1b3",
                        "Alpha aa Xalpha old",
                        "Alpha aa alpha oldX",
                    ),
                ],
                ("on", "forward") => [
                    ("one", "", "XALPHA bb Alpha mid", "ALPHA bb Alpha midX"),
                    ("two", "\x1b2", "Xalpha cc ALPHA new", "alpha cc ALPHA newX"),
                    (
                        "three",
                        "\x1b3",
                        "alpha cc ALPHA newX",
                        "alpha cc ALPHA newX",
                    ),
                ],
                _ => unreachable!(),
            } {
                for (finish, expected) in [(&b"X\r"[..], point), (&b"\x18\x18X\r"[..], mark)] {
                    let keys = [
                        prefix,
                        b"alpha".as_slice(),
                        arg.as_bytes(),
                        &[key][..],
                        finish,
                    ]
                    .concat();
                    let bash =
                        run_bash_readline_with_inputrc_file_and_history(&keys, &inputrc, &history);
                    let sushline =
                        run_sushline_harness_with_inputrc_and_history(&keys, &inputrc, &history);
                    for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
                        let context = format!(
                            "{editor} setting={setting} {direction} count={count} finish={finish:?} keys={keys:?}\n{output}"
                        );
                        assert_eq!(
                            accepted_line(output).as_deref(),
                            Some(expected),
                            "{context}"
                        );
                        assert_eq!(bell_count(output), 0, "{context}");
                    }
                }
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_ignore_case_numeric_prefix_search() {
    let history = ["Alpha aa old", "ALPHA bb mid", "alpha cc new"];
    for setting in ["off", "on"] {
        for (direction, command, key, prefix) in [
            ("backward", "history-search-backward", 0x0fu8, &b""[..]),
            (
                "forward",
                "history-search-forward",
                0x1eu8,
                &b"\x10\x10\x10\x01\x0b"[..],
            ),
        ] {
            let inputrc = format!(
                "set search-ignore-case {setting}\n\"\\C-{}\": {command}",
                if key == 0x0f { "o" } else { "^" }
            );
            for (count, arg) in [("one", ""), ("two", "\x1b2"), ("three", "\x1b3")] {
                let (point, mark) = match (setting, direction, count) {
                    ("on", "backward", "three") => ("AlphaX aa old", "Alpha aa oldX"),
                    ("on", "backward", "two") | ("on", "forward", "one") => {
                        ("ALPHAX bb mid", "ALPHA bb midX")
                    }
                    _ => ("alphaX cc new", "alpha cc newX"),
                };
                for (finish, expected) in [(&b"X\r"[..], point), (&b"\x18\x18X\r"[..], mark)] {
                    let keys = [
                        prefix,
                        b"alpha".as_slice(),
                        arg.as_bytes(),
                        &[key][..],
                        finish,
                    ]
                    .concat();
                    let bash =
                        run_bash_readline_with_inputrc_file_and_history(&keys, &inputrc, &history);
                    let sushline =
                        run_sushline_harness_with_inputrc_and_history(&keys, &inputrc, &history);
                    for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
                        let context = format!(
                            "{editor} setting={setting} direction={direction} count={count} finish={finish:?} keys={keys:?}\n{output}"
                        );
                        assert_eq!(
                            accepted_line(output).as_deref(),
                            Some(expected),
                            "{context}"
                        );
                        assert_eq!(bell_count(output), 0, "{context}");
                    }
                }
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_preserve_point_numeric_prefix_search() {
    let history = ["Alpha aa old", "ALPHA bb mid", "alpha cc new"];
    for setting in ["off", "on"] {
        let inputrc_prefix =
            format!("set search-ignore-case on\nset history-preserve-point {setting}\n");
        for (direction, command, key, prefix) in [
            ("backward", "history-search-backward", 0x0fu8, &b""[..]),
            (
                "forward",
                "history-search-forward",
                0x1eu8,
                &b"\x10\x10\x10\x01\x0b"[..],
            ),
        ] {
            let inputrc = format!(
                "{inputrc_prefix}\"\\C-{}\": {command}",
                if key == 0x0f { "o" } else { "^" }
            );
            for (count, arg) in [("one", ""), ("two", "\x1b2"), ("three", "\x1b3")] {
                let (point, mark) = match (direction, count) {
                    ("backward", "three") => ("AlpXha aa old", "Alpha aa oldX"),
                    ("backward", "two") | ("forward", "one") => ("ALPXHA bb mid", "ALPHA bb midX"),
                    _ => ("alpXha cc new", "alpha cc newX"),
                };
                for (finish, expected) in [(&b"X\r"[..], point), (&b"\x18\x18X\r"[..], mark)] {
                    let keys = [
                        prefix,
                        b"alpha".as_slice(),
                        b"\x1b[D\x1b[D".as_slice(),
                        arg.as_bytes(),
                        &[key][..],
                        finish,
                    ]
                    .concat();
                    let bash =
                        run_bash_readline_with_inputrc_file_and_history(&keys, &inputrc, &history);
                    let sushline =
                        run_sushline_harness_with_inputrc_and_history(&keys, &inputrc, &history);
                    for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
                        let context = format!(
                            "{editor} preserve={setting} direction={direction} count={count} finish={finish:?} keys={keys:?}\n{output}"
                        );
                        assert_eq!(
                            accepted_line(output).as_deref(),
                            Some(expected),
                            "{context}"
                        );
                        assert_eq!(bell_count(output), 0, "{context}");
                    }
                }
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_ignore_case_negative_numeric_prefix_search() {
    let history = ["Alpha aa old", "ALPHA bb mid", "alpha cc new"];
    let oldest = &b"\x10\x10\x10\x01\x0b"[..];
    for (setting, on) in [("off", ""), ("on", "set search-ignore-case on\n")] {
        let inputrc =
            format!("{on}\"\\C-o\": history-search-backward\n\"\\C-^\": history-search-forward\n");
        for (direction, key, negative_prefix) in
            [("backward", 0x0fu8, oldest), ("forward", 0x1eu8, &b""[..])]
        {
            for (count, arg) in [(-1, "\x1b-1"), (-2, "\x1b-2"), (-3, "\x1b-3"), (0, "\x1b0")] {
                // Negative counts reverse direction; zero uses the oldest edit
                // in both directions to keep the starting mark identical.
                let prefix = if count == 0 { oldest } else { negative_prefix };
                let (point, mark) = match (setting, direction, count) {
                    (_, _, 0) => ("alphaX", "Xalpha"),
                    ("on", "backward", -1) | ("on", "forward", -2) => {
                        ("ALPHAX bb mid", "ALPHA bb midX")
                    }
                    ("on", "forward", -3) => ("AlphaX aa old", "Alpha aa oldX"),
                    _ => ("alphaX cc new", "alpha cc newX"),
                };
                for (finish, expected) in [(&b"X\r"[..], point), (&b"\x18\x18X\r"[..], mark)] {
                    let keys = [
                        prefix,
                        b"alpha".as_slice(),
                        arg.as_bytes(),
                        &[key][..],
                        finish,
                    ]
                    .concat();
                    let bash =
                        run_bash_readline_with_inputrc_file_and_history(&keys, &inputrc, &history);
                    let sushline =
                        run_sushline_harness_with_inputrc_and_history(&keys, &inputrc, &history);
                    for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
                        let context = format!(
                            "{editor} setting={setting} direction={direction} count={count} finish={finish:?} keys={keys:?}\n{output}"
                        );
                        assert_eq!(
                            accepted_line(output).as_deref(),
                            Some(expected),
                            "{context}"
                        );
                        assert_eq!(bell_count(output), 0, "{context}");
                    }
                }
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_ignore_case_negative_numeric_substring_search() {
    let history = [
        "Alpha aa alpha old",
        "ALPHA bb Alpha mid",
        "alpha cc ALPHA new",
    ];
    for (setting, on) in [("off", ""), ("on", "set search-ignore-case on\n")] {
        // Negative counts reverse direction: backward starts at the oldest
        // saved edit, forward at the fresh edit.
        for (direction, command, key, prefix) in [
            (
                "backward",
                "history-substring-search-backward",
                0x1du8,
                &b"\x10\x10\x10\x01\x0b"[..],
            ),
            (
                "forward",
                "history-substring-search-forward",
                0x1eu8,
                &b""[..],
            ),
        ] {
            let inputrc = format!(
                "{on}\"\\C-{}\": {command}",
                if key == 0x1d { "]" } else { "^" }
            );
            for (count, arg, point, mark) in match (setting, direction) {
                ("off", "forward") => [
                    (-1, "\x1b-1", "Xalpha cc ALPHA new", "alpha cc ALPHA newX"),
                    (-2, "\x1b-2", "Alpha aa Xalpha old", "Alpha aa alpha oldX"),
                    (-3, "\x1b-3", "Alpha aa Xalpha old", "Alpha aa alpha oldX"),
                ],
                ("off", "backward") => [
                    (-1, "\x1b-1", "Xalpha cc ALPHA new", "alpha cc ALPHA newX"),
                    (-2, "\x1b-2", "alpha cc ALPHA newX", "alpha cc ALPHA newX"),
                    (-3, "\x1b-3", "alpha cc ALPHA newX", "alpha cc ALPHA newX"),
                ],
                ("on", "forward") => [
                    (-1, "\x1b-1", "alpha cc XALPHA new", "alpha cc ALPHA newX"),
                    (-2, "\x1b-2", "ALPHA bb XAlpha mid", "ALPHA bb Alpha midX"),
                    (-3, "\x1b-3", "Alpha aa Xalpha old", "Alpha aa alpha oldX"),
                ],
                ("on", "backward") => [
                    (-1, "\x1b-1", "XALPHA bb Alpha mid", "ALPHA bb Alpha midX"),
                    (-2, "\x1b-2", "Xalpha cc ALPHA new", "alpha cc ALPHA newX"),
                    (-3, "\x1b-3", "alpha cc ALPHA newX", "alpha cc ALPHA newX"),
                ],
                _ => unreachable!(),
            } {
                for (finish, expected) in [(&b"X\r"[..], point), (&b"\x18\x18X\r"[..], mark)] {
                    let keys = [
                        prefix,
                        b"alpha".as_slice(),
                        arg.as_bytes(),
                        &[key][..],
                        finish,
                    ]
                    .concat();
                    let bash =
                        run_bash_readline_with_inputrc_file_and_history(&keys, &inputrc, &history);
                    let sushline =
                        run_sushline_harness_with_inputrc_and_history(&keys, &inputrc, &history);
                    for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
                        let context = format!(
                            "{editor} setting={setting} {direction} count={count} finish={finish:?} keys={keys:?}\n{output}"
                        );
                        assert_eq!(
                            accepted_line(output).as_deref(),
                            Some(expected),
                            "{context}"
                        );
                        assert_eq!(bell_count(output), 0, "{context}");
                    }
                }
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_zero_numeric_substring_search() {
    let history = [
        "Alpha aa alpha old",
        "ALPHA bb Alpha mid",
        "alpha cc ALPHA new",
    ];
    for setting in ["off", "on"] {
        for (direction, command, key) in [
            ("backward", "history-substring-search-backward", 0x1du8),
            ("forward", "history-substring-search-forward", 0x1eu8),
        ] {
            let inputrc = format!(
                "set search-ignore-case {setting}\n\"\\C-{}\": {command}",
                if key == 0x1d { "]" } else { "^" }
            );
            for (setup, prefix) in [
                ("fresh", &b""[..]),
                ("oldest", &b"\x10\x10\x10\x01\x0b"[..]),
            ] {
                for (finish, expected) in [(&b"X\r"[..], "alphaX"), (&b"\x18\x18X\r"[..], "Xalpha")]
                {
                    let keys = [prefix, b"alpha\x1b0".as_slice(), &[key][..], finish].concat();
                    let bash =
                        run_bash_readline_with_inputrc_file_and_history(&keys, &inputrc, &history);
                    let sushline =
                        run_sushline_harness_with_inputrc_and_history(&keys, &inputrc, &history);
                    for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
                        let context = format!(
                            "{editor} setting={setting} direction={direction} setup={setup} count=0 finish={finish:?} keys={keys:?}\n{output}"
                        );
                        assert_eq!(
                            accepted_line(output).as_deref(),
                            Some(expected),
                            "{context}"
                        );
                        assert_eq!(bell_count(output), 0, "{context}");
                    }
                }
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_zero_numeric_prefix_search_fresh_buffer() {
    let history = ["Alpha aa old", "ALPHA bb mid", "alpha cc new"];
    for (setting, on) in [("off", ""), ("on", "set search-ignore-case on\n")] {
        let inputrc =
            format!("{on}\"\\C-o\": history-search-backward\n\"\\C-^\": history-search-forward\n");
        for (direction, key) in [("backward", 0x0fu8), ("forward", 0x1eu8)] {
            for (finish, expected) in [(&b"X\r"[..], "alphaX"), (&b"\x18\x18X\r"[..], "Xalpha")] {
                let keys = [b"alpha\x1b0".as_slice(), &[key][..], finish].concat();
                let bash =
                    run_bash_readline_with_inputrc_file_and_history(&keys, &inputrc, &history);
                let sushline =
                    run_sushline_harness_with_inputrc_and_history(&keys, &inputrc, &history);
                for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
                    let context = format!(
                        "{editor} setting={setting} direction={direction} count=0 finish={finish:?} keys={keys:?}\n{output}"
                    );
                    assert_eq!(
                        accepted_line(output).as_deref(),
                        Some(expected),
                        "{context}"
                    );
                    assert_eq!(bell_count(output), 0, "{context}");
                }
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_zero_numeric_search_preserves_explicit_mark() {
    let history = [
        "Alpha aa alpha old",
        "ALPHA bb Alpha mid",
        "alpha cc ALPHA new",
    ];
    for (family, inputrc, backward, forward) in [
        (
            "prefix",
            "\"\\C-o\": history-search-backward\n\"\\C-^\": history-search-forward\n",
            0x0fu8,
            0x1eu8,
        ),
        (
            "substring",
            "\"\\C-]\": history-substring-search-backward\n\"\\C-^\": history-substring-search-forward\n",
            0x1du8,
            0x1eu8,
        ),
    ] {
        for (direction, key) in [("backward", backward), ("forward", forward)] {
            for (lefts, mark, expected) in [(1u8, 4, "alphXa"), (4u8, 1, "aXlpha")] {
                for (with_search, label) in [(true, "search"), (false, "control")] {
                    let mut keys = b"alpha".to_vec();
                    keys.extend(std::iter::repeat_n([0x1b, b'[', b'D'], lefts as usize).flatten());
                    keys.push(0x00);
                    if with_search {
                        keys.extend_from_slice(b"\x1b0");
                        keys.push(key);
                    }
                    keys.extend_from_slice(b"\x18\x18X\r");
                    let bash =
                        run_bash_readline_with_inputrc_file_and_history(&keys, inputrc, &history);
                    let sushline =
                        run_sushline_harness_with_inputrc_and_history(&keys, inputrc, &history);
                    for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
                        let context = format!(
                            "{editor} family={family} direction={direction} mark={mark} {label} keys={keys:?}\n{output}"
                        );
                        assert_eq!(
                            accepted_line(output).as_deref(),
                            Some(expected),
                            "{context}"
                        );
                        assert_eq!(bell_count(output), 0, "{context}");
                    }
                }
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_exchange_with_unset_mark() {
    let history = ["Alpha aa old", "ALPHA bb mid", "alpha cc new"];
    for (label, keys, expected) in [
        ("empty", &b"\x18\x18X\r"[..], "X"),
        ("typed", &b"alpha\x18\x18X\r"[..], "Xalpha"),
        ("left1", &b"alpha\x1b[D\x18\x18X\r"[..], "Xalpha"),
        (
            "left4",
            &b"alpha\x1b[D\x1b[D\x1b[D\x1b[D\x18\x18X\r"[..],
            "Xalpha",
        ),
        ("ctrl_a", &b"alpha\x01\x18\x18X\r"[..], "Xalpha"),
        ("ctrl_e", &b"alpha\x05\x18\x18X\r"[..], "Xalpha"),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, "", &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, "", &history);
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            let context = format!("{editor} {label} keys={keys:?}\n{output}");
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{context}"
            );
            assert_eq!(bell_count(output), 0, "{context}");
        }
    }
}

#[test]
fn bash_and_sushline_ring_on_redundant_history_extreme_navigation() {
    let history = ["AAA", "BBB"];
    for (entries, keys, expected, bells) in [
        // beginning-of-history at the oldest entry rings once per invocation.
        (&history[..], &b"\x1b<\x1b<X\r"[..], "AAAX", 1),
        (&history[..], &b"\x10\x10\x1b<X\r"[..], "AAAX", 1),
        // The first move from the current line stays silent.
        (&history[..], &b"\x1b<X\r"[..], "AAAX", 0),
        // end-of-history at the end rings once, including an empty history.
        (&history[..], &b"\x1b>X\r"[..], "X", 1),
        (&history[..], &b"\x10\x10\x1b>\x1b>X\r"[..], "X", 1),
        (&[][..], &b"\x1b>X\r"[..], "X", 1),
        // A moving end and a beginning-then-end stay silent with entries.
        (&history[..], &b"\x10\x1b>X\r"[..], "X", 0),
        (&history[..], &b"\x1b<\x1b>X\r"[..], "X", 0),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, "", entries);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, "", entries);
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            let context = format!("{editor}: keys={keys:?} history={entries:?}: {output}");
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{context}"
            );
            assert_eq!(bell_count(output), bells, "{context}");
        }
    }
}

#[test]
fn bash_and_sushline_ring_on_redundant_previous_history() {
    let history = ["AAA", "BBB"];
    let single = ["AAA"];
    for (entries, keys, expected, bells) in [
        // Starting at the oldest entry rings once per invocation.
        (&history[..], &b"\x10\x10\x10X\r"[..], "AAAX", 1),
        (&history[..], &b"\x10\x10\x10\x10X\r"[..], "AAAX", 2),
        (&history[..], &b"\x10\x10\x1b2\x10X\r"[..], "AAAX", 1),
        (&history[..], &b"\x10\x10\x1b9\x10X\r"[..], "AAAX", 1),
        (&single[..], &b"\x10\x10X\r"[..], "AAAX", 1),
        (&single[..], &b"\x10\x1b2\x10X\r"[..], "AAAX", 1),
        // Reaching the oldest mid-command, a zero count, an empty history,
        // and a negative count that reverses direction stay silent.
        (&history[..], &b"\x10\x1b2\x10X\r"[..], "AAAX", 0),
        (&history[..], &b"\x1b2\x10X\r"[..], "AAAX", 0),
        (&history[..], &b"\x10\x10\x1b0\x10X\r"[..], "AAAX", 0),
        (&[][..], &b"\x10X\r"[..], "X", 0),
        (&history[..], &b"\x10\x10\x1b-\x31\x10X\r"[..], "BBBX", 0),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, "", entries);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, "", entries);
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            let context = format!("{editor}: keys={keys:?} history={entries:?}: {output}");
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{context}"
            );
            assert_eq!(bell_count(output), bells, "{context}");
        }
    }
}

#[test]
fn bash_and_sushline_fetch_history_counts_follow_the_cursor() {
    let fetch = r#""\C-o": fetch-history"#;
    let vi_fetch = r#""\C-o": vi-fetch-history"#;
    let five = ["one", "two", "three", "four", "five"];
    let empty: [&str; 0] = [];
    for (binding, entries, prefix, arg, suffix, expected) in [
        // From the end of the history, numbers are absolute.
        (fetch, &five[..], "", Some("1"), "X\r", "oneX"),
        (fetch, &five[..], "", Some("3"), "X\r", "threeX"),
        (fetch, &five[..], "", Some("5"), "X\r", "fiveX"),
        (fetch, &five[..], "", Some("6"), "X\r", "oneX"),
        (fetch, &five[..], "", Some("0"), "X\r", "oneX"),
        (fetch, &five[..], "", None, "X\r", "oneX"),
        (fetch, &five[..], "", Some("-1"), "X\r", "fiveX"),
        (fetch, &five[..], "", Some("-5"), "X\r", "oneX"),
        (fetch, &five[..], "", Some("-6"), "X\r", "oneX"),
        // Return to the draft and undo only the insertion at its beginning.
        (
            fetch,
            &five[..],
            "draft\x01X",
            Some("5"),
            "\x0e\x1f\r",
            "draft",
        ),
        // After one Ctrl-P the position bounds positive numbers and anchors
        // negative ones; the fetched entry becomes the current one.
        (fetch, &five[..], "\x10", Some("4"), "X\r", "fourX"),
        (fetch, &five[..], "\x10", Some("5"), "X\r", "oneX"),
        (fetch, &five[..], "\x10", Some("-1"), "\x10X\r", "threeX"),
        (fetch, &five[..], "\x10", None, "X\r", "oneX"),
        // After two Ctrl-P steps, negative counts step backward from four.
        (fetch, &five[..], "\x10\x10", Some("1"), "X\r", "oneX"),
        (fetch, &five[..], "\x10\x10", Some("2"), "X\r", "twoX"),
        (fetch, &five[..], "\x10\x10", Some("3"), "X\r", "threeX"),
        (fetch, &five[..], "\x10\x10", Some("4"), "X\r", "oneX"),
        (fetch, &five[..], "\x10\x10", Some("-1"), "X\r", "threeX"),
        (fetch, &five[..], "\x10\x10", Some("-2"), "\x10X\r", "oneX"),
        (fetch, &five[..], "\x10\x10", Some("-3"), "X\r", "oneX"),
        (fetch, &five[..], "\x10\x10", Some("-4"), "X\r", "oneX"),
        (fetch, &five[..], "\x10\x10", None, "X\r", "oneX"),
        (fetch, &five[..], "\x10\x10", Some("1"), "\x0eX\r", "twoX"),
        (
            fetch,
            &five[..],
            "\x10\x10\x10\x10",
            Some("-1"),
            "X\r",
            "oneX",
        ),
        (vi_fetch, &five[..], "", Some("-1"), "X\r", "fiveX"),
        (vi_fetch, &five[..], "\x10\x10", Some("-1"), "X\r", "threeX"),
        (fetch, &empty[..], "", Some("-1"), "X\r", "X"),
    ] {
        let mut keys = prefix.to_string();
        if let Some(arg) = arg {
            keys.push('\x1b');
            keys.push_str(arg);
        }
        keys.push('\x0f');
        keys.push_str(suffix);
        let keys = keys.as_bytes();
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, binding, entries);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, binding, entries);
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            let context = format!(
                "{editor}: prefix={prefix:?} arg={arg:?} suffix={suffix:?} history={entries:?}: {output}"
            );
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{context}"
            );
            assert_eq!(bell_count(output), 0, "{context}");
        }
    }
}

#[test]
fn bash_and_sushline_operate_and_get_next_signed_counts() {
    let inputrc = r#""\C-o": operate-and-get-next"#;
    let history = ["one", "two", "three", "four", "five"];
    let empty: [&str; 0] = [];
    for (entries, prefix, arg, first, second) in [
        (&history[..], "", "0", "", "one"),
        (&history[..], "\x10", "0", "five", "one"),
        (&history[..], "\x10\x10", "0", "four", "one"),
        (&history[..], "", "-1", "", ""),
        (&history[..], "", "-3", "", ""),
        (&history[..], "\x10", "-1", "five", ""),
        (&history[..], "\x10", "-5", "five", ""),
        (&history[..], "", "1", "", "one"),
        (&history[..], "", "2", "", "two"),
        (&history[..], "", "6", "", ""),
        (&empty[..], "", "0", "", ""),
        (&empty[..], "", "-1", "", ""),
    ] {
        let keys = format!("{prefix}\x1b{arg}\x0f\r\r");
        let keys = keys.as_bytes();
        let bash =
            run_bash_readline_two_reads_with_inputrc_file_and_history(keys, inputrc, entries);
        let sushline =
            run_sushline_harness_two_reads_with_inputrc_and_history(keys, inputrc, entries);
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            let context =
                format!("{editor}: prefix={prefix:?} arg={arg} history={entries:?}: {output}");
            assert_eq!(
                accepted_numbered_line(output, 1).as_deref(),
                Some(first),
                "{context}"
            );
            assert_eq!(
                accepted_numbered_line(output, 2).as_deref(),
                Some(second),
                "{context}"
            );
            assert_eq!(bell_count(output), 0, "{context}");
        }
    }
}

#[test]
fn bash_and_sushline_vi_fetch_history_out_of_range_counts_ring() {
    let inputrc = "set editing-mode vi\n";
    let history = ["one", "two", "three", "four", "five"];
    for (navigation, count, after_g, expected, bells) in [
        ("", "", "", "oneX", 0),
        ("", "1", "", "oneX", 0),
        ("", "2", "", "twoX", 0),
        ("", "5", "", "fiveX", 0),
        ("", "6", "", "X", 1),
        ("", "7", "", "X", 1),
        ("k", "4", "", "fourX", 0),
        ("k", "5", "", "fiveX", 1),
        ("k", "9", "", "fiveX", 1),
        ("kk", "3", "", "threeX", 0),
        ("kk", "4", "", "fourX", 1),
        ("kk", "4", "j", "fiveX", 1),
        ("kk", "4", "k", "threeX", 1),
        ("kkkk", "2", "", "twoX", 1),
    ] {
        let keys = format!("\x1b{navigation}{count}G{after_g}AX\r");
        let keys = keys.as_bytes();
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            let context = format!("{editor} navigation={navigation:?} count={count:?}: {output}");
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{context}"
            );
            assert_eq!(bell_count(output), bells, "{context}");
        }
    }

    // A typed line is not a history entry: an excessive count rings but
    // leaves that fresh line in place, unlike a line already owned by the
    // entry at the current history position.
    let fresh_keys = b"fresh\x1b6GAX\r";
    for (editor, output) in [
        (
            "bash",
            run_bash_readline_with_inputrc_file_and_history(fresh_keys, inputrc, &history),
        ),
        (
            "sushline",
            run_sushline_harness_with_inputrc_and_history(fresh_keys, inputrc, &history),
        ),
    ] {
        let context = format!("{editor} fresh line: {output}");
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("freshX"),
            "{context}"
        );
        assert_eq!(bell_count(&output), 1, "{context}");
    }
}

#[test]
fn bash_and_sushline_vi_fetch_history_empty_history_explicit_one_rings() {
    let inputrc = "set editing-mode vi\n";
    let empty: [&str; 0] = [];
    for (count, bells) in [("", 0), ("1", 1), ("2", 1)] {
        let keys = format!("\x1b{count}GAX\r");
        let keys = keys.as_bytes();
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &empty);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &empty);
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            let context = format!("{editor} count={count:?}: {output}");
            assert_eq!(accepted_line(output).as_deref(), Some("X"), "{context}");
            assert_eq!(bell_count(output), bells, "{context}");
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_pin_incremental_search_continuation_after_resize() {
    use portable_pty::CommandBuilder;

    // The resize is a stressor only: this pins that the pending query survives
    // and accepts the same match, not post-resize repaint or redraw bytes.
    let dir = tempfile::tempdir().expect("search resize tempdir");
    let history = ["needle alpha", "other beta"];
    let mut bash_command = CommandBuilder::new("bash");
    bash_command.env("HISTFILE", dir.path().join("history").as_os_str());
    bash_command.env("HISTSIZE", "100");
    bash_command.env("HISTFILESIZE", "100");
    let seed = history
        .iter()
        .map(|entry| format!("history -s {}", shell_single_quote(entry)))
        .collect::<Vec<_>>()
        .join("; ");
    bash_command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; unset HISTTIMEFORMAT HISTCONTROL HISTIGNORE; history -c; {seed}; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    let mut sushline_command = sushline_harness_command();
    sushline_command.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline_command.env("SUSHLINE_HISTORY", history.join("\n"));

    for (editor, command) in [("Bash", bash_command), ("Sushline", sushline_command)] {
        let output = run_pty_steps_then_resize_until(
            command,
            &[(READY_PROMPT, &b"\x12nee"[..])],
            dir.path(),
            pty_size(30, 100),
            PtyResizeAction {
                marker: "nee",
                size: pty_size(12, 20),
                post_resize_marker: None,
                after_keys: b"dle\r",
            },
            "SUSHLINE_ACCEPTED:",
        );
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("needle alpha"),
            "{editor}: resize dropped incremental search state\n{output:?}"
        );
        assert_eq!(
            bell_count(&output),
            0,
            "{editor}: unexpected bell\n{output:?}"
        );
    }
}

#[test]
fn bash_and_sushline_pin_history_size_on_seeded_history() {
    require_oracle_host();
    // A setting loaded after history exists is the case under test: three
    // seeds, a cap of two, and navigation back past the oldest surviving entry.
    let inputrc = "set history-size 2";
    let history = ["one", "two", "three"];
    let keys = b"\x10\x10\x10\r";
    let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);
    assert_eq!(
        accepted_line(&bash).as_deref(),
        Some("two"),
        "unexpected Bash accepted buffer: bash={bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_and_sushline_pin_bind_set_history_size_on_seeded_history() {
    require_oracle_host();
    // The shell runs `bind 'set history-size N'` after seeding three entries;
    // Sushline applies the same line through `Editor::bind_api()`. The first
    // case trims, so a third backward move stays at the oldest survivor; the
    // second does not trim, so a forward move returns to the newest entry.
    let history = ["one", "two", "three"];
    for (set, keys, expected) in [
        ("set history-size 2", &b"\x10\x10\x10\r"[..], "two"),
        ("set history-size 5", &b"\x10\x10\x0e\r"[..], "three"),
    ] {
        let bash = run_bash_readline_with_bindings_and_history(keys, set, &history);
        let sushline = run_sushline_harness_with_bind_lines_and_history(keys, set, &history);
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{set} {editor}: {output}"
            );
        }
    }
}

#[test]
fn bash_and_sushline_pin_history_size_reload_during_navigation() {
    require_oracle_host();
    // A cap above the seeded length trims nothing, so a reload in the middle
    // of backward navigation must leave the selected entry and edit intact.
    let inputrc = "set history-size 5";
    let history = ["one", "two", "three"];
    let keys = b"\x10\x18\x12\x10\r";
    let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);
    assert_eq!(
        accepted_line(&bash).as_deref(),
        Some("two"),
        "unexpected Bash accepted buffer: bash={bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_and_sushline_pin_history_size_reload_trim_during_navigation() {
    require_oracle_host();
    // Two backward moves select the third of four entries before a reload
    // trims the oldest two. The measured GNU outcomes distinguish an
    // unpositioned history from one translated onto the surviving entries.
    let initial = "set history-size 5";
    let history = ["one", "two", "three", "four"];
    for (label, reloaded, keys, expected) in [
        (
            "no_key",
            "set history-size 2",
            &b"\x10\x10\x18\x12\r"[..],
            "three",
        ),
        (
            "next",
            "set history-size 2",
            &b"\x10\x10\x18\x12\x0e\r"[..],
            "",
        ),
        (
            "previous",
            "set history-size 2",
            &b"\x10\x10\x18\x12\x10\r"[..],
            "four",
        ),
        (
            "no_trim_next",
            "set history-size 5",
            &b"\x10\x10\x18\x12\x0e\r"[..],
            "four",
        ),
        (
            "previous_then_next",
            "set history-size 2",
            &b"\x10\x10\x18\x12\x10\x0e\r"[..],
            "",
        ),
    ] {
        let bash =
            run_bash_readline_with_reloaded_inputrc_and_history(keys, initial, reloaded, &history);
        let sushline = run_sushline_harness_with_reloaded_inputrc_and_history(
            keys, initial, reloaded, &history,
        );
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            let context = format!("{label} {editor}: {output}");
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{context}"
            );
            assert_eq!(bell_count(output), 0, "{context}");
        }
    }
}

#[test]
fn sushline_history_size_reload_during_traversal_keeps_surviving_entries() {
    // The harness leaves auto_add_history off. Three Ctrl-P presses recall
    // `two`, then C-x C-r lowers the cap to three and trims `one` while the
    // read is active. The stored recalled index and any reversion records
    // must follow the surviving entries, so no unrelated line is rewritten.
    let seeded = ["one", "two", "three", "four"];
    let expected_history = b"two\nthree\nfour\n";
    for (label, initial, reloaded, keys, accepted) in [
        (
            "forward_then_accept_unsaved",
            "set history-size 5",
            "set history-size 3",
            &b"\x10\x10\x10\x18\x12\x0e\r"[..],
            "",
        ),
        (
            "revert_all_at_newline",
            "set revert-all-at-newline on\nset history-size 5",
            "set revert-all-at-newline on\nset history-size 3",
            &b"\x10\x10\x10\x18\x12\r"[..],
            "two",
        ),
    ] {
        let dir = tempfile::tempdir().expect("history projection tempdir");
        let history_path = dir.path().join("history");
        let output = run_sushline_harness_with_reloaded_inputrc_and_history_and_env(
            keys,
            initial,
            reloaded,
            &seeded,
            &[(
                "SUSHLINE_HISTORY_OUT",
                history_path.to_string_lossy().as_ref(),
            )],
        );
        let context = format!("{label}: {output}");
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some(accepted),
            "{context}"
        );
        let saved = fs::read(&history_path)
            .unwrap_or_else(|err| panic!("read saved history projection: {err}; {context}"));
        assert_eq!(saved.as_slice(), expected_history, "{context}");
    }
}

#[test]
fn bash_readline_and_sushline_reverse_search_typed_unsaved_line_first() {
    let history = ["abcabc", "mid", "xabc"];
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        ("first_bang", &b"abcabc\x01\x12abc!\r"[..], "abcabc", 1),
        ("first_enter", &b"abcabc\x01\x12abc\r"[..], "abcabc", 0),
        ("repeat_bang", &b"abcabc\x01\x12abc\x12!\r"[..], "xabc", 1),
        ("repeat_enter", &b"abcabc\x01\x12abc\x12\r"[..], "xabc", 0),
        // The recalled path from an empty buffer stays with history.
        ("empty_buffer", &b"\x12abc\r"[..], "xabc", 0),
    ]
    .into_iter()
    .map(|(desc, keys, expected, bells)| {
        BatchedHistoryCase::shared(desc, keys, expected, Some(bells))
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), "", &[], &history, &cases);
}

/// The unsaved-line match is point-aware and a repeat stays in that line
/// when an earlier occurrence remains. C-j terminates without executing so
/// a following `!` observes the point; only accepted lines and bells are
/// pinned, not redisplay bytes.
#[test]
fn bash_readline_and_sushline_reverse_search_typed_unsaved_line_point_and_repeat() {
    // Deficiency 1: the initial unsaved offset is the last occurrence
    // starting at or before the search point (GNU probe a647c344).
    let history = ["abcabc", "mid", "xabc"];
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        ("point0", &b"abcabc\x01\x12abc\x0a!\r"[..], "!abcabc", 0),
        ("point1", &b"abcabc\x01\x06\x12abc\x0a!\r"[..], "!abcabc", 0),
        (
            "point2",
            &b"abcabc\x01\x06\x06\x12abc\x0a!\r"[..],
            "!abcabc",
            0,
        ),
        (
            "point3",
            &b"abcabc\x01\x06\x06\x06\x12abc\x0a!\r"[..],
            "abc!abc",
            0,
        ),
        (
            "point6",
            &b"abcabc\x01\x06\x06\x06\x06\x06\x06\x12abc\x0a!\r"[..],
            "abc!abc",
            0,
        ),
        // A repeat from point 0 has no earlier in-line occurrence, so it
        // steps to history (the measured C-a point-0 repeat still holds).
        (
            "repeat_from_point0_to_history",
            &b"abcabc\x01\x12abc\x12\x0a!\r"[..],
            "x!abc",
            0,
        ),
    ]
    .into_iter()
    .map(|(desc, keys, expected, bells)| {
        BatchedHistoryCase::shared(desc, keys, expected, Some(bells))
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), "", &[], &history, &cases);

    // Deficiency 2: a repeat from an unsaved-line match first looks for
    // another occurrence in that same line (GNU probe f33b34c3).
    for (history, desc, keys, expected, bells) in [
        (
            &["mid"][..],
            "repeat_stays_single",
            &b"abcabc\x12abc\x12\x0a!\r"[..],
            "!abcabc",
            0,
        ),
        (
            &["xabc", "mid"][..],
            "repeat_stays_over_history",
            &b"abcabc\x12abc\x12\x0a!\r"[..],
            "!abcabc",
            0,
        ),
    ] {
        let bash = run_bash_readline_with_bindings_and_history(keys, "", history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, "", history);
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            let context = format!("{desc}: {editor}: {output}");
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{context}"
            );
            assert_eq!(bell_count(output), bells, "{context}");
        }
    }
}

/// A reverse scan cannot start before point 0 of `xabc`, so the only match in
/// the unsaved line is not searchable. GNU then accepts a matching history
/// entry, or keeps the typed line and rings once per failing query byte when
/// no entry matches. C-j plus `!` observes the accepted point without a bell.
#[test]
fn bash_readline_and_sushline_reverse_search_skips_unsaved_line_when_match_follows_point() {
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let shared_history = ["abcabc", "mid", "zzabczz"];
    let cases = [
        ("history_match", &b"xabc\x01\x12abc\r"[..], "zzabczz", 0),
        (
            "history_match_point",
            &b"xabc\x01\x12abc\x0a!\r"[..],
            "zz!abczz",
            0,
        ),
    ]
    .into_iter()
    .map(|(desc, keys, expected, bells)| {
        BatchedHistoryCase::shared(desc, keys, expected, Some(bells))
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), "", &[], &shared_history, &cases);

    let history = ["mid"];
    let keys = b"xabc\x01\x12abc\r";
    let bash = run_bash_readline_with_bindings_and_history(keys, "", &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, "", &history);
    for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
        let context = format!("no_history_match: {editor}: {output}");
        assert_eq!(accepted_line(output).as_deref(), Some("xabc"), "{context}");
        assert_eq!(bell_count(output), 3, "{context}");
    }
}

/// GNU falls back to an unsaved current line when forward search starts at the
/// end of history: the first occurrence at or after the point wins. C-a plus
/// C-f sets the point, C-t starts the search, and `!` extends the query and
/// rings once when that query had a match. C-j instead terminates before `!`,
/// so the accepted line observes the match point.
#[test]
fn bash_readline_and_sushline_forward_search_typed_unsaved_line_first() {
    let history = ["abcabc", "mid", "xabc"];
    let inputrc = r#""\C-t": forward-search-history"#;
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        ("point0", &b"abcabc\x01\x14abc!\r"[..], "abcabc", 1),
        ("point1", &b"abcabc\x01\x06\x14abc!\r"[..], "abcabc", 1),
        (
            "point3",
            &b"abcabc\x01\x06\x06\x06\x14abc!\r"[..],
            "abcabc",
            1,
        ),
        (
            "point4_no_match",
            &b"abcabc\x01\x06\x06\x06\x06\x14abc!\r"[..],
            "abcabc",
            4,
        ),
        ("query_a_point0", &b"abcabc\x01\x14a!\r"[..], "abcabc", 1),
        ("point0_cj", &b"abcabc\x01\x14abc\x0a!\r"[..], "!abcabc", 0),
        (
            "point1_cj",
            &b"abcabc\x01\x06\x14abc\x0a!\r"[..],
            "abc!abc",
            0,
        ),
        (
            "point3_cj",
            &b"abcabc\x01\x06\x06\x06\x14abc\x0a!\r"[..],
            "abc!abc",
            0,
        ),
    ]
    .into_iter()
    .map(|(desc, keys, expected, bells)| {
        BatchedHistoryCase::shared(desc, keys, expected, Some(bells))
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), inputrc, &[], &history, &cases);
}

/// A repeat first takes the next occurrence in the unsaved line; exhausting
/// those occurrences rings once. When the first search found no occurrence at
/// or after the point, each failed forward repeat rings twice. The measured
/// start points 4/5/6 have no later `abc`, so their first search rings four
/// times (once per query byte) and one repeat rings six times.
#[test]
fn bash_readline_and_sushline_forward_search_typed_unsaved_line_repeat() {
    let history = ["abcabc", "mid", "xabc"];
    let inputrc = r#""\C-t": forward-search-history"#;
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        ("next_occurrence", &b"abcabc\x01\x14abc\x14!\r"[..], 1),
        ("in_line_exhausted", &b"abcabc\x01\x14abc\x14\x14!\r"[..], 2),
        ("a_next_occurrence", &b"abcabc\x01\x14a\x14!\r"[..], 1),
        (
            "no_match_point4",
            &b"abcabc\x01\x06\x06\x06\x06\x14abc\x14!\r"[..],
            6,
        ),
        (
            "no_match_point5",
            &b"abcabc\x01\x06\x06\x06\x06\x06\x14abc\x14!\r"[..],
            6,
        ),
        (
            "no_match_point6",
            &b"abcabc\x01\x06\x06\x06\x06\x06\x06\x14abc\x14!\r"[..],
            6,
        ),
        (
            "no_match_query_a_point4",
            &b"abcabc\x01\x06\x06\x06\x06\x14a\x14!\r"[..],
            4,
        ),
    ]
    .into_iter()
    .map(|(desc, keys, bells)| BatchedHistoryCase::shared(desc, keys, "abcabc", Some(bells)))
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), inputrc, &[], &history, &cases);
}

/// A direction switch from an unsaved-line match keeps that occurrence: GNU
/// does not advance in-line nor step into history, staying silent. With
/// history `ZZZabcZZZ`, `mid`, `abcabcabc` and `C-t` bound to
/// forward-search-history, typing `abcabcabc` then `C-a`, `C-r`, `abc`,
/// `C-t` stays at the reverse match (0 from point 0, 3 from point 3). `C-j`
/// plus `!` observes the point without a bell; extending the query with `!`
/// instead fails once. Points and bells are the measured Bash 5.3 values.
#[test]
fn bash_readline_and_sushline_search_direction_switch_keeps_unsaved_match() {
    let history = ["ZZZabcZZZ", "mid", "abcabcabc"];
    let inputrc = r#""\C-t": forward-search-history"#;
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        (
            "point0",
            &b"abcabcabc\x01\x12abc\x14\x0a!\r"[..],
            "!abcabcabc",
            0,
        ),
        (
            "point3",
            &b"abcabcabc\x01\x06\x06\x06\x12abc\x14\x0a!\r"[..],
            "abc!abcabc",
            0,
        ),
        (
            "point0_query_bang",
            &b"abcabcabc\x01\x12abc\x14!\r"[..],
            "abcabcabc",
            1,
        ),
        (
            "point3_query_bang",
            &b"abcabcabc\x01\x06\x06\x06\x12abc\x14!\r"[..],
            "abcabcabc",
            1,
        ),
    ]
    .into_iter()
    .map(|(desc, keys, expected, bells)| {
        BatchedHistoryCase::shared(desc, keys, expected, Some(bells))
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), inputrc, &[], &history, &cases);
}
