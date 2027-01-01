use super::super::{assert_bash_sushline_line, assert_bash_sushline_line_and_bells};
use super::*;

#[test]
fn bash_readline_and_sushline_numeric_history_navigation_counts() {
    let history = ["one", "two", "three", "four", "five"];
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        (&b"\x1b2\x10\r"[..], "four", 0),
        (&b"\x1b3\x10\r"[..], "three", 0),
        (&b"\x1b9\x10\r"[..], "one", 0),
        (&b"\x1b0\x10\r"[..], "", 0),
        (&b"\x1b-1\x10\r"[..], "", 1),
        (&b"\x10\x1b-1\x10\r"[..], "", 0),
        (&b"\x10\x10\x10\x1b-1\x10\r"[..], "four", 0),
        (&b"\x10\x10\x10\x1b-2\x10\r"[..], "five", 0),
        (&b"\x10\x10\x10\x10\x10\x1b-2\x10\r"[..], "three", 0),
        (&b"\x10\r"[..], "five", 0),
        (&b"\x10\x10\x10\x1b9\x10\r"[..], "one", 0),
        (&b"\x10\x10\x10\x1b0\x10\r"[..], "three", 0),
        (&b"\x10\x10\x10\x1b9\x0e\r"[..], "", 0),
        (&b"\x10\x10\x10\x1b2\x0e\r"[..], "five", 0),
        (&b"\x10\x10\x10\x1b0\x0e\r"[..], "three", 0),
        (&b"\x10\x10\x10\x0e\r"[..], "four", 0),
        (&b"\x10\x10\x10\x1b-1\x0e\r"[..], "two", 0),
        (&b"\x10\x10\x10\x1b-2\x0e\r"[..], "one", 0),
        (&b"\x1b-1\x0e\r"[..], "five", 0),
        (&b"\x1b-2\x0e\r"[..], "four", 0),
    ]
    .into_iter()
    .map(|(keys, expected, bells)| {
        BatchedHistoryCase::shared(
            format!("seeded: keys={keys:?}"),
            keys,
            expected,
            Some(bells),
        )
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), "", &[], &history, &cases);

    let empty_cases = [
        (&b"\x1b2\x10\r"[..], "", 0),
        (&b"\x1b-1\x10\r"[..], "", 1),
        (&b"\x1b2\x0e\r"[..], "", 1),
        (&b"\x1b-1\x0e\r"[..], "", 0),
    ]
    .into_iter()
    .map(|(keys, expected, bells)| {
        BatchedHistoryCase::shared(format!("empty: keys={keys:?}"), keys, expected, Some(bells))
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), "", &[], &[], &empty_cases);

    // Editing a recalled entry and then navigating away rewrites the seeded
    // Bash history entry, so these mutation rows stay per-row.
    for (keys, expected, bells) in [
        (&b"\x10X\x1b2\x10\r"[..], "three", 0),
        (&b"\x10\x10\x10X\x1b2\x0e\r"[..], "five", 0),
        (&b"\x10\x10\x10X\x1b-1\x0eY\r"[..], "twoY", 0),
    ] {
        let bash = run_bash_readline_with_bindings_and_history(keys, "", &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, "", &history);
        let context = format!("keys={keys:?} history={history:?}");
        assert_bash_sushline_line_and_bells(&context, expected, bells, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_single_byte_colored_prompt_history_recall() {
    require_oracle_host();

    let short_entry = "true 1";
    let short_command = format!("{short_entry}\r");
    let long_entry = format!("echo \"{}\"", "x".repeat(90));
    // This ASCII line plus the 14 visible prompt cells wraps at 80 columns.
    assert!(long_entry.len() + 14 > 80);
    let prompt = r"White \[\e[01;32m\]green\[\e[00m\] $ ";

    let mut bash = portable_pty::CommandBuilder::new("bash");
    isolate_startup_inputrc(&mut bash);
    bash.env("LC_ALL", "C");
    bash.env("HISTFILE", "/dev/null");
    bash.env("HISTSIZE", "100");
    bash.env("HISTFILESIZE", "100");
    bash.env("HISTCONTROL", "");
    bash.env("HISTIGNORE", "");
    bash.env("PS1", prompt);
    bash.env("__sushline_prompt_count", "0");
    bash.env(
        "PROMPT_COMMAND",
        r#"__sushline_prompt_count=$((__sushline_prompt_count + 1)); if [ "$__sushline_prompt_count" -eq 4 ]; then printf 'SUSHLINE_ORACLE_DONE\n'; fi"#,
    );
    bash.args(["--noprofile", "--norc", "-i"]);
    let long_command = format!("{long_entry}\r");
    // One write after the first prompt: Readline processes the short entry,
    // the wrapped entry and the recalling arrows with its accepting Enter in
    // order, so no intermediate screen state can be raced.
    let bash_burst = [
        short_command.as_bytes(),
        long_command.as_bytes(),
        b"\x1b[A\x1b[A\r",
    ]
    .concat();
    let bash_output = run_pty_steps_until_screen_rows(
        bash,
        &[("$ ", bash_burst.as_slice())],
        &[],
        &[],
        "SUSHLINE_ORACLE_DONE",
    );
    assert!(
        bash_output.contains("SUSHLINE_ORACLE_DONE"),
        "{bash_output}"
    );

    let mut sushline = sushline_harness_command();
    sushline.env("LC_ALL", "C");
    sushline.env("SUSHLINE_PROMPT", prompt);
    sushline.env("SUSHLINE_PROMPT_SHELL_ESCAPES", "1");
    sushline.env("SUSHLINE_HISTORY", "");
    sushline.env("SUSHLINE_READS", "3");
    // Match Bash, whose shell adds each accepted command to interactive history.
    sushline.env("SUSHLINE_AUTO_ADD_HISTORY", "1");
    let sushline_steps = [
        ("$ ", short_command.as_bytes()),
        ("$ ", long_command.as_bytes()),
        ("$ ", b"\x1b[A\x1b[A".as_slice()),
    ];
    let sushline_output = run_pty_steps_until_cursor_row(
        sushline,
        &sushline_steps,
        "White green $ true 1",
        b"\r",
        &[],
        "SUSHLINE_ACCEPTED_3:",
    );
    assert!(
        sushline_output.contains("SUSHLINE_ACCEPTED_1:true 1"),
        "{sushline_output}"
    );
    assert!(
        sushline_output.contains(&format!("SUSHLINE_ACCEPTED_2:{long_entry}")),
        "{sushline_output}"
    );
    assert!(
        sushline_output.contains("SUSHLINE_ACCEPTED_3:true 1"),
        "{sushline_output}"
    );
}

#[test]
fn sushline_utf8_colored_prompt_recalls_wrapped_history() {
    if !c_utf8_locale_available() {
        return;
    }

    let short_entry = "true 1";
    let short_command = format!("{short_entry}\r");
    let long_entry = format!("echo \"{}\"", "x".repeat(90));
    let long_command = format!("{long_entry}\r");
    // Keep the same wrapped colored-prompt workflow as the C-locale oracle
    // above, but exercise Sushline's UTF-8 input path without invoking GNU.
    assert!(long_entry.len() + 14 > 80);
    let prompt = r"White \[\e[01;32m\]green\[\e[00m\] $ ";

    let mut sushline = sushline_harness_command();
    sushline.env("LC_ALL", "C.UTF-8");
    sushline.env("SUSHLINE_PROMPT", prompt);
    sushline.env("SUSHLINE_PROMPT_SHELL_ESCAPES", "1");
    sushline.env("SUSHLINE_HISTORY", "");
    sushline.env("SUSHLINE_READS", "3");
    sushline.env("SUSHLINE_AUTO_ADD_HISTORY", "1");
    let steps = [
        ("$ ", short_command.as_bytes()),
        ("$ ", long_command.as_bytes()),
        ("$ ", b"\x1b[A\x1b[A".as_slice()),
    ];
    let output = run_pty_steps_until_cursor_row(
        sushline,
        &steps,
        "White green $ true 1",
        b"\r",
        &[],
        "SUSHLINE_ACCEPTED_3:",
    );
    assert!(output.contains("SUSHLINE_ACCEPTED_1:true 1"), "{output}");
    assert!(
        output.contains(&format!("SUSHLINE_ACCEPTED_2:{long_entry}")),
        "{output}"
    );
    assert!(output.contains("SUSHLINE_ACCEPTED_3:true 1"), "{output}");
}

#[test]
fn bash_readline_and_sushline_numeric_accept_and_revert_parity() {
    let inputrc = r#""\er": revert-line"#;
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        ("accept_2", &b"abc\x1b2\r"[..], "abc", 0),
        ("accept_0", &b"abc\x1b0\r"[..], "abc", 0),
        ("accept_neg1", &b"abc\x1b-1\r"[..], "abc", 0),
        ("revert_2", &b"abc\x01X\x1b2\x1br\r"[..], "", 0),
        ("revert_0", &b"abc\x01X\x1b0\x1br\r"[..], "", 0),
        ("revert_neg1", &b"abc\x01X\x1b-1\x1br\r"[..], "", 0),
        ("revert_uncounted", &b"abc\x01X\x1br\r"[..], "", 0),
        ("revert_clean_2", &b"abc\x1b2\x1br\r"[..], "", 0),
        ("revert_then_insert", &b"abc\x01X\x1b2\x1brY\r"[..], "Y", 0),
        ("revert_twice", &b"abc\x01X\x1br\x1b2\x1brY\r"[..], "Y", 1),
    ]
    .into_iter()
    .map(|(desc, keys, expected, bells)| {
        BatchedHistoryCase::shared(desc, keys, expected, Some(bells))
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), inputrc, &[], &[], &cases);
}

#[test]
fn bash_readline_and_sushline_numeric_undo_parity() {
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        ("undo_1", &b"abc\x01X\x05Y\x1b1\x1f\r"[..], "Xabc", 0),
        ("undo_2", &b"abc\x01X\x05Y\x1b2\x1f\r"[..], "abc", 0),
        ("undo_3", &b"abc\x01X\x05Y\x1b3\x1f\r"[..], "", 0),
        ("undo_4", &b"abc\x01X\x05Y\x1b4\x1f\r"[..], "", 1),
        ("undo_0", &b"abc\x01X\x05Y\x1b0\x1f\r"[..], "XabcY", 0),
        ("undo_neg1", &b"abc\x01X\x05Y\x1b-1\x1f\r"[..], "XabcY", 0),
        ("undo_neg2", &b"abc\x01X\x05Y\x1b-2\x1f\r"[..], "XabcY", 0),
        ("undo_uncounted", &b"abc\x01X\x05Y\x1f\r"[..], "Xabc", 0),
        ("undo_empty", &b"\x1f\r"[..], "", 1),
        (
            "kill_then_undo_1",
            &b"abc\x01X\x05Y\x15\x1b1\x1f\r"[..],
            "XabcY",
            0,
        ),
        (
            "kill_then_undo_2",
            &b"abc\x01X\x05Y\x15\x1b2\x1f\r"[..],
            "Xabc",
            0,
        ),
        (
            "kill_then_undo_3",
            &b"abc\x01X\x05Y\x15\x1b3\x1f\r"[..],
            "abc",
            0,
        ),
        (
            "kill_then_undo_4",
            &b"abc\x01X\x05Y\x15\x1b4\x1f\r"[..],
            "",
            0,
        ),
        (
            "kill_then_undo_uncounted",
            &b"abc\x01X\x05Y\x15\x1f\r"[..],
            "XabcY",
            0,
        ),
        (
            "kill_then_undo_0",
            &b"abc\x01X\x05Y\x15\x1b0\x1f\r"[..],
            "",
            0,
        ),
        (
            "kill_then_undo_neg1",
            &b"abc\x01X\x05Y\x15\x1b-1\x1f\r"[..],
            "",
            0,
        ),
        (
            "unix_word_rubout_then_undo_1",
            &b"abc\x01X\x05Y\x17\x1b1\x1f\r"[..],
            "XabcY",
            0,
        ),
        (
            "unix_word_rubout_then_undo_uncounted",
            &b"abc\x01X\x05Y\x17\x1f\r"[..],
            "XabcY",
            0,
        ),
        (
            "backward_kill_word_then_undo_1",
            &b"abc\x01X\x05Y\x1b\x7f\x1b1\x1f\r"[..],
            "XabcY",
            0,
        ),
        (
            "backward_kill_word_then_undo_uncounted",
            &b"abc\x01X\x05Y\x1b\x7f\x1f\r"[..],
            "XabcY",
            0,
        ),
    ]
    .into_iter()
    .map(|(desc, keys, expected, bells)| {
        BatchedHistoryCase::shared(desc, keys, expected, Some(bells))
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), "", &[], &[], &cases);
}

