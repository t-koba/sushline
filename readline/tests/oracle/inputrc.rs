//! Inputrc compatibility cases for variables, bindings, conditionals, includes,
//! raw key bytes, and macro expansion. Bash 5.3 PTY observations are
//! fixture-specific; this module contains the cases and `COMPATIBILITY.md`
//! summarizes the tested surface and evidence limits.

use super::pty::*;
use portable_pty::{CommandBuilder, PtySize};
use std::fs;
use std::io::Write;
use std::path::Path;

#[test]
fn bash_bind_x_rebinds_the_active_read_keymap() {
    use super::host::require_oracle_host;

    require_oracle_host();
    let setup = r#"__sushline_reconfigure() { bind '"\C-a": end-of-line'; }; bind -x '"\C-o": __sushline_reconfigure'"#;
    let bash = run_bash_readline_with_setup(b"ab\x0f\x01c\r", setup);

    assert_eq!(accepted_line(&bash).as_deref(), Some("abc"), "{bash}");
}

#[test]
fn bash_readline_and_sushline_match_crlf_backward_char_and_lf_control() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    for (inputrc, expected) in [
        ("\"\\C-o\": backward-char\r\n", "abcX"),
        ("\"\\C-o\": backward-char\n", "abXc"),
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
fn bash_readline_and_sushline_match_crlf_quoted_macro_and_lf_control() {
    // Only these exact bytes were measured on Bash 5.3 / Readline 8.3.
    // CRLF macro is TRUE quote plus CR, so Ctrl-O alone accepts; LF macro needs Enter.
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    for (inputrc, keys, expected) in [
        (
            "\"\\C-o\": \"TRUE\"\r\n",
            b"abc\x0f".as_slice(),
            "abcTRUE\"",
        ),
        ("\"\\C-o\": \"TRUE\"\n", b"abc\x0f\r".as_slice(), "abcTRUE"),
    ] {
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
fn bash_readline_and_sushline_ignore_same_invalid_inputrc_variables() {
    let keys = b"abc\x18\x01X\r";
    let inputrc = r#"
set not-a-readline-variable on
set completion-query-items many
set completion-ignore-case maybe
"\C-x\C-a": beginning-of-line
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
fn bash_readline_and_sushline_report_invalid_set_directives() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(
        &path,
        "set bell-style no-such-style\nset no-such-variable on\n\"\\C-o\": beginning-of-line\n",
    )
    .expect("write inputrc");
    let keys = b"abc\x0fX\r";
    let bash = run_bash_readline_with_inputrc_path(keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(keys, &path);

    for expected in [
        format!(
            "readline: {}: line 1: bell-style: could not set value to `no-such-style'",
            path.display()
        ),
        format!(
            "readline: {}: line 2: no-such-variable: unknown variable name",
            path.display()
        ),
    ] {
        assert!(bash.contains(&expected), "bash={bash}");
        assert!(sushline.contains(&expected), "sushline={sushline}");
    }
    // The binding after the invalid directives still applies.
    assert_eq!(accepted_line(&bash), Some("Xabc".to_string()), "{bash}");
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabc".to_string()),
        "{sushline}"
    );
}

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
fn bash_readline_and_sushline_report_the_same_set_value_diagnostics() {
    // The variables whose values GNU Readline validates, each with the
    // values GNU accepts and rejects, plus the directive spellings and the
    // bare `set` form.
    const VARIABLES: &[&str] = &["bell-style", "comment-begin", "editing-mode", "keymap"];
    const VALUES: &[&str] = &[
        "",
        "on",
        "off",
        "1",
        "0",
        "none",
        "visible",
        "audible",
        "vi",
        "emacs",
        "bogus",
        "bogus extra",
        "NONE",
        // GNU reads a quoted value without its surrounding quotes.
        "\"\"",
        "\"none\"",
        "\"bogus\"",
        "\"vi-insert\"",
        "\"vi-command\"",
        "\"emacs-standard\"",
        "\"##\"",
    ];

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    let mut inputrc = String::new();
    for variable in VARIABLES {
        for value in VALUES {
            inputrc.push_str(&format!("set {variable} {value}\n"));
        }
    }
    inputrc.push_str("set\nSET BELL-STYLE NO-SUCH-STYLE\nSeT bell-style bogus\n");
    fs::write(&path, &inputrc).expect("write inputrc");

    let keys = b"abc\r";
    let bash = run_bash_readline_with_inputrc_path(keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(keys, &path);

    let bash_diagnostics = reported_inputrc_diagnostics(&bash, &path);
    let sushline_diagnostics = reported_inputrc_diagnostics(&sushline, &path);
    assert!(!bash_diagnostics.is_empty(), "{bash}");
    assert_eq!(bash_diagnostics, sushline_diagnostics, "{sushline}");
    assert_eq!(accepted_line(&bash).as_deref(), Some("abc"), "{bash}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("abc"),
        "{sushline}"
    );
}

/// The raw `readline: <path>: line <n>:` records in an output stream.
///
/// An interactive Readline session may also write its redisplay to stderr, so
/// callers must not treat the entire stream as a diagnostic.
fn inputrc_diagnostic_bytes(output: &[u8], path: &Path) -> Vec<Vec<u8>> {
    let prefix = format!("readline: {}: line ", path.display());
    output
        .split_inclusive(|byte| *byte == b'\n')
        .filter_map(|line| {
            let start = line
                .windows(prefix.len())
                .position(|window| window == prefix.as_bytes())?;
            Some(line[start..].to_vec())
        })
        .collect()
}

/// The `readline: <path>: line <n>: <variable>: <message>` diagnostics in an
/// output stream, as (line, text) pairs.
fn reported_inputrc_diagnostics(output: &str, path: &Path) -> Vec<(u32, String)> {
    let prefix = format!("readline: {}: line ", path.display());
    inputrc_diagnostic_bytes(output.as_bytes(), path)
        .into_iter()
        .filter_map(|record| {
            let record = String::from_utf8_lossy(&record);
            let rest = record.strip_prefix(&prefix)?;
            let (number, rest) = rest.split_once(':')?;
            let number = number.trim().parse::<u32>().ok()?;
            Some((number, rest.trim().trim_end_matches('\r').to_string()))
        })
        .collect()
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
    let size = PtySize {
        rows: 24,
        cols: 80,
        pixel_width: 0,
        pixel_height: 0,
    };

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
fn bash_readline_and_sushline_match_crlf_set_value_and_lf_control() {
    let identity = super::host_readline::host_readline_identity().expect("Readline identity");
    assert_eq!(identity.release, super::host_readline::MEASURED_RELEASE);
    // Only the dedicated pinned-CI runner enables reporting. Normal oracle
    // assertions (and their diagnostics) remain unchanged outside that mode.
    let report_path = std::env::var_os("SUSHLINE_CRLF_SET_VALUE_REPORT");
    if report_path.is_some() {
        assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
        assert_eq!(identity.library_version.as_deref(), Some("8.3"));
        assert!(identity.lists_83_commands);
    }
    let mut report = format!(
        "fixture=inputrc-crlf-set-value-lf-control\nreadline_release={}\n",
        identity.release
    );
    let keys = b"abc\x0fX\r";
    for (ending, expected_bash, expected_sushline) in
        [("\r\n", "abc", "abc"), ("\n", "abcMX", "abcMX")]
    {
        let inputrc = format!(
            "set completion-ignore-case on{ending}$if completion-ignore-case = on\n\"\\C-o\": \"M\"\n$endif\n"
        );
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(expected_bash),
            "ending={ending:?}: {bash}"
        );
        assert_eq!(
            accepted_line(&sushline).as_deref(),
            Some(expected_sushline),
            "ending={ending:?}: {sushline}"
        );
        if report_path.is_some() {
            let case = if ending == "\r\n" {
                "crlf"
            } else {
                "lf_control"
            };
            for (implementation, output) in [("gnu", &bash), ("sushline", &sushline)] {
                let branch = match accepted_line(output).as_deref() {
                    Some("abc") => "not-selected",
                    Some("abcMX") => "selected",
                    _ => panic!("unexpected set-value branch outcome"),
                };
                report.push_str(&format!("{case}_{implementation}={branch}\n"));
            }
        }
    }
    if let Some(path) = report_path {
        report.push_str("success=passed\n");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .expect("create categorical set-value report");
        file.write_all(report.as_bytes())
            .expect("write categorical set-value report");
    }
}

#[test]
fn bash_readline_and_sushline_match_crlf_set_value_forms_and_lf_control() {
    super::host::require_oracle_host();
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    // Paired LF/CRLF `set` lines for one boolean, one enum, one numeric, and
    // one quoted-string value. The LF line is the control: the downstream
    // `$if` selects the `\C-o` macro in both editors. The CRLF line only
    // requires GNU and Sushline to agree with each other.
    let keys = b"abc\x0f\r";
    let mut differences = Vec::new();
    for (label, variable, set_value, condition_value) in [
        ("boolean", "show-all-if-ambiguous", "on", "on"),
        ("enum", "bell-style", "visible", "visible"),
        ("numeric", "history-size", "73", "73"),
        ("quoted", "comment-begin", "\"##\"", "##"),
    ] {
        let control = format!(
            "set {variable} {set_value}\n$if {variable} = {condition_value}\n\"\\C-o\": \"M\"\n$endif\n"
        );
        let bash = run_bash_readline_with_inputrc_file(keys, &control);
        let sushline = run_sushline_harness_with_inputrc(keys, &control);
        assert!(
            accepted_line(&bash).as_deref() == Some("abcM"),
            "{label} lf control selects binding in bash"
        );
        assert!(
            accepted_line(&sushline).as_deref() == Some("abcM"),
            "{label} lf control selects binding in sushline"
        );
        let crlf = format!(
            "set {variable} {set_value}\r\n$if {variable} = {condition_value}\n\"\\C-o\": \"M\"\n$endif\n"
        );
        let bash = run_bash_readline_with_inputrc_file(keys, &crlf);
        let sushline = run_sushline_harness_with_inputrc(keys, &crlf);
        let selected = |output: &str| match accepted_line(output).as_deref() {
            Some("abcM") => true,
            Some("abc") => false,
            _ => panic!("{label} crlf produced an unexpected accepted line"),
        };
        let gnu_selected = selected(&bash);
        let sushline_selected = selected(&sushline);
        if gnu_selected != sushline_selected {
            differences.push(format!(
                "{label}: gnu_selected={gnu_selected}, sushline_selected={sushline_selected}"
            ));
        }
    }
    assert!(
        differences.is_empty(),
        "CRLF set-value categories differ: {}",
        differences.join("; ")
    );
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
fn bash_readline_and_sushline_terminal_mode_sequences_follow_runtime_boundary() {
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

        for (meta_inputrc, setting) in [
            ("", "default"),
            ("set enable-meta-key on\n", "explicit on"),
            ("set enable-meta-key off\n", "explicit off"),
        ] {
            let bash = run_bash_readline_with_term(keys, meta_inputrc, term);
            let sushline = run_sushline_harness_with_term(keys, meta_inputrc, term);
            assert_eq!(
                accepted_line(&bash),
                Some(String::new()),
                "{setting} enable-meta-key, TERM={term:?}: {bash:?}"
            );
            assert_eq!(
                accepted_line(&sushline),
                Some(String::new()),
                "{setting} enable-meta-key, TERM={term:?}: bash={bash:?} sushline={sushline:?}"
            );
            assert_no_meta_key_sequences(&bash, "Bash 5.3", term, setting);
            assert_no_meta_key_sequences(&sushline, "Sushline", term, setting);
        }
    }
}

fn assert_no_meta_key_sequences(
    output: &str,
    implementation: &str,
    term: Option<&str>,
    setting: &str,
) {
    for forbidden in ["\x1b[?1034h", "\x1b[?1034l"] {
        assert!(
            !output.contains(forbidden),
            "{implementation} emitted meta-key mode sequence {forbidden:?} with {setting}, TERM={term:?}: {output:?}"
        );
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

fn assert_raw_inputrc_binding_value(value: &[u8], expected: &str) {
    // These byte placements were measured on Bash 5.3 / Readline 8.3.
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    let keys = b"abc\x01\x06X\r";
    let mut inputrc = b"set editing-mode emacs\n\"\\C-f\": ".to_vec();
    inputrc.extend_from_slice(value);
    inputrc.push(b'\n');
    fs::write(&path, inputrc).expect("write inputrc");
    let bash = run_bash_readline_with_inputrc_path(keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(keys, &path);
    assert_eq!(
        accepted_line(&bash).as_deref(),
        Some(expected),
        "{value:?}: {bash}"
    );
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some(expected),
        "{value:?}: {sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_select_audible_for_empty_bell_style_values() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    // Bash 5.3 `bind -v` reports audible for both forms after none; Ctrl-G
    // checks the resulting bell in both editors.
    for inputrc in [
        "set bell-style none\nset bell-style\n",
        "set bell-style none\nset bell-style \"\"\n",
    ] {
        fs::write(&path, inputrc).expect("write inputrc");
        let keys = b"abc\x07\r";
        let bash = run_bash_readline_with_inputrc_path(keys, &path);
        let sushline = run_sushline_harness_with_inputrc_path(keys, &path);
        assert_eq!(bell_count(&bash), 1, "{inputrc:?}: Bash: {bash:?}");
        assert_eq!(
            bell_count(&sushline),
            1,
            "{inputrc:?}: sushline: {sushline:?}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_do_not_strip_invalid_comments_from_set_directives() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    let mut inputrc = b"set bell-style none # comment ".to_vec();
    inputrc.push(0xff);
    inputrc.push(b'\n');
    fs::write(&path, inputrc).expect("write inputrc");
    let keys = [b"abc".as_slice(), &[0x07, b'\r']].concat();
    let bash = run_bash_readline_with_inputrc_path(&keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(&keys, &path);

    assert_eq!(accepted_line(&bash), Some("abc".to_string()), "{bash}");
    assert_eq!(bell_count(&bash), 1, "{bash}");
    assert_eq!(
        accepted_line(&sushline),
        Some("abc".to_string()),
        "{sushline}"
    );
    assert_eq!(bell_count(&sushline), 1, "{sushline}");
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
fn bash_readline_and_sushline_compare_inputrc_variable_strings() {
    // One PTY pair covers both branches without a launch per comparison.
    let cases = [
        ("editing-mode == emacs", true),
        ("editing-mode != vi", true),
        ("EDITING-MODE == EMACS", true),
        ("editing-mode = emacs", true),
        ("editing-mode==emacs", false),
        ("editing-mode > emacs", false),
        ("editing-mode == \"emacs\"", false),
        ("completion-ignore-case == off", true),
        ("COMPLETION-IGNORE-CASE == OFF", true),
        ("completion-ignore-case == on", false),
        ("completion-ignore-case != on", true),
        ("completion-ignore-case == 0", false),
        ("completion-ignore-case == false", false),
        ("completion-ignore-case == nonsense", false),
        ("completion-ignore-case == \"off\"", false),
        ("unknown-variable != on", false),
        ("completion-query-items == 100", true),
        ("completion-query-items == 0100", false),
        ("completion-query-items != 0100", true),
        ("mode=emacs", true),
        ("version>=8.3", true),
        ("comment-begin = a!=b>=c", true),
        ("comment-begin == a!=b>=c", true),
        ("comment-begin == a!=b>=c trailing", true),
        ("editing-mode == emacs\ttrailing", true),
        ("unknown-variable != on trailing", false),
    ];
    let mut inputrc = String::from(
        "set editing-mode emacs\nset completion-ignore-case off\nset completion-query-items 100\nset comment-begin a!=b>=c\n",
    );
    let mut keys = Vec::new();
    let mut expected = String::new();
    for (index, (condition, matched)) in cases.iter().enumerate() {
        let key = b'a' + index as u8;
        inputrc.push_str(&format!(
            "$if {condition}\n\"\\C-x{}\": \"{index}T\"\n$else\n\"\\C-x{}\": \"{index}F\"\n$endif\n",
            char::from(key), char::from(key),
        ));
        keys.extend_from_slice(&[0x18, key]);
        expected.push_str(&format!("{index}{}", if *matched { 'T' } else { 'F' }));
    }
    keys.push(b'\r');
    let bash = run_bash_readline_with_inputrc_file(&keys, &inputrc);
    let sushline = run_sushline_harness_with_inputrc(&keys, &inputrc);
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
fn bash_readline_and_sushline_canonicalize_numeric_inputrc_storage() {
    // One PTY pair observes all twenty set fixtures through string conditions.
    // Use only the unbound C-x a/b prefixes, with at most 26 leaves per prefix.
    let mut inputrc = String::from("set editing-mode emacs\n");
    let mut keys = Vec::new();
    let mut expected = String::new();
    for (group, (name, negative)) in [
        ("completion-display-width", "-1"),
        ("completion-prefix-display-length", "0"),
        ("completion-query-items", "0"),
        ("history-size", "-1"),
        ("keyseq-timeout", "0"),
    ]
    .iter()
    .enumerate()
    {
        for (index, (value, rhs, matched)) in [
            ("100", "100", true),
            ("0100", "100", true),
            ("0100", "0100", false),
            ("0100", "+100", false),
            ("+100", "100", true),
            ("-1", *negative, true),
            ("-1", if *negative == "0" { "-1" } else { "0" }, false),
        ]
        .iter()
        .enumerate()
        {
            let binding = group * 7 + index;
            let prefix = char::from(b'a' + (binding / 26) as u8);
            let key = char::from(b'a' + (binding % 26) as u8);
            inputrc.push_str(&format!(
                "set {name} {value}\n$if {name} == {rhs}\n\"\\C-x{prefix}{key}\": \"T\"\n$else\n\"\\C-x{prefix}{key}\": \"F\"\n$endif\n",
            ));
            keys.extend_from_slice(&[0x18, prefix as u8, key as u8]);
            expected.push(if *matched { 'T' } else { 'F' });
        }
    }
    keys.push(b'\r');
    let bash = run_bash_readline_with_inputrc_file(&keys, &inputrc);
    let sushline = run_sushline_harness_with_inputrc(&keys, &inputrc);
    for output in [&bash, &sushline] {
        assert_eq!(
            accepted_line(output).as_deref(),
            Some(expected.as_str()),
            "{output}",
        );
    }
}

#[test]
fn bash_readline_and_sushline_tokenize_inputrc_variable_rhs() {
    // One PTY pair checks single-token and quoted multiword stored values.
    // This includes the five pinned `==` cases: stored "a" vs a / a b / "a"
    // yields T / T / F; stored "a b" vs a b / "a b" yields F / F.
    let mut inputrc = String::from("set editing-mode emacs\n");
    let mut keys = Vec::new();
    let mut expected = String::new();
    for (group, stored) in ["a", "\"a b\""].iter().enumerate() {
        inputrc.push_str(&format!("set comment-begin {stored}\n"));
        for (index, (rhs, matches_a)) in [
            ("a", true),
            ("a b", true),
            ("a  b", true),
            ("a\tb", true),
            ("a # comment", true),
            ("A B", true),
            ("ab", false),
            ("a==b", false),
            ("a!=b", false),
            ("\"a\"", false),
            ("\"a b\"", false),
        ]
        .iter()
        .enumerate()
        {
            let key = char::from(b'a' + (group * 11 + index) as u8);
            let matched = group == 0 && *matches_a;
            inputrc.push_str(&format!(
                "$if comment-begin == {rhs}\n\"\\C-x{key}\": \"T\"\n$else\n\"\\C-x{key}\": \"F\"\n$endif\n",
            ));
            keys.extend_from_slice(&[0x18, key as u8]);
            expected.push(if matched { 'T' } else { 'F' });
        }
    }
    keys.push(b'\r');
    let bash = run_bash_readline_with_inputrc_file(&keys, &inputrc);
    let sushline = run_sushline_harness_with_inputrc(&keys, &inputrc);
    for output in [&bash, &sushline] {
        assert_eq!(
            accepted_line(output).as_deref(),
            Some(expected.as_str()),
            "{output}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_test_changed_inputrc_variable_state() {
    let inputrc = r#"
set editing-mode emacs
set completion-ignore-case off
$if completion-ignore-case == off
  "\C-xa": "off"
$else
  "\C-xa": "wrong-initial"
$endif
set completion-ignore-case on
$if completion-ignore-case == on
  $if completion-ignore-case == off
    "\C-xb": "wrong-inner"
  $else
    "\C-xb": "on"
  $endif
$else
  "\C-xb": "wrong-outer"
$endif
set editing-mode vi
$if editing-mode == vi
  set comment-begin vi
$else
  set comment-begin wrong-mode
$endif
set editing-mode emacs
$if comment-begin == vi
  "\C-xc": "vi"
$else
  "\C-xc": "wrong-changed"
$endif
set keymap emacs-meta
$if keymap == emacs-meta
  set comment-begin meta
$else
  set comment-begin wrong-map
$endif
set keymap emacs
$if comment-begin == meta
  "\C-xd": "meta"
$else
  "\C-xd": "wrong-map"
$endif
"#;
    let keys = b"\x18a\x18b\x18c\x18d\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
    assert_eq!(
        accepted_line(&bash).as_deref(),
        Some("offonvimeta"),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("offonvimeta"),
        "{sushline}"
    );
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
fn bash_bind_v_and_sushline_store_measured_numeric_matrix() {
    use readline::{BindQuery, Config, Editor, History, Terminal};

    // Twenty measured spellings for each of five settings. Expected columns
    // are display width, history size, and the three nonnegative settings.
    // Each inputrc file seeds 100 then applies the value before Bash's first
    // prompt. Only bind -v observes the result; no bind command sets values.
    // This finite matrix makes no general parsing/range claim.
    const CASES: [(&str, [&str; 3]); 20] = [
        ("100", ["100", "100", "100"]),
        ("\" 123\"", ["123", "123", "123"]),
        ("\"123\" trailing", ["123", "123", "123"]),
        ("0100", ["100", "100", "100"]),
        ("+100", ["100", "100", "100"]),
        ("-1", ["-1", "-1", "0"]),
        ("many", ["0", "0", "0"]),
        ("100junk", ["100", "100", "100"]),
        ("+100junk", ["100", "100", "100"]),
        ("-100junk", ["-100", "-1", "0"]),
        ("-2", ["-2", "-1", "0"]),
        ("2147483647", ["2147483647", "2147483647", "2147483647"]),
        ("2147483648", ["-2147483648", "-1", "0"]),
        ("4294967295", ["-1", "-1", "0"]),
        ("4294967296", ["0", "0", "0"]),
        ("-2147483648", ["-2147483648", "-1", "0"]),
        ("-2147483649", ["2147483647", "2147483647", "2147483647"]),
        ("-4294967296", ["0", "0", "0"]),
        (
            "9999999999999999999999999999999999999999",
            ["-1", "-1", "0"],
        ),
        ("-9999999999999999999999999999999999999999", ["0", "0", "0"]),
    ];
    const SETTINGS: [(&str, usize); 5] = [
        ("completion-display-width", 0),
        ("completion-prefix-display-length", 2),
        ("completion-query-items", 2),
        ("history-size", 1),
        ("keyseq-timeout", 2),
    ];

    for (applied, stored) in CASES {
        // One bounded fresh-HOME PTY per applied spelling covers all five
        // settings; each setting is seeded with 100 before the tested write.
        let root = tempfile::tempdir().expect("numeric matrix root");
        let home = root.path().join("home");
        fs::create_dir(&home).expect("create fixture HOME");
        let inputrc = root.path().join("inputrc");
        let mut inputrc_contents = String::from("set comment-begin numeric-matrix-loaded\n");
        for (name, _) in SETTINGS {
            inputrc_contents.push_str(&format!("set {name} 100\nset {name} {applied}\n"));
        }
        fs::write(&inputrc, inputrc_contents).expect("write numeric matrix inputrc");
        let histfile = root.path().join("history").to_string_lossy().into_owned();
        let mut command = CommandBuilder::new("bash");
        command.args(["--noprofile", "--norc", "-i"]);
        command.env("PS1", "READY>");
        command.env("PROMPT_COMMAND", "");
        command.env("HOME", home.to_string_lossy().as_ref());
        command.env("HISTFILE", histfile.as_str());
        command.env("INPUTRC", inputrc.to_string_lossy().as_ref());
        command.env("LC_ALL", "C.UTF-8");
        let script = "bind -v; printf 'NUMERIC_MATRIX_DONE:%s\\n' ok\r";
        let output = run_pty_steps_with_size_until(
            command,
            &[("READY>", script.as_bytes())],
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            "NUMERIC_MATRIX_DONE:ok",
        );
        // The sentinel is set only in the startup inputrc file, so default
        // numeric values cannot let a fixture pass when the file was not read.
        assert!(
            output
                .lines()
                .any(|line| line == "set comment-begin numeric-matrix-loaded"),
            "startup inputrc was not loaded: {output:?}"
        );
        assert!(output.contains("NUMERIC_MATRIX_DONE:ok"), "{output:?}");
        for (name, column) in SETTINGS {
            let record = format!("set {name} {}", stored[column]);
            assert!(
                output.lines().any(|line| line == record),
                "applied {applied}: missing `{record}` in {output:?}"
            );
        }

        // Paired Sushline writes: seed 100, then apply the tested value.
        for (name, column) in SETTINGS {
            let mut line = Editor::new(Config::default(), Terminal::default(), History::new());
            line.load_inputrc_str(&format!("set {name} 100\nset {name} {applied}\n"))
                .expect("sushline inputrc applies");
            let printed = line.bind_api().print(BindQuery::PrintVariablesReusable);
            let record = format!("set {name} {}", stored[column]);
            assert!(
                printed.lines().any(|line| line == record),
                "sushline applied {applied}: missing `{record}` in {printed:?}"
            );
            assert_eq!(
                line.variables().get_bytes(name).map(Vec::as_slice),
                Some(stored[column].as_bytes()),
                "sushline applied {applied}: byte view for {name}"
            );
        }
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

#[test]
fn bash_bind_v_and_sushline_store_quoted_boolean_line_endings() {
    use readline::{BindQuery, Config, Editor, History, Terminal};

    // The stored value is read directly: a final bare CR cannot be followed
    // by a conditional in the same file, so an appended macro would not prove
    // anything about the value set on that line.
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    for (label, ending, expected) in [
        ("LF quoted on", "\"on\"\n", "off"),
        ("CRLF quoted on", "\"on\"\r\n", "off"),
        ("final bare CR quoted on", "\"on\"\r", "off"),
        ("LF unquoted on", "on\n", "on"),
    ] {
        let root = tempfile::tempdir().expect("line-ending root");
        let home = root.path().join("home");
        fs::create_dir(&home).expect("create fixture HOME");
        let inputrc = root.path().join("inputrc");
        fs::write(
            &inputrc,
            format!("set comment-begin line-ending-loaded\nset horizontal-scroll-mode {ending}"),
        )
        .expect("write line-ending inputrc");
        let histfile = root.path().join("history").to_string_lossy().into_owned();
        let mut command = CommandBuilder::new("bash");
        command.args(["--noprofile", "--norc", "-i"]);
        command.env("PS1", "READY>");
        command.env("PROMPT_COMMAND", "");
        command.env("HOME", home.to_string_lossy().as_ref());
        command.env("HISTFILE", histfile.as_str());
        command.env("INPUTRC", inputrc.to_string_lossy().as_ref());
        command.env("LC_ALL", "C.UTF-8");
        let script = "bind -v; printf 'QUOTED_BOOLEAN_DONE:%s\\n' ok\r";
        let bash = run_pty_steps_with_size_until(
            command,
            &[("READY>", script.as_bytes())],
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            "QUOTED_BOOLEAN_DONE:ok",
        );
        assert!(bash.contains("QUOTED_BOOLEAN_DONE:ok"), "{label}: {bash:?}");
        for record in [
            "set comment-begin line-ending-loaded",
            &format!("set horizontal-scroll-mode {expected}"),
        ] {
            assert!(
                bash.lines().any(|line| line == record),
                "{label}: missing `{record}` in {bash:?}"
            );
        }
        assert!(
            reported_inputrc_diagnostics(&bash, &inputrc).is_empty(),
            "{label}: {bash:?}"
        );

        // Sushline reads the same file through the public API, so the state
        // assertion does not depend on a conditional appended after the CR.
        let mut line = Editor::new(Config::default(), Terminal::default(), History::new());
        line.load_inputrc_file(&inputrc)
            .expect("sushline inputrc applies");
        let printed = line.bind_api().print(BindQuery::PrintVariablesReusable);
        for record in [
            "set comment-begin line-ending-loaded",
            &format!("set horizontal-scroll-mode {expected}"),
        ] {
            assert!(
                printed.lines().any(|item| item == record),
                "sushline {label}: missing `{record}` in {printed:?}"
            );
        }

        let sushline = run_sushline_harness_with_inputrc_path(b"abc\r", &inputrc);
        assert_eq!(accepted_line(&sushline).as_deref(), Some("abc"));
        assert_eq!(
            sushline.matches("readline:").count(),
            0,
            "{label}: {sushline}"
        );
    }
}
#[test]
fn bash_and_sushline_unquote_double_quoted_numeric_inputrc_values() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let keys = b"abc\x0f\r";
    for (variable, value) in [
        ("completion-display-width", "80"),
        ("completion-prefix-display-length", "2"),
        ("completion-query-items", "100"),
        ("history-size", "3"),
        ("keyseq-timeout", "500"),
    ] {
        let inputrc = format!(
            "set {variable} \"{value}\"\n$if {variable} == {value}\n\"\\C-o\": \"M\"\n$endif\n"
        );
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
        for output in [&bash, &sushline] {
            assert_eq!(accepted_line(output).as_deref(), Some("abcM"), "{output}");
        }
    }
    for inputrc in [
        "set history-size '3'\n$if history-size == 3\n\"\\C-o\": \"M\"\n$endif\n",
        "set keyseq-timeout '500'\n$if keyseq-timeout == 500\n\"\\C-o\": \"M\"\n$endif\n",
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        for output in [&bash, &sushline] {
            assert_eq!(accepted_line(output).as_deref(), Some("abc"), "{output}");
        }
    }
}

#[test]
fn bash_and_sushline_compare_numeric_variable_rhs_spellings() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let keys = b"abc\x0f\r";
    for (rhs, expected) in [
        ("123", "abcM"),
        ("\"123\"", "abc"),
        ("\" 123\"", "abc"),
        ("\"123\" trailing", "abc"),
        ("0123", "abc"),
        ("123junk", "abc"),
    ] {
        let inputrc = format!(
            "set keyseq-timeout 123\n$if keyseq-timeout == {rhs}\n\"\\C-o\": \"M\"\n$endif\n"
        );
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
        for output in [&bash, &sushline] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "RHS {rhs}: {output}"
            );
        }
    }
}
#[test]
fn bash_and_sushline_scope_quoted_nonnumeric_inputrc_values() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let keys = b"abc\x0f\r";
    for (variable, value, double_quoted, single_quoted) in [
        ("comment-begin", "abc", r#""abc""#, r#"'abc'"#),
        ("active-region-start-color", "xyz", r#""xyz""#, r#"'xyz'"#),
        ("active-region-end-color", "xyz", r#""xyz""#, r#"'xyz'"#),
        ("emacs-mode-string", "xyz", r#""xyz""#, r#"'xyz'"#),
        ("vi-cmd-mode-string", "xyz", r#""xyz""#, r#"'xyz'"#),
        ("vi-ins-mode-string", "xyz", r#""xyz""#, r#"'xyz'"#),
    ] {
        for (quoted, accepted) in [(double_quoted, true), (single_quoted, false)] {
            let inputrc = format!(
                "set {variable} {quoted}\n$if {variable} == {value}\n\"\\C-o\": \"M\"\n$endif\n"
            );
            let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
            let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
            for output in [&bash, &sushline] {
                assert_eq!(
                    accepted_line(output).as_deref(),
                    Some(if accepted { "abcM" } else { "abc" }),
                    "{variable} {quoted}: {output}"
                );
            }
        }
    }
    for (variable, quoted, expected) in [
        ("isearch-terminators", r#"'xyz'"#, "xyz"),
        ("keymap", r#"'emacs'"#, "emacs"),
    ] {
        let inputrc = format!(
            "set {variable} {quoted}\n$if {variable} == {expected}\n\"\\C-o\": \"M\"\n$endif\n"
        );
        let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
        for output in [&bash, &sushline] {
            assert_eq!(accepted_line(output).as_deref(), Some("abcM"), "{output}");
        }
    }
}

#[test]
fn bash_and_sushline_decode_escapes_in_single_quoted_inputrc_values() {
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let keys = b"abc\x0f\r";
    for variable in [
        "active-region-start-color",
        "active-region-end-color",
        "emacs-mode-string",
        "vi-cmd-mode-string",
        "vi-ins-mode-string",
    ] {
        for (rhs, accepted) in [(r#"'abAcd'"#, true), (r#"'ab\101cd'"#, false)] {
            let inputrc = format!(
                "set {variable} 'ab\\101cd'\n$if {variable} == {rhs}\n\"\\C-o\": \"M\"\n$else\n\"\\C-o\": \"F\"\n$endif\n"
            );
            let bash = run_bash_readline_with_inputrc_file(keys, &inputrc);
            let sushline = run_sushline_harness_with_inputrc(keys, &inputrc);
            for output in [&bash, &sushline] {
                assert_eq!(
                    accepted_line(output).as_deref(),
                    Some(if accepted { "abcM" } else { "abcF" }),
                    "{variable} {rhs}: {output}"
                );
            }
        }
    }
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
                PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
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
