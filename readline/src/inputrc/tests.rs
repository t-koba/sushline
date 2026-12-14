use super::*;
use crate::config::Config;

#[cfg(unix)]
#[test]
fn explicit_inputrc_path_preserves_non_utf8_bytes() {
    use std::os::unix::ffi::OsStrExt;

    let path = std::ffi::OsStr::from_bytes(b"/tmp/inputrc-\xff");
    let selected = discover_inputrc_path_from_env(Some(path), None);
    assert_eq!(selected.as_os_str().as_bytes(), path.as_bytes());
}

#[test]
fn reports_invalid_set_directives_like_gnu_readline() {
    let config = Config::default();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();

    let diagnostics = InputrcParser::new()
        .parse_str(
            "set bell-style no-such-style\nset no-such-variable on\nset editing-mode vi\n",
            &config,
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert_eq!(diagnostics.len(), 2);
    assert_eq!(diagnostics[0].line, 1);
    assert_eq!(diagnostics[0].variable, "bell-style");
    assert_eq!(
        diagnostics[0].message,
        "could not set value to `no-such-style'"
    );
    assert!(diagnostics[0].path.is_none());
    assert_eq!(diagnostics[1].line, 2);
    assert_eq!(diagnostics[1].variable, "no-such-variable");
    assert_eq!(diagnostics[1].message, "unknown variable name");
    // The valid directive after the invalid ones still applies.
    assert_eq!(keymap.current(), &KeyMapName::ViInsert);
}

#[test]
fn accepts_the_set_values_gnu_readline_accepts() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();

    let diagnostics = InputrcParser::new()
        .parse_str(
            "set bell-style on\nset bell-style visible\nset bell-style NONE\nset editing-mode vi-command\nset editing-mode emacs-standard\nset comment-begin ##\n",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    // GNU stores the canonical value of the variables it normalizes.
    assert_eq!(variables["bell-style"], "none");
    assert_eq!(variables["editing-mode"], "emacs");
    assert_eq!(keymap.current(), &KeyMapName::EmacsStandard);
}

#[test]
fn final_bare_cr_is_preserved_in_unterminated_binding() {
    let mut cr_keymap = KeyMap::emacs_default();
    let mut cr_variables = Variables::new();
    InputrcParser::new()
        .parse_bytes(
            b"\"\\C-o\": backward-char\r",
            &Config::default(),
            &mut cr_keymap,
            &mut cr_variables,
        )
        .unwrap();
    assert!(!matches!(
        cr_keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(KeyBinding::Command(EditCommand::BackwardChar))
    ));

    let mut control_keymap = KeyMap::emacs_default();
    let mut control_variables = Variables::new();
    InputrcParser::new()
        .parse_bytes(
            b"\"\\C-o\": backward-char",
            &Config::default(),
            &mut control_keymap,
            &mut control_variables,
        )
        .unwrap();
    assert_eq!(
        control_keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Command(EditCommand::BackwardChar))
    );
}

#[test]
fn numeric_set_values_store_canonical_strings() {
    // Eighteen spellings per setting: the earlier four controls plus the
    // finite Bash-hosted Readline bind -v matrix. Expected columns are display
    // width, history size, and the three nonnegative settings, respectively.
    const CASES: [(&str, [&str; 3]); 18] = [
        ("100", ["100", "100", "100"]),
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
    for (name, column) in SETTINGS {
        for (value, stored) in CASES {
            let expected = stored[column];
            let mut keymap = KeyMap::emacs_default();
            let mut variables = Variables::new();
            let diagnostics = InputrcParser::new()
                .parse_str(
                    &format!("set {name} 100\nset {name} {value}\n"),
                    &Config::default(),
                    &mut keymap,
                    &mut variables,
                )
                .unwrap();
            assert!(diagnostics.is_empty(), "{name} {value}: {diagnostics:?}");
            assert_eq!(variables[name], expected, "set {name} {value}");
            assert_eq!(
                variables.get_bytes(name).map(Vec::as_slice),
                Some(expected.as_bytes()),
            );
        }
    }
}

#[test]
fn numeric_set_normalization_preserves_nonnumeric_values() {
    for value in ["0100", "+100", "-1", "a b"] {
        assert_eq!(
            normalize_variable_value("comment-begin", value).as_deref(),
            Some(value),
        );
    }
}

#[test]
fn unquotes_set_values_like_gnu_readline() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();

    let diagnostics = InputrcParser::new()
        .parse_str(
            "set comment-begin \"\"\nset bell-style \"none\"\nset editing-mode \"vi-command\"\nset bell-style \"bogus\"\n",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    // GNU reads the value without the surrounding quotes, so the empty
    // value is empty and the rejected value is reported unquoted.
    assert_eq!(diagnostics.len(), 2);
    assert_eq!(diagnostics[0].variable, "comment-begin");
    assert_eq!(diagnostics[0].message, "could not set value to `'");
    assert_eq!(diagnostics[1].variable, "bell-style");
    assert_eq!(diagnostics[1].message, "could not set value to `bogus'");
    assert_eq!(variables["bell-style"], "none");
    assert_eq!(variables["editing-mode"], "vi");
    // GNU derives the keymap variable from the editing mode.
    assert_eq!(variables["keymap"], "vi-insert");
    assert_eq!(keymap.current(), &KeyMapName::ViInsert);
}

#[test]
fn empty_quoted_bell_style_value_selects_audible() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();

    let diagnostics = InputrcParser::new()
        .parse_str(
            "set bell-style none\nset bell-style \"\"\n",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(variables["bell-style"], "audible");
}

#[test]
fn empty_bell_style_value_selects_audible() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();

    let diagnostics = InputrcParser::new()
        .parse_str(
            "set bell-style none\nset bell-style\n",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(variables["bell-style"], "audible");
}

#[test]
fn rejects_the_set_values_gnu_readline_rejects() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();

    let diagnostics = InputrcParser::new()
        .parse_str(
            "set comment-begin\nset editing-mode em\nset keymap not-a-keymap\n",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert_eq!(diagnostics.len(), 3);
    assert_eq!(diagnostics[0].variable, "comment-begin");
    assert_eq!(diagnostics[0].message, "could not set value to `'");
    assert_eq!(diagnostics[1].variable, "editing-mode");
    assert_eq!(diagnostics[1].message, "could not set value to `em'");
    assert_eq!(diagnostics[2].variable, "keymap");
    assert_eq!(
        diagnostics[2].message,
        "could not set value to `not-a-keymap'"
    );
}

#[test]
fn sushline_vi_register_command_is_opt_in_for_inputrc_bindings() {
    let config = Config::default();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    assert!(!variables.is_on("sushline-vi-registers"));

    InputrcParser::new()
        .parse_str(
            "set keymap vi-command\n\"Q\": vi-set-register",
            &config,
            &mut keymap,
            &mut variables,
        )
        .unwrap();
    assert!(keymap.lookup(&KeyMapName::ViCommand, b"Q").is_none());

    InputrcParser::new()
        .parse_str(
            "set sushline-vi-registers on\nset keymap vi-command\n\"Q\": vi-set-register",
            &config,
            &mut keymap,
            &mut variables,
        )
        .unwrap();
    assert!(variables.is_on("sushline-vi-registers"));
    assert_eq!(
        keymap.lookup(&KeyMapName::ViCommand, b"Q"),
        Some(&KeyBinding::NamedCommand("vi-set-register".to_string()))
    );
}

#[test]
fn parses_variables_bindings_and_conditionals() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let config = Config {
        application_name: "Bash".to_string(),
        ..Default::default()
    };
    InputrcParser::new()
        .parse_str(
            r#"
                set editing-mode emacs
                "\C-x\C-a": beginning-of-line
                $if Bash
                "\C-o": "echo hi"
                $endif
                "#,
            &config,
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert_eq!(variables["editing-mode"], "emacs");
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x18, 0x01]),
        Some(&KeyBinding::Command(EditCommand::BeginningOfLine))
    );
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"echo hi".to_vec()))
    );
}

#[test]
fn uppercase_condition_directives_skip_false_branch() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            "set completion-ignore-case off\n\
             $IF completion-ignore-case = off\n\
             set bell-style visible\n\
             $ELSE\n\
             set bell-style none\n\
             $ENDIF\n\
             set comment-begin after\n",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert_eq!(variables["completion-ignore-case"], "off");
    // The ELSE branch is inactive at `$ENDIF`; the sentinel proves that the
    // uppercase directive popped the conditional instead of hiding a skipped
    // branch.
    assert_eq!(variables["bell-style"], "visible");
    assert_eq!(variables["comment-begin"], "after");
}

#[test]
fn ignores_unknown_variables_and_treats_unknown_bool_values_as_off() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
            .parse_str(
                "set completion-query-items many\nset not-a-readline-variable on\nset completion-ignore-case maybe\nset disable-completion",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
    assert_eq!(variables["completion-query-items"], "0");
    assert!(!variables.contains_key("not-a-readline-variable"));
    assert_eq!(variables["completion-ignore-case"], "off");
    assert_eq!(variables["disable-completion"], "on");
}

#[test]
fn history_search_delimiter_chars_is_not_a_readline_variable() {
    // GNU Readline 8.3 has no `history-search-delimiter-chars` variable
    // (`bind` rejects it as unknown), so setting it stores nothing and the
    // omitted-`?` needle scans to the end of the line regardless.
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            "set history-search-delimiter-chars X",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();
    assert!(!variables.contains_key("history-search-delimiter-chars"));
}

#[test]
fn histchars_family_variables_are_not_readline_variables() {
    // GNU rejects `histchars`, `history-word-delimiters`,
    // `history-no-expand-chars`, and `history-quotes-inhibit-expansion` as
    // unknown, so none of them may be stored.
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            "set histchars %~#\nset history-word-delimiters XYZ\nset history-no-expand-chars XYZ\nset history-quotes-inhibit-expansion on",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();
    for name in [
        "histchars",
        "history-word-delimiters",
        "history-no-expand-chars",
        "history-quotes-inhibit-expansion",
    ] {
        assert!(!variables.contains_key(name), "{name}");
    }
}

#[test]
fn ignores_invalid_editing_mode_and_keymap_values() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
            .parse_str(
                "set editing-mode vi\nset editing-mode readline-but-not-real\nset keymap vi-command\nset keymap not-a-keymap",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
    assert_eq!(variables["editing-mode"], "vi");
    assert_eq!(variables["keymap"], "vi");
    assert_eq!(keymap.current(), &KeyMapName::ViInsert);
}