#[test]
fn bash_readline_and_sushline_numeric_character_search_parity() {
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        (&b"aXbXc\x1daZ\r"[..], "aXbXcZ", 1),
        (&b"aXbXc\x1b1\x1daZ\r"[..], "aXbXcZ", 1),
        (&b"aXbXc\x1b2\x1daZ\r"[..], "aXbXcZ", 1),
        (&b"aXbXc\x1b3\x1daZ\r"[..], "aXbXcZ", 1),
        (&b"aXbXc\x1b4\x1daZ\r"[..], "aXbXcZ", 1),
        (&b"aXbXc\x1b0\x1daZ\r"[..], "aXbXcZ", 0),
        (&b"aXbXc\x1b-1\x1daZ\r"[..], "ZaXbXc", 0),
        (&b"aXbXc\x1b-2\x1daZ\r"[..], "ZaXbXc", 1),
        (&b"aXbXc\x1b\x1daZ\r"[..], "ZaXbXc", 0),
        (&b"aXbXc\x1b1\x1b\x1daZ\r"[..], "ZaXbXc", 0),
        (&b"aXbXc\x1b2\x1b\x1daZ\r"[..], "ZaXbXc", 1),
        (&b"aXbXc\x1b0\x1b\x1daZ\r"[..], "aXbXcZ", 0),
        (&b"aXbXc\x1b-1\x1b\x1daZ\r"[..], "aXbXcZ", 1),
        (&b"aXbXc\x1b-2\x1b\x1daZ\r"[..], "aXbXcZ", 1),
        (&b"abcabc\x01\x1b2\x1daX\r"[..], "abcXabc", 1),
        (&b"abcabc\x01\x1b0\x1daX\r"[..], "Xabcabc", 0),
        (&b"abcabc\x01\x1b-1\x1daX\r"[..], "Xabcabc", 1),
    ]
    .into_iter()
    .map(|(keys, expected, bells)| {
        BatchedHistoryCase::shared(format!("keys={keys:?}"), keys, expected, Some(bells))
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), "", &[], &[], &cases);
}

#[test]
fn bash_readline_and_sushline_history_search_backward_by_prefix() {
    let keys = b"alp\x1d\r";
    let inputrc = r#""\C-]": history-search-backward"#;
    let history = ["alpha one", "beta", "alpha two"];
    let bash = run_bash_readline_with_bindings_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);

    let context = format!("keys={keys:?} history={history:?}");
    assert_bash_sushline_line(&context, "alpha two", &bash, &sushline);
}

#[test]
fn bash_readline_and_sushline_prefix_history_search_point_and_mark() {
    let inputrc = r#""\C-]": history-search-backward"#;
    let history = ["alpha one", "beta", "alpha two"];
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        (&b"alp\x01\x00\x05\x1dX\r"[..], "alpXha two"),
        (&b"alp\x01\x00\x05\x1d\x18\x18X\r"[..], "alpha twoX"),
        (&b"alp\x01\x00\x05\x10\x18\x18X\r"[..], "Xalpha two"),
    ]
    .into_iter()
    .map(|(keys, expected)| {
        BatchedHistoryCase::shared(format!("keys={keys:?}"), keys, expected, Some(0))
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), inputrc, &[], &history, &cases);
}

#[test]
fn bash_readline_and_sushline_substring_history_search_point_and_mark() {
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let histories = [
        (
            &["needle old", "needle mid", "needle new"][..],
            "Xneedle mid",
            "needle midX",
        ),
        (
            &["xxneedle old", "other", "xxneedle mid", "xxneedle new"][..],
            "xxXneedle mid",
            "xxneedle midX",
        ),
    ];
    for (history, point_only, mark_exchange) in histories {
        for (command, start) in [
            ("history-substring-search-backward", &b"\x10"[..]),
            ("history-substring-search-forward", &b"\x10\x10\x10"[..]),
        ] {
            let inputrc = format!("\"\\C-o\": {command}");
            let mut cases = Vec::new();
            for (finish, expected) in [
                (&b"\x18\x18X\r"[..], mark_exchange),
                (&b"X\r"[..], point_only),
            ] {
                let keys = [start, b"\x01\x0bneedle\x01\x00\x05\x0f", finish].concat();
                cases.push(BatchedHistoryCase::shared(
                    format!("command={command} history={history:?} keys={keys:?}"),
                    &keys,
                    expected,
                    Some(0),
                ));
            }
            assert_batched_history_cases(cwd.path(), &inputrc, &[], history, &cases);
        }
    }
}

#[test]
fn bash_readline_and_sushline_backward_substring_search_uses_last_occurrence() {
    let inputrc = r#""\C-o": history-substring-search-backward"#;
    let history = ["echo alpha-first alpha-last"];
    let keys = b"alpha\x0fX\r";
    let bash = run_bash_readline_with_bindings_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);
    let context = format!("history={history:?} keys={keys:?}");
    assert_bash_sushline_line_and_bells(
        &context,
        "echo alpha-first Xalpha-last",
        0,
        &bash,
        &sushline,
    );
}

#[test]
fn bash_readline_and_sushline_substring_search_point_follows_effective_direction() {
    let history = [
        "alpha aa alpha old",
        "alpha bb alpha mid",
        "alpha cc alpha new",
    ];
    let cwd = tempfile::tempdir().expect("history batch cwd");
    for (command, ups, point) in [
        ("history-substring-search-forward", 0, "alpha cc Xalpha new"),
        (
            "history-substring-search-backward",
            2,
            "Xalpha cc alpha new",
        ),
    ] {
        let inputrc = format!("\"\\C-o\": {command}");
        let cases = [
            (&b"X\r"[..], point),
            (&b"\x18\x18X\r"[..], "alpha cc alpha newX"),
        ]
        .into_iter()
        .map(|(finish, expected)| {
            let keys = [
                &b"\x10".repeat(ups)[..],
                b"\x01\x0balpha\x01\x00\x05\x1b-1\x0f".as_slice(),
                finish,
            ]
            .concat();
            BatchedHistoryCase::shared(
                format!("command={command} ups={ups} keys={keys:?}"),
                &keys,
                expected,
                Some(0),
            )
        })
        .collect::<Vec<_>>();
        assert_batched_history_cases(cwd.path(), &inputrc, &[], &history, &cases);
    }
}

