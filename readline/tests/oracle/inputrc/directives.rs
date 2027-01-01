use super::*;

#[test]
fn bash_readline_and_sushline_report_unknown_inputrc_directives_and_continue() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(
        &path,
        r#""\C-o": "Q"
$unknown-directive
"\C-o": beginning-of-line
"#,
    )
    .expect("write inputrc");
    let keys = b"abc\x0fX\r";
    let bash = run_bash_readline_with_inputrc_path(keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(keys, &path);

    let diagnostic = format!(
        "readline: {}: line 2: unknown-directive: unknown parser directive",
        path.display()
    );
    assert!(bash.contains(&diagnostic), "{bash}");
    assert!(sushline.contains(&diagnostic), "{sushline}");
    assert_eq!(accepted_line(&bash).as_deref(), Some("Xabc"), "{bash}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("Xabc"),
        "{sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_write_inputrc_diagnostics_to_standard_error() {
    // Isolate diagnostic records from stderr's interactive redisplay, compare
    // them verbatim, and verify the following binding still applies.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    let bash_stderr = dir.path().join("bash-stderr");
    let sushline_stderr = dir.path().join("sushline-stderr");
    let keys = b"abc\x0fX\r";

    for line_ending in ["\n", "\r\n"] {
        fs::write(
            &path,
            format!("set bell-style visible{line_ending}\"\\C-o\": beginning-of-line\n"),
        )
        .expect("write inputrc");

        let mut bash = CommandBuilder::new("sh");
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
        let bash_stderr_bytes = fs::read(&bash_stderr).expect("read Bash stderr");
        let bash_diagnostics = inputrc_diagnostic_bytes(&bash_stderr_bytes, &path);

        let mut sushline = CommandBuilder::new("sh");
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
        let sushline_stderr_bytes = fs::read(&sushline_stderr).expect("read Sushline stderr");
        let sushline_diagnostics = inputrc_diagnostic_bytes(&sushline_stderr_bytes, &path);

        let expected_diagnostics = if line_ending == "\n" {
            Vec::new()
        } else {
            vec![
                format!(
                    "readline: {}: line 1: bell-style: could not set value to `visible\r'\n",
                    path.display()
                )
                .into_bytes(),
            ]
        };
        assert_eq!(bash_diagnostics, expected_diagnostics, "Bash diagnostics");
        assert_eq!(
            sushline_diagnostics, expected_diagnostics,
            "Sushline diagnostics"
        );
        assert_eq!(
            accepted_line(&bash_output).as_deref(),
            Some("Xabc"),
            "{bash_output}"
        );
        assert_eq!(
            accepted_line(&sushline_output).as_deref(),
            Some("Xabc"),
            "{sushline_output}"
        );
        assert!(
            !bash_output.contains("readline:"),
            "bash output: {bash_output}"
        );
        assert!(
            !sushline_output.contains("readline:"),
            "sushline output: {sushline_output}"
        );
    }
}

#[test]
fn bash_dies_with_a_segmentation_fault_on_a_cyclic_inputrc_include() {
    // In an interactive terminal GNU's shell dies before the first prompt
    // when the inputrc includes itself, while Sushline fails the inputrc
    // load with the depth-limit error.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, format!("$include {}\n", path.display())).expect("write inputrc");
    let size = pty_size(24, 80);

    // The shell reports the signal death of its child as 128 + SIGSEGV, so
    // the trailing exit keeps the shell from replacing itself with the child.
    // Disable core dumps before launching the intentionally crashing child.
    let mut bash = CommandBuilder::new("bash");
    isolate_startup_inputrc(&mut bash);
    bash.args([
        "-c",
        &format!(
            "ulimit -c 0 || exit; bash --noprofile --norc -i -c {}; exit $?",
            // The prompt is split so that the shell's report of the command
            // line does not contain the marker the case looks for.
            shell_single_quote("IFS= read -r -e -p \"SUSHLINE\"\"_READY>\" line")
        ),
    ]);
    bash.env("INPUTRC", path.to_string_lossy().as_ref());
    let (output, status) = run_pty_until_exit(bash, size);
    assert!(
        !output.contains(READY_PROMPT),
        "GNU must not reach the prompt: {output}"
    );
    assert_eq!(
        status.as_ref().map(|status| status.exit_code()),
        Some(139),
        "GNU must die from SIGSEGV: {status:?}"
    );

    let mut sushline = sushline_harness_command();
    sushline.env("SUSHLINE_INPUTRC_FILE", path.to_string_lossy().as_ref());
    sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline.env("SUSHLINE_HISTORY", "");
    let (output, status) = run_pty_until_exit(sushline, size);
    assert!(
        !output.contains(READY_PROMPT),
        "Sushline must not reach the prompt: {output}"
    );
    assert!(
        output.contains("inputrc include depth exceeded"),
        "Sushline must report the depth limit: {output}"
    );
    assert_eq!(
        status.as_ref().map(|status| status.exit_code()),
        Some(1),
        "Sushline must fail the load: {status:?}"
    );
}

#[test]
fn bash_readline_and_sushline_load_same_absolute_inputrc_include() {
    let dir = tempfile::tempdir().expect("tempdir");
    let main = dir.path().join("inputrc");
    let included = dir.path().join("included.inputrc");
    fs::write(&included, "\"\\C-o\": beginning-of-line\n").expect("write included inputrc");
    fs::write(&main, format!("$include {}\n", included.display())).expect("write main inputrc");
    let keys = b"abc\x0fX\r";

    let bash = run_bash_readline_with_inputrc_path(keys, &main);
    let sushline = run_sushline_harness_with_inputrc_path(keys, &main);

    assert_eq!(accepted_line(&bash), Some("Xabc".to_string()), "{bash}");
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabc".to_string()),
        "{sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_match_inputrc_include_path_rules() {
    let cwd = tempfile::tempdir().expect("cwd");
    let home = tempfile::tempdir().expect("home");
    let included = "\"\\C-o\": beginning-of-line\n";
    let filenames = [
        "relative.inputrc",
        "relative file.inputrc",
        "repeated  spaces.inputrc",
        "internal\ttab.inputrc",
        "trailing.inputrc ",
        "trailing.inputrc\t",
        "\"quoted.inputrc\"",
        "'quoted.inputrc'",
    ];
    for filename in filenames {
        fs::write(cwd.path().join(filename), included).expect("write CWD include");
    }
    fs::write(home.path().join("home.inputrc"), included).expect("write HOME include");
    let home_path = home.path().to_str().expect("HOME path is UTF-8");
    let keys = b"abc\x0fX\r";

    let check = |label: &str, directive: &str, env: &[(&str, &str)], expected: &str| {
        // A sentinel binding proves whether the include replaced the binding.
        let inputrc = format!("\"\\C-o\": \"Q\"\n{directive}\n");
        let bash =
            run_bash_readline_with_inputrc_file_and_env_in_dir(keys, &inputrc, env, cwd.path());
        let sushline =
            run_sushline_harness_with_inputrc_and_env_in_dir(keys, &inputrc, env, cwd.path());
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "{label}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "{label}: {sushline}"
        );
    };

    // GNU keeps the entire filename remainder: repeated whitespace, quotes
    // and trailing whitespace load only when those exact filename bytes exist.
    for filename in filenames {
        check(filename, &format!("$include {filename}"), &[], "Xabc");
    }
    for directive in [
        "$include ./relative.inputrc",
        " \t$include relative.inputrc",
        "$include \t  relative.inputrc",
    ] {
        check(directive, directive, &[], "Xabc");
    }
    for directive in [
        "$include \"relative.inputrc\"",
        "$include \"relative file.inputrc\"",
        "$include 'relative.inputrc'",
        "$include relative.inputrc ",
        "$include relative.inputrc\t",
    ] {
        check(directive, directive, &[], "abcQX");
    }
    check(
        "HOME tilde include",
        "$include ~/home.inputrc",
        &[("HOME", home_path)],
        "Xabc",
    );
    check(
        "literal environment-variable include",
        "$include $HOME/home.inputrc",
        &[("HOME", home_path)],
        "abcQX",
    );
    check(
        "literal non-HOME environment-variable include",
        "$include $SUSHLINE_TEST_INCLUDE_DIR/home.inputrc",
        &[("SUSHLINE_TEST_INCLUDE_DIR", home_path)],
        "abcQX",
    );
    check(
        "missing include preserves prior binding",
        "$include missing.inputrc",
        &[],
        "abcQX",
    );
}