#[test]
fn reports_unknown_directives_and_ignores_unknown_function_bindings() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let diagnostics = InputrcParser::new()
        .parse_str(
            "$unknown directive\n\"\\C-x\\C-a\": not-a-real-function\n\"\\C-o\": end-of-line",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].path, None);
    assert_eq!(diagnostics[0].line, 1);
    assert_eq!(diagnostics[0].variable, "unknown");
    assert_eq!(diagnostics[0].message, "unknown parser directive");
    assert!(
        keymap
            .lookup(&KeyMapName::EmacsStandard, &[0x18, 0x01])
            .is_none()
    );
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Command(EditCommand::EndOfLine))
    );
}

#[test]
fn inactive_include_is_recognized_but_not_loaded() {
    let dir = tempfile::tempdir().unwrap();
    let include = dir.path().join("inactive.inputrc");
    fs::write(&include, "set completion-ignore-case on\n").unwrap();
    let source = format!(
        "$if version < 0.0\n$include {}\n$endif\n",
        include.display()
    );
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let diagnostics = InputrcParser::new()
        .parse_str(&source, &Config::default(), &mut keymap, &mut variables)
        .unwrap();

    assert!(diagnostics.is_empty());
    assert!(!variables.is_on("completion-ignore-case"));
}

#[test]
fn keymap_variable_selects_binding_target_without_changing_runtime_map() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            "set editing-mode vi\nset keymap vi-command\nq: accept-line",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert_eq!(keymap.current(), &KeyMapName::ViInsert);
    assert!(matches!(
        keymap.lookup(&KeyMapName::ViCommand, b"q"),
        Some(KeyBinding::Command(EditCommand::AcceptLine))
    ));
    assert!(matches!(
        keymap.lookup(&KeyMapName::ViInsert, b"q"),
        Some(KeyBinding::Command(EditCommand::SelfInsert))
    ));
}

#[test]
fn parses_gnu_style_conditions_and_trailing_function_text() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            r#"
                $if version >= 8.0
                "\C-a": beginning-of-line trailing documentation is ignored
                $endif
                $if mode > vi
                "\C-]": end-of-line
                $endif
                $if mode=emacs
                "\C-o": "mode"
                $endif
                $if completion-ignore-case=on
                "\C-x\C-b": end-of-line
                $endif
                "#,
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x01]),
        Some(&KeyBinding::Command(EditCommand::BeginningOfLine))
    );
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"mode".to_vec()))
    );
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x18, 0x02]),
        None
    );
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x1d]),
        Some(&KeyBinding::NamedCommand("character-search".to_string()))
    );
}

#[test]
fn default_matches_new_for_includes() {
    let dir = tempfile::tempdir().unwrap();
    let include = dir.path().join("included.inputrc");
    fs::write(&include, "set completion-ignore-case on").unwrap();
    let source = format!("$include {}", include.display());

    for parser in [InputrcParser::new(), InputrcParser::default()] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        parser
            .parse_str(&source, &Config::default(), &mut keymap, &mut variables)
            .unwrap();
        assert!(variables.is_on("completion-ignore-case"));
    }
}

#[test]
fn uppercase_include_loads_child() {
    let dir = tempfile::tempdir().unwrap();
    let include = dir.path().join("included.inputrc");
    fs::write(&include, "set completion-ignore-case on").unwrap();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            &format!("$INCLUDE {}\n", include.display()),
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert!(variables.is_on("completion-ignore-case"));
}

#[test]
fn default_matches_new_for_version_predicates() {
    let source = r#"
        $if version >= 8.0
        z: beginning-of-line
        $else
        z: end-of-line
        $endif
    "#;

    for parser in [InputrcParser::new(), InputrcParser::default()] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        parser
            .parse_str(source, &Config::default(), &mut keymap, &mut variables)
            .unwrap();
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, b"z"),
            Some(&KeyBinding::Command(EditCommand::BeginningOfLine))
        );
    }
}

#[test]
fn ignores_active_include_read_errors() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            "$include definitely-not-present.inputrc\n\"\\C-o\": end-of-line",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Command(EditCommand::EndOfLine))
    );
}

#[cfg(unix)]
#[test]
fn ignores_active_include_permission_denied() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let include = dir.path().join("unreadable.inputrc");
    fs::write(&include, "set completion-ignore-case on\n").unwrap();
    fs::set_permissions(&include, fs::Permissions::from_mode(0o0)).unwrap();
    match fs::File::open(&include) {
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
        Ok(_) => {
            // Privileged test processes can bypass mode bits; there is no
            // unreadable-file case to assert in this process.
            return;
        }
        Err(error) => panic!("could not validate the test-owned include: {error}"),
    }

    let outer = dir.path().join("outer.inputrc");
    fs::write(
        &outer,
        format!(
            "set completion-ignore-case off\n$include {}\n\"\\C-o\": end-of-line\n",
            include.display()
        ),
    )
    .unwrap();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let diagnostics = InputrcParser::new()
        .parse_file(&outer, &Config::default(), &mut keymap, &mut variables)
        .unwrap();

    assert!(diagnostics.is_empty());
    assert!(!variables.is_on("completion-ignore-case"));
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Command(EditCommand::EndOfLine))
    );
}

#[test]
fn include_path_spellings_follow_the_measured_gnu_rule() {
    // Only directive-leading and separating whitespace is skipped. Quotes,
    // internal whitespace and trailing whitespace are literal filename bytes.
    let dir = tempfile::tempdir().unwrap();
    let paths = [
        "plain.inputrc",
        "included file.inputrc",
        "repeated  spaces.inputrc",
        "internal\ttab.inputrc",
        "trailing.inputrc ",
        "trailing.inputrc\t",
        "\"quoted.inputrc\"",
        "'quoted.inputrc'",
    ]
    .map(|name| dir.path().join(name).display().to_string());
    for path in &paths {
        fs::write(path, "set completion-ignore-case on").unwrap();
    }
    let plain = &paths[0];
    let spaced = &paths[1];
    for (spelling, expected) in paths
        .iter()
        .map(|path| (format!("$include {path}"), "on"))
        .chain([
            (format!("$include \t  {plain}"), "on"),
            (format!(" \t$include {plain}"), "on"),
            (format!("$include \"{plain}\""), "off"),
            (format!("$include \"{spaced}\""), "off"),
            (format!("$include '{plain}'"), "off"),
            (format!("$include {plain} "), "off"),
            (format!("$include {plain}\t"), "off"),
        ])
    {
        // Exercise the final unterminated line and the LF ending. A CRLF
        // ending leaves its CR in the filename; that measured rule has its
        // own test below.
        for ending in ["", "\n"] {
            let mut keymap = KeyMap::emacs_default();
            let mut variables = Variables::new();
            InputrcParser::new()
                .parse_str(
                    &format!("set completion-ignore-case off\n{spelling}{ending}"),
                    &Config::default(),
                    &mut keymap,
                    &mut variables,
                )
                .unwrap();
            assert_eq!(
                variables["completion-ignore-case"], expected,
                "spelling {spelling:?}, ending {ending:?}"
            );
        }
    }
}

#[test]
fn crlf_include_path_keeps_terminal_cr() {
    // Measured on the pinned 8.3 host: the CR of a CRLF ending is the
    // include filename's final byte, so only a CR-named file loads.
    for (file_name, ending, expected) in [
        ("included.inputrc\r", "\r\n", true),
        ("included.inputrc", "\r\n", false),
        ("included.inputrc", "\n", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let include = dir.path().join(file_name);
        fs::write(&include, "set completion-ignore-case on").unwrap();
        let base = dir.path().join("included.inputrc");
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        InputrcParser::new()
            .parse_str(
                &format!("$include {}{ending}", base.display()),
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert_eq!(
            variables.is_on("completion-ignore-case"),
            expected,
            "file {file_name:?}, ending {ending:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bare_cr_include_path_keeps_terminal_cr() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("included.inputrc");
    let cr_suffixed = dir.path().join("included.inputrc\r");
    fs::write(
        &plain,
        "set completion-ignore-case on\nset editing-mode vi\n",
    )
    .unwrap();
    fs::write(
        &cr_suffixed,
        "set completion-ignore-case off\nset editing-mode vi\n",
    )
    .unwrap();
    let outer = dir.path().join("outer.inputrc");

    for (ending, expected_ignore_case) in [("\n", true), ("\r", false)] {
        let source = format!(
            "set completion-ignore-case off\nset editing-mode emacs\n$include {}{ending}",
            plain.display()
        );
        fs::write(&outer, source).unwrap();
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_file(&outer, &Config::default(), &mut keymap, &mut variables)
            .unwrap();

        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(
            variables.is_on("completion-ignore-case"),
            expected_ignore_case
        );
        assert_eq!(keymap.current(), &KeyMapName::ViInsert);
    }
}

#[test]
fn include_paths_leave_dollar_vars_unexpanded() {
    // GNU does not expand $VAR in $include: the literal `$...` path misses
    // and is skipped. The pinned $HOME case (child-process env) lives in the
    // oracle include-path-rules test; no process environment is mutated here.
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            "$include $SUSHLINE_INPUTRC_INCLUDE_DIR/included.inputrc\n\"\\C-o\": end-of-line",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();
    // Would be `on` under env expansion; stays absent when left literal.
    assert!(!variables.contains_key("completion-ignore-case"));
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Command(EditCommand::EndOfLine))
    );
}

#[test]
fn unknown_tilde_user_include_is_silently_skipped() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            "$include ~sushline-nonexistent-user-xyz/definitely-not-present.inputrc\n\"\\C-o\": end-of-line",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();

    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Command(EditCommand::EndOfLine))
    );
}

#[test]
fn tilde_include_path_distinguishes_absent_empty_and_set_home() {
    for (home, expected) in [
        (None, "/synthetic-passwd-home/marker.inputrc"),
        (Some(""), "/marker.inputrc"),
        (Some("/synthetic-home"), "/synthetic-home/marker.inputrc"),
    ] {
        let mut lookups = 0;
        let path = expand_include_path_with_home(
            "~/marker.inputrc",
            home.map(std::ffi::OsStr::new),
            |user| {
                assert_eq!(user, None, "fallback must look up the current UID");
                lookups += 1;
                Some(std::ffi::OsString::from("/synthetic-passwd-home"))
            },
        );
        assert_eq!(path, Some(PathBuf::from(expected)));
        assert_eq!(lookups, usize::from(home.is_none()));
    }
}

