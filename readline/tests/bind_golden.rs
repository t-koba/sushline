use std::io;
use std::process::Command;
use std::time::Duration;

use readline::{
    BindQuery, Config, Editor, History, KeyMapName, TerminalEvent, TerminalIo, TerminalSize,
};

#[path = "oracle/host.rs"]
mod host;

#[path = "oracle/host_readline.rs"]
mod host_readline;

fn editor() -> Editor<DummyTerminal> {
    Editor::new(Config::default(), DummyTerminal, History::new())
}

fn bash_oracle_command() -> Command {
    host::require_oracle_host();
    let mut command = Command::new("bash");
    command.env("TERM", "xterm-256color");
    command
}

fn bash_oracle_command_with_inherited_term() -> Command {
    // Use the test process's TERM for comparisons against Sushline defaults,
    // while isolating the oracle from developer-specific inputrc settings.
    host::require_oracle_host();
    let mut command = Command::new("bash");
    command.env("INPUTRC", "/dev/null");
    command
}

#[test]
fn bind_x_reusable_output_matches_gnu_readline_oracle() {
    let bash = bash_oracle_command()
        .args([
            "--noprofile",
            "--norc",
            "-i",
            "-c",
            r#"bind -x '"\C-x\C-a": echo hi'; bind -X"#,
        ])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        bash.status.success(),
        "{}",
        String::from_utf8_lossy(&bash.stderr)
    );

    let mut line = editor();
    let mut bind = line.bind_api();
    let sushline = bind
        .apply_builtin_args(&["-x", "\"\\C-x\\C-a\": echo hi", "-X"])
        .output;

    assert_eq!(sushline, String::from_utf8_lossy(&bash.stdout));
}

#[test]
fn bind_p_does_not_print_bind_x_application_commands() {
    let bash = bash_oracle_command()
        .args([
            "--noprofile",
            "--norc",
            "-i",
            "-c",
            r#"bind -x '"\C-x\C-a": echo hi'; bind -p"#,
        ])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        bash.status.success(),
        "{}",
        String::from_utf8_lossy(&bash.stderr)
    );

    let mut line = editor();

    let mut bind = line.bind_api();
    {
        let outcome = bind.apply_builtin_args(&["-x", "\"\\C-x\\C-a\": echo hi\""]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }

    // Seeded exact comparison: the -x binding must not appear in `bind -p`
    // on either side, and every other line must match GNU exactly.
    assert_eq!(
        bind.print(BindQuery::PrintReusable),
        String::from_utf8_lossy(&bash.stdout)
    );
}

#[test]
fn bind_variable_output_matches_gnu_readline_oracle() {
    let reusable = bash_oracle_command_with_inherited_term()
        .args(["--noprofile", "--norc", "-i", "-c", "bind -v"])
        .output()
        .expect("bash must be available for bind oracle tests");
    let descriptive = bash_oracle_command_with_inherited_term()
        .args(["--noprofile", "--norc", "-i", "-c", "bind -V"])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        reusable.status.success(),
        "{}",
        String::from_utf8_lossy(&reusable.stderr)
    );
    assert!(
        descriptive.status.success(),
        "{}",
        String::from_utf8_lossy(&descriptive.stderr)
    );

    let mut line = editor();
    let bind = line.bind_api();
    let reusable = String::from_utf8_lossy(&reusable.stdout).into_owned();
    let descriptive = String::from_utf8_lossy(&descriptive.stdout).into_owned();

    // `erase-empty-line` is a C-level policy, not a GNU inputrc variable.
    assert!(
        !bind
            .print(BindQuery::PrintVariablesReusable)
            .contains("erase-empty-line")
    );
    assert!(
        !bind
            .print(BindQuery::PrintVariables)
            .contains("erase-empty-line")
    );
    assert_eq!(
        comparable_variable_output_without_colors(&bind.print(BindQuery::PrintVariablesReusable)),
        comparable_variable_output_without_colors(&reusable)
    );
    assert_eq!(
        comparable_variable_output_without_colors(&bind.print(BindQuery::PrintVariables)),
        comparable_variable_output_without_colors(&descriptive)
    );
    let color_names = ["active-region-start-color", "active-region-end-color"];
    assert_eq!(
        selected_variable_lines(&bind.print(BindQuery::PrintVariablesReusable), &color_names),
        selected_variable_lines(&reusable, &color_names),
        "compare reusable terminfo-backed colors under the same inherited TERM"
    );
    assert_eq!(
        selected_variable_lines(&bind.print(BindQuery::PrintVariables), &color_names),
        selected_variable_lines(&descriptive, &color_names),
        "compare descriptive terminfo-backed colors under the same inherited TERM"
    );
}

#[test]
fn bind_variable_terminal_defaults_match_gnu_readline_oracle() {
    let output = bash_oracle_command_with_inherited_term()
        .args(["--noprofile", "--norc", "-i", "-c", "bind -v"])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bash = String::from_utf8_lossy(&output.stdout).into_owned();

    let mut line = editor();
    let bind = line.bind_api();
    let sushline = bind.print(BindQuery::PrintVariablesReusable);
    let terminal_variables = [
        "enable-active-region",
        "enable-bracketed-paste",
        "enable-keypad",
        "active-region-start-color",
        "active-region-end-color",
    ];
    assert_eq!(
        selected_variable_lines(&sushline, &terminal_variables),
        selected_variable_lines(&bash, &terminal_variables),
        "TERM-dependent defaults should match Bash under the same TERM"
    );
}

#[test]
fn bind_variable_set_normalization_matches_gnu_readline_oracle() {
    let commands = [
        "set completion-ignore-case maybe",
        "set disable-completion",
        "set history-size many",
        "set completion-query-items many",
        "set completion-display-width many",
        "set completion-prefix-display-length many",
        "set keyseq-timeout many",
        "set bell-style none",
        "set comment-begin \"// x\"",
        "set emacs-mode-string \"\\e[1mE\"",
    ];
    let bash_command = commands
        .iter()
        .map(|command| format!("bind {}", shell_single_quote(command)))
        .chain(std::iter::once("bind -v".to_string()))
        .collect::<Vec<_>>()
        .join("; ");
    let bash = bash_oracle_command()
        .args(["--noprofile", "--norc", "-i", "-c", &bash_command])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        bash.status.success(),
        "{}",
        String::from_utf8_lossy(&bash.stderr)
    );

    let mut line = editor();
    let mut bind = line.bind_api();
    for command in commands {
        bind.apply_line(command).unwrap();
    }
    let sushline = bind.print(BindQuery::PrintVariablesReusable);

    let selected = [
        "bell-style",
        "comment-begin",
        "completion-display-width",
        "completion-ignore-case",
        "completion-prefix-display-length",
        "completion-query-items",
        "disable-completion",
        "emacs-mode-string",
        "history-size",
        "keyseq-timeout",
    ];
    assert_eq!(
        selected_variable_lines(&sushline, &selected),
        selected_variable_lines(&String::from_utf8_lossy(&bash.stdout), &selected)
    );
}

#[test]
fn bind_editing_mode_stores_the_keymap_gnu_stores() {
    let commands = ["set editing-mode vi-command"];
    let bash_command = commands
        .iter()
        .map(|command| format!("bind {}", shell_single_quote(command)))
        .chain(std::iter::once("bind -v".to_string()))
        .collect::<Vec<_>>()
        .join("; ");
    let bash = bash_oracle_command()
        .args(["--noprofile", "--norc", "-i", "-c", &bash_command])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        bash.status.success(),
        "{}",
        String::from_utf8_lossy(&bash.stderr)
    );

    let mut line = editor();
    let mut bind = line.bind_api();
    for command in commands {
        bind.apply_line(command).unwrap();
    }
    let sushline = bind.print(BindQuery::PrintVariablesReusable);

    let selected = ["editing-mode", "keymap"];
    assert_eq!(
        selected_variable_lines(&sushline, &selected),
        selected_variable_lines(&String::from_utf8_lossy(&bash.stdout), &selected)
    );
}

