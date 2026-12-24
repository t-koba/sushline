//! Completion fallback, prompt response, and layout/width cases.

use super::*;

#[test]
fn bash_readline_and_sushline_complete_same_command_and_variable_fallbacks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let command_path = dir.path().join("sushlinecmd");
    fs::write(&command_path, "#!/bin/sh\n").expect("write command fixture");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&command_path, fs::Permissions::from_mode(0o755))
            .expect("chmod command fixture");
    }

    let path = format!(
        "{}:{}",
        dir.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let bash = run_bash_readline_with_bindings_and_env(
        b"sushlinecm\x0f\r",
        "\"\\C-o\": complete-command",
        &[("PATH", &path)],
    );
    let sushline = run_sushline_harness_with_inputrc_and_env(
        b"sushlinecm\x0f\r",
        "\"\\C-o\": complete-command",
        &[("PATH", &path)],
    );
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );

    let bash = run_bash_readline_with_bindings(b"ech\x0f\r", "\"\\C-o\": complete-command");
    let sushline = run_sushline_harness_with_inputrc(b"ech\x0f\r", "\"\\C-o\": complete-command");
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );

    let env = [("SUSHLINE_COMPLETION_ORACLE", "1")];
    let bash = run_bash_readline_with_bindings_and_env(
        b"echo $SUSHLINE_COMPLETION_ORA\x0f\r",
        "\"\\C-o\": complete-variable",
        &env,
    );
    let sushline = run_sushline_harness_with_inputrc_and_env(
        b"echo $SUSHLINE_COMPLETION_ORA\x0f\r",
        "\"\\C-o\": complete-variable",
        &env,
    );
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_complete_same_user_and_host_fallbacks() {
    let bash = run_bash_readline_with_bindings(b"~roo\x0f\r", "\"\\C-o\": complete-username");
    let sushline = run_sushline_harness_with_inputrc(b"~roo\x0f\r", "\"\\C-o\": complete-username");
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );

    let bash = run_bash_readline_with_bindings(b"local\x0f\r", "\"\\C-o\": complete-hostname");
    let sushline =
        run_sushline_harness_with_inputrc(b"local\x0f\r", "\"\\C-o\": complete-hostname");
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[cfg(unix)]
#[test]
fn closed_and_reopened_double_quote_filename_completion_matches_bash_5_3() {
    // Fixture-scoped Bash 5.3 runtime observations for a single `safe-one`
    // candidate, not GNU source proof. X is typed after C-o so the accepted
    // line exposes both the completed spelling and point.
    let root = tempfile::tempdir().expect("temp completion root");
    let home = root.path().join("home");
    fs::create_dir(&home).expect("create fixture HOME");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];
    let inputrc = "\"\\C-o\": complete-filename\nset mark-directories off\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off";
    for (fixture, prefix, expected_line, expected_bells) in [
        (
            "closed-double-quote",
            b"echo \"safe\"-".as_slice(),
            "echo safe-one X",
            0,
        ),
        (
            "reopened-double-quote",
            b"echo \"sa\"\"fe-".as_slice(),
            "echo \"sa\"\"fe-X",
            1,
        ),
        (
            "closed-single-quote-control",
            b"echo 'safe'-".as_slice(),
            "echo safe-one X",
            0,
        ),
        (
            "reopened-single-quote-control",
            b"echo 'sa''fe-".as_slice(),
            "echo 'sa''fe-X",
            1,
        ),
    ] {
        let cwd = root.path().join(fixture);
        fs::create_dir(&cwd).expect("create fixture cwd");
        fs::write(cwd.join("safe-one"), b"").expect("write fixture file");
        let mut keys = prefix.to_vec();
        keys.extend_from_slice(b"\x0fX\r");
        let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(&keys, inputrc, &env, &cwd);
        let sushline = run_sushline_harness_with_inputrc_and_env_in_dir(&keys, inputrc, &env, &cwd);
        let expected = expected_line.to_string();
        assert_bash_sushline_line_and_bells(fixture, &expected, expected_bells, &bash, &sushline);
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_pin_completion_confirmation_response_keys() {
    require_oracle_host();
    let root = tempfile::tempdir().expect("confirmation root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("confirmation cwd");
    for index in 1..=40 {
        fs::write(
            cwd.join(format!("alpha-long-completion-item-{index:02}")),
            b"",
        )
        .expect("confirmation candidate");
    }
    let home = root.path().join("home");
    fs::create_dir(&home).expect("confirmation home");
    let inputrc = r#""\C-o": possible-filename-completions
set completion-query-items 1
set print-completions-horizontally off
set page-completions off"#;
    let size = pty_size(8, 40);
    let line = format!("{}/al", cwd.display());
    let completion_keys = format!("{line}\x0f");

    for (label, key, bells, listed, typed_after_answer) in [
        ("space", b" ".as_slice(), 0, true, true),
        ("y", b"y".as_slice(), 0, true, true),
        ("Y", b"Y".as_slice(), 0, true, true),
        ("n", b"n".as_slice(), 0, false, true),
        ("N", b"N".as_slice(), 0, false, true),
        ("ctrl_g", b"\x07".as_slice(), 1, false, true),
        ("tab", b"\t".as_slice(), 1, false, false),
        ("CR", b"\r".as_slice(), 1, false, false),
        ("LF", b"\n".as_slice(), 1, false, false),
        ("esc", b"\x1b".as_slice(), 1, false, false),
        ("z", b"z".as_slice(), 1, false, false),
    ] {
        let mut answer = key.to_vec();
        answer.extend_from_slice(b"n\r");
        let steps = [
            (READY_PROMPT, completion_keys.as_bytes()),
            ("Display all", answer.as_slice()),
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
        let expected = if typed_after_answer {
            format!("{line}n")
        } else {
            line.clone()
        };
        for (name, command) in [("Bash", bash), ("Sushline", sushline)] {
            let output = run_pty_steps_with_size_until(command, &steps, size, "SUSHLINE_ACCEPTED:");
            let context = format!("{name} answer={label}: {output}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(expected.as_str()),
                "confirmation answer changes the accepted line\n{context}"
            );
            assert_eq!(
                bell_count(&output),
                bells,
                "confirmation answer bell count differs\n{context}"
            );
            assert_eq!(
                output.contains("alpha-long-completion-item-01"),
                listed,
                "confirmation answer changes candidate listing\n{context}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_ring_before_completion_prompt_answers() {
    use std::time::Duration;

    require_oracle_host();
    let root = tempfile::tempdir().expect("bell root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("bell cwd");
    for index in 1..=40 {
        fs::write(
            cwd.join(format!("alpha-long-completion-item-{index:02}")),
            b"",
        )
        .expect("bell candidate");
    }
    let home = root.path().join("home");
    fs::create_dir(&home).expect("bell home");
    let size = pty_size(8, 40);
    let line = format!("{}/al", cwd.display());
    let completion_keys = format!("{line}\x0f");

    for (label, inputrc, marker) in [
        (
            "confirmation",
            r#""\C-o": possible-filename-completions
set completion-query-items 1
set print-completions-horizontally off
set page-completions off"#,
            "Display all",
        ),
        (
            "pager",
            r#""\C-o": possible-filename-completions
set completion-query-items 0
set print-completions-horizontally off
set page-completions on"#,
            "--More--",
        ),
    ] {
        let steps = [
            (READY_PROMPT, completion_keys.as_bytes()),
            (marker, b"z".as_slice()),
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
            let raw = run_pty_steps_in_dir_with_size_raw_until_count(
                command,
                &steps,
                &cwd,
                size,
                "\x07",
                1,
                Duration::from_millis(700),
            );
            let output = String::from_utf8_lossy(&raw);
            let context = format!("{name} {label}: {output}");
            assert!(output.contains(marker), "prompt not reached\n{context}");
            assert_eq!(
                bell_count(&output),
                1,
                "invalid key must ring before any answer\n{context}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_keep_completion_query_threshold_under_show_all() {
    use std::time::Duration;

    require_oracle_host();
    let root = tempfile::tempdir().expect("show-all root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("show-all cwd");
    for index in 1..=40 {
        fs::write(
            cwd.join(format!("alpha-long-completion-item-{index:02}")),
            b"",
        )
        .expect("show-all candidate");
    }
    let home = root.path().join("home");
    fs::create_dir(&home).expect("show-all home");
    let size = pty_size(8, 40);
    let line = format!("{}/al", cwd.display());
    let completion_keys = format!("{line}\x0f");
    let common = format!("{}/alpha-long-completion-item-", cwd.display());

    for (label, query, marker, answer, want_query, want_more) in [
        (
            "confirm",
            "1",
            "Display all",
            b"n\r".as_slice(),
            true,
            false,
        ),
        ("list", "0", "--More--", b"q\r".as_slice(), false, true),
    ] {
        let inputrc = format!(
            r#""\C-o": complete
set show-all-if-ambiguous on
set completion-query-items {query}
set print-completions-horizontally off
set page-completions on"#
        );
        let steps = [(READY_PROMPT, completion_keys.as_bytes()), (marker, answer)];
        let (bash, _bash_inputrc_dir) = bash_readline_with_inputrc_and_history_env_command(
            &inputrc,
            &home,
            &root.path().join("history"),
        );
        let mut sushline = sushline_harness_command();
        sushline.env("SUSHLINE_INPUTRC", inputrc);
        sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
        sushline.env("SUSHLINE_HISTORY", "");
        for (name, command) in [("Bash", bash), ("Sushline", sushline)] {
            let raw = run_pty_steps_in_dir_with_size_raw_until_count(
                command,
                &steps,
                &cwd,
                size,
                "SUSHLINE_ACCEPTED:",
                1,
                Duration::from_secs(3),
            );
            let output = String::from_utf8_lossy(&raw);
            let context = format!("{name} {label}: {output}");
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(common.as_str()),
                "show-all answer changes the accepted line\n{context}"
            );
            assert_eq!(
                output.contains("Display all"),
                want_query,
                "show-all changes the query threshold\n{context}"
            );
            assert_eq!(
                output.matches("--More--").count() > 0,
                want_more,
                "show-all changes pager use\n{context}"
            );
            assert_eq!(bell_count(&output), 0, "unexpected bell\n{context}");
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_pin_visible_bell_at_completion_prompts() {
    use std::time::Duration;

    require_oracle_host();
    let root = tempfile::tempdir().expect("visible bell root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("visible bell cwd");
    for index in 1..=40 {
        fs::write(
            cwd.join(format!("alpha-long-completion-item-{index:02}")),
            b"",
        )
        .expect("visible bell candidate");
    }
    let home = root.path().join("home");
    fs::create_dir(&home).expect("visible bell home");
    let size = pty_size(8, 40);
    let line = format!("{}/al", cwd.display());
    let completion_keys = format!("{line}\x0f");
    let no_match = format!("{}/no-such-zzz-prefix\x0f", cwd.display());

    for (policy_label, policy) in [
        ("bell-style", "set bell-style visible"),
        ("prefer-visible", "set prefer-visible-bell on"),
    ] {
        let inputrc = format!(
            r#""\C-o": possible-filename-completions
{policy}
set completion-query-items 1
set print-completions-horizontally off
set page-completions off"#
        );
        for (label, steps, marker, flashes) in [
            (
                "confirmation",
                [
                    (READY_PROMPT, completion_keys.as_bytes()),
                    ("Display all", b"z".as_slice()),
                ]
                .as_slice(),
                "Display all",
                0,
            ),
            (
                "no_match",
                [(READY_PROMPT, no_match.as_bytes())].as_slice(),
                "no-such-zzz-prefix",
                1,
            ),
        ] {
            let (bash, _bash_inputrc_dir) = bash_readline_with_inputrc_and_history_env_command(
                &inputrc,
                &home,
                &root.path().join("history"),
            );
            let mut sushline = sushline_harness_command();
            sushline.env("SUSHLINE_INPUTRC", &inputrc);
            sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
            sushline.env("SUSHLINE_HISTORY", "");
            for (name, command) in [("Bash", bash), ("Sushline", sushline)] {
                let raw = run_pty_steps_in_dir_with_size_raw_until_count(
                    command,
                    steps,
                    &cwd,
                    size,
                    "NO_STOP_MARKER",
                    1,
                    Duration::from_millis(700),
                );
                let output = String::from_utf8_lossy(&raw);
                let observed = raw
                    .windows(5)
                    .filter(|window| window == b"\x1b[?5h")
                    .count();
                let context = format!("{name} {policy_label} {label}: {output}");
                assert!(output.contains(marker), "prompt not reached\n{context}");
                assert_eq!(
                    observed, flashes,
                    "visible bell count differs for this prompt\n{context}"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_pin_completion_pager_page_size_after_resize() {
    require_oracle_host();
    let root = tempfile::tempdir().expect("pager resize root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("pager resize cwd");
    for index in 1..=40 {
        fs::write(
            cwd.join(format!("alpha-long-completion-item-{index:02}")),
            b"",
        )
        .expect("pager resize candidate");
    }
    let home = root.path().join("home");
    fs::create_dir(&home).expect("pager resize home");
    let inputrc = r#""\C-o": possible-filename-completions
set completion-query-items 0
set print-completions-horizontally off
set page-completions on"#;
    let initial_size = pty_size(8, 40);
    let line = format!("{}/al", cwd.display());
    let completion_keys = format!("{line}\x0f");
    let steps = [(READY_PROMPT, completion_keys.as_bytes())];

    for (label, rows, cols, expected_highest) in [("taller", 16, 40, 22), ("narrower", 8, 20, 14)] {
        let (bash, _bash_inputrc_dir) = bash_readline_with_inputrc_and_history_env_command(
            inputrc,
            &home,
            &root.path().join("history"),
        );
        let mut sushline = sushline_harness_command();
        sushline.env("SUSHLINE_INPUTRC", inputrc);
        sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
        sushline.env("SUSHLINE_HISTORY", "");
        for (editor, mut command) in [("Bash", bash), ("Sushline", sushline)] {
            command.env("TERM", "xterm-256color");
            command.cwd(&cwd);
            let output = run_pty_steps_then_resize_until(
                command,
                &steps,
                &cwd,
                initial_size,
                PtyResizeAction {
                    marker: "--More--",
                    size: pty_size(rows, cols),
                    post_resize_marker: None,
                    after_keys: b" q\r",
                },
                "SUSHLINE_ACCEPTED:",
            );
            let highest = (1..=40)
                .filter(|index| output.contains(&format!("alpha-long-completion-item-{index:02}")))
                .max()
                .unwrap_or_default();
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(line.as_str()),
                "{label} {editor}: accepted line changed\n{output:?}"
            );
            assert_eq!(bell_count(&output), 0, "{label} {editor}: unexpected bell");
            assert_eq!(
                output.matches("--More--").count(),
                2,
                "{label} {editor}: expected one further pager prompt\n{output:?}"
            );
            assert_eq!(
                highest, expected_highest,
                "{label} {editor}: page size after resize differs\n{output:?}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_pin_unpaged_listing_resize() {
    require_oracle_host();
    let root = tempfile::tempdir().expect("unpaged resize root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("unpaged resize cwd");
    for index in 1..=12 {
        fs::write(cwd.join(format!("alpha-{index:02}")), b"").expect("unpaged candidate");
    }
    fs::write(cwd.join("alpha-extra"), b"").expect("unpaged extra candidate");
    let home = root.path().join("home");
    fs::create_dir(&home).expect("unpaged resize home");
    let inputrc = r#""\C-o": possible-filename-completions
set completion-query-items 0
set page-completions off
set print-completions-horizontally off"#;
    let initial_size = pty_size(8, 40);
    // Bash 5.3/Readline 8.3 PTY rows below are fixture-scoped to 14x40 and
    // 8x20 terminals. The short query fits both widths; resize precedes listing.
    let line = "al".to_owned();
    let steps = [(READY_PROMPT, line.as_bytes())];

    for (label, rows, cols) in [("taller", 14, 40), ("narrow", 8, 20)] {
        let (bash, _bash_inputrc_dir) = bash_readline_with_inputrc_and_history_env_command(
            inputrc,
            &home,
            &root.path().join("history"),
        );
        let mut sushline = sushline_harness_command();
        sushline.env("SUSHLINE_INPUTRC", inputrc);
        sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
        sushline.env("SUSHLINE_HISTORY", "");
        for (editor, mut command) in [("Bash", bash), ("Sushline", sushline)] {
            command.cwd(&cwd);
            let output = run_pty_steps_then_resize_until(
                command,
                &steps,
                &cwd,
                initial_size,
                PtyResizeAction {
                    marker: &line,
                    size: pty_size(rows, cols),
                    post_resize_marker: None,
                    after_keys: b"\x0f\r",
                },
                "SUSHLINE_ACCEPTED:",
            );
            let prompt = format!("{READY_PROMPT}{line}");
            let expected_rows = match (label, editor) {
                ("taller", "Bash" | "Sushline") => vec![
                    "alpha-01     alpha-06     alpha-11".to_owned(),
                    "alpha-02     alpha-07     alpha-12".to_owned(),
                    "alpha-03     alpha-08     alpha-extra".to_owned(),
                    "alpha-04     alpha-09".to_owned(),
                    "alpha-05     alpha-10".to_owned(),
                ],
                ("narrow", "Bash" | "Sushline") => (1..=12)
                    .map(|index| format!("alpha-{index:02}"))
                    .chain(std::iter::once("alpha-extra".to_owned()))
                    .collect(),
                unexpected => panic!("unexpected resize/editor pair {unexpected:?}"),
            };
            assert_eq!(
                visible_completion_listing_rows(&output, &prompt, cols as usize),
                expected_rows,
                "{label} {editor}: complete unpaged listing rows changed\n{output:?}"
            );
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(line.as_str()),
                "{label} {editor}: accepted line changed\n{output:?}"
            );
            assert!(
                !output.contains("--More--"),
                "{label} {editor}: page-completions off still paged\n{output:?}"
            );
            assert_eq!(bell_count(&output), 0, "{label} {editor}: unexpected bell");
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_pin_explicit_completion_width_against_terminal_width() {
    require_oracle_host();
    let root = tempfile::tempdir().expect("explicit width root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("explicit width cwd");
    for index in 1..=20 {
        fs::write(cwd.join(format!("alpha-{index:02}")), b"").expect("width candidate");
    }
    let home = root.path().join("home");
    fs::create_dir(&home).expect("explicit width home");
    let inputrc = r#""\C-o": possible-filename-completions
set completion-query-items 0
set page-completions off
set print-completions-horizontally on
set completion-display-width 21"#;
    let line = format!("{}/al", cwd.display());
    let keys = format!("{line}\x0f\r");

    for (label, cols, expected) in [("wider", 100, vec![2; 10]), ("narrow", 20, vec![1; 20])] {
        let size = pty_size(12, cols);
        let (bash, _bash_inputrc_dir) = bash_readline_with_inputrc_and_history_env_command(
            inputrc,
            &home,
            &root.path().join("history"),
        );
        let mut sushline = sushline_harness_command();
        sushline.env("SUSHLINE_INPUTRC", inputrc);
        sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
        sushline.env("SUSHLINE_HISTORY", "");
        for (editor, mut command) in [("Bash", bash), ("Sushline", sushline)] {
            command.cwd(&cwd);
            let output = run_pty_with_size(command, keys.as_bytes(), size);
            let rows = output
                .lines()
                .map(|line| line.matches("alpha-").count())
                .filter(|count| *count > 0)
                .collect::<Vec<_>>();
            assert_eq!(
                rows, expected,
                "{label} {editor}: explicit display width above terminal width was honored\n{output:?}"
            );
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(line.as_str()),
                "{label} {editor}: accepted line changed\n{output:?}"
            );
            assert!(
                !output.contains("--More--"),
                "{label} {editor}: unexpected pager prompt\n{output:?}"
            );
            assert_eq!(bell_count(&output), 0, "{label} {editor}: unexpected bell");
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_pin_columns_behind_queried_width() {
    require_oracle_host();
    let root = tempfile::tempdir().expect("COLUMNS width root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("COLUMNS width cwd");
    for index in 1..=20 {
        fs::write(cwd.join(format!("alpha-{index:02}")), b"").expect("COLUMNS candidate");
    }
    let home = root.path().join("home");
    fs::create_dir(&home).expect("COLUMNS width home");
    let inputrc = r#""\C-o": possible-filename-completions
set completion-query-items 0
set page-completions off
set print-completions-horizontally on"#;
    let line = format!("{}/al", cwd.display());

    for (label, cols, expected) in [("wider", 100, vec![9, 9, 2]), ("narrow", 20, vec![1; 20])] {
        let size = pty_size(12, cols);
        let keys = format!("{line}\x0f\r");
        let steps = [(READY_PROMPT, keys.as_bytes())];
        let (bash, _bash_inputrc_dir) = bash_readline_with_inputrc_and_history_env_command(
            inputrc,
            &home,
            &root.path().join("history"),
        );
        let mut sushline = sushline_harness_command();
        sushline.env("SUSHLINE_INPUTRC", inputrc);
        sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
        sushline.env("SUSHLINE_HISTORY", "");
        for (editor, mut command) in [("Bash", bash), ("Sushline", sushline)] {
            command.cwd(&cwd);
            command.env("COLUMNS", "21");
            let output = run_pty_steps_with_size_until(command, &steps, size, "SUSHLINE_ACCEPTED:");
            let rows = output
                .lines()
                .map(|line| line.matches("alpha-").count())
                .filter(|count| *count > 0)
                .collect::<Vec<_>>();
            assert_eq!(
                rows, expected,
                "{label} {editor}: COLUMNS overrode queried width\n{output:?}"
            );
            assert_eq!(
                accepted_line(&output).as_deref(),
                Some(line.as_str()),
                "{label} {editor}: accepted line changed\n{output:?}"
            );
            assert!(
                !output.contains("--More--"),
                "{label} {editor}: unexpected pager prompt\n{output:?}"
            );
            assert_eq!(bell_count(&output), 0, "{label} {editor}: unexpected bell");
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_pin_columns_fallback_when_width_is_zero() {
    require_oracle_host();
    let root = tempfile::tempdir().expect("zero width root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("zero width cwd");
    for index in 1..=20 {
        fs::write(cwd.join(format!("alpha-{index:02}")), b"").expect("zero width candidate");
    }
    let inputrc = r#""\C-o": possible-filename-completions
set completion-query-items 0
set page-completions off
set print-completions-horizontally on"#;
    let size = pty_size(24, 0);
    let line = format!("{}/al", cwd.display());
    let keys = format!("{line}\x0f\r");

    let (bash, _bash_inputrc_dir) = bash_readline_with_inputrc_and_history_env_command(
        inputrc,
        &root.path().join("home"),
        &root.path().join("history"),
    );
    let mut sushline = sushline_harness_command();
    sushline.env("SUSHLINE_INPUTRC", inputrc);
    sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline.env("SUSHLINE_HISTORY", "");
    for (editor, mut command) in [("Bash", bash), ("Sushline", sushline)] {
        command.cwd(&cwd);
        command.env("COLUMNS", "40");
        let output = run_pty_with_size(command, keys.as_bytes(), size);
        let rows = output
            .lines()
            .map(|line| line.matches("alpha-").count())
            .filter(|count| *count > 0)
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            vec![3, 3, 3, 3, 3, 3, 2],
            "{editor}: zero queried width must fall back to COLUMNS\n{output:?}"
        );
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some(line.as_str()),
            "{editor}: accepted line changed\n{output:?}"
        );
    }
}

#[test]
fn bash_and_sushline_pin_prefix_display_length_over_colored_prefix() {
    let dir = tempfile::tempdir().expect("prefix precedence dir");
    for name in ["longprefix-alpha", "longprefix-beta"] {
        fs::write(dir.path().join(name), b"").expect("write candidate");
    }
    let typed = format!("{}/longprefix-\x0f\r", dir.path().display());
    let env = [("LS_COLORS", "")];

    for (label, length, expected) in [
        ("abbreviated", 4, ["...alpha", "...beta"]),
        ("unabbreviated", 20, ["longprefix-alpha", "longprefix-beta"]),
        ("colored", 0, ["longprefix-alpha", "longprefix-beta"]),
    ] {
        let inputrc = format!(
            "\"\\C-o\": possible-filename-completions\nset completion-query-items 999\nset colored-completion-prefix on\nset completion-prefix-display-length {length}"
        );
        let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), &inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), &inputrc, &env);
        for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            let plain = output
                .replace("\x1b[01;35m", "")
                .replace("\x1b[0m", "")
                .replace("\x1b[K", "");
            for name in expected {
                assert!(
                    plain.contains(name),
                    "{label} {editor}: missing {name:?}\n{output:?}"
                );
            }
            let colored = output.contains("\x1b[01;35m");
            assert_eq!(
                colored,
                length == 0,
                "{label} {editor}: unexpected prefix coloring\n{output:?}"
            );
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(format!("{}/longprefix-", dir.path().display()).as_str()),
                "{label} {editor}: accepted line changed\n{output:?}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_pin_file_style_color_with_prefix_display_abbreviation() {
    let dir = tempfile::tempdir().expect("file-style abbreviation dir");
    for name in ["longprefix-alpha", "longprefix-beta"] {
        fs::write(dir.path().join(name), b"").expect("write candidate");
    }
    let typed = format!("{}/longprefix-\x0f\r", dir.path().display());
    let accepted = format!("{}/longprefix-", dir.path().display());
    let env = [("LS_COLORS", "fi=31")];
    let prefix_highlight = "\x1b[01;35mlongprefix-\x1b[0m";

    // The control keeps the prefix highlight; the positive length suppresses
    // it in both editors. Both editors emit the abbreviated names with a
    // reset only, without the fi=31 opening style, for this fixture.
    for (label, length) in [("abbreviated", 4), ("control", 0)] {
        let inputrc = format!(
            "\"\\C-o\": possible-filename-completions\nset completion-query-items 999\nset colored-stats on\nset colored-completion-prefix on\nset completion-prefix-display-length {length}"
        );
        let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), &inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), &inputrc, &env);
        for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            eprintln!("{label} {editor} SGR output: {output:?}");
            assert_eq!(
                output.contains(prefix_highlight),
                length == 0,
                "{label} {editor}: prefix highlight {prefix_highlight:?} state differs\n{output:?}"
            );
            for tail in ["alpha", "beta"] {
                let styled = if length == 0 {
                    format!("\x1b[31m{tail}\x1b[0m")
                } else {
                    format!("...{tail}\x1b[0m")
                };
                assert!(
                    output.contains(&styled),
                    "{label} {editor}: missing scoped file-style fragment {styled:?}\n{output:?}"
                );
                if length > 0 {
                    let colored_abbreviation = format!("\x1b[31m...{tail}");
                    assert!(
                        !output.contains(&colored_abbreviation),
                        "{label} {editor}: unexpected fi=31 on abbreviation {colored_abbreviation:?}\n{output:?}"
                    );
                }
            }
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(accepted.as_str()),
                "{label} {editor}: accepted line changed\n{output:?}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_measure_sticky_directory_colors() {
    use std::os::unix::fs::PermissionsExt;

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("Sticky/other-writable directory colors were measured on Readline 8.3 p6");
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let fixtures = [
        ("match-plain", 0o755),
        ("match-tw", 0o1777),
        ("match-ow", 0o0777),
        ("match-st", 0o1700),
    ];
    for (name, mode) in fixtures {
        let path = dir.path().join(name);
        fs::create_dir(&path).expect("mkdir sticky fixture");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod sticky fixture");
        let actual = fs::metadata(&path)
            .expect("stat sticky fixture")
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(actual, mode, "sticky fixture {name} lost its mode");
    }

    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let listing_prompt = format!("{READY_PROMPT}{}/match-", dir.path().display());
    let expected_line = format!("{}/match-", dir.path().display());
    let inputrc = "\"\\C-o\": possible-filename-completions\nset completion-query-items 999\nset colored-stats on";
    // Measured GNU Readline 8.3 p6 matrix: 0755 is di, 1777 is tw,
    // 0777 is ow, and 1700 is st. The slash stays outside the color span.
    let env = [("LS_COLORS", "di=34:tw=32:ow=33:st=35")];
    let expected_styles = [
        ("match-plain", "34"),
        ("match-tw", "32"),
        ("match-ow", "33"),
        ("match-st", "35"),
    ];
    let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
    let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
    let expected_rows = vec![vec![
        "match-ow/".to_owned(),
        "match-plain/".to_owned(),
        "match-st/".to_owned(),
        "match-tw/".to_owned(),
    ]];
    for (implementation, output) in [("Bash", &bash), ("Sushline", &sushline)] {
        assert_eq!(
            visible_completion_listing_tokens(output, &listing_prompt, 80),
            expected_rows,
            "complete sticky-directory listing for {implementation}: {output:?}"
        );
        for (name, style) in expected_styles {
            let colored = format!("\x1b[{style}m{name}\x1b[0m");
            let start = output
                .find(&colored)
                .unwrap_or_else(|| panic!("missing {colored:?} for {implementation}: {output:?}"));
            let after = &output[start + colored.len()..];
            let after_clear = after.strip_prefix("\x1b[K").unwrap_or(after);
            assert!(
                after_clear.starts_with('/'),
                "directory slash must follow the filename reset, outside SGR text ({implementation}): {output:?}"
            );
            assert!(
                !output.contains(&format!("\x1b[{style}m{name}/\x1b[0m")),
                "directory slash must not be colored ({implementation}): {output:?}"
            );
        }
        assert_eq!(
            accepted_line(output).as_deref(),
            Some(expected_line.as_str()),
            "accepted line for {implementation}: {output:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_measure_multihardlink_colors() {
    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("Multi-hard-link colors were measured on Readline 8.3 p6");
        return;
    }

    // Pinned GNU Readline 8.3 p6 source SHA-256
    // fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc.
    let dir = tempfile::tempdir().expect("tempdir");
    let hard = dir.path().join("match-hard.txt");
    let single = dir.path().join("match-single.txt");
    fs::write(&hard, b"").expect("write hard-link fixture");
    fs::write(&single, b"").expect("write single-link fixture");
    fs::hard_link(&hard, dir.path().join("anchor-hard.txt")).expect("link fixture");
    use std::os::unix::fs::MetadataExt;
    assert_eq!(hard.metadata().expect("stat hard").nlink(), 2);
    assert_eq!(single.metadata().expect("stat single").nlink(), 1);

    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let listing_prompt = format!("{READY_PROMPT}{}/match-", dir.path().display());
    let expected_line = format!("{}/match-", dir.path().display());
    let expected_rows = vec![vec![
        "match-hard.txt".to_owned(),
        "match-single.txt".to_owned(),
    ]];
    let cases = [
        ("mh absent", "fi=34", ["34", "34"]),
        ("mh empty", "fi=34:mh=", ["34", "34"]),
        ("mh over suffix", "fi=34:mh=31:*.txt=32", ["31", "32"]),
    ];
    let inputrc = "\"\\C-o\": possible-filename-completions\nset completion-query-items 999\nset colored-stats on";

    for (case, colors, expected_styles) in cases {
        let env = [("LS_COLORS", colors)];
        let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
        for (implementation, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert_eq!(
                visible_completion_listing_tokens(output, &listing_prompt, 80),
                expected_rows,
                "complete multi-hard-link listing for {implementation}, {case}: {output:?}"
            );
            for (name, style, other_style) in [
                ("match-hard.txt", expected_styles[0], expected_styles[1]),
                ("match-single.txt", expected_styles[1], expected_styles[0]),
            ] {
                let colored = format!("\x1b[{style}m{name}\x1b[0m");
                assert_eq!(
                    output.matches(&colored).count(),
                    1,
                    "expected exactly one {colored:?} for {implementation}, {case}: {output:?}"
                );
                if style != other_style {
                    assert!(
                        !output.contains(&format!("\x1b[{other_style}m{name}\x1b[0m")),
                        "unexpected SGR for {name} in {implementation}, {case}: {output:?}"
                    );
                }
                assert!(
                    !output.contains(&format!("\x1b[m{name}\x1b[0m")),
                    "empty SGR for {name} in {implementation}, {case}: {output:?}"
                );
            }
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected_line.as_str()),
                "accepted line for {implementation}, {case}: {output:?}"
            );
        }
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "accepted line differs for {case}\nBash: {bash:?}\nSushline: {sushline:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_measure_multihardlink_beyond_regular_files() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::fs::{PermissionsExt, symlink};

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("Multi-hard-link colors beyond regular files were measured on Readline 8.3 p6");
        return;
    }

    // Pinned GNU Readline 8.3 p6 source SHA-256
    // fe5383204467828cd495e8d1d3c037a7eba1389c22bc6a041f627976f9061cc.
    let dir = tempfile::tempdir().expect("tempdir");
    let hard = dir.path().join("match-hard.txt");
    let single = dir.path().join("match-single.txt");
    fs::write(&hard, b"").expect("write hard-link fixture");
    fs::write(&single, b"").expect("write single-link fixture");
    fs::hard_link(&hard, dir.path().join("anchor-hard.txt")).expect("link fixture");
    symlink("match-single.txt", dir.path().join("match-hlsl")).expect("link hard-linked symlink");
    fs::hard_link(
        dir.path().join("match-hlsl"),
        dir.path().join("match-hlsl2"),
    )
    .expect("link symlink itself");
    symlink("match-hard.txt", dir.path().join("match-tgthard"))
        .expect("link symlink to hard target");
    symlink("no-such-target", dir.path().join("match-dang1")).expect("link dangling symlink");
    fs::hard_link(
        dir.path().join("match-dang1"),
        dir.path().join("match-dang2"),
    )
    .expect("link dangling symlink itself");
    let fifo = dir.path().join("match-fifo");
    let fifo_c = CString::new(fifo.as_os_str().as_bytes()).expect("fifo path");
    // SAFETY: the path is a NUL-terminated temporary fixture path and the
    // mode is a valid permission mask; the FIFO is removed with the tempdir.
    assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
    fs::hard_link(&fifo, dir.path().join("match-fifo2")).expect("link fifo");
    let hard_exec = dir.path().join("match-exechard");
    let single_exec = dir.path().join("match-exec1");
    fs::write(&hard_exec, b"").expect("write hard-link executable");
    fs::write(&single_exec, b"").expect("write single-link executable");
    fs::hard_link(&hard_exec, dir.path().join("anchor-hard-exec")).expect("link executable");
    for path in [&hard_exec, &single_exec] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .expect("chmod executable fixture");
    }
    let nosuid = dir.path().join("match-nosuid");
    fs::write(&nosuid, b"").expect("write setuid fixture");
    fs::set_permissions(&nosuid, fs::Permissions::from_mode(0o4644)).expect("chmod setuid fixture");
    assert_eq!(hard.metadata().expect("stat hard").nlink(), 2);
    assert_eq!(single.metadata().expect("stat single").nlink(), 1);
    assert_eq!(
        dir.path()
            .join("match-hlsl")
            .symlink_metadata()
            .expect("stat link")
            .nlink(),
        2
    );
    assert_eq!(fifo.metadata().expect("stat fifo").nlink(), 2);

    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let listing_prompt = format!("{READY_PROMPT}{}/match-", dir.path().display());
    let expected_line = format!("{}/match-", dir.path().display());
    // Column-major listing order at 80 columns, shared by both editors.
    let expected_rows = vec![
        vec![
            "match-dang1".to_owned(),
            "match-exechard".to_owned(),
            "match-hard.txt".to_owned(),
            "match-nosuid".to_owned(),
        ],
        vec![
            "match-dang2".to_owned(),
            "match-fifo".to_owned(),
            "match-hlsl".to_owned(),
            "match-single.txt".to_owned(),
        ],
        vec![
            "match-exec1".to_owned(),
            "match-fifo2".to_owned(),
            "match-hlsl2".to_owned(),
            "match-tgthard".to_owned(),
        ],
    ];
    // (fixture, expected style) per LS_COLORS case. A hard-linked visible
    // link uses `mh` when its target reaches the regular-file stage, while
    // orphan, FIFO, and executable targets keep their own class; an inactive
    // `ex` falls through to `mh` for multi-link files, and an inactive
    // `su`/`sg` on a non-executable file skips `ex` for the regular-file chain.
    let target_mh: &[(&str, &str)] = &[
        ("match-hard.txt", "36"),
        ("match-single.txt", "30"),
        ("match-hlsl", "36"),
        ("match-hlsl2", "36"),
        ("match-tgthard", "30"),
        ("match-dang1", "33"),
        ("match-dang2", "33"),
        ("match-fifo", "34"),
        ("match-fifo2", "34"),
        ("match-exechard", "37"),
        ("match-exec1", "37"),
        ("match-nosuid", "37;41"),
    ];
    let inactive_ex: &[(&str, &str)] = &[
        ("match-hard.txt", "36"),
        ("match-single.txt", "30"),
        ("match-exechard", "36"),
        ("match-exec1", "30"),
        ("match-hlsl", "01;36"),
        ("match-fifo", "33"),
        ("match-nosuid", "37;41"),
    ];
    let inactive_su: &[(&str, &str)] = &[
        ("match-nosuid", "30"),
        ("match-hlsl", "01;36"),
        ("match-tgthard", "01;36"),
    ];
    let inactive_all: &[(&str, &str)] = &[
        ("match-hard.txt", "36"),
        ("match-single.txt", "30"),
        ("match-hlsl", "36"),
        ("match-hlsl2", "36"),
        ("match-tgthard", "30"),
        ("match-dang1", "33"),
        ("match-dang2", "33"),
        ("match-nosuid", "30"),
        ("match-exechard", "36"),
        ("match-exec1", "30"),
    ];
    let cases = [
        (
            "target mh",
            "ln=target:fi=30:di=31:or=33:pi=34:ex=37:mh=36",
            target_mh,
        ),
        ("inactive ex", "mh=36:fi=30:ex=", inactive_ex),
        ("inactive su", "su=:sg=:ex=37:fi=30:mh=36", inactive_su),
        (
            "inactive su/sg/ex",
            "ln=target:su=:sg=:ex=:mh=36:fi=30:or=33",
            inactive_all,
        ),
    ];
    let inputrc = "\"\\C-o\": possible-filename-completions\nset completion-query-items 999\nset colored-stats on\nset page-completions off";

    for (case, colors, expected_styles) in cases {
        let env = [("LS_COLORS", colors)];
        let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
        for (implementation, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert_eq!(
                visible_completion_listing_tokens(output, &listing_prompt, 80),
                expected_rows,
                "complete multi-hard-link listing for {implementation}, {case}: {output:?}"
            );
            for (name, style) in expected_styles {
                let colored = format!("\x1b[{style}m{name}\x1b[0m");
                assert_eq!(
                    output.matches(&colored).count(),
                    1,
                    "expected exactly one {colored:?} for {implementation}, {case}: {output:?}"
                );
                assert!(
                    !output.contains(&format!("\x1b[m{name}\x1b[0m")),
                    "empty SGR for {name} in {implementation}, {case}: {output:?}"
                );
            }
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected_line.as_str()),
                "accepted line for {implementation}, {case}: {output:?}"
            );
        }
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "accepted line differs for {case}\nBash: {bash:?}\nSushline: {sushline:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_measure_inactive_setid_ln_target_colors() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("Inactive set-ID ln=target colors were measured on Readline 8.3 p6");
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    for (name, mode) in [
        ("target-0644", 0o644),
        ("target-04644", 0o4644),
        ("target-02644", 0o2644),
        ("target-06644", 0o6644),
        ("target-0755", 0o755),
        ("target-04755", 0o4755),
        ("target-02755", 0o2755),
        ("target-06755", 0o6755),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, b"").expect("write set-ID target");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod set-ID target");
        let actual = fs::metadata(&path)
            .expect("stat set-ID target")
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(actual, mode, "set-ID target {name} lost its mode");
    }
    fs::write(dir.path().join("match-regular.txt"), b"").expect("write control");
    for (link, target) in [
        ("match-plain-target.txt", "target-0644"),
        ("match-suid-plain.txt", "target-04644"),
        ("match-sgid-plain.txt", "target-02644"),
        ("match-both-plain.txt", "target-06644"),
        ("match-plain-exec.txt", "target-0755"),
        ("match-suid-exec.txt", "target-04755"),
        ("match-sgid-exec.txt", "target-02755"),
        ("match-both-exec.txt", "target-06755"),
    ] {
        symlink(target, dir.path().join(link)).expect("link fixture");
    }

    let typed = format!("{}/match-\x0f\r", dir.path().display());
    let listing_prompt = format!("{READY_PROMPT}{}/match-", dir.path().display());
    let expected_line = format!("{}/match-", dir.path().display());
    let inputrc = "\"\\C-o\": possible-filename-completions\nset completion-query-items 999\nset colored-stats on\nset visible-stats on";
    // Pinned GNU Readline 8.3 p6 matrix for ln=target regular-file targets:
    // active su/sg win for the matching set-ID bit (both bits use su);
    // with empty or reset su/sg, non-executable set-ID links use the
    // regular-file .txt suffix color like the control, while executable
    // set-ID links fall back to ex.
    let cases = [
        (
            "active su/sg",
            "ln=target:fi=34:ex=35:*.txt=32:su=31:sg=33",
            [
                ("match-regular.txt", "32"),
                ("match-plain-target.txt", "32"),
                ("match-suid-plain.txt", "31"),
                ("match-sgid-plain.txt", "33"),
                ("match-both-plain.txt", "31"),
                ("match-plain-exec.txt", "35"),
                ("match-suid-exec.txt", "31"),
                ("match-sgid-exec.txt", "33"),
                ("match-both-exec.txt", "31"),
            ],
        ),
        (
            "empty su/sg",
            "ln=target:fi=34:ex=35:*.txt=32:su=:sg=",
            [
                ("match-regular.txt", "32"),
                ("match-plain-target.txt", "32"),
                ("match-suid-plain.txt", "32"),
                ("match-sgid-plain.txt", "32"),
                ("match-both-plain.txt", "32"),
                ("match-plain-exec.txt", "35"),
                ("match-suid-exec.txt", "35"),
                ("match-sgid-exec.txt", "35"),
                ("match-both-exec.txt", "35"),
            ],
        ),
        (
            "reset su/sg",
            "ln=target:fi=34:ex=35:*.txt=32:su=0:sg=00",
            [
                ("match-regular.txt", "32"),
                ("match-plain-target.txt", "32"),
                ("match-suid-plain.txt", "32"),
                ("match-sgid-plain.txt", "32"),
                ("match-both-plain.txt", "32"),
                ("match-plain-exec.txt", "35"),
                ("match-suid-exec.txt", "35"),
                ("match-sgid-exec.txt", "35"),
                ("match-both-exec.txt", "35"),
            ],
        ),
    ];

    for (case, colors, expected_styles) in cases {
        let env = [("LS_COLORS", colors)];
        let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &env);
        let bash_rows = visible_completion_listing_tokens(&bash, &listing_prompt, 80);
        let sushline_rows = visible_completion_listing_tokens(&sushline, &listing_prompt, 80);
        assert_eq!(
            sushline_rows, bash_rows,
            "complete inactive set-ID listing parity for {case}: {bash:?} vs {sushline:?}"
        );
        let mut listed: Vec<String> = bash_rows.into_iter().flatten().collect();
        listed.sort();
        let mut expected_tokens: Vec<String> = expected_styles
            .iter()
            .map(|(name, _)| {
                if *name == "match-regular.txt" {
                    (*name).to_owned()
                } else {
                    format!("{name}@")
                }
            })
            .collect();
        expected_tokens.sort();
        assert_eq!(
            listed, expected_tokens,
            "complete inactive set-ID listing for {case}: {bash:?}"
        );
        for (implementation, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            for (name, style) in expected_styles {
                let colored = format!("\x1b[{style}m{name}\x1b[0m");
                assert_eq!(
                    output.matches(&colored).count(),
                    1,
                    "expected exactly one {colored:?} for {implementation}, {case}: {output:?}"
                );
                if name == "match-regular.txt" {
                    assert!(
                        !output.contains(&format!("{name}@")),
                        "regular-file control must not carry a symlink marker ({implementation}, {case}): {output:?}"
                    );
                    continue;
                }
                let after = output
                    .split_once(&colored)
                    .unwrap_or_else(|| {
                        panic!("missing {colored:?} for {implementation}, {case}: {output:?}")
                    })
                    .1;
                assert!(
                    after
                        .strip_prefix("\x1b[K")
                        .unwrap_or(after)
                        .starts_with('@'),
                    "the symlink marker must follow the reset, outside colored text ({implementation}, {case}): {output:?}"
                );
                assert!(
                    !output.contains(&format!("\x1b[{style}m{name}@\x1b[0m")),
                    "the symlink marker must not be colored ({implementation}, {case}): {output:?}"
                );
            }
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected_line.as_str()),
                "accepted line for {implementation}, {case}: {output:?}"
            );
        }
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "accepted line differs for {case}\nBash: {bash:?}\nSushline: {sushline:?}"
        );
    }
}