#[test]
fn absent_home_with_unavailable_account_preserves_relative_include() {
    let path = expand_include_path_with_home("~/marker.inputrc", None, |user| {
        assert_eq!(user, None);
        None
    });
    assert_eq!(path, Some(PathBuf::from("~/marker.inputrc")));
}

#[test]
fn tilde_user_include_uses_synthetic_nss_home_not_home_variable() {
    // This synthetic NSS account need not exist in the host's /etc/passwd.
    for (spelling, expected) in [
        ("~sushline-inputrc", "/synthetic-nss-home"),
        (
            "~sushline-inputrc/marker.inputrc",
            "/synthetic-nss-home/marker.inputrc",
        ),
        ("~missing/marker.inputrc", "~missing/marker.inputrc"),
    ] {
        assert_eq!(
            expand_include_path_with_home(
                spelling,
                Some(std::ffi::OsStr::new("/unrelated-home")),
                |user| match user.expect("must use named-account lookup") {
                    b"sushline-inputrc" => Some(std::ffi::OsString::from("/synthetic-nss-home")),
                    b"missing" => None,
                    other => panic!("unexpected account: {other:?}"),
                },
            ),
            Some(PathBuf::from(expected)),
        );
    }
}

#[test]
fn unknown_tilde_user_include_preserves_relative_cwd_marker_path() {
    let spelling = "~sushline-no-such-user/marker.inputrc";
    let path = expand_include_path_with_home(spelling, None, |user| {
        assert_eq!(user, Some(b"sushline-no-such-user".as_slice()));
        None // Synthetic lookup failure, independent of the host's accounts.
    })
    .unwrap();
    assert_eq!(path, PathBuf::from(spelling));
    assert!(path.is_relative());

    let cwd = tempfile::tempdir().unwrap();
    let marker_dir = cwd.path().join("~sushline-no-such-user");
    fs::create_dir(&marker_dir).unwrap();
    let marker = marker_dir.join("marker.inputrc");
    let contents = "set completion-ignore-case on\n";
    fs::write(&marker, contents).unwrap();
    // Resolve against a test-owned CWD without changing the process CWD.
    let resolved = cwd.path().join(path);
    assert_eq!(resolved, marker);
    assert_eq!(fs::read_to_string(resolved).unwrap(), contents);
}

#[test]
fn failed_tilde_user_lookup_preserves_relative_cwd_marker_path() {
    let spelling = "~sushline-lookup-error-inputrc/marker.inputrc";
    let lookup_error = std::io::Error::from(std::io::ErrorKind::Other);
    let path = expand_include_path_with_home(spelling, None, |user| {
        assert_eq!(user, Some(b"sushline-lookup-error-inputrc".as_slice()));
        // The resolver receives None for unavailable account data, regardless
        // of whether lookup failed or the account was simply absent.
        Err::<std::ffi::OsString, _>(lookup_error).ok()
    })
    .unwrap();
    assert_eq!(path, PathBuf::from(spelling));
    assert!(path.is_relative());

    let cwd = tempfile::tempdir().unwrap();
    let marker_dir = cwd.path().join("~sushline-lookup-error-inputrc");
    fs::create_dir(&marker_dir).unwrap();
    let marker = marker_dir.join("marker.inputrc");
    let contents = "set completion-ignore-case on\n";
    fs::write(&marker, contents).unwrap();
    // Model CWD-relative resolution without a process-global chdir.
    let resolved = cwd.path().join(path);
    assert_eq!(resolved, marker);
    assert_eq!(fs::read_to_string(resolved).unwrap(), contents);
}

#[test]
fn empty_home_tilde_user_include_is_skipped() {
    // Pinned GNU Readline 8.3 skips an empty named home rather than using CWD.
    let path = expand_include_path_with_home(
        "~sushline-empty-home-inputrc/marker.inputrc",
        None,
        |user| {
            assert_eq!(user, Some(b"sushline-empty-home-inputrc".as_slice()));
            Some(std::ffi::OsString::new())
        },
    );
    assert_eq!(path, None);
}

#[cfg(unix)]
#[test]
fn known_tilde_user_include_loads_a_test_owned_file() {
    let current_uid = unsafe { libc::getuid() };
    let require_fixture = std::env::var_os("SUSHLINE_REQUIRE_NAMED_USER_INCLUDE_TEST").is_some();
    let Ok(passwd) = fs::read_to_string("/etc/passwd") else {
        let message = "named-user inputrc include test requires readable /etc/passwd";
        if require_fixture {
            panic!("{message}");
        }
        eprintln!("skipping {message}");
        return;
    };
    let Some((username, home)) = passwd.lines().find_map(|line| {
        let fields = line.split(':').collect::<Vec<_>>();
        (fields.len() > 5 && fields[2].parse::<libc::uid_t>().ok() == Some(current_uid))
            .then(|| (fields[0].to_string(), PathBuf::from(fields[5])))
    }) else {
        let message = "named-user inputrc include test requires a current UID entry in /etc/passwd";
        if require_fixture {
            panic!("{message}");
        }
        eprintln!("skipping {message}");
        return;
    };
    let temp_dir = match tempfile::Builder::new()
        .prefix("sushline-inputrc-")
        .tempdir_in(&home)
    {
        Ok(temp_dir) => temp_dir,
        Err(error) => {
            let message = format!(
                "named-user inputrc include test requires a writable account-home tempdir: {error}"
            );
            if require_fixture {
                panic!("{message}");
            }
            eprintln!("skipping {message}");
            return;
        }
    };
    let relative_dir = temp_dir
        .path()
        .strip_prefix(&home)
        .expect("temporary directory is inside the account home")
        .to_str()
        .expect("test-owned path is UTF-8");
    fs::write(
        temp_dir.path().join("included.inputrc"),
        "set completion-ignore-case on\n",
    )
    .expect("write test-owned include file");

    let source = format!("$include ~{username}/{relative_dir}/included.inputrc\n");
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(&source, &Config::default(), &mut keymap, &mut variables)
        .expect("parse named-user include");

    assert!(variables.is_on("completion-ignore-case"));
}

#[test]
fn cyclic_include_hits_depth_protection() {
    let dir = tempfile::tempdir().unwrap();
    let loop_file = dir.path().join("loop.inputrc");
    fs::write(&loop_file, format!("$include {}", loop_file.display())).unwrap();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let err = InputrcParser::new()
        .parse_file(&loop_file, &Config::default(), &mut keymap, &mut variables)
        .expect_err("cyclic $include must hit depth protection");
    assert!(
        err.message.contains("include depth exceeded"),
        "unexpected error: {err:?}"
    );
}

#[test]
fn mutually_recursive_includes_hit_depth_protection() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.inputrc");
    let second = dir.path().join("second.inputrc");
    fs::write(&first, format!("$include {}\n", second.display())).unwrap();
    fs::write(&second, format!("$include {}\n", first.display())).unwrap();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let err = InputrcParser::new()
        .parse_file(&first, &Config::default(), &mut keymap, &mut variables)
        .expect_err("two-file $include cycle must hit depth protection");
    assert!(
        err.message.contains("include depth exceeded"),
        "unexpected error: {err:?}"
    );
}

fn write_acyclic_include_chain(dir: &std::path::Path, included_files: usize) -> PathBuf {
    assert!(included_files > 0);
    let chain: Vec<PathBuf> = (0..included_files)
        .map(|depth| dir.join(format!("chain-{depth}.inputrc")))
        .collect();
    for depth in (0..chain.len()).rev() {
        let contents = if let Some(child) = chain.get(depth + 1) {
            format!("$include {}\n", child.display())
        } else {
            "set completion-ignore-case on\n".to_string()
        };
        fs::write(&chain[depth], contents).unwrap();
    }
    let main = dir.join("main.inputrc");
    fs::write(&main, format!("$include {}\n", chain[0].display())).unwrap();
    main
}

#[test]
fn acyclic_include_chain_at_depth_18_applies_leaf_setting() {
    let dir = tempfile::tempdir().unwrap();
    let main = write_acyclic_include_chain(dir.path(), 18);
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_file(&main, &Config::default(), &mut keymap, &mut variables)
        .expect("measured 18-deep acyclic $include chain is accepted");
    assert!(variables.is_on("completion-ignore-case"));
}

#[test]
fn acyclic_include_chain_at_depth_32_applies_leaf_setting() {
    let dir = tempfile::tempdir().unwrap();
    let main = write_acyclic_include_chain(dir.path(), 32);
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_file(&main, &Config::default(), &mut keymap, &mut variables)
        .expect("measured 32-deep acyclic $include chain is accepted");
    assert!(variables.is_on("completion-ignore-case"));
}

#[test]
fn acyclic_include_chain_respects_configured_depth_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let main = write_acyclic_include_chain(dir.path(), 33);
    let source = fs::read_to_string(&main).unwrap();
    let parser = InputrcParser::new();
    assert_eq!(Config::default().inputrc_max_include_depth, 32);
    for config in [
        Config::default(),
        Config {
            inputrc_max_include_depth: 33,
            ..Config::default()
        },
    ] {
        for entry in ["file", "str", "bytes"] {
            let mut keymap = KeyMap::emacs_default();
            let mut variables = Variables::new();
            let result = match entry {
                "file" => parser.parse_file(&main, &config, &mut keymap, &mut variables),
                "str" => parser.parse_str(&source, &config, &mut keymap, &mut variables),
                "bytes" => {
                    parser.parse_bytes(source.as_bytes(), &config, &mut keymap, &mut variables)
                }
                _ => unreachable!(),
            };
            if config.inputrc_max_include_depth == 33 {
                result.expect("configured 33-deep acyclic $include chain is accepted");
                assert!(variables.is_on("completion-ignore-case"));
            } else {
                let err = result.expect_err("default budget rejects a 33-deep $include chain");
                assert_eq!(err.message, "inputrc include depth exceeded");
                assert!(!variables.is_on("completion-ignore-case"));
            }
        }
    }
}

#[test]
fn finite_recursive_include_observes_variable_changes() {
    let dir = tempfile::tempdir().unwrap();
    let recursive = dir.path().join("recursive.inputrc");
    fs::write(
        &recursive,
        format!(
            "$if completion-ignore-case = on\nset completion-ignore-case off\n$include {}\n$endif\n",
            recursive.display()
        ),
    )
    .unwrap();
    let source = format!(
        "set completion-ignore-case on\n$include {}\n",
        recursive.display()
    );
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(&source, &Config::default(), &mut keymap, &mut variables)
        .expect("state-dependent recursive include terminates");
    assert!(!variables.is_on("completion-ignore-case"));
}