#[test]
fn bash_readline_and_sushline_substring_search_count_past_newest_keeps_point_at_end() {
    let history = [
        "alpha aa alpha old",
        "alpha bb alpha mid",
        "alpha cc alpha new",
    ];
    let cwd = tempfile::tempdir().expect("history batch cwd");
    for (command, ups, arg) in [
        ("history-substring-search-backward", 2, "-2"),
        ("history-substring-search-forward", 3, "3"),
    ] {
        let inputrc = format!("\"\\C-o\": {command}");
        let cases = [&b"X\r"[..], &b"\x18\x18X\r"[..]]
            .into_iter()
            .map(|finish| {
                let keys = [
                    &b"\x10".repeat(ups)[..],
                    format!("\x01\x0balpha\x01\x00\x05\x1b{arg}\x0f").as_bytes(),
                    finish,
                ]
                .concat();
                BatchedHistoryCase::shared(
                    format!("command={command} ups={ups} arg={arg} keys={keys:?}"),
                    &keys,
                    "alpha cc alpha newX",
                    Some(0),
                )
            })
            .collect::<Vec<_>>();
        assert_batched_history_cases(cwd.path(), &inputrc, &[], &history, &cases);
    }
}

#[test]
fn bash_readline_and_sushline_repeated_history_search_keeps_original_needle() {
    let backward = r#""\C-]": history-search-backward"#;
    let forward = r#""\C-^": history-search-forward"#;
    let substring_backward = r#""\C-o": history-substring-search-backward"#;
    let substring_forward = r#""\C-o": history-substring-search-forward"#;
    let rows = [
        (
            backward,
            &["alpha one", "beta", "alpha two"][..],
            &b"alp\x1d\x1d\r"[..],
            "alpha one",
        ),
        (
            backward,
            &["alpha one", "beta", "alpha two"][..],
            &b"\x1d\x1d\r"[..],
            "beta",
        ),
        (
            backward,
            &["alpha one", "alphabet two", "alpha two"][..],
            &b"alpha \x1d\x1d\r"[..],
            "alpha one",
        ),
        (
            backward,
            &["alpha one", "alphabet two", "alpha two"][..],
            &b"alpha\x1d\x1d\r"[..],
            "alphabet two",
        ),
        // Select the oldest entry, replace it with the needle, then search forward twice.
        (
            forward,
            &["alpha one", "alphabet two", "alpha two"][..],
            &b"\x10\x10\x10\x01\x0balpha\x1e\x1e\r"[..],
            "alpha two",
        ),
        (
            substring_backward,
            &["old alp one", "beta", "new alp two"][..],
            &b"alp\x0f\x0f\r"[..],
            "old alp one",
        ),
        (
            substring_forward,
            &["old alp one", "mid alp", "new alp two"][..],
            &b"\x10\x10\x10\x01\x0balp\x0f\x0f\r"[..],
            "new alp two",
        ),
        // Editing the recalled line must start a new search, not reuse `alp`.
        (
            backward,
            &["alpha one", "beta", "alpha two"][..],
            &b"alp\x1d\x01\x0bb\x1d\r"[..],
            "beta",
        ),
    ];
    type Group<'a> = (&'a str, &'a [&'a str], Vec<(&'a [u8], &'a str)>);
    let mut groups: Vec<Group<'_>> = Vec::new();
    for (inputrc, history, keys, expected) in rows {
        if let Some((_, _, cases)) = groups
            .iter_mut()
            .find(|(i, h, _)| *i == inputrc && *h == history)
        {
            cases.push((keys, expected));
        } else {
            groups.push((inputrc, history, vec![(keys, expected)]));
        }
    }
    let cwd = tempfile::tempdir().expect("history batch cwd");
    for (inputrc, history, rows) in groups {
        if rows.len() == 1 {
            let (keys, expected) = rows[0];
            let bash = run_bash_readline_with_bindings_and_history(keys, inputrc, history);
            let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, history);
            let context = format!("keys={keys:?} history={history:?}");
            assert_bash_sushline_line(&context, expected, &bash, &sushline);
        } else {
            let cases = rows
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
            assert_batched_history_cases(cwd.path(), inputrc, &[], history, &cases);
        }
    }
}

#[test]
fn bash_readline_and_sushline_revert_line_after_prefix_history_search() {
    let keys = b"alp\x1d\x1br\r";
    let inputrc = r#""\C-]": history-search-backward
"\er": revert-line"#;
    let history = ["alpha one", "beta", "gamma"];
    // The 8.3-alpha report supplied no reproducer. This fixture checks only
    // typing `alp`, recalling the sole prefix match, reverting, and accepting;
    // pinned final-8.3 CI must establish the expected accepted buffer below.
    let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);
    let context = format!("keys={keys:?} inputrc={inputrc} seed={history:?}");
    assert_bash_sushline_line(&context, "alpha one", &bash, &sushline);
}

fn run_reverse_isearch_display(
    history: &[&str],
    steps_before_rows: &[(&str, &[u8])],
    screen_rows: &[(&str, &[u8])],
    steps_after_rows: &[(&str, &[u8])],
) -> (String, String) {
    let dir = tempfile::tempdir().expect("isearch display tempdir");
    let inputrc_path = dir.path().join("inputrc");
    fs::write(&inputrc_path, "").expect("write isearch display inputrc");
    let seed = history
        .iter()
        .map(|entry| format!("history -s {}", shell_single_quote(entry)))
        .collect::<Vec<_>>()
        .join("; ");
    let mut bash_command = portable_pty::CommandBuilder::new("bash");
    bash_command.env("INPUTRC", inputrc_path.as_os_str());
    bash_command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; unset HISTTIMEFORMAT HISTCONTROL HISTIGNORE; history -c; {seed}; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    let bash = run_pty_steps_until_screen_rows(
        bash_command,
        steps_before_rows,
        screen_rows,
        steps_after_rows,
        "SUSHLINE_ACCEPTED:",
    );

    let mut sushline_command = sushline_harness_command();
    sushline_command.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline_command.env("SUSHLINE_HISTORY", history.join("\n"));
    let sushline = run_pty_steps_until_screen_rows(
        sushline_command,
        steps_before_rows,
        screen_rows,
        steps_after_rows,
        "SUSHLINE_ACCEPTED:",
    );
    (bash, sushline)
}

#[test]
fn bash_readline_and_sushline_render_same_reverse_isearch_query_display() {
    let history = ["alpha one", "alpha two"];
    let query_marker = "(reverse-i-search)`a': alpha two";
    // Wait for the terminal model to show the exact nonempty query row before
    // aborting; the empty-query redraw cannot satisfy this screen-state barrier.
    let steps_before_query = [
        (READY_PROMPT, &b"\x12"[..]),
        ("reverse-i-search", &b"a"[..]),
    ];
    let steps_after_query = [(READY_PROMPT, &b"\r"[..])];

    let screen_rows = [(query_marker, &b"\x07"[..])];
    let (bash, sushline) = run_reverse_isearch_display(
        &history,
        &steps_before_query,
        &screen_rows,
        &steps_after_query,
    );

    let screen = super::super::screen::Screen::new(24, 80);
    let bash_rows = screen.last_rows_starting_with(bash.as_bytes(), "(");
    let sushline_rows = screen.last_rows_starting_with(sushline.as_bytes(), "(");
    let bash_search = bash_rows.and_then(|rows| {
        rows.into_iter()
            .find(|row| row.contains("reverse-i-search"))
    });
    let sushline_search = sushline_rows.and_then(|rows| {
        rows.into_iter()
            .find(|row| row.contains("reverse-i-search"))
    });

    assert_eq!(bash_search.as_deref(), Some(query_marker), "{bash}");
    assert_eq!(sushline_search.as_deref(), Some(query_marker), "{sushline}");
    for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
        let context = format!("{editor}: {output}");
        assert_eq!(bell_count(output), 0, "Ctrl-G abort bells: {context}");
        let query_prompt = output
            .find("reverse-i-search")
            .expect("the gated query prompt appears in the transcript");
        let restored_prompt = output
            .rfind(READY_PROMPT)
            .expect("the original prompt is restored after abort");
        assert!(
            restored_prompt > query_prompt,
            "prompt restoration: {context}"
        );
    }
    assert_eq!(accepted_line(&bash).as_deref(), Some(""), "{bash}");
    assert_eq!(accepted_line(&sushline).as_deref(), Some(""), "{sushline}");
}

#[test]
fn bash_readline_and_sushline_render_split_reverse_isearch_query_progression() {
    let history = ["abacus one", "abacus two"];
    let a_row = "(reverse-i-search)`a': abacus two";
    let ab_row = "(reverse-i-search)`ab': abacus two";
    let steps_before_rows = [
        (READY_PROMPT, &b"\x12"[..]),
        ("reverse-i-search", &b"a"[..]),
    ];
    let screen_rows = [(a_row, &b"b"[..]), (ab_row, &b"\x07"[..])];
    let steps_after_rows = [(READY_PROMPT, &b"\r"[..])];

    let (bash, sushline) = run_reverse_isearch_display(
        &history,
        &steps_before_rows,
        &screen_rows,
        &steps_after_rows,
    );

    for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
        let context = format!("{editor}: {output}");
        assert_eq!(bell_count(output), 0, "Ctrl-G abort bells: {context}");
        let query_prompt = output
            .find("reverse-i-search")
            .expect("the gated query prompt appears in the transcript");
        let restored_prompt = output
            .rfind(READY_PROMPT)
            .expect("the original prompt is restored after abort");
        assert!(
            restored_prompt > query_prompt,
            "prompt restoration after both query rows: {context}"
        );
        assert_eq!(accepted_line(output).as_deref(), Some(""), "{context}");
    }
}

