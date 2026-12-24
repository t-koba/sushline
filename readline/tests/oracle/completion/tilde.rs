//! Tilde-path and tilde-expansion completion cases.

use super::*;

#[test]
fn bash_readline_and_sushline_tilde_expand_preserves_spacing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().to_string_lossy().into_owned();
    let inputrc = r#""\C-o": tilde-expand"#;
    let env = [("HOME", home.as_str())];

    for keys in [
        b"echo   ~/sub\x0f\r".as_slice(),
        b"PATH=~/bin:~/lib\x0f\r".as_slice(),
        b"echo ~+ ~-\x0f\r".as_slice(),
    ] {
        let bash = run_bash_readline_with_bindings_and_env(keys, inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(keys, inputrc, &env);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_tilde_expand_preserves_named_user_slashes() {
    // Bash 5.3 PTY runtime evidence for the available local account only;
    // skip when no matching local passwd entry has an existing UTF-8 home.
    let Some((username, home)) = current_account_home() else {
        return;
    };
    let Ok(home) = home.into_os_string().into_string() else {
        return;
    };

    for command in ["tilde-expand", "vi-tilde-expand"] {
        let inputrc = format!("\"\\C-o\": {command}");
        for (name, typed_suffix, expected_suffix) in [
            ("bare", "", "X"),
            ("subpath", "/sub", "/subX"),
            ("trailing_slash", "/", "/X"),
            ("double_slash", "//", "//X"),
        ] {
            let keys = format!("~{username}{typed_suffix}\x0fX\r");
            let expected = format!("{home}{expected_suffix}");
            let bash = run_bash_readline_with_bindings(keys.as_bytes(), &inputrc);
            let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), &inputrc);

            assert!(
                accepted_line(&bash).as_deref() == Some(expected.as_str()),
                "Bash named-user tilde case failed: {command}, {name}"
            );
            assert!(
                accepted_line(&sushline).as_deref() == Some(expected.as_str()),
                "Sushline named-user tilde case failed: {command}, {name}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_complete_home_tilde_filenames_with_expansion_setting() {
    // Bash 5.3 PTY runtime evidence for these filename-completion forms only;
    // this does not establish Readline source behavior or other tilde forms.
    let home = tempfile::tempdir().expect("temp HOME");
    fs::write(home.path().join("Alpha"), "").expect("write HOME fixture");
    let home_path = home.path().to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    let assert_case = |word: &str, expected_off: String, expected_on: String| {
        for (expand_tilde, expected) in [("off", expected_off), ("on", expected_on)] {
            let inputrc = format!("set expand-tilde {expand_tilde}\nset mark-directories off");
            let keys = format!("{word}\t\r");
            let bash = run_bash_readline_with_inputrc_file_and_env(keys.as_bytes(), &inputrc, &env);
            let sushline =
                run_sushline_harness_with_inputrc_and_env(keys.as_bytes(), &inputrc, &env);

            assert_eq!(
                accepted_line(&bash),
                Some(expected.clone()),
                "word={word:?} expand-tilde={expand_tilde}\n{bash}"
            );
            assert_eq!(
                accepted_line(&sushline),
                Some(expected.clone()),
                "word={word:?} expand-tilde={expand_tilde}\n{sushline}"
            );
            assert_eq!(
                accepted_line(&sushline),
                accepted_line(&bash),
                "word={word:?} expand-tilde={expand_tilde}\nbash={bash}\nsushline={sushline}"
            );
        }
    };

    // Keep ~/ unambiguous, as in the measured probe, before adding sub/.
    assert_case("~/", "~/Alpha ".to_string(), format!("{home_path}/Alpha "));

    fs::create_dir(home.path().join("sub")).expect("create nested directory");
    fs::write(home.path().join("sub/Alpha"), "").expect("write nested fixture");
    assert_case(
        "~/Al",
        "~/Alpha ".to_string(),
        format!("{home_path}/Alpha "),
    );
    assert_case(
        "~/sub/Al",
        "~/sub/Alpha ".to_string(),
        format!("{home_path}/sub/Alpha "),
    );
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_complete_special_shell_directory_tilde_paths() {
    // Runtime-only Bash 5.3 PTY evidence from probe 199d89bd17224e0f832c8fb0b88c120f.
    // Keep paths and PTY transcripts out of assertion diagnostics.
    let cwd = tempfile::tempdir().expect("temp cwd");
    let oldpwd = tempfile::tempdir().expect("temp OLDPWD");
    for (directory, filename) in [(cwd.path(), "alpha-item"), (oldpwd.path(), "beta-item")] {
        fs::write(directory.join(filename), "").expect("write tilde completion fixture");
    }
    let pwd_value = cwd.path().display().to_string();
    let oldpwd_value = oldpwd.path().display().to_string();
    let env = [
        ("LC_ALL", "C"),
        ("PWD", pwd_value.as_str()),
        ("OLDPWD", oldpwd_value.as_str()),
    ];

    for (tilde_prefix, directory, filename, partial) in [
        ("~+/", cwd.path(), "alpha-item", "al"),
        ("~-/", oldpwd.path(), "beta-item", "be"),
    ] {
        let typed_word = format!("{tilde_prefix}{partial}");
        let expanded = format!("{}/{filename}", directory.display());
        for form in ["unquoted", "single-quoted", "double-quoted", "escaped"] {
            let typed = match form {
                "single-quoted" => format!("'{typed_word}"),
                "double-quoted" => format!("\"{typed_word}"),
                "escaped" => format!("\\{typed_word}"),
                _ => typed_word.clone(),
            };
            for expand_tilde in ["off", "on"] {
                let expected = match form {
                    "single-quoted" => format!("'{expanded}' "),
                    "double-quoted" => format!("\"{expanded}\" "),
                    "escaped" => typed.clone(),
                    _ if expand_tilde == "off" => format!("{tilde_prefix}{filename} "),
                    _ => format!("{expanded} "),
                };
                let expected_bells = usize::from(form == "escaped");
                let inputrc = format!(
                    "\"\\C-o\": complete-filename\nset expand-tilde {expand_tilde}\nset mark-directories off\nset completion-query-items 999\nset page-completions off"
                );
                let keys = format!("{typed}\x0f\r");
                let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(
                    keys.as_bytes(),
                    &inputrc,
                    &env,
                    cwd.path(),
                );
                let sushline = run_sushline_harness_with_inputrc_and_env_in_dir(
                    keys.as_bytes(),
                    &inputrc,
                    &env,
                    cwd.path(),
                );

                for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
                    assert!(
                        accepted_line(output).as_deref() == Some(expected.as_str()),
                        "accepted-line mismatch for {form}, prefix={tilde_prefix}, expand-tilde={expand_tilde}, implementation={implementation}"
                    );
                    assert!(
                        bell_count(output) == expected_bells,
                        "bell-count mismatch for {form}, prefix={tilde_prefix}, expand-tilde={expand_tilde}, implementation={implementation}"
                    );
                }
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_validate_pwd_for_shell_directory_tilde_completion() {
    // Runtime-only Bash 5.3 probes 19380ec09f8846328a58a5698bcb371a and
    // 639f95c6daff4d78a2e99976348c5d6e: reject stale PWD, preserve valid symlinks.
    // Keep paths and PTY transcripts out of assertion diagnostics.
    let root = tempfile::tempdir().expect("temp PWD root");
    let cwd = root.path().join("cwd");
    let stale = root.path().join("stale");
    let logical = root.path().join("logical");
    fs::create_dir(&cwd).expect("create cwd fixture");
    fs::create_dir(&stale).expect("create stale PWD fixture");
    std::os::unix::fs::symlink(&cwd, &logical).expect("create logical PWD symlink");
    fs::write(cwd.join("alpha-actual"), "").expect("write cwd completion fixture");
    fs::write(stale.join("alpha-wrong"), "").expect("write stale completion fixture");

    for (pwd_case, pwd, expanded_directory) in [
        ("stale", stale.as_path(), cwd.as_path()),
        ("logical", logical.as_path(), logical.as_path()),
    ] {
        let pwd_value = pwd.display().to_string();
        let env = [("LC_ALL", "C"), ("PWD", pwd_value.as_str())];
        for expand_tilde in ["off", "on"] {
            let inputrc = format!(
                "\"\\C-o\": complete-filename\nset expand-tilde {expand_tilde}\nset mark-directories off\nset completion-query-items 999\nset page-completions off"
            );
            let keys = b"~+/alpha-\x0f\r";
            let bash =
                run_bash_readline_with_inputrc_file_and_env_in_dir(keys, &inputrc, &env, &cwd);
            let sushline =
                run_sushline_harness_with_inputrc_and_env_in_dir(keys, &inputrc, &env, &cwd);
            let expected = if expand_tilde == "off" {
                "~+/alpha-actual ".to_string()
            } else {
                format!("{}/alpha-actual ", expanded_directory.display())
            };

            for (output, implementation) in [(&bash, "Bash"), (&sushline, "Sushline")] {
                assert!(
                    accepted_line(output).as_deref() == Some(expected.as_str()),
                    "accepted-line mismatch for PWD case={pwd_case}, expand-tilde={expand_tilde}, implementation={implementation}"
                );
                assert!(
                    bell_count(output) == 0,
                    "unexpected bell for PWD case={pwd_case}, expand-tilde={expand_tilde}, implementation={implementation}"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_leave_bare_named_user_filename_completion_unchanged() {
    // Bash 5.3 PTY runtime evidence for this available-account case only:
    // complete-filename leaves the bare named-user word unchanged and rings
    // once with either expand-tilde setting. Other named-user forms are not
    // established here.
    if !root_home_is_available() {
        return;
    }

    let cwd = tempfile::tempdir().expect("temp cwd");
    let home = cwd.path().to_string_lossy().into_owned();
    let env = [("HOME", home.as_str())];
    let keys = b"~root\x0f\r";

    for expand_tilde in ["off", "on"] {
        let inputrc = format!(
            "\"\\C-o\": complete-filename\nset expand-tilde {expand_tilde}\nset mark-directories off\nset completion-query-items 999\nset page-completions off"
        );
        let bash =
            run_bash_readline_with_inputrc_file_and_env_in_dir(keys, &inputrc, &env, cwd.path());
        let sushline =
            run_sushline_harness_with_inputrc_and_env_in_dir(keys, &inputrc, &env, cwd.path());

        for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
            assert!(
                accepted_line(output).as_deref() == Some("~root"),
                "expected unchanged named-user word with expand-tilde={expand_tilde}, implementation={implementation}"
            );
            assert!(
                bell_count(output) == 1,
                "expected one completion bell with expand-tilde={expand_tilde}, implementation={implementation}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_preserve_empty_suffix_named_user_directory() {
    // Bash 5.3 PTY record 3c1e815457bc47698ef3c163f321d780 observed the
    // unchanged word and one bell. Compare the live implementations without
    // putting account, path, or directory-entry data in failure output.
    let Some((username, _home)) = current_account_home() else {
        return;
    };
    let Ok(cwd) = tempfile::tempdir() else {
        return;
    };
    let word = format!("~{username}/");
    let mut keys = word.as_bytes().to_vec();
    keys.extend_from_slice(b"\x0f\r");

    for expand_tilde in ["off", "on"] {
        let inputrc = format!(
            "\"\\C-o\": complete-filename\nset expand-tilde {expand_tilde}\nset mark-directories off\nset completion-query-items 999\nset page-completions off"
        );
        let bash =
            run_bash_readline_with_inputrc_file_and_env_in_dir(&keys, &inputrc, &[], cwd.path());
        let sushline =
            run_sushline_harness_with_inputrc_and_env_in_dir(&keys, &inputrc, &[], cwd.path());

        let bash_line = accepted_line(&bash);
        let sushline_line = accepted_line(&sushline);
        assert!(
            bash_line.is_some() && bash_line == sushline_line,
            "Bash and Sushline accepted different empty-suffix named-user paths"
        );
        assert_eq!(
            bell_count(&sushline),
            bell_count(&bash),
            "Bash and Sushline rang a different number of bells for empty-suffix named-user directory completion"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_complete_named_user_slash_paths_like_bash_5_3() {
    // Bash 5.3 PTY records 7db369e8309c4661960fad56e5f7df07,
    // 86f3726bac3d4f4987f31a98539dc1bb, and e9ff0308b9324d30a18111a07bee1b3b
    // cover only these four named-user slash-path forms and both option values.
    let Some((username, home)) = current_account_home() else {
        return;
    };
    let Ok(fixture) = tempfile::tempdir() else {
        return;
    };
    let Some(relative_path) = relative_path_between(&home, fixture.path()) else {
        return;
    };
    let Ok(relative_path) = relative_path.into_os_string().into_string() else {
        return;
    };
    let nested = fixture.path().join("nested");
    if fs::create_dir(&nested).is_err() || fs::write(nested.join("alpha"), "").is_err() {
        return;
    }
    let routed_fixture = home.join(&relative_path);
    let Ok(resolved_fixture) = fs::canonicalize(&routed_fixture) else {
        return;
    };
    let Ok(actual_fixture) = fs::canonicalize(fixture.path()) else {
        return;
    };
    if resolved_fixture != actual_fixture
        || fs::read_dir(&routed_fixture).is_err()
        || fs::read_dir(routed_fixture.join("nested"))
            .and_then(|entries| entries.collect::<Result<Vec<_>, _>>())
            .is_err()
    {
        return;
    }
    let Ok(expanded_prefix) = routed_fixture
        .join("nested/al")
        .into_os_string()
        .into_string()
    else {
        return;
    };
    let tilde_prefix = format!("~{username}/{relative_path}/nested/al");
    let Ok(cwd) = tempfile::tempdir() else {
        return;
    };

    let cases = [
        (
            "unquoted",
            tilde_prefix.clone(),
            format!("{tilde_prefix}pha "),
            format!("{expanded_prefix}pha "),
            0,
        ),
        (
            "single-quoted",
            format!("'{tilde_prefix}"),
            format!("'{expanded_prefix}pha' "),
            format!("'{expanded_prefix}pha' "),
            0,
        ),
        (
            "double-quoted",
            format!("\"{tilde_prefix}"),
            format!("\"{expanded_prefix}pha\" "),
            format!("\"{expanded_prefix}pha\" "),
            0,
        ),
        (
            "escaped",
            format!("\\{tilde_prefix}"),
            format!("\\{tilde_prefix}"),
            format!("\\{tilde_prefix}"),
            1,
        ),
    ];

    for expand_tilde in ["off", "on"] {
        let inputrc = format!(
            "\"\\C-o\": complete-filename\nset expand-tilde {expand_tilde}\nset mark-directories off\nset completion-query-items 999\nset page-completions off"
        );
        for (form, typed, expected_off, expected_on, expected_bells) in &cases {
            let expected = if *form == "escaped" || (*form == "unquoted" && expand_tilde == "off") {
                expected_off
            } else {
                expected_on
            };
            let mut keys = typed.as_bytes().to_vec();
            keys.extend_from_slice(b"\x0f\r");
            let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(
                &keys,
                &inputrc,
                &[],
                cwd.path(),
            );
            let sushline =
                run_sushline_harness_with_inputrc_and_env_in_dir(&keys, &inputrc, &[], cwd.path());

            for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
                let accepted = accepted_line(output);
                assert!(
                    accepted.as_deref() == Some(expected.as_str()),
                    "accepted-line mismatch for {form}, expand-tilde={expand_tilde}, implementation={implementation}, matched-tilde={}, matched-expanded={}",
                    accepted.as_deref() == Some(expected_off.as_str()),
                    accepted.as_deref() == Some(expected_on.as_str()),
                );
                assert!(
                    bell_count(output) == *expected_bells,
                    "bell-count mismatch for {form}, expand-tilde={expand_tilde}, implementation={implementation}"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_escape_literal_leading_tilde_filename() {
    // Bash 5.3 PTY runtime evidence for this isolated cwd/HOME fixture only:
    // a literal `~` filename is accepted escaped, without a bell, regardless
    // of expand-tilde. This is not source proof or a general tilde claim.
    let cwd = tempfile::tempdir().expect("temp cwd");
    fs::write(cwd.path().join("~"), "").expect("write literal tilde fixture");
    let home = tempfile::tempdir().expect("temp HOME");
    fs::write(home.path().join("Alpha"), "").expect("write HOME fixture");
    let home_path = home.path().to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];
    let keys = b"~\x0f\r";

    for expand_tilde in ["off", "on"] {
        let inputrc = format!(
            "\"\\C-o\": complete-filename\nset mark-directories off\nset expand-tilde {expand_tilde}"
        );
        let bash =
            run_bash_readline_with_inputrc_file_and_env_in_dir(keys, &inputrc, &env, cwd.path());
        let sushline =
            run_sushline_harness_with_inputrc_and_env_in_dir(keys, &inputrc, &env, cwd.path());

        for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
            assert_eq!(
                accepted_line(output),
                Some("\\~".to_string()),
                "expand-tilde={expand_tilde}, implementation={implementation}\n{output}"
            );
            assert_eq!(
                bell_count(output),
                0,
                "expand-tilde={expand_tilde}, implementation={implementation}\n{output}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_leave_bare_tilde_filename_completion_unchanged() {
    // Bash 5.3 PTY runtime evidence for this isolated HOME/cwd fixture only:
    // complete-filename leaves a bare `~` unchanged and rings once with either
    // expand-tilde setting. This does not establish named-user behavior.
    let cwd = tempfile::tempdir().expect("temp cwd");
    let home = tempfile::tempdir().expect("temp HOME");
    fs::write(home.path().join("Alpha"), "").expect("write HOME fixture");
    let home_path = home.path().to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];
    let keys = b"~\x0f\r";

    for expand_tilde in ["off", "on"] {
        let inputrc = format!(
            "\"\\C-o\": complete-filename\nset expand-tilde {expand_tilde}\nset mark-directories off"
        );
        let bash =
            run_bash_readline_with_inputrc_file_and_env_in_dir(keys, &inputrc, &env, cwd.path());
        let sushline =
            run_sushline_harness_with_inputrc_and_env_in_dir(keys, &inputrc, &env, cwd.path());

        for (output, implementation) in [(&bash, "bash"), (&sushline, "sushline")] {
            assert_eq!(
                accepted_line(output),
                Some("~".to_string()),
                "expand-tilde={expand_tilde}, implementation={implementation}\n{output}"
            );
            assert_eq!(
                bell_count(output),
                1,
                "expand-tilde={expand_tilde}, implementation={implementation}\n{output}"
            );
        }
    }
}

#[test]
fn filename_tilde_completion_respects_raw_quote_and_escape_context() {
    // Runtime-only Bash 5.3 evidence for this isolated HOME fixture and these
    // accepted lines; it does not establish other tilde forms or unset-HOME behavior.
    let home = tempfile::tempdir().expect("temp HOME");
    fs::write(home.path().join("Alpha"), "").expect("write HOME fixture");
    let home_path = home.path().to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    for (word, expand_tilde, expected) in [
        ("~/Al", "off", "~/Alpha ".to_string()),
        ("~/Al", "on", format!("{home_path}/Alpha ")),
        ("'~/Al", "off", format!("'{home_path}/Alpha' ")),
        ("\"~/Al", "off", format!("\"{home_path}/Alpha\" ")),
        ("\"~/Al", "on", format!("\"{home_path}/Alpha\" ")),
        ("\\~/Al", "off", "\\~/Al".to_string()),
        ("\\~/Al", "on", "\\~/Al".to_string()),
        ("\"\\~/Al", "off", "\"\\~/Al".to_string()),
        ("\"\\~/Al", "on", "\"\\~/Al".to_string()),
    ] {
        let inputrc = format!("set expand-tilde {expand_tilde}\nset mark-directories off");
        let keys = format!("{word}\t\r");
        let bash = run_bash_readline_with_inputrc_file_and_env(keys.as_bytes(), &inputrc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(keys.as_bytes(), &inputrc, &env);

        assert_eq!(
            accepted_line(&bash),
            Some(expected.clone()),
            "word={word:?} expand-tilde={expand_tilde}\n{bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some(expected.clone()),
            "word={word:?} expand-tilde={expand_tilde}\n{sushline}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bash_readline_and_sushline_complete_literal_escaped_tilde_in_double_quotes() {
    // Bash 5.3 PTY runtime evidence for this isolated cwd fixture and the two
    // expand-tilde settings only; it does not establish broader tilde behavior.
    let cwd = tempfile::tempdir().expect("temp cwd");
    let literal_tilde_dir_name = ['\\', '~'].iter().collect::<String>();
    let literal_tilde_dir = cwd.path().join(literal_tilde_dir_name);
    fs::create_dir(&literal_tilde_dir).expect("create literal tilde directory");
    fs::write(literal_tilde_dir.join("Alpha"), "").expect("write fixture");
    let keys = b"\"\\\\~/Al\t\r";
    let expected = "\"\\\\~/Alpha\" ".to_string();

    for expand_tilde in ["off", "on"] {
        let inputrc = format!("set expand-tilde {expand_tilde}");
        let bash =
            run_bash_readline_with_inputrc_file_and_env_in_dir(keys, &inputrc, &[], cwd.path());
        let sushline =
            run_sushline_harness_with_inputrc_and_env_in_dir(keys, &inputrc, &[], cwd.path());

        assert_eq!(
            accepted_line(&bash),
            Some(expected.clone()),
            "expand-tilde={expand_tilde}\n{bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some(expected.clone()),
            "expand-tilde={expand_tilde}\n{sushline}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "expand-tilde={expand_tilde}\nbash={bash}\nsushline={sushline}"
        );
    }
}