#[test]
fn bash_readline_and_sushline_keep_crlf_include_path_cr() {
    // Only these exact bytes were measured on Bash 5.3 / Readline 8.3.
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let base = dir.path().join("included.inputrc");
    fs::write(
        dir.path().join("included.inputrc\r"),
        "\"\\C-o\": \"CHILD\"\n",
    )
    .expect("write CR-named include");
    let keys = b"abc\x0f\r";
    for (ending, expected) in [("\r\n", "abcCHILD"), ("\n", "abc")] {
        let inputrc = format!("$include {}{ending}", base.display());
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "ending {ending:?}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "ending {ending:?}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_skip_crlf_include_plain_filename() {
    // Only these exact bytes were measured on Bash 5.3 / Readline 8.3.
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let base = dir.path().join("included.inputrc");
    fs::write(&base, "\"\\C-o\": \"CHILD\"\n").expect("write include");
    let keys = b"abc\x0f\r";
    for (ending, expected) in [("\r\n", "abc"), ("\n", "abcCHILD")] {
        let inputrc = format!("$include {}{ending}", base.display());
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "ending {ending:?}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "ending {ending:?}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_continue_after_missing_inputrc_include() {
    let cwd = tempfile::tempdir().expect("cwd");
    let inputrc = "\"\\C-o\": \"Q\"\n$include missing.inputrc\n\"\\C-o\": beginning-of-line\n";
    let keys = b"abc\x0fX\r";
    let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(keys, inputrc, &[], cwd.path());
    let sushline = run_sushline_harness_with_inputrc_and_env_in_dir(keys, inputrc, &[], cwd.path());

    assert_eq!(accepted_line(&bash).as_deref(), Some("Xabc"));
    assert_eq!(accepted_line(&sushline).as_deref(), Some("Xabc"));
}

#[test]
fn bash_readline_and_sushline_skip_unknown_named_user_include() {
    let cwd = tempfile::tempdir().expect("cwd");
    let inputrc = "\"\\C-o\": \"Q\"\n$include ~no-such-inputrc-user-xyz/missing.inputrc\n\"\\C-o\": beginning-of-line\n";
    let keys = b"abc\x0fX\r";
    let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(keys, inputrc, &[], cwd.path());
    let sushline = run_sushline_harness_with_inputrc_and_env_in_dir(keys, inputrc, &[], cwd.path());

    assert_eq!(accepted_line(&bash).as_deref(), Some("Xabc"));
    assert_eq!(accepted_line(&sushline).as_deref(), Some("Xabc"));
}

#[test]
fn bash_readline_and_sushline_expand_current_home_named_user_when_traversable() {
    use std::path::Path;

    let Some(home) = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .and_then(|path| fs::canonicalize(path).ok())
    else {
        eprintln!("skip named-user inputrc oracle: HOME is unavailable");
        return;
    };
    let Some((username, passwd_home)) = fs::read_to_string("/etc/passwd").ok().and_then(|passwd| {
        passwd.lines().find_map(|line| {
            let fields = line.split(':').collect::<Vec<_>>();
            let username = *fields.first()?;
            let account_home = *fields.get(5)?;
            let safe_username = !username.is_empty()
                && username
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte));
            let account_home = Path::new(account_home).canonicalize().ok()?;
            (safe_username && account_home == home).then(|| (username.to_string(), account_home))
        })
    }) else {
        eprintln!("skip named-user inputrc oracle: HOME has no matching local passwd entry");
        return;
    };

    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(
        dir.path().join("named-user.inputrc"),
        "\"\\C-o\": beginning-of-line\n",
    )
    .expect("write included inputrc");
    let target = fs::canonicalize(dir.path()).expect("canonicalize tempdir");
    let target = target
        .strip_prefix("/")
        .expect("tempdir has an absolute path");
    let relative = format!(
        "{}{}/named-user.inputrc",
        "../".repeat(passwd_home.components().count()),
        target.display()
    );
    if fs::metadata(passwd_home.join(&relative)).is_err() {
        eprintln!("skip named-user inputrc oracle: passwd home cannot reach the fixture");
        return;
    }
    let inputrc = format!("\"\\C-o\": \"Q\"\n$include ~{username}/{relative}\n");
    let fake_home = dir.path().join("empty-home");
    fs::create_dir(&fake_home).expect("create empty HOME");
    let Some(fake_home) = fake_home.to_str() else {
        eprintln!("skip named-user inputrc oracle: temporary HOME is not UTF-8");
        return;
    };
    let env = [("HOME", fake_home)];
    let keys = b"abc\x0fX\r";
    let bash = run_bash_readline_with_inputrc_file_and_env_in_dir(keys, &inputrc, &env, dir.path());
    let sushline =
        run_sushline_harness_with_inputrc_and_env_in_dir(keys, &inputrc, &env, dir.path());

    assert_eq!(accepted_line(&bash).as_deref(), Some("Xabc"));
    assert_eq!(accepted_line(&sushline).as_deref(), Some("Xabc"));
}

#[test]
fn bash_and_sushline_accept_nested_inputrc_depth_17() {
    let dir = tempfile::tempdir().expect("tempdir");
    let chain = (0..17)
        .map(|depth| dir.path().join(format!("chain-{depth}.inputrc")))
        .collect::<Vec<_>>();
    for depth in (0..chain.len()).rev() {
        let contents = if let Some(child) = chain.get(depth + 1) {
            format!("$include {}\n", child.display())
        } else {
            "\"\\C-o\": beginning-of-line\n".to_string()
        };
        fs::write(&chain[depth], contents).expect("write include chain");
    }
    let keys = b"abc\x0fX\r";
    let main_at_depth_16 = dir.path().join("main-depth-16.inputrc");
    fs::write(
        &main_at_depth_16,
        format!("\"\\C-o\": \"Q\"\n$include {}\n", chain[1].display()),
    )
    .expect("write depth-16 main inputrc");
    let bash_16 = run_bash_readline_with_inputrc_path(keys, &main_at_depth_16);
    let sushline_16 = run_sushline_harness_with_inputrc_path(keys, &main_at_depth_16);
    assert_eq!(accepted_line(&bash_16).as_deref(), Some("Xabc"));
    assert_eq!(accepted_line(&sushline_16).as_deref(), Some("Xabc"));

    let main_at_depth_17 = dir.path().join("main-depth-17.inputrc");
    fs::write(
        &main_at_depth_17,
        format!("\"\\C-o\": \"Q\"\n$include {}\n", chain[0].display()),
    )
    .expect("write depth-17 main inputrc");
    let bash_17 = run_bash_readline_with_inputrc_path(keys, &main_at_depth_17);
    assert_eq!(accepted_line(&bash_17).as_deref(), Some("Xabc"));

    let sushline_17 = run_sushline_harness_with_inputrc_path(keys, &main_at_depth_17);
    assert_eq!(accepted_line(&sushline_17).as_deref(), Some("Xabc"));
}

#[test]
fn bash_readline_and_sushline_match_uppercase_inputrc_directives() {
    let dir = tempfile::tempdir().expect("include directory");
    let include = dir.path().join("included.inputrc");
    fs::write(&include, "\"\\C-o\": beginning-of-line\n").expect("write include");
    let inputrc = format!(
        r#"
"\C-o": "Q"
$INCLUDE {}
$IF term=xterm-256color
"\C-p": backward-char
$ELSE
"\C-p": beginning-of-line
$ENDIF
"\C-n": beginning-of-line
"#,
        include.display()
    );
    // The true IF branch reaches `$ENDIF` from an inactive ELSE branch: the
    // sentinel after `$ENDIF` is bound only when the uppercase directive pops
    // the conditional, so an exact-lowercase-only `$endif` would be visible.
    for (keys, expected) in [
        (b"abc\x0fX\r".as_slice(), "Xabc"),
        (b"abc\x10X\r".as_slice(), "abXc"),
        (b"abc\x0eX\r".as_slice(), "Xabc"),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
        assert_eq!(accepted_line(&bash).as_deref(), Some(expected), "{bash}");
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "{sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_apply_same_term_condition_inputrc_branch() {
    let keys = b"abc\x0fX\r";
    let inputrc = r#"
$if term=xterm-256color
"\C-o": beginning-of-line
$else
"\C-o": end-of-line
$endif
"#;
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_eq!(accepted_line(&bash), Some("Xabc".to_string()), "{bash}");
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabc".to_string()),
        "{sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_match_legacy_term_condition_matrix() {
    // The oracle helpers run the child with TERM=xterm-256color. These are
    // the measured legacy `term=` outcomes under that exact terminal, not a
    // general terminal-name matching rule.
    for (condition, matched) in [
        ("term=xterm", true),
        ("term=xterm-256", false),
        ("term=xterm-256color", true),
        ("term=XTerm", true),
        ("term=xterm-256colo", false),
        ("term=", false),
        ("term=xterm-256color-extra", false),
        ("term=dumb", false),
    ] {
        let inputrc = format!(
            "$IF {condition}\n\"\\C-o\": beginning-of-line\n$ELSE\n\"\\C-o\": end-of-line\n$ENDIF\n"
        );
        let expected = if matched { "Xabc" } else { "abcX" };
        let bash = run_bash_readline_with_inputrc_file(b"abc\x0fX\r", &inputrc);
        let sushline = run_sushline_harness_with_inputrc(b"abc\x0fX\r", &inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected),
            "{condition}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected),
            "{condition}: {sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_match_crlf_conditional_directive_placements() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    // Only the five line-ending placements below were measured with this
    // conditional shape; this is not a general CRLF inputrc rule.
    for (case, if_end, else_end, endif_end, diagnostics, ctrl_o_line, ctrl_t_line) in [
        ("all-lf", "\n", "\n", "\n", &[] as &[&str], "Xabc", "abcZX"),
        (
            "if-cr",
            "\r\n",
            "\n",
            "\n",
            &["trailing garbage on line"],
            "abcX",
            "abcZX",
        ),
        (
            "else-cr",
            "\n",
            "\r\n",
            "\n",
            &["line 3: else\r: unknown parser directive"],
            "abcX",
            "abcZX",
        ),
        (
            "endif-cr",
            "\n",
            "\n",
            "\r\n",
            &["line 5: endif\r: unknown parser directive"],
            "Xabc",
            "acbX",
        ),
        (
            "all-cr",
            "\r\n",
            "\r\n",
            "\r\n",
            &[
                "trailing garbage on line",
                "line 3: else\r: unknown parser directive",
                "line 5: endif\r: unknown parser directive",
            ],
            "abc",
            "acbX",
        ),
    ] {
        let inputrc = format!(
            "$if version >= 8.0{if_end}\"\\C-o\": beginning-of-line\n$else{else_end}\"\\C-o\": end-of-line\n$endif{endif_end}\"\\C-t\": \"Z\"\n"
        );
        let garbage_count = diagnostics
            .iter()
            .filter(|text| text.contains("trailing garbage on line"))
            .count();
        let unknown_count = diagnostics
            .iter()
            .filter(|text| text.contains("unknown parser directive"))
            .count();
        for (keys, expected) in [
            (b"abc\x0fX\r".as_slice(), ctrl_o_line),
            (b"abc\x14X\r".as_slice(), ctrl_t_line),
        ] {
            let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
            let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
            assert_eq!(
                accepted_line(&bash).as_deref(),
                Some(expected),
                "{case} bash: {bash}"
            );
            assert_eq!(
                accepted_line(&sushline).as_deref(),
                Some(expected),
                "{case} sushline: {sushline}"
            );
            for output in [&bash, &sushline] {
                for text in diagnostics {
                    assert!(output.contains(text), "{case}: {output}");
                }
                assert_eq!(
                    output.matches("trailing garbage on line").count(),
                    garbage_count,
                    "{case}: {output}"
                );
                assert_eq!(
                    output.matches("unknown parser directive").count(),
                    unknown_count,
                    "{case}: {output}"
                );
            }
        }
    }
}

#[test]
fn bash_readline_and_sushline_continue_after_unknown_endif_cr() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    // Only the two shapes below were measured on Bash 5.3 / Readline 8.3.
    for (inputrc, line) in [
        ("$endif\r\n\"\\C-o\": backward-char\n", 1),
        (
            "$if version >= 8.0\n\"\\C-o\": beginning-of-line\n$endif\r\n\"\\C-o\": backward-char\n",
            3,
        ),
    ] {
        let keys = b"abc\x0fX\r";
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        let diagnostic = format!("line {line}: endif\r: unknown parser directive");
        for output in [&bash, &sushline] {
            assert!(output.contains(&diagnostic), "{inputrc:?}: {output}");
            assert_eq!(
                output.matches("unknown parser directive").count(),
                1,
                "{inputrc:?}: {output}"
            );
            assert_eq!(
                accepted_line(output).as_deref(),
                Some("abXc"),
                "{inputrc:?}: {output}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_report_unmatched_bare_directives_and_continue() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    let keys = b"abc\x0f\r";
    for (case, inputrc, message) in [
        (
            "endif",
            "$endif\n\"\\C-o\": \"X\"\n",
            "$endif without matching $if",
        ),
        (
            "else",
            "$else\n\"\\C-o\": \"X\"\n",
            "$else found without matching $if",
        ),
    ] {
        fs::write(&path, inputrc).expect("write inputrc");
        let bash = run_bash_readline_with_inputrc_path(keys, &path);
        let sushline = run_sushline_harness_with_inputrc_path(keys, &path);
        let diagnostic = format!("readline: {}: line 1: {message}", path.display());
        for output in [&bash, &sushline] {
            assert!(output.contains(READY_PROMPT), "{case}: {output}");
            assert!(output.contains(&diagnostic), "{case}: {output}");
            assert_eq!(output.matches("readline:").count(), 1, "{case}: {output}");
            assert_eq!(
                accepted_line(output).as_deref(),
                Some("abcX"),
                "{case}: {output}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_share_inputrc_conditionals_across_includes() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let child = dir.path().join("child.inputrc");
    let parent = dir.path().join("inputrc");
    let keys = b"abc\x0f\r";

    // The child's unclosed `$if` stays on the shared stack; the parent's
    // `$endif` closes it rather than reporting an unmatched directive.
    fs::write(&child, "$if mode=emacs\n\"\\C-o\": \"C\"\n").expect("write child");
    fs::write(&parent, format!("$include {}\n$endif\n", child.display())).expect("write parent");
    let bash = run_bash_readline_with_inputrc_path(keys, &parent);
    let sushline = run_sushline_harness_with_inputrc_path(keys, &parent);
    for output in [&bash, &sushline] {
        assert!(output.contains(READY_PROMPT), "{output}");
        assert!(!output.contains("readline:"), "{output}");
        assert_eq!(accepted_line(output).as_deref(), Some("abcC"), "{output}");
    }

    // The child's orphan `$else` flips the parent's open frame, so the
    // child's binding is skipped and the parent's earlier binding remains.
    fs::write(&child, "$else\n\"\\C-o\": \"C\"\n").expect("write child");
    fs::write(
        &parent,
        format!(
            "$if mode=emacs\n\"\\C-o\": \"A\"\n$include {}\n$endif\n",
            child.display()
        ),
    )
    .expect("write parent");
    let bash = run_bash_readline_with_inputrc_path(keys, &parent);
    let sushline = run_sushline_harness_with_inputrc_path(keys, &parent);
    for output in [&bash, &sushline] {
        assert!(output.contains(READY_PROMPT), "{output}");
        assert!(!output.contains("readline:"), "{output}");
        assert_eq!(accepted_line(output).as_deref(), Some("abcA"), "{output}");
    }
}

#[test]
fn bash_readline_and_sushline_recover_from_open_inputrc_conditional_at_eof() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    for (inputrc, keys, expected) in [
        (
            "$if mode=emacs\n\"\\C-o\": \"X\"\n$endif\n",
            &b"abc\x0f\r"[..],
            "abcX",
        ),
        (
            "$if mode=emacs\n\"\\C-o\": backward-char\r\n$endif\n",
            &b"abc\x0fX\r"[..],
            "abcX",
        ),
        (
            "$if mode=emacs\n\"\\C-o\": \"X\"\n",
            &b"abc\x0f\r"[..],
            "abcX",
        ),
    ] {
        fs::write(&path, inputrc).expect("write inputrc");
        let bash = run_bash_readline_with_inputrc_path(keys, &path);
        let sushline = run_sushline_harness_with_inputrc_path(keys, &path);
        for output in [&bash, &sushline] {
            assert!(output.contains(READY_PROMPT), "{inputrc:?}: {output}");
            assert!(!output.contains("readline:"), "{inputrc:?}: {output}");
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{inputrc:?}: {output}"
            );
        }
    }

    let child = dir.path().join("child.inputrc");
    fs::write(&child, "$if mode=emacs\n\"\\C-o\": \"C\"\n").expect("write child");
    fs::write(&path, format!("$include {}\n", child.display())).expect("write parent");
    let keys = b"abc\x0f\r";
    let bash = run_bash_readline_with_inputrc_path(keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(keys, &path);
    for output in [&bash, &sushline] {
        assert!(output.contains(READY_PROMPT), "{output}");
        assert!(!output.contains("readline:"), "{output}");
        assert_eq!(accepted_line(output).as_deref(), Some("abcC"), "{output}");
    }
}

#[test]
fn bash_readline_and_sushline_apply_same_version_mode_and_variable_conditions() {
    let inputrc = r#"
$if version >= 8.0
"\C-o": beginning-of-line
$else
"\C-o": end-of-line
$endif
$if mode=emacs
"\C-p": end-of-line
$endif
set completion-ignore-case on
$if completion-ignore-case=on
"\C-n": beginning-of-line
$endif
"#;
    for keys in [
        b"abc\x0fX\r".as_slice(),
        b"abc\x01\x10X\r".as_slice(),
        b"abc\x0eX\r".as_slice(),
    ] {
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
fn bash_readline_and_sushline_apply_same_nested_inputrc_conditions() {
    let inputrc = r#"
$if term=not-xterm
$include definitely-not-present.inputrc
"\C-o": end-of-line
$else
  $if version >= 8.0
  "\C-o": beginning-of-line
  $else
  "\C-o": end-of-line
  $endif
$endif
"#;
    let keys = b"abc\x0fX\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert!(!bash.contains("unknown parser directive"), "{bash}");
    assert!(!sushline.contains("unknown parser directive"), "{sushline}");
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
}

#[test]
fn bash_and_sushline_respect_raw_inputrc_key_conditionals() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    let mut inputrc = b"set convert-meta off\nset input-meta on\nset meta-flag off\n".to_vec();
    inputrc.extend_from_slice(b"$if version < 0.0\n\"");
    inputrc.push(0xff);
    inputrc.extend_from_slice(b"\": beginning-of-line\n\"\\377\": beginning-of-line\n$else\n\"");
    inputrc.push(0xfe);
    inputrc.extend_from_slice(b"\": end-of-line\n$endif\n");
    fs::write(&path, inputrc).expect("write conditional inputrc");

    let inactive_keys = [0xff, b'X', b'\r'];
    let bash = run_bash_readline_with_inputrc_path(&inactive_keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(&inactive_keys, &path);
    assert_eq!(accepted_line(&bash).as_deref(), Some("\u{fffd}X"), "{bash}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("\u{fffd}X"),
        "{sushline}"
    );

    let active_else_keys = [b"abc".as_slice(), &[0xfe, b'X', b'\r']].concat();
    let bash = run_bash_readline_with_inputrc_path(&active_else_keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(&active_else_keys, &path);
    assert_eq!(accepted_line(&bash).as_deref(), Some("abcX"), "{bash}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("abcX"),
        "{sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_use_legacy_mode_and_term_condition_syntax() {
    // One PTY pair, with TERM preserved explicitly instead of the usual
    // xterm-256color override. Distinct C-x a/b leaves avoid default bindings.
    let cases = [
        ("term=xterm", true),
        ("term=xterm-256-color", true),
        ("TERM=xterm", true),
        ("mode=emacs", true),
        ("mode=EMACS", true),
        ("term=xterm-256", false),
        ("term==xterm", false),
        ("term!=vt100", false),
        ("term = xterm", false),
        ("mode==emacs", false),
        ("mode!=vi", false),
        ("mode = emacs", false),
    ];
    let mut inputrc = String::from("set editing-mode emacs\n");
    let mut keys = Vec::new();
    let mut expected = String::new();
    for (index, (condition, matched)) in cases.iter().enumerate() {
        let prefix = if *matched { b'a' } else { b'b' };
        let leaf = b'a' + index as u8;
        let sequence = format!("\\C-x{}{}", char::from(prefix), char::from(leaf));
        inputrc.push_str(&format!(
            "$if {condition}\n\"{sequence}\": \"{index}T\"\n$else\n\"{sequence}\": \"{index}F\"\n$endif\n",
        ));
        keys.extend_from_slice(&[0x18, prefix, leaf]);
        expected.push_str(&format!("{index}{}", if *matched { 'T' } else { 'F' }));
    }
    keys.push(b'\r');
    let bash = run_bash_readline_with_term(&keys, &inputrc, Some("xterm-256-color"));
    let sushline = run_sushline_harness_with_term(&keys, &inputrc, Some("xterm-256-color"));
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
}

#[test]
fn bash_readline_and_sushline_meta_alias_conditions_observe_the_last_write() {
    // Four measured ordered writes in one PTY pair; each C-x a leaf records
    // the condition immediately after that write, before the next setting.
    let cases = [
        ("input-meta", "on", "meta-flag", "off"),
        ("input-meta", "off", "meta-flag", "on"),
        ("meta-flag", "on", "input-meta", "off"),
        ("meta-flag", "off", "input-meta", "on"),
    ];
    let mut inputrc = String::from("set editing-mode emacs\n");
    let mut keys = Vec::new();
    for (index, (first, initial, second, last)) in cases.iter().enumerate() {
        let leaf = char::from(b'a' + index as u8);
        inputrc.push_str(&format!(
            "set {first} {initial}\nset {second} {last}\n\
             $if {first} = {last}\n\"\\C-xa{leaf}\": \"{index}T\"\n\
             $else\n\"\\C-xa{leaf}\": \"{index}F\"\n$endif\n"
        ));
        keys.extend_from_slice(&[0x18, b'a', leaf as u8]);
    }
    keys.push(b'\r');
    let bash = run_bash_readline_with_inputrc_file(&keys, &inputrc);
    let sushline = run_sushline_harness_with_inputrc(&keys, &inputrc);
    assert_eq!(accepted_line(&bash).as_deref(), Some("0T1T2T3T"), "{bash}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("0T1T2T3T"),
        "{sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_report_if_condition_diagnostics_and_branch_state() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    // Each condition uses `$if {cond}` to gate `show-all-if-ambiguous on`;
    // `completion-query-items 4242` after `$endif` always applies. Diagnostics
    // are observed through the read-prompt helpers; branch state is observed
    // through `bind -v` for Bash and the reusable variable listing for
    // Sushline.
    for (condition, expected_on, expected_diag) in [
        (
            "completion-ignore-case > off",
            false,
            Some("equality comparison operator expected, found `> off'"),
        ),
        (
            "completion-ignore-case > off ",
            false,
            Some("equality comparison operator expected, found `> off'"),
        ),
        (
            "completion-ignore-case",
            false,
            Some("equality comparison operator expected, found `end-of-line'"),
        ),
        (
            "completion-ignore-case !=",
            false,
            Some("argument expected, found `'"),
        ),
        ("completion-ignore-case =off", true, None),
        ("nosuchvar > x", false, None),
        (
            "version",
            false,
            Some("comparison operator expected, found `end-of-line'"),
        ),
        (
            "version ! 8.0",
            false,
            Some("comparison operator expected, found `! 8.0'"),
        ),
        (
            "version > abc",
            false,
            Some("numeric argument expected, found `abc'"),
        ),
        (
            "version > 8.x",
            false,
            Some("numeric argument expected, found `8.x'"),
        ),
        (
            "version > 8.0 junk",
            false,
            Some("trailing garbage on line: ` junk'"),
        ),
        (
            "version > 8.0.1",
            false,
            Some("trailing garbage on line: `.1'"),
        ),
        ("version > 8.", true, None),
        ("version>=8.0", true, None),
    ] {
        let inputrc = format!(
            "$if {condition}\nset show-all-if-ambiguous on\n$endif\nset completion-query-items 4242\n"
        );
        let bash = run_bash_readline_with_inputrc_file(b"abc\r", &inputrc);
        let sushline = run_sushline_harness_with_inputrc(b"abc\r", &inputrc);
        if condition == "completion-ignore-case > off " {
            let gnu_diag = "equality comparison operator expected, found `> off '";
            assert!(
                bash.contains(gnu_diag),
                "{condition:?}: bash output missing trailing-space diagnostic: {bash}"
            );
            assert!(
                sushline.contains("equality comparison operator expected, found `> off'"),
                "{condition:?}: sushline output: {sushline}"
            );
            let bash_lines: Vec<String> = bash
                .lines()
                .filter(|line| line.contains("equality comparison operator expected"))
                .map(str::to_string)
                .collect();
            let sushline_lines: Vec<String> = sushline
                .lines()
                .filter(|line| line.contains("equality comparison operator expected"))
                .map(str::to_string)
                .collect();
            if bash_lines != sushline_lines {
                eprintln!(
                    "GNU-vs-spec trailing-space diagnostic: bash={bash_lines:?} sushline={sushline_lines:?}"
                );
            }
        } else if let Some(diag) = expected_diag {
            for output in [&bash, &sushline] {
                assert!(
                    output.contains(diag),
                    "{condition:?}: missing `{diag}` in {output}"
                );
            }
        } else {
            for output in [&bash, &sushline] {
                assert!(
                    !output.contains("readline:"),
                    "{condition:?}: unexpected diagnostic in {output}"
                );
            }
        }
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some("abc"),
            "{condition:?}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some("abc"),
            "{condition:?}: {sushline}"
        );
        let expected_show = if expected_on {
            "set show-all-if-ambiguous on"
        } else {
            "set show-all-if-ambiguous off"
        };
        {
            use readline::{BindQuery, Config, Editor, History, Terminal};
            let mut line = Editor::new(Config::default(), Terminal::default(), History::new());
            line.load_inputrc_str(&inputrc)
                .expect("sushline inputrc applies");
            let printed = line.bind_api().print(BindQuery::PrintVariablesReusable);
            assert!(
                printed.lines().any(|line| line == expected_show),
                "{condition:?}: missing `{expected_show}` in {printed:?}"
            );
            assert!(
                printed
                    .lines()
                    .any(|line| line == "set completion-query-items 4242"),
                "{condition:?}: missing completion-query-items in {printed:?}"
            );
        }
        {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("inputrc");
            fs::write(&path, &inputrc).expect("write inputrc");
            let mut command = CommandBuilder::new("bash");
            command.args(["--noprofile", "--norc", "-i"]);
            command.env("PS1", "READY>");
            command.env("PROMPT_COMMAND", "");
            command.env("HOME", dir.path().to_string_lossy().as_ref());
            command.env("INPUTRC", path.to_string_lossy().as_ref());
            command.env("LC_ALL", "C.UTF-8");
            let script = "bind -v; printf 'IF_DIAG_DONE:%s\\n' ok\r";
            let output = run_pty_steps_with_size_until(
                command,
                &[("READY>", script.as_bytes())],
                pty_size(24, 80),
                "IF_DIAG_DONE:ok",
            );
            assert!(
                output.lines().any(|line| line == expected_show),
                "{condition:?}: missing `{expected_show}` in bash bind -v: {output:?}"
            );
            assert!(
                output
                    .lines()
                    .any(|line| line == "set completion-query-items 4242"),
                "{condition:?}: missing completion-query-items in bash bind -v: {output:?}"
            );
        }
    }
}
