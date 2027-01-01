//! Filename completion, quoting, matching, and raw-byte cases.

use super::*;

#[cfg(unix)]
#[test]
fn bash_and_sushline_compare_resize_during_completion_query() {
    require_oracle_host();
    let root = tempfile::tempdir().expect("completion resize root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("create completion resize cwd");
    for name in ["alpha", "alpine"] {
        fs::write(cwd.join(name), b"").expect("write completion candidate");
    }
    let home = root.path().join("home");
    fs::create_dir(&home).expect("create completion resize HOME");
    let inputrc = r#""\C-o": possible-completions
set completion-query-items 1
set page-completions off"#;
    let initial_size = pty_size(24, 80);
    let resized_size = pty_size(12, 32);
    let steps = [(READY_PROMPT, b"echo al\x0f".as_slice())];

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
            marker: "Display all 2 possibilities?",
            size: resized_size,
            post_resize_marker: None,
            after_keys: b"n\r",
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
            marker: "Display all 2 possibilities?",
            size: resized_size,
            post_resize_marker: None,
            after_keys: b"n\r",
        },
        "SUSHLINE_ACCEPTED:",
    );

    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "completion-query resize behavior differs\nBash: {bash:?}\nSushline: {sushline:?}"
    );
}

#[cfg(unix)]
#[test]
fn export_completions_match_bash_records() {
    use portable_pty::CommandBuilder;

    require_oracle_host();
    let inputrc_text = "\"\\C-o\": export-completions\n";
    let fixtures: [(&str, &str, &[&str], &str, &str); 4] = [
        (
            "UTF-8 word",
            "probe é al",
            &["alpha", "alpine"],
            "\r\n3\r\nal\r\n9:11\r\nalp\r\nalpha\r\nalpine\r\n",
            "probe é al",
        ),
        (
            "empty word and empty common prefix",
            "probe ",
            &["alpha", "bravo"],
            "\r\n3\r\n\r\n6:6\r\n\r\nalpha\r\nbravo\r\n",
            "probe ",
        ),
        (
            "single candidate",
            "probe al",
            &["alpha"],
            "\r\n1\r\nal\r\n6:8\r\nalpha\r\n",
            "probe al",
        ),
        (
            "no matches",
            "probe z",
            &[],
            "\r\n0\r\nz\r\n6:7\r\n",
            "probe z",
        ),
    ];

    for (fixture, line, candidates, records, accepted) in fixtures {
        let root = tempfile::tempdir().expect("completion oracle root");
        let home = root.path().join("home");
        fs::create_dir(&home).expect("create fixture HOME");
        let cwd = root.path().join("cwd");
        fs::create_dir(&cwd).expect("create completion cwd");
        for candidate in candidates {
            fs::write(cwd.join(candidate), b"").expect("write completion candidate");
        }
        let inputrc = root.path().join("inputrc");
        fs::write(&inputrc, inputrc_text).expect("write export-completions inputrc");
        let home = home.to_string_lossy().into_owned();
        let histfile = root.path().join("history").to_string_lossy().into_owned();
        let inputrc = inputrc.to_string_lossy().into_owned();
        let mut command = CommandBuilder::new("bash");
        let bash_script = "stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p \"$READLINE_PROMPT\" line; printf '%s%s\\n%s\\n' \"$BASH_ACCEPTED_MARKER\" \"$line\" \"$BASH_ACCEPTED_END\"";
        command.args(["--noprofile", "--norc", "-i", "-c", bash_script]);
        command.env("HOME", &home);
        command.env("HISTFILE", &histfile);
        command.env("INPUTRC", &inputrc);
        command.env("READLINE_PROMPT", "READ_READY>");
        command.env("BASH_ACCEPTED_MARKER", "\u{1f}BASH_ACCEPTED:");
        command.env("BASH_ACCEPTED_END", "BASH_ACCEPTED_END");
        command.env("LC_ALL", "C.UTF-8");
        let size = pty_size(24, 80);
        let keys = format!("{line}\x0f\r");
        let bash = String::from_utf8_lossy(&run_pty_steps_in_dir_with_size_raw_until_count(
            command,
            &[("READ_READY>", keys.as_bytes())],
            &cwd,
            size,
            "BASH_ACCEPTED_END",
            1,
            PTY_HANG_BOUND,
        ))
        .into_owned();
        let sushline = run_sushline_harness_with_inputrc_and_env_in_dir(
            keys.as_bytes(),
            inputrc_text,
            &[("HOME", &home), ("LC_ALL", "C.UTF-8")],
            &cwd,
        );

        for (editor, output) in [("Bash", bash.as_str()), ("Sushline", sushline.as_str())] {
            assert!(
                output.contains(records),
                "{editor} {fixture} export records: {output:?}"
            );
            let record_end = output.find(records).unwrap() + records.len();
            let after_records = &output[record_end..];
            let redraw = if editor == "Bash" { "\r\n\x1b" } else { "\x1b" };
            assert!(
                after_records.starts_with(redraw),
                "{editor} wrote extra data after {fixture} export records: {output:?}"
            );
            assert_eq!(bell_count(output), 0, "{editor} {fixture}: {output:?}");
        }
        assert_eq!(
            accepted_line_after_marker(&bash, "\u{1f}BASH_ACCEPTED:").as_deref(),
            Some(accepted),
            "Bash {fixture}: {bash:?}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(accepted),
            "Sushline {fixture}: {sushline:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn export_filename_suffix_records_match_readline_8_3() {
    use std::os::unix::fs::PermissionsExt;

    require_oracle_host();
    if !super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE) {
        eprintln!("Filename export suffixes were measured on Readline 8.3");
        return;
    }

    let root = tempfile::tempdir().expect("completion oracle root");
    let home = root.path().join("home");
    fs::create_dir(&home).expect("create fixture HOME");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("create completion cwd");
    fs::create_dir(cwd.join("match-dir")).expect("create matching directory");
    fs::write(cwd.join("match-file"), b"").expect("create ordinary match");
    let executable = cwd.join("match-run");
    fs::write(&executable, b"").expect("create executable match");
    let mut permissions = fs::metadata(&executable)
        .expect("stat executable match")
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&executable, permissions).expect("mark executable match");

    let inputrc = "\"\\C-o\": export-completions\nset mark-directories on\nset visible-stats on\n";
    let line = "probe ./match-";
    let records =
        "\r\n4\r\n./match-\r\n6:14\r\n./match-\r\n./match-dir/\r\n./match-file\r\n./match-run*\r\n";
    let keys = format!("{line}\x0f\r");
    let home = home.to_string_lossy().into_owned();
    let env = [("HOME", home.as_str()), ("LC_ALL", "C.UTF-8")];
    let bash =
        run_bash_readline_with_inputrc_file_and_env_in_dir(keys.as_bytes(), inputrc, &env, &cwd);
    let sushline =
        run_sushline_harness_with_inputrc_and_env_in_dir(keys.as_bytes(), inputrc, &env, &cwd);

    for (editor, output) in [("Bash", bash.as_str()), ("Sushline", sushline.as_str())] {
        let start = output
            .find(records)
            .unwrap_or_else(|| panic!("{editor} exported filename records: {output:?}"));
        assert_eq!(
            output.matches(records).count(),
            1,
            "{editor} duplicated exported filename records: {output:?}"
        );
        let after_records = &output[start + records.len()..];
        let redraw = if editor == "Bash" { "\r\n\x1b" } else { "\x1b" };
        assert!(
            after_records.starts_with(redraw),
            "{editor} wrote extra data after filename export records: {output:?}"
        );
        assert_eq!(bell_count(output), 0, "{editor}: {output:?}");
        assert_eq!(
            accepted_line(output).as_deref(),
            Some(line),
            "{editor}: {output:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn empty_initial_single_quote_prefix_matches_bash_5_3() {
    // Keep inputrc outside cwd so it cannot affect the empty-prefix matches.
    // X marks the insertion point; each fixture remains isolated by cwd.
    let root = tempfile::tempdir().expect("temp completion root");
    let home = root.path().join("home");
    fs::create_dir(&home).expect("create fixture HOME");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];
    let inputrc_path = root.path().join("inputrc");
    let fixtures: [(&str, &[&str], &[u8], usize); 4] = [
        ("safe-prefix", &["safe-one", "safe-two"], b"echo 'safe-X", 1),
        (
            "eagle-prefix",
            &["eagle-one", "eagle-two"],
            b"echo 'eagle-X",
            1,
        ),
        ("unique-match", &["safe-one"], b"echo 'safe-one' X", 0),
        ("no-common-prefix", &["safe-one", "tall-two"], b"echo 'X", 1),
    ];
    assert_batched_empty_prefix_quotes(root.path(), &inputrc_path, &env, b"echo '", &fixtures);
}

#[cfg(unix)]
#[test]
fn ansi_c_filename_matching_respects_hidden_file_rules() {
    let root = tempfile::tempdir().expect("temp completion root");
    let home = root.path().join("home");
    let cwd = root.path().join("cwd");
    fs::create_dir(&home).expect("create fixture HOME");
    fs::create_dir(&cwd).expect("create fixture cwd");
    fs::write(cwd.join(".safe-hidden"), b"").expect("write hidden fixture");
    fs::write(cwd.join("safe-visible"), b"").expect("write visible fixture");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];
    struct Fixture<'a> {
        match_hidden: &'a str,
        keys: &'a [u8],
        expected: &'a [u8],
        expected_bells: usize,
    }
    let fixtures = [
        Fixture {
            match_hidden: "off",
            keys: b"echo $'\x0fX\r",
            expected: b"echo 'safe-visible' X",
            expected_bells: 0,
        },
        Fixture {
            match_hidden: "on",
            keys: b"echo $'\x0fX\r",
            expected: b"echo $'X",
            expected_bells: 1,
        },
        Fixture {
            match_hidden: "off",
            keys: b"echo $'.\x0fX\r",
            expected: b"echo '.'X",
            expected_bells: 1,
        },
        Fixture {
            match_hidden: "on",
            keys: b"echo $'.\x0fX\r",
            expected: b"echo '.'X",
            expected_bells: 1,
        },
        Fixture {
            match_hidden: "off",
            keys: b"echo $'.s\x0fX\r",
            expected: b"echo '.safe-hidden' X",
            expected_bells: 0,
        },
        Fixture {
            match_hidden: "on",
            keys: b"echo $'.s\x0fX\r",
            expected: b"echo '.safe-hidden' X",
            expected_bells: 0,
        },
    ];
    for fixture in fixtures {
        let inputrc = format!(
            "\"\\C-o\": complete\nset match-hidden-files {}\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off",
            fixture.match_hidden
        );
        let output =
            run_sushline_harness_with_inputrc_and_env_in_dir(fixture.keys, &inputrc, &env, &cwd);
        assert_eq!(
            accepted_line(&output).as_deref().map(str::as_bytes),
            Some(fixture.expected)
        );
        assert_eq!(bell_count(&output), fixture.expected_bells);
    }
}

#[cfg(unix)]
#[test]
fn ansi_c_filename_matching_respects_case_and_separator_mapping() {
    if !c_utf8_locale_available() {
        return;
    }

    let root = tempfile::tempdir().expect("temp completion root");
    let home = root.path().join("home");
    fs::create_dir(&home).expect("create fixture HOME");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("LC_ALL", "C.UTF-8"), ("HOME", home_path.as_str())];
    struct Fixture<'a> {
        name: &'a str,
        candidate: &'a str,
        prefix: &'a str,
        ignore_case: bool,
        map_case: bool,
        expected: &'a [u8],
        expected_bells: usize,
    }
    let fixtures = [
        Fixture {
            name: "case-insensitive",
            candidate: "AlphaFile",
            prefix: "alp",
            ignore_case: true,
            map_case: false,
            expected: b"echo 'AlphaFile' X",
            expected_bells: 0,
        },
        Fixture {
            name: "mapped-separator",
            candidate: "Alpha-DIR",
            prefix: "alpha_d",
            ignore_case: true,
            map_case: true,
            expected: b"echo 'Alpha-DIR' X",
            expected_bells: 0,
        },
        Fixture {
            name: "mapping-disabled",
            candidate: "Alpha-DIR",
            prefix: "alpha_d",
            ignore_case: true,
            map_case: false,
            expected: b"echo $'alpha_dX",
            expected_bells: 1,
        },
        Fixture {
            name: "case-insensitive-disabled",
            candidate: "Alpha-DIR",
            prefix: "alpha_d",
            ignore_case: false,
            map_case: true,
            expected: b"echo $'alpha_dX",
            expected_bells: 1,
        },
    ];
    for fixture in fixtures {
        let cwd = root.path().join(fixture.name);
        fs::create_dir(&cwd).expect("create fixture cwd");
        fs::write(cwd.join(fixture.candidate), b"").expect("write fixture file");
        let inputrc = format!(
            "\"\\C-o\": complete-filename\nset completion-ignore-case {}\nset completion-map-case {}\nset mark-directories off\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off",
            if fixture.ignore_case { "on" } else { "off" },
            if fixture.map_case { "on" } else { "off" },
        );
        let mut keys = format!("echo $'{}", fixture.prefix).into_bytes();
        keys.extend_from_slice(b"\x0fX\r");
        let output = run_sushline_harness_with_inputrc_and_env_in_dir(&keys, &inputrc, &env, &cwd);
        assert_eq!(
            accepted_line(&output).as_deref().map(str::as_bytes),
            Some(fixture.expected)
        );
        assert_eq!(bell_count(&output), fixture.expected_bells);
    }
}