#[test]
fn bash_readline_and_sushline_render_batched_reverse_isearch_query_display() {
    let history = ["abacus one", "abacus two"];
    let ab_row = "(reverse-i-search)`ab': abacus two";
    let steps_before_rows = [(READY_PROMPT, &b"\x12ab"[..])];
    let screen_rows = [(ab_row, &b"\x07"[..])];
    let steps_after_rows = [(READY_PROMPT, &b"\r"[..])];
    let (bash, sushline) = run_reverse_isearch_display(
        &history,
        &steps_before_rows,
        &screen_rows,
        &steps_after_rows,
    );

    for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
        let context = format!("{editor}: {output}");
        assert_eq!(bell_count(output), 0, "Ctrl-G abort bells: {context}");
        let query_prompt = output
            .find("reverse-i-search")
            .expect("the gated batched query prompt appears in the transcript");
        let restored_prompt = output
            .rfind(READY_PROMPT)
            .expect("the original prompt is restored after abort");
        assert!(
            restored_prompt > query_prompt,
            "prompt restoration after batched query: {context}"
        );
        assert_eq!(accepted_line(output).as_deref(), Some(""), "{context}");
    }
}

#[test]
fn bash_readline_and_sushline_history_search_forward_newest_failure() {
    let inputrc = r#""\C-t": history-search-forward"#;
    let history = ["alpha one", "beta", "alpha two", "alpha three"];
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        (&b"\x10\x14\r"[..], "alpha three", 1),
        (&b"\x10\x1b1\x14\r"[..], "alpha three", 1),
        (&b"\x10\x1b0\x14\r"[..], "alpha three", 0),
        (&b"al\x14\r"[..], "al", 1),
    ]
    .into_iter()
    .map(|(keys, expected, bells)| {
        BatchedHistoryCase::shared(format!("keys={keys:?}"), keys, expected, Some(bells))
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), inputrc, &[], &history, &cases);
}

#[test]
fn bash_readline_and_sushline_history_search_forward_restores_edit() {
    let keys = b"alp\x1d\x1e\r";
    let backward = r#""\C-]": history-search-backward"#;
    let forward = r#""\C-^": history-search-forward"#;
    let inputrc = format!("{backward}\n{forward}");
    let history = ["alpha one", "beta", "alpha two"];
    let bash = run_bash_readline_with_bindings_and_history(keys, &inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, &inputrc, &history);

    assert_bash_sushline_line(
        "history-search-forward restores the typed edit",
        "alp",
        &bash,
        &sushline,
    );
}

#[test]
fn bash_readline_and_sushline_navigation_and_prefix_search_preserve_edits() {
    for (inputrc, history, keys, expected) in [
        (
            "set revert-all-at-newline off",
            &["alpha old", "alpha new"][..],
            b"\x10\x05 EDIT\x10\x0e\r".as_slice(),
            "alpha new EDIT",
        ),
        (
            "set revert-all-at-newline off\nset history-preserve-point on\n\"\\C-]\": history-search-backward\n\"\\C-^\": history-search-forward",
            &["alpha old", "alpha new"][..],
            b"alp\x1d\x05 EDIT\x01\x06\x06\x06\x1d\x1e\r".as_slice(),
            "alpha new EDIT",
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, history);

        let context = format!("keys={keys:?} inputrc={inputrc:?} history={history:?}");
        assert_bash_sushline_line(&context, expected, &bash, &sushline);
    }
}

fn assert_saved_history_projection(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
    expected_accepted: &str,
    expected_history: &[u8],
) {
    assert_saved_history_projection_with_expectations(
        keys,
        inputrc,
        history,
        expected_accepted,
        expected_history,
        expected_history,
    );
}

fn assert_saved_history_projection_with_expectations(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
    expected_accepted: &str,
    expected_bash_history: &[u8],
    expected_sushline_history: &[u8],
) {
    let dir = tempfile::tempdir().expect("history projection tempdir");
    let inputrc_path = dir.path().join("inputrc");
    fs::write(&inputrc_path, inputrc).expect("write history projection inputrc");
    let bash_path = dir.path().join("bash.history");
    let sushline_path = dir.path().join("sushline.history");

    let mut bash_command = portable_pty::CommandBuilder::new("bash");
    bash_command.env("INPUTRC", inputrc_path.as_os_str());
    bash_command.env("SUSHLINE_HISTORY_OUT", bash_path.as_os_str());
    bash_command.env("HISTFILE", bash_path.as_os_str());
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
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; unset HISTTIMEFORMAT HISTCONTROL HISTIGNORE; history -c; {seed}; IFS= read -r -e -p "{READY_PROMPT}" line && history -w "$SUSHLINE_HISTORY_OUT" && unset HISTFILE && printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    let bash = run_pty_until(bash_command, keys, "SUSHLINE_ACCEPTED:");

    let mut sushline_command = sushline_harness_command();
    sushline_command.env("SUSHLINE_INPUTRC", inputrc);
    sushline_command.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline_command.env("SUSHLINE_HISTORY", history.join("\n"));
    sushline_command.env("SUSHLINE_HISTORY_OUT", sushline_path.as_os_str());
    let sushline = run_pty_until(sushline_command, keys, "SUSHLINE_ACCEPTED:");

    let bash_history = fs::read(&bash_path);
    let sushline_history = fs::read(&sushline_path);
    let context = format!(
        "keys={keys:?}\ninputrc={inputrc}\nseed={history:?}\n\
         bash={bash}\nsushline={sushline}\n\
         bash history={bash_history:?}\nsushline history={sushline_history:?}"
    );
    assert_eq!(
        accepted_line(&bash).as_deref(),
        Some(expected_accepted),
        "unexpected Bash accepted buffer: {context}"
    );
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some(expected_accepted),
        "unexpected Sushline accepted buffer: {context}"
    );
    let bash_history =
        bash_history.unwrap_or_else(|err| panic!("read Bash history: {err}; {context}"));
    let sushline_history =
        sushline_history.unwrap_or_else(|err| panic!("read Sushline history: {err}; {context}"));
    assert_eq!(
        bash_history.as_slice(),
        expected_bash_history,
        "unexpected Bash saved-history projection: {context}"
    );
    assert_eq!(
        sushline_history.as_slice(),
        expected_sushline_history,
        "unexpected Sushline saved-history projection: {context}"
    );
}

fn assert_sushline_saved_history_projection(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
    expected_accepted: &str,
    expected_history: &[u8],
) {
    let dir = tempfile::tempdir().expect("Sushline history projection tempdir");
    let history_path = dir.path().join("sushline.history");
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", history.join("\n"));
    command.env("SUSHLINE_HISTORY_OUT", history_path.as_os_str());
    let output = run_pty_until(command, keys, "SUSHLINE_ACCEPTED:");
    let saved = fs::read(&history_path)
        .unwrap_or_else(|err| panic!("read Sushline history: {err}; output={output}"));
    let context = format!(
        "keys={keys:?} inputrc={inputrc:?} seed={history:?} output={output} saved={saved:?}"
    );
    assert_eq!(
        accepted_line(&output).as_deref(),
        Some(expected_accepted),
        "unexpected Sushline accepted buffer: {context}"
    );
    assert_eq!(
        saved.as_slice(),
        expected_history,
        "Sushline saved history: {context}"
    );
}

#[test]
fn bash_readline_and_sushline_prefix_search_accepts_older_match() {
    let inputrc = r#"set editing-mode emacs
set keymap emacs-standard
set revert-all-at-newline off
"\e[5~": history-search-backward
"#;
    let history = ["alpha old", "beta", "alpha new"];
    let keys = b"\x10\x05 EDIT\x01\x06\x06\x06\x1b[5~\r";
    let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);
    let context = format!("keys={keys:?} inputrc={inputrc:?} history={history:?}");
    assert_bash_sushline_line(&context, "alpha old", &bash, &sushline);
}

#[test]
fn bash_readline_and_sushline_isearch_entry_saves_edited_history() {
    let backward = "set revert-all-at-newline off\n";
    let forward = "set revert-all-at-newline off\n\"\\C-t\": forward-search-history\n";
    let history = ["alpha old", "beta", "alpha new"];
    // GNU commits the edited entry at isearch entry, before any search or
    // traversal moves away. Both directions and an empty or typed query that
    // ends back on the same line pin that entry-side effect.
    for (inputrc, keys) in [
        (backward, &b"\x10\x05 EDIT\x12\r\r"[..]),
        (backward, &b"\x10\x05 EDIT\x12alp\r\r"[..]),
        (forward, &b"\x10\x05 EDIT\x14\r\r"[..]),
    ] {
        assert_saved_history_projection(
            keys,
            inputrc,
            &history,
            "alpha new EDIT",
            b"alpha old\nbeta\nalpha new EDIT\n",
        );
    }
}

#[test]
fn bash_readline_and_sushline_midline_isearch_entry_saves_edited_history() {
    let inputrc = "set revert-all-at-newline off\n";
    let history = ["alpha old", "beta", "alpha new"];
    // The edit is appended at end of line, but the search starts from byte 1.
    // GNU still commits the edit before choosing the match.
    assert_saved_history_projection(
        b"\x10\x05 EDIT\x01\x06\x12alp\r\r",
        inputrc,
        &history,
        "alpha new EDIT",
        b"alpha old\nbeta\nalpha new EDIT\n",
    );
}