#[test]
fn parses_valid_binding_before_non_utf8_trailing_comment() {
    let mut bytes = br##""\C-o": beginning-of-line # comment "##.to_vec();
    bytes.push(0xff);
    bytes.push(b'\n');
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();

    InputrcParser::new()
        .parse_bytes(&bytes, &Config::default(), &mut keymap, &mut variables)
        .unwrap();

    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Command(EditCommand::BeginningOfLine))
    );
}

#[test]
fn parses_valid_binding_before_bare_non_utf8_trailing_bytes() {
    let mut bytes = br##""\C-o": beginning-of-line trailing "##.to_vec();
    bytes.push(0xff);
    bytes.push(b'\n');
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();

    InputrcParser::new()
        .parse_bytes(&bytes, &Config::default(), &mut keymap, &mut variables)
        .unwrap();

    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Command(EditCommand::BeginningOfLine))
    );
}

#[test]
fn does_not_strip_non_utf8_comments_from_set_directives() {
    let mut bytes = b"set bell-style none # comment ".to_vec();
    bytes.push(0xff);
    bytes.push(b'\n');
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&Config::default());

    InputrcParser::new()
        .parse_bytes(&bytes, &Config::default(), &mut keymap, &mut variables)
        .unwrap();

    assert_eq!(variables["bell-style"], "audible");
}

#[test]
fn crlf_boolean_set_values_do_not_select_lf_conditions() {
    for variable in ["completion-ignore-case", "show-all-if-ambiguous"] {
        for (ending, expected_value, selected) in [("\r\n", "off", false), ("\n", "on", true)] {
            let inputrc =
                format!("set {variable} on{ending}$if {variable} = on\n\"\\C-o\": \"M\"\n$endif\n");
            let mut keymap = KeyMap::emacs_default();
            let mut variables = Variables::new();
            let diagnostics = InputrcParser::new()
                .parse_str(&inputrc, &Config::default(), &mut keymap, &mut variables)
                .unwrap();

            let expected_binding = if selected {
                KeyBinding::Macro(b"M".to_vec())
            } else {
                KeyBinding::NamedCommand("operate-and-get-next".to_string())
            };
            assert!(diagnostics.is_empty(), "{inputrc:?}: {diagnostics:?}");
            assert_eq!(
                keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
                Some(&expected_binding),
                "{inputrc:?}"
            );
            assert_eq!(variables[variable], expected_value);
        }
    }
}

#[test]
fn crlf_bell_style_enum_does_not_select_lf_condition() {
    for (ending, selected) in [("\r\n", false), ("\n", true)] {
        let inputrc = format!(
            "set bell-style visible{ending}$if bell-style = visible\n\"\\C-o\": \"M\"\n$endif\n"
        );
        let config = Config::default();
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::default_for_config(&config);
        InputrcParser::new()
            .parse_str(&inputrc, &config, &mut keymap, &mut variables)
            .unwrap();

        let expected_binding = if selected {
            KeyBinding::Macro(b"M".to_vec())
        } else {
            KeyBinding::NamedCommand("operate-and-get-next".to_string())
        };
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            Some(&expected_binding),
            "{inputrc:?}"
        );
        assert_eq!(
            variables["bell-style"],
            if selected { "visible" } else { "audible" }
        );
    }
}

#[test]
fn crlf_backward_char_binding_unbinds_unlike_lf() {
    for (inputrc, expected) in [
        ("\"\\C-o\": backward-char\r\n", None),
        (
            "\"\\C-o\": backward-char\n",
            Some(KeyBinding::Command(EditCommand::BackwardChar)),
        ),
    ] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(inputrc, &Config::default(), &mut keymap, &mut variables)
            .unwrap();

        assert!(diagnostics.is_empty(), "{inputrc:?}: {diagnostics:?}");
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            expected.as_ref(),
            "{inputrc:?}"
        );
    }
}

#[test]
fn crlf_and_final_bare_cr_quoted_macros_include_quote_and_cr_unlike_lf() {
    for (inputrc, expected) in [
        ("\"\\C-o\": \"TRUE\"\r\n", b"TRUE\"\r".as_slice()),
        ("\"\\C-o\": \"TRUE\"\n", b"TRUE".as_slice()),
        ("\"\\C-o\": \"TRUE\"\r", b"TRUE\"\r".as_slice()),
    ] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(inputrc, &Config::default(), &mut keymap, &mut variables)
            .unwrap();

        assert!(diagnostics.is_empty(), "{inputrc:?}: {diagnostics:?}");
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            Some(&KeyBinding::Macro(expected.to_vec())),
            "{inputrc:?}"
        );
    }
}

#[test]
fn parses_quoted_macros_before_valid_trailing_text() {
    let inputrc = r#"
"\C-o": "hello" trailing
"\C-p": 'world' # comment
"#;
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();

    InputrcParser::new()
        .parse_str(inputrc, &Config::default(), &mut keymap, &mut variables)
        .unwrap();

    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"hello".to_vec()))
    );
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x10]),
        Some(&KeyBinding::Macro(b"world".to_vec()))
    );
}

#[test]
fn parses_quoted_macros_before_non_utf8_trailing_bytes() {
    for (line, key, expected) in [
        (
            br##""\C-o": "hello" trailing "##.as_slice(),
            &[0x0f][..],
            b"hello".as_slice(),
        ),
        (
            br##""\C-p": 'world' # comment "##.as_slice(),
            &[0x10][..],
            b"world".as_slice(),
        ),
    ] {
        let mut bytes = line.to_vec();
        bytes.push(0xff);
        bytes.push(b'\n');
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();

        InputrcParser::new()
            .parse_bytes(&bytes, &Config::default(), &mut keymap, &mut variables)
            .unwrap();

        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, key),
            Some(&KeyBinding::Macro(expected.to_vec()))
        );
    }
}

#[test]
fn binds_raw_non_utf8_byte_inside_double_quoted_key() {
    // Measured Bash 5.3 PTY case: a single raw `0xFF` inside a
    // double-quoted key binds as that key byte; the ASCII `\377` form
    // remains supported by the regular UTF-8 parser.
    let mut bytes = b"\"".to_vec();
    bytes.push(0xff);
    bytes.extend_from_slice(b"\": beginning-of-line\n");
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_bytes(&bytes, &Config::default(), &mut keymap, &mut variables)
        .unwrap();
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0xff]),
        Some(&KeyBinding::Command(EditCommand::BeginningOfLine))
    );
    // Escaped `\377` still binds the same byte through the `str` path.
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            "\"\\377\": beginning-of-line\n",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0xff]),
        Some(&KeyBinding::Command(EditCommand::BeginningOfLine))
    );
}

#[test]
fn raw_non_utf8_key_respects_inactive_nested_conditionals() {
    let mut bytes = b"$if version < 0.0\n".to_vec();
    bytes.push(b'"');
    bytes.push(0xff);
    bytes.extend_from_slice(b"\": beginning-of-line\n\"\\377\": beginning-of-line\n");
    bytes.extend_from_slice(b"$if version >= 0.0\n\"");
    bytes.push(0xfe);
    bytes.extend_from_slice(b"\": beginning-of-line\n$else\n\"");
    bytes.push(0xfc);
    bytes.extend_from_slice(b"\": beginning-of-line\n$endif\n$else\n\"");
    bytes.push(0xfd);
    bytes.extend_from_slice(b"\": end-of-line\n$endif\n");

    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_bytes(&bytes, &Config::default(), &mut keymap, &mut variables)
        .unwrap();

    for key in [0xff, 0xfe, 0xfc] {
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[key]),
            Some(&KeyBinding::Command(EditCommand::SelfInsert))
        );
    }
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0xfd]),
        Some(&KeyBinding::Command(EditCommand::EndOfLine))
    );
}

#[test]
fn raw_non_utf8_key_does_not_salvage_invalid_binding_values() {
    let mut invalid_command = b"\"".to_vec();
    invalid_command.push(0xff);
    invalid_command.extend_from_slice(b"\": beginning-of-line");
    invalid_command.push(0xff);
    invalid_command.push(b'\n');

    let mut invalid_macro = b"\"".to_vec();
    invalid_macro.push(0xff);
    invalid_macro.extend_from_slice(b"\": \"before ");
    invalid_macro.push(0xff);
    invalid_macro.extend_from_slice(b" after\"\n");

    for bytes in [invalid_command, invalid_macro] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        InputrcParser::new()
            .parse_bytes(&bytes, &Config::default(), &mut keymap, &mut variables)
            .unwrap();
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0xff]),
            Some(&KeyBinding::Command(EditCommand::SelfInsert))
        );
    }
}

#[test]
fn parses_measured_raw_0x80_0xfe_and_0xff_binding_values() {
    for (value, expected) in [
        (
            b"beginning-of-line".as_slice(),
            KeyBinding::Command(EditCommand::BeginningOfLine),
        ),
        (
            b"beginning-\x80of-line".as_slice(),
            KeyBinding::Command(EditCommand::BeginningOfLine),
        ),
        (
            b"beginning-\xfeof-line".as_slice(),
            KeyBinding::Command(EditCommand::BeginningOfLine),
        ),
        (
            b"beginning-\xffof-line".as_slice(),
            KeyBinding::Command(EditCommand::BeginningOfLine),
        ),
        (
            b"\"hello\"".as_slice(),
            KeyBinding::Macro(b"hello".to_vec()),
        ),
        (
            b"\"he\x80llo\"".as_slice(),
            KeyBinding::Macro(b"he\x80llo".to_vec()),
        ),
        (
            b"\"he\xfello\"".as_slice(),
            KeyBinding::Macro(b"he\xfello".to_vec()),
        ),
        (
            b"\"he\xffllo\"".as_slice(),
            KeyBinding::Macro(b"he\xffllo".to_vec()),
        ),
        // A measured invalid byte must not split a valid UTF-8 sequence.
        (
            b"\"\xc4\x80\xff\"".as_slice(),
            KeyBinding::Macro(vec![0xc4, 0x80, 0xff]),
        ),
    ] {
        // Both the normal binding dispatch and its conditional guard apply.
        for active in [true, false] {
            let mut bytes = if active {
                Vec::new()
            } else {
                b"$if version < 0.0\n".to_vec()
            };
            bytes.extend_from_slice(b"\"\\C-f\": ");
            bytes.extend_from_slice(value);
            if !active {
                bytes.extend_from_slice(b"\n$endif");
            }
            let mut keymap = KeyMap::emacs_default();
            let mut variables = Variables::new();
            InputrcParser::new()
                .parse_bytes(&bytes, &Config::default(), &mut keymap, &mut variables)
                .unwrap();
            let expected = if active {
                expected.clone()
            } else {
                KeyBinding::Command(EditCommand::ForwardChar)
            };
            assert_eq!(
                keymap.lookup(&KeyMapName::EmacsStandard, &[0x06]),
                Some(&expected)
            );
        }
    }
}