#[cfg(unix)]
#[test]
fn bash_fullquote_only_changes_quoted_match_listing_for_ordinary_quotes() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).unwrap();
    let inputrc =
        "set show-all-if-unmodified on\nset show-all-if-ambiguous off\nset page-completions off";
    let fixtures: &[(&[u8], &str, &[u8], bool)] = &[
        (b"echo 'a'\t\x07", "", b"echo 'a'", false),
        (b"echo 'a'\t\x07", "-o fullquote", b"echo a", true),
        (b"echo $'\\x61'\t\x07", "", b"echo $'\\x61'", false),
        (
            b"echo $'\\x61'\t\x07",
            "-o fullquote",
            b"echo $'\\x61'",
            false,
        ),
    ];

    for (input, options, expected_line, displays_matches) in fixtures {
        let bash = run_bash_programmable_completion_in_dir(
            input,
            inputrc,
            options,
            Some("ab\x1fac"),
            &cwd,
        );
        assert!(
            bash.windows(b"BASH_COMPLETION_INVOKED:1".len())
                .any(|window| window == b"BASH_COMPLETION_INVOKED:1"),
            "Bash completion callback was not invoked for options={options}"
        );
        assert_eq!(
            bash_line_buffer_bytes(&bash),
            *expected_line,
            "options={options}, input={:?}",
            String::from_utf8_lossy(input)
        );
        assert_eq!(raw_bell_count(&bash), 0, "options={options}");
        for candidate in [b"ab".as_slice(), b"ac".as_slice()] {
            assert_eq!(
                bash.windows(candidate.len())
                    .any(|window| window == candidate),
                *displays_matches,
                "display for options={options}, input={:?}, candidate={:?}",
                String::from_utf8_lossy(input),
                String::from_utf8_lossy(candidate)
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_show_all_if_unmodified_lists_candidates_without_common_prefix() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).unwrap();
    let inputrc =
        "set show-all-if-unmodified on\nset show-all-if-ambiguous off\nset page-completions off";
    let bash = run_bash_programmable_completion_in_dir(
        b"echo \t\x07",
        inputrc,
        "",
        Some("ab\x1fcd"),
        &cwd,
    );

    assert!(
        bash.windows(b"BASH_COMPLETION_INVOKED:1".len())
            .any(|window| window == b"BASH_COMPLETION_INVOKED:1"),
        "Bash completion callback was not invoked"
    );
    assert_eq!(bash_line_buffer_bytes(&bash), b"echo ");
    assert!(bash.windows(2).any(|window| window == b"ab"));
    assert!(bash.windows(2).any(|window| window == b"cd"));
    assert_eq!(raw_bell_count(&bash), 0);
}

#[cfg(unix)]
#[test]
fn initial_open_double_quote_common_prefix_matches_bash_5_3() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    // The inputrc file stays outside cwd so it cannot become an empty-prefix candidate.
    // Bash PTY observations cover open double quotes, including an escaped literal quote.
    let root = tempfile::tempdir().expect("temp completion root");
    let home = root.path().join("home");
    fs::create_dir(&home).expect("create fixture HOME");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];
    struct Fixture<'a> {
        name: &'a str,
        filenames: &'a [&'a [u8]],
        keys: &'a [u8],
        expected_line: &'a [u8],
        expected_bells: usize,
    }
    let fixtures = [
        Fixture {
            name: "empty-prefix",
            filenames: &[b"safe-one", b"safe-two"],
            keys: b"echo \"\x0fX\r",
            expected_line: b"echo \"safe-X",
            expected_bells: 1,
        },
        Fixture {
            name: "typed-prefix",
            filenames: &[b"safe-one", b"safe-two"],
            keys: b"echo \"sa\x0fX\r",
            expected_line: b"echo \"safe-X",
            expected_bells: 1,
        },
        Fixture {
            name: "unique-match",
            filenames: &[b"safe-one"],
            keys: b"echo \"\x0fX\r",
            expected_line: b"echo \"safe-one\" X",
            expected_bells: 0,
        },
        Fixture {
            name: "no-common-prefix",
            filenames: &[b"safe-one", b"tall-two"],
            keys: b"echo \"\x0fX\r",
            expected_line: b"echo \"X",
            expected_bells: 1,
        },
        Fixture {
            name: "escaped-quote",
            filenames: &[b"safe\"one", b"safe\"only"],
            keys: b"echo \"safe\\\"\x0fX\r",
            expected_line: b"echo \"safe\\\"onX",
            expected_bells: 1,
        },
    ];
    for fixture in fixtures {
        let cwd = root.path().join(fixture.name);
        fs::create_dir(&cwd).expect("create fixture cwd");
        for name in fixture.filenames {
            fs::write(cwd.join(OsString::from_vec(name.to_vec())), b"")
                .expect("write fixture filename");
        }
        for command in ["complete", "complete-filename"] {
            for skip_completed_text in ["off", "on"] {
                let inputrc = format!(
                    "\"\\C-o\": {command}\nset skip-completed-text {skip_completed_text}\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off"
                );
                let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(
                    fixture.keys,
                    &inputrc,
                    &env,
                    &cwd,
                );
                let sushline = run_sushline_harness_with_inputrc_and_env_in_dir(
                    fixture.keys,
                    &inputrc,
                    &env,
                    &cwd,
                );
                let context = format!(
                    "{}, {command}, skip-completed-text={skip_completed_text}",
                    fixture.name
                );
                let expected_line = String::from_utf8(fixture.expected_line.to_vec()).unwrap();
                assert_bash_sushline_line_and_bells(
                    &context,
                    &expected_line,
                    fixture.expected_bells,
                    &bash,
                    &sushline,
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_skip_completed_filename_text_like_bash_5_3() {
    let dir = tempfile::tempdir().expect("temp completion directory");
    fs::write(dir.path().join("alpha-one"), "").expect("write completion fixture");

    // Bash 5.3 PTY runtime observations for this single filename and a cursor
    // immediately before its `one` suffix; these are not source proof.
    for (skip_completed, initial, expected) in [
        ("off", "alpha-one", "alpha-oneone"),
        ("on", "alpha-one", "alpha-one "),
        ("on", "alpha-oneX", "alpha-oneX"),
        ("on", "alpha-z", "alpha-onez"),
        ("off", "alpha-one rest", "alpha-oneone rest"),
        ("on", "alpha-one rest", "alpha-one rest"),
        ("off", "alpha- rest", "alpha-one rest"),
        ("on", "alpha- rest", "alpha-one rest"),
    ] {
        let inputrc = format!(
            "\"\\C-o\": complete-filename\nset skip-completed-text {skip_completed}\nset completion-query-items 999\nset page-completions off"
        );
        let mut keys = initial.as_bytes().to_vec();
        keys.extend_from_slice(b"\x01");
        keys.extend_from_slice(&[b'\x06'; b"alpha-".len()]);
        keys.extend_from_slice(b"\x0f\r");

        let bash =
            run_bash_readline_with_inputrc_file_and_env_in_dir(&keys, &inputrc, &[], dir.path());
        let sushline =
            run_sushline_harness_with_inputrc_and_env_in_dir(&keys, &inputrc, &[], dir.path());
        let context = format!("skip-completed-text={skip_completed}, initial={initial:?}");
        assert_bash_sushline_line(&context, expected, &bash, &sushline);
    }
}

#[cfg(unix)]
#[test]
fn bash_directory_fallback_options_use_reopened_segment_scope() {
    // Bash 5.3 PTY runtime observations for these isolated fixtures only.
    let root = tempfile::tempdir().expect("temp completion root");
    let cases: [(&str, &str, &[&str], &str); 3] = [
        (
            "default-plusdirs",
            "-o default -o plusdirs",
            &["safe-one", "safe-two", "eagle-one", "eagle-two", "safe-dir"],
            "echo 'sa'f'eagle-X",
        ),
        (
            "dirnames",
            "-o dirnames",
            &["safe-one", "safe-two", "eagle-dir-one", "eagle-dir-two"],
            "echo 'sa'f'eagle-dir-X",
        ),
        (
            "plusdirs-only",
            "-o plusdirs",
            &["eagle-dir-one", "eagle-dir-two", "safe-dir-one"],
            "echo 'sa'f'eagle-dir-X",
        ),
    ];
    let inputrc =
        "set show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off";
    for (kind, options, names, expected) in cases {
        let cwd = root.path().join(kind);
        fs::create_dir(&cwd).expect("create cwd");
        for name in names.iter().copied() {
            let path = cwd.join(name);
            if name.contains("-dir-") || name.ends_with("-dir") {
                fs::create_dir(&path).expect("create directory fixture");
            } else {
                fs::write(&path, b"").expect("write file fixture");
            }
        }
        let bash = run_bash_programmable_completion_in_dir(
            b"echo 'sa'f'e\tX\x07",
            inputrc,
            options,
            None,
            &cwd,
        );
        assert!(
            bash.windows(b"BASH_COMPLETION_INVOKED:1".len())
                .any(|window| window == b"BASH_COMPLETION_INVOKED:1"),
            "programmable callback did not run for {options}: {}",
            String::from_utf8_lossy(&bash)
        );
        assert_eq!(
            bash_line_buffer_bytes(&bash),
            expected.as_bytes(),
            "option={options}\n{}",
            String::from_utf8_lossy(&bash)
        );
        assert_eq!(raw_bell_count(&bash), 1, "option={options}");
    }
}

#[cfg(unix)]
#[test]
fn bash_default_filename_fallback_uses_reopened_segment_scope() {
    // Bash 5.3 PTY runtime evidence for the exact programmable-completion
    // fallback: callbacks return no candidates and `-o default` completes the
    // reopened `e` segment. Keep fixtures isolated to this temporary cwd.
    let dir = tempfile::tempdir().expect("temp completion directory");
    for name in ["safe-one", "safe-two", "eagle-one", "eagle-two"] {
        fs::write(dir.path().join(name), "").expect("write completion fixture");
    }
    let inputrc =
        "set show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off";
    let bash = run_bash_programmable_completion_in_dir(
        b"echo 'sa'f'e\tX\x07",
        inputrc,
        "-o default",
        None,
        dir.path(),
    );

    assert!(
        bash.windows(b"BASH_COMPLETION_INVOKED:1".len())
            .any(|window| window == b"BASH_COMPLETION_INVOKED:1"),
        "programmable callback did not run: {}",
        String::from_utf8_lossy(&bash)
    );
    assert_eq!(bash_line_buffer_bytes(&bash), b"echo 'sa'f'eagle-X");
    assert_eq!(raw_bell_count(&bash), 1);
}

#[cfg(unix)]
#[test]
fn bash_plusdirs_supplements_nonempty_programmable_candidates() {
    let root = tempfile::tempdir().expect("temp root");
    let cwd = root.path().join("cwd");
    let nested = cwd.join("segment");
    fs::create_dir_all(&nested).expect("create fixture segment");
    fs::create_dir(nested.join("eagle-dir-one")).expect("create first directory");
    fs::create_dir(nested.join("eagle-dir-two")).expect("create second directory");
    let inputrc = r#""\C-o": possible-completions
set completion-query-items 999
set page-completions off"#;
    let response = Some("saf./segment/eagle-app");
    let possible = run_bash_programmable_completion_in_dir(
        b"echo 'sa'f'./segment/e\x0f\x07",
        inputrc,
        "-o plusdirs",
        response,
        &cwd,
    );
    assert!(
        possible
            .windows(b"BASH_COMPLETION_INVOKED:1".len())
            .any(|window| window == b"BASH_COMPLETION_INVOKED:1"),
        "programmable callback did not run: {}",
        String::from_utf8_lossy(&possible)
    );
    for candidate in [
        b"eagle-app".as_slice(),
        b"eagle-dir-one/",
        b"eagle-dir-two/",
    ] {
        assert!(
            possible
                .windows(candidate.len())
                .any(|window| window == candidate),
            "missing possible completion {:?}: {}",
            String::from_utf8_lossy(candidate),
            String::from_utf8_lossy(&possible)
        );
    }
    assert_eq!(bash_line_buffer_bytes(&possible), b"echo 'sa'f'./segment/e");
    assert_eq!(raw_bell_count(&possible), 0);

    let completed = run_bash_programmable_completion_in_dir(
        b"echo 'sa'f'./segment/e\tX\x07",
        inputrc,
        "-o plusdirs",
        response,
        &cwd,
    );
    assert!(
        completed
            .windows(b"BASH_COMPLETION_INVOKED:1".len())
            .any(|window| window == b"BASH_COMPLETION_INVOKED:1"),
        "programmable callback did not run: {}",
        String::from_utf8_lossy(&completed)
    );
    assert_eq!(
        bash_line_buffer_bytes(&completed),
        b"echo 'sa'f'./segment/eX"
    );
    assert_eq!(raw_bell_count(&completed), 1);
}

#[test]
fn bash_readline_and_sushline_dynamic_history_completion_uses_common_prefix() {
    let inputrc = r#""\C-o": dynamic-complete-history"#;
    let history = ["echo alpha", "echo alpine"];
    let keys = b"al\x0f\r";
    let bash = run_bash_readline_with_bindings_and_history(keys, inputrc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &history);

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
fn bash_readline_and_sushline_accept_same_named_command_word_motion() {
    let keys = b"one two/three\x18\x01X\r";
    let inputrc = r#""\C-x\C-a": shell-backward-word"#;
    let bash = run_bash_readline_with_bindings(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_bash_sushline_line("shell-backward-word", "one Xtwo/three", &bash, &sushline);
}

#[test]
fn bash_readline_and_sushline_accept_same_command_word_motion_over_metacharacters() {
    let inputrc = r#""\C-o": shell-forward-word"#;
    let inputrc_dir = tempfile::tempdir().expect("inputrc directory");
    let cwd = std::env::current_dir().expect("current directory");
    let cases = [
        (
            "forward over a metacharacter",
            b"echo foo|bar\x01\x0fX\r".as_slice(),
            "echoX foo|bar",
        ),
        (
            "forward twice across a process substitution",
            b"cat <(echo hi)|wc\x01\x0f\x0fX\r".as_slice(),
            "cat <(echoX hi)|wc",
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected)| BatchedReadCase {
            context,
            bash_keys: keys,
            sushline_keys: keys,
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_read_cases(
        &cwd,
        &inputrc_dir.path().join("inputrc"),
        inputrc,
        &[],
        "",
        BatchedBashCapture::Accepted,
        &batched,
    );
}

#[test]
fn bash_readline_and_sushline_accept_same_shell_kill_word() {
    for (inputrc, keys) in [
        (
            r#""\C-o": shell-kill-word"#,
            b"foo|bar\x01\x0fX\r".as_slice(),
        ),
        (
            "\"\\C-p\": shell-forward-word\n\"\\C-o\": shell-kill-word",
            b"cat <(echo hi)|wc\x01\x10\x0fX\r".as_slice(),
        ),
        (
            "\"\\C-p\": shell-forward-word\n\"\\C-o\": shell-backward-kill-word",
            b"cat <(echo hi)|wc\x01\x10\x10\x0fX\r".as_slice(),
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "inputrc={inputrc:?}\nkeys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_shell_transpose_words() {
    let inputrc = r#""\C-o": shell-transpose-words"#;
    let inputrc_dir = tempfile::tempdir().expect("inputrc directory");
    let cwd = std::env::current_dir().expect("current directory");
    let cases = [
        (
            "quoted middle word",
            b"one \"two words\" three\x0f\r".as_slice(),
            "one three \"two words\"",
        ),
        (
            "word after a process substitution",
            b"cat <(echo hi) tail\x0f\r".as_slice(),
            "cat <(echo tail) hi",
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected)| BatchedReadCase {
            context,
            bash_keys: keys,
            sushline_keys: keys,
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_read_cases(
        &cwd,
        &inputrc_dir.path().join("inputrc"),
        inputrc,
        &[],
        "",
        BatchedBashCapture::Accepted,
        &batched,
    );
}

#[test]
fn bash_readline_and_sushline_shell_transpose_words_numeric_arguments() {
    // X exposes accepted-line cursor placement; display and bell behavior are
    // not asserted for these numeric fallback-path cases.
    let inputrc = r#""\C-o": shell-transpose-words"#;
    type Case = (&'static str, Option<usize>, &'static [u8], &'static str);
    let cases: &[Case] = &[
        ("interior_plain", Some(3), b"", "two oneX three four"),
        (
            "interior_positive_2",
            Some(3),
            b"\x1b2",
            "three two oneX four",
        ),
        (
            "interior_negative_1",
            Some(3),
            b"\x1b-1",
            "oneX two three four",
        ),
        ("interior_zero", Some(3), b"\x1b0", "oneX two three four"),
        ("eol_plain", None, b"", "one two four threeX"),
        ("eol_positive_2", None, b"\x1b2", "one four three twoX"),
        ("eol_negative_1", None, b"\x1b-1", "one two three fourX"),
        ("eol_zero", None, b"\x1b0", "one two three fourX"),
    ];
    let rows = cases
        .iter()
        .map(|(name, position, argument, expected)| {
            let mut keys = b"one two three four".to_vec();
            if let Some(forward_chars) = position {
                keys.push(0x01);
                keys.extend(std::iter::repeat_n(0x06, *forward_chars));
            }
            keys.extend_from_slice(argument);
            keys.extend_from_slice(b"\x0fX\r");
            (*name, keys, *expected)
        })
        .collect::<Vec<_>>();
    let batched = rows
        .iter()
        .map(|(context, keys, expected)| BatchedReadCase {
            context,
            bash_keys: keys,
            sushline_keys: keys,
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    let inputrc_dir = tempfile::tempdir().expect("inputrc directory");
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_read_cases(
        &cwd,
        &inputrc_dir.path().join("inputrc"),
        inputrc,
        &[],
        "",
        BatchedBashCapture::Accepted,
        &batched,
    );
}

#[test]
fn bash_readline_and_sushline_complete_filename_ignoring_case() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("AlphaFile");
    fs::write(&file, "").expect("write fixture");
    let typed = format!("{}/alp\t\r", dir.path().display());
    let expected = format!("{}/AlphaFile ", dir.path().display());
    let inputrc = "set completion-ignore-case on";

    let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), inputrc);
    let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);

    assert_bash_sushline_line(
        "completion-ignore-case filename",
        &expected,
        &bash,
        &sushline,
    );
}

#[test]
fn completion_ignore_case_matches_utf8_case_pairs_only_in_utf8_locale() {
    if !c_utf8_locale_available() {
        return;
    }

    // Bash 5.3 PTY runtime observations, not source proof: the accented pair
    // matches under C.UTF-8 and remains distinct under C.
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("ÄLPHA"), "").expect("write fixture");
    let typed = format!("{}/älp\t\r", dir.path().display());
    let matched = format!("{}/ÄLPHA ", dir.path().display());
    let unmatched = format!("{}/älp", dir.path().display());
    let inputrc = "set completion-ignore-case on";

    let locale_env = [("LC_ALL", "C.UTF-8")];
    let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &locale_env);
    let sushline =
        run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &locale_env);
    assert_bash_sushline_line("C.UTF-8 case-fold match", &matched, &bash, &sushline);

    let locale_env = [("LC_ALL", "C")];
    let c_typed = format!("{}/alp\t\r", dir.path().display());
    let c_unmatched = format!("{}/alp", dir.path().display());
    let bash =
        run_bash_readline_with_inputrc_file_and_env(c_typed.as_bytes(), inputrc, &locale_env);
    let sushline =
        run_sushline_harness_with_inputrc_and_env(c_typed.as_bytes(), inputrc, &locale_env);
    assert_bash_sushline_line(
        "C-locale case remains distinct",
        &c_unmatched,
        &bash,
        &sushline,
    );
    // Bash preserves the non-ASCII typed pair in C. Sushline's input-meta
    // policy is separately byte-oriented there, so its matcher is covered by
    // the direct C-locale unit test instead of this PTY input path.
    let bash = run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &locale_env);
    assert_eq!(accepted_line(&bash), Some(unmatched), "{bash}");
}

#[test]
fn completion_ignore_case_compares_whole_characters_instead_of_shared_byte_offsets() {
    if !c_utf8_locale_available() {
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("Kelvin"), "").expect("write Kelvin fixture");
    fs::write(dir.path().join("Σigma"), "").expect("write sigma fixture");
    fs::write(dir.path().join("İndex"), "").expect("write dotted-I fixture");
    let inputrc = "set completion-ignore-case on";
    let locale_env = [("LC_ALL", "C.UTF-8")];

    // Bash advances both inputs by the candidate width. Keep its observed
    // result separate where this skips input or misses a whole character.
    for (prefix, gnu, expected) in [
        ("kzz", "Kelvin ", "kzz"),
        ("i", "i", "İndex "),
        ("in", "İndex ", "İndex "),
        ("ς", "ς", "ς"),
    ] {
        let typed = format!("{}/{prefix}\t\r", dir.path().display());
        let bash =
            run_bash_readline_with_inputrc_file_and_env(typed.as_bytes(), inputrc, &locale_env);
        let sushline =
            run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), inputrc, &locale_env);
        assert_eq!(
            accepted_line(&bash),
            Some(format!("{}/{gnu}", dir.path().display())),
            "prefix={prefix:?}\n{bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some(format!("{}/{expected}", dir.path().display())),
            "prefix={prefix:?}\n{sushline}"
        );
    }
}

#[test]
fn completion_map_case_requires_ignore_case_and_preserves_filename_spelling() {
    if !c_utf8_locale_available() {
        return;
    }

    // Bash 5.3 PTY runtime observations under C.UTF-8 (not source proof):
    // separator mapping applies only when both variables are on, in either
    // direction. Successful completion inserts the candidate's spelling.
    let locale_env = [("LC_ALL", "C.UTF-8")];
    for (candidate, prefix) in [
        ("alpha-dir", "alpha_dir"),
        ("alpha_dir", "alpha-dir"),
        ("Alpha-DIR", "alpha_d"),
        ("Älpha-dir", "älpha_dir"),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(dir.path().join(candidate), "").expect("write fixture");

        for (ignore_case, map_case) in [(false, false), (true, false), (false, true), (true, true)]
        {
            let inputrc = format!(
                "set completion-ignore-case {}\nset completion-map-case {}\nset mark-directories off",
                if ignore_case { "on" } else { "off" },
                if map_case { "on" } else { "off" },
            );
            let typed = format!("{}/{prefix}\t\r", dir.path().display());
            let expected = if ignore_case && map_case {
                format!("{}/{candidate} ", dir.path().display())
            } else {
                format!("{}/{prefix}", dir.path().display())
            };

            let bash = run_bash_readline_with_inputrc_file_and_env(
                typed.as_bytes(),
                &inputrc,
                &locale_env,
            );
            let sushline =
                run_sushline_harness_with_inputrc_and_env(typed.as_bytes(), &inputrc, &locale_env);
            assert_eq!(
                accepted_line(&bash),
                Some(expected.clone()),
                "candidate={candidate:?} prefix={prefix:?} ignore_case={ignore_case} map_case={map_case}\n{bash}"
            );
            assert_eq!(
                accepted_line(&sushline),
                Some(expected),
                "candidate={candidate:?} prefix={prefix:?} ignore_case={ignore_case} map_case={map_case}\n{sushline}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_complete_same_mapped_case_directory_without_marker() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir(dir.path().join("alpha-dir")).expect("mkdir fixture");
    let typed = format!("{}/alpha_dir\t\r", dir.path().display());
    let inputrc =
        "set completion-ignore-case on\nset completion-map-case on\nset mark-directories off";
    let expected = format!("{}/alpha-dir", dir.path().display());

    let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), inputrc);
    let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);

    assert_eq!(accepted_line(&bash), Some(expected.clone()), "{bash}");
    assert_eq!(accepted_line(&sushline), Some(expected), "{sushline}");
}

#[test]
fn bash_readline_and_sushline_mark_regular_directories_in_filename_completion() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir(dir.path().join("alpha-dir")).expect("mkdir fixture");
    let typed = format!("{}/alp\t\r", dir.path().display());

    for (inputrc, expected_suffix) in [
        ("", "/"),
        ("set mark-directories on", "/"),
        ("set mark-directories off", ""),
        (
            "set mark-directories off\nset mark-symlinked-directories on",
            "",
        ),
    ] {
        let expected = format!(
            "{}{expected_suffix}",
            dir.path().join("alpha-dir").display()
        );
        let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);

        assert_eq!(
            accepted_line(&bash),
            Some(expected.clone()),
            "inputrc={inputrc:?}\n{bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some(expected),
            "inputrc={inputrc:?}\n{sushline}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_complete_same_symlinked_directory_markers() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir(dir.path().join("target-dir")).expect("mkdir fixture");
    symlink(dir.path().join("target-dir"), dir.path().join("alpha-link")).expect("symlink fixture");
    let typed = format!("{}/alp\t\r", dir.path().display());
    let path = dir.path().join("alpha-link").display().to_string();

    // The empty inputrc checks the Readline defaults: regular directories are
    // marked, but symlinked directories are not. The explicit matrix isolates
    // the two inputrc variables and asserts the accepted line, not just parity.
    for (inputrc, expected_suffix) in [
        ("", ""),
        (
            "set mark-directories on\nset mark-symlinked-directories on",
            "/",
        ),
        (
            "set mark-directories on\nset mark-symlinked-directories off",
            "",
        ),
        (
            "set mark-directories off\nset mark-symlinked-directories on",
            "",
        ),
        (
            "set mark-directories off\nset mark-symlinked-directories off",
            "",
        ),
    ] {
        let expected = format!("{path}{expected_suffix}");
        let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);

        assert_eq!(
            accepted_line(&bash),
            Some(expected.clone()),
            "inputrc={inputrc:?}\n{bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some(expected),
            "inputrc={inputrc:?}\n{sushline}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_possible_completions_mark_directory_display_slashes() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir(dir.path().join("alpha-dir")).expect("mkdir regular fixture");
    fs::create_dir(dir.path().join("target-dir")).expect("mkdir symlink target");
    symlink(dir.path().join("target-dir"), dir.path().join("alpha-link")).expect("symlink fixture");
    fs::write(dir.path().join("alpha-extra"), "").expect("write regular candidate");
    let typed = format!("{}/al\x0f\r", dir.path().display());

    for (mark_directories, mark_symlinked_directories, display_slash) in [
        (true, false, true),
        (true, true, true),
        (false, true, false),
        (false, false, false),
    ] {
        let inputrc = format!(
            "\"\\C-o\": possible-completions\nset completion-query-items 999\nset mark-directories {}\nset mark-symlinked-directories {}",
            if mark_directories { "on" } else { "off" },
            if mark_symlinked_directories {
                "on"
            } else {
                "off"
            },
        );
        let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), &inputrc);
        let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), &inputrc);

        let prompt = format!("{READY_PROMPT}{}/al", dir.path().display());
        let expected_rows = if display_slash {
            vec!["alpha-dir/   alpha-extra  alpha-link/".to_owned()]
        } else {
            vec!["alpha-dir    alpha-extra  alpha-link".to_owned()]
        };
        for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
            assert_eq!(
                visible_completion_listing_rows(output, &prompt, 80),
                expected_rows,
                "complete directory-marker listing region for {implementation}, inputrc={inputrc:?}: {output:?}"
            );
            for candidate in ["alpha-dir", "alpha-link"] {
                let rendered = format!("{candidate}{}", if display_slash { "/" } else { "" });
                assert!(
                    output.contains(&rendered),
                    "missing displayed candidate {rendered:?}, implementation={implementation}, inputrc={inputrc:?}\n{output}"
                );
                if !display_slash {
                    assert!(
                        !output.contains(&format!("{candidate}/")),
                        "unexpected display slash for {candidate:?}, implementation={implementation}, inputrc={inputrc:?}\n{output}"
                    );
                }
            }
        }
        assert_eq!(
            accepted_line(&bash),
            Some(format!("{}/al", dir.path().display())),
            "inputrc={inputrc:?}\n{bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some(format!("{}/al", dir.path().display())),
            "inputrc={inputrc:?}\n{sushline}"
        );

        // Display marking follows mark-directories alone; inserting a slash
        // for a symlinked directory additionally requires its own option.
        assert_eq!(display_slash, mark_directories, "test matrix setup");
    }
}

#[test]
fn bash_readline_and_sushline_complete_same_hidden_filename_cases() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join(".alpha"), "").expect("write hidden fixture");

    // Bash 5.3 PTY runtime observations for this isolated fixture only, not
    // proof of Readline source behavior.
    for (inputrc, typed, expected) in [
        (
            "",
            format!("{}/\t\r", dir.path().display()),
            format!("{}/.alpha ", dir.path().display()),
        ),
        (
            "set match-hidden-files on",
            format!("{}/\t\r", dir.path().display()),
            format!("{}/.alpha ", dir.path().display()),
        ),
        (
            "set match-hidden-files off",
            format!("{}/\t\r", dir.path().display()),
            format!("{}/", dir.path().display()),
        ),
        (
            "set match-hidden-files off",
            format!("{}/.a\t\r", dir.path().display()),
            format!("{}/.alpha ", dir.path().display()),
        ),
        (
            "set match-hidden-files on",
            format!("{}/a\t\r", dir.path().display()),
            format!("{}/a", dir.path().display()),
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);

        assert_eq!(
            accepted_line(&bash),
            Some(expected.clone()),
            "inputrc={inputrc:?}\ntyped={typed:?}\n{bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some(expected),
            "inputrc={inputrc:?}\ntyped={typed:?}\n{sushline}"
        );
    }
}