#[test]
fn bash_readline_and_sushline_isearch_query_rubout_keeps_older_match() {
    let inputrc = "set revert-all-at-newline off\n";
    let history = ["alpha old", "beta", "alpha new"];
    // Deleting the last query byte after the match moved off the edited
    // starting entry keeps the older match under GNU.
    assert_saved_history_projection(
        b"\x10\x05 EDIT\x12alp\x12\x7f\x0aZ\r",
        inputrc,
        &history,
        "Zalpha old",
        b"alpha old\nbeta\nalpha new EDIT\n",
    );
}

#[test]
fn bash_readline_and_sushline_isearch_failed_extension_keeps_older_match() {
    let inputrc = "set revert-all-at-newline off\n";
    let history = ["alpha old", "beta", "alpha new"];
    // A failed extension after stepping to the older match must not fall back
    // to the entry the search started on.
    assert_saved_history_projection(
        b"\x10\x05 EDIT\x12alp\x12X\x7f\r\r",
        inputrc,
        &history,
        "alpha old",
        b"alpha old\nbeta\nalpha new EDIT\n",
    );
    assert_saved_history_projection(
        b"\x10\x05 EDIT\x12zz\x7f\x7falp\x12X\x7f\r\r",
        inputrc,
        &history,
        "alpha old",
        b"alpha old\nbeta\nalpha new EDIT\n",
    );
}

#[test]
fn bash_readline_and_sushline_midline_isearch_skips_no_longer_matching_entry() {
    let inputrc = "set revert-all-at-newline off\n";
    let history = ["alpha old", "beta", "alpha new"];
    // Inserting X inside `alpha` removes the query from the edited entry;
    // GNU commits the edit and steps to the older match.
    assert_saved_history_projection(
        b"\x10\x01\x06X\x12alp\r\r",
        inputrc,
        &history,
        "alpha old",
        b"alpha old\nbeta\naXlpha new\n",
    );
}

#[test]
fn bash_readline_and_sushline_prefix_search_reverts_edit_when_enabled() {
    let inputrc = r#"set editing-mode emacs
set keymap emacs-standard
set revert-all-at-newline on
"\e[5~": history-search-backward
"#;
    let history = ["alpha old", "beta", "alpha new"];
    // With the opt-out enabled, the same traversal that otherwise commits
    // the edit instead leaves the saved history entry unmodified.
    let keys = b"\x10\x05 EDIT\x01\x06\x06\x06\x1b[5~\r";
    assert_saved_history_projection(
        keys,
        inputrc,
        &history,
        "alpha old",
        b"alpha old\nbeta\nalpha new\n",
    );
}

/// Pins only the measured traversal-then-interrupt path, not other interrupt
/// or history-commit paths.
fn assert_interrupted_history_projection(inputrc: &str) {
    let dir = tempfile::tempdir().expect("interrupt history projection tempdir");
    let inputrc_path = dir.path().join("inputrc");
    fs::write(&inputrc_path, inputrc).expect("write interrupt history inputrc");
    let bash_path = dir.path().join("bash.history");
    let sushline_path = dir.path().join("sushline.history");
    let seed = ["alpha old", "alpha new"];
    let seed_commands = seed
        .iter()
        .map(|entry| format!("history -s {}", shell_single_quote(entry)))
        .collect::<Vec<_>>()
        .join("; ");

    let mut bash_command = portable_pty::CommandBuilder::new("bash");
    bash_command.env("INPUTRC", inputrc_path.as_os_str());
    bash_command.env("SUSHLINE_HISTORY_OUT", bash_path.as_os_str());
    bash_command.env("HISTFILE", "/dev/null");
    bash_command.env("HISTSIZE", "100");
    bash_command.env("HISTFILESIZE", "100");
    bash_command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; unset HISTTIMEFORMAT HISTCONTROL HISTIGNORE; history -c; {seed_commands}; trap 'history -w "$SUSHLINE_HISTORY_OUT"; printf "SUSHLINE_INTERRUPTED\n"' INT; IFS= read -r -e -p "{READY_PROMPT}" line"#
        ),
    ]);

    let mut sushline_command = sushline_harness_command();
    sushline_command.env("SUSHLINE_INPUTRC", inputrc);
    sushline_command.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline_command.env("SUSHLINE_HISTORY", seed.join("\n"));
    sushline_command.env("SUSHLINE_HISTORY_OUT", sushline_path.as_os_str());
    sushline_command.env("SUSHLINE_SIGINT_POLICY", "interrupted");
    sushline_command.env("SUSHLINE_RERAISE_SIGINT_DEFAULT", "false");

    // Ctrl-P, Ctrl-E, ` EDIT`, Ctrl-P. A rendered-row gate releases Ctrl-C
    // only after the older `alpha old` entry is on screen.
    let before_row: [(&str, &[u8]); 1] = [(READY_PROMPT, b"\x10\x05 EDIT\x10")];
    let old_row = format!("{READY_PROMPT}alpha old");
    let bash = run_pty_steps_until_screen_row(
        bash_command,
        &before_row,
        &old_row,
        b"\x03",
        &[],
        "SUSHLINE_INTERRUPTED",
    );
    let sushline = run_pty_steps_until_screen_row(
        sushline_command,
        &before_row,
        &old_row,
        b"\x03",
        &[],
        "SUSHLINE_INTERRUPTED",
    );

    let expected = b"alpha old\nalpha new EDIT\n";
    let context = format!(
        "inputrc={inputrc}\nbash={bash}\nsushline={sushline}\n\
         bash history={bash_history:?}\nsushline history={sushline_history:?}",
        bash_history = fs::read(&bash_path),
        sushline_history = fs::read(&sushline_path),
    );
    for (editor, output, path) in [
        ("bash", &bash, &bash_path),
        ("sushline", &sushline, &sushline_path),
    ] {
        assert!(
            output.contains("^C"),
            "{editor} did not echo Ctrl-C: {context}"
        );
        assert!(
            output.contains("SUSHLINE_INTERRUPTED"),
            "{editor} did not interrupt: {context}"
        );
        assert!(
            !output.contains("SUSHLINE_ACCEPTED"),
            "{editor} accepted a line: {context}"
        );
        let saved =
            fs::read(path).unwrap_or_else(|err| panic!("read {editor} history: {err}; {context}"));
        assert_eq!(saved.as_slice(), expected, "{editor} history: {context}");
    }
}

#[test]
fn bash_readline_and_sushline_traversal_then_interrupt_saves_edited_history() {
    require_oracle_host();
    for setting in ["on", "off"] {
        assert_interrupted_history_projection(&format!("set revert-all-at-newline {setting}\n"));
    }
}

#[test]
fn bash_and_sushline_prefix_search_restore_only_the_unaccepted_edit() {
    let inputrc = "set revert-all-at-newline off\n\"\\e[5~\": history-search-backward\n";
    let history = ["echo world", "echo hello"];
    let keys = b"\x10\x1bbw\x1b[5~\r";
    assert_saved_history_projection_with_expectations(
        keys,
        inputrc,
        &history,
        "echo world",
        b"echo world\necho whello\n",
        b"echo world\necho hello\n",
    );
}

#[test]
fn sushline_substring_search_restores_an_unaccepted_recalled_edit() {
    let inputrc = "set revert-all-at-newline off\n\"\\C-]\": history-substring-search-backward\n";
    let history = ["echo world", "echo hello"];
    let keys = b"\x10\x1bbw\x1d\r";
    assert_sushline_saved_history_projection(
        keys,
        inputrc,
        &history,
        "echo world",
        b"echo world\necho hello\n",
    );
}

