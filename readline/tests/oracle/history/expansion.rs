use super::*;

#[test]
fn bash_readline_and_sushline_expand_same_history_words_and_modifiers() {
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let history = ["echo /tmp/foo.txt alpha beta"];

    for (typed, expected) in [
        ("!!:0", "echo"),
        ("!!:^", "/tmp/foo.txt"),
        ("!!:$", "beta"),
        ("!!:*", "/tmp/foo.txt alpha beta"),
        ("!*", "/tmp/foo.txt alpha beta"),
        ("!!:1-2", "/tmp/foo.txt alpha"),
        ("!!:1-", "/tmp/foo.txt alpha"),
        // The designator ends where its grammar ends; the text that
        // follows it is literal, as GNU leaves it.
        ("!!:1/2", "/tmp/foo.txt/2"),
        ("!!:1.txt", "/tmp/foo.txt.txt"),
        ("!!:1,", "/tmp/foo.txt,"),
        ("!!:1]", "/tmp/foo.txt]"),
        ("!!:1=", "/tmp/foo.txt="),
        ("!!:1h", "/tmp/foo.txth"),
        ("!!:1:h", "/tmp"),
        ("!!:1:t", "foo.txt"),
        ("!!:1:r", "/tmp/foo"),
        ("!!:1:e", ".txt"),
        ("!!:q", "'echo /tmp/foo.txt alpha beta'"),
        ("!!:x", "'echo' '/tmp/foo.txt' 'alpha' 'beta'"),
        ("!!:gx", "'echo' '/tmp/foo.txt' 'alpha' 'beta'"),
        ("!!:gq", "'echo /tmp/foo.txt alpha beta'"),
        ("!!:Gx", "'echo' '/tmp/foo.txt' 'alpha' 'beta'"),
        ("!!:ax", "'echo' '/tmp/foo.txt' 'alpha' 'beta'"),
        ("!!:gx:q", "'echo /tmp/foo.txt alpha beta'"),
        ("!!:gx:s/o/O/", "'echO' '/tmp/fOO.txt' 'alpha' 'beta'"),
        ("!!:Gh:s/o/O/:s/O/Q/", "echQ /tmp"),
        (
            "!!:Gx:s/o/O/:s/O/Q/",
            "'echQ' '/tmp/fQo.txt' 'alpha' 'beta'",
        ),
        ("!!:Gx:s/o/x/:&", "'echx' '/tmp/fxx.txt' 'alpha' 'beta'"),
        (
            "!!:gx:s/o/O/:s/O/Q/",
            "'echQ' '/tmp/fOO.txt' 'alpha' 'beta'",
        ),
        ("!!:gh:s/o/O/:s/O/Q/", "echQ /tmp"),
        ("!!:1:q", "'/tmp/foo.txt'"),
        ("!!:1:x", "'/tmp/foo.txt'"),
        ("!?foo?:%", "/tmp/foo.txt"),
        ("!?foo?:%:r", "/tmp/foo"),
        ("!!:s/alpha/ALPHA/", "echo /tmp/foo.txt ALPHA beta"),
        ("!!:gs/o/O/", "echO /tmp/fOO.txt alpha beta"),
        ("!!:s/o/O/:&", "echO /tmp/fOo.txt alpha beta"),
        ("!!:s/o/O/:g&", "echO /tmp/fOO.txt alpha beta"),
        ("!!:Gs/o/O/", "echO /tmp/fOo.txt alpha beta"),
        ("!!:s/o/O/:G&", "echO /tmp/fOo.txt alpha beta"),
        // GNU keeps `g`/`a` one-shot and `G` sticky for the rest of an
        // event; when both are pending the global substitution wins once.
        ("!!:Gs/o/O/:s/O/Q/", "echQ /tmp/fQo.txt alpha beta"),
        ("!!:Gs/o/x/:&", "echx /tmp/fxx.txt alpha beta"),
        (
            "!!:s/o/x/ !!:G&:s/x/Q/",
            "echx /tmp/foo.txt alpha beta echQ /tmp/fQo.txt alpha beta",
        ),
        ("!!:s/o/x/:gx:&", "'echx' '/tmp/fxx.txt' 'alpha' 'beta'"),
        ("!!:s/o/x/:ax:&", "'echx' '/tmp/fxx.txt' 'alpha' 'beta'"),
        ("!!:as/o/O/:s/O/Q/", "echQ /tmp/fOO.txt alpha beta"),
        (
            "!!:gx:Gs/o/O/:s/O/Q/",
            "'echQ' '/tmp/fQO.txt' 'alpha' 'beta'",
        ),
        (
            "!!:gx:Gx:s/o/O/:s/O/Q/",
            "'echQ' '/tmp/fQO.txt' 'alpha' 'beta'",
        ),
        (
            "!!:Gx:gx:s/o/O/:s/O/Q/",
            "'echQ' '/tmp/fQO.txt' 'alpha' 'beta'",
        ),
        ("!!:gs/o/O/:s/O/Q/", "echQ /tmp/fOO.txt alpha beta"),
        ("!!:s/\\//_/", "echo _tmp/foo.txt alpha beta"),
        ("!!:gs#/#_#", "echo _tmp_foo.txt alpha beta"),
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_history_expand(typed, &history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);

        assert_eq!(bash, expected, "{typed}");
        assert_eq!(
            accepted_line(&sushline),
            Some(expected.to_string()),
            "{typed}: {sushline}"
        );
    }
}

/// GNU 8.3 changed arithmetic-expansion word tokenization. These paired
/// fixtures pin only the measured designator results for their histories.
#[test]
fn bash_readline_and_sushline_select_arithmetic_expansion_words() {
    if !super::super::host_readline::host_carries(super::super::host_readline::MEASURED_RELEASE) {
        eprintln!("Arithmetic-expansion tokenization was measured on Readline 8.3");
        return;
    }
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    for (history, typed, expected) in [
        (&["printf $((1+2)) tail"][..], "!!:1", "$((1+2))"),
        (&["printf $((1+2)) tail"][..], "!!:2", "tail"),
        (&["echo a$((1+2))b tail"][..], "!!:1", "a$((1+2))b"),
        (&["echo a$((1+2))b tail"][..], "!!:2", "tail"),
        (&["echo $(((1+2))) tail"][..], "!!:1", "$(((1+2)))"),
        (&["echo $(((1+2))) tail"][..], "!!:2", "tail"),
        (
            &["echo $((1+2)) \"quoted tail\""][..],
            "!!:2",
            "\"quoted tail\"",
        ),
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_history_expand(typed, history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, history);

        assert_eq!(bash, expected, "{typed}");
        assert_eq!(
            accepted_line(&sushline),
            Some(expected.to_string()),
            "{typed}: {sushline}"
        );
    }
}