#[cfg(unix)]
#[test]
fn glob_complete_word_matches_one_utf8_character_under_utf8_locale() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("éclair"), b"").expect("write UTF-8 filename");
    let inputrc =
        "\"\\C-o\": glob-complete-word\nset completion-query-items 999\nset page-completions off";
    let typed = format!("{}/?clair\x0f\r", dir.path().display());
    let env = [("LC_ALL", "C.UTF-8")];
    let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(
        typed.as_bytes(),
        inputrc,
        &env,
        dir.path(),
    );
    let sushline = run_sushline_harness_with_inputrc_and_env_in_dir(
        typed.as_bytes(),
        inputrc,
        &env,
        dir.path(),
    );
    let expected = format!("{}/éclair ", dir.path().display());

    assert_bash_sushline_line_and_bells(
        "glob completion of one UTF-8 character",
        &expected,
        0,
        &bash,
        &sushline,
    );
}

#[cfg(unix)]
#[test]
fn glob_complete_word_uses_byte_matching_when_utf8_locale_is_unavailable() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("éclair"), b"").expect("write UTF-8 filename");
    let inputrc =
        "\"\\C-o\": glob-complete-word\nset completion-query-items 999\nset page-completions off";
    let typed = format!("{}/?clair\x0f\r", dir.path().display());
    let env = [("LC_ALL", "sushline-no-such-locale.UTF-8")];
    let expected = Some(format!("{}/?clair", dir.path().display()));
    let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(
        typed.as_bytes(),
        inputrc,
        &env,
        dir.path(),
    );
    let sushline = run_sushline_harness_with_inputrc_and_env_in_dir(
        typed.as_bytes(),
        inputrc,
        &env,
        dir.path(),
    );

    assert!(
        accepted_line(&bash).as_deref() == expected.as_deref(),
        "Bash 5.3 did not retain the unmatched byte-pattern for the invalid-locale fixture"
    );
    assert!(
        accepted_line(&sushline).as_deref() == expected.as_deref(),
        "Sushline did not retain the unmatched byte-pattern for the invalid-locale fixture"
    );
}

#[test]
fn bash_readline_and_sushline_mark_directories_for_glob_completion_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir(dir.path().join("alpha-dir")).expect("mkdir fixture");
    fs::write(dir.path().join("alpha-file"), "").expect("write fixture");

    for (binding, typed) in [
        (
            "\"\\C-o\": glob-complete-word",
            format!("{}/al*\x0f\r", dir.path().display()),
        ),
        (
            "\"\\C-o\": glob-expand-word",
            format!("{}/al*\x0f\r", dir.path().display()),
        ),
        (
            "\"\\C-o\": glob-list-expansions\nset completion-query-items 999",
            format!("{}/al*\x0f\r", dir.path().display()),
        ),
        (
            "\"\\C-o\": insert-completions",
            format!("{}/al\x0f\r", dir.path().display()),
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), binding);
        let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), binding);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "binding={binding:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_complete_same_filename_with_space() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("alpha file");
    fs::write(&file, "").expect("write fixture");
    for typed in [
        format!("{}/alp\t\r", dir.path().display()),
        format!("{}/alpha\\ f\t\r", dir.path().display()),
        format!("cat \"{}/alp\t\r", dir.path().display()),
        format!("cat '{}/alp\t\r", dir.path().display()),
    ] {
        let bash = run_bash_readline(typed.as_bytes());
        let sushline = run_sushline_harness(typed.as_bytes());

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "typed={typed:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_quote_same_completed_filename_with_shell_metacharacters() {
    for name in [
        "alpha'quote",
        "alpha$dollar",
        "alpha`tick`",
        "alpha[bracket]",
        "alpha#hash",
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(dir.path().join(name), "").expect("write fixture");
        let typed = format!("{}/alp\t\r", dir.path().display());

        let bash = run_bash_readline(typed.as_bytes());
        let sushline = run_sushline_harness(typed.as_bytes());

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "name={name:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_ring_same_bell_for_ambiguous_completion() {
    for (fixtures, typed_suffix, expect_bell) in [
        (&["alpha", "beta"][..], "", true),
        (&["alpha", "alpine"][..], "a", false),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        for fixture in fixtures {
            fs::write(dir.path().join(fixture), "").expect("write fixture");
        }
        let typed = format!("{}/{typed_suffix}\t\r", dir.path().display());

        let bash = run_bash_readline(typed.as_bytes());
        let sushline = run_sushline_harness(typed.as_bytes());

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
        if expect_bell {
            assert!(bell_count(&bash) > 0, "bash={bash}");
        }
    }
}

#[test]
fn bash_readline_and_sushline_ring_same_bell_for_ambiguous_complete_filename() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("alpha"), "").expect("write alpha fixture");
    fs::write(dir.path().join("alpine"), "").expect("write alpine fixture");
    let inputrc = r#""\C-o": complete-filename"#;
    let typed = format!("{}/a\x0f\r", dir.path().display());

    let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), inputrc);
    let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);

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
    assert!(bell_count(&bash) > 0, "bash={bash}");
}