#[test]
fn bash_readline_and_sushline_prefix_search_steps_past_current_entry() {
    let inputrc = r#""\C-]": history-search-backward
"\C-^": history-search-forward"#;
    let history = ["alpha old", "beta", "alpha new"];

    // Starting from `alpha new`, backward prefix search must skip the current
    // entry and find `alpha old`.
    let backward_keys = b"\x10\x01\x0balp\x1d\r";
    let bash = run_bash_readline_with_inputrc_file_and_history(backward_keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(backward_keys, inputrc, &history);
    let context = format!("backward keys={backward_keys:?} history={history:?}");
    assert_bash_sushline_line(&context, "alpha old", &bash, &sushline);

    // Starting from `alpha old`, forward prefix search must skip the current
    // entry and find `alpha new`.
    let forward_keys = b"\x10\x10\x10\x01\x0balp\x1e\r";
    let bash = run_bash_readline_with_inputrc_file_and_history(forward_keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(forward_keys, inputrc, &history);
    let context = format!("forward keys={forward_keys:?} history={history:?}");
    assert_bash_sushline_line(&context, "alpha new", &bash, &sushline);
}

#[test]
fn bash_readline_and_sushline_forward_substring_search_at_end_preserves_edit() {
    let inputrc = r#""\C-o": history-substring-search-forward"#;
    let history = ["needle old", "other", "needle new"];
    // From the end cursor, forward search must not wrap to `needle new`; Up
    // then Down must still restore the typed edit.
    let keys = b"needle\x0f\x10\x0e\r";
    let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);

    let context = format!("keys={keys:?} history={history:?}");
    assert_bash_sushline_line(&context, "needle", &bash, &sushline);
}

#[test]
fn bash_readline_and_sushline_substring_search_skips_selected_match() {
    let history = ["needle old", "needle mid", "needle new"];

    // Forward from the selected oldest matching entry advances to the middle.
    let forward_inputrc = r#""\C-o": history-substring-search-forward"#;
    let forward_keys = b"\x10\x10\x10\x01\x0bneedle\x0f\r";
    let bash =
        run_bash_readline_with_inputrc_file_and_history(forward_keys, forward_inputrc, &history);
    let sushline =
        run_sushline_harness_with_inputrc_and_history(forward_keys, forward_inputrc, &history);
    assert_eq!(
        accepted_line(&bash),
        Some("needle mid".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );

    // Backward from the selected newest matching entry also skips itself.
    let backward_inputrc = r#""\C-o": history-substring-search-backward"#;
    let backward_keys = b"\x10\x01\x0bneedle\x0f\r";
    let bash =
        run_bash_readline_with_inputrc_file_and_history(backward_keys, backward_inputrc, &history);
    let sushline =
        run_sushline_harness_with_inputrc_and_history(backward_keys, backward_inputrc, &history);
    assert_eq!(
        accepted_line(&bash),
        Some("needle mid".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn search_ignore_case_applies_to_history_navigation_commands() {
    if !c_utf8_locale_available() {
        return;
    }

    let locale_env = [("LC_ALL", "C.UTF-8")];
    type SearchCase<'a> = (
        &'a str,
        &'a str,
        &'a [&'a str],
        &'a [u8],
        &'a str,
        u8,
        &'a str,
    );
    let cases: &[SearchCase<'_>] = &[
        (
            r#""\C-o""#,
            "history-search-backward",
            &["ALPHA old"],
            b"",
            "alpha",
            0x0f,
            "ALPHA old",
        ),
        (
            r#""\C-o""#,
            "history-substring-search-backward",
            &["ALPHA old"],
            b"",
            "alpha",
            0x0f,
            "ALPHA old",
        ),
        (
            r#""\C-^""#,
            "history-search-forward",
            &["alpha old", "ALPHA new"],
            b"\x10\x10\x01\x0b",
            "alpha",
            0x1e,
            "ALPHA new",
        ),
        (
            r#""\C-o""#,
            "history-substring-search-forward",
            &["alpha old", "ALPHA new"],
            b"\x10\x10\x01\x0b",
            "alpha",
            0x0f,
            "ALPHA new",
        ),
    ];
    for (binding, command, history, prefix, query, search_key, expected) in cases {
        let inputrc = format!("set search-ignore-case on\n{binding}: {command}");
        let mut keys = prefix.to_vec();
        keys.extend_from_slice(query.as_bytes());
        keys.push(*search_key);
        keys.push(b'\r');
        let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
            &keys,
            &inputrc,
            history,
            &locale_env,
        );
        let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
            &keys,
            &inputrc,
            history,
            &locale_env,
        );
        assert_eq!(
            accepted_line(&bash),
            Some((*expected).to_string()),
            "{command}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some((*expected).to_string()),
            "{command}: {sushline}"
        );
    }
}

#[test]
fn history_navigation_search_is_case_sensitive_by_default() {
    if !c_utf8_locale_available() {
        return;
    }

    // Default `search-ignore-case off` stays case-sensitive, even in a UTF-8
    // locale. Fixture-scoped Bash 5.3 PTY observation, not GNU source proof.
    let locale_env = [("LC_ALL", "C.UTF-8")];
    for (history, query) in [(["ALPHA old"], "alpha"), (["ÄLPHA old"], "älpha")] {
        let history: &[&str] = &history;
        for command in [
            "history-search-backward",
            "history-substring-search-backward",
        ] {
            let inputrc = format!("\"\\C-o\": {command}");
            let mut keys = query.as_bytes().to_vec();
            keys.extend_from_slice(b"\x0f\r");
            let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
                &keys,
                &inputrc,
                history,
                &locale_env,
            );
            let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
                &keys,
                &inputrc,
                history,
                &locale_env,
            );
            assert_eq!(
                accepted_line(&bash),
                Some(query.to_string()),
                "{command} {query}: {bash}"
            );
            assert_eq!(
                accepted_line(&sushline),
                accepted_line(&bash),
                "{command} {query}: bash={bash}\nsushline={sushline}"
            );
        }
    }
}

#[test]
fn history_navigation_forward_search_is_case_sensitive_by_default() {
    if !c_utf8_locale_available() {
        return;
    }

    // Default `search-ignore-case off` stays case-sensitive for forward
    // navigation as well. Fixture-scoped Bash 5.3 PTY observation, not GNU
    // source proof.
    let locale_env = [("LC_ALL", "C.UTF-8")];
    type ForwardCase<'a> = (&'a str, &'a str, &'a [&'a str], &'a [u8], &'a str, u8);
    let cases: &[ForwardCase<'_>] = &[
        (
            "\"\\C-^\"",
            "history-search-forward",
            &["alpha old", "ALPHA new"],
            b"\x10\x10\x01\x0b",
            "alpha",
            0x1e,
        ),
        (
            "\"\\C-o\"",
            "history-substring-search-forward",
            &["alpha old", "ALPHA new"],
            b"\x10\x10\x01\x0b",
            "alpha",
            0x0f,
        ),
        (
            "\"\\C-^\"",
            "history-search-forward",
            &["älpha old", "ÄLPHA new"],
            b"\x10\x10\x01\x0b",
            "älpha",
            0x1e,
        ),
        (
            "\"\\C-o\"",
            "history-substring-search-forward",
            &["älpha old", "ÄLPHA new"],
            b"\x10\x10\x01\x0b",
            "älpha",
            0x0f,
        ),
    ];
    for (binding, command, history, prefix, query, search_key) in cases {
        let inputrc = format!("{binding}: {command}");
        let mut keys = prefix.to_vec();
        keys.extend_from_slice(query.as_bytes());
        keys.push(*search_key);
        keys.push(b'\r');
        let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
            &keys,
            &inputrc,
            history,
            &locale_env,
        );
        let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
            &keys,
            &inputrc,
            history,
            &locale_env,
        );
        assert_eq!(
            accepted_line(&bash),
            Some((*query).to_string()),
            "{command} {query}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{command} {query}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn history_prefix_search_ignore_case_matches_pinned_utf8_fixture() {
    if !c_utf8_locale_available() {
        return;
    }

    // The pinned Readline 8.3 primary and fresh-replica reports agree for this
    // exact fixture; this separately guards the Sushline editor behavior.
    let history = ["ÄLPHA old"];
    let locale_env = [("LC_ALL", "C.UTF-8")];
    let inputrc = "set search-ignore-case on\n\"\\C-o\": history-search-backward";
    let mut keys = "älpha".as_bytes().to_vec();
    keys.extend_from_slice(b"\x0f\r");
    let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
        &keys,
        inputrc,
        &history,
        &locale_env,
    );
    let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
        &keys,
        inputrc,
        &history,
        &locale_env,
    );
    assert_eq!(
        accepted_line(&bash),
        Some("ÄLPHA old".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        Some("ÄLPHA old".to_string()),
        "{sushline}"
    );
}

#[test]
fn history_substring_search_ignore_case_matches_locale_case_in_utf8_locale() {
    if !c_utf8_locale_available() {
        return;
    }

    // Bash 5.3 PTY runtime evidence under C.UTF-8; this does not establish the
    // host's linked Readline version.
    let history = ["ÄLPHA old"];
    let locale_env = [("LC_ALL", "C.UTF-8")];
    let command = "history-substring-search-backward";
    let inputrc = format!("set search-ignore-case on\n\"\\C-o\": {command}");
    let mut keys = "älpha".as_bytes().to_vec();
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
        Some("ÄLPHA old".to_string()),
        "{command}: {bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        Some("ÄLPHA old".to_string()),
        "{command}: {sushline}"
    );
}

#[test]
fn history_navigation_search_ignore_case_matches_locale_case_in_forward_commands() {
    if !c_utf8_locale_available() {
        return;
    }

    // Bash 5.3 PTY runtime evidence under C.UTF-8; this is not source evidence
    // for the host-linked Readline version.
    let locale_env = [("LC_ALL", "C.UTF-8")];
    let history = ["älpha old", "ÄLPHA new"];
    let cases = [
        ("history-search-backward", "history-search-forward"),
        (
            "history-substring-search-backward",
            "history-substring-search-forward",
        ),
    ];
    for (backward, forward) in cases {
        let inputrc =
            format!("set search-ignore-case on\n\"\\C-o\": {backward}\n\"\\C-^\": {forward}");
        // The longer query selects the older lowercase entry; then search
        // forward with `älpha` to the uppercase entry.
        let mut keys = "älpha o".as_bytes().to_vec();
        keys.extend_from_slice(b"\x0f\x01\x0b");
        keys.extend_from_slice("älpha".as_bytes());
        keys.extend_from_slice(b"\x1e\r");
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
            Some("ÄLPHA new".to_string()),
            "{forward}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some("ÄLPHA new".to_string()),
            "{forward}: {sushline}"
        );
    }
}

#[test]
fn search_ignore_case_matches_non_ascii_in_utf8_locale() {
    if !c_utf8_locale_available() {
        return;
    }

    // Direct Readline 8.3 primary and fresh-replica reports agree for this
    // exact fixture; this Bash 5.3/Sushline PTY test guards editor behavior.
    // Readline 8.3 isearch.c uses _rl_mb_strcaseeqn when MB_CUR_MAX > 1.
    let inputrc = "set search-ignore-case on";
    let history = ["ÄLPHA old"];
    let mut keys = vec![0x12];
    keys.extend_from_slice("älpha".as_bytes());
    keys.push(b'\r');
    let locale_env = [("LC_ALL", "C.UTF-8")];
    let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
        &keys,
        inputrc,
        &history,
        &locale_env,
    );
    let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
        &keys,
        inputrc,
        &history,
        &locale_env,
    );

    assert_eq!(
        accepted_line(&bash),
        Some("ÄLPHA old".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        Some("ÄLPHA old".to_string()),
        "{sushline}"
    );
}