/// GNU `history -p` accepts `p` after the measured `g`, `G` and `a`
/// prefixes. Sushline's library exposes the same expanded text and print-only
/// status; this fixture does not claim prompt-line replacement for `:p`.
#[test]
fn bash_history_and_sushline_accept_print_modifier_after_prefixes() {
    let history = ["echo /tmp/foo.txt alpha beta"];
    let mut sushline_history = History::new();
    sushline_history.push(history[0]);
    let policy = HistoryExpansionPolicy::default();
    for typed in ["!!:gp", "!!:Gp", "!!:ap", "!!:p"] {
        let gnu = run_bash_history_expand(typed, &history);
        let expanded = expand_history(
            typed.as_bytes(),
            &sushline_history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap();
        assert_eq!(String::from_utf8(expanded).unwrap(), gnu, "{typed}");
        let with_status = expand_history_with_status(
            typed.as_bytes(),
            &sushline_history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap();
        assert_eq!(
            with_status.status,
            HistoryExpansionStatus::PrintOnly,
            "{typed}"
        );
    }
    for typed in ["!!:gu", "!!:g"] {
        run_bash_history_expand_failure(typed, &history);
        assert!(
            expand_history(
                typed.as_bytes(),
                &sushline_history,
                HistoryChars::parse("!^#"),
                &policy,
                |_| false,
            )
            .is_err(),
            "{typed}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_expand_bare_percent_and_short_suffixes() {
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let history = ["alpha beta", "gamma delta"];

    for (typed, expected) in [
        ("!%", ""),
        ("!%:h", ""),
        ("!%:q", "''"),
        ("!?alpha? !%", "alpha beta alpha"),
        ("!?alpha? !%:h", "alpha beta alpha"),
        ("!%$", "$"),
        ("!%*", "*"),
        ("!%^", "^"),
        ("!%-1", "-1"),
        ("!$*", "delta*"),
        ("!$^", "delta^"),
        ("!*$", "delta$"),
        ("!*%", "delta%"),
        ("!^*$", "delta$"),
        ("!!$", "delta"),
        ("!!*", "delta"),
        ("!%:h", ""),
        ("!$:h", "delta"),
        ("!?alpha? !%*", "alpha beta alpha*"),
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_history_expand(typed, &history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);

        assert_eq!(bash, expected, "{typed}");
        assert_eq!(
            accepted_line(&sushline),
            Some(expected.to_string()),
            "{typed}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_expand_caret_ranges() {
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    for (entry, cases, failures) in [
        (
            "cmd a b c d",
            vec![
                ("!^-", "a b c"),
                ("!^-1", "a"),
                ("!^-2", "a b"),
                ("!^-3", "a b c"),
                ("!^-4", "a b c d"),
                ("!^-2$", "a b$"),
                ("!^-$", "a b c d"),
                ("!^-^", "a"),
                ("!^-^^", "a^"),
                ("!^-^aa", "aaa"),
                ("!^-x", "a b cx"),
                ("!^", "a"),
                ("!^*", "a b c d"),
                ("!^*$", "a b c d$"),
            ],
            vec!["!^-0"],
        ),
        (
            "gamma delta",
            vec![("!^-", ""), ("!^-$", "delta"), ("!^-1", "delta")],
            vec!["!^-2"],
        ),
        (
            "cmd a b c d",
            vec![
                ("!:^-", "a b c"),
                ("!:^-1", "a"),
                ("!:^-2", "a b"),
                ("!:^-4", "a b c d"),
                ("!:^-$", "a b c d"),
                ("!:^-^", "a"),
                ("!:^-^^", "a^"),
                ("!:^-x", "a b cx"),
                ("!:^-*", "a b c*"),
                ("!:^-$x", "a b c dx"),
            ],
            vec!["!:^-5"],
        ),
        (
            "gamma delta",
            vec![("!:^-", ""), ("!:^-1", "delta"), ("!:^-$", "delta")],
            vec!["!:^-2"],
        ),
    ] {
        let history = [entry];
        for (typed, expected) in cases {
            let keys = format!("{typed}\x18\x01\r");
            let bash = run_bash_history_expand(typed, &history);
            let sushline =
                run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);
            assert_eq!(bash, expected, "{entry}: {typed}");
            assert_eq!(
                accepted_line(&sushline),
                Some(expected.to_string()),
                "{entry}: {typed}: {sushline}"
            );
        }
        // Interactive failure hooks differ; use history -p's status and error.
        for typed in failures {
            let (stdout, stderr) = run_bash_history_expand_failure(typed, &history);
            assert!(stdout.is_empty(), "{entry}: {typed}: {stdout}");
            assert!(
                stderr.contains(&format!("{typed}: history expansion failed")),
                "{entry}: {typed}: {stderr}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_select_default_policy_word_designators() {
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    for (entry, cases) in [
        (
            r#"echo "a b" c"#,
            vec![
                ("!!:1", r#""a b""#),
                ("!!:2", "c"),
                ("!!:$", "c"),
                ("!!:*", r#""a b" c"#),
                ("!!:1-2", r#""a b" c"#),
            ],
        ),
        (
            "echo 'a b' c",
            vec![
                ("!!:1", "'a b'"),
                ("!!:2", "c"),
                ("!!:$", "c"),
                ("!!:*", "'a b' c"),
            ],
        ),
        (
            r"echo a\ b c",
            vec![
                ("!!:1", r"a\ b"),
                ("!!:2", "c"),
                ("!!:$", "c"),
                ("!!:*", r"a\ b c"),
            ],
        ),
        (
            "echo a|b c",
            vec![
                ("!!:1", "a"),
                ("!!:2", "|"),
                ("!!:$", "c"),
                ("!!:*", "a | b c"),
                ("!!:1-2", "a |"),
            ],
        ),
        (
            r"echo a\;b c",
            vec![("!!:1", r"a\;b"), ("!!:2", "c"), ("!!:$", "c")],
        ),
    ] {
        let history = [entry];
        for (typed, expected) in cases {
            let keys = format!("{typed}\x18\x01\r");
            let bash = run_bash_history_expand(typed, &history);
            let sushline =
                run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);
            assert_eq!(bash, expected, "{entry}: {typed}");
            assert_eq!(
                accepted_line(&sushline),
                Some(expected.to_string()),
                "{entry}: {typed}: {sushline}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_expand_prefixed_paths_with_punctuation() {
    // GNU scans a `!string` prefix until a delimiter, so dots and slashes
    // belong to the event; a dash terminates it with `-` applying the
    // all-but-last-word range.
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let history = [
        "foo wrong",
        "foo.bar correct",
        "./tool local",
        "/usr/bin/tool absolute",
        "foo/bar slash",
    ];

    for (typed, expected) in [
        ("!foo.bar", "foo.bar correct"),
        ("!./tool", "./tool local"),
        ("!/usr/bin/tool", "/usr/bin/tool absolute"),
        ("!foo/bar", "foo/bar slash"),
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_history_expand(typed, &history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);

        assert_eq!(bash, expected, "{typed}");
        assert_eq!(
            accepted_line(&sushline),
            Some(expected.to_string()),
            "{typed}: {sushline}"
        );
    }

    let keys = b"!foo-bar\x18\x01\r";
    let bash = run_bash_history_expand("!foo-bar", &["foo wrong"]);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &["foo wrong"]);

    assert_eq!(bash, "foobar", "{bash}");
    assert_eq!(
        accepted_line(&sushline),
        Some("foobar".to_string()),
        "{sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_expand_event_prefix_and_omitted_needle() {
    // GNU ends a `!string` prefix on shell metacharacters, and without a
    // closing `?` it scans the needle to the end of the line. The real-prompt
    // path covers both because `history -p` scans `;` into the prefix.
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    for (history, typed, expected) in [
        (&["foo wrong"][..], "!foo;bar", "foo wrong;bar"),
        (&["foo wrong"][..], "!foo&bar", "foo wrong&bar"),
        (&["foo wrong"][..], "!foo|bar", "foo wrong|bar"),
        (&["foo wrong"][..], "!foo<in", "foo wrong<in"),
        (&["foo wrong"][..], "!foo>out", "foo wrong>out"),
        (&["foo wrong"][..], "!foo(bar", "foo wrong(bar"),
        (&["foo wrong"][..], "!foo)bar", "foo wrong)bar"),
        (
            &["alpha beta", "gamma delta here", "/usr/local/bin/tool arg"][..],
            "!?delta here",
            "gamma delta here",
        ),
        (
            &["alpha beta", "gamma delta here", "/usr/local/bin/tool arg"][..],
            "!?delta? here",
            "gamma delta here here",
        ),
        (
            &["alpha beta", "gamma delta here", "/usr/local/bin/tool arg"][..],
            "!?delta:p",
            "!?delta:p",
        ),
        (
            &["alpha beta", "gamma delta here", "/usr/local/bin/tool arg"][..],
            "!?arg1 qux",
            "!?arg1 qux",
        ),
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_prompt_with_history(keys.as_bytes(), inputrc, history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, history);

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
    }
}

#[test]
fn bash_readline_and_sushline_expand_same_history_edge_cases() {
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let history = [
        "echo zero one two three",
        "printf /a/b/c.txt alpha alpha beta",
        "grep needle middle needle-last tail",
    ];

    for typed in [
        "!!",
        "!!$",
        "!!^",
        "!!*",
        "!!-2",
        "!!2",
        "!!0",
        r"\!!",
        "foo=!!",
        "\"!!\"",
        "!-1",
        "!1",
        "!echo",
        "!!:2*",
        "!!:2-$",
        "!!:-2",
        "!!:2-",
        "!!:0-2",
        "!!:1:q",
        "!!:2*:q",
        "!!:2*:x",
        "!?needle?:%",
        "!?needle?:%:q",
        "!?needle middle?",
        "!?needle middle?:%",
        "!?needle? !??:%",
        "!printf:s/alpha/ALPHA",
        "!printf:gs/alpha/ALPHA",
        "!printf:s/alpha/&+&/",
        "!printf:s/alpha",
        "!printf:as/alpha/ALPHA/",
        "!printf:s/alpha/ALPHA/:a&",
        "!printf:s/alpha/ALPHA/:as/beta/BETA/",
        "!printf:s#/#_#",
        "!printf:s/\\//_/",
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_history_expand(typed, &history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);

        assert_eq!(
            accepted_line(&sushline),
            Some(bash.clone()),
            "{typed}: bash={bash:?}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_reject_same_history_substitution_failures() {
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let history = ["printf /a/b/c.txt alpha alpha beta"];

    for typed in [
        "!printf:s/missing/MISSING/",
        "!printf:gs/missing/MISSING/",
        "!printf:Gs/missing/MISSING/",
        "!printf:&",
        "^missing^MISSING^",
        "^^MISSING^",
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash =
            run_bash_readline_with_inputrc_file_and_history(keys.as_bytes(), inputrc, &history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{typed}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_do_not_quick_substitute_from_history_expand_line() {
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let history = ["echo alpha alpha"];
    let keys = b"^alpha^ALPHA^\x18\x01\r^^BETA^\x18\x01\r";
    let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_two_reads_with_inputrc_and_history(keys, inputrc, &history);

    assert_eq!(
        accepted_numbered_line(&sushline, 1),
        accepted_numbered_line(&bash, 1),
        "first read\nbash={bash}\nsushline={sushline}"
    );
    assert_eq!(
        accepted_numbered_line(&sushline, 2),
        accepted_numbered_line(&bash, 2),
        "second read\nbash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_apply_same_history_quote_inhibit_policy() {
    // Bash 5.3's Readline prompt path leaves this single-quoted `!!`
    // unchanged; direct GNU History 8.3 library expansion is measured
    // separately. The unknown variable is ignored on both sides. The
    // real-prompt path is required: `read -e` under `-c` never expands.
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let history = ["echo alpha"];
    let keys = b"'!!'\x18\x01\r";
    let bash = run_bash_prompt_with_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);

    assert_eq!(accepted_line(&bash), Some("'!!'".to_string()), "{bash}");
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_expand_quoted_search_designators() {
    // The Bash prompt harness appends its own command to history, so a bare
    // `!!` would name different events in the two editors. A unique search
    // designator selects the seeded entry unambiguously on both sides.
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let history = ["echo UNIQUEMARKER alpha"];
    let expanded = "echo UNIQUEMARKER alpha";
    for (typed, expected) in [
        ("\"!?UNIQUEMARKER?\"", format!("\"{expanded}\"")),
        ("echo \"!?UNIQUEMARKER?\"", format!("echo \"{expanded}\"")),
        ("echo 'a'!?UNIQUEMARKER?", format!("echo 'a'{expanded}")),
        (
            "echo a\"!?UNIQUEMARKER?\"b",
            format!("echo a\"{expanded}\"b"),
        ),
        ("\"!?UNIQUEMARKER?\":q", format!("\"{expanded}\":q")),
        (
            "'!?UNIQUEMARKER?' !?UNIQUEMARKER?",
            format!("'!?UNIQUEMARKER?' {expanded}"),
        ),
        (
            "echo \\!?UNIQUEMARKER?",
            "echo \\!?UNIQUEMARKER?".to_string(),
        ),
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_prompt_with_history(keys.as_bytes(), inputrc, &history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected.as_str()),
            "{typed}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected.as_str()),
            "{typed}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_terminate_bare_history_designators_at_active_quote() {
    // These rows are measured with this fixture's two-entry history; the
    // search and single-quote rows are controls from the adjacent fixtures.
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let history = ["UNIQUEMARKER alpha", "BRACKETMATCH beta"];
    for (typed, expected) in [
        ("echo \"!UNIQUEMARKER\"", "echo \"UNIQUEMARKER alpha\""),
        ("echo a\"!UNIQUEMARKER\"b", "echo a\"UNIQUEMARKER alpha\"b"),
        (
            "echo [!BRACKETMATCH ] \"!UNIQUEMARKER\"",
            "echo [BRACKETMATCH beta ] \"UNIQUEMARKER alpha\"",
        ),
        ("echo !UNIQUEMARKER", "echo UNIQUEMARKER alpha"),
        ("echo \"!?UNIQUEMARKER?\"", "echo \"UNIQUEMARKER alpha\""),
        ("echo '!UNIQUEMARKER'", "echo '!UNIQUEMARKER'"),
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_prompt_with_history(keys.as_bytes(), inputrc, &history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "{typed}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "{typed}: {sushline}"
        );
    }
}

/// Bash's shell prompt suppresses a lone history designator after any
/// immediately preceding backslash, including an even-length run. An even run
/// becomes expandable again when another separated ordinary event drives the
/// expansion pass. These rows pin that behavior for the measured forms; the
/// pure History library keeps its own escape policy.
#[test]
fn bash_readline_and_sushline_inhibit_history_expansion_after_backslash_runs() {
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let setup = r#"p=RDP; IFS= read -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#;
    let history = [
        "UNIQUEMARKER alpha",
        "BRACKETMATCH beta",
        "FIND: suffix",
        setup,
    ];
    let setup_s_a_b = setup.replace("read", "rebd");
    let setup_s_a_bc = setup.replace("read", "rebcd");
    for (typed, expected) in [
        (r#"echo \!UNIQUEMARKER"#, r#"echo \!UNIQUEMARKER"#),
        (r#"echo \!!"#, r#"echo \!!"#),
        (r#"echo "\\!UNIQUEMARKER""#, r#"echo "\\!UNIQUEMARKER""#),
        (r#"echo \\!UNIQUEMARKER"#, r#"echo \\!UNIQUEMARKER"#),
        (r#"echo \\\\!UNIQUEMARKER"#, r#"echo \\\\!UNIQUEMARKER"#),
        (r#"echo \\\!UNIQUEMARKER"#, r#"echo \\\!UNIQUEMARKER"#),
        (r#"echo "\\!!""#, r#"echo "\\!!""#),
        (r#"echo a\\!b!UNIQUEMARKER"#, r#"echo a\\!b!UNIQUEMARKER"#),
        (r#"echo \\!! "!""#, r#"echo \\!! "!""#),
        (r#"echo \\!! "a!""#, r#"echo \\!! "a!""#),
        (r#"echo !:"#, r#"echo !:"#),
        (r#"echo \\!UNIQUEMARKER !:"#, r#"echo \\!UNIQUEMARKER !:"#),
        (
            r#"echo \\!UNIQUEMARKER !:0"#,
            r#"echo \\UNIQUEMARKER alpha p=RDP"#,
        ),
        (
            r#"echo \\!UNIQUEMARKER !BRACKETMATCH"#,
            r#"echo \\UNIQUEMARKER alpha BRACKETMATCH beta"#,
        ),
        (r#"echo \\!UNIQUEMARKER !"#, r#"echo \\!UNIQUEMARKER !"#),
        (r#"echo \\!UNIQUEMARKER ! "#, r#"echo \\!UNIQUEMARKER ! "#),
        (r#"echo \\!! !!"#, r#"echo \\{setup} {setup}"#),
        (r#"echo !!:"#, r#"echo !!:"#),
        (r#"echo !UNIQUEMARKER:"#, r#"echo !UNIQUEMARKER:"#),
        (r#"echo !$:"#, r#"echo !$:"#),
        (r#"echo !$:0"#, r#"echo !$:0"#),
        (r#"echo !$:gs/l/L/"#, r#"echo "$Line""#),
        (r#"echo !$:as/l/L/"#, r#"echo "$Line""#),
        (r#"echo !$:s/l/L/"#, r#"echo "$Line""#),
        (r#"echo !!\:"#, r#"echo {setup}\:"#),
        (r#"echo !!\:s/a/x:"#, r#"echo {setup}\:s/a/x:"#),
        (r#"echo !!\!x:"#, r#"echo {setup}\!x:"#),
        (r#"echo !!\!:0:"#, r#"echo {setup}\!:0:"#),
        (r#"echo !!:h\!:"#, r#"echo {setup}\!:"#),
        (r#"echo !!\\a:"#, r#"echo {setup}\\a:"#),
        (r#"echo !!\\!UNIQUEMARKER:"#, r#"echo !!\\!UNIQUEMARKER:"#),
        (r#"echo !!\\!BRACKETMATCH:"#, r#"echo !!\\!BRACKETMATCH:"#),
        (
            r#"echo !!\\!UNIQUEMARKER:0:"#,
            r#"echo !!\\!UNIQUEMARKER:0:"#,
        ),
        (
            r#"echo !!\\\\!UNIQUEMARKER:"#,
            r#"echo !!\\\\!UNIQUEMARKER:"#,
        ),
        (r#"echo !!\\!=:"#, r#"echo {setup}\\!=:"#),
        (r#"echo !!\\!(:"#, r#"echo {setup}\\!(:"#),
        (r#"echo !!\\!;:"#, r#"echo {setup}\\!;:"#),
        (r#"echo !!\\!&:"#, r#"echo {setup}\\!&:"#),
        (r#"echo !!\\!|:"#, r#"echo {setup}\\!|:"#),
        (r#"echo !!\\!>:"#, r#"echo {setup}\\!>:"#),
        (r#"echo !!\\!):"#, r#"echo {setup}\\!):"#),
        (r#"echo !!\\:"#, r#"echo {setup}\\:"#),
        (r#"echo !!::"#, r#"echo !!::"#),
        (r#"echo !!:0"#, r#"echo p=RDP"#),
        (r#"echo !UNIQUEMARKER:0"#, r#"echo UNIQUEMARKER"#),
        (r#"echo !: !UNIQUEMARKER"#, r#"echo !: !UNIQUEMARKER"#),
        (r#"echo !: !!"#, r#"echo !: !!"#),
        (r#"echo !: !:0"#, r#"echo !: !:0"#),
        (r#"echo !: !BRACKETMATCH"#, r#"echo !: !BRACKETMATCH"#),
        (r#"echo !: !?UNIQUEMARKER?"#, r#"echo !: !?UNIQUEMARKER?"#),
        (r#"echo !: !-1"#, r#"echo !: !-1"#),
        (r#"echo !:  !UNIQUEMARKER"#, r#"echo !:  !UNIQUEMARKER"#),
        (
            r#"echo \\!UNIQUEMARKER !: !BRACKETMATCH"#,
            r#"echo \\!UNIQUEMARKER !: !BRACKETMATCH"#,
        ),
        (
            r#"echo !:0 !UNIQUEMARKER"#,
            r#"echo p=RDP UNIQUEMARKER alpha"#,
        ),
        (r#"echo !:; !UNIQUEMARKER"#, r#"echo !:; !UNIQUEMARKER"#),
        (r#"echo !?FIND: suffix?:0"#, r#"echo FIND:"#),
        (r#"echo !?FIND: suffix?:"#, r#"echo !?FIND: suffix?:"#),
        (r#"echo !?FIND: suffix?:0:"#, r#"echo !?FIND: suffix?:0:"#),
        (r#"echo !?FIND: suffix?:1:"#, r#"echo !?FIND: suffix?:1:"#),
        (r#"echo !?FIND: suffix?:^:"#, r#"echo !?FIND: suffix?:^:"#),
        (
            r#"echo !!:s/a/x:"#,
            r#"echo p=RDP; IFS= rex:d -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !!:s/a/b:"#,
            r#"echo p=RDP; IFS= reb:d -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !!:s/a/x/y:"#,
            r#"echo p=RDP; IFS= rexd -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line"y:"#,
        ),
        (
            r#"echo !!:s/a/x::"#,
            r#"echo p=RDP; IFS= rex::d -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !!:h:s/a/x:"#,
            r#"echo p=RDP; IFS= rex:d -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !UNIQUEMARKER:s/a/x:"#,
            r#"echo UNIQUEMARKER x:lpha"#,
        ),
        (
            r#"echo !!:gs/a/x:"#,
            r#"echo p=RDP; IFS= rex:d -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !!:as/a/x:"#,
            r#"echo p=RDP; IFS= rex:d -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !!:s/a/x:0:"#,
            r#"echo p=RDP; IFS= rex:0:d -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !!:s/a/x: !UNIQUEMARKER"#,
            r#"echo p=RDP; IFS= rex: !UNIQUEMARKERd -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !!:s/a/x: !UNIQUEMARKER:"#,
            r#"echo p=RDP; IFS= rex: !UNIQUEMARKER:d -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !!:s/a/x: !:"#,
            r#"echo p=RDP; IFS= rex: !:d -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !!:gs/a/x: !BRACKETMATCH:"#,
            r#"echo p=RDP; IFS= rex: !BRACKETMATCH:d -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !!:s/a/!UNIQUEMARKER:"#,
            r#"echo p=RDP; IFS= re!UNIQUEMARKER:d -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !!:s/a/x: !?FIND: suffix?:"#,
            r#"echo p=RDP; IFS= rex: !?FIND: suffix?:d -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo foo:s/a/b !UNIQUEMARKER"#,
            r#"echo foo:s/a/b UNIQUEMARKER alpha"#,
        ),
        (r#"echo x:s/a/b !!"#, r#"echo x:s/a/b {setup}"#),
        (
            r#"echo \!:s/a/b !UNIQUEMARKER"#,
            r#"echo \!:s/a/b UNIQUEMARKER alpha"#,
        ),
        (
            r#"echo foo:s/a/b !UNIQUEMARKER !BRACKETMATCH"#,
            r#"echo foo:s/a/b UNIQUEMARKER alpha BRACKETMATCH beta"#,
        ),
        (
            r#"echo foo:s/a/b/ !UNIQUEMARKER"#,
            r#"echo foo:s/a/b/ UNIQUEMARKER alpha"#,
        ),
        (
            r#"echo !!:s/a/'x/ !UNIQUEMARKER"#,
            r#"echo p=RDP; IFS= re'xd -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line" !UNIQUEMARKER"#,
        ),
        (
            r#"echo !!:s/a/'x/ !UNIQUEMARKER:"#,
            r#"echo p=RDP; IFS= re'xd -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line" !UNIQUEMARKER:"#,
        ),
        (
            r#"echo !!:s/a/x'/ !UNIQUEMARKER"#,
            r#"echo p=RDP; IFS= rex'd -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line" !UNIQUEMARKER"#,
        ),
        (
            r#"echo !!:s/a/'x'/ !UNIQUEMARKER"#,
            r#"echo p=RDP; IFS= re'x'd -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line" UNIQUEMARKER alpha"#,
        ),
        (r#"echo !!:s/a/x/:"#, r#"echo !!:s/a/x/:"#),
        (
            r#"echo !!:s/a/b:c:d"#,
            r#"echo p=RDP; IFS= reb:c:dd -r -e -p "${p}>" line; m=SUSHLINE_ACCEPT; printf "${m}ED:%s\n" "$line""#,
        ),
        (
            r#"echo !!:s'a'b' !UNIQUEMARKER"#,
            r#"echo {setup_s_a_b} UNIQUEMARKER alpha"#,
        ),
        (
            r#"echo '!!:s'a'b' !UNIQUEMARKER"#,
            r#"echo '!!:s'a'b' UNIQUEMARKER alpha"#,
        ),
        (
            r#"echo 'foo !!:s'a'b' !UNIQUEMARKER"#,
            r#"echo 'foo !!:s'a'b' UNIQUEMARKER alpha"#,
        ),
        (
            r#"echo 'abc' !UNIQUEMARKER"#,
            r#"echo 'abc' UNIQUEMARKER alpha"#,
        ),
        (
            r#"echo 'a !!:s'a'b' !UNIQUEMARKER' more !BRACKETMATCH"#,
            r#"echo 'a !!:s'a'b' !UNIQUEMARKER' more !BRACKETMATCH"#,
        ),
        (
            r##"echo "x !!:s'a'b' !UNIQUEMARKER" !BRACKETMATCH"##,
            r##"echo "x {setup_s_a_b} UNIQUEMARKER alpha" BRACKETMATCH beta"##,
        ),
        (
            r##"echo !!:s"a"b" !UNIQUEMARKER"##,
            r#"echo {setup_s_a_b} UNIQUEMARKER alpha"#,
        ),
        (
            r#"echo !!:s'a'b' !UNIQUEMARKER !BRACKETMATCH"#,
            r#"echo {setup_s_a_b} UNIQUEMARKER alpha BRACKETMATCH beta"#,
        ),
        (
            r#"echo !!:gs'a'b' !UNIQUEMARKER"#,
            r#"echo {setup_s_a_b} UNIQUEMARKER alpha"#,
        ),
        (
            r#"echo !!:s'a'bc' !UNIQUEMARKER"#,
            r#"echo {setup_s_a_bc} UNIQUEMARKER alpha"#,
        ),
        (
            r#"echo !!:s'a'b' !?FIND?"#,
            r#"echo {setup_s_a_b} FIND: suffix"#,
        ),
        (r#"echo !!:s'a'b' !!:0"#, r#"echo {setup_s_a_b} p=RDP"#),
        (
            r#"echo !!:s'a'b' !UNIQUEMARKER:s/a/b"#,
            r#"echo {setup_s_a_b} UNIQUEMARKER blpha"#,
        ),
    ] {
        let expected = expected
            .replace("{setup_s_a_b}", &setup_s_a_b)
            .replace("{setup_s_a_bc}", &setup_s_a_bc)
            .replace("{setup}", setup);
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_prompt_with_history(keys.as_bytes(), inputrc, &history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected.as_str()),
            "{typed}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected.as_str()),
            "{typed}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_inhibit_shell_history_expansion() {
    // Bash's prompt installs a shell-specific inhibit predicate; Sushline's
    // harness installs the same narrow policy in its Hooks implementation.
    // The pure History library keeps the neutral per-call predicate.
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let history = ["UNIQUEMARKER alpha", "BRACKETMATCH beta"];
    for (typed, expected) in [
        ("$!UNIQUEMARKER", "$UNIQUEMARKER alpha"),
        ("echo $!UNIQUEMARKER", "echo $!UNIQUEMARKER"),
        ("echo x$!UNIQUEMARKER", "echo x$!UNIQUEMARKER"),
        ("echo [!UNIQUEMARKER]", "echo [!UNIQUEMARKER]"),
        ("echo [!UNIQUEMARKER ]", "echo [!UNIQUEMARKER ]"),
        ("echo a[!UNIQUEMARKER ]b", "echo a[!UNIQUEMARKER ]b"),
        ("echo ${!UNIQUEMARKER}", "echo ${!UNIQUEMARKER}"),
        ("echo ${!UNIQUEMARKER }", "echo ${!UNIQUEMARKER }"),
        ("echo [!UNIQUEMARKER", "echo [UNIQUEMARKER alpha"),
        ("echo ${!UNIQUEMARKER", "echo ${UNIQUEMARKER alpha"),
        (
            "echo [!UNIQUEMARKER]!UNIQUEMARKER",
            "echo [!UNIQUEMARKER]!UNIQUEMARKER",
        ),
        ("echo [!ab] !UNIQUEMARKER", "echo [!ab] !UNIQUEMARKER"),
        ("echo !UNIQUEMARKER [!ab]", "echo !UNIQUEMARKER [!ab]"),
        ("echo ${!ab}!UNIQUEMARKER", "echo ${!ab}!UNIQUEMARKER"),
        ("echo $!x!UNIQUEMARKER", "echo $!xUNIQUEMARKER alpha"),
        (
            "echo '[!ab]' !UNIQUEMARKER",
            "echo '[!ab]' UNIQUEMARKER alpha",
        ),
        (
            "echo \"[!ab]\" !UNIQUEMARKER",
            "echo \"[!ab]\" !UNIQUEMARKER",
        ),
        (
            "echo '${!ab}' !UNIQUEMARKER",
            "echo '${!ab}' UNIQUEMARKER alpha",
        ),
        (
            "echo !UNIQUEMARKER '[!ab]'",
            "echo UNIQUEMARKER alpha '[!ab]'",
        ),
        (
            "echo '[!ab]!' !UNIQUEMARKER",
            "echo '[!ab]!' UNIQUEMARKER alpha",
        ),
        (
            "echo [! ab] !UNIQUEMARKER",
            "echo [! ab] UNIQUEMARKER alpha",
        ),
        (
            "echo [!=ab] !UNIQUEMARKER",
            "echo [!=ab] UNIQUEMARKER alpha",
        ),
        (
            "echo [!;ab] !UNIQUEMARKER",
            "echo [!;ab] UNIQUEMARKER alpha",
        ),
        ("echo !UNIQUEMARKER [!]", "echo UNIQUEMARKER alpha [!]"),
        ("echo !UNIQUEMARKER ${!}", "echo UNIQUEMARKER alpha ${!}"),
        (
            "echo !UNIQUEMARKER [!]!UNIQUEMARKER",
            "echo UNIQUEMARKER alpha [!]UNIQUEMARKER alpha",
        ),
        ("echo [!]!UNIQUEMARKER", "echo [!]UNIQUEMARKER alpha"),
        ("echo [!] !UNIQUEMARKER", "echo [!] UNIQUEMARKER alpha"),
        (
            "echo !UNIQUEMARKER ${!}!UNIQUEMARKER",
            "echo UNIQUEMARKER alpha ${!}UNIQUEMARKER alpha",
        ),
        ("echo =#[!BRACKETMATCH ]", "echo =#[!BRACKETMATCH ]"),
        (
            "echo !UNIQUEMARKER =#[!BRACKETMATCH ]",
            "echo UNIQUEMARKER alpha =#[BRACKETMATCH beta ]",
        ),
        (
            "echo !UNIQUEMARKER # [!ab]",
            "echo UNIQUEMARKER alpha # [!ab]",
        ),
        (
            "echo !UNIQUEMARKER # ${!ab}",
            "echo UNIQUEMARKER alpha # ${!ab}",
        ),
        ("echo !UNIQUEMARKER x#[!ab]", "echo !UNIQUEMARKER x#[!ab]"),
        (
            "echo !UNIQUEMARKER #'[!ab]'",
            "echo UNIQUEMARKER alpha #'[!ab]'",
        ),
        (
            "echo !UNIQUEMARKER [!BRACKETMATCH ]",
            "echo UNIQUEMARKER alpha [BRACKETMATCH beta ]",
        ),
        (
            "echo [!BRACKETMATCH ] !UNIQUEMARKER",
            "echo [BRACKETMATCH beta ] UNIQUEMARKER alpha",
        ),
        (
            "echo !UNIQUEMARKER ${!BRACKETMATCH }",
            "echo UNIQUEMARKER alpha ${BRACKETMATCH beta }",
        ),
        ("echo [!BRACKETMATCH ]", "echo [!BRACKETMATCH ]"),
        ("echo !UNIQUEMARKER", "echo UNIQUEMARKER alpha"),
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_prompt_with_history(keys.as_bytes(), inputrc, &history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "{typed}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "{typed}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_respect_history_substitution_ownership() {
    // Bash 5.3 / Readline 8.3 accepted buffers after history-expand-line.
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let history = ["UNIQUEMARKER alpha", "BRACKETMATCH beta"];
    for (typed, expected) in [
        // An inhibited dollar bang does not turn the shell quotes into delimiters.
        (
            "echo $!:s'a'b' !UNIQUEMARKER ' !BRACKETMATCH",
            "echo $!:s'a'b' !UNIQUEMARKER ' BRACKETMATCH beta",
        ),
        // A bang in replacement text cannot own a nested substitution.
        (
            "echo !BRACKETMATCH:s/a/!X:s'a'b'/ !UNIQUEMARKER",
            "echo BRACKETMATCH bet!X:s'a'b' !UNIQUEMARKER",
        ),
        (
            "echo !BRACKETMATCH:s'a'x' !UNIQUEMARKER",
            "echo BRACKETMATCH betx UNIQUEMARKER alpha",
        ),
        (
            "echo 'x !BRACKETMATCH:s'a'x' !UNIQUEMARKER",
            "echo 'x !BRACKETMATCH:s'a'x' UNIQUEMARKER alpha",
        ),
        (
            "echo $!:s/a/b !UNIQUEMARKER",
            "echo $!:s/a/b UNIQUEMARKER alpha",
        ),
        (
            "echo $!:gs/a/b !UNIQUEMARKER",
            "echo $!:gs/a/b UNIQUEMARKER alpha",
        ),
        (
            "echo $!:s/a/b/ !UNIQUEMARKER",
            "echo $!:s/a/b/ UNIQUEMARKER alpha",
        ),
        (
            "echo $!:gs/a/b/ !UNIQUEMARKER",
            "echo $!:gs/a/b/ UNIQUEMARKER alpha",
        ),
        ("echo $! !UNIQUEMARKER", "echo $! UNIQUEMARKER alpha"),
        (
            "echo foo:s/a/b !UNIQUEMARKER",
            "echo foo:s/a/b UNIQUEMARKER alpha",
        ),
        (
            "echo foo:s/a/b/ !UNIQUEMARKER",
            "echo foo:s/a/b/ UNIQUEMARKER alpha",
        ),
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_prompt_with_history(keys.as_bytes(), inputrc, &history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, &history);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "{typed}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "{typed}: {sushline}"
        );
    }
}

#[test]
fn bash_history_x_modifier_preserves_separators_and_empty_fields() {
    // Runtime observations through Bash 5.3's history -p/GNU History path;
    // compare raw bytes so tabs, newlines, and CR/FF remain distinguishable.
    let cases: &[(&[&str], &str, &[u8])] = &[
        (&["echo  one   two"], "!!:x", b"'echo' '' 'one' '' '' 'two'"),
        (&["  echo  one "], "!!:x", b"'' '' 'echo' '' 'one' ''"),
        (
            &["echo\tone\t\ttwo\nlast"],
            "!!:x",
            b"'echo'\t'one'\t''\t'two'\n'last'",
        ),
        (&["echo\n"], "!!:x", b"'echo'\n''"),
        (
            &["echo\rone\x0c two\x0bone"],
            "!!:x",
            b"'echo\rone\x0c' 'two\x0bone'",
        ),
        (&["don't stop"], "!!:x", b"'don'\\''t' 'stop'"),
        (&[""], "!!:x", b"''"),
        (&["   "], "!!:x", b"'' '' '' ''"),
        (
            &["echo  one   two"],
            "^one^new^:x",
            b"'echo' '' 'new' '' '' 'two'",
        ),
    ];

    for (history, typed, expected) in cases {
        assert_eq!(
            run_bash_history_expand_bytes(typed, history),
            *expected,
            "{typed}: history={history:?}"
        );
    }
}

#[test]
fn bash_history_quote_modifiers_apply_once_after_the_modifier_chain() {
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let word_history = ["echo one two"];
    let path_history = ["echo /tmp/a.txt"];
    let cases: &[(&str, &[&str], &str)] = &[
        ("!!:q:q", &word_history, "'echo one two'"),
        ("!!:x:x", &word_history, "'echo' 'one' 'two'"),
        ("!!:q:x", &word_history, "'echo' 'one' 'two'"),
        ("!!:x:q", &word_history, "'echo one two'"),
        ("!!:q:t", &path_history, "'a.txt'"),
        ("!!:t:q", &path_history, "'a.txt'"),
    ];
    for (typed, history, expected) in cases {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_history_expand(typed, history);
        let sushline =
            run_sushline_harness_with_inputrc_and_history(keys.as_bytes(), inputrc, history);

        assert_eq!(bash, *expected, "{typed}: Bash");
        assert_eq!(
            accepted_line(&sushline),
            Some(bash.clone()),
            "{typed}: Sushline"
        );
    }
}

#[test]
fn bash_history_quick_substitution_quote_modes_apply_once_after_the_chain() {
    let history_entries = ["echo one two"];
    let mut history = History::new();
    history.push(history_entries[0]);

    for (typed, expected) in [
        ("^one^new^:q:x", b"'echo' 'new' 'two'".as_slice()),
        ("^one^new^:x:q", b"'echo new two'".as_slice()),
    ] {
        let bash = run_bash_history_expand(typed, &history_entries);
        let expanded = expand_history(
            typed.as_bytes(),
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap();

        assert_eq!(bash.as_bytes(), expected, "{typed}: Bash");
        assert_eq!(expanded, expected, "{typed}: History API");
    }
}

#[test]
fn bash_readline_and_sushline_preserve_same_quoted_history_words() {
    let inputrc = r#""\C-x\C-a": history-expand-line"#;
    let quoted_history = [r#"printf "two words" $'ansi word' tail"#];

    for typed in ["!!:1", "!!:2", "!!:1:q"] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_history_expand(typed, &quoted_history);
        let sushline = run_sushline_harness_with_inputrc_and_history(
            keys.as_bytes(),
            inputrc,
            &quoted_history,
        );

        assert_eq!(
            accepted_line(&sushline),
            Some(bash.clone()),
            "{typed}: bash={bash:?}\nsushline={sushline}"
        );
    }

    let shell_word_history =
        [r#"echo $foo foo=bar a@b a\ b {a,b} $(printf hi) `printf hi` <(echo hi) >(cat) tail"#];
    for typed in [
        "!!:1", "!!:2", "!!:3", "!!:4", "!!:5", "!!:6", "!!:7", "!!:8", "!!:9",
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_history_expand(typed, &shell_word_history);
        let sushline = run_sushline_harness_with_inputrc_and_history(
            keys.as_bytes(),
            inputrc,
            &shell_word_history,
        );

        assert_eq!(
            accepted_line(&sushline),
            Some(bash.clone()),
            "{typed}: bash={bash:?}\nsushline={sushline}"
        );
    }

    let shell_group_history = ["echo arr=(one two) $((1 + 2)) ((a + b)) tail"];
    for typed in [
        "!!:1", "!!:2", "!!:3", "!!:4", "!!:5", "!!:6", "!!:7", "!!:8", "!!:9", "!!:10", "!!:*",
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_history_expand(typed, &shell_group_history);
        let sushline = run_sushline_harness_with_inputrc_and_history(
            keys.as_bytes(),
            inputrc,
            &shell_group_history,
        );

        assert_eq!(
            accepted_line(&sushline),
            Some(bash.clone()),
            "{typed}: bash={bash:?}\nsushline={sushline}"
        );
    }

    let redirection_history = ["cat <in >out 2>&1 |& sed s/a/b/ && echo done"];
    for typed in [
        "!!:1", "!!:2", "!!:3", "!!:4", "!!:5", "!!:6", "!!:7", "!!:8", "!!:9", "!!:10", "!!:11",
        "!!:*",
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_history_expand(typed, &redirection_history);
        let sushline = run_sushline_harness_with_inputrc_and_history(
            keys.as_bytes(),
            inputrc,
            &redirection_history,
        );

        assert_eq!(
            accepted_line(&sushline),
            Some(bash.clone()),
            "{typed}: bash={bash:?}\nsushline={sushline}"
        );
    }

    let compact_redirection_history = ["cmd 2>file 12>>file 3<in 4<&0 >&2 <&0 &>>file ;& ;;& <>rw"];
    for typed in [
        "!!:1", "!!:2", "!!:3", "!!:4", "!!:5", "!!:6", "!!:7", "!!:8", "!!:9", "!!:10", "!!:11",
        "!!:12", "!!:13", "!!:14", "!!:15", "!!:16", "!!:17", "!!:18", "!!:*",
    ] {
        let keys = format!("{typed}\x18\x01\r");
        let bash = run_bash_history_expand(typed, &compact_redirection_history);
        let sushline = run_sushline_harness_with_inputrc_and_history(
            keys.as_bytes(),
            inputrc,
            &compact_redirection_history,
        );

        assert_eq!(
            accepted_line(&sushline),
            Some(bash.clone()),
            "{typed}: bash={bash:?}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_yank_same_quoted_history_argument() {
    let inputrc = r#""\C-o": yank-nth-arg"#;
    let history = [r#"printf "two words" $'ansi word' tail"#];
    let keys = b"\x0f\r";
    let bash = run_bash_readline_with_bindings_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);

    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_yank_same_numbered_and_repeated_history_argument() {
    let inputrc = r#""\C-o": yank-nth-arg"#;
    let history = ["cmd one two", "cmd alpha beta"];
    for keys in [
        b"\x1b1\x0f\r".as_slice(),
        b"\x1b1\x0f\x0f\r".as_slice(),
        b"\x0f\x0f\r".as_slice(),
    ] {
        let bash = run_bash_readline_with_bindings_and_history(keys, inputrc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_yank_last_arg_repeats_same_history_cycle() {
    let history = ["cmd one two", "cmd alpha beta"];
    for keys in [b"\x1b.\r".as_slice(), b"\x1b.\x1b.\r".as_slice()] {
        let bash = run_bash_readline_with_bindings_and_history(keys, "", &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, "", &history);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_insert_last_argument_matches_like_bash() {
    let inputrc = "\"\\C-o\": insert-last-argument";
    for (desc, history, keys, expected, bells) in [
        (
            "alias",
            &["cmd one two"][..],
            b"\x0f\r".as_slice(),
            "two",
            0,
        ),
        (
            "repeat_at_oldest",
            &["cmd one two"][..],
            b"\x0f\x0f\r".as_slice(),
            "",
            1,
        ),
        (
            "self_insert_resets",
            &["cmd one two", "cmd alpha beta"][..],
            b"\x0f \x0f\r".as_slice(),
            "beta beta",
            0,
        ),
        (
            "movement_resets",
            &["cmd one two", "cmd alpha beta"][..],
            b"\x0f\x01\x0f\r".as_slice(),
            "betabeta",
            0,
        ),
        (
            "repeat_with_one",
            &["cmd one two", "cmd alpha beta"][..],
            b"\x1b.\x1b1\x0f\r".as_slice(),
            "two",
            0,
        ),
        (
            "repeat_with_zero",
            &["cmd one two", "cmd alpha beta"][..],
            b"\x1b.\x1b0\x0f\r".as_slice(),
            "two",
            0,
        ),
        (
            "repeat_with_five",
            &["cmd one two", "cmd alpha beta"][..],
            b"\x1b.\x1b5\x0f\r".as_slice(),
            "two",
            0,
        ),
        (
            "repeat_with_three_entries",
            &["cmd one two", "cmd alpha beta", "cmd gamma delta"][..],
            b"\x1b.\x1b1\x0f\r".as_slice(),
            "beta",
            0,
        ),
        (
            "missing_argument_advances_without_deleting_suffix",
            &["echo old", "ls", "echo new"][..],
            b"suffix\x01\x1b1\x0f\x0f\x0f\r".as_slice(),
            "oldsuffix",
            1,
        ),
        (
            "negative_repeat_reverses_subsequent_yanks",
            &["echo first", "echo second", "echo third"][..],
            b"\x0f\x0f\x0f\x1b-\x0f\x0f\r".as_slice(),
            "third",
            0,
        ),
        (
            "repeat_after_numbered_first_yank",
            &["cmd one two", "cmd alpha beta"][..],
            b"\x1b1\x0f\x1b2\x0f\r".as_slice(),
            "one",
            0,
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, history);
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            assert_eq!(
                accepted_line(output),
                Some(expected.to_string()),
                "{desc}: {editor}: {output}"
            );
            assert_eq!(bell_count(output), bells, "{desc}: {editor}: {output}");
        }
    }
}

#[test]
fn bash_history_timestamp_file_records_load_as_sushline_timestamps() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("history");
    let command = format!(
        "HISTFILE={}; HISTTIMEFORMAT='%s '; history -s 'echo one'; history -s 'printf two'; history -w",
        shell_single_quote(&path.to_string_lossy())
    );
    require_oracle_host();
    let output = Command::new("bash")
        .args(["--noprofile", "--norc", "-c", &command])
        .output()
        .expect("bash must be available for history timestamp oracle");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let raw = fs::read_to_string(&path).expect("history file");
    assert!(raw.lines().step_by(2).all(|line| {
        line.strip_prefix('#')
            .is_some_and(|timestamp| timestamp.bytes().all(|byte| byte.is_ascii_digit()))
    }));
    let history = History::read_file(&path).expect("read timestamped history");
    assert_eq!(
        history
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["echo one", "printf two"]
    );
    assert!(history.entries().iter().all(|entry| {
        entry
            .timestamp
            .as_deref()
            .is_some_and(|timestamp| timestamp.starts_with(b"#"))
    }));
}