#[test]
fn non_utf8_comment_bytes_do_not_fail_surrounding_lines() {
    // Valid lines survive a Latin-1 0xFF comment byte; eight-bit escapes
    // still decode to bytes.
    let bytes = b"set editing-mode emacs\n# \xff\n\"\\C-o\": \"\\377\"\n".to_vec();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_bytes(&bytes, &Config::default(), &mut keymap, &mut variables)
        .unwrap();
    assert_eq!(variables["editing-mode"], "emacs");
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(vec![0xff]))
    );
    // Same bytes via a file read take the byte path, not read_to_string.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inputrc");
    std::fs::write(&path, &bytes).unwrap();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_file(&path, &Config::default(), &mut keymap, &mut variables)
        .unwrap();
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(vec![0xff]))
    );
}

#[test]
fn eight_bit_escapes_do_not_abort_later_lines() {
    // `"\\400"` wraps to NUL and `"\\x"` stays literal `x` (Bash 5.3
    // oracle); neither fails the file, so the later `set` still applies.
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            "\"\\400\": beginning-of-line\nset bell-style none",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x00]),
        Some(&KeyBinding::Command(EditCommand::BeginningOfLine))
    );
    assert_eq!(variables["bell-style"], "none");

    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            "\"\\x\": beginning-of-line\nset bell-style none",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, b"x"),
        Some(&KeyBinding::Command(EditCommand::BeginningOfLine))
    );
    assert_eq!(variables["bell-style"], "none");

    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            "\"\\777\": beginning-of-line\nset bell-style none",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .unwrap();
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0xff]),
        Some(&KeyBinding::Command(EditCommand::BeginningOfLine))
    );
    assert_eq!(variables["bell-style"], "none");
}

#[test]
fn set_keyword_accepts_case_insensitive_whitespace_runs() {
    for line in [
        "set\tbell-style none\n",
        "set  bell-style none\n",
        "SET bell-style none\n",
        "Set\t bell-style none\n",
    ] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        InputrcParser::new()
            .parse_str(line, &Config::default(), &mut keymap, &mut variables)
            .unwrap_or_else(|err| panic!("line {line:?} must parse: {err:?}"));
        assert_eq!(variables["bell-style"], "none", "line {line:?}");
    }
}

#[test]
fn variable_conditions_compare_raw_case_insensitive_strings() {
    let config = Config::default();
    let keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    variables.insert("completion-ignore-case".into(), "off".into());
    variables.insert("completion-query-items".into(), "100".into());
    variables.insert("comment-begin".into(), "a!=b>=c".into());
    // Arbitrary embedder entries are not Readline variables.
    variables.insert("unknown-variable".into(), "off".into());
    for (condition, expected) in [
        ("editing-mode == emacs", true),
        ("editing-mode != vi", true),
        ("EDITING-MODE == EMACS", true),
        ("editing-mode = emacs", true),
        ("editing-mode\t==emacs", true),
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
        ("unknown-variable == off", false),
        ("unknown-variable != on", false),
        ("completion-query-items == 100", true),
        ("completion-query-items == 0100", false),
        ("completion-query-items != 0100", true),
        ("comment-begin = a!=b>=c", true),
        ("comment-begin == a!=b>=c", true),
        ("comment-begin != a!=b>=c", false),
        ("mode=emacs", true),
        ("mode > vi", false),
        ("version>=8.3", true),
    ] {
        assert_eq!(
            eval_condition(
                condition,
                &config,
                &keymap,
                &variables,
                &KeyMapName::EmacsStandard,
                "8.3",
                None,
            ),
            expected,
            "{condition}",
        );
    }
    assert!(eval_condition(
        &config.application_name,
        &config,
        &keymap,
        &variables,
        &KeyMapName::EmacsStandard,
        "8.3",
        None,
    ));
}

#[test]
fn variable_conditions_compare_only_the_first_rhs_token() {
    // The pinned C-locale/Emacs `==` baseline covers stored "a" vs a / a b / "a"
    // (true / true / false), and stored "a b" vs a b / "a b" (false / false).
    // The matrix below also retains the broader, independently tested cases.
    let config = Config::default();
    let keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    for stored in ["a", "a b"] {
        variables.insert("comment-begin".into(), stored.into());
        for (rhs, matches_a) in [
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
        ] {
            for op in ["=", "==", "!="] {
                let condition = format!("comment-begin {op} {rhs}");
                let matched = stored == "a" && matches_a;
                assert_eq!(
                    eval_condition(
                        &condition,
                        &config,
                        &keymap,
                        &variables,
                        &KeyMapName::EmacsStandard,
                        "8.3",
                        None,
                    ),
                    if op == "!=" { !matched } else { matched },
                    "stored={stored:?}, {condition}",
                );
            }
        }
    }
}

#[test]
fn variable_conditions_follow_mode_and_binding_target_not_stale_defaults() {
    let config = Config::default();
    let mut keymap = KeyMap::emacs_default();
    let variables = Variables::default_for_config(&config);
    keymap.set_current(KeyMapName::ViCommand);
    for condition in ["editing-mode == vi", "keymap == emacs-meta"] {
        assert!(eval_condition(
            condition,
            &config,
            &keymap,
            &variables,
            &KeyMapName::EmacsMeta,
            "8.3",
            None,
        ));
    }
}

#[test]
fn variable_conditions_see_earlier_sets_and_respect_nested_else() {
    let config = Config::default();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    let diagnostics = InputrcParser::new()
        .parse_str(
            r#"
set completion-ignore-case off
$if completion-ignore-case == off
  set completion-ignore-case on
  $if completion-ignore-case == off
    set emacs-mode-string wrong-inner
  $else
    set emacs-mode-string right-inner
  $endif
$else
  set emacs-mode-string wrong-outer
  $if completion-ignore-case == on
    set bell-style none
  $else
    set bell-style visible
  $endif
$endif
set editing-mode vi
$if editing-mode == vi
  set completion-query-items 42
$endif
set editing-mode emacs
set keymap emacs-meta
$if keymap == emacs-meta
  "\C-xa": "right-map"
$else
  "\C-xa": "wrong-map"
$endif
set comment-begin a!=b>=c
$if comment-begin = a!=b>=c
  set completion-display-width 123
$endif
"#,
            &config,
            &mut keymap,
            &mut variables,
        )
        .unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(variables["completion-ignore-case"], "on");
    assert_eq!(variables["completion-query-items"], "42");
    assert_eq!(variables["emacs-mode-string"], "right-inner");
    assert_eq!(variables["bell-style"], "audible");
    assert_eq!(variables["completion-display-width"], "123");
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsMeta, &[0x18, b'a']),
        Some(&KeyBinding::Macro(b"right-map".to_vec()))
    );
}

#[test]
fn pinned_version_mode_and_application_condition_branches() {
    // Exact direct GNU Readline 8.3 primary/fresh-replica fixtures in
    // readline-inputrc-conditions.expected, readline-inputrc-version-inequality.expected,
    // readline-inputrc-version-equality.expected, and
    // readline-inputrc-version-double-equality.expected; no broader grammar/casing claim.
    let config = Config {
        application_name: "sushline-inputrc-conditions-probe".into(),
        ..Config::default()
    };
    for (condition, expected) in [
        ("version >= 8.0", "IF_TRUE"),
        ("version < 8.0", "IF_FALSE"),
        ("version > 8.3", "IF_FALSE"),
        ("version <= 8.3", "IF_TRUE"),
        ("version != 8.3", "IF_FALSE"),
        ("version = 8.3", "IF_TRUE"),
        ("version == 8.3", "IF_TRUE"),
        ("mode=emacs", "IF_TRUE"),
        ("mode=vi", "IF_FALSE"),
        ("sushline-inputrc-conditions-probe", "IF_TRUE"),
        ("unrelated-application", "IF_FALSE"),
    ] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::default_for_config(&config);
        let inputrc = format!(
            "set editing-mode emacs\nset enable-bracketed-paste off\n\
             $if {condition}\n\"\\C-o\": \"IF_TRUE\"\n$else\n\"\\C-o\": \"IF_FALSE\"\n$endif\n"
        );
        let diagnostics = InputrcParser::new()
            .parse_str(&inputrc, &config, &mut keymap, &mut variables)
            .unwrap();
        assert!(diagnostics.is_empty(), "{condition}: {diagnostics:?}");
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            Some(&KeyBinding::Macro(expected.as_bytes().to_vec())),
            "{condition}",
        );
    }
}

#[test]
fn pinned_vi_mode_condition_selects_true_branch() {
    // Exact pinned GNU 8.3 primary/fresh-replica mode-vi-true fixture;
    // no general mode grammar rule is implied.
    let config = Config {
        application_name: "sushline-inputrc-conditions-probe".into(),
        ..Config::default()
    };
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    let inputrc = concat!(
        "set editing-mode vi\nset enable-bracketed-paste off\n",
        "$if mode=vi\n",
        "\"\\C-o\": \"IF_TRUE\"\n",
        "$else\n",
        "\"\\C-o\": \"IF_FALSE\"\n",
        "$endif\n",
    );
    let diagnostics = InputrcParser::new()
        .parse_str(inputrc, &config, &mut keymap, &mut variables)
        .unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(variables["editing-mode"], "vi");
    assert_eq!(variables["keymap"], "vi-insert");
    assert_eq!(keymap.current(), &KeyMapName::ViInsert);
    assert_eq!(
        keymap.lookup(&KeyMapName::ViInsert, &[0x0f]),
        Some(&KeyBinding::Macro(b"IF_TRUE".to_vec())),
    );
}

#[test]
fn pinned_application_condition_case_mismatch_matches_sushline() {
    // The pinned GNU 8.3 primary and fresh-replica reports agree for this exact
    // uppercase-condition/lowercase-application fixture; no broader case-folding
    // rule is implied.
    let config = Config {
        application_name: "sushline-inputrc-conditions-probe".into(),
        ..Config::default()
    };
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    let inputrc = concat!(
        "$if SUSHLINE-INPUTRC-CONDITIONS-PROBE\n",
        "\"\\C-o\": \"IF_TRUE\"\n",
        "$else\n",
        "\"\\C-o\": \"IF_FALSE\"\n",
        "$endif\n",
    );
    let diagnostics = InputrcParser::new()
        .parse_str(inputrc, &config, &mut keymap, &mut variables)
        .unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"IF_TRUE".to_vec())),
    );
}