#[test]
fn history_forward_incremental_search_ignore_case_matches_pinned_utf8_fixture() {
    if !c_utf8_locale_available() {
        return;
    }

    // Direct Readline 8.3 primary and fresh-replica reports agree for this
    // exact fixture; this separately guards Bash/Sushline editor behavior.
    let history = ["prior", "ÄLPHA old"];
    let locale_env = [("LC_ALL", "C.UTF-8")];
    let inputrc = "set search-ignore-case on\n\"\\C-o\": forward-search-history";
    let mut keys = vec![0x10, 0x10, 0x0f];
    keys.extend_from_slice("älpha".as_bytes());
    keys.extend_from_slice(b"\r\r");
    let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
        &keys,
        inputrc,
        &history,
        &locale_env,
    );
    let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
        &keys,
        inputrc,
        &history,
        &locale_env,
    );
    assert_eq!(
        accepted_line(&bash),
        Some("ÄLPHA old".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        Some("ÄLPHA old".to_string()),
        "{sushline}"
    );
}

#[test]
fn history_incremental_search_matches_pinned_utf8_fixtures() {
    if !c_utf8_locale_available() {
        return;
    }

    // Direct Readline 8.3 primary/fresh-replica fixtures: failed `ss` and
    // `ß`-against-`SS` searches leave the selected line accepted. The C-p
    // cases select `prior`; the C-r cases fail on a single entry and accept
    // an empty line after two newlines.
    let locale_env = [("LC_ALL", "C.UTF-8")];
    for (history, keys, inputrc, expected) in [
        (
            &["prior", "ß entry"][..],
            b"\x10\x10\x0fss\n\n".as_slice(),
            "set search-ignore-case on\n\"\\C-o\": forward-search-history\n",
            "prior",
        ),
        (
            &["ß entry"][..],
            b"\x12ss\x12\n\n".as_slice(),
            "set search-ignore-case on",
            "",
        ),
        (
            &["SS"][..],
            b"\x12\xc3\x9f\n\n".as_slice(),
            "set search-ignore-case on",
            "",
        ),
        (
            &["prior", "SS"][..],
            b"\x10\x10\x0f\xc3\x9f\n\n".as_slice(),
            "set search-ignore-case on\n\"\\C-o\": forward-search-history\n",
            "prior",
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
            keys,
            inputrc,
            history,
            &locale_env,
        );
        let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
            keys,
            inputrc,
            history,
            &locale_env,
        );

        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_string()),
            "{keys:?}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some(expected.to_string()),
            "{keys:?}: {sushline}"
        );
    }
}

#[test]
fn search_ignore_case_matches_measured_utf8_single_scalar_pairs() {
    if !c_utf8_locale_available() {
        return;
    }

    let inputrc = "set search-ignore-case on";
    let locale_env = [("LC_ALL", "C.UTF-8")];
    for (uppercase, lowercase) in [("Ä", "ä"), ("Σ", "σ"), ("K", "k"), ("İ", "i"), ("ẞ", "ß")]
    {
        let history_line = format!("{uppercase} entry");
        let history = [history_line.as_str()];
        let mut keys = vec![0x12];
        keys.extend_from_slice(lowercase.as_bytes());
        keys.push(b'\r');
        let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
            &keys,
            inputrc,
            &history,
            &locale_env,
        );
        let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
            &keys,
            inputrc,
            &history,
            &locale_env,
        );
        assert_eq!(
            accepted_line(&bash),
            Some(history_line.clone()),
            "{uppercase}/{lowercase}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{uppercase}/{lowercase}: bash={bash}\nsushline={sushline}"
        );
    }

    for (entry, query) in [("Σ entry", "ς"), ("ß entry", "ss")] {
        let history = [entry];
        let mut keys = vec![0x12];
        keys.extend_from_slice(query.as_bytes());
        keys.push(b'\r');
        let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
            &keys,
            inputrc,
            &history,
            &locale_env,
        );
        let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
            &keys,
            inputrc,
            &history,
            &locale_env,
        );
        assert_eq!(
            accepted_line(&bash),
            Some(String::new()),
            "{entry}/{query}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{entry}/{query}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[cfg(unix)]
#[test]
fn raw_invalid_history_searches_match_pinned_readline_fixture_bytes() {
    if !c_utf8_locale_available() {
        return;
    }

    // These accepted bytes match the direct Readline 8.3-p6 raw-history
    // fixtures. Keep the invalid byte in the history seed instead of passing
    // it through a UTF-8 string representation.
    let locale_env = [("LC_ALL", "C.UTF-8")];
    for (name, history, keys, inputrc, accepted_hex) in [
        (
            "incremental",
            &b"pre\xffALPHA"[..],
            &b"\x12alpha\n\n"[..],
            "set search-ignore-case on",
            "707265ff414c504841",
        ),
        (
            "prefix",
            &b"ALPHA\xfftail"[..],
            &b"alpha\x0f\n"[..],
            "set search-ignore-case on\n\"\\C-o\": history-search-backward",
            "414c504841ff7461696c",
        ),
    ] {
        let output = run_sushline_harness_with_raw_history_bytes_and_env(
            keys,
            inputrc,
            history,
            &locale_env,
        );
        assert!(
            output.contains(&format!("SUSHLINE_ACCEPTED_HEX:{accepted_hex}")),
            "{name}: expected accepted bytes {accepted_hex}, got {output}"
        );
    }
}

#[test]
fn history_reverse_incremental_search_matches_pinned_c_locale_meta_input_fixture() {
    let inputrc = "set search-ignore-case on";
    let locale_env = [("LC_ALL", "C")];
    let history = ["ÄLPHA old"];
    let keys = b"\x12\xc3\xa4lpha\n\n";
    let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
        keys,
        inputrc,
        &history,
        &locale_env,
    );
    let sushline =
        run_sushline_harness_with_inputrc_and_history_and_env(keys, inputrc, &history, &locale_env);
    // Pinned Readline 8.3 primary and fresh replica accept lpha: meta
    // conversion exits the empty search, rather than testing Unicode folding.
    for (name, output) in [("bash", &bash), ("sushline", &sushline)] {
        assert_eq!(
            accepted_line(output).as_deref(),
            Some("lpha"),
            "{name}={output}"
        );
    }
}

#[test]
fn history_reverse_incremental_search_matches_pinned_c_locale_input_meta_fixture() {
    let inputrc = "set search-ignore-case on\nset convert-meta off\nset input-meta on";
    let locale_env = [("LC_ALL", "C")];
    let history = ["ÄLPHA old"];
    let keys = b"\x12\xc3\xa4lpha\n\n";
    let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
        keys,
        inputrc,
        &history,
        &locale_env,
    );
    let sushline =
        run_sushline_harness_with_inputrc_and_history_and_env(keys, inputrc, &history, &locale_env);
    // Both pinned Readline 8.3 reports leave the empty search and accept
    // the raw query as ordinary input; this does not test Unicode folding.
    for (name, output) in [("bash", &bash), ("sushline", &sushline)] {
        assert_eq!(
            accepted_line(output).as_deref().map(str::as_bytes),
            Some(&b"\xc3\xa4lpha"[..]),
            "{name}={output}"
        );
    }
    assert!(!sushline.contains("failed reverse-i-search"), "{sushline}");
}

#[test]
fn history_reverse_incremental_search_matches_pinned_c_locale_input_meta_ascii_prefix_fixture() {
    let inputrc = "set search-ignore-case on\nset convert-meta off\nset input-meta on";
    let locale_env = [("LC_ALL", "C")];
    let history = ["ÄLPHA old"];
    let keys = b"\x12a\xc3\xa4lpha\n\n";
    let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
        keys,
        inputrc,
        &history,
        &locale_env,
    );
    let sushline =
        run_sushline_harness_with_inputrc_and_history_and_env(keys, inputrc, &history, &locale_env);
    // Both pinned Readline 8.3 reports match ASCII a, then leave search
    // on the first high byte and insert ordinary input at the match start.
    // This fixture does not establish Unicode search behavior.
    for (name, output) in [("bash", &bash), ("sushline", &sushline)] {
        assert_eq!(
            accepted_line(output).as_deref().map(str::as_bytes),
            Some(&b"\xc3\x84LPH\xc3\xa4lphaA old"[..]),
            "{name}={output}"
        );
    }
}

#[test]
fn search_ignore_case_falls_back_to_ascii_in_c_locale() {
    let inputrc = "set search-ignore-case on";
    let locale_env = [("LC_ALL", "C")];
    let history = ["ALPHA old"];
    let keys = b"\x12alpha\r";
    let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
        keys,
        inputrc,
        &history,
        &locale_env,
    );
    let sushline =
        run_sushline_harness_with_inputrc_and_history_and_env(keys, inputrc, &history, &locale_env);
    assert_bash_sushline_line(
        "C locale ASCII search-ignore-case fallback",
        "ALPHA old",
        &bash,
        &sushline,
    );
}

#[test]
fn bash_readline_and_sushline_reverse_search_finds_matches() {
    let history = ["alpha one", "beta", "alpha two"];
    let cwd = tempfile::tempdir().expect("history batch cwd");
    let cases = [
        (b"\x12two\r".as_slice(), "alpha two"),
        (b"\x12alpha\x12\r".as_slice(), "alpha one"),
    ]
    .into_iter()
    .map(|(keys, expected)| {
        BatchedHistoryCase::shared(format!("keys={keys:?}"), keys, expected, None)
    })
    .collect::<Vec<_>>();
    assert_batched_history_cases(cwd.path(), "", &[], &history, &cases);
}