#[test]
fn bash_readline_and_sushline_complete_same_filenames_into_braces() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("alpha"), "").expect("write alpha fixture");
    fs::write(dir.path().join("alpine"), "").expect("write alpine fixture");
    let inputrc = r#""\C-o": complete-into-braces"#;

    let path = dir.path().display();
    for (typed, expected) in [
        (format!("{path}/al\x0f\r"), format!("{path}/alp{{ha,ine}} ")),
        (
            format!("cat \"{path}/al\x0f\r"),
            format!("cat \"{path}/alp{{ha,ine}}\" "),
        ),
        (
            format!("cat '{path}/al\x0f\r"),
            format!("cat '{path}/alp{{ha,ine}}' "),
        ),
    ] {
        let bash = run_bash_readline_with_bindings(typed.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);
        let context = format!("typed={typed:?}\nbash={bash}\nsushline={sushline}");
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected.as_str()),
            "{context}"
        );
        assert_eq!(accepted_line(&sushline), accepted_line(&bash), "{context}");
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_disable_completion_match_bash_5_3() {
    let dir = tempfile::tempdir().expect("temp completion directory");
    for name in ["alpha-one", "alpha-two"] {
        fs::write(dir.path().join(name), "").expect("write completion fixture");
    }

    // Bash 5.3 PTY runtime observations for this exact fixture and input only;
    // these are not source proof or a general disable-completion claim.
    for (disable_completion, expected, expected_bells) in [("off", "alpha-", 1), ("on", "al\t", 0)]
    {
        let inputrc = format!(
            "set disable-completion {disable_completion}\nset completion-query-items 999\nset page-completions off"
        );
        let keys = b"al\t\r";
        let bash =
            run_bash_readline_with_inputrc_file_and_env_in_dir(keys, &inputrc, &[], dir.path());
        let sushline =
            run_sushline_harness_with_inputrc_and_env_in_dir(keys, &inputrc, &[], dir.path());
        let expected = Some(expected.to_string());

        for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
            assert_eq!(
                accepted_line(output),
                expected,
                "disable-completion={disable_completion}, implementation={implementation}\n{output}"
            );
            assert_eq!(
                bell_count(output),
                expected_bells,
                "disable-completion={disable_completion}, implementation={implementation}\n{output}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_show_all_for_tested_ambiguous_and_unmodified_filename_completion() {
    let dir = tempfile::tempdir().expect("temp completion directory");
    for name in ["alpha-one", "alpha-two", "alpha-three"] {
        fs::write(dir.path().join(name), "").expect("write completion fixture");
    }

    for (prefix, show_all_if_ambiguous, show_all_if_unmodified, expected_line, should_list) in [
        ("al", "on", "off", "alpha-", true),
        ("al", "off", "off", "alpha-", false),
        ("alpha-", "off", "on", "alpha-", true),
        ("alpha-", "off", "off", "alpha-", false),
    ] {
        let inputrc = format!(
            "\"\\C-o\": complete\nset completion-query-items 999\nset page-completions off\nset show-all-if-ambiguous {show_all_if_ambiguous}\nset show-all-if-unmodified {show_all_if_unmodified}"
        );
        let typed = format!("{}/{prefix}", dir.path().display());
        let keys = format!("{typed}\x0f\r");
        let expected = format!("{}/{expected_line}", dir.path().display());
        let expected_bells =
            usize::from(show_all_if_ambiguous == "off" && show_all_if_unmodified == "off");
        let bash = run_bash_readline_with_inputrc_file(keys.as_bytes(), &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), &inputrc);

        let prompt = format!("{READY_PROMPT}{typed}");
        let expected_rows = if should_list {
            vec!["alpha-one    alpha-three  alpha-two".to_owned()]
        } else {
            Vec::new()
        };
        for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
            assert_eq!(
                visible_completion_listing_rows(output, &prompt, 80),
                expected_rows,
                "complete show-all listing region for {implementation}, prefix={prefix:?}: {output:?}"
            );
            assert_eq!(
                accepted_line(output),
                Some(expected.clone()),
                "prefix={prefix:?}, show-all-if-ambiguous={show_all_if_ambiguous}, show-all-if-unmodified={show_all_if_unmodified}, implementation={implementation}\n{output}"
            );
            assert_eq!(
                raw_bell_count(output.as_bytes()),
                expected_bells,
                "bells for prefix={prefix:?}, show-all-if-ambiguous={show_all_if_ambiguous}, show-all-if-unmodified={show_all_if_unmodified}, implementation={implementation}\n{output}"
            );
            for candidate in ["alpha-one", "alpha-two"] {
                assert_eq!(
                    output.contains(candidate),
                    should_list,
                    "candidate={candidate:?}, prefix={prefix:?}, show-all-if-ambiguous={show_all_if_ambiguous}, show-all-if-unmodified={show_all_if_unmodified}, implementation={implementation}\n{output}"
                );
            }
        }
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "prefix={prefix:?}, show-all-if-ambiguous={show_all_if_ambiguous}, show-all-if-unmodified={show_all_if_unmodified}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_list_completion_candidates_in_same_sorted_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    for name in ["gamma", "alpha", "beta"] {
        fs::write(dir.path().join(name), "").expect("write fixture");
    }
    let inputrc = "\"\\C-o\": possible-filename-completions\nset completion-query-items 999";
    let typed = format!("{}/\x0f\r", dir.path().display());

    let bash = run_bash_readline_with_inputrc_file(typed.as_bytes(), inputrc);
    let sushline = run_sushline_harness_with_inputrc(typed.as_bytes(), inputrc);

    assert_same_candidate_order(&bash, &sushline, &["alpha", "beta", "gamma"]);
    let prompt = format!("{READY_PROMPT}{}/", dir.path().display());
    let expected_rows = vec!["alpha  beta   gamma".to_owned()];
    for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
        assert_eq!(
            visible_completion_listing_rows(output, &prompt, 80),
            expected_rows,
            "complete listing region for {implementation}: {output:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn filename_listing_sorts_raw_names_before_directory_markers() {
    // The display spellings `a!dir/` and `a!dir!file` sort opposite to their raw paths.
    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir(dir.path().join("a!dir")).expect("create directory candidate");
    fs::write(dir.path().join("a!dir!file"), b"").expect("write file candidate");
    let inputrc = "\"\\C-o\": possible-filename-completions\nset mark-directories on\nset completion-query-items 999\nset page-completions off";
    let typed = format!("{}/\x0f\r", dir.path().display());
    let env = [("LC_ALL", "C")];
    let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(
        typed.as_bytes(),
        inputrc,
        &env,
        dir.path(),
    );
    let sushline = run_sushline_harness_with_inputrc_and_env_in_dir(
        typed.as_bytes(),
        inputrc,
        &env,
        dir.path(),
    );
    let candidates = ["a!dir!file", "a!dir/"];
    let bash_order = candidate_order(&bash, &candidates);
    let sushline_order = candidate_order(&sushline, &candidates);

    assert_eq!(bash_order, vec!["a!dir/", "a!dir!file"]);
    assert_eq!(sushline_order, bash_order);
    let prompt = format!("{READY_PROMPT}{}/", dir.path().display());
    let expected_rows = vec!["a!dir/      a!dir!file".to_owned()];
    for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
        assert_eq!(
            visible_completion_listing_rows(output, &prompt, 80),
            expected_rows,
            "complete directory-marker listing region for {implementation}: {output:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_list_control_bytes_as_caret_tokens() {
    // Bash 5.3 PTY runtime record 78277e58dc6d49e1a12488aedb710cc2 measures
    // these isolated filename-list displays; this is not source proof.
    let dir = tempfile::tempdir().expect("temp completion directory");
    let fixtures = [
        ("escape", "safe-esc\x1b[2J", "safe-esc^[[2J"),
        ("bell", "safe-bell\x07", "safe-bell^G"),
        ("backspace", "safe-bs\x08", "safe-bs^H"),
        ("tab", "safe-tab\t", "safe-tab^I"),
        ("newline", "safe-lf\n", "safe-lf^J"),
        ("vertical tab", "safe-vt\x0b", "safe-vt^K"),
        ("form feed", "safe-ff\x0c", "safe-ff^L"),
        ("carriage return", "safe-cr\r", "safe-cr^M"),
        ("delete", "safe-del\x7f", "safe-del^?"),
    ];
    for (_, filename, _) in fixtures {
        fs::write(dir.path().join(filename), "").expect("write control-byte fixture");
    }

    let inputrc = r#""\C-o": possible-filename-completions
set colored-stats off
set visible-stats off
set colored-completion-prefix off
set completion-query-items 999
set page-completions off"#;
    let keys = b"safe-\x0f\r";
    let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(keys, inputrc, &[], dir.path());
    let sushline = run_sushline_harness_with_inputrc_and_env_in_dir(keys, inputrc, &[], dir.path());

    let prompt = format!("{READY_PROMPT}safe-");
    let expected_rows = vec![
        "safe-bell^G    safe-cr^M      safe-esc^[[2J  safe-lf^J      safe-vt^K".to_owned(),
        "safe-bs^H      safe-del^?     safe-ff^L      safe-tab^I".to_owned(),
    ];
    for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
        assert_eq!(
            visible_completion_listing_rows(output, &prompt, 80),
            expected_rows,
            "complete control-byte listing region for {implementation}: {output:?}"
        );
        assert_eq!(
            accepted_line(output).as_deref(),
            Some("safe-"),
            "accepted prefix mismatch: implementation={implementation}"
        );
        assert_eq!(
            bell_count(output),
            0,
            "unexpected completion bell: implementation={implementation}"
        );
        for (kind, _, rendered) in fixtures {
            assert!(
                output.contains(rendered),
                "missing caret-rendered filename: implementation={implementation}, kind={kind}, expected={rendered:?}"
            );
        }
        assert!(
            !output.contains("\x1b[2J"),
            "raw ESC-[2J terminal sequence was emitted: implementation={implementation}"
        );
    }
}

#[cfg(unix)]
#[test]
fn complete_filename_quotes_line_feed_filenames_like_bash_5_3() {
    use portable_pty::CommandBuilder;
    use std::ffi::OsString;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    // Runtime-only Bash 5.3 PTY probes fdb5a964e24d4ad6bc6313421cce0fec,
    // 78931adcb4c944b1932c17fa0b16ee91, c392ccb26daf46fcb818547056f093d7,
    // and f7ff7e453eaa4d968210c733ebac70ea under LC_ALL=C. Capture the live
    // READLINE_LINE via bind -x because `read` truncates at embedded LF.
    let cwd = tempfile::tempdir().expect("temp completion directory");
    let home = tempfile::tempdir().expect("temp HOME directory");
    let basename = b"safe-lf\nitem";
    fs::write(cwd.path().join(OsString::from_vec(basename.to_vec())), "")
        .expect("write cwd LF fixture");
    fs::write(home.path().join(OsString::from_vec(basename.to_vec())), "")
        .expect("write HOME LF fixture");
    let home_path = home.path().to_string_lossy().into_owned();
    let inputrc_path = cwd.path().join("inputrc");
    let bash_script = r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; bind -x '"\C-g": printf "BASH_READLINE_HEX:"; printf "%s" "$READLINE_LINE" | od -An -tx1 | tr -d " \n"; printf "\n"'; IFS= read -r -e -p "SUSHLINE_READY>" line; :"#;

    let run_bash = |keys: &[u8], inputrc: &str| {
        fs::write(&inputrc_path, inputrc).expect("write inputrc");
        let mut command = CommandBuilder::new("bash");
        command.env("INPUTRC", inputrc_path.to_string_lossy().as_ref());
        command.env("LC_ALL", "C");
        command.env("HOME", &home_path);
        command.args(["--noprofile", "--norc", "-i", "-c", bash_script]);
        run_pty_in_dir_with_size_raw_until(
            command,
            keys,
            cwd.path(),
            pty_size(24, 80),
            "BASH_READLINE_HEX:",
        )
    };
    let run_sushline = |keys: &[u8], inputrc: &str| {
        let mut command = sushline_harness_command();
        command.env("SUSHLINE_INPUTRC", inputrc);
        command.env("SUSHLINE_PROMPT", READY_PROMPT);
        command.env("SUSHLINE_HISTORY", "");
        command.env("SUSHLINE_ACCEPTED_HEX", "1");
        command.env("LC_ALL", "C");
        command.env("HOME", &home_path);
        run_pty_in_dir_with_size_raw_until(
            command,
            keys,
            cwd.path(),
            pty_size(24, 80),
            "SUSHLINE_ACCEPTED_HEX:",
        )
    };
    let assert_line =
        |case: &str, bash_keys: &[u8], sushline_keys: &[u8], inputrc: &str, expected: &[u8]| {
            let bash = run_bash(bash_keys, inputrc);
            let sushline = run_sushline(sushline_keys, inputrc);
            let bash_hex = raw_line_after_marker(&bash, b"BASH_READLINE_HEX:");
            let sushline_hex = raw_accepted_hex_marker(&sushline);
            let sushline_bytes = raw_accepted_hex(&sushline);

            assert!(
                bash_hex.is_some() && bash_hex == sushline_hex,
                "Bash and Sushline line-buffer hex differed for {case}"
            );
            assert!(
                sushline_bytes.as_deref() == Some(expected),
                "accepted filename bytes differed for {case}"
            );
            assert!(
                raw_bell_count(&bash) == 0 && raw_bell_count(&sushline) == 0,
                "unexpected completion bell for {case}"
            );
        };

    let inputrc = r#""\C-o": complete-filename
set expand-tilde off
set mark-directories off
set completion-query-items 999
set page-completions off"#;
    assert_line(
        "cwd filename",
        b"safe-\x0f\x07\r",
        b"safe-\x0f\r",
        inputrc,
        b"'safe-lf\nitem' ",
    );

    let home_bytes = home.path().as_os_str().as_bytes();
    for expand_tilde in ["off", "on"] {
        let inputrc = format!(
            "\"\\C-o\": complete-filename\nset expand-tilde {expand_tilde}\nset mark-directories off\nset completion-query-items 999\nset page-completions off"
        );
        for (form, prefix) in [
            ("unquoted", b"~/safe-".as_slice()),
            ("single-quoted", b"'~/safe-".as_slice()),
            ("double-quoted", b"\"~/safe-".as_slice()),
        ] {
            let mut bash_keys = prefix.to_vec();
            bash_keys.extend_from_slice(b"\x0f\x07\r");
            let mut sushline_keys = prefix.to_vec();
            sushline_keys.extend_from_slice(b"\x0f\r");
            let expected = if expand_tilde == "off" && form == "unquoted" {
                b"~/safe-lf\\\nitem ".to_vec()
            } else {
                let quote = if form == "double-quoted" { b'"' } else { b'\'' };
                let mut expected = vec![quote];
                expected.extend_from_slice(home_bytes);
                expected.push(b'/');
                expected.extend_from_slice(basename);
                expected.push(quote);
                expected.push(b' ');
                expected
            };
            let case = format!("HOME {form}, expand-tilde={expand_tilde}");
            assert_line(&case, &bash_keys, &sushline_keys, &inputrc, &expected);
        }
    }
}

#[cfg(unix)]
#[test]
fn complete_filename_quotes_literal_specials_like_bash_5_3() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    // Runtime-only Bash 5.3 PTY probes under LC_ALL=C:
    // backslash b8620c97f7a64e82bf8f948d3b846943, 14d0d010a29d42b2a1b2b3dc96a6eddb;
    // apostrophe 0f01ce0d8770412c8614f3529b122810, 1f699a78d2094d90ab8c57f6eb42e9a7;
    // double-quoted expansion ec3edb033ef8468b9a40853b149d0fbc,
    // 71471b23cb424d6dad8c7492e124602c, 0bd483637223455c9391b038ea5ed5fe,
    // 7876ffb301424d8b9cc2172a7faa0b1b;
    // double quote f95df956446e48ed8734e1dde62a127e,
    // exact spelling b1de0c6b21cd4067addb3a3789994245.
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("create literal-specials fixture cwd");
    let fixtures = [
        (
            "backslash-internal",
            b"lit01-safe-back\\slash".as_slice(),
            [
                b"lit01-safe-back\\\\slash ".as_slice(),
                b"'lit01-safe-back\\slash' ".as_slice(),
                b"\"lit01-safe-back\\\\slash\" ".as_slice(),
            ],
            b"lit01-safe-".as_slice(),
        ),
        (
            "backslash-trailing",
            b"lit02-safe-trail\\".as_slice(),
            [
                b"lit02-safe-trail\\\\ ".as_slice(),
                b"'lit02-safe-trail\\' ".as_slice(),
                b"\"lit02-safe-trail\\\\\" ".as_slice(),
            ],
            b"lit02-safe-".as_slice(),
        ),
        (
            "apostrophe",
            b"lit03-safe-o'clock".as_slice(),
            [
                b"lit03-safe-o\\'clock ".as_slice(),
                b"'lit03-safe-o'\\''clock' ".as_slice(),
                b"\"lit03-safe-o'clock\" ".as_slice(),
            ],
            b"lit03-safe-".as_slice(),
        ),
        (
            "dollar-internal",
            b"lit04-safe-dollar$value".as_slice(),
            [
                b"lit04-safe-dollar\\$value ".as_slice(),
                b"'lit04-safe-dollar$value' ".as_slice(),
                b"\"lit04-safe-dollar$value\" ".as_slice(),
            ],
            b"lit04-safe-".as_slice(),
        ),
        (
            "dollar-trailing",
            b"lit05-safe-trail$".as_slice(),
            [
                b"lit05-safe-trail\\$ ".as_slice(),
                b"'lit05-safe-trail$' ".as_slice(),
                b"\"lit05-safe-trail$\" ".as_slice(),
            ],
            b"lit05-safe-".as_slice(),
        ),
        (
            "backtick-internal",
            b"lit06-safe-back`tick".as_slice(),
            [
                b"lit06-safe-back\\`tick ".as_slice(),
                b"'lit06-safe-back`tick' ".as_slice(),
                b"\"lit06-safe-back`tick\" ".as_slice(),
            ],
            b"lit06-safe-".as_slice(),
        ),
        (
            "backtick-trailing",
            b"lit07-safe-trail`".as_slice(),
            [
                b"lit07-safe-trail\\` ".as_slice(),
                b"'lit07-safe-trail`' ".as_slice(),
                b"\"lit07-safe-trail`\" ".as_slice(),
            ],
            b"lit07-safe-".as_slice(),
        ),
        (
            "double-quote-internal",
            b"lit08-safe-quo\"te".as_slice(),
            [
                b"lit08-safe-quo\\\"te ".as_slice(),
                b"'lit08-safe-quo\"te' ".as_slice(),
                b"\"lit08-safe-quo\\\"te\" ".as_slice(),
            ],
            b"lit08-safe-".as_slice(),
        ),
        (
            "double-quote-trailing",
            b"lit09-safe-trail\"".as_slice(),
            [
                b"lit09-safe-trail\\\" ".as_slice(),
                b"'lit09-safe-trail\"' ".as_slice(),
                b"\"lit09-safe-trail\\\"\" ".as_slice(),
            ],
            b"lit09-safe-".as_slice(),
        ),
    ];
    let inputrc = r#""\C-o": complete-filename
set expand-tilde off
set mark-directories off
set completion-query-items 999
set page-completions off"#;
    for (_, basename, _, _) in &fixtures {
        fs::write(cwd.join(OsString::from_vec(basename.to_vec())), "")
            .expect("write literal-specials fixture");
    }
    // Every case shares one cwd/inputrc, LC_ALL=C, and PTY session. The unique
    // litNN-safe- stems keep each typed prefix matched to exactly one fixture.
    let mut cases = Vec::with_capacity(27);
    for (fixture, _, expected, stem) in &fixtures {
        for ((form, opening), expected) in [
            ("unquoted", b"".as_slice()),
            ("single-quoted", b"'".as_slice()),
            ("double-quoted", b"\"".as_slice()),
        ]
        .into_iter()
        .zip(expected)
        {
            let mut prefix = opening.to_vec();
            prefix.extend_from_slice(stem);
            let mut bash_keys = prefix.clone();
            bash_keys.extend_from_slice(b"\x0f\x07\r");
            let mut sushline_keys = prefix;
            sushline_keys.extend_from_slice(b"\x0f\r");
            cases.push(BatchedCase {
                context: format!("{fixture}/{form} completion"),
                bash_keys,
                sushline_keys,
                expected: expected.to_vec(),
            });
        }
    }
    assert_eq!(cases.len(), 27, "all original literal-special cases ran");
    assert_batched_completion_cases(&cwd, inputrc, &[], "", &cases, Some(0));
}