#[test]
fn pinned_application_condition_reverse_case_mismatch_matches_sushline() {
    // The pinned GNU 8.3 primary and fresh-replica reports agree for this exact
    // lowercase-condition/uppercase-application fixture; no broader case-folding
    // rule is implied.
    let config = Config {
        application_name: "SUSHLINE-INPUTRC-CONDITIONS-PROBE".into(),
        ..Config::default()
    };
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    let inputrc = concat!(
        "$if sushline-inputrc-conditions-probe\n",
        "\"\\C-o\": \"IF_TRUE\"\n",
        "$else\n",
        "\"\\C-o\": \"IF_FALSE\"\n",
        "$endif\n",
    );
    let diagnostics = InputrcParser::new()
        .parse_str(inputrc, &config, &mut keymap, &mut variables)
        .unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"IF_TRUE".to_vec())),
    );
}

#[test]
fn pinned_application_condition_strict_prefix_selects_false_branch() {
    // Exact strict-prefix fixture from pinned GNU 8.3 primary/fresh-replica
    // reports; this does not establish a general prefix-matching rule.
    let config = Config {
        application_name: "sushline-inputrc-conditions-probe".into(),
        ..Config::default()
    };
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    let inputrc = concat!(
        "set editing-mode emacs\nset enable-bracketed-paste off\n",
        "$if sushline-inputrc-conditions\n",
        "\"\\C-o\": \"IF_TRUE\"\n",
        "$else\n",
        "\"\\C-o\": \"IF_FALSE\"\n",
        "$endif\n",
    );
    let diagnostics = InputrcParser::new()
        .parse_str(inputrc, &config, &mut keymap, &mut variables)
        .unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"IF_FALSE".to_vec())),
    );
}

#[test]
fn pinned_application_name_strict_prefix_selects_false_branch() {
    // Exact shorter-application/longer-condition fixture from pinned GNU 8.3 primary/fresh-replica
    // reports; this does not establish a general prefix-matching rule.
    let config = Config {
        application_name: "sushline-inputrc-conditions".into(),
        ..Config::default()
    };
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    let inputrc = concat!(
        "set editing-mode emacs\nset enable-bracketed-paste off\n",
        "$if sushline-inputrc-conditions-probe\n",
        "\"\\C-o\": \"IF_TRUE\"\n",
        "$else\n",
        "\"\\C-o\": \"IF_FALSE\"\n",
        "$endif\n",
    );
    let diagnostics = InputrcParser::new()
        .parse_str(inputrc, &config, &mut keymap, &mut variables)
        .unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"IF_FALSE".to_vec())),
    );
}

#[test]
fn legacy_mode_and_term_conditions_use_compact_assignment_syntax() {
    let config = Config::default();
    let keymap = KeyMap::emacs_default();
    let variables = Variables::default_for_config(&config);
    // Inject TERM rather than changing process-global state in parallel tests.
    // The direct pinned 8.3 cases are term=xterm (true) and
    // term=xterm-256 (false); the remaining rows are parser fixtures.
    for (condition, expected) in [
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
    ] {
        assert_eq!(
            eval_condition(
                condition,
                &config,
                &keymap,
                &variables,
                &KeyMapName::EmacsStandard,
                "8.3",
                Some("xterm-256-color"),
            ),
            expected,
            "{condition}",
        );
    }
}

#[test]
fn legacy_conditions_preserve_rhs_spacing_and_fold_ascii_case() {
    let config = Config::default();
    let keymap = KeyMap::emacs_default();
    let variables = Variables::default_for_config(&config);
    // Additional bounded Bash 5.3 bind -f observations, not general comparisons.
    for (condition, expected) in [
        ("term=XTERM-256-COLOR", true),
        ("term= xterm", false),
        ("term=xterm trailing", false),
        ("mode= emacs", false),
        ("mode=emacs trailing", true),
    ] {
        assert_eq!(
            eval_condition(
                condition,
                &config,
                &keymap,
                &variables,
                &KeyMapName::EmacsStandard,
                "8.3",
                Some("xterm-256-color"),
            ),
            expected,
            "{condition}",
        );
    }
}

#[test]
fn legacy_mode_conditions_follow_inputrc_mutations_not_config_defaults() {
    let config = Config::default();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    InputrcParser::new()
        .parse_str(
            r#"
set editing-mode vi
$if mode=VI
  set completion-query-items 42
$else
  set completion-query-items 7
$endif
set editing-mode emacs
$if mode=EMACS
  set completion-display-width 123
$else
  set completion-display-width 7
$endif
"#,
            &config,
            &mut keymap,
            &mut variables,
        )
        .unwrap();
    assert_eq!(variables["completion-query-items"], "42");
    assert_eq!(variables["completion-display-width"], "123");
}

#[test]
fn legacy_mode_condition_matches_selectable_emacs_submaps() {
    let config = Config::default();
    // Both selectable Emacs starting submaps stay in the emacs family for
    // `$if mode=`, while the vi maps keep their existing `mode=vi` meaning.
    for start in [KeyMapName::EmacsMeta, KeyMapName::EmacsCtlx] {
        let mut keymap = KeyMap::emacs_default();
        keymap.set_current(start.clone());
        let variables = Variables::default_for_config(&config);
        assert!(
            eval_condition(
                "mode=emacs",
                &config,
                &keymap,
                &variables,
                &start,
                "8.3",
                None,
            ),
            "start={start:?}"
        );
        assert!(
            !eval_condition("mode=vi", &config, &keymap, &variables, &start, "8.3", None,),
            "start={start:?}"
        );
        let mut keymap = KeyMap::emacs_default();
        keymap.set_current(start.clone());
        let mut variables = Variables::default_for_config(&config);
        let diagnostics = InputrcParser::new()
            .parse_str(
                concat!(
                    "$if mode=emacs\n",
                    "\"\\C-o\": \"IF_TRUE\"\n",
                    "$else\n",
                    "\"\\C-o\": \"IF_FALSE\"\n",
                    "$endif\n",
                ),
                &config,
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert!(diagnostics.is_empty(), "start={start:?}: {diagnostics:?}");
        assert_eq!(
            keymap.lookup(&start, &[0x0f]),
            Some(&KeyBinding::Macro(b"IF_TRUE".to_vec())),
            "start={start:?}"
        );
    }
    for start in [KeyMapName::ViCommand, KeyMapName::ViInsert] {
        let mut keymap = KeyMap::emacs_default();
        keymap.set_current(start.clone());
        let variables = Variables::default_for_config(&config);
        assert!(
            !eval_condition(
                "mode=emacs",
                &config,
                &keymap,
                &variables,
                &start,
                "8.3",
                None,
            ),
            "start={start:?}"
        );
        assert!(
            eval_condition("mode=vi", &config, &keymap, &variables, &start, "8.3", None,),
            "start={start:?}"
        );
    }
}

#[test]
fn meta_alias_conditions_observe_the_last_write_without_coercion() {
    for (first, second) in [("input-meta", "meta-flag"), ("meta-flag", "input-meta")] {
        for (initial, last) in [("on", "off"), ("off", "on")] {
            let mut keymap = KeyMap::emacs_default();
            let mut variables = Variables::new();
            let inputrc = format!(
                "set {first} {initial}\nset {second} {last}\n\
                 $if {first} = {last}\nset comment-begin matched\n$else\nset comment-begin stale\n$endif\n\
                 $if {second} = {last}\nset emacs-mode-string matched\n$endif\n\
                 $if {first} = {}\nset comment-begin coerced\n$endif\n",
                if last == "on" { "1" } else { "0" },
            );
            let diagnostics = InputrcParser::new()
                .parse_str(&inputrc, &Config::default(), &mut keymap, &mut variables)
                .unwrap();
            assert!(diagnostics.is_empty(), "{diagnostics:?}");
            assert_eq!(variables["comment-begin"], "matched", "{inputrc}");
            assert_eq!(variables["emacs-mode-string"], "matched", "{inputrc}");
            assert_eq!(variables[first], last);
            assert_eq!(variables[second], last);
        }
    }
}

#[test]
fn crlf_conditional_directives_report_diagnostics_and_apply_gnu_bindings() {
    // The same five placements as the PTY fixture, checked at the parser
    // boundary: the CR is a condition-line error for `$if`, part of the
    // unknown-directive name for `$else` and `$endif`. The post-block
    // sentinel is skipped because `$else` left the branch inactive, not
    // because parsing stopped.
    for (case, if_end, else_end, endif_end, diagnostics, ctrl_o, ctrl_t) in [
        (
            "all-lf",
            "\n",
            "\n",
            "\n",
            &[] as &[(usize, &str, &str)],
            KeyBinding::Command(EditCommand::BeginningOfLine),
            KeyBinding::Macro(b"Z".to_vec()),
        ),
        (
            "if-cr",
            "\r\n",
            "\n",
            "\n",
            &[(1, "", "trailing garbage on line: `\r'")],
            KeyBinding::Command(EditCommand::EndOfLine),
            KeyBinding::Macro(b"Z".to_vec()),
        ),
        (
            "else-cr",
            "\n",
            "\r\n",
            "\n",
            &[(3, "else\r", "unknown parser directive")],
            KeyBinding::Command(EditCommand::EndOfLine),
            KeyBinding::Macro(b"Z".to_vec()),
        ),
        (
            "endif-cr",
            "\n",
            "\n",
            "\r\n",
            &[(5, "endif\r", "unknown parser directive")],
            KeyBinding::Command(EditCommand::BeginningOfLine),
            KeyBinding::Command(EditCommand::TransposeChars),
        ),
        (
            "all-cr",
            "\r\n",
            "\r\n",
            "\r\n",
            &[
                (1, "", "trailing garbage on line: `\r'"),
                (3, "else\r", "unknown parser directive"),
                (5, "endif\r", "unknown parser directive"),
            ],
            KeyBinding::NamedCommand("operate-and-get-next".to_string()),
            KeyBinding::Command(EditCommand::TransposeChars),
        ),
    ] {
        let inputrc = format!(
            "$if version >= 8.0{if_end}\"\\C-o\": beginning-of-line\n$else{else_end}\"\\C-o\": end-of-line\n$endif{endif_end}\"\\C-t\": \"Z\"\n"
        );
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let reported = InputrcParser::new()
            .parse_str(&inputrc, &Config::default(), &mut keymap, &mut variables)
            .unwrap();
        let actual: Vec<_> = reported
            .iter()
            .map(|d| (d.line, d.variable.as_str(), d.message.as_str()))
            .collect();
        assert_eq!(actual, diagnostics, "{case}: {inputrc:?}");
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            Some(&ctrl_o),
            "{case}: {inputrc:?}"
        );
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x14]),
            Some(&ctrl_t),
            "{case}: {inputrc:?}"
        );
    }
}