#[test]
fn bash_readline_and_sushline_fetch_same_numbered_history_entry() {
    let inputrc = r#""\C-o": fetch-history"#;
    let history = ["one", "two", "three"];
    let keys = b"\x1b2\x0f\r";
    let bash = run_bash_readline_with_bindings_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);

    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_operate_and_get_next_prefill_same_next_read() {
    let inputrc = r#""\C-o": operate-and-get-next"#;
    let history = ["one", "two", "three"];
    for keys in [b"\x10\x10\x0f\r".as_slice(), b"\x10\x1b1\x0f\r".as_slice()] {
        let bash =
            run_bash_readline_two_reads_with_inputrc_file_and_history(keys, inputrc, &history);
        let sushline =
            run_sushline_harness_two_reads_with_inputrc_and_history(keys, inputrc, &history);

        assert_eq!(
            accepted_numbered_line(&sushline, 1),
            accepted_numbered_line(&bash, 1),
            "keys={keys:?}\nfirst read\nbash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            accepted_numbered_line(&sushline, 2),
            accepted_numbered_line(&bash, 2),
            "keys={keys:?}\nsecond read\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn nonincremental_search_ignore_case_matches_non_ascii_in_utf8_locale() {
    if !c_utf8_locale_available() {
        return;
    }

    let inputrc = r#""\C-o": non-incremental-reverse-search-history
set search-ignore-case on"#;
    let history = ["ÄLPHA old"];
    let mut keys = vec![0x0f];
    keys.extend_from_slice("älpha".as_bytes());
    // The first Enter completes the search; the second accepts the found line.
    keys.extend_from_slice(b"\r\r");
    let locale_env = [("LC_ALL", "C.UTF-8")];
    let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
        &keys,
        inputrc,
        &history,
        &locale_env,
    );
    let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
        &keys,
        inputrc,
        &history,
        &locale_env,
    );

    assert_eq!(
        accepted_line(&bash),
        Some("ÄLPHA old".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        Some("ÄLPHA old".to_string()),
        "{sushline}"
    );
}

#[test]
fn nonincremental_search_ignore_case_repeat_matches_in_utf8_locale() {
    if !c_utf8_locale_available() {
        return;
    }

    let inputrc = r#""\C-o": non-incremental-reverse-search-history
"\C-]": non-incremental-reverse-search-history-again
set search-ignore-case on"#;
    let history = ["ÄLPHA old", "ÄLPHA new"];
    let mut keys = vec![0x0f];
    keys.extend_from_slice("älpha".as_bytes());
    // Execute the newest match, repeat backward to the older match, then accept.
    keys.extend_from_slice(b"\r\x1d\r");
    let locale_env = [("LC_ALL", "C.UTF-8")];
    let bash = run_bash_readline_with_inputrc_file_and_history_and_env(
        &keys,
        inputrc,
        &history,
        &locale_env,
    );
    let sushline = run_sushline_harness_with_inputrc_and_history_and_env(
        &keys,
        inputrc,
        &history,
        &locale_env,
    );

    assert_eq!(
        accepted_line(&bash),
        Some("ÄLPHA old".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_repeat_completed_search_across_reads() {
    // GNU retains the completed non-incremental search across reads: the
    // repeat on the second read finds the older match instead of dinging.
    let inputrc = "\"\\C-o\": non-incremental-reverse-search-history\n\"\\C-]\": non-incremental-reverse-search-history-again";
    let history = ["foo old", "foo new"];
    let keys = b"\x0ffoo\r\r\x1d\r";
    let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_two_reads_with_inputrc_and_history(keys, inputrc, &history);

    assert_eq!(
        accepted_numbered_line(&sushline, 1),
        accepted_numbered_line(&bash, 1),
        "first read\nbash={bash}\nsushline={sushline}"
    );
    assert_eq!(
        accepted_numbered_line(&bash, 1),
        Some("foo new".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_numbered_line(&sushline, 2),
        accepted_numbered_line(&bash, 2),
        "second read\nbash={bash}\nsushline={sushline}"
    );
    assert_eq!(
        accepted_numbered_line(&bash, 2),
        Some("foo old".to_string()),
        "{bash}"
    );
}

#[test]
fn bash_readline_and_sushline_keep_incremental_and_nonincremental_search_memory_separate() {
    let inputrc = r#""\C-o": non-incremental-reverse-search-history
"\C-]": non-incremental-reverse-search-history-again"#;
    let history = ["foo old", "bar old", "foo new", "bar new"];
    let cases = [
        (
            "incremental then empty nonincremental",
            b"\x12foo\r\x0f\r\r".as_slice(),
            "foo new",
            "",
        ),
        (
            "nonincremental then empty incremental repeat",
            b"\x0ffoo\r\r\x12\x12\r".as_slice(),
            "foo new",
            "",
        ),
        (
            "incremental and nonincremental memories survive intervening search",
            b"\x12foo\n\x0fbar\r\r\x12\x12\r".as_slice(),
            "bar old",
            "foo new",
        ),
        (
            "nonincremental repeat keeps its query after incremental search",
            b"\x0ffoo\r\x12bar\r\x1d\r".as_slice(),
            "bar old",
            "foo old",
        ),
    ];

    for (case, keys, expected_first, expected_second) in cases {
        let bash =
            run_bash_readline_two_reads_with_inputrc_file_and_history(keys, inputrc, &history);
        let sushline =
            run_sushline_harness_two_reads_with_inputrc_and_history(keys, inputrc, &history);

        assert_eq!(
            accepted_numbered_line(&bash, 1),
            Some(expected_first.to_string()),
            "{case}: first GNU read\n{bash}"
        );
        assert_eq!(
            accepted_numbered_line(&bash, 2),
            Some(expected_second.to_string()),
            "{case}: second GNU read\n{bash}"
        );
        for read in [1, 2] {
            assert_eq!(
                accepted_numbered_line(&sushline, read),
                accepted_numbered_line(&bash, read),
                "{case}: read {read}\nbash={bash}\nsushline={sushline}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_navigate_after_nonincremental_search() {
    let history = ["foo old", "bar foo", "foo new", "bar new"];
    // Repeating a completed non-incremental search steps past the match it
    // just found; the forward case starts mid-history so it must pass
    // `bar foo` and find `bar new`.
    for (inputrc, keys, expected) in [
        // Correct a query word, then run the search.
        (
            "\"\\C-o\": non-incremental-reverse-search-history",
            b"\x0ffoo bad-word\x17old\r\r".as_slice(),
            "foo old",
        ),
        // Kill the query, cancel with empty backspace and yank into the draft.
        (
            "\"\\C-o\": non-incremental-reverse-search-history",
            b"draft\x0f text\x15\x7f\x19\r".as_slice(),
            "draft text",
        ),
        // Returning from the newest match restores the unsaved edit and undo.
        (
            "\"\\C-o\": non-incremental-reverse-search-history",
            b"draft\x01X\x0fbar\r\x0e\x1f\r".as_slice(),
            "draft",
        ),
        (
            "\"\\C-o\": non-incremental-reverse-search-history\n\"\\C-]\": non-incremental-reverse-search-history-again",
            b"\x10\x0f^foo\r\x1d\r".as_slice(),
            "foo old",
        ),
        (
            "\"\\C-o\": non-incremental-forward-search-history\n\"\\C-]\": non-incremental-forward-search-history-again",
            b"\x10\x10\x10\x10\x0fbar\r\x1d\r".as_slice(),
            "bar new",
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);

        let context = format!("inputrc={inputrc:?} keys={keys:?}");
        assert_bash_sushline_line(&context, expected, &bash, &sushline);
    }
}

#[test]
fn bash_readline_and_sushline_recall_incremental_query_on_empty_repeat() {
    // GNU recalls the previous completed incremental search when repeating
    // with an empty query on a later read; the recalled query then searches
    // inclusively from the cursor like a fresh search.
    // Forward repeat uses C-o (bound to forward-search-history): a raw
    // Ctrl-S would freeze PTY output via XOFF flow control. The forward
    // case starts mid-history so the recalled query finds a newer match.
    let inputrc = r#""\C-o": forward-search-history"#;
    let history = ["foo old", "bar old", "foo new", "bar new"];
    for (keys, second) in [
        (b"\x12foo\r\x12\x12\r".as_slice(), "foo new"),
        (b"\x12foo\r\x10\x10\x10\x0f\x0f\r".as_slice(), "foo new"),
    ] {
        let bash =
            run_bash_readline_two_reads_with_inputrc_file_and_history(keys, inputrc, &history);
        let sushline =
            run_sushline_harness_two_reads_with_inputrc_and_history(keys, inputrc, &history);

        assert_eq!(
            accepted_numbered_line(&bash, 1),
            Some("foo new".to_string()),
            "first read\nbash={bash}"
        );
        assert_eq!(
            accepted_numbered_line(&sushline, 1),
            accepted_numbered_line(&bash, 1),
            "first read\nbash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            accepted_numbered_line(&bash, 2),
            Some(second.to_string()),
            "second read\nbash={bash}"
        );
        assert_eq!(
            accepted_numbered_line(&sushline, 2),
            accepted_numbered_line(&bash, 2),
            "second read\nbash={bash}\nsushline={sushline}"
        );
    }
}