#[cfg(unix)]
#[test]
fn complete_filename_quotes_shell_special_characters_like_bash_5_3() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    // Runtime-only Bash 5.3 PTY probes under LC_ALL=C:
    // shell operators d1ae9790e3794a9993c5ae9f93f40f5c;
    // braces 88af856c22964c71ad647ce4a603d87b, 6cd608b17a944ff7a450044b226085c3,
    // dcf436468d2144c0b8fb0c9dbe3f6524, 123a10571d184bfd9907dc04c198dd89;
    // globs f1b3cb92aaf149018ad0d6d0986ee52a, 2f13e689917b4fac8e4310b647fdfb94,
    // af1d4a4c0484459e9106ae06e0a1a2ef, e6baaf57f6e643a9a5e5aed8ef1e1bf3.
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path().join("cwd");
    fs::create_dir(&cwd).expect("create quoting fixture cwd");
    let fixtures = [
        (
            "semicolon-internal",
            b"op01-safe-semi-;item".as_slice(),
            b"op01-safe-semi-\\;item ".as_slice(),
            b"op01-safe-".as_slice(),
        ),
        (
            "semicolon-trailing",
            b"op02-safe-trail;".as_slice(),
            b"op02-safe-trail\\; ".as_slice(),
            b"op02-safe-".as_slice(),
        ),
        (
            "ampersand-internal",
            b"op03-safe-amp-&item".as_slice(),
            b"op03-safe-amp-\\&item ".as_slice(),
            b"op03-safe-".as_slice(),
        ),
        (
            "ampersand-trailing",
            b"op04-safe-trail&".as_slice(),
            b"op04-safe-trail\\& ".as_slice(),
            b"op04-safe-".as_slice(),
        ),
        (
            "pipe-internal",
            b"op05-safe-pipe-|item".as_slice(),
            b"op05-safe-pipe-\\|item ".as_slice(),
            b"op05-safe-".as_slice(),
        ),
        (
            "pipe-trailing",
            b"op06-safe-trail|".as_slice(),
            b"op06-safe-trail\\| ".as_slice(),
            b"op06-safe-".as_slice(),
        ),
        (
            "less-internal",
            b"op07-safe-less-<item".as_slice(),
            b"op07-safe-less-\\<item ".as_slice(),
            b"op07-safe-".as_slice(),
        ),
        (
            "less-trailing",
            b"op08-safe-trail<".as_slice(),
            b"op08-safe-trail\\< ".as_slice(),
            b"op08-safe-".as_slice(),
        ),
        (
            "greater-internal",
            b"op09-safe-greater->item".as_slice(),
            b"op09-safe-greater-\\>item ".as_slice(),
            b"op09-safe-".as_slice(),
        ),
        (
            "greater-trailing",
            b"op10-safe-trail>".as_slice(),
            b"op10-safe-trail\\> ".as_slice(),
            b"op10-safe-".as_slice(),
        ),
        (
            "open-paren-internal",
            b"op11-safe-open-(item".as_slice(),
            b"op11-safe-open-\\(item ".as_slice(),
            b"op11-safe-".as_slice(),
        ),
        (
            "open-paren-trailing",
            b"op12-safe-trail(".as_slice(),
            b"op12-safe-trail\\( ".as_slice(),
            b"op12-safe-".as_slice(),
        ),
        (
            "close-paren-internal",
            b"op13-safe-close-)item".as_slice(),
            b"op13-safe-close-\\)item ".as_slice(),
            b"op13-safe-".as_slice(),
        ),
        (
            "close-paren-trailing",
            b"op14-safe-trail)".as_slice(),
            b"op14-safe-trail\\) ".as_slice(),
            b"op14-safe-".as_slice(),
        ),
        (
            "open-internal",
            b"brace01-safe-left{item".as_slice(),
            b"brace01-safe-left\\{item ".as_slice(),
            b"brace01-safe-".as_slice(),
        ),
        (
            "open-trailing",
            b"brace02-safe-trail{".as_slice(),
            b"brace02-safe-trail\\{ ".as_slice(),
            b"brace02-safe-".as_slice(),
        ),
        (
            "close-internal",
            b"brace03-safe-right}item".as_slice(),
            b"brace03-safe-right}item ".as_slice(),
            b"brace03-safe-".as_slice(),
        ),
        (
            "close-trailing",
            b"brace04-safe-trail}".as_slice(),
            b"brace04-safe-trail} ".as_slice(),
            b"brace04-safe-".as_slice(),
        ),
        (
            "brace-list",
            b"brace05-safe-pair{a,b}".as_slice(),
            b"brace05-safe-pair\\{a\\,b\\} ".as_slice(),
            b"brace05-safe-".as_slice(),
        ),
        (
            "brace-range",
            b"brace06-safe-range{1..3}".as_slice(),
            b"brace06-safe-range\\{1..3\\} ".as_slice(),
            b"brace06-safe-".as_slice(),
        ),
        (
            "brace-empty",
            b"brace07-safe-empty{}".as_slice(),
            b"brace07-safe-empty\\{\\} ".as_slice(),
            b"brace07-safe-".as_slice(),
        ),
        (
            "brace-unmatched-open",
            b"brace08-safe-open{a,b".as_slice(),
            b"brace08-safe-open\\{a\\,b ".as_slice(),
            b"brace08-safe-".as_slice(),
        ),
        (
            "close-before-open",
            b"brace09-safe-rev}a,b{".as_slice(),
            b"brace09-safe-rev\\}a\\,b\\{ ".as_slice(),
            b"brace09-safe-".as_slice(),
        ),
        (
            "comma-without-brace",
            b"brace10-safe-a,b".as_slice(),
            b"brace10-safe-a,b ".as_slice(),
            b"brace10-safe-".as_slice(),
        ),
        (
            "star-internal",
            b"glob01-safe-star*item".as_slice(),
            b"glob01-safe-star\\*item ".as_slice(),
            b"glob01-safe-".as_slice(),
        ),
        (
            "star-trailing",
            b"glob02-safe-trail*".as_slice(),
            b"glob02-safe-trail\\* ".as_slice(),
            b"glob02-safe-".as_slice(),
        ),
        (
            "question-internal",
            b"glob03-safe-q?item".as_slice(),
            b"glob03-safe-q\\?item ".as_slice(),
            b"glob03-safe-".as_slice(),
        ),
        (
            "question-trailing",
            b"glob04-safe-trail?".as_slice(),
            b"glob04-safe-trail\\? ".as_slice(),
            b"glob04-safe-".as_slice(),
        ),
        (
            "open-bracket-internal",
            b"glob05-safe-left[item".as_slice(),
            b"glob05-safe-left\\[item ".as_slice(),
            b"glob05-safe-".as_slice(),
        ),
        (
            "open-bracket-trailing",
            b"glob06-safe-trail[".as_slice(),
            b"glob06-safe-trail\\[ ".as_slice(),
            b"glob06-safe-".as_slice(),
        ),
        (
            "close-bracket-internal",
            b"glob07-safe-right]item".as_slice(),
            b"glob07-safe-right]item ".as_slice(),
            b"glob07-safe-".as_slice(),
        ),
        (
            "close-bracket-trailing",
            b"glob08-safe-trail]".as_slice(),
            b"glob08-safe-trail] ".as_slice(),
            b"glob08-safe-".as_slice(),
        ),
        (
            "bracket-pair",
            b"glob09-safe-set[abc]".as_slice(),
            b"glob09-safe-set\\[abc\\] ".as_slice(),
            b"glob09-safe-".as_slice(),
        ),
        (
            "close-before-open",
            b"glob10-safe-rev]open[".as_slice(),
            b"glob10-safe-rev\\]open\\[ ".as_slice(),
            b"glob10-safe-".as_slice(),
        ),
    ];
    let inputrc = r#""\C-o": complete-filename
set expand-tilde off
set mark-directories off
set completion-query-items 999
set page-completions off"#;
    for &(_, basename, _, _) in &fixtures {
        fs::write(cwd.join(OsString::from_vec(basename.to_vec())), "")
            .expect("write quoting fixture");
    }
    // Flat unique stems keep each typed prefix matched to exactly one fixture
    // in the shared cwd.
    let mut cases = Vec::with_capacity(fixtures.len() * 3);
    for &(fixture, basename, expected_unquoted, stem) in &fixtures {
        for (form, opening, quote) in [
            ("unquoted", b"".as_slice(), None),
            ("single-quoted", b"'".as_slice(), Some(b'\'')),
            ("double-quoted", b"\"".as_slice(), Some(b'"')),
        ] {
            let mut prefix = opening.to_vec();
            prefix.extend_from_slice(stem);
            let mut expected = Vec::new();
            if let Some(quote) = quote {
                expected.push(quote);
                expected.extend_from_slice(basename);
                expected.push(quote);
                expected.push(b' ');
            } else {
                expected.extend_from_slice(expected_unquoted);
            }
            let mut bash_keys = prefix.clone();
            bash_keys.extend_from_slice(b"\x0f\x07\r");
            let mut sushline_keys = prefix;
            sushline_keys.extend_from_slice(b"\x0f\r");
            cases.push(BatchedCase {
                context: format!("{fixture}/{form} completion"),
                bash_keys,
                sushline_keys,
                expected,
            });
        }
    }
    assert_eq!(cases.len(), 102, "all original quoting cases ran");
    assert_batched_completion_cases(&cwd, inputrc, &[], "", &cases, Some(0));
}

#[cfg(unix)]
#[test]
fn complete_filename_escapes_a_word_leading_hash_like_bash_5_3() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    // Runtime-only Bash 5.3 PTY probes b4efd8c1202d40f4967822ed71c1965c and
    // cafd32cffb0747fb81bac4695c327947 under LC_ALL=C.
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path();
    let basename = b"#safe-item";
    fs::write(cwd.join(OsString::from_vec(basename.to_vec())), "")
        .expect("write leading-hash fixture");
    let inputrc = r#""\C-o": complete-filename
set expand-tilde off
set mark-directories off
set completion-query-items 999
set page-completions off"#;
    let rows = [
        (
            "word-start",
            b"#safe-".as_slice(),
            b"\\#safe-item ".as_slice(),
        ),
        (
            "after-space",
            b"echo #safe-".as_slice(),
            b"echo \\#safe-item ".as_slice(),
        ),
        (
            "single-quoted",
            b"'#safe-".as_slice(),
            b"'#safe-item' ".as_slice(),
        ),
        (
            "double-quoted",
            b"\"#safe-".as_slice(),
            b"\"#safe-item\" ".as_slice(),
        ),
    ];
    let mut cases = Vec::with_capacity(rows.len());
    for (context, prefix, expected) in rows {
        let mut bash_keys = prefix.to_vec();
        bash_keys.extend_from_slice(b"\x0f\x07\r");
        let mut sushline_keys = prefix.to_vec();
        sushline_keys.extend_from_slice(b"\x0f\r");
        cases.push(BatchedCase {
            context: context.to_owned(),
            bash_keys,
            sushline_keys,
            expected: expected.to_vec(),
        });
    }
    assert_batched_completion_cases(cwd, inputrc, &[], "", &cases, Some(0));
}

#[cfg(unix)]
#[test]
fn complete_filename_preserves_internal_and_trailing_hashes_like_bash_5_3() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    // Runtime-only Bash 5.3 PTY probes fa06c41b591c4d5a838d0d59c6450f3c and
    // ad800e48a26e47e59e276fae761e86b3 under LC_ALL=C.
    let root = tempfile::tempdir().expect("temp completion root");
    let fixtures = [
        ("internal", b"safe-hash#item".as_slice()),
        ("trailing", b"safe-trail#".as_slice()),
    ];
    let inputrc = r#""\C-o": complete-filename
set expand-tilde off
set mark-directories off
set completion-query-items 999
set page-completions off"#;

    for &(fixture, basename) in &fixtures {
        let cwd = root.path().join(fixture);
        fs::create_dir(&cwd).expect("create hash fixture directory");
        fs::write(cwd.join(OsString::from_vec(basename.to_vec())), "").expect("write hash fixture");
        let mut cases = Vec::with_capacity(3);
        for (form, prefix, quote) in [
            ("unquoted", b"safe-".as_slice(), None),
            ("single-quoted", b"'safe-".as_slice(), Some(b'\'')),
            ("double-quoted", b"\"safe-".as_slice(), Some(b'"')),
        ] {
            let mut expected = Vec::new();
            if let Some(quote) = quote {
                expected.push(quote);
            }
            expected.extend_from_slice(basename);
            if let Some(quote) = quote {
                expected.push(quote);
            }
            expected.push(b' ');
            let mut bash_keys = prefix.to_vec();
            bash_keys.extend_from_slice(b"\x0f\x07\r");
            let mut sushline_keys = prefix.to_vec();
            sushline_keys.extend_from_slice(b"\x0f\r");
            cases.push(BatchedCase {
                context: format!("{fixture}/{form} completion"),
                bash_keys,
                sushline_keys,
                expected,
            });
        }
        assert_batched_completion_cases(&cwd, inputrc, &[], "", &cases, Some(0));
    }
}