#[test]
fn unknown_endif_cr_reports_a_diagnostic_and_keeps_parsing() {
    for (inputrc, endif_line) in [
        ("$endif\r\n\"\\C-o\": backward-char\n", 1),
        (
            "$if version >= 8.0\n\"\\C-o\": beginning-of-line\n$endif\r\n\"\\C-o\": backward-char\n",
            3,
        ),
    ] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let reported = InputrcParser::new()
            .parse_str(inputrc, &Config::default(), &mut keymap, &mut variables)
            .unwrap();
        let actual: Vec<_> = reported
            .iter()
            .map(|d| (d.line, d.variable.as_str(), d.message.as_str()))
            .collect();
        assert_eq!(
            actual,
            vec![(endif_line, "endif\r", "unknown parser directive")],
            "{inputrc:?}"
        );
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            Some(&KeyBinding::Command(EditCommand::BackwardChar)),
            "{inputrc:?}"
        );
    }
}

#[test]
fn bare_endif_reports_a_diagnostic_and_keeps_parsing() {
    let inputrc = "$endif\n\"\\C-o\": \"X\"\n";
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let reported = InputrcParser::new()
        .parse_str(inputrc, &Config::default(), &mut keymap, &mut variables)
        .unwrap();
    let actual: Vec<_> = reported
        .iter()
        .map(|d| {
            (
                d.line,
                d.variable.as_str(),
                d.message.as_str(),
                d.directive_message,
            )
        })
        .collect();
    assert_eq!(actual, vec![(1, "", "$endif without matching $if", true)]);
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"X".to_vec())),
        "{inputrc:?}"
    );
}

#[test]
fn bare_endif_after_unknown_endif_cr_reports_both_and_keeps_parsing() {
    let inputrc = "$endif\r\n\"\\C-o\": backward-char\n$endif\n\"\\C-t\": \"Z\"\n";
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let reported = InputrcParser::new()
        .parse_str(inputrc, &Config::default(), &mut keymap, &mut variables)
        .unwrap();
    let actual: Vec<_> = reported
        .iter()
        .map(|d| {
            (
                d.line,
                d.variable.as_str(),
                d.message.as_str(),
                d.directive_message,
            )
        })
        .collect();
    assert_eq!(
        actual,
        vec![
            (1, "endif\r", "unknown parser directive", false),
            (3, "", "$endif without matching $if", true),
        ]
    );
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Command(EditCommand::BackwardChar))
    );
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x14]),
        Some(&KeyBinding::Macro(b"Z".to_vec()))
    );
}

#[test]
fn bare_else_reports_a_diagnostic_and_keeps_parsing() {
    let inputrc = "\"\\C-o\": \"A\"\n$else\n\"\\C-o\": \"C\"\n";
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let reported = InputrcParser::new()
        .parse_str(inputrc, &Config::default(), &mut keymap, &mut variables)
        .unwrap();
    let actual: Vec<_> = reported
        .iter()
        .map(|d| {
            (
                d.line,
                d.variable.as_str(),
                d.message.as_str(),
                d.directive_message,
            )
        })
        .collect();
    assert_eq!(
        actual,
        vec![(2, "", "$else found without matching $if", true)]
    );
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"C".to_vec()))
    );
}

#[test]
fn bare_else_in_include_reports_the_child_path_and_line() {
    let dir = tempfile::tempdir().unwrap();
    let child = dir.path().join("child.inputrc");
    let parent = dir.path().join("inputrc");
    fs::write(&child, "$else\n\"\\C-o\": \"C\"\n").unwrap();
    fs::write(
        &parent,
        format!("$include {}\n\"\\C-o\": \"X\"\n", child.display()),
    )
    .unwrap();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let reported = InputrcParser::new()
        .parse_file(&parent, &Config::default(), &mut keymap, &mut variables)
        .unwrap();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert_eq!(reported[0].path.as_deref(), Some(child.as_path()));
    assert_eq!(reported[0].line, 1);
    assert_eq!(reported[0].message, "$else found without matching $if");
    assert!(reported[0].directive_message);
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"X".to_vec()))
    );
}

#[test]
fn include_shares_conditional_frames_with_its_parent() {
    let dir = tempfile::tempdir().unwrap();
    let child = dir.path().join("child.inputrc");
    let parent = dir.path().join("inputrc");
    fs::write(&child, "$if mode=emacs\n\"\\C-o\": \"C\"\n").unwrap();
    fs::write(&parent, format!("$include {}\n$endif\n", child.display())).unwrap();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let reported = InputrcParser::new()
        .parse_file(&parent, &Config::default(), &mut keymap, &mut variables)
        .unwrap();
    assert!(reported.is_empty(), "{reported:?}");
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"C".to_vec()))
    );
}

#[test]
fn orphan_else_in_include_toggles_the_parents_open_frame() {
    let dir = tempfile::tempdir().unwrap();
    let child = dir.path().join("child.inputrc");
    let parent = dir.path().join("inputrc");
    fs::write(&child, "$else\n\"\\C-o\": \"C\"\n").unwrap();
    fs::write(
        &parent,
        format!(
            "$if mode=emacs\n\"\\C-o\": \"A\"\n$include {}\n$endif\n",
            child.display()
        ),
    )
    .unwrap();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let reported = InputrcParser::new()
        .parse_file(&parent, &Config::default(), &mut keymap, &mut variables)
        .unwrap();
    assert!(reported.is_empty(), "{reported:?}");
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"A".to_vec()))
    );
}

#[test]
fn top_level_unclosed_if_is_recovered_at_eof() {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    InputrcParser::new()
        .parse_str(
            "$if mode=emacs\n\"\\C-o\": \"C\"\n",
            &Config::default(),
            &mut keymap,
            &mut variables,
        )
        .expect("open conditional at EOF is recoverable");
    assert_eq!(
        keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
        Some(&KeyBinding::Macro(b"C".to_vec()))
    );
}

#[test]
fn if_variable_conditions_report_gnu_diagnostics() {
    let config = Config::default();
    let keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    variables.insert("completion-ignore-case".into(), "off".into());
    for (condition, expected_message) in [
        (
            "completion-ignore-case",
            "equality comparison operator expected, found `end-of-line'",
        ),
        (
            "completion-ignore-case > off",
            "equality comparison operator expected, found `> off'",
        ),
        ("completion-ignore-case !=", "argument expected, found `'"),
        ("completion-ignore-case = ", "argument expected, found `'"),
    ] {
        assert!(
            !eval_condition(
                condition,
                &config,
                &keymap,
                &variables,
                &KeyMapName::EmacsStandard,
                "8.3",
                None,
            ),
            "{condition}"
        );
        let inputrc = format!("$if {condition}\nset show-all-if-ambiguous on\n$endif\n");
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::default_for_config(&config);
        variables.insert("completion-ignore-case".into(), "off".into());
        let reported = InputrcParser::new()
            .parse_str(&inputrc, &config, &mut keymap, &mut variables)
            .unwrap();
        assert_eq!(reported.len(), 1, "{condition}: {reported:?}");
        assert_eq!(reported[0].line, 1);
        assert_eq!(reported[0].variable, "");
        assert_eq!(reported[0].message, expected_message);
        assert!(reported[0].directive_message);
        assert_eq!(variables["show-all-if-ambiguous"], "off");
    }
}

#[test]
fn if_variable_attached_arg_is_true_and_unknown_operator_is_silent() {
    let config = Config::default();
    let keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    variables.insert("completion-ignore-case".into(), "off".into());
    assert!(eval_condition(
        "completion-ignore-case =off",
        &config,
        &keymap,
        &variables,
        &KeyMapName::EmacsStandard,
        "8.3",
        None,
    ));
    let inputrc = "$if completion-ignore-case =off\nset show-all-if-ambiguous on\n$endif\n";
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    variables.insert("completion-ignore-case".into(), "off".into());
    let reported = InputrcParser::new()
        .parse_str(inputrc, &config, &mut keymap, &mut variables)
        .unwrap();
    assert!(reported.is_empty(), "{reported:?}");
    assert_eq!(variables["show-all-if-ambiguous"], "on");
    assert!(!eval_condition(
        "nosuchvar > x",
        &config,
        &keymap,
        &variables,
        &KeyMapName::EmacsStandard,
        "8.3",
        None,
    ));
    let inputrc = "$if nosuchvar > x\nset show-all-if-ambiguous on\n$endif\n";
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    let reported = InputrcParser::new()
        .parse_str(inputrc, &config, &mut keymap, &mut variables)
        .unwrap();
    assert!(reported.is_empty(), "{reported:?}");
    assert_eq!(variables["show-all-if-ambiguous"], "off");
}

#[test]
fn if_version_conditions_report_gnu_diagnostics() {
    let config = Config::default();
    let keymap = KeyMap::emacs_default();
    let variables = Variables::default_for_config(&config);
    for (condition, expected_message) in [
        (
            "version",
            "comparison operator expected, found `end-of-line'",
        ),
        (
            "version ! 8.0",
            "comparison operator expected, found `! 8.0'",
        ),
        ("version > abc", "numeric argument expected, found `abc'"),
        ("version > 8.x", "numeric argument expected, found `8.x'"),
        ("version > 8.0 junk", "trailing garbage on line: ` junk'"),
        ("version > 8.0.1", "trailing garbage on line: `.1'"),
    ] {
        assert!(
            !eval_condition(
                condition,
                &config,
                &keymap,
                &variables,
                &KeyMapName::EmacsStandard,
                "8.3",
                None,
            ),
            "{condition}"
        );
        let inputrc = format!("$if {condition}\nset show-all-if-ambiguous on\n$endif\n");
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::default_for_config(&config);
        let reported = InputrcParser::new()
            .parse_str(&inputrc, &config, &mut keymap, &mut variables)
            .unwrap();
        assert_eq!(reported.len(), 1, "{condition}: {reported:?}");
        assert_eq!(reported[0].variable, "");
        assert_eq!(reported[0].message, expected_message);
        assert!(reported[0].directive_message);
    }
    for condition in [
        "version >= 8.",
        "version >= 08.0",
        "version > 8.",
        "version>=8.0",
    ] {
        assert!(
            eval_condition(
                condition,
                &config,
                &keymap,
                &variables,
                &KeyMapName::EmacsStandard,
                "8.3",
                None,
            ),
            "{condition}"
        );
        let inputrc = format!("$if {condition}\nset show-all-if-ambiguous on\n$endif\n");
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::default_for_config(&config);
        let reported = InputrcParser::new()
            .parse_str(&inputrc, &config, &mut keymap, &mut variables)
            .unwrap();
        assert!(reported.is_empty(), "{condition}: {reported:?}");
        assert_eq!(variables["show-all-if-ambiguous"], "on");
    }
}