#[test]
fn bind_function_name_list_matches_gnu_readline_oracle() {
    let output = bash_oracle_command()
        .args(["--noprofile", "--norc", "-i", "-c", "bind -l"])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let bash = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    let mut line = editor();
    let bind = line.bind_api();
    let sushline = bind
        .print(BindQuery::ListFunctionNames)
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();

    assert_eq!(sushline, bash);
}

#[test]
fn bind_p_descriptive_output_matches_gnu_readline_oracle() {
    for (name, bash_command, keymap) in [
        ("emacs", "bind -P", None),
        (
            "emacs-standard",
            "bind -m emacs-standard -P",
            Some(KeyMapName::EmacsStandard),
        ),
        (
            "emacs-meta",
            "bind -m emacs-meta -P",
            Some(KeyMapName::EmacsMeta),
        ),
        (
            "emacs-ctlx",
            "bind -m emacs-ctlx -P",
            Some(KeyMapName::EmacsCtlx),
        ),
        (
            "vi-command",
            "bind -m vi-command -P",
            Some(KeyMapName::ViCommand),
        ),
        (
            "vi-insert",
            "bind -m vi-insert -P",
            Some(KeyMapName::ViInsert),
        ),
    ] {
        let output = bash_oracle_command()
            .args(["--noprofile", "--norc", "-i", "-c", bash_command])
            .output()
            .expect("bash must be available for bind oracle tests");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bash = String::from_utf8_lossy(&output.stdout);

        let mut line = editor();
        let mut bind = line.bind_api();
        let sushline = if let Some(keymap) = keymap {
            bind.apply_builtin_args(&["-m", keymap.as_str(), "-P"])
                .output
        } else {
            bind.print(BindQuery::PrintFunctions)
        };

        assert_eq!(sushline, bash, "{name} bind -P output differs");
    }
}

#[test]
fn bind_p_reusable_output_matches_gnu_readline_oracle() {
    for (name, bash_command, keymap) in [
        ("emacs", "bind -p", None),
        (
            "emacs-standard",
            "bind -m emacs-standard -p",
            Some(KeyMapName::EmacsStandard),
        ),
        (
            "emacs-meta",
            "bind -m emacs-meta -p",
            Some(KeyMapName::EmacsMeta),
        ),
        (
            "emacs-ctlx",
            "bind -m emacs-ctlx -p",
            Some(KeyMapName::EmacsCtlx),
        ),
        (
            "vi-command",
            "bind -m vi-command -p",
            Some(KeyMapName::ViCommand),
        ),
        (
            "vi-insert",
            "bind -m vi-insert -p",
            Some(KeyMapName::ViInsert),
        ),
    ] {
        let output = bash_oracle_command()
            .args(["--noprofile", "--norc", "-i", "-c", bash_command])
            .output()
            .expect("bash must be available for bind oracle tests");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bash = String::from_utf8_lossy(&output.stdout);

        let mut line = editor();
        let mut bind = line.bind_api();
        let sushline = if let Some(keymap) = keymap {
            bind.apply_builtin_args(&["-m", keymap.as_str(), "-p"])
                .output
        } else {
            bind.print(BindQuery::PrintReusable)
        };

        assert_eq!(sushline, bash, "{name} bind -p output differs");
    }
}