#[cfg(unix)]
#[test]
fn complete_filename_dequotes_and_expands_nested_directory_paths_like_bash_5_3() {
    // Readline 8.3 CHANGES records the directory dequoting/tilde-expansion fix.
    use std::os::unix::ffi::OsStrExt;

    let root = tempfile::tempdir().expect("temp completion root");
    let home = root.path().join("home");
    let cwd = root.path().join("cwd");
    let directory = home.join("safe dir");
    fs::create_dir_all(&directory).expect("create nested HOME directory");
    fs::create_dir(&cwd).expect("create isolated cwd");
    fs::write(directory.join("safe-file"), b"").expect("write nested filename fixture");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];
    let forms = [
        ("double quoted", b"echo \"~/safe dir/safe-".as_slice()),
        ("unquoted escaped", b"echo ~/safe\\ dir/safe-".as_slice()),
    ];

    for expand_tilde in ["off", "on"] {
        let inputrc = format!(
            "\"\\C-o\": complete-filename\nset expand-tilde {expand_tilde}\nset mark-directories off\nset completion-query-items 999\nset page-completions off"
        );
        let mut cases = Vec::with_capacity(forms.len());
        for (form, input) in forms {
            let mut bash_keys = input.to_vec();
            bash_keys.extend_from_slice(b"\x0f\x07\r");
            let mut sushline_keys = input.to_vec();
            sushline_keys.extend_from_slice(b"\x0f\r");

            let tilde_expanded = form != "unquoted escaped" || expand_tilde == "on";
            let mut expected = b"echo ".to_vec();
            if form == "double quoted" {
                expected.push(b'"');
            }
            if tilde_expanded {
                expected.extend_from_slice(home.as_os_str().as_bytes());
            } else {
                expected.push(b'~');
            }
            if form == "unquoted escaped" {
                expected.extend_from_slice(b"/safe\\ dir/safe-file ");
            } else {
                expected.extend_from_slice(b"/safe dir/safe-file");
                expected.push(b'"');
                expected.push(b' ');
            }
            cases.push(BatchedCase {
                context: format!("{form} nested path with expand-tilde {expand_tilde}"),
                bash_keys,
                sushline_keys,
                expected,
            });
        }
        assert_batched_completion_cases(&cwd, &inputrc, &env, "set +H", &cases, Some(0));
    }
}

