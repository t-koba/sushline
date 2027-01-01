use super::*;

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
            pty_size(24, 80),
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
            pty_size(24, 80),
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