#[test]
fn if_general_term_forms_never_match_like_gnu() {
    let config = Config::default();
    let keymap = KeyMap::emacs_default();
    let variables = Variables::default_for_config(&config);
    for (condition, expected) in [
        ("term = xterm", false),
        ("term > xterm", false),
        ("term xterm", false),
        ("term  xterm", false),
        ("term =xterm", false),
        ("term >xterm", false),
        ("term == xterm", false),
        ("term >= xterm", false),
        ("term < xterm", false),
        ("term <> xterm", false),
        ("term\t=\txterm", false),
        ("term> xterm", false),
        ("term", false),
        ("term =", false),
        ("term = xterm junk", false),
        ("term ", false),
    ] {
        assert_eq!(
            eval_condition(
                condition,
                &config,
                &keymap,
                &variables,
                &KeyMapName::EmacsStandard,
                "8.3",
                Some("xterm-256-color"),
            ),
            expected,
            "{condition:?}"
        );
        // parse_str reads TERM from the process environment, so only the
        // absence of a diagnostic is asserted here; the branch itself is
        // covered by the direct eval_condition above with an injected TERM.
        let inputrc = format!("$if {condition}\nset show-all-if-ambiguous on\n$endif\n");
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::default_for_config(&config);
        let reported = InputrcParser::new()
            .parse_str(&inputrc, &config, &mut keymap, &mut variables)
            .unwrap();
        assert!(reported.is_empty(), "{condition:?}: {reported:?}");
    }
    for condition in ["term = xterm", "term=xterm", "term> xterm"] {
        assert!(!eval_condition(
            condition,
            &config,
            &keymap,
            &variables,
            &KeyMapName::EmacsStandard,
            "8.3",
            None,
        ));
    }
}

#[test]
fn if_cr_is_ordinary_and_version_cr_reports_trailing_garbage() {
    let config = Config::default();
    let keymap = KeyMap::emacs_default();
    let variables = Variables::default_for_config(&config);
    for condition in [
        "completion-ignore-case = off\r",
        "term=xterm\r",
        "mode=emacs\r",
        "sushline\r",
    ] {
        assert!(
            !eval_condition(
                condition,
                &config,
                &keymap,
                &variables,
                &KeyMapName::EmacsStandard,
                "8.3",
                Some("xterm-256-color"),
            ),
            "{condition:?}"
        );
        let inputrc = format!("$if {condition}\nset show-all-if-ambiguous on\n$endif\n");
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::default_for_config(&config);
        variables.insert("completion-ignore-case".into(), "off".into());
        let reported = InputrcParser::new()
            .parse_str(&inputrc, &config, &mut keymap, &mut variables)
            .unwrap();
        assert!(reported.is_empty(), "{condition:?}: {reported:?}");
    }
    let condition = "version > 8.0\r";
    assert!(!eval_condition(
        condition,
        &config,
        &keymap,
        &variables,
        &KeyMapName::EmacsStandard,
        "8.3",
        None,
    ));
    let inputrc = format!("$if {condition}\nset show-all-if-ambiguous on\n$endif\n");
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::default_for_config(&config);
    let reported = InputrcParser::new()
        .parse_str(&inputrc, &config, &mut keymap, &mut variables)
        .unwrap();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert_eq!(reported[0].variable, "");
    assert_eq!(reported[0].message, "trailing garbage on line: `\r'");
    assert!(reported[0].directive_message);
}

#[test]
fn gnu_binding_grammar_matches_rl_parse_and_bind() {
    use crate::keymap::KeyBinding;

    // Space and tab terminators bind, quoted and unquoted.
    for line in [
        "\"\\C-o\" abort\n",
        "\"\\C-o\"\tabort\n",
        "abc abort\n",
        "abc\tabort\n",
    ] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(line, &Config::default(), &mut keymap, &mut variables)
            .unwrap();
        assert!(diagnostics.is_empty(), "{line:?}: {diagnostics:?}");
        if line.starts_with('"') {
            assert_eq!(
                keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
                Some(&KeyBinding::Command(EditCommand::Abort)),
                "{line:?}"
            );
        } else {
            assert_eq!(
                keymap.lookup(&KeyMapName::EmacsStandard, b"a"),
                Some(&KeyBinding::Command(EditCommand::Abort)),
                "{line:?}"
            );
        }
    }

    // Unquoted key forms decode to GNU's single byte.
    for (line, expected) in [
        ("abc: abort\n", vec![b'a']),
        ("\\C-a\\C-o: abort\n", vec![0x0f]),
        ("xC-y: abort\n", vec![0x19]),
        ("C-M-x: abort\n", vec![0x98]),
        ("DEL: abort\n", vec![0x7f]),
        ("'x': abort\n", vec![b'\'']),
    ] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(line, &Config::default(), &mut keymap, &mut variables)
            .unwrap();
        assert!(diagnostics.is_empty(), "{line:?}: {diagnostics:?}");
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &expected),
            Some(&KeyBinding::Command(EditCommand::Abort)),
            "{line:?}"
        );
    }
    // `\M-a` with convert-meta on binds ESC + `a`.
    {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(
                "set convert-meta on\n\\M-a: abort\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x1b, b'a']),
            Some(&KeyBinding::Command(EditCommand::Abort))
        );
    }
    // Unknown key modifier reports GNU's diagnostic and keeps the file going.
    {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(
                "x-y: abort\n\"\\C-p\": abort\nset bell-style audible\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].line, 1);
        assert_eq!(diagnostics[0].message, "x-y: unknown key modifier");
        assert!(diagnostics[0].directive_message);
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x10]),
            Some(&KeyBinding::Command(EditCommand::Abort))
        );
        assert_eq!(variables["bell-style"], "audible");
    }

    // Unknown and empty function names unbind silently.
    for line in ["\"\\C-o\": nosuchfunc\n", "\"\\C-o\": \n", "\"\\C-o\":\n"] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        InputrcParser::new()
            .parse_str(
                "\"\\C-o\": abort\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            Some(&KeyBinding::Command(EditCommand::Abort))
        );
        let diagnostics = InputrcParser::new()
            .parse_str(line, &Config::default(), &mut keymap, &mut variables)
            .unwrap();
        assert!(diagnostics.is_empty(), "{line:?}: {diagnostics:?}");
        assert!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]).is_none()
                || keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f])
                    != Some(&KeyBinding::Command(EditCommand::Abort)),
            "{line:?}"
        );
    }

    // Unterminated quoted key reports and continues, including a set line.
    {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(
                "\"\\C-o\n\"\\C-p\": abort\nset bell-style audible\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].line, 1);
        assert_eq!(
            diagnostics[0].message,
            "\"\\C-o: no closing `\"' in key binding"
        );
        assert!(diagnostics[0].directive_message);
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x10]),
            Some(&KeyBinding::Command(EditCommand::Abort))
        );
        assert_eq!(variables["bell-style"], "audible");
    }

    // Missing key sequence terminator, quoted and unquoted.
    for (line, token) in [("\"\\C-o\"\n", "\"\\C-o\""), ("abc\n", "abc")] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(
                &format!("{line}\"\\C-p\": abort\n"),
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert_eq!(diagnostics.len(), 1, "{line:?}");
        assert_eq!(diagnostics[0].line, 1);
        assert_eq!(
            diagnostics[0].message,
            format!("{token}: no key sequence terminator")
        );
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x10]),
            Some(&KeyBinding::Command(EditCommand::Abort)),
            "{line:?}"
        );
    }

    // Separator-first lines report a missing key sequence.
    {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(
                ": abort\n\"\\C-p\": abort\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert_eq!(
            diagnostics[0].message,
            "`: abort': invalid key binding: missing key sequence"
        );
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x10]),
            Some(&KeyBinding::Command(EditCommand::Abort))
        );
    }

    // Unterminated macro reports GNU's diagnostic and continues.
    {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(
                "\"\\C-o\": \"unterminated\n\"\\C-p\": abort\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(
            diagnostics[0].message,
            "`\"unterminated': missing closing quote for macro"
        );
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x10]),
            Some(&KeyBinding::Command(EditCommand::Abort))
        );
    }

    // Trailing junk without whitespace joins the macro.
    {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(
                "\"\\C-o\": \"echo hi\"junk\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            Some(&KeyBinding::Macro(b"echo hi\"junk".to_vec()))
        );
    }

    // Equivalency is a silent no-op that still checks macros.
    {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(
                "\"\\C-o\":=abort\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert!(diagnostics.is_empty());
        assert_ne!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            Some(&KeyBinding::Command(EditCommand::Abort))
        );
        let diagnostics = InputrcParser::new()
            .parse_str(
                "\"\\C-o\":= \"unterminated\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(
            diagnostics[0].message,
            "`\"unterminated': missing closing quote for macro"
        );
    }

    // Empty quoted keys and garbage lines never stop the file.
    {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(
                "\"\": abort\ngarbage line here\n\"\\C-p\": abort\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x10]),
            Some(&KeyBinding::Command(EditCommand::Abort))
        );
    }

    // `"\C-o"x: abort` binds through junk after the quoted key.
    {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str(
                "\"\\C-o\"x: abort\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            Some(&KeyBinding::Command(EditCommand::Abort))
        );
    }

    // A space separator followed by `:` makes `:` the function token:
    // unknown, so the key unbinds silently (GNU rl_parse_and_bind).
    {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        InputrcParser::new()
            .parse_str(
                "\"\\C-o\": abort\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        let diagnostics = InputrcParser::new()
            .parse_str(
                "\"\\C-o\" : abort\n",
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_ne!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            Some(&KeyBinding::Command(EditCommand::Abort))
        );
    }

    // An empty quoted key with no separator still reports the missing
    // terminator, like GNU.
    {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let diagnostics = InputrcParser::new()
            .parse_str("\"\"\n", &Config::default(), &mut keymap, &mut variables)
            .unwrap();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].message, "\"\": no key sequence terminator");
    }
}