#[cfg(unix)]
#[test]
fn single_candidate_regular_completion_preserves_quoted_suffix_like_bash_5_3() {
    // Runtime-only Bash 5.3 observations for these two completion commands,
    // quote forms, prefix spellings, and option combinations; not source proof.
    let quotes = [
        ("single", b"'".as_slice(), b'\''),
        ("double", b"\"".as_slice(), b'"'),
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

    for command in ["complete", "complete-filename"] {
        for ignore_case in ["off", "on"] {
            for skip_completed_text in ["off", "on"] {
                let inputrc = format!(
                    "\"\\C-o\": {command}\nset completion-ignore-case {ignore_case}\nset skip-completed-text {skip_completed_text}\nset completion-query-items 999\nset page-completions off"
                );
                let mut cases = Vec::new();
                for &(quote_name, opening, closing) in &quotes {
                    for &(prefix_name, prefix, exact_prefix) in &prefixes {
                        if !exact_prefix && ignore_case == "off" {
                            continue;
                        }
                        let mut line = b"echo ".to_vec();
                        line.extend_from_slice(opening);
                        line.extend_from_slice(prefix);
                        line.extend_from_slice(b"pha");
                        line.push(closing);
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
                        expected.push(closing);
                        cases.push(BatchedCase {
                            context: format!(
                                "single-candidate {command} suffix quote={quote_name} prefix={prefix_name} ignore-case={ignore_case} skip={skip_completed_text}"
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
}

#[cfg(unix)]
#[test]
fn multi_candidate_regular_completion_suffix_and_point_match_bash_5_3() {
    // The typed marker exposes the completion point as well as inserted bytes.
    // These are fixture-scoped Bash 5.3 runtime comparisons, not source proof.
    let quotes = [
        ("unquoted", b"".as_slice(), None),
        ("single", b"'".as_slice(), Some(b'\'')),
        ("double", b"\"".as_slice(), Some(b'\"')),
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
    fs::write(cwd.join("safe-Alphabeta"), b"").expect("write fixture file");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    for command in ["complete", "complete-filename"] {
        for ignore_case in ["off", "on"] {
            for skip_completed_text in ["off", "on"] {
                let inputrc = format!(
                    "\"\\C-o\": {command}\nset completion-ignore-case {ignore_case}\nset skip-completed-text {skip_completed_text}\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off"
                );
                let mut cases = Vec::new();
                for &(quote_name, opening, closing) in &quotes {
                    for &(prefix_name, prefix, exact_prefix) in &prefixes {
                        if !exact_prefix && ignore_case == "off" {
                            continue;
                        }
                        let mut line = b"echo ".to_vec();
                        line.extend_from_slice(opening);
                        line.extend_from_slice(prefix);
                        line.extend_from_slice(b"pha");
                        if let Some(closing) = closing {
                            line.push(closing);
                        }
                        let mut bash_keys = line.clone();
                        let mut sushline_keys = line;
                        for _ in 0..(3 + usize::from(closing.is_some())) {
                            bash_keys.push(0x02);
                            sushline_keys.push(0x02);
                        }
                        bash_keys.extend_from_slice(b"\x0fX\x07\r");
                        sushline_keys.extend_from_slice(b"\x0fX\r");

                        let mut expected = b"echo ".to_vec();
                        expected.extend_from_slice(opening);
                        expected.extend_from_slice(b"safe-AlphaX");
                        if skip_completed_text == "off" || !exact_prefix {
                            expected.extend_from_slice(b"pha");
                        }
                        if let Some(closing) = closing {
                            expected.push(closing);
                        }
                        // The original row oracle checks line bytes, not bell behavior.
                        cases.push(BatchedCase {
                            context: format!(
                                "multi-match {command} quote={quote_name} prefix={prefix_name} ignore-case={ignore_case} skip={skip_completed_text}"
                            ),
                            bash_keys,
                            sushline_keys,
                            expected,
                        });
                    }
                }
                assert_batched_completion_cases(&cwd, &inputrc, &env, "set +H", &cases, None);
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn multi_candidate_escaped_quoted_suffix_matches_bash_5_3() {
    // Fixture-scoped Bash 5.3 runtime comparisons, not source proof. The
    // inserted marker exposes the completion point as well as inserted bytes.
    let consecutive_apostrophes_typed = {
        // Preserve the original key order: the closing quote is pushed before
        // the trailing word is appended.
        let mut typed = b"echo 'safe".to_vec();
        typed.extend_from_slice(b"'\\''");
        typed.extend_from_slice(b"'\\''");
        typed.push(b'\'');
        typed.extend_from_slice(b" rest");
        typed
    };
    let rows = [
        SuffixRow {
            name: "special_filename unquoted exact ic=off",
            fixtures: ["safe-Alpha beta", "safe-Alpha betamax"],
            typed: b"echo safe-Alpha".to_vec(),
            left: 3,
            marker: b'X',
            expected_off: b"echo safe-Alpha\\ betaXpha",
            expected_on: b"echo safe-Alpha\\ betaX",
            ignore_case: Some("off"),
        },
        SuffixRow {
            name: "special_filename unquoted exact ic=on",
            fixtures: ["safe-Alpha beta", "safe-Alpha betamax"],
            typed: b"echo safe-Alpha".to_vec(),
            left: 3,
            marker: b'X',
            expected_off: b"echo safe-Alpha\\ betaXpha",
            expected_on: b"echo safe-Alpha\\ betaX",
            ignore_case: Some("on"),
        },
        SuffixRow {
            name: "special_filename unquoted case-different ic=on",
            fixtures: ["safe-Alpha beta", "safe-Alpha betamax"],
            typed: b"echo safe-alpha".to_vec(),
            left: 3,
            marker: b'X',
            expected_off: b"echo safe-Alpha\\ betaXpha",
            expected_on: b"echo safe-Alpha\\ betaXpha",
            ignore_case: Some("on"),
        },
        SuffixRow {
            name: "special_filename single exact ic=off",
            fixtures: ["safe-Alpha beta", "safe-Alpha betamax"],
            typed: b"echo 'safe-Alpha'".to_vec(),
            left: 4,
            marker: b'X',
            expected_off: b"echo 'safe-Alpha betaXpha'",
            expected_on: b"echo 'safe-Alpha betaX'",
            ignore_case: Some("off"),
        },
        SuffixRow {
            name: "special_filename single exact ic=on",
            fixtures: ["safe-Alpha beta", "safe-Alpha betamax"],
            typed: b"echo 'safe-Alpha'".to_vec(),
            left: 4,
            marker: b'X',
            expected_off: b"echo 'safe-Alpha betaXpha'",
            expected_on: b"echo 'safe-Alpha betaX'",
            ignore_case: Some("on"),
        },
        SuffixRow {
            name: "special_filename single case-different ic=on",
            fixtures: ["safe-Alpha beta", "safe-Alpha betamax"],
            typed: b"echo 'safe-alpha'".to_vec(),
            left: 4,
            marker: b'X',
            expected_off: b"echo 'safe-Alpha betaXpha'",
            expected_on: b"echo 'safe-Alpha betaXpha'",
            ignore_case: Some("on"),
        },
        SuffixRow {
            name: "special_filename double exact ic=off",
            fixtures: ["safe-Alpha beta", "safe-Alpha betamax"],
            typed: b"echo \"safe-Alpha\"".to_vec(),
            left: 4,
            marker: b'X',
            expected_off: b"echo \"safe-Alpha betaXpha\"",
            expected_on: b"echo \"safe-Alpha betaX\"",
            ignore_case: Some("off"),
        },
        SuffixRow {
            name: "special_filename double exact ic=on",
            fixtures: ["safe-Alpha beta", "safe-Alpha betamax"],
            typed: b"echo \"safe-Alpha\"".to_vec(),
            left: 4,
            marker: b'X',
            expected_off: b"echo \"safe-Alpha betaXpha\"",
            expected_on: b"echo \"safe-Alpha betaX\"",
            ignore_case: Some("on"),
        },
        SuffixRow {
            name: "special_filename double case-different ic=on",
            fixtures: ["safe-Alpha beta", "safe-Alpha betamax"],
            typed: b"echo \"safe-alpha\"".to_vec(),
            left: 4,
            marker: b'X',
            expected_off: b"echo \"safe-Alpha betaXpha\"",
            expected_on: b"echo \"safe-Alpha betaXpha\"",
            ignore_case: Some("on"),
        },
        SuffixRow {
            name: "multi_candidate_escaped_filename_suffix_matches_bash_5_3",
            fixtures: ["safe space-one", "safe space-two"],
            typed: b"echo safe\\ space-".to_vec(),
            left: 8,
            marker: b'X',
            expected_off: b"echo safe\\ space-X\\ space-",
            expected_on: b"echo safe\\ space-X",
            ignore_case: None,
        },
        SuffixRow {
            name: "multi_candidate_escaped_glob_suffix_matches_bash_5_3",
            fixtures: ["safe*one", "safe*two"],
            typed: b"echo safe\\*".to_vec(),
            left: 2,
            marker: b'X',
            expected_off: b"echo safe\\*X\\*",
            expected_on: b"echo safe\\*X",
            ignore_case: None,
        },
        SuffixRow {
            name: "multi_candidate_escaped_backslash_suffix_matches_bash_5_3",
            fixtures: ["safe\\one", "safe\\two"],
            typed: b"echo safe\\\\".to_vec(),
            left: 2,
            marker: b'X',
            expected_off: b"echo safe\\\\X\\\\",
            expected_on: b"echo safe\\\\X",
            ignore_case: None,
        },
        SuffixRow {
            name: "multi_candidate_partial_escaped_glob_suffix_matches_bash_5_3",
            fixtures: ["safe*one", "safe*two"],
            typed: b"echo safe\\*X".to_vec(),
            left: 3,
            marker: b'Y',
            expected_off: b"echo safe\\*Y\\*X",
            expected_on: b"echo safe\\*YX",
            ignore_case: None,
        },
        SuffixRow {
            name: "multi_candidate_double_quoted_escaped_quote_suffix_matches_bash_5_3",
            fixtures: ["safe\"one", "safe\"two"],
            typed: b"echo \"safe\\\"\"".to_vec(),
            left: 3,
            marker: b'X',
            expected_off: br#"echo "safe\"X\"""#,
            expected_on: br#"echo "safe\"X""#,
            ignore_case: None,
        },
        SuffixRow {
            name: "multi_candidate_double_quoted_escaped_quote_with_space_suffix_matches_bash_5_3",
            fixtures: ["safe\" a-one", "safe\" a-two"],
            typed: b"echo \"safe\\\" a-\"".to_vec(),
            left: 6,
            marker: b'X',
            expected_off: br#"echo "safe\" a-X\" a-""#,
            expected_on: br#"echo "safe\" a-X""#,
            ignore_case: None,
        },
        SuffixRow {
            name: "multi_candidate_single_quoted_apostrophe_suffix_matches_bash_5_3 bare-closer",
            fixtures: ["safe'one", "safe'two"],
            typed: b"echo 'safe'\\'''".to_vec(),
            left: 5,
            marker: b'X',
            expected_off: br"echo 'safe'\''X\'''",
            expected_on: br"echo 'safe'\''X'",
            ignore_case: None,
        },
        SuffixRow {
            name: "multi_candidate_single_quoted_apostrophe_suffix_matches_bash_5_3 trailing-z",
            fixtures: ["safe'one", "safe'two"],
            typed: b"echo 'safe'\\''z'".to_vec(),
            left: 6,
            marker: b'X',
            expected_off: br"echo 'safe'\''X\''z'",
            expected_on: br"echo 'safe'\''Xz'",
            ignore_case: None,
        },
        SuffixRow {
            name: "multi_candidate_consecutive_single_quoted_apostrophes_match_bash_5_3 bare-closer",
            fixtures: ["safe''one", "safe''two"],
            typed: b"echo 'safe'\\'''\\'''".to_vec(),
            left: 9,
            marker: b'X',
            expected_off: b"echo 'safe'\\'''\\''X\\'''\\'''",
            expected_on: b"echo 'safe'\\'''\\''X'",
            ignore_case: None,
        },
        SuffixRow {
            name: "multi_candidate_consecutive_single_quoted_apostrophes_match_bash_5_3 trailing-z",
            fixtures: ["safe''one", "safe''two"],
            typed: b"echo 'safe'\\'''\\''z'".to_vec(),
            left: 10,
            marker: b'X',
            expected_off: b"echo 'safe'\\'''\\''X\\'''\\''z'",
            expected_on: b"echo 'safe'\\'''\\''Xz'",
            ignore_case: None,
        },
        SuffixRow {
            name: "multi_candidate_single_quoted_closer_matches_bash_5_3",
            fixtures: ["safe-one", "safe-two"],
            typed: b"echo 'safe'".to_vec(),
            left: 1,
            marker: b'X',
            expected_off: br"echo 'safe-X'",
            expected_on: br"echo 'safe-X'",
            ignore_case: None,
        },
        SuffixRow {
            name: "multi_candidate_single_quote_closer_before_adjacent_text_matches_bash_5_3",
            fixtures: ["safe-one", "safe-two"],
            typed: b"echo 'safe'bar".to_vec(),
            left: 4,
            marker: b'X',
            expected_off: br"echo 'safe-X'bar",
            expected_on: br"echo 'safe-X'bar",
            ignore_case: None,
        },
        SuffixRow {
            name: "multi_candidate_consecutive_apostrophes_before_space_and_word_match_bash_5_3",
            fixtures: ["safe''one", "safe''two"],
            typed: consecutive_apostrophes_typed,
            left: 9,
            marker: b'X',
            expected_off: br"echo safe\'\'X\''' rest",
            expected_on: br"echo safe\'\'X\''' rest",
            ignore_case: None,
        },
    ];
    assert_escaped_quoted_suffix_rows(&rows);
}

#[cfg(unix)]
#[test]
fn initial_open_single_quote_common_prefix_matches_bash_5_3() {
    // Fixture-scoped Bash 5.3 PTY runtime comparison, not GNU source proof.
    // Inserting X marks the point after ambiguous common-prefix completion.
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path().join("cwd");
    let home = root.path().join("home");
    fs::create_dir(&cwd).expect("create fixture cwd");
    fs::create_dir(&home).expect("create fixture HOME");
    fs::write(cwd.join("safe-one"), b"").expect("write fixture file");
    fs::write(cwd.join("safe-two"), b"").expect("write fixture file");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    for command in ["complete", "complete-filename"] {
        for skip_completed_text in ["off", "on"] {
            let inputrc = format!(
                "\"\\C-o\": {command}\nset skip-completed-text {skip_completed_text}\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off"
            );
            let case = BatchedCase {
                context: format!("{command}, skip-completed-text={skip_completed_text}"),
                bash_keys: b"echo 'safe\x0fX\x07\r".to_vec(),
                sushline_keys: b"echo 'safe\x0fX\r".to_vec(),
                expected: b"echo 'safe-X".to_vec(),
            };
            assert_batched_completion_cases(&cwd, &inputrc, &env, "set +H", &[case], Some(1));
        }
    }
}

#[cfg(unix)]
#[test]
fn reopened_single_quote_text_matches_bash_5_3() {
    // Fixture-scoped Bash 5.3 runtime observations, not GNU source proof.
    // X exposes both the exact spelling and point after ambiguous completion.
    let root = tempfile::tempdir().expect("temp completion root");
    let home = root.path().join("home");
    fs::create_dir(&home).expect("create fixture HOME");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];
    for (fixture, names, expected) in [
        (
            "whole-word",
            ["safe-one", "safe-two"],
            b"echo 'sa'f'eX".as_slice(),
        ),
        (
            "current-segment",
            ["eagle-one", "eagle-two"],
            b"echo 'sa'f'eagle-X".as_slice(),
        ),
    ] {
        let cwd = root.path().join(fixture);
        fs::create_dir(&cwd).expect("create fixture cwd");
        for name in names {
            fs::write(cwd.join(name), b"").expect("write fixture file");
        }
        for command in ["complete", "complete-filename"] {
            for skip_completed_text in ["off", "on"] {
                let inputrc = format!(
                    "\"\\C-o\": {command}\nset skip-completed-text {skip_completed_text}\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off"
                );
                let case = BatchedCase {
                    context: format!(
                        "{fixture}, {command}, skip-completed-text={skip_completed_text}"
                    ),
                    bash_keys: b"echo 'sa'f'e\x0fX\x07\r".to_vec(),
                    sushline_keys: b"echo 'sa'f'e\x0fX\r".to_vec(),
                    expected: expected.to_vec(),
                };
                assert_batched_completion_cases(&cwd, &inputrc, &env, "set +H", &[case], Some(1));
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn reopened_single_quote_unique_and_path_cases_match_bash_5_3() {
    // These additional active-segment cases were verified with Bash 5.3 PTYs.
    let root = tempfile::tempdir().expect("temp completion root");
    let home = root.path().join("home");
    fs::create_dir(&home).expect("create fixture HOME");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];
    let inputrc = "\"\\C-o\": complete\nset skip-completed-text off\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off";
    for (fixture, input, names, expected, bells) in [
        (
            "unique-current-segment",
            b"echo 'sa'f'e".as_slice(),
            &["eagle-one"][..],
            b"echo 'sa'f'eagle-one' X".as_slice(),
            0,
        ),
        (
            "path-prefix-with-root-candidates",
            b"echo 'sub/sa'f'e".as_slice(),
            &["eagle-one", "eagle-two"][..],
            b"echo 'sub/sa'f'eagle-X".as_slice(),
            1,
        ),
        (
            "path-prefix-with-subdirectory-candidates",
            b"echo 'sub/sa'f'e".as_slice(),
            &["sub/safe-one", "sub/safe-two"][..],
            b"echo 'sub/sa'f'eX".as_slice(),
            1,
        ),
    ] {
        let cwd = root.path().join(fixture);
        fs::create_dir(&cwd).expect("create fixture cwd");
        for name in names.iter().copied() {
            let path = cwd.join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create candidate parent");
            }
            fs::write(path, b"").expect("write fixture file");
        }
        let mut bash_keys = input.to_vec();
        let mut sushline_keys = bash_keys.clone();
        bash_keys.extend_from_slice(b"\x0fX\x07\r");
        sushline_keys.extend_from_slice(b"\x0fX\r");
        let case = BatchedCase {
            context: fixture.to_owned(),
            bash_keys,
            sushline_keys,
            expected: expected.to_vec(),
        };
        assert_batched_completion_cases(&cwd, inputrc, &env, "set +H", &[case], Some(bells));
    }
}

#[cfg(unix)]
#[test]
fn single_quote_apostrophe_escape_cursor_boundaries_match_bash_5_3() {
    // Fixture-scoped Bash 5.3 runtime comparison, not GNU source proof.
    // Exercise every byte boundary through the two apostrophe escapes and their
    // final closer. X exposes point as well as the raw spelling before ` rest`.
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path().join("cwd");
    let home = root.path().join("home");
    fs::create_dir(&cwd).expect("create fixture cwd");
    fs::create_dir(&home).expect("create fixture HOME");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];
    let inputrc = "\"\\C-o\": complete\nset skip-completed-text off\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off";
    fs::write(cwd.join("safe''one"), b"").expect("write fixture file");
    fs::write(cwd.join("safe''two"), b"").expect("write fixture file");
    let suffix = b"'\\'''\\''' rest";
    let expected_lines: [&[u8]; 10] = [
        br"echo 'safe'\'''\''X\'''\''' rest",
        br"echo safe\'\'X\'''\''' rest",
        br"echo safe\'\'X'''\''' rest",
        br"echo safe\'\'X''\''' rest",
        br"echo 'safe'\''X'\''' rest",
        br"echo safe\'\'X\''' rest",
        br"echo safe\'\'X''' rest",
        br"echo safe\'\'X'' rest",
        br"echo 'safe'\'''\''X' rest",
        br"echo safe\'\'X rest",
    ];
    let cases = expected_lines
        .into_iter()
        .enumerate()
        .map(|(point, expected)| (suffix.as_slice(), point, expected))
        // The empty reopened segment at boundary four is unchanged even without
        // another apostrophe escape or adjacent word to its right.
        .chain([
            (br"'\''".as_slice(), 4, br"echo 'safe'\''X".as_slice()),
            (br"'\'' rest", 4, br"echo 'safe'\''X rest"),
            (br"'\''z' rest", 4, br"echo 'safe'\''Xz' rest"),
            (br"'\''' rest", 4, br"echo 'safe'\''X' rest"),
        ]);
    let mut batched_cases = Vec::new();
    for (suffix, cursor_in_suffix, expected) in cases {
        let mut bash_keys = b"echo 'safe".to_vec();
        bash_keys.extend_from_slice(suffix);
        let mut sushline_keys = bash_keys.clone();
        for _ in 0..suffix.len() - cursor_in_suffix {
            bash_keys.push(0x02);
            sushline_keys.push(0x02);
        }
        bash_keys.extend_from_slice(b"\x0fX\x07\r");
        sushline_keys.extend_from_slice(b"\x0fX\r");
        batched_cases.push(BatchedCase {
            context: format!("boundary {cursor_in_suffix} of {suffix:?}"),
            bash_keys,
            sushline_keys,
            expected: expected.to_vec(),
        });
    }
    // The original row oracle checks line bytes, not bell behavior.
    assert_batched_completion_cases(&cwd, inputrc, &env, "set +H", &batched_cases, None);
}

#[cfg(unix)]
#[test]
fn single_quote_apostrophe_escape_boundary_matches_bash_commands_and_skip_setting() {
    // The unchanged empty quote segment and its bell are fixture-scoped Bash
    // 5.3 runtime observations, not GNU source proof.
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path().join("cwd");
    let home = root.path().join("home");
    fs::create_dir(&cwd).expect("create fixture cwd");
    fs::create_dir(&home).expect("create fixture HOME");
    fs::write(cwd.join("safe''one"), b"").expect("write fixture file");
    fs::write(cwd.join("safe''two"), b"").expect("write fixture file");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];
    let suffix = b"'\\'''\\''' rest";
    let expected = br"echo 'safe'\''X'\''' rest";

    for command in ["complete", "complete-filename"] {
        for skip_completed_text in ["off", "on"] {
            let inputrc = format!(
                "\"\\C-o\": {command}\nset skip-completed-text {skip_completed_text}\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off"
            );
            let mut bash_keys = b"echo 'safe".to_vec();
            bash_keys.extend_from_slice(suffix);
            let mut sushline_keys = bash_keys.clone();
            for _ in 0..suffix.len() - 4 {
                bash_keys.push(0x02);
                sushline_keys.push(0x02);
            }
            bash_keys.extend_from_slice(b"\x0fX\x07\r");
            sushline_keys.extend_from_slice(b"\x0fX\r");
            let case = BatchedCase {
                context: format!("command={command}, skip-completed-text={skip_completed_text}"),
                bash_keys,
                sushline_keys,
                expected: expected.to_vec(),
            };
            assert_batched_completion_cases(&cwd, &inputrc, &env, "set +H", &[case], Some(1));
        }
    }
}

#[cfg(unix)]
#[test]
fn explicit_dot_filename_candidates_match_bash_5_3() {
    // Bash 5.3 PTY baseline 6f8e49fe55674f738ba7204ff46697d0 and this paired
    // assertion are limited to this fixture and these prefixes/options; the
    // baseline is runtime evidence, not GNU source proof.
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path().join("cwd");
    let home = root.path().join("home");
    fs::create_dir(&cwd).expect("create fixture cwd");
    fs::create_dir(&home).expect("create fixture HOME");
    fs::write(cwd.join(".alpha"), b"").expect("write fixture file");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    for match_hidden_files in ["on", "off"] {
        let inputrc = format!(
            "\"\\C-o\": complete-filename\nset match-hidden-files {match_hidden_files}\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off"
        );
        let mut cases = Vec::new();
        for (prefix, row_hidden, expected) in [
            (".", "on", b"echo cwd/.".as_slice()),
            (".", "off", b"echo cwd/.".as_slice()),
            ("..", "on", b"echo cwd/../".as_slice()),
            ("..", "off", b"echo cwd/../".as_slice()),
            ("./.", "on", b"echo cwd/./.".as_slice()),
            ("./.", "off", b"echo cwd/./.".as_slice()),
            ("./..", "on", b"echo cwd/./../".as_slice()),
            ("./..", "off", b"echo cwd/./../".as_slice()),
            (".a", "on", b"echo cwd/.alpha ".as_slice()),
            (".a", "off", b"echo cwd/.alpha ".as_slice()),
            ("", "on", b"echo cwd/.alpha ".as_slice()),
            ("", "off", b"echo cwd/".as_slice()),
        ] {
            if row_hidden != match_hidden_files {
                continue;
            }
            let mut bash_keys = format!("echo cwd/{prefix}").into_bytes();
            let mut sushline_keys = bash_keys.clone();
            bash_keys.extend_from_slice(b"\x0f\x07\r");
            sushline_keys.extend_from_slice(b"\x0f\r");
            cases.push(BatchedCase {
                context: format!("prefix={prefix:?}, match-hidden-files={match_hidden_files}"),
                bash_keys,
                sushline_keys,
                expected: expected.to_vec(),
            });
        }
        // The original row oracle checks line bytes, not bell behavior.
        assert_batched_completion_cases(root.path(), &inputrc, &env, "set +H", &cases, None);
    }
}

#[cfg(unix)]
#[test]
fn complete_filename_quotes_extglob_patterns_like_bash_5_3() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    // Runtime-only Bash 5.3 PTY probe b05892bb3ddf4ba5ab1d5cd49b8eb47a under LC_ALL=C.
    let root = tempfile::tempdir().expect("temp completion root");
    let cwd = root.path();
    let fixtures = [
        (
            "at",
            b"safe-extglob-@(a|b)".as_slice(),
            b"safe-extglob-@\\(a\\|b\\) ".as_slice(),
        ),
        (
            "plus",
            b"safe-extglob-+(a|b)".as_slice(),
            b"safe-extglob-+\\(a\\|b\\) ".as_slice(),
        ),
        (
            "question",
            b"safe-extglob-?(a|b)".as_slice(),
            b"safe-extglob-\\?\\(a\\|b\\) ".as_slice(),
        ),
        (
            "star",
            b"safe-extglob-*(a|b)".as_slice(),
            b"safe-extglob-\\*\\(a\\|b\\) ".as_slice(),
        ),
        (
            "bang",
            b"safe-extglob-!(a|b)".as_slice(),
            b"safe-extglob-\\!\\(a\\|b\\) ".as_slice(),
        ),
    ];
    let inputrc = r#""\C-o": complete-filename
set expand-tilde off
set mark-directories off
set completion-query-items 999
set page-completions off"#;

    for &(fixture, basename, _) in &fixtures {
        let dir = cwd.join(fixture);
        fs::create_dir(&dir).expect("create extglob fixture directory");
        fs::write(dir.join(OsString::from_vec(basename.to_vec())), "")
            .expect("write extglob fixture");
    }

    for (extglob, bash_setup) in [("on", "shopt -s extglob"), ("off", "shopt -u extglob")] {
        let mut cases = Vec::with_capacity(fixtures.len() * 3);
        for &(fixture, basename, expected_unquoted) in &fixtures {
            for (form, quote) in [
                ("unquoted", None),
                ("single-quoted", Some(b'\'')),
                ("double-quoted", Some(b'"')),
            ] {
                let mut prefix = Vec::new();
                if let Some(quote) = quote {
                    prefix.push(quote);
                }
                prefix.extend_from_slice(fixture.as_bytes());
                prefix.extend_from_slice(b"/safe-");
                let mut expected = Vec::new();
                if let Some(quote) = quote {
                    expected.push(quote);
                    expected.extend_from_slice(fixture.as_bytes());
                    expected.push(b'/');
                    expected.extend_from_slice(basename);
                    expected.push(quote);
                    expected.push(b' ');
                } else {
                    expected.extend_from_slice(fixture.as_bytes());
                    expected.push(b'/');
                    expected.extend_from_slice(expected_unquoted);
                }
                let mut bash_keys = prefix.clone();
                bash_keys.extend_from_slice(b"\x0f\x07\r");
                let mut sushline_keys = prefix;
                sushline_keys.extend_from_slice(b"\x0f\r");
                cases.push(BatchedCase {
                    context: format!("{fixture}/extglob-{extglob}/{form}"),
                    bash_keys,
                    sushline_keys,
                    expected,
                });
            }
        }
        assert_batched_completion_cases(cwd, inputrc, &[], bash_setup, &cases, Some(0));
    }
}

#[cfg(unix)]
#[test]
fn complete_filename_handles_equals_and_colon_word_breaks_like_bash_5_3() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    // Runtime-only Bash 5.3 PTY probe 88986588e94942af921e2a9188e49246 under LC_ALL=C.
    let root = tempfile::tempdir().expect("temp completion root");
    let fixtures = [
        (
            "equal-internal",
            b"safe-eq=item".as_slice(),
            &[
                ("before", b"safe-".as_slice()),
                ("at", b"safe-eq=".as_slice()),
                ("after", b"safe-eq=i".as_slice()),
            ][..],
        ),
        (
            "equal-trailing",
            b"safe-trail=".as_slice(),
            &[
                ("before", b"safe-trail".as_slice()),
                ("at", b"safe-trail=".as_slice()),
            ][..],
        ),
        (
            "colon-internal",
            b"safe-colon:item".as_slice(),
            &[
                ("before", b"safe-".as_slice()),
                ("at", b"safe-colon:".as_slice()),
                ("after", b"safe-colon:i".as_slice()),
            ][..],
        ),
        (
            "colon-trailing",
            b"safe-trail:".as_slice(),
            &[
                ("before", b"safe-trail".as_slice()),
                ("at", b"safe-trail:".as_slice()),
            ][..],
        ),
    ];
    let inputrc = r#""\C-o": complete-filename
set expand-tilde off
set mark-directories off
set completion-query-items 999
set page-completions off"#;

    for &(fixture, basename, positions) in &fixtures {
        let cwd = root.path().join(fixture);
        fs::create_dir(&cwd).expect("create equals/colon fixture directory");
        fs::write(cwd.join(OsString::from_vec(basename.to_vec())), "")
            .expect("write equals/colon fixture");
        let mut cases = Vec::with_capacity(positions.len() * 3);
        for &(position, filename_prefix) in positions {
            for (form, quote) in [
                ("unquoted", None),
                ("single-quoted", Some(b'\'')),
                ("double-quoted", Some(b'"')),
            ] {
                let mut prefix = Vec::new();
                if let Some(quote) = quote {
                    prefix.push(quote);
                }
                prefix.extend_from_slice(filename_prefix);
                let mut expected = Vec::new();
                if let Some(quote) = quote {
                    expected.push(quote);
                }
                expected.extend_from_slice(basename);
                if let Some(quote) = quote {
                    expected.push(quote);
                }
                expected.push(b' ');
                let mut bash_keys = prefix.clone();
                bash_keys.extend_from_slice(b"\x0f\x07\r");
                let mut sushline_keys = prefix;
                sushline_keys.extend_from_slice(b"\x0f\r");
                cases.push(BatchedCase {
                    context: format!("{fixture}/{position}/{form} completion"),
                    bash_keys,
                    sushline_keys,
                    expected,
                });
            }
        }
        assert_batched_completion_cases(&cwd, inputrc, &[], "", &cases, Some(0));
    }
}

#[cfg(unix)]
#[test]
fn complete_filename_history_expansion_specials_match_bash_5_3() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    // Runtime-only Bash 5.3 PTY probes under LC_ALL=C: carets
    // b44d41e4c15146e48f74ba51af6a2d6c; exclamation marks
    // fd00643bc4884d47891859def4c4a35e and 0ab22fd1610847feb11392dc08bfda78.
    struct Fixture {
        dir: &'static str,
        basename: &'static [u8],
        prefixes: [&'static [u8]; 3],
        expected: [&'static [u8]; 3],
    }
    let fixtures = [
        Fixture {
            dir: "caret-leading",
            basename: b"^safe-item",
            prefixes: [b"^safe-", b"'^safe-", b"\"^safe-"],
            expected: [b"^safe-item ", b"'^safe-item' ", b"\"^safe-item\" "],
        },
        Fixture {
            dir: "caret-internal",
            basename: b"safe-caret^item",
            prefixes: [b"safe-", b"'safe-", b"\"safe-"],
            expected: [
                b"safe-caret^item ",
                b"'safe-caret^item' ",
                b"\"safe-caret^item\" ",
            ],
        },
        Fixture {
            dir: "caret-trailing",
            basename: b"safe-trail^",
            prefixes: [b"safe-", b"'safe-", b"\"safe-"],
            expected: [b"safe-trail^ ", b"'safe-trail^' ", b"\"safe-trail^\" "],
        },
        Fixture {
            dir: "bang-internal",
            basename: b"safe-bang!item",
            prefixes: [b"safe-", b"'safe-", b"\"safe-"],
            expected: [
                b"safe-bang\\!item ",
                b"'safe-bang!item' ",
                b"\"safe-bang!item\" ",
            ],
        },
        Fixture {
            dir: "bang-trailing",
            basename: b"safe-trail!",
            prefixes: [b"safe-", b"'safe-", b"\"safe-"],
            expected: [b"safe-trail\\! ", b"'safe-trail!' ", b"\"safe-trail!\" "],
        },
    ];
    let inputrc = r#""\C-o": complete-filename
set expand-tilde off
set mark-directories off
set completion-query-items 999
set page-completions off"#;
    let root = tempfile::tempdir().expect("temp completion root");

    for fixture in &fixtures {
        let cwd = root.path().join(fixture.dir);
        fs::create_dir(&cwd).expect("create history-expansion fixture directory");
        fs::write(cwd.join(OsString::from_vec(fixture.basename.to_vec())), "")
            .expect("write history-expansion fixture");
        for history in ["on", "off"] {
            let bash_setup = if history == "on" { "set -H" } else { "set +H" };
            let mut cases = Vec::with_capacity(3);
            for (form, prefix, expected) in [
                ("unquoted", fixture.prefixes[0], fixture.expected[0]),
                ("single-quoted", fixture.prefixes[1], fixture.expected[1]),
                ("double-quoted", fixture.prefixes[2], fixture.expected[2]),
            ] {
                let mut bash_keys = prefix.to_vec();
                bash_keys.extend_from_slice(b"\x0f\x07\r");
                let mut sushline_keys = prefix.to_vec();
                sushline_keys.extend_from_slice(b"\x0f\r");
                cases.push(BatchedCase {
                    context: format!("{}/{form}, history expansion {history}", fixture.dir),
                    bash_keys,
                    sushline_keys,
                    expected: expected.to_vec(),
                });
            }
            assert_batched_completion_cases(&cwd, inputrc, &[], bash_setup, &cases, Some(0));
        }
    }
}

#[cfg(unix)]
#[test]
fn complete_filename_preserves_control_bytes_in_unquoted_and_quoted_contexts_like_bash_5_3() {
    use portable_pty::CommandBuilder;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    // Runtime-only Bash 5.3 PTY probes ac9449bb1c7a447f93437deaab2e77b1,
    // 496db5f36c334a9497d23d391d1f1852, eb8c02ebbbf74beb86788e6edb3a6719,
    // 3149c58d018b4cd0babdaf7fe6d69c7f, and b73735c10b82474098cbf5745cd0c2e9.
    // Capture Bash's live line buffer and Sushline's accepted bytes as hex.
    let root = tempfile::tempdir().expect("temp completion root");
    let fixtures = [
        (
            "tab",
            b"safe-tab\titem".as_slice(),
            b"safe-tab\\\titem ".as_slice(),
        ),
        (
            "lf",
            b"safe-lf\nitem".as_slice(),
            b"'safe-lf\nitem' ".as_slice(),
        ),
        (
            "esc",
            b"safe-esc\x1b[2J".as_slice(),
            b"safe-esc\x1b\\[2J ".as_slice(),
        ),
        (
            "del",
            b"safe-del\x7f".as_slice(),
            b"safe-del\x7f ".as_slice(),
        ),
        (
            "cr",
            b"safe-cr\ritem".as_slice(),
            b"safe-cr\ritem ".as_slice(),
        ),
        (
            "bel",
            b"safe-bel\x07item".as_slice(),
            b"safe-bel\x07item ".as_slice(),
        ),
        (
            "backspace",
            b"safe-bs\x08item".as_slice(),
            b"safe-bs\x08item ".as_slice(),
        ),
        (
            "vertical-tab",
            b"safe-vt\x0bitem".as_slice(),
            b"safe-vt\x0bitem ".as_slice(),
        ),
        (
            "form-feed",
            b"safe-ff\x0citem".as_slice(),
            b"safe-ff\x0citem ".as_slice(),
        ),
    ];
    let bash_script = r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; bind -x '"\C-g": printf "BASH_READLINE_HEX:"; printf "%s" "$READLINE_LINE" | od -An -tx1 | tr -d " \n"; printf "\n"'; IFS= read -r -e -p "SUSHLINE_READY>" line; :"#;

    for (control_kind, basename, expected_unquoted) in fixtures {
        let dir = root.path().join(control_kind);
        fs::create_dir(&dir).expect("create control-byte fixture directory");
        fs::write(dir.join(OsString::from_vec(basename.to_vec())), "")
            .expect("write control-byte fixture");
        let inputrc = r#""\C-o": complete-filename
set expand-tilde off
set mark-directories off
set completion-query-items 999
set page-completions off"#;
        let inputrc_path = dir.join("inputrc");
        fs::write(&inputrc_path, inputrc).expect("write inputrc");

        for (quote_kind, quote_byte) in [
            ("unquoted", None),
            ("single", Some(b'\'')),
            ("double", Some(b'"')),
        ] {
            let mut typed = Vec::new();
            if let Some(quote_byte) = quote_byte {
                typed.push(quote_byte);
            }
            typed.extend_from_slice(b"safe-");
            let mut bash_keys = typed.clone();
            bash_keys.extend_from_slice(b"\x0f\x07\r");
            let mut sushline_keys = typed;
            sushline_keys.extend_from_slice(b"\x0f\r");

            let mut bash_command = CommandBuilder::new("bash");
            bash_command.env("INPUTRC", inputrc_path.to_string_lossy().as_ref());
            bash_command.env("LC_ALL", "C");
            bash_command.args(["--noprofile", "--norc", "-i", "-c", bash_script]);
            let bash = run_pty_in_dir_with_size_raw_until(
                bash_command,
                &bash_keys,
                &dir,
                pty_size(24, 80),
                "BASH_READLINE_HEX:",
            );

            let mut sushline_command = sushline_harness_command();
            sushline_command.env("SUSHLINE_INPUTRC", inputrc);
            sushline_command.env("SUSHLINE_PROMPT", READY_PROMPT);
            sushline_command.env("SUSHLINE_HISTORY", "");
            sushline_command.env("SUSHLINE_ACCEPTED_HEX", "1");
            sushline_command.env("LC_ALL", "C");
            let sushline = run_pty_in_dir_with_size_raw_until(
                sushline_command,
                &sushline_keys,
                &dir,
                pty_size(24, 80),
                "SUSHLINE_ACCEPTED_HEX:",
            );

            let bash_hex = raw_line_after_marker(&bash, b"BASH_READLINE_HEX:");
            let sushline_hex = raw_accepted_hex_marker(&sushline);
            assert!(
                bash_hex.is_some() && bash_hex == sushline_hex,
                "line-buffer hex mismatch for control={control_kind}, quote={quote_kind}"
            );
            let expected = if let Some(quote_byte) = quote_byte {
                let mut expected = vec![quote_byte];
                expected.extend_from_slice(basename);
                expected.push(quote_byte);
                expected.push(b' ');
                expected
            } else {
                expected_unquoted.to_vec()
            };
            assert!(
                raw_accepted_hex(&sushline).as_deref() == Some(expected.as_slice()),
                "accepted bytes mismatch for control={control_kind}, quote={quote_kind}"
            );
            if control_kind != "bel" {
                assert!(
                    raw_bell_count(&bash) == 0 && raw_bell_count(&sushline) == 0,
                    "unexpected completion bell for control={control_kind}, quote={quote_kind}"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_list_raw_invalid_byte_filename_under_tested_locales() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    // Prior Bash PTY evidence 6db67d1362dd4ab1a7cac8dd526d566d covered `raw-`
    // plus byte 0xFF without a suffix. This test captures raw bytes for `raw-`
    // plus byte 0xFF and suffix `-item`.
    let dir = tempfile::tempdir().expect("temp completion directory");
    let filename = OsString::from_vec(b"raw-\xff-item".to_vec());
    fs::write(dir.path().join(filename), "").expect("write raw-byte fixture");

    let inputrc = r#""\C-o": possible-filename-completions
set output-meta on
set colored-stats off
set visible-stats off
set colored-completion-prefix off
set completion-query-items 999
set page-completions off"#;
    let keys = b"raw-\x0f\r";
    let replacement = b"\xef\xbf\xbd";

    for locale in ["C", "C.UTF-8"] {
        if locale == "C.UTF-8" && !c_utf8_locale_available() {
            continue;
        }
        let (bash, sushline) = run_raw_filename_completion_pair(
            keys,
            inputrc,
            &[("LC_ALL", locale)],
            dir.path(),
            false,
        );

        for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
            assert_eq!(
                raw_accepted_line(output),
                Some(b"raw-".as_slice()),
                "accepted prefix bytes differ for {implementation} under LC_ALL={locale}"
            );
            assert_eq!(
                raw_bell_count(output),
                0,
                "unexpected completion bell for {implementation} under LC_ALL={locale}"
            );
            assert!(
                output
                    .windows(b"raw-\xff-item".len())
                    .any(|window| window == b"raw-\xff-item"),
                "raw filename bytes missing for {implementation} under LC_ALL={locale}"
            );
            assert!(
                !output
                    .windows(replacement.len())
                    .any(|window| window == replacement),
                "UTF-8 replacement bytes present for {implementation} under LC_ALL={locale}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn complete_filename_accepts_exact_raw_invalid_byte_filename_under_tested_locales() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let dir = tempfile::tempdir().expect("temp completion directory");
    fs::write(
        dir.path()
            .join(OsString::from_vec(b"raw-\xff-item".to_vec())),
        "",
    )
    .expect("write raw-byte fixture");
    let inputrc = r#""\C-o": complete-filename"#;
    let keys = b"raw-\x0f\r";
    let expected = b"raw-\xff-item ";
    let expected_hex = b"7261772dff2d6974656d20";

    for locale in ["C", "C.UTF-8"] {
        if locale == "C.UTF-8" && !c_utf8_locale_available() {
            continue;
        }
        let (bash, sushline) = run_raw_filename_completion_pair(
            keys,
            inputrc,
            &[("LC_ALL", locale)],
            dir.path(),
            true,
        );
        let bash_line = raw_accepted_line(&bash);
        let sushline_hex = raw_accepted_hex(&sushline);

        assert_eq!(
            bash_line,
            Some(expected.as_slice()),
            "Bash accepted-line bytes differed under LC_ALL={locale}"
        );
        assert_eq!(
            raw_accepted_hex_marker(&sushline),
            Some(expected_hex.as_slice()),
            "Sushline accepted-line hex marker differed under LC_ALL={locale}"
        );
        assert_eq!(
            sushline_hex.as_deref(),
            bash_line,
            "Bash raw bytes and Sushline accepted-line hex differed under LC_ALL={locale}"
        );
        assert_eq!(
            raw_bell_count(&bash),
            0,
            "unexpected completion bell for Bash under LC_ALL={locale}"
        );
        assert_eq!(
            raw_bell_count(&sushline),
            0,
            "unexpected completion bell for Sushline under LC_ALL={locale}"
        );
    }
}

#[cfg(unix)]
#[test]
fn filename_completion_redraw_respects_locale_output_meta_defaults_for_invalid_byte() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let dir = tempfile::tempdir().expect("temp completion directory");
    fs::write(
        dir.path()
            .join(OsString::from_vec(b"raw-\xff-item".to_vec())),
        "",
    )
    .expect("write raw-byte fixture");
    let inputrc = r#""\C-o": complete-filename"#;
    let keys = b"raw-\x0f\r";
    let replacement = b"\xef\xbf\xbd";

    for locale in ["C", "C.UTF-8"] {
        if locale == "C.UTF-8" && !c_utf8_locale_available() {
            continue;
        }
        let (bash, sushline) = run_raw_filename_completion_pair(
            keys,
            inputrc,
            &[("LC_ALL", locale)],
            dir.path(),
            false,
        );
        let expected: &[u8] = if locale == "C" {
            b"raw-\\377-item "
        } else {
            b"raw-\xff-item "
        };
        for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
            let redraw = before_accepted_marker(output).unwrap_or_else(|| {
                panic!("missing acceptance boundary for {implementation} under LC_ALL={locale}")
            });
            assert!(
                redraw
                    .windows(expected.len())
                    .any(|window| window == expected),
                "expected redraw bytes missing for {implementation} under LC_ALL={locale}"
            );
            assert!(
                !redraw
                    .windows(replacement.len())
                    .any(|window| window == replacement),
                "UTF-8 replacement bytes present before acceptance for {implementation} under LC_ALL={locale}"
            );
            assert_eq!(
                raw_bell_count(redraw),
                0,
                "unexpected completion bell before acceptance for {implementation} under LC_ALL={locale}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_complete_common_prefix_after_escaped_spaces() {
    let root = tempfile::tempdir().expect("completion root");
    let cwd = root.path();
    let nested = cwd.join("a b").join("c d e");
    fs::create_dir_all(&nested).expect("create nested completion directory");
    for name in ["10._f", "10._g"] {
        fs::write(nested.join(name), b"").expect("write completion candidate");
    }
    let inputrc = "set show-all-if-ambiguous on\nset page-completions off";
    let keys = b"ls a\\ b/c\\ d\\ e/10\t\r";

    let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(keys, inputrc, &[], cwd);
    let sushline = run_sushline_harness_with_inputrc_and_env_in_dir(keys, inputrc, &[], cwd);
    let expected = Some("ls a\\ b/c\\ d\\ e/10._".to_owned());

    assert_eq!(
        accepted_line(&bash),
        expected,
        "Bash should add the unquoted common prefix before listing matches:\n{bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        expected,
        "Sushline should add the unquoted common prefix before listing matches:\n{sushline}"
    );
    for candidate in ["10._f", "10._g"] {
        assert!(bash.contains(candidate), "Bash omitted {candidate}: {bash}");
        assert!(
            sushline.contains(candidate),
            "Sushline omitted {candidate}: {sushline}"
        );
    }
}
