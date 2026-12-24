//! Completion listing, paging, menu completion, and delete-char-or-list cases.

use super::*;

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_pack_completion_columns_at_width_boundary() {
    // Bash 5.3 PTY runtime evidence only: this 100-column fixture checks the
    // exact 20/21 display-width boundary and the two observed row orders.
    let dir = tempfile::tempdir().expect("temp completion directory");
    let candidates = (1..=12)
        .map(|index| format!("alpha-{index:02}"))
        .collect::<Vec<_>>();
    for candidate in &candidates {
        fs::write(dir.path().join(candidate), "").expect("write completion fixture");
    }
    let size = pty_size(24, 100);
    let prompt = format!("{READY_PROMPT}{}/a", dir.path().display());

    for width in [20, 21] {
        for horizontal in [true, false] {
            let horizontal_setting = if horizontal { "on" } else { "off" };
            let inputrc = format!(
                "\"\\C-o\": possible-filename-completions\nset completion-query-items 0\nset page-completions off\nset print-completions-horizontally {horizontal_setting}\nset completion-display-width {width}"
            );
            let keys = format!("{}/a\x0f\r", dir.path().display());
            let bash = run_bash_readline_with_inputrc_file_and_env_and_size(
                keys.as_bytes(),
                &inputrc,
                &[],
                size,
            );
            let sushline = run_sushline_harness_with_size(keys.as_bytes(), &inputrc, &[], size);

            let expected = match (width, horizontal) {
                (20, _) => candidates
                    .iter()
                    .map(|candidate| vec![candidate.clone()])
                    .collect::<Vec<_>>(),
                (21, true) => candidates
                    .chunks(2)
                    .map(|row| row.to_vec())
                    .collect::<Vec<_>>(),
                (21, false) => (0..6)
                    .map(|row| vec![candidates[row].clone(), candidates[row + 6].clone()])
                    .collect::<Vec<_>>(),
                _ => unreachable!(),
            };
            for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
                assert_eq!(
                    visible_completion_listing_tokens(output, &prompt, 100),
                    expected,
                    "width={width}, horizontal={horizontal_setting}, implementation={implementation}\n{output}"
                );
                assert!(
                    !output.contains("Display all 12 possibilities?"),
                    "{output}"
                );
                assert!(!output.contains("--More--"), "{output}");
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_query_completion_items_at_measured_boundaries() {
    // Bash 5.3 PTY runtime observations, not Readline source proof: one
    // candidate at threshold 1 does not query, while two at threshold 2 do.
    // Both the default and explicit-on page-completions settings were measured.
    for (candidate_names, threshold, should_query) in [
        (&["alpha"][..], 1, false),
        (&["alpha", "alpine"][..], 2, true),
    ] {
        let dir = tempfile::tempdir().expect("temp completion directory");
        for name in candidate_names {
            fs::write(dir.path().join(name), "").expect("write completion fixture");
        }

        for page_setting in ["", "\nset page-completions on"] {
            let inputrc = format!(
                "\"\\C-o\": possible-filename-completions\nset completion-query-items {threshold}{page_setting}"
            );
            let keys = b"a\x0fn\r";
            let bash =
                run_bash_readline_with_inputrc_file_and_env_in_dir(keys, &inputrc, &[], dir.path());
            let sushline =
                run_sushline_harness_with_inputrc_and_env_in_dir(keys, &inputrc, &[], dir.path());
            let query = format!("Display all {} possibilities?", candidate_names.len());

            for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
                assert_eq!(
                    output.contains(&query),
                    should_query,
                    "expected query={should_query}, candidates={candidate_names:?}, threshold={threshold}, page-setting={page_setting:?}, implementation={implementation}\n{output}"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_page_filename_completions_at_narrow_terminal_size() {
    // Bash 5.3 / Readline 8.3 and Sushline show seven one-column rows before
    // the pager at 8x40, or all ten with paging disabled. This is fixture-scoped.
    let dir = tempfile::tempdir().expect("temp completion directory");
    let candidates = (1..=10)
        .map(|index| format!("alpha-long-completion-item-{index:02}"))
        .collect::<Vec<_>>();
    for candidate in &candidates {
        fs::write(dir.path().join(candidate), "").expect("write completion fixture");
    }

    let size = pty_size(8, 40);
    let mut expected_page = candidates[..7].to_vec();
    expected_page.push("--More--".to_owned());
    for page_completions in ["on", "off"] {
        let pager_visible = page_completions == "on";
        let mut inputrc = format!(
            "\"\\C-o\": possible-filename-completions\nset completion-query-items 0\nset print-completions-horizontally off\nset page-completions {page_completions}"
        );
        if pager_visible {
            inputrc.push_str("\nset bell-style audible");
        }

        let (bash, _bash_inputrc_dir) = bash_readline_with_inputrc_and_env_command(&inputrc, &[]);
        let mut sushline = sushline_harness_command();
        sushline.env("SUSHLINE_INPUTRC", &inputrc);
        sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
        sushline.env("SUSHLINE_HISTORY", "");

        for (implementation, command) in [("bash", bash), ("sushline", sushline)] {
            // A relative prefix keeps the input on one row. At the pager, `z`
            // rings without advancing or dismissing the page. Wait for that
            // acknowledgement so even repaint bytes after `--More--` count.
            let (raw, first_page_end) = if pager_visible {
                let (raw, end) = run_pty_steps_with_final_checkpoint(
                    command,
                    &[
                        (READY_PROMPT, b"./al\x0f"),
                        ("--More--", b"z"),
                        ("\x07", b"q\r"),
                    ],
                    dir.path(),
                    size,
                );
                (raw, Some(end))
            } else {
                let raw = run_pty_steps_in_dir_with_size_raw_until_count(
                    command,
                    &[(READY_PROMPT, b"./al\x0fq\r")],
                    dir.path(),
                    size,
                    "SUSHLINE_ACCEPTED:",
                    1,
                    PTY_HANG_BOUND,
                );
                (raw, None)
            };
            let output = String::from_utf8_lossy(&raw);
            assert_eq!(
                output.contains("--More--"),
                pager_visible,
                "page-completions={page_completions}, implementation={implementation}\n{output}"
            );
            let columns = size.cols.into();
            if let Some(end) = first_page_end {
                let mut screen = Screen::new(size.rows.into(), columns);
                screen.feed(&raw[..end]);
                assert_eq!(
                    screen.rows_text(),
                    expected_page,
                    "first page: implementation={implementation}\n{output:?}"
                );
                assert_eq!(
                    accepted_line(&output).as_deref(),
                    Some("./al"),
                    "{output:?}"
                );
            } else {
                assert_eq!(
                    visible_completion_listing_rows(&output, READY_PROMPT, columns),
                    candidates,
                    "unpaged listing: implementation={implementation}\n{output}"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_pin_completion_pager_response_keys() {
    require_oracle_host();
    let root = tempfile::tempdir().expect("pager key root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("pager key cwd");
    for index in 1..=40 {
        fs::write(
            cwd.join(format!("alpha-long-completion-item-{index:02}")),
            b"",
        )
        .expect("write pagination candidate");
    }
    let home = root.path().join("home");
    fs::create_dir(&home).expect("pager key home");
    let inputrc = r#""\C-o": possible-filename-completions
set completion-query-items 0
set print-completions-horizontally off
set page-completions on"#;
    let size = pty_size(8, 40);
    let line = format!("{}/al", cwd.display());
    let completion_keys = format!("{line}\x0f");

    for (label, answer, bells, more, highest) in [
        ("space", b" q\r".as_slice(), 0, 2, 14),
        ("y", b"yq\r".as_slice(), 0, 2, 14),
        ("Y", b"Yq\r".as_slice(), 0, 2, 14),
        ("tab", b"\tq\r".as_slice(), 1, 1, 7),
        ("CR", b"\rq\r".as_slice(), 0, 2, 8),
        ("z", b"zq\r".as_slice(), 1, 1, 7),
        ("ctrl_g", b"\x07\r".as_slice(), 1, 1, 7),
    ] {
        let steps = [
            (READY_PROMPT, completion_keys.as_bytes()),
            ("--More--", answer),
        ];

        let (bash, _bash_inputrc_dir) = bash_readline_with_inputrc_and_history_env_command(
            inputrc,
            &home,
            &root.path().join("history"),
        );
        let mut sushline = sushline_harness_command();
        sushline.env("SUSHLINE_INPUTRC", inputrc);
        sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
        sushline.env("SUSHLINE_HISTORY", "");

        for (name, command) in [("Bash", bash), ("Sushline", sushline)] {
            let output = run_pty_steps_with_size_until(command, &steps, size, "SUSHLINE_ACCEPTED:");
            let context = format!("{name} answer={label}: {output}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(line.as_str()),
                "{context}"
            );
            assert_eq!(bell_count(&output), bells, "{context}");
            assert_eq!(output.matches("--More--").count(), more, "{context}");
            let mut shown = 0;
            for index in 1..=40 {
                if output.contains(&format!("alpha-long-completion-item-{index:02}")) {
                    shown = index;
                }
            }
            assert_eq!(shown, highest, "{context}");
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_compare_resize_during_completion_pagination() {
    // The pinned Bash fixture redraws the input prompt after this resize, but
    // that alone is not proof it exited the pager: q is still a pager response.
    // Both editors page once after the resize; compare accepted lines, not
    // redraw bytes.

    require_oracle_host();
    let root = tempfile::tempdir().expect("completion pagination resize root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("create completion pagination resize cwd");
    // Leave one candidate for a second page after the terminal shrinks.
    for index in 1..=12 {
        fs::write(
            cwd.join(format!("alpha-long-completion-item-{index:02}")),
            b"",
        )
        .expect("write pagination candidate");
    }
    let home = root.path().join("home");
    fs::create_dir(&home).expect("create completion pagination resize HOME");
    let inputrc = r#""\C-o": possible-filename-completions
set completion-query-items 0
set print-completions-horizontally off
set page-completions on"#;
    let initial_size = pty_size(8, 40);
    let resized_size = pty_size(5, 32);
    let keys = format!("{}/al\x0f", cwd.display());
    let steps = [(READY_PROMPT, keys.as_bytes())];

    let (bash, _bash_inputrc_dir) = bash_readline_with_inputrc_and_history_env_command(
        inputrc,
        &home,
        &root.path().join("history"),
    );
    let bash = run_pty_steps_then_resize_until(
        bash,
        &steps,
        &cwd,
        initial_size,
        PtyResizeAction {
            marker: "--More--",
            size: resized_size,
            post_resize_marker: Some(READY_PROMPT),
            after_keys: b" q\r",
        },
        "SUSHLINE_ACCEPTED:",
    );

    let mut sushline = sushline_harness_command();
    sushline.env("SUSHLINE_INPUTRC", inputrc);
    sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline.env("SUSHLINE_HISTORY", "");
    let sushline = run_pty_steps_then_resize_until(
        sushline,
        &steps,
        &cwd,
        initial_size,
        PtyResizeAction {
            marker: "--More--",
            size: resized_size,
            post_resize_marker: None,
            after_keys: b" q\r",
        },
        "SUSHLINE_ACCEPTED:",
    );

    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "completion-pagination resize behavior differs\nBash: {bash:?}\nSushline: {sushline:?}"
    );
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_abbreviate_normal_and_hidden_completion_prefixes() {
    // Bash 5.3 PTY runtime evidence for these four names and threshold 4 only;
    // this is not Readline source proof or a claim about other names/thresholds.
    let dir = tempfile::tempdir().expect("tempdir");
    for name in [
        "longprefix-alpha",
        "longprefix-beta",
        ".longprefix-alpha",
        ".longprefix-beta",
    ] {
        fs::write(dir.path().join(name), "").expect("write completion fixture");
    }
    let inputrc = r#""\C-o": possible-filename-completions
set completion-query-items 999
set completion-prefix-display-length 4"#;

    for (prefix, candidates) in [
        ("longprefix-", ["...alpha", "...beta"]),
        (".longprefix-", ["...alpha", "...beta"]),
    ] {
        let typed = format!("{}/{prefix}\x0f\r", dir.path().display());
        let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);

        for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
            for candidate in candidates {
                assert!(
                    output.contains(candidate),
                    "missing abbreviated candidate {candidate:?}, prefix={prefix:?}, implementation={implementation}\n{output}"
                );
            }
        }
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "prefix={prefix:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_cycle_same_menu_completion_items() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("alpha"), "").expect("write alpha fixture");
    fs::write(dir.path().join("alpine"), "").expect("write alpine fixture");
    for (inputrc, typed) in [
        (
            r#""\C-o": menu-complete"#,
            format!("{}/al\x0f\x0f\x0f\r", dir.path().display()),
        ),
        (
            r#""\C-o": menu-complete-backward"#,
            format!("{}/al\x0f\r", dir.path().display()),
        ),
        (
            r#""\C-o": old-menu-complete"#,
            format!("{}/al\x0f\r", dir.path().display()),
        ),
    ] {
        let bash = run_bash_readline_with_bindings(typed.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "inputrc={inputrc:?}\ntyped={typed:?}\nbash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bell_count(&bash),
            "inputrc={inputrc:?}\ntyped={typed:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_menu_completion_numeric_exhaustion_matches_bash_5_3() {
    struct Case {
        name: &'static str,
        argument: &'static [u8],
        expected: &'static str,
        bells: usize,
    }

    let forward = [
        Case {
            name: "plain",
            argument: b"",
            expected: "alpha X",
            bells: 0,
        },
        Case {
            name: "one",
            argument: b"\x1b1",
            expected: "alpha X",
            bells: 0,
        },
        Case {
            name: "two",
            argument: b"\x1b2",
            expected: "alpine X",
            bells: 0,
        },
        Case {
            name: "three",
            argument: b"\x1b3",
            expected: "alpX",
            bells: 1,
        },
        Case {
            name: "four",
            argument: b"\x1b4",
            expected: "alpha X",
            bells: 0,
        },
        Case {
            name: "five",
            argument: b"\x1b5",
            expected: "alpine X",
            bells: 0,
        },
        Case {
            name: "zero",
            argument: b"\x1b0",
            expected: "alpX",
            bells: 1,
        },
        Case {
            name: "negative_one",
            argument: b"\x1b-1",
            expected: "alpine X",
            bells: 0,
        },
        Case {
            name: "negative_two",
            argument: b"\x1b-2",
            expected: "alpha X",
            bells: 0,
        },
    ];
    let backward = [
        Case {
            name: "plain",
            argument: b"",
            expected: "alpine X",
            bells: 0,
        },
        Case {
            name: "one",
            argument: b"\x1b1",
            expected: "alpine X",
            bells: 0,
        },
        Case {
            name: "two",
            argument: b"\x1b2",
            expected: "alpha X",
            bells: 0,
        },
        Case {
            name: "three",
            argument: b"\x1b3",
            expected: "alpX",
            bells: 1,
        },
        Case {
            name: "four",
            argument: b"\x1b4",
            expected: "alpine X",
            bells: 0,
        },
        Case {
            name: "five",
            argument: b"\x1b5",
            expected: "alpha X",
            bells: 0,
        },
        Case {
            name: "zero",
            argument: b"\x1b0",
            expected: "alpX",
            bells: 1,
        },
        Case {
            name: "negative_one",
            argument: b"\x1b-1",
            expected: "alpha X",
            bells: 0,
        },
        Case {
            name: "negative_two",
            argument: b"\x1b-2",
            expected: "alpine X",
            bells: 0,
        },
    ];
    let old = [
        Case {
            name: "plain",
            argument: b"",
            expected: "alpha X",
            bells: 0,
        },
        Case {
            name: "one",
            argument: b"\x1b1",
            expected: "alpha X",
            bells: 0,
        },
        Case {
            name: "two",
            argument: b"\x1b2",
            expected: "alpine X",
            bells: 0,
        },
        Case {
            name: "three",
            argument: b"\x1b3",
            expected: "alX",
            bells: 1,
        },
        Case {
            name: "four",
            argument: b"\x1b4",
            expected: "alpha X",
            bells: 0,
        },
        Case {
            name: "five",
            argument: b"\x1b5",
            expected: "alpine X",
            bells: 0,
        },
        Case {
            name: "zero",
            argument: b"\x1b0",
            expected: "alX",
            bells: 1,
        },
        Case {
            name: "negative_one",
            argument: b"\x1b-1",
            expected: "alpine X",
            bells: 0,
        },
        Case {
            name: "negative_two",
            argument: b"\x1b-2",
            expected: "alpha X",
            bells: 0,
        },
    ];

    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("alpha"), "").expect("write alpha");
    fs::write(dir.path().join("alpine"), "").expect("write alpine");
    let typed = format!("{}/al", dir.path().display());
    let path_prefix = format!("{}/", dir.path().display());
    let inputrc_dir = tempfile::tempdir().expect("inputrc tempdir");
    let inputrc_path = inputrc_dir.path().join("inputrc");

    for (command, cases) in [
        ("menu-complete", &forward[..]),
        ("menu-complete-backward", &backward[..]),
        ("old-menu-complete", &old[..]),
    ] {
        let inputrc = format!("\"\\C-o\": {command}");
        let batched_cases = cases
            .iter()
            .map(|case| {
                let mut keys = typed.as_bytes().to_vec();
                keys.extend_from_slice(case.argument);
                keys.extend_from_slice(b"\x0fX\r");
                let mut expected = path_prefix.as_bytes().to_vec();
                expected.extend_from_slice(case.expected.as_bytes());
                BatchedCase {
                    context: format!("{command}/{}", case.name),
                    bash_keys: keys.clone(),
                    sushline_keys: keys,
                    expected,
                }
            })
            .collect::<Vec<_>>();
        let shared_cases = batched_cases
            .iter()
            .zip(cases)
            .map(|(batch, case)| BatchedReadCase {
                context: &batch.context,
                bash_keys: &batch.bash_keys,
                sushline_keys: &batch.sushline_keys,
                expected: &batch.expected,
                expected_bells: Some(case.bells),
            })
            .collect::<Vec<_>>();
        assert_batched_read_cases(
            dir.path(),
            &inputrc_path,
            &inputrc,
            &[],
            "",
            BatchedBashCapture::Accepted,
            &shared_cases,
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_repeated_menu_prefix_exhaustion_rings_once_per_action() {
    let cases: &[(&str, &[u8], &str)] = &[
        ("menu-complete", b"\x1b3", "alpX"),
        ("menu-complete", b"\x1b0", "alpX"),
        ("menu-complete-backward", b"\x1b3", "alpX"),
        ("menu-complete-backward", b"\x1b0", "alpX"),
        ("old-menu-complete", b"\x1b3", "alX"),
        ("old-menu-complete", b"\x1b0", "alX"),
    ];
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("alpha"), "").expect("write alpha");
    fs::write(dir.path().join("alpine"), "").expect("write alpine");
    let typed = format!("{}/al", dir.path().display());
    let path_prefix = format!("{}/", dir.path().display());

    for (command, argument, expected) in cases {
        let inputrc = format!("\"\\C-o\": {command}");
        let mut keys = typed.as_bytes().to_vec();
        keys.extend_from_slice(argument);
        keys.push(0x0f);
        keys.extend_from_slice(argument);
        keys.extend_from_slice(b"\x0fX\r");
        let bash = run_bash_readline_with_bindings(&keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(&keys, &inputrc);
        let tail = |output: &str| {
            accepted_line(output)
                .and_then(|line| line.strip_prefix(&path_prefix).map(str::to_owned))
        };
        assert_eq!(tail(&bash).as_deref(), Some(*expected), "{command} Bash");
        assert_eq!(
            tail(&sushline).as_deref(),
            Some(*expected),
            "{command} Sushline"
        );
        assert_eq!(bell_count(&bash), 2, "{command} Bash");
        assert_eq!(bell_count(&sushline), 2, "{command} Sushline");
    }
}

#[cfg(unix)]
#[test]
fn multi_match_menu_actions_skip_suffix_only_after_exact_prefix_like_bash_5_3() {
    // Runtime-only Bash 5.3 observations for forward, backward, and old menu
    // actions; selected candidates are deliberately first/last in sorted fixtures.
    let quotes = [
        ("single", b"'".as_slice(), b'\''),
        ("double", b"\"".as_slice(), b'\"'),
    ];
    let root = tempfile::tempdir().expect("temp completion root");
    let home = root.path().join("home");
    fs::create_dir(&home).expect("create fixture HOME");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    let inputrc_path = root.path().join("inputrc");
    for (command, filenames, expected_candidate, exact_prefix, case_different_prefix) in [
        (
            "menu-complete",
            ["safe-Alpha", "safe-Alpine"],
            "safe-Alpha",
            b"safe-Al".as_slice(),
            b"safe-al".as_slice(),
        ),
        (
            "menu-complete-backward",
            ["safe-Zph0", "safe-Zpha"],
            "safe-Zpha",
            b"safe-Z".as_slice(),
            b"safe-z".as_slice(),
        ),
        (
            "old-menu-complete",
            ["safe-Alpha", "safe-Alpine"],
            "safe-Alpha",
            b"safe-Al".as_slice(),
            b"safe-al".as_slice(),
        ),
    ] {
        let cwd = root.path().join(command);
        fs::create_dir(&cwd).expect("create fixture cwd");
        for filename in filenames {
            fs::write(cwd.join(filename), b"").expect("write fixture file");
        }
        let prefixes = [
            ("exact", exact_prefix, true),
            ("case-different", case_different_prefix, false),
        ];

        for ignore_case in ["off", "on"] {
            for skip_completed_text in ["off", "on"] {
                let inputrc = format!(
                    "\"\\C-o\": {command}\nset completion-ignore-case {ignore_case}\nset skip-completed-text {skip_completed_text}\nset menu-complete-display-prefix off\nset show-all-if-ambiguous off\nset page-completions off\nset completion-query-items 999"
                );
                let mut batched_cases = Vec::new();
                for (quote_name, opening, closing) in &quotes {
                    for (prefix_name, prefix, exact_prefix) in &prefixes {
                        if !exact_prefix && ignore_case == "off" {
                            continue;
                        }
                        let mut line = b"echo ".to_vec();
                        line.extend_from_slice(opening);
                        line.extend_from_slice(prefix);
                        line.extend_from_slice(b"pha");
                        line.push(*closing);
                        let mut bash_keys = line.clone();
                        let mut sushline_keys = line;
                        for _ in 0..4 {
                            bash_keys.push(0x02);
                            sushline_keys.push(0x02);
                        }
                        bash_keys.extend_from_slice(b"\x0f\x07\r");
                        sushline_keys.extend_from_slice(b"\x0f\r");

                        let mut expected = b"echo ".to_vec();
                        expected.extend_from_slice(opening);
                        expected.extend_from_slice(expected_candidate.as_bytes());
                        if skip_completed_text == "off" || !exact_prefix {
                            expected.extend_from_slice(b"pha");
                        }
                        expected.push(*closing);
                        batched_cases.push(BatchedCase {
                            context: format!(
                                "multi-match {command} suffix quote={quote_name} prefix={prefix_name} ignore-case={ignore_case} skip={skip_completed_text}"
                            ),
                            bash_keys,
                            sushline_keys,
                            expected,
                        });
                    }
                }
                let shared_cases = batched_cases
                    .iter()
                    .map(|batch| BatchedReadCase {
                        context: &batch.context,
                        bash_keys: &batch.bash_keys,
                        sushline_keys: &batch.sushline_keys,
                        expected: &batch.expected,
                        expected_bells: Some(0),
                    })
                    .collect::<Vec<_>>();
                assert_batched_read_cases(
                    &cwd,
                    &inputrc_path,
                    &inputrc,
                    &env,
                    "set +H",
                    BatchedBashCapture::BeforeAccept,
                    &shared_cases,
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn single_match_menu_actions_preserve_case_insensitive_suffix_like_bash_5_3() {
    // Runtime-only Bash 5.3 observations for these menu actions, quote forms,
    // prefix spellings, and option combinations; not source proof.
    let quotes = [
        ("single", b"'".as_slice(), b'\''),
        ("double", b"\"".as_slice(), b'\"'),
    ];
    let prefixes = [
        ("exact", b"safe-Al".as_slice(), true),
        ("case-different", b"safe-al".as_slice(), false),
    ];
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path().join("cwd");
    let home = root.path().join("home");
    fs::create_dir(&cwd).expect("create fixture cwd");
    fs::create_dir(&home).expect("create fixture HOME");
    fs::write(cwd.join("safe-Alpha"), b"").expect("write fixture file");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    let inputrc_path = root.path().join("inputrc");
    for command in [
        "menu-complete",
        "menu-complete-backward",
        "old-menu-complete",
    ] {
        for ignore_case in ["off", "on"] {
            for skip_completed_text in ["off", "on"] {
                let inputrc = format!(
                    "\"\\C-o\": {command}\nset completion-ignore-case {ignore_case}\nset skip-completed-text {skip_completed_text}\nset menu-complete-display-prefix off\nset show-all-if-ambiguous off\nset page-completions off\nset completion-query-items 999"
                );
                let mut batched_cases = Vec::new();
                for (quote_name, opening, closing) in &quotes {
                    for (prefix_name, prefix, exact_prefix) in &prefixes {
                        if !exact_prefix && ignore_case == "off" {
                            continue;
                        }
                        let mut line = b"echo ".to_vec();
                        line.extend_from_slice(opening);
                        line.extend_from_slice(prefix);
                        line.extend_from_slice(b"pha");
                        line.push(*closing);
                        let mut bash_keys = line.clone();
                        let mut sushline_keys = line;
                        for _ in 0..4 {
                            bash_keys.push(0x02);
                            sushline_keys.push(0x02);
                        }
                        bash_keys.extend_from_slice(b"\x0f\x07\r");
                        sushline_keys.extend_from_slice(b"\x0f\r");

                        let mut expected = b"echo ".to_vec();
                        expected.extend_from_slice(opening);
                        expected.extend_from_slice(b"safe-Alpha");
                        if skip_completed_text == "off" || !exact_prefix {
                            expected.extend_from_slice(b"pha");
                        }
                        expected.push(*closing);
                        batched_cases.push(BatchedCase {
                            context: format!(
                                "single-match {command} suffix quote={quote_name} prefix={prefix_name} ignore-case={ignore_case} skip={skip_completed_text}"
                            ),
                            bash_keys,
                            sushline_keys,
                            expected,
                        });
                    }
                }
                let shared_cases = batched_cases
                    .iter()
                    .map(|batch| BatchedReadCase {
                        context: &batch.context,
                        bash_keys: &batch.bash_keys,
                        sushline_keys: &batch.sushline_keys,
                        expected: &batch.expected,
                        expected_bells: Some(0),
                    })
                    .collect::<Vec<_>>();
                assert_batched_read_cases(
                    &cwd,
                    &inputrc_path,
                    &inputrc,
                    &env,
                    "set +H",
                    BatchedBashCapture::BeforeAccept,
                    &shared_cases,
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn menu_completion_appends_quoted_filename_separators_like_bash_5_3() {
    // Runtime-only Bash 5.3 observations for these filenames, including leading
    // #/~, quote forms, cursor positions, and the first menu-completion action.
    struct Case {
        line: &'static [u8],
        left_count: usize,
        expected: &'static [u8],
    }
    let cases = [
        Case {
            line: b"echo plain-Al",
            left_count: 0,
            expected: b"echo plain-Alpha ",
        },
        Case {
            line: b"echo 'plain-Al'",
            left_count: 1,
            expected: b"echo 'plain-Alpha'",
        },
        Case {
            line: b"echo \"plain-Al\"",
            left_count: 1,
            expected: b"echo \"plain-Alpha\"",
        },
        Case {
            line: b"echo 'space A'",
            left_count: 1,
            expected: b"echo 'space Alpha' ",
        },
        Case {
            line: b"echo \"space A\"",
            left_count: 1,
            expected: b"echo \"space Alpha\" ",
        },
        Case {
            line: b"echo 'meta;Al'",
            left_count: 1,
            expected: b"echo 'meta;Alpha' ",
        },
        Case {
            line: b"echo \"meta;Al\"",
            left_count: 1,
            expected: b"echo \"meta;Alpha\" ",
        },
        Case {
            line: b"echo 'only-Al'",
            left_count: 1,
            expected: b"echo 'only-Alpha'",
        },
        Case {
            line: b"echo \"only-Al\"",
            left_count: 1,
            expected: b"echo \"only-Alpha\"",
        },
        Case {
            line: b"echo 'solo space A'",
            left_count: 1,
            expected: b"echo 'solo space Alpha' ",
        },
        Case {
            line: b"echo \"solo space A\"",
            left_count: 1,
            expected: b"echo \"solo space Alpha\" ",
        },
        Case {
            line: b"echo '#sa'",
            left_count: 1,
            expected: b"echo '#safe-alpha' ",
        },
        Case {
            line: b"echo \"#sa\"",
            left_count: 1,
            expected: b"echo \"#safe-alpha\" ",
        },
        Case {
            line: b"echo '~sa'",
            left_count: 1,
            expected: b"echo '~safe-alpha' ",
        },
        Case {
            line: b"echo \"~sa\"",
            left_count: 1,
            expected: b"echo \"~safe-alpha\" ",
        },
    ];
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path().join("cwd");
    let home = root.path().join("home");
    fs::create_dir(&cwd).expect("create fixture cwd");
    fs::create_dir(&home).expect("create fixture HOME");
    for name in [
        "plain-Alpha",
        "plain-Alpine",
        "space Alpha",
        "space Alpine",
        "meta;Alpha",
        "meta;Alpine",
        "only-Alpha",
        "solo space Alpha",
        "#safe-alpha",
        "#same-alpha",
        "~safe-alpha",
        "~same-alpha",
    ] {
        fs::write(cwd.join(name), b"").expect("create fixture file");
    }
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    for skip_completed_text in ["on", "off"] {
        let inputrc = format!(
            "\"\\C-o\": menu-complete\nset skip-completed-text {skip_completed_text}\nset menu-complete-display-prefix off\nset show-all-if-ambiguous off\nset page-completions off\nset completion-query-items 999"
        );
        let mut batched_cases = Vec::new();
        for (index, case) in cases.iter().enumerate() {
            let mut bash_keys = case.line.to_vec();
            let mut sushline_keys = case.line.to_vec();
            for _ in 0..case.left_count {
                bash_keys.push(0x02);
                sushline_keys.push(0x02);
            }
            bash_keys.extend_from_slice(b"\x0f\x07\r");
            sushline_keys.extend_from_slice(b"\x0f\r");
            batched_cases.push(BatchedCase {
                context: format!(
                    "quoted menu filename separator skip={skip_completed_text} case={index}"
                ),
                bash_keys,
                sushline_keys,
                expected: case.expected.to_vec(),
            });
        }
        assert_batched_completion_cases(&cwd, &inputrc, &env, "set +H", &batched_cases, Some(0));
    }
}

#[cfg(unix)]
#[test]
fn menu_completion_preserves_existing_quoted_suffixes_like_bash_5_3() {
    // Runtime-only Bash 5.3 observations for these files, cursor offsets, and
    // first menu-completion action; not source proof or a general claim.
    struct Case {
        line: &'static [u8],
        expected_skip_on: &'static [u8],
        expected_skip_off: &'static [u8],
    }
    let cases = [
        Case {
            line: b"echo 'tail-Alpha'",
            expected_skip_on: b"echo 'tail-Alpha'",
            expected_skip_off: b"echo 'tail-Alphapha'",
        },
        Case {
            line: b"echo \"tail-Alpha\"",
            expected_skip_on: b"echo \"tail-Alpha\"",
            expected_skip_off: b"echo \"tail-Alphapha\"",
        },
        Case {
            line: b"echo 'tail space-Alpha'",
            expected_skip_on: b"echo 'tail space-Alpha' ",
            expected_skip_off: b"echo 'tail space-Alpha'pha'",
        },
        Case {
            line: b"echo \"tail space-Alpha\"",
            expected_skip_on: b"echo \"tail space-Alpha\" ",
            expected_skip_off: b"echo \"tail space-Alpha\"pha\"",
        },
        Case {
            line: b"echo 'unique-Alpha'",
            expected_skip_on: b"echo 'unique-Alpha'",
            expected_skip_off: b"echo 'unique-Alphapha'",
        },
        Case {
            line: b"echo \"unique-Alpha\"",
            expected_skip_on: b"echo \"unique-Alpha\"",
            expected_skip_off: b"echo \"unique-Alphapha\"",
        },
        Case {
            line: b"echo 'unique space-Alpha'",
            expected_skip_on: b"echo 'unique space-Alpha' ",
            expected_skip_off: b"echo 'unique space-Alpha'pha'",
        },
        Case {
            line: b"echo \"unique space-Alpha\"",
            expected_skip_on: b"echo \"unique space-Alpha\" ",
            expected_skip_off: b"echo \"unique space-Alpha\"pha\"",
        },
    ];
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path().join("cwd");
    let home = root.path().join("home");
    fs::create_dir(&cwd).expect("create fixture cwd");
    fs::create_dir(&home).expect("create fixture HOME");
    for name in [
        "tail-Alpha",
        "tail-Alpine",
        "tail space-Alpha",
        "tail space-Alpine",
        "unique-Alpha",
        "unique space-Alpha",
    ] {
        fs::write(cwd.join(name), b"").expect("create fixture file");
    }
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    for skip_completed_text in ["on", "off"] {
        let inputrc = format!(
            "\"\\C-o\": menu-complete\nset skip-completed-text {skip_completed_text}\nset menu-complete-display-prefix off\nset show-all-if-ambiguous off\nset page-completions off\nset completion-query-items 999"
        );
        let mut batched_cases = Vec::new();
        for (index, case) in cases.iter().enumerate() {
            let mut bash_keys = case.line.to_vec();
            let mut sushline_keys = case.line.to_vec();
            for _ in 0..4 {
                bash_keys.push(0x02);
                sushline_keys.push(0x02);
            }
            bash_keys.extend_from_slice(b"\x0f\x07\r");
            sushline_keys.extend_from_slice(b"\x0f\r");
            let expected = if skip_completed_text == "on" {
                case.expected_skip_on
            } else {
                case.expected_skip_off
            };
            batched_cases.push(BatchedCase {
                context: format!("quoted existing suffix skip={skip_completed_text} case={index}"),
                bash_keys,
                sushline_keys,
                expected: expected.to_vec(),
            });
        }
        assert_batched_completion_cases(&cwd, &inputrc, &env, "set +H", &batched_cases, Some(0));
    }
}

#[cfg(unix)]
#[test]
fn menu_completion_handles_partial_and_unmatched_quoted_suffixes_like_bash_5_3() {
    // Runtime-only Bash 5.3 observations for these suffixes, quote forms,
    // cursor positions, and first menu-completion action; not source proof.
    struct Quote {
        name: &'static str,
        opening: &'static [u8],
        closing: u8,
    }
    struct Filename {
        name: &'static str,
        typed_prefix: &'static [u8],
        candidate: &'static [u8],
        closes_before_suffix: bool,
    }
    struct Suffix {
        name: &'static str,
        full: &'static [u8],
        remaining_when_skipping: &'static [u8],
    }
    let quotes = [
        Quote {
            name: "single",
            opening: b"'",
            closing: b'\'',
        },
        Quote {
            name: "double",
            opening: b"\"",
            closing: b'\"',
        },
    ];
    let filenames = [
        Filename {
            name: "plain",
            typed_prefix: b"tail-Al",
            candidate: b"tail-Alpha",
            closes_before_suffix: false,
        },
        Filename {
            name: "space",
            typed_prefix: b"tail space-Al",
            candidate: b"tail space-Alpha",
            closes_before_suffix: true,
        },
    ];
    let suffixes = [
        Suffix {
            name: "partial",
            full: b"phX",
            remaining_when_skipping: b"X",
        },
        Suffix {
            name: "unmatched",
            full: b"ZZ",
            remaining_when_skipping: b"ZZ",
        },
    ];
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path().join("cwd");
    let home = root.path().join("home");
    fs::create_dir(&cwd).expect("create fixture cwd");
    fs::create_dir(&home).expect("create fixture HOME");
    for name in [
        "tail-Alpha",
        "tail-Alpine",
        "tail space-Alpha",
        "tail space-Alpine",
    ] {
        fs::write(cwd.join(name), b"").expect("create fixture file");
    }
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    for skip_completed_text in ["on", "off"] {
        let inputrc = format!(
            "\"\\C-o\": menu-complete\nset skip-completed-text {skip_completed_text}\nset menu-complete-display-prefix off\nset show-all-if-ambiguous off\nset page-completions off\nset completion-query-items 999"
        );
        let mut batched_cases = Vec::new();
        for quote in &quotes {
            for filename in &filenames {
                for suffix in &suffixes {
                    let mut line = b"echo ".to_vec();
                    line.extend_from_slice(quote.opening);
                    line.extend_from_slice(filename.typed_prefix);
                    line.extend_from_slice(suffix.full);
                    line.push(quote.closing);
                    let mut bash_keys = line.clone();
                    let mut sushline_keys = line;
                    for _ in 0..suffix.full.len() + 1 {
                        bash_keys.push(0x02);
                        sushline_keys.push(0x02);
                    }
                    bash_keys.extend_from_slice(b"\x0f\x07\r");
                    sushline_keys.extend_from_slice(b"\x0f\r");

                    let mut expected = b"echo ".to_vec();
                    expected.extend_from_slice(quote.opening);
                    expected.extend_from_slice(filename.candidate);
                    if filename.closes_before_suffix {
                        expected.push(quote.closing);
                    }
                    expected.extend_from_slice(if skip_completed_text == "on" {
                        suffix.remaining_when_skipping
                    } else {
                        suffix.full
                    });
                    expected.push(quote.closing);
                    batched_cases.push(BatchedCase {
                        context: format!(
                            "quoted suffix skip={skip_completed_text} quote={} filename={} suffix={}",
                            quote.name, filename.name, suffix.name
                        ),
                        bash_keys,
                        sushline_keys,
                        expected,
                    });
                }
            }
        }
        assert_batched_completion_cases(&cwd, &inputrc, &env, "set +H", &batched_cases, Some(0));
    }
}

#[cfg(unix)]
#[test]
fn quoted_directory_slashes_match_bash_5_3_for_completion_commands() {
    // Runtime-only Bash 5.3 observations for these directory names, quote
    // forms, cursor positions, commands, and both completion settings; not source proof.
    struct Quote {
        name: &'static str,
        opening: &'static [u8],
        closing: u8,
    }
    struct Directory {
        name: &'static str,
        typed_prefix: &'static [u8],
        candidate: &'static [u8],
        needs_shell_escape: bool,
    }
    #[derive(Clone, Copy)]
    enum CursorPosition {
        BeforeCloser,
        BeforeSlash,
        OpenQuote,
    }
    struct CursorCase {
        name: &'static str,
        position: CursorPosition,
        left_count: usize,
    }
    let quotes = [
        Quote {
            name: "single",
            opening: b"'",
            closing: b'\'',
        },
        Quote {
            name: "double",
            opening: b"\"",
            closing: b'\"',
        },
    ];
    let directories = [
        Directory {
            name: "plain",
            typed_prefix: b"plain-d",
            candidate: b"plain-dir",
            needs_shell_escape: false,
        },
        Directory {
            name: "space",
            typed_prefix: b"only spa",
            candidate: b"only space-dir",
            needs_shell_escape: true,
        },
        Directory {
            name: "leading-hash",
            typed_prefix: b"#sa",
            candidate: b"#safe-dir",
            needs_shell_escape: true,
        },
        Directory {
            name: "leading-tilde",
            typed_prefix: b"~sa",
            candidate: b"~safe-dir",
            needs_shell_escape: true,
        },
    ];
    let cursors = [
        CursorCase {
            name: "before-closer",
            position: CursorPosition::BeforeCloser,
            left_count: 1,
        },
        CursorCase {
            name: "before-slash",
            position: CursorPosition::BeforeSlash,
            left_count: 2,
        },
        CursorCase {
            name: "open-quote",
            position: CursorPosition::OpenQuote,
            left_count: 0,
        },
    ];
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path().join("cwd");
    let home = root.path().join("home");
    fs::create_dir(&cwd).expect("create fixture cwd");
    fs::create_dir(&home).expect("create fixture HOME");
    for directory in &directories {
        fs::create_dir(cwd.join(std::str::from_utf8(directory.candidate).unwrap()))
            .expect("create fixture directory");
    }
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    let mut total_cases = 0;
    for command in ["complete", "complete-filename", "menu-complete"] {
        let skip_values: &[&str] = if command == "menu-complete" {
            &["off"]
        } else {
            &["off", "on"]
        };
        for skip_completed_text in skip_values {
            for mark_directories in ["on", "off"] {
                let inputrc = format!(
                    "\"\\C-o\": {command}\nset mark-directories {mark_directories}\nset skip-completed-text {skip_completed_text}\nset menu-complete-display-prefix off\nset show-all-if-ambiguous off\nset page-completions off\nset completion-query-items 999"
                );
                // Every (quote, directory, cursor) case in this group shares the
                // same inputrc, HOME, and cwd, so one Bash session (looped
                // `read -e` with the per-edit Ctrl-G line-buffer probe) and one
                // Sushline session (`SUSHLINE_READS`) cover the whole group.
                // The shared runner keeps each expected-byte and Bash-vs-Sushline
                // comparison, plus one zero-bell assertion for the whole batch.
                let mut cases: Vec<BatchedCase> = Vec::new();
                for quote in &quotes {
                    for directory in &directories {
                        for cursor in &cursors {
                            if *skip_completed_text == "on"
                                && matches!(cursor.position, CursorPosition::OpenQuote)
                            {
                                continue;
                            }
                            let mut line = b"echo ".to_vec();
                            line.extend_from_slice(quote.opening);
                            match cursor.position {
                                CursorPosition::BeforeCloser | CursorPosition::OpenQuote => {
                                    line.extend_from_slice(directory.typed_prefix);
                                }
                                CursorPosition::BeforeSlash => {
                                    line.extend_from_slice(directory.candidate);
                                    line.push(b'/');
                                }
                            }
                            if !matches!(cursor.position, CursorPosition::OpenQuote) {
                                line.push(quote.closing);
                            }
                            let mut bash_keys = line.clone();
                            let mut sushline_keys = line;
                            for _ in 0..cursor.left_count {
                                bash_keys.push(0x02);
                                sushline_keys.push(0x02);
                            }
                            bash_keys.extend_from_slice(b"\x0f\x07\r");
                            sushline_keys.extend_from_slice(b"\x0f\r");

                            let mark_slash = mark_directories == "on";
                            let mut expected = b"echo ".to_vec();
                            expected.extend_from_slice(quote.opening);
                            expected.extend_from_slice(directory.candidate);
                            match cursor.position {
                                CursorPosition::BeforeCloser => {
                                    if mark_slash && directory.needs_shell_escape {
                                        expected.push(quote.closing);
                                        expected.push(b'/');
                                    } else {
                                        if mark_slash {
                                            expected.push(b'/');
                                        }
                                        expected.push(quote.closing);
                                    }
                                }
                                CursorPosition::BeforeSlash => {
                                    if directory.needs_shell_escape {
                                        expected.push(quote.closing);
                                    }
                                    expected.push(b'/');
                                    expected.push(quote.closing);
                                }
                                CursorPosition::OpenQuote => {
                                    if directory.needs_shell_escape {
                                        expected.push(quote.closing);
                                    }
                                    if mark_slash {
                                        expected.push(b'/');
                                    }
                                }
                            }
                            cases.push(BatchedCase {
                                context: format!(
                                    "quoted directory slash command={command} skip={skip_completed_text} mark={mark_directories} quote={} directory={} cursor={}",
                                    quote.name, directory.name, cursor.name
                                ),
                                bash_keys,
                                sushline_keys,
                                expected,
                            });
                        }
                    }
                }
                total_cases += cases.len();
                assert_batched_completion_cases(&cwd, &inputrc, &env, "", &cases, Some(0));
            }
        }
    }
    assert_eq!(total_cases, 208, "all ordinary quoted-directory cases ran");
}

#[cfg(unix)]
#[test]
fn quoted_directory_completion_preserves_adjacent_suffix_bytes_like_bash_5_3() {
    // Runtime-only Bash 5.3 observations for quoted directories followed by
    // an adjacent word suffix; not source proof.
    let quotes = [
        ("single", b"'".as_slice(), b'\''),
        ("double", b"\"".as_slice(), b'\"'),
    ];
    let directories = [
        (
            "plain",
            b"plain-d".as_slice(),
            b"plain-dir".as_slice(),
            false,
        ),
        (
            "space",
            b"only spa".as_slice(),
            b"only space-dir".as_slice(),
            true,
        ),
    ];
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path().join("cwd");
    let home = root.path().join("home");
    fs::create_dir(&cwd).expect("create fixture cwd");
    fs::create_dir(&home).expect("create fixture HOME");
    for (_, _, candidate, _) in &directories {
        fs::create_dir(cwd.join(std::str::from_utf8(candidate).unwrap()))
            .expect("create fixture directory");
    }
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    for command in ["complete", "complete-filename", "menu-complete"] {
        for mark_directories in ["on", "off"] {
            let inputrc = format!(
                "\"\\C-o\": {command}\nset mark-directories {mark_directories}\nset skip-completed-text off\nset menu-complete-display-prefix off\nset show-all-if-ambiguous off\nset page-completions off\nset completion-query-items 999"
            );
            let mut cases = Vec::with_capacity(4);
            for &(quote_name, opening, closing) in &quotes {
                for &(directory_name, prefix, candidate, needs_shell_escape) in &directories {
                    let mut line = b"echo ".to_vec();
                    line.extend_from_slice(opening);
                    line.extend_from_slice(prefix);
                    line.push(closing);
                    line.extend_from_slice(b"tail");
                    let mut bash_keys = line.clone();
                    let mut sushline_keys = line;
                    for _ in 0..5 {
                        bash_keys.push(0x02);
                        sushline_keys.push(0x02);
                    }
                    bash_keys.extend_from_slice(b"\x0f\x07\r");
                    sushline_keys.extend_from_slice(b"\x0f\r");

                    let mut expected = b"echo ".to_vec();
                    expected.extend_from_slice(opening);
                    expected.extend_from_slice(candidate);
                    if mark_directories == "on" && needs_shell_escape {
                        expected.push(closing);
                        expected.push(b'/');
                    } else {
                        if mark_directories == "on" {
                            expected.push(b'/');
                        }
                        expected.push(closing);
                    }
                    expected.extend_from_slice(b"tail");
                    cases.push(BatchedCase {
                        context: format!(
                            "quoted directory adjacent suffix command={command} mark={mark_directories} quote={quote_name} directory={directory_name}"
                        ),
                        bash_keys,
                        sushline_keys,
                        expected,
                    });
                }
            }
            assert_batched_completion_cases(&cwd, &inputrc, &env, "set +H", &cases, Some(0));
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_menu_completion_display_prefix_matches_bash_5_3() {
    let dir = tempfile::tempdir().expect("temp completion directory");
    for name in ["alpha-one", "alpine-two"] {
        fs::write(dir.path().join(name), "").expect("write completion fixture");
    }

    // Bash 5.3 PTY runtime observations for this exact fixture and first
    // menu-completion action only; this is not source proof or a general menu
    // semantics claim.
    for (display_prefix, command, expected_line, expected_bells) in [
        ("off", "menu-complete", "alpha-one ", 0),
        ("off", "menu-complete-backward", "alpine-two ", 0),
        ("on", "menu-complete", "alp", 1),
        ("on", "menu-complete-backward", "alp", 1),
    ] {
        let inputrc = format!(
            "\"\\C-o\": {command}\nset menu-complete-display-prefix {display_prefix}\nset page-completions off\nset completion-query-items 999"
        );
        let keys = b"al\x0f\r";
        let bash =
            run_bash_readline_with_inputrc_file_and_env_in_dir(keys, &inputrc, &[], dir.path());
        let sushline =
            run_sushline_harness_with_inputrc_and_env_in_dir(keys, &inputrc, &[], dir.path());
        let expected = Some(expected_line.to_string());

        for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
            assert_eq!(
                accepted_line(output),
                expected,
                "display-prefix={display_prefix}, command={command}, implementation={implementation}\n{output}"
            );
            assert_eq!(
                bell_count(output),
                expected_bells,
                "display-prefix={display_prefix}, command={command}, implementation={implementation}\n{output}"
            );
        }
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "display-prefix={display_prefix}, command={command}\nbash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bell_count(&bash),
            "display-prefix={display_prefix}, command={command}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_delete_char_or_list_numeric_arguments_match_bash_5_3() {
    let inputrc = r#""\C-o": delete-char-or-list"#;
    for (name, keys, expected) in [
        (
            "positive",
            b"abcdef\x01\x06\x06\x1b3\x0f\r".as_slice(),
            "abf",
        ),
        (
            "zero",
            b"abcdef\x01\x06\x06\x1b0\x0f\r".as_slice(),
            "abcdef",
        ),
        (
            "negative",
            b"abcdef\x01\x06\x06\x1b-1\x0f\r".as_slice(),
            "acdef",
        ),
        ("uncounted", b"abcdef\x01\x06\x06\x0f\r".as_slice(), "abdef"),
    ] {
        let bash = run_bash_readline_with_bindings(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "Bash {name}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "Sushline {name}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_delete_char_or_list_kill_ring_matches_bash_5_3() {
    // Bash 5.3 PTY accepted-line observations isolate counted yank behavior;
    // ordinary uncounted deletion remains a non-killing control.
    let inputrc = r#""\C-o": delete-char-or-list"#;
    for (name, keys, expected) in [
        (
            "positive_count",
            b"abcdef\x01\x06\x06\x1b3\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "negative_count",
            b"abcdef\x01\x06\x06\x1b-1\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "zero_count",
            b"abcdef\x01\x06\x06\x1b0\x0f\x19\r".as_slice(),
            "abcdef",
        ),
        (
            "uncounted",
            b"abcdef\x01\x06\x06\x0f\x19\r".as_slice(),
            "abdef",
        ),
    ] {
        let bash = run_bash_readline_with_bindings(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        assert!(
            accepted_line(&bash).as_deref() == Some(expected),
            "Bash delete-char-or-list yank case failed: {name}"
        );
        assert!(
            accepted_line(&sushline).as_deref() == Some(expected),
            "Sushline delete-char-or-list yank case failed: {name}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_delete_char_or_list_matches_edit_and_list_cases() {
    let inputrc = r#""\C-o": delete-char-or-list"#;
    let bash = run_bash_readline_with_bindings(b"abc\x02\x0f\r", inputrc);
    let sushline = run_sushline_harness_with_inputrc(b"abc\x02\x0f\r", inputrc);
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "delete case\nbash={bash}\nsushline={sushline}"
    );

    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("alpha"), "").expect("write alpha fixture");
    fs::write(dir.path().join("alpine"), "").expect("write alpine fixture");
    let inputrc = "\"\\C-o\": delete-char-or-list\nset completion-query-items 999";
    let typed = format!("{}/al\x0f\r", dir.path().display());
    let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), inputrc);
    let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);

    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "list case\nbash={bash}\nsushline={sushline}"
    );
}