#[test]
fn bind_p_full_listing_excludes_macros_like_gnu_readline_oracle() {
    // GNU's function dumper never lists macro bindings in `bind -p`;
    // macros appear only in `bind -s`. Binding a macro over \C-o also
    // removes that key from operate-and-get-next in both listings.
    let output = bash_oracle_command()
        .args([
            "--noprofile",
            "--norc",
            "-i",
            "-c",
            r#"bind '"\C-o": "echo hi"'; bind -p; echo ---S; bind -s"#,
        ])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bash = String::from_utf8_lossy(&output.stdout);

    let mut line = editor();
    let mut bind = line.bind_api();
    {
        let outcome = bind.apply_builtin_args(&["\"\\C-o\": \"echo hi\""]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    let sushline = format!(
        "{}---S\n{}",
        bind.print(BindQuery::PrintReusable),
        bind.print(BindQuery::PrintMacrosReusable)
    );
    assert_eq!(sushline, bash, "bind -p must exclude macro bindings");
}

#[test]
fn bind_macro_and_application_print_order_matches_gnu_readline_oracle() {
    // GNU orders keys by raw bytes in `bind -s`/`-S`/`-X` output too:
    // \C-h (0x08) and \ea (0x1b 0x61) precede \C-? (0x7f), unlike the
    // formatted spellings' textual order.
    let bash = bash_oracle_command()
        .args([
            "--noprofile",
            "--norc",
            "-i",
            "-c",
            r#"bind '"\C-h": "AB"'; bind '"\C-?": "CD"'; bind '"\ea": "EF"'; bind -x '"\C-h": echo a'; bind -x '"\C-?": echo b'; bind -x '"\ea": echo c'; bind -s; echo ---S; bind -S; echo ---X; bind -X"#,
        ])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        bash.status.success(),
        "{}",
        String::from_utf8_lossy(&bash.stderr)
    );
    let bash = String::from_utf8_lossy(&bash.stdout);

    let mut line = editor();
    let mut bind = line.bind_api();
    {
        let outcome =
            bind.apply_builtin_args(&[r#""\C-h": "AB""#, r#""\C-?": "CD""#, r#""\ea": "EF""#]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    let sushline = bind
        .apply_builtin_args(&[
            "-x",
            r#""\C-h": echo a"#,
            "-x",
            r#""\C-?": echo b"#,
            "-x",
            r#""\ea": echo c"#,
        ])
        .output;
    assert_eq!(sushline, "");
    let sushline = format!(
        "{}---S\n{}---X\n{}",
        bind.print(BindQuery::PrintMacrosReusable),
        bind.print(BindQuery::PrintMacros),
        bind.print(BindQuery::PrintApplicationCommandsReusable),
    );

    assert_eq!(sushline, bash);
}

#[test]
fn bind_abnormal_diagnostics_match_gnu_readline_representative_cases() {
    fn bash_bind_stderr(args: &[&str]) -> String {
        let script = format!("bind {}", args.join(" "));
        let output = bash_oracle_command()
            .args(["--noprofile", "--norc", "-c", &script])
            .output()
            .expect("bash must be available for bind diagnostic oracle tests");
        assert!(!output.status.success(), "{script} unexpectedly succeeded");
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    let mut line = editor();
    let mut bind = line.bind_api();

    for (args, expected) in [
        (vec!["-z"], "-z: invalid option"),
        (vec!["-q"], "-q: option requires an argument"),
        (vec!["-m"], "-m: option requires an argument"),
        (vec!["-r"], "-r: option requires an argument"),
        (vec!["-u"], "-u: option requires an argument"),
        (vec!["-x"], "-x: option requires an argument"),
        (vec!["-Z"], "-Z: invalid option"),
        (vec!["-lq"], "-q: option requires an argument"),
        (vec!["-lpq"], "-q: option requires an argument"),
        (
            vec!["-f", "/no/such/file"],
            "/no/such/file: cannot read: No such file or directory",
        ),
        (vec!["-m", "nope"], "`nope': invalid keymap name"),
        (vec!["-u", "nope"], "`nope': unknown function name"),
        (
            vec!["-x", "nope"],
            "nope: first non-whitespace character is not `\"'",
        ),
    ] {
        let bash = bash_bind_stderr(&args);
        let outcome = bind.apply_builtin_args(&args.to_vec());
        assert!(!outcome.success, "{args:?}");
        assert!(outcome.output.is_empty(), "{args:?}");
        assert_eq!(outcome.diagnostics.len(), 1, "{args:?}");
        let sushline = &outcome.diagnostics[0].message;
        assert!(bash.contains(expected), "{args:?}: {bash}");
        assert_eq!(sushline, expected, "{args:?}");
    }

    let dir = std::env::temp_dir();
    let dir = dir.to_str().expect("temp dir is UTF-8");
    let expected = format!("{dir}: cannot read: Is a directory");
    let bash = bash_bind_stderr(&["-f", dir]);
    assert!(bash.contains(&expected), "-f {dir}: {bash}");
    let outcome = bind.apply_builtin_args(&["-f", dir]);
    assert!(!outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(outcome.diagnostics[0].message, expected);

    // GNU treats an empty -f path as a silent no-op.
    let output = bash_oracle_command()
        .args(["--noprofile", "--norc", "-c", "bind -f ''"])
        .output()
        .expect("bash must be available for bind diagnostic oracle tests");
    assert!(output.status.success(), "empty -f path must succeed in GNU");
    let outcome = bind.apply_builtin_args(&["-f", ""]);
    assert!(outcome.success);
    assert!(outcome.diagnostics.is_empty());
    assert!(outcome.output.is_empty());
}

#[test]
fn bind_invalid_set_values_report_gnu_diagnostics() {
    fn bash_set_diagnostic(spec: &str) -> String {
        let script = format!("bind '{spec}'");
        let output = bash_oracle_command()
            .args(["--noprofile", "--norc", "-c", &script])
            .output()
            .expect("bash must be available for bind set oracle tests");
        assert!(
            output.status.success(),
            "{script} should tolerate a rejected set value: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        stderr
            .lines()
            .find_map(|line| line.strip_prefix("readline: ").map(str::to_string))
            .unwrap_or_else(|| panic!("{spec}: no readline diagnostic in {stderr:?}"))
    }

    for spec in [
        "set bell-style banana",
        "set keymap nosuchmap",
        "set editing-mode banana",
        "set comment-begin",
        "set nosuch-variable on",
        "set BELL-STYLE banana",
        "set NO-SUCH-VAR on",
    ] {
        let expected = bash_set_diagnostic(spec);
        let mut line = editor();
        let mut bind = line.bind_api();
        let outcome = bind.apply_builtin_args(&[spec]);
        assert!(outcome.success, "{spec}");
        assert!(outcome.output.is_empty(), "{spec}");
        assert_eq!(outcome.diagnostics.len(), 1, "{spec}");
        let sushline = outcome.diagnostics[0].message.as_str();
        assert_eq!(sushline, expected, "{spec}");
    }
}

struct DummyTerminal;

impl TerminalIo for DummyTerminal {
    fn enter_raw_mode(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn restore_mode(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn read_event(&mut self, _timeout: Option<Duration>) -> io::Result<TerminalEvent> {
        Ok(TerminalEvent::Timeout)
    }

    fn write(&mut self, _text: &str) -> io::Result<()> {
        Ok(())
    }

    fn write_bytes(&mut self, _bytes: &[u8]) -> io::Result<()> {
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn size(&self) -> io::Result<TerminalSize> {
        Ok(TerminalSize {
            columns: 80,
            rows: 24,
        })
    }

    fn clear_after_cursor(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn move_to_column(&mut self, _column: u16) -> io::Result<()> {
        Ok(())
    }
}

fn is_selected_variable_line(line: &str, names: &[&str]) -> bool {
    names.iter().any(|name| {
        line.starts_with(&format!("set {name} ")) || line.starts_with(&format!("{name} is set to "))
    })
}

fn comparable_variable_output_without_colors(output: &str) -> String {
    let color_names = ["active-region-start-color", "active-region-end-color"];
    output
        .lines()
        .filter(|line| !is_selected_variable_line(line, &color_names))
        .map(|line| format!("{line}\n"))
        .collect()
}

fn selected_variable_lines(output: &str, names: &[&str]) -> Vec<String> {
    let mut selected = output
        .lines()
        .filter(|line| is_selected_variable_line(line, names))
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    selected.sort();
    selected
}

#[test]
fn color_variable_output_partition_keeps_malformed_duplicates() {
    let names = ["active-region-start-color", "active-region-end-color"];
    let reusable = concat!(
        "set active-region-start-color red\n",
        "set active-region-start-color blue\n",
        "set active-region-end-color white\n",
    );
    assert_eq!(
        selected_variable_lines(reusable, &names),
        vec![
            "set active-region-end-color white",
            "set active-region-start-color blue",
            "set active-region-start-color red",
        ]
    );
    assert!(selected_variable_lines("unrelated output\n", &names).is_empty());

    let descriptive = concat!(
        "active-region-start-color is set to `red'\n",
        "active-region-start-color is set to `blue'\n",
        "active-region-end-color is set to `white'\n",
        "active-region-start-color is set to blue\n",
        "active-region-start-color is set to blue\n",
    );
    let selected = selected_variable_lines(descriptive, &names);
    assert_eq!(
        selected,
        vec![
            "active-region-end-color is set to `white'",
            "active-region-start-color is set to `blue'",
            "active-region-start-color is set to `red'",
            "active-region-start-color is set to blue",
            "active-region-start-color is set to blue",
        ]
    );
    assert_ne!(
        selected_variable_lines("active-region-start-color is set to `red'\n", &names),
        selected_variable_lines(
            "active-region-start-color is set to `red'\nactive-region-start-color is set to blue\n",
            &names
        ),
        "one-sided malformed descriptive output must not be discarded"
    );
    assert_eq!(comparable_variable_output_without_colors(descriptive), "");
    assert!(selected_variable_lines("unrelated output\n", &names).is_empty());
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[test]
fn bind_emacs_submap_views_rebind_query_and_remove_like_bash() {
    let bash = bash_oracle_command()
        .env("INPUTRC", "/dev/null")
        .args([
            "--noprofile",
            "--norc",
            "-i",
            "-c",
            r#"
bind -m emacs-meta '"a": "META"'; bind -m emacs -s
bind -m emacs '"\ea": "ROOT"'; bind -m emacs-meta -s
bind -m emacs-meta -r a; bind -m emacs -s
bind -m emacs-meta -u abort
bind -m emacs-meta '"\C-xa": abort'; bind -m emacs-meta -q abort
bind -m emacs -r '\e\C-xa'; bind -m emacs-meta -q abort || :
bind -m emacs-ctlx '"a": "CTLX"'; bind -m emacs -s
bind -m emacs -r '\C-xa'; bind -m emacs-ctlx -s
"#,
        ])
        .output()
        .expect("bash bind oracle");
    assert!(
        bash.status.success(),
        "{}",
        String::from_utf8_lossy(&bash.stderr)
    );
    let mut line = editor();
    let mut bind = line.bind_api();
    let mut rust = String::new();
    for batch in [
        vec![
            vec!["-m", "emacs-meta", r#""a": "META""#],
            vec!["-m", "emacs", "-s"],
        ],
        vec![
            vec!["-m", "emacs", r#""\ea": "ROOT""#],
            vec!["-m", "emacs-meta", "-s"],
        ],
        vec![
            vec!["-m", "emacs-meta", "-r", "a"],
            vec!["-m", "emacs", "-s"],
        ],
        vec![vec!["-m", "emacs-meta", "-u", "abort"]],
        vec![
            vec!["-m", "emacs-meta", r#""\C-xa": abort"#],
            vec!["-m", "emacs-meta", "-q", "abort"],
        ],
        vec![
            vec!["-m", "emacs", "-r", r#""\e\C-xa""#],
            vec!["-m", "emacs-meta", "-q", "abort"],
        ],
        vec![
            vec!["-m", "emacs-ctlx", r#""a": "CTLX""#],
            vec!["-m", "emacs", "-s"],
        ],
        vec![
            vec!["-m", "emacs", "-r", r#""\C-xa""#],
            vec!["-m", "emacs-ctlx", "-s"],
        ],
    ] {
        for args in batch {
            rust.push_str(&bind.apply_builtin_args(&args).output);
        }
    }
    assert_eq!(rust, String::from_utf8_lossy(&bash.stdout));
}

#[test]
fn bind_nonreusable_macro_rendering_matches_bash_for_escaped_keys_and_payloads() {
    let specs = [
        r#""a": "A""#,
        r#""\C-a": "CTRL""#,
        r#""\C-xa": "SEQUENCE""#,
        r#""\"": "QUOTE""#,
        r#""\\": "BACKSLASH""#,
        r#""m": "quote \" slash \\ end""#,
    ];
    let root = r#""\e": "ROOT""#;
    let child = r#""a": "CHILD""#;
    let mut script = specs
        .iter()
        .map(|spec| format!("bind -m emacs '{spec}'"))
        .collect::<Vec<_>>()
        .join("; ");
    script.push_str(&format!(
        "; printf '__NONREUSABLE__\\n'; bind -m emacs -S; \
             bind -m emacs-standard '{root}'; bind -m emacs-meta '{child}'; \
             printf '__SUBMAP_NONREUSABLE__\\n'; bind -m emacs-meta -S; \
             printf '__SUBMAP_REUSABLE__\\n'; bind -m emacs-meta -s"
    ));
    let bash = bash_oracle_command()
        .env("INPUTRC", "/dev/null")
        .args(["--noprofile", "--norc", "-i", "-c", &script])
        .output()
        .expect("bash bind oracle");
    assert!(
        bash.status.success(),
        "{}",
        String::from_utf8_lossy(&bash.stderr)
    );

    let mut line = editor();
    let mut bind = line.bind_api();
    for spec in specs {
        {
            let outcome = bind.apply_builtin_args(&["-m", "emacs", spec]);
            assert!(outcome.success);
            assert!(outcome.diagnostics.is_empty());
        }
    }
    let nonreusable = bind.apply_builtin_args(&["-m", "emacs", "-S"]).output;
    let reusable = bind.apply_builtin_args(&["-m", "emacs", "-s"]).output;
    {
        let outcome = bind.apply_builtin_args(&["-m", "emacs-standard", root]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    {
        let outcome = bind.apply_builtin_args(&["-m", "emacs-meta", child]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    let submap_nonreusable = bind.apply_builtin_args(&["-m", "emacs-meta", "-S"]).output;
    let submap_reusable = bind.apply_builtin_args(&["-m", "emacs-meta", "-s"]).output;
    // GNU `bind -s` orders keys by raw bytes: \C-a (0x01), \C-xa (0x18 0x61),
    // \" (0x22), \\ (0x5c), a (0x61), m (0x6d) -- not by formatted text.
    let reusable_lines = [specs[1], specs[2], specs[3], specs[4], specs[0], specs[5]];
    assert_eq!(reusable, reusable_lines.join("\n") + "\n");

    let rust = format!(
        "__NONREUSABLE__\n{nonreusable}__SUBMAP_NONREUSABLE__\n{submap_nonreusable}__SUBMAP_REUSABLE__\n{submap_reusable}"
    );
    assert_eq!(rust, String::from_utf8_lossy(&bash.stdout));
}

#[test]
fn bind_emacs_submap_root_fallback_macro_is_printed_as_empty_sequence_like_bash() {
    for (map, prefix) in [("emacs-meta", r"\e"), ("emacs-ctlx", r"\C-x")] {
        let root = format!(r#""{prefix}": "ROOT""#);
        let child = r#""\C-xa": "CHILD""#;
        let script =
            format!("bind -m emacs-standard '{root}'; bind -m {map} '{child}'; bind -m {map} -s");
        let bash = bash_oracle_command()
            .env("INPUTRC", "/dev/null")
            .args(["--noprofile", "--norc", "-i", "-c", &script])
            .output()
            .expect("bash bind oracle");
        assert!(
            bash.status.success(),
            "{}",
            String::from_utf8_lossy(&bash.stderr)
        );
        let mut line = editor();
        let mut bind = line.bind_api();
        {
            let outcome = bind.apply_builtin_args(&["-m", "emacs-standard", &root]);
            assert!(outcome.success);
            assert!(outcome.diagnostics.is_empty());
        }
        {
            let outcome = bind.apply_builtin_args(&["-m", map, child]);
            assert!(outcome.success);
            assert!(outcome.diagnostics.is_empty());
        }
        let rust = bind.apply_builtin_args(&["-m", map, "-s"]).output;
        let bash = String::from_utf8_lossy(&bash.stdout);
        assert!(bash.contains("\"\": \"ROOT\"\n"));
        assert_eq!(rust, bash, "{map}");
    }
}

#[test]
fn bind_meta_alias_output_observes_the_last_write_under_both_names() {
    let cases = [
        ("input-meta", "on", "meta-flag", "off"),
        ("input-meta", "off", "meta-flag", "on"),
        ("meta-flag", "on", "input-meta", "off"),
        ("meta-flag", "off", "input-meta", "on"),
    ];
    let mut script = String::new();
    let mut sushline = Vec::new();
    let mut expected = Vec::new();
    let mut line = editor();
    for (first, initial, second, last) in cases {
        script.push_str(&format!(
            "bind 'set {first} {initial}'; bind 'set {second} {last}'; bind -v;"
        ));
        line.load_inputrc_str(&format!("set {first} {initial}\nset {second} {last}\n"))
            .unwrap();
        sushline.extend(selected_variable_lines(
            &line.bind_api().print(BindQuery::PrintVariablesReusable),
            &["input-meta", "meta-flag"],
        ));
        expected.extend([
            format!("set input-meta {last}"),
            format!("set meta-flag {last}"),
        ]);
    }
    let bash = bash_oracle_command_with_inherited_term()
        .args(["--noprofile", "--norc", "-i", "-c", &script])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        bash.status.success(),
        "{}",
        String::from_utf8_lossy(&bash.stderr)
    );
    let bash: Vec<_> = String::from_utf8_lossy(&bash.stdout)
        .lines()
        .filter(|line| line.starts_with("set input-meta ") || line.starts_with("set meta-flag "))
        .map(str::to_owned)
        .collect();
    assert_eq!(bash, expected);
    assert_eq!(sushline, expected);
}

#[test]
fn bind_unbound_query_and_print_punctuation_match_bash() {
    for map in [
        "emacs-standard",
        "emacs-meta",
        "emacs-ctlx",
        "vi-insert",
        "vi-command",
    ] {
        let script = format!(
            "bind -m {map} -u abort; bind -m {map} -q abort; bind -m {map} -P | grep '^abort '"
        );
        let bash = bash_oracle_command()
            .env("INPUTRC", "/dev/null")
            .args(["--noprofile", "--norc", "-i", "-c", &script])
            .output()
            .expect("bash bind oracle");
        assert!(
            bash.status.success(),
            "{}",
            String::from_utf8_lossy(&bash.stderr)
        );
        let mut line = editor();
        let mut bind = line.bind_api();
        {
            let outcome = bind.apply_builtin_args(&["-m", map, "-u", "abort"]);
            assert!(outcome.success);
            assert!(outcome.diagnostics.is_empty());
        }
        // Bash exits 1 for the unbound query, with the text on stdout
        // and no bind diagnostic; the status is not masked by `|| :`.
        let bash_query = bash_oracle_command()
            .env("INPUTRC", "/dev/null")
            .args([
                "--noprofile",
                "--norc",
                "-i",
                "-c",
                &format!("bind -m {map} -u abort; bind -m {map} -q abort"),
            ])
            .output()
            .expect("bash bind oracle");
        assert_eq!(bash_query.status.code(), Some(1), "{map}");
        // Interactive Bash may warn about the missing tty on stderr;
        // those shell lines are not bind diagnostics. Any other line
        // (in particular a bind diagnostic) fails the assertion.
        let bash_stderr = String::from_utf8_lossy(&bash_query.stderr);
        assert!(
            bash_stderr
                .lines()
                .all(|line| line.contains("cannot set terminal process group")
                    || line.contains("no job control in this shell")),
            "{map}: {bash_stderr}"
        );
        assert_eq!(
            String::from_utf8_lossy(&bash_query.stdout),
            "abort is not bound to any keys.\n",
            "{map}"
        );
        let query = bind.apply_builtin_args(&["-m", map, "-q", "abort"]);
        assert!(!query.success, "{map}: unbound query must fail");
        assert!(query.diagnostics.is_empty(), "{map}");
        let mut rust = query.output;
        let printed = bind.apply_builtin_args(&["-m", map, "-P"]).output;
        rust.push_str(
            printed
                .lines()
                .find(|line| line.starts_with("abort "))
                .unwrap(),
        );
        rust.push('\n');
        assert_eq!(rust, String::from_utf8_lossy(&bash.stdout), "{map}");
    }
}

#[test]
fn bind_case_variant_names_match_gnu_readline_oracle() {
    // Binding any member of a GNU alias group makes every member report
    // the key in any case; -u resolves names the same way.
    let cases: Vec<Vec<&str>> = vec![
        vec!["-q", "vi-bword"],
        vec!["-q", "vi-bWord"],
        vec!["-q", "VI-BWORD"],
        vec!["-q", "vi-backward-bigword"],
        vec!["-p", "vi-bword"],
        vec!["-P", "VI-BWORD"],
        vec!["-p", "vi-backward-bigword"],
        vec!["-u", "VI-BWORD"],
    ];
    for args in &cases {
        let mut script = String::from("bind '\"\\C-o\": vi-bword'; bind ");
        script.push_str(&args.join(" "));
        if args[0] == "-u" {
            script.push_str("; bind -q vi-bword");
        }
        script.push_str("; true");
        let output = bash_oracle_command()
            .args(["--noprofile", "--norc", "-i", "-c", &script])
            .output()
            .expect("bash must be available for bind oracle tests");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bash = String::from_utf8_lossy(&output.stdout).into_owned();
        let mut line = editor();
        let mut bind = line.bind_api();
        bind.apply_line("\"\\C-o\": vi-bword").unwrap();
        let mut sushline = bind.apply_builtin_args(args).output;
        if args[0] == "-u" {
            sushline.push_str(&bind.apply_builtin_args(&["-q", "vi-bword"]).output);
        }
        assert_eq!(sushline, bash, "args {args:?}");
    }
}

#[test]
fn bind_p_filtered_matches_gnu_readline_oracle() {
    for operands in [
        vec!["abort"],
        vec!["self-insert", "abort"],
        vec!["nosuchfunc"],
        vec!["abort", "abort"],
        vec!["ABORT"],
    ] {
        let bash_args = vec!["--noprofile", "--norc", "-i", "-c"];
        let mut script = String::from("bind -p");
        for name in &operands {
            script.push(' ');
            script.push_str(name);
        }
        let output = bash_oracle_command()
            .args({
                let mut v = bash_args.clone();
                v.push(&script);
                v
            })
            .output()
            .expect("bash must be available for bind oracle tests");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bash = String::from_utf8_lossy(&output.stdout).into_owned();
        let mut line = editor();
        let mut bind = line.bind_api();
        let mut sush_args = vec!["-p"];
        sush_args.extend(operands.iter().copied());
        let sushline = bind.apply_builtin_args(&sush_args).output;
        assert_eq!(sushline, bash, "operands {operands:?}");
    }
}

#[test]
fn bind_cap_p_filtered_matches_gnu_readline_oracle() {
    for operands in [
        vec!["abort"],
        vec!["self-insert", "abort"],
        vec!["nosuchfunc"],
        vec!["abort", "abort"],
        vec!["ABORT"],
    ] {
        let mut script = String::from("bind -P");
        for name in &operands {
            script.push(' ');
            script.push_str(name);
        }
        let output = bash_oracle_command()
            .args(["--noprofile", "--norc", "-i", "-c", &script])
            .output()
            .expect("bash must be available for bind oracle tests");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bash = String::from_utf8_lossy(&output.stdout).into_owned();
        let mut line = editor();
        let mut bind = line.bind_api();
        let mut sush_args = vec!["-P"];
        sush_args.extend(operands.iter().copied());
        let sushline = bind.apply_builtin_args(&sush_args).output;
        assert_eq!(sushline, bash, "operands {operands:?}");
    }
}

#[test]
fn bind_vi_insert_filtered_matches_gnu_readline_oracle() {
    for query in ["-p abort", "-P abort"] {
        let script = format!("bind -m vi-insert {query}");
        let output = bash_oracle_command()
            .args(["--noprofile", "--norc", "-i", "-c", &script])
            .output()
            .expect("bash must be available for bind oracle tests");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bash = String::from_utf8_lossy(&output.stdout).into_owned();
        let mut line = editor();
        let mut bind = line.bind_api();
        let parts: Vec<&str> = query.split_whitespace().collect();
        let mut args = vec!["-m", "vi-insert"];
        args.extend(parts);
        let sushline = bind.apply_builtin_args(&args).output;
        assert_eq!(sushline, bash, "{query}");
    }
}

#[test]
fn bind_combined_print_order_matches_gnu_readline_oracle() {
    let preset_macro = r#""\C-a": "AB""#;
    let preset_app = r#""\C-o": echo hi"#;
    let final_args = [
        "-l", "-p", "-P", "-s", "-S", "-v", "-V", "-X", "-q", "abort", "abort",
    ];
    let script = format!(
        "bind '{preset_macro}'; bind -x '{preset_app}'; bind {}",
        final_args.join(" ")
    );
    let output = bash_oracle_command_with_inherited_term()
        .args(["--noprofile", "--norc", "-i", "-c", &script])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bash = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut line = editor();
    let mut bind = line.bind_api();
    {
        let outcome = bind.apply_builtin_args(&[preset_macro]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    {
        let outcome = bind.apply_builtin_args(&["-x", preset_app]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    let sushline = bind.apply_builtin_args(&final_args).output;
    assert_eq!(
        comparable_variable_output_without_colors(&sushline),
        comparable_variable_output_without_colors(&bash)
    );
}

#[test]
fn bind_attached_keymap_matches_gnu_readline_oracle() {
    let output = bash_oracle_command()
        .args([
            "--noprofile",
            "--norc",
            "-i",
            "-c",
            "bind -mvi-insert -p abort",
        ])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bash = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut line = editor();
    let mut bind = line.bind_api();
    let sushline = bind
        .apply_builtin_args(&["-mvi-insert", "-p", "abort"])
        .output;
    assert_eq!(sushline, bash);
}

#[test]
fn bind_keymap_canonical_names_match_gnu_readline_oracle() {
    for spec in [
        "set keymap vi-move",
        "set keymap vi-command",
        "set keymap emacs-standard",
        "set keymap Vi-Insert",
    ] {
        for query in ["-v", "-V"] {
            let bash_command = format!("bind {}; bind {query}", shell_single_quote(spec));
            let bash = bash_oracle_command()
                .args(["--noprofile", "--norc", "-i", "-c", &bash_command])
                .output()
                .expect("bash must be available for bind oracle tests");
            assert!(
                bash.status.success(),
                "{}",
                String::from_utf8_lossy(&bash.stderr)
            );

            let mut line = editor();
            let mut bind = line.bind_api();
            bind.apply_line(spec).unwrap();
            let sushline = bind.apply_builtin_args(&[query]).output;

            assert_eq!(
                selected_variable_lines(&sushline, &["keymap"]),
                selected_variable_lines(&String::from_utf8_lossy(&bash.stdout), &["keymap"]),
                "spec {spec:?} query {query:?}"
            );
        }
    }

    for args in [
        vec!["-m", "vi-insert", "-v"],
        vec!["-m", "vi-command", "-V"],
        vec!["-m", "emacs-meta", "-v"],
    ] {
        let script = format!("bind {}", args.join(" "));
        let bash = bash_oracle_command()
            .args(["--noprofile", "--norc", "-i", "-c", &script])
            .output()
            .expect("bash must be available for bind oracle tests");
        assert!(
            bash.status.success(),
            "{}",
            String::from_utf8_lossy(&bash.stderr)
        );

        let mut line = editor();
        let mut bind = line.bind_api();
        let sushline = bind.apply_builtin_args(&args).output;

        assert_eq!(
            selected_variable_lines(&sushline, &["keymap"]),
            selected_variable_lines(&String::from_utf8_lossy(&bash.stdout), &["keymap"]),
            "args {args:?}"
        );
    }

    // `-m` is invocation-local in Bash: a later `bind -v` without `-m`
    // reports the stored map again.
    let bash = bash_oracle_command()
        .args([
            "--noprofile",
            "--norc",
            "-i",
            "-c",
            "bind -m vi-insert -v; bind -v",
        ])
        .output()
        .expect("bash must be available for bind oracle tests");
    assert!(
        bash.status.success(),
        "{}",
        String::from_utf8_lossy(&bash.stderr)
    );
    let bash_keymaps: Vec<String> = String::from_utf8_lossy(&bash.stdout)
        .lines()
        .filter(|line| line.starts_with("set keymap "))
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        bash_keymaps,
        vec!["set keymap vi-insert", "set keymap emacs"],
        "bash sequential -m then plain -v"
    );

    let mut line = editor();
    let mut bind = line.bind_api();
    let first = bind.apply_builtin_args(&["-m", "vi-insert", "-v"]).output;
    let second = bind.apply_builtin_args(&["-v"]).output;
    let first_keymaps: Vec<String> = first
        .lines()
        .filter(|line| line.starts_with("set keymap "))
        .map(ToString::to_string)
        .collect();
    let second_keymaps: Vec<String> = second
        .lines()
        .filter(|line| line.starts_with("set keymap "))
        .map(ToString::to_string)
        .collect();
    assert_eq!(first_keymaps, vec!["set keymap vi-insert"]);
    assert_eq!(second_keymaps, vec!["set keymap emacs"]);
    assert_eq!(
        [first_keymaps, second_keymaps].concat(),
        bash_keymaps,
        "sequential -m then plain -v"
    );
}

#[test]
fn bind_gnu_binding_diagnostics_and_state_match_oracle() {
    fn bash_operand_stderr(spec: &str) -> String {
        let script = format!("bind {}", shell_single_quote(spec));
        let output = bash_oracle_command()
            .args(["--noprofile", "--norc", "-c", &script])
            .output()
            .expect("bash must be available for bind diagnostic oracle tests");
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    let mut line = editor();
    let mut bind = line.bind_api();
    for (spec, expected) in [
        ("\"\\C-o", "\"\\C-o: no closing `\"' in key binding"),
        ("\"\\C-o\"", "\"\\C-o\": no key sequence terminator"),
        ("abc", "abc: no key sequence terminator"),
        (
            ": abort",
            "`: abort': invalid key binding: missing key sequence",
        ),
        ("x-y: abort", "x-y: unknown key modifier"),
        (
            "\"\\C-o\": \"unterminated",
            "`\"unterminated': missing closing quote for macro",
        ),
    ] {
        let bash = bash_operand_stderr(spec);
        let outcome = bind.apply_builtin_args(&[spec]);
        assert!(outcome.success, "{spec:?}");
        assert!(outcome.output.is_empty(), "{spec:?}");
        assert_eq!(outcome.diagnostics.len(), 1, "{spec:?}");
        let sushline = outcome.diagnostics[0].message.as_str();
        assert!(bash.contains(expected), "{spec:?}: {bash:?}");
        assert_eq!(sushline, expected, "{spec:?}");
    }

    // `-f` file diagnostics: first diagnostic is the invocation error, but
    // the good lines in the file and later specs still apply.
    let unique = std::env::temp_dir().join(format!(
        "sushline-bind-golden-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&unique).unwrap();
    let path = unique.join("inputrc");
    std::fs::write(&path, "set nosuchvar on\n\"\\C-p\": abort\n").unwrap();
    let path_str = path.to_str().unwrap().to_string();

    let script = format!("bind -f {}; bind -q abort", shell_single_quote(&path_str));
    let bash = bash_oracle_command()
        .args(["--noprofile", "--norc", "-i", "-c", &script])
        .output()
        .expect("bash must be available for bind -f oracle tests");
    let bash_stderr = String::from_utf8_lossy(&bash.stderr).into_owned();
    let bash_q = String::from_utf8_lossy(&bash.stdout).into_owned();
    let expected = format!("{path_str}: line 1: nosuchvar: unknown variable name");
    assert!(bash_stderr.contains(&expected), "{bash_stderr:?}");

    let mut line = editor();
    let mut bind = line.bind_api();
    let outcome = bind.apply_builtin_args(&["-f", path_str.as_str()]);
    assert!(outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(outcome.diagnostics[0].message, expected);
    let sushline_q = bind.apply_builtin_args(&["-q", "abort"]).output;
    assert_eq!(sushline_q, bash_q);
    assert!(sushline_q.contains("\"\\C-p\""), "{sushline_q:?}");

    // Bad binding lines in the file do not stop later lines: `-q` and `-V`
    // agree with Bash after an unterminated quote plus a good binding and
    // a `set`.
    let path2 = unique.join("inputrc2");
    std::fs::write(
        &path2,
        "\"\\C-o\n\"\\C-p\": abort\nset bell-style audible\n",
    )
    .unwrap();
    let path2_str = path2.to_str().unwrap().to_string();
    let script_q = format!("bind -f {}; bind -q abort", shell_single_quote(&path2_str));
    let bash_q_out = bash_oracle_command()
        .args(["--noprofile", "--norc", "-i", "-c", &script_q])
        .output()
        .expect("bash -q oracle");
    let bash_q_stderr = String::from_utf8_lossy(&bash_q_out.stderr).into_owned();
    let bash_q_stdout = String::from_utf8_lossy(&bash_q_out.stdout).into_owned();
    let expected2 = "\"\\C-o: no closing `\"' in key binding".to_string();
    let expected2_full = format!("{path2_str}: line 1: {expected2}");
    assert!(bash_q_stderr.contains(&expected2_full), "{bash_q_stderr:?}");

    let mut line = editor();
    let mut bind = line.bind_api();
    let outcome = bind.apply_builtin_args(&["-f", path2_str.as_str()]);
    assert!(outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(outcome.diagnostics[0].message, expected2_full);
    let sushline_q2 = bind.apply_builtin_args(&["-q", "abort"]).output;
    assert_eq!(sushline_q2, bash_q_stdout);
    assert!(sushline_q2.contains("\"\\C-p\""));

    let script_v = format!("bind -f {}; bind -V", shell_single_quote(&path2_str));
    let bash_v_out = bash_oracle_command()
        .args(["--noprofile", "--norc", "-i", "-c", &script_v])
        .output()
        .expect("bash -V oracle");
    let bash_v = String::from_utf8_lossy(&bash_v_out.stdout).into_owned();
    let mut line = editor();
    let mut bind = line.bind_api();
    let _ = bind.apply_builtin_args(&["-f", path2_str.as_str()]);
    let sushline_v = bind.apply_builtin_args(&["-V"]).output;
    assert_eq!(
        selected_variable_lines(&sushline_v, &["bell-style"]),
        selected_variable_lines(&bash_v, &["bell-style"])
    );
    assert!(sushline_v.contains("audible"));

    let _ = std::fs::remove_dir_all(&unique);
}

#[test]
fn bind_f_in_file_set_keymap_selects_later_and_subsequent_targets_like_bash() {
    // Mirrors the auditor experiment: Emacs start; the file binds
    // `"\\C-x\\C-a": abort`, selects `vi-command`, then binds
    // `"\\C-x\\C-b": abort`. With `-m vi-insert` the in-invocation
    // `-q` reports the file's vi-command bindings while the next plain
    // `-q` is back on Emacs; without `-m` the file's selection governs
    // both the in-invocation query and the subsequent target.
    let unique = std::env::temp_dir().join(format!(
        "sushline-bind-f-keymap-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&unique).unwrap();
    let path = unique.join("inputrc");
    std::fs::write(
        &path,
        "\"\\C-x\\C-a\": abort\nset keymap vi-command\n\"\\C-x\\C-b\": abort\n",
    )
    .unwrap();
    let path_str = path.to_str().unwrap().to_string();

    fn bash_transcript(path_str: &str, prefix: &[&str]) -> (String, Vec<String>) {
        let mut script = String::new();
        for arg in prefix {
            script.push_str(arg);
            script.push(' ');
        }
        script.push_str(&format!(
            "-f {} -q abort; echo during=$?; bind -q abort; echo after=$?",
            shell_single_quote(path_str)
        ));
        let output = bash_oracle_command()
            .env("INPUTRC", "/dev/null")
            .args(["--noprofile", "--norc", "-i", "-c", &script])
            .output()
            .expect("bash bind -f oracle");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        // Interactive Bash may warn about the missing tty on stderr;
        // those shell lines are not bind diagnostics. Any other line
        // (in particular a bind diagnostic) fails the assertion.
        let stderr = String::from_utf8_lossy(&output.stderr);
        let unexpected: Vec<_> = stderr
            .lines()
            .filter(|line| {
                !line.contains("cannot set terminal process group")
                    && !line.contains("no job control in this shell")
            })
            .collect();
        assert!(unexpected.is_empty(), "{stderr:?}");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let markers: Vec<String> = stdout
            .lines()
            .filter(|line| line.starts_with("during=") || line.starts_with("after="))
            .map(str::to_string)
            .collect();
        (stdout, markers)
    }

    fn split_transcript(transcript: &str) -> (&str, &str) {
        let (during, rest) = transcript.split_once("during=").expect("during marker");
        let (_, after_section) = rest.split_once('\n').expect("during status line");
        let (after, _) = after_section.split_once("after=").expect("after marker");
        (during, after)
    }

    fn sushline_transcript(path_str: &str, prefix: &[&str]) -> (String, bool, bool) {
        let mut line = editor();
        let mut args: Vec<&str> = prefix.to_vec();
        args.push("-f");
        args.push(path_str);
        args.push("-q");
        args.push("abort");
        let during = {
            let mut bind = line.bind_api();
            bind.apply_builtin_args(&args)
        };
        // A fresh handle adopts the file's subsequent target across
        // invocations, like separate Bash `bind` invocations sharing
        // readline state.
        let after = {
            let mut bind = line.bind_api();
            bind.apply_builtin_args(&["-q", "abort"])
        };
        let mut transcript = String::new();
        transcript.push_str(&during.output);
        transcript.push_str(&format!("during={}\n", if during.success { 0 } else { 1 }));
        transcript.push_str(&after.output);
        transcript.push_str(&format!("after={}\n", if after.success { 0 } else { 1 }));
        assert!(during.diagnostics.is_empty(), "{:?}", during.diagnostics);
        assert!(after.diagnostics.is_empty(), "{:?}", after.diagnostics);
        (transcript, during.success, after.success)
    }

    // With `-m`: the file's final vi-command map governs the
    // in-invocation query only; the subsequent target is Emacs again.
    let (bash_stdout, bash_markers) = bash_transcript(&path_str, &["bind", "-m", "vi-insert"]);
    assert_eq!(bash_markers, ["during=0", "after=0"]);
    let (rust_transcript, during_ok, after_ok) =
        sushline_transcript(&path_str, &["-m", "vi-insert"]);
    assert!(during_ok, "{rust_transcript:?}");
    assert!(after_ok, "{rust_transcript:?}");
    assert_eq!(rust_transcript, bash_stdout);
    let (during, after) = split_transcript(&rust_transcript);
    assert!(during.contains("\"\\C-x\\C-b\""), "{during:?}");
    assert!(!after.contains("\"\\C-x\\C-b\""), "{after:?}");

    // Without `-m`: the file's final vi-command map governs the
    // in-invocation query and stays the subsequent target.
    let (bash_stdout, bash_markers) = bash_transcript(&path_str, &["bind"]);
    assert_eq!(bash_markers, ["during=0", "after=0"]);
    let (rust_transcript, during_ok, after_ok) = sushline_transcript(&path_str, &[]);
    assert!(during_ok, "{rust_transcript:?}");
    assert!(after_ok, "{rust_transcript:?}");
    assert_eq!(rust_transcript, bash_stdout);
    let (during, after) = split_transcript(&rust_transcript);
    assert!(during.contains("\"\\C-x\\C-b\""), "{during:?}");
    assert!(after.contains("\"\\C-x\\C-b\""), "{after:?}");
    assert_eq!(during, after);

    let _ = std::fs::remove_dir_all(&unique);
}

#[test]
fn bind_m_operand_editing_mode_keeps_subsequent_target_like_bash() {
    // `bind -m vi-insert 'set editing-mode vi' '"\\C-x\\C-d": abort'`
    // must not leak into the persistent bind target: the operand governs
    // the same invocation (the new binding lands in vi-insert) while the
    // subsequent plain `-q` is back on emacs, like Bash. Without `-m` the
    // operand's vi-insert selection is adopted instead.
    fn bash_transcript(prefix: &[&str]) -> (String, Vec<String>) {
        let mut script = String::new();
        for arg in prefix {
            script.push_str(arg);
            script.push(' ');
        }
        script.push_str(&format!(
            "{} {}; bind -q abort; echo after=$?; bind -m vi-insert -q abort; echo vi=$?",
            shell_single_quote("set editing-mode vi"),
            shell_single_quote("\"\\C-x\\C-d\": abort"),
        ));
        let output = bash_oracle_command()
            .env("INPUTRC", "/dev/null")
            .args(["--noprofile", "--norc", "-i", "-c", &script])
            .output()
            .expect("bash bind -m operand oracle");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        let unexpected: Vec<_> = stderr
            .lines()
            .filter(|line| {
                !line.contains("cannot set terminal process group")
                    && !line.contains("no job control in this shell")
            })
            .collect();
        assert!(unexpected.is_empty(), "{stderr:?}");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let markers: Vec<String> = stdout
            .lines()
            .filter(|line| line.starts_with("after=") || line.starts_with("vi="))
            .map(str::to_string)
            .collect();
        (stdout, markers)
    }

    fn split_transcript(transcript: &str) -> (&str, &str, &str) {
        let (plain_section, rest) = transcript.split_once("after=").expect("after marker");
        let (_, vi_section) = rest.split_once('\n').expect("after status line");
        let (vi_output, _) = vi_section.split_once("vi=").expect("vi marker");
        // plain_section holds the plain `-q` output, vi_output the
        // vi-insert `-q` output; statuses are checked via markers.
        (plain_section, vi_output, rest)
    }

    fn sushline_transcript(prefix: &[&str]) -> (String, bool, bool) {
        let mut line = editor();
        let set_operand = "set editing-mode vi";
        let bind_operand = "\"\\C-x\\C-d\": abort";
        let mut set_args: Vec<&str> = prefix.to_vec();
        set_args.push(set_operand);
        set_args.push(bind_operand);
        let set_outcome = {
            let mut bind = line.bind_api();
            bind.apply_builtin_args(&set_args)
        };
        assert!(set_outcome.success, "{:?}", set_outcome.diagnostics);
        assert!(set_outcome.diagnostics.is_empty());
        assert!(set_outcome.output.is_empty());
        let after = {
            let mut bind = line.bind_api();
            bind.apply_builtin_args(&["-q", "abort"])
        };
        let vi = {
            let mut bind = line.bind_api();
            bind.apply_builtin_args(&["-m", "vi-insert", "-q", "abort"])
        };
        let mut transcript = String::new();
        transcript.push_str(&after.output);
        transcript.push_str(&format!("after={}\n", if after.success { 0 } else { 1 }));
        transcript.push_str(&vi.output);
        transcript.push_str(&format!("vi={}\n", if vi.success { 0 } else { 1 }));
        assert!(after.diagnostics.is_empty(), "{:?}", after.diagnostics);
        assert!(vi.diagnostics.is_empty(), "{:?}", vi.diagnostics);
        (transcript, after.success, vi.success)
    }

    // With `-m`: the operand's vi-insert map governs the new binding
    // only; the subsequent plain target is emacs again.
    let (bash_stdout, bash_markers) = bash_transcript(&["bind", "-m", "vi-insert"]);
    assert_eq!(bash_markers, ["after=0", "vi=0"]);
    let (rust_transcript, after_ok, vi_ok) = sushline_transcript(&["-m", "vi-insert"]);
    assert!(after_ok, "{rust_transcript:?}");
    assert!(vi_ok, "{rust_transcript:?}");
    assert_eq!(rust_transcript, bash_stdout);
    let (plain, vi_output, _) = split_transcript(&rust_transcript);
    assert!(!plain.contains("\"\\C-x\\C-d\""), "{plain:?}");
    assert!(vi_output.contains("\"\\C-x\\C-d\""), "{vi_output:?}");

    // Without `-m`: the operand's vi-insert selection governs both the
    // subsequent plain target and the vi-insert target.
    let (bash_stdout, bash_markers) = bash_transcript(&["bind"]);
    assert_eq!(bash_markers, ["after=0", "vi=0"]);
    let (rust_transcript, after_ok, vi_ok) = sushline_transcript(&[]);
    assert!(after_ok, "{rust_transcript:?}");
    assert!(vi_ok, "{rust_transcript:?}");
    assert_eq!(rust_transcript, bash_stdout);
    let (plain, vi_output, _) = split_transcript(&rust_transcript);
    assert!(plain.contains("\"\\C-x\\C-d\""), "{plain:?}");
    assert!(vi_output.contains("\"\\C-x\\C-d\""), "{vi_output:?}");
    assert_eq!(plain, vi_output);
}

#[test]
fn bind_f_with_m_editing_mode_keeps_subsequent_target_like_bash() {
    // A `-f` file containing `set editing-mode vi` must not leak the
    // editing-mode change into the persistent bind target when `-m` is
    // given: the in-invocation `-q` reports the file's vi-insert map
    // while the subsequent plain `-q` is back on emacs, like Bash.
    // Without `-m` the file's vi-insert selection is adopted instead.
    let unique = std::env::temp_dir().join(format!(
        "sushline-bind-f-editing-mode-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&unique).unwrap();
    let path = unique.join("inputrc");
    std::fs::write(&path, "set editing-mode vi\n\"\\C-x\\C-d\": abort\n").unwrap();
    let path_str = path.to_str().unwrap().to_string();

    fn bash_transcript(path_str: &str, prefix: &[&str]) -> (String, Vec<String>) {
        let mut script = String::new();
        for arg in prefix {
            script.push_str(arg);
            script.push(' ');
        }
        script.push_str(&format!(
            "-f {} -q abort; echo during=$?; bind -q abort; echo after=$?",
            shell_single_quote(path_str)
        ));
        let output = bash_oracle_command()
            .env("INPUTRC", "/dev/null")
            .args(["--noprofile", "--norc", "-i", "-c", &script])
            .output()
            .expect("bash bind -f oracle");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        let unexpected: Vec<_> = stderr
            .lines()
            .filter(|line| {
                !line.contains("cannot set terminal process group")
                    && !line.contains("no job control in this shell")
            })
            .collect();
        assert!(unexpected.is_empty(), "{stderr:?}");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let markers: Vec<String> = stdout
            .lines()
            .filter(|line| line.starts_with("during=") || line.starts_with("after="))
            .map(str::to_string)
            .collect();
        (stdout, markers)
    }

    fn split_transcript(transcript: &str) -> (&str, &str) {
        let (during, rest) = transcript.split_once("during=").expect("during marker");
        let (_, after_section) = rest.split_once('\n').expect("during status line");
        let (after, _) = after_section.split_once("after=").expect("after marker");
        (during, after)
    }

    fn sushline_transcript(path_str: &str, prefix: &[&str]) -> (String, bool, bool) {
        let mut line = editor();
        let mut args: Vec<&str> = prefix.to_vec();
        args.push("-f");
        args.push(path_str);
        args.push("-q");
        args.push("abort");
        let during = {
            let mut bind = line.bind_api();
            bind.apply_builtin_args(&args)
        };
        // A fresh handle adopts the file's subsequent target across
        // invocations, like separate Bash `bind` invocations sharing
        // readline state.
        let after = {
            let mut bind = line.bind_api();
            bind.apply_builtin_args(&["-q", "abort"])
        };
        let mut transcript = String::new();
        transcript.push_str(&during.output);
        transcript.push_str(&format!("during={}\n", if during.success { 0 } else { 1 }));
        transcript.push_str(&after.output);
        transcript.push_str(&format!("after={}\n", if after.success { 0 } else { 1 }));
        assert!(during.diagnostics.is_empty(), "{:?}", during.diagnostics);
        assert!(after.diagnostics.is_empty(), "{:?}", after.diagnostics);
        (transcript, during.success, after.success)
    }

    // With `-m`: the file's vi-insert map governs the in-invocation
    // query only; the subsequent target is emacs again.
    let (bash_stdout, bash_markers) = bash_transcript(&path_str, &["bind", "-m", "vi-insert"]);
    assert_eq!(bash_markers, ["during=0", "after=0"]);
    let (rust_transcript, during_ok, after_ok) =
        sushline_transcript(&path_str, &["-m", "vi-insert"]);
    assert!(during_ok, "{rust_transcript:?}");
    assert!(after_ok, "{rust_transcript:?}");
    assert_eq!(rust_transcript, bash_stdout);
    let (during, after) = split_transcript(&rust_transcript);
    assert!(during.contains("\"\\C-x\\C-d\""), "{during:?}");
    assert!(!after.contains("\"\\C-x\\C-d\""), "{after:?}");

    // Without `-m`: the file's vi-insert selection governs both the
    // in-invocation query and the subsequent target.
    let (bash_stdout, bash_markers) = bash_transcript(&path_str, &["bind"]);
    assert_eq!(bash_markers, ["during=0", "after=0"]);
    let (rust_transcript, during_ok, after_ok) = sushline_transcript(&path_str, &[]);
    assert!(during_ok, "{rust_transcript:?}");
    assert!(after_ok, "{rust_transcript:?}");
    assert_eq!(rust_transcript, bash_stdout);
    let (during, after) = split_transcript(&rust_transcript);
    assert!(during.contains("\"\\C-x\\C-d\""), "{during:?}");
    assert!(after.contains("\"\\C-x\\C-d\""), "{after:?}");
    assert_eq!(during, after);

    let _ = std::fs::remove_dir_all(&unique);
}

#[test]
fn bind_r_incomplete_escapes_match_bash() {
    for (operand, seed) in [
        (r"\", r#""\\": abort"#),
        (r"\M-", r#""\200": abort"#),
        (r#""\M-""#, r#""\"\242": abort"#),
        (r"\C-", r#""\C-@": abort"#),
    ] {
        check_bind_r("off", operand, seed, r#""A": abort"#);
    }
    for mode in ["off", "on"] {
        for operand in [r"\M-", r"\M-\C-", r"\C-\M-", r"\M-\M-"] {
            check_bind_r(mode, operand, r#""\200": abort"#, r#""\e\C-@": abort"#);
        }
        check_bind_r(mode, r"\M-\C-", r#""A": abort"#, r#""\e\C-@": abort"#);
        check_bind_r(mode, r"\M-\", r#""\334": abort"#, r#""\e\134": abort"#);
        for operand in [r#""\M-\C-""#, r#""\C-\M-""#] {
            check_bind_r(
                mode,
                operand,
                r#""\042\202": abort"#,
                r#""\042\e\002": abort"#,
            );
        }
        for operand in [r#""\M-\""#, r#""\M-\M-""#] {
            check_bind_r(
                mode,
                operand,
                r#""\042\242": abort"#,
                r#""\042\e\042": abort"#,
            );
        }
    }
}

fn check_bind_r(mode: &str, operand: &str, seed: &str, other: &str) {
    let script = r#"
        bind 'set convert-meta off'
        bind -u abort
        bind "$1" "$2"
        bind "set convert-meta $3"
        bind -r "$4" && bind 'set convert-meta off' && bind -q abort
    "#;
    let bash = bash_oracle_command()
        .env("INPUTRC", "/dev/null")
        .args([
            "--noprofile",
            "--norc",
            "-i",
            "-c",
            script,
            "bash",
            seed,
            other,
            mode,
            operand,
        ])
        .output()
        .expect("bash bind oracle");
    let stderr = String::from_utf8_lossy(&bash.stderr);
    assert!(
        stderr
            .lines()
            .all(|line| line.contains("cannot set terminal process group")
                || line.contains("no job control in this shell")),
        "{operand:?}: {stderr}"
    );
    assert_eq!(bash.status.code(), Some(0), "{operand:?}");
    let mut line = editor();
    let mut bind = line.bind_api();
    bind.apply_line("set convert-meta off").unwrap();
    let result = bind.apply_builtin_args(&["-u", "abort", seed, other]);
    assert!(result.success && result.diagnostics.is_empty());
    bind.apply_line(&format!("set convert-meta {mode}"))
        .unwrap();
    let result = bind.apply_builtin_args(&["-r", operand]);
    assert!(result.success && result.diagnostics.is_empty());
    let query = bind.apply_builtin_args(&["-q", "abort"]);
    assert!(query.success && query.diagnostics.is_empty());
    assert_eq!(
        result.output + &query.output,
        String::from_utf8(bash.stdout).unwrap(),
        "{operand:?}"
    );
}
