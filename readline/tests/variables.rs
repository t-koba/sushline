mod common;

use common::MemoryTerminal;
use readline::{
    Config, Editor, History, HookAccess, Hooks, InputrcPath, Prompt, ReadlineResult, StartupEditor,
    TerminalEvent,
};

#[test]
fn variables_api_exposes_variables_without_map_leakage() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let mut line = Editor::new(Config::default(), terminal, History::new());
    assert_eq!(
        line.variables().get("editing-mode").map(String::as_str),
        Some("emacs")
    );

    line.variables_mut()
        .insert("bell-style".to_string(), "none".to_string());
    assert!(line.variables().contains_key("bell-style"));
    assert_eq!(
        line.variables().get("bell-style").map(String::as_str),
        Some("none")
    );
}

#[test]
fn inputrc_diagnostics_use_the_terminal_output_stream_by_default() {
    // A custom backend keeps the trait's default: the inputrc diagnostics go
    // to the terminal output stream instead of a separate sink.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(vec![b'\r'])]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set bell-style no-such-style")
        .unwrap();
    line.read_line(Prompt::new("> "), &mut ()).unwrap();

    assert!(
        line.terminal()
            .out
            .contains("could not set value to `no-such-style'"),
        "{}",
        line.terminal().out
    );
}

#[test]
fn meta_input_conversion_is_chunk_invariant_and_gated() {
    // A backend may deliver the same byte stream in one chunk or several.
    for events in [
        vec![
            TerminalEvent::Bytes(vec![0xe1]),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ],
        vec![TerminalEvent::Bytes(b"\xe1\r".to_vec())],
    ] {
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("set convert-meta on\n\"\\ea\": \"META\"")
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line("META".as_bytes().to_vec()));
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0xe1]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set convert-meta off\nset input-meta off\nset meta-flag off")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(vec![0xe1]));
}

#[test]
fn output_meta_and_enable_meta_key_have_terminal_side_effects() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0xff]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set output-meta off\nset enable-meta-key off")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(vec![0xff]));
    assert!(line.terminal().out.contains("\\377"));
    assert_eq!(line.terminal().meta_enabled, vec![false]);
}

#[test]
fn meta_key_mode_cleanup_uses_the_read_setup_when_a_hook_disables_it() {
    struct DisableMetaKey;

    impl Hooks for DisableMetaKey {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor
                .variables_mut()
                .insert("enable-meta-key".to_owned(), "off".to_owned());
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut line = Editor::new(config, terminal, History::new());
    assert!(line.variables().is_on("enable-meta-key"));
    let result = line
        .read_line(Prompt::new("> "), &mut DisableMetaKey)
        .unwrap();

    assert_eq!(result, ReadlineResult::Line(Vec::new()));
    assert_eq!(line.terminal().meta_enabled, [true, false]);
}

#[test]
fn keypad_and_bracketed_paste_cleanup_uses_the_read_setup_after_hook_changes() {
    struct DisableTerminalModes;

    impl Hooks for DisableTerminalModes {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            let variables = editor.variables_mut();
            variables.insert("enable-keypad".to_owned(), "off".to_owned());
            variables.insert("enable-bracketed-paste".to_owned(), "off".to_owned());
        }
    }

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut line = Editor::new(config, terminal, History::new());
    line.load_inputrc_str("set enable-keypad on\nset enable-bracketed-paste on")
        .unwrap();
    let result = line
        .read_line(Prompt::new("> "), &mut DisableTerminalModes)
        .unwrap();

    assert_eq!(result, ReadlineResult::Line(Vec::new()));
    assert_eq!(line.terminal().keypad_enabled, [true, false]);
    assert!(line.terminal().out.contains("\x1b[?2004h"));
    assert!(line.terminal().out.contains("\x1b[?2004l"));
}

#[test]
fn enable_keypad_controls_terminal_mode_calls() {
    for (inputrc, expected) in [
        ("", Vec::<bool>::new()),
        ("set enable-keypad off", Vec::new()),
        ("set enable-keypad on", vec![true, false]),
    ] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        assert!(!line.variables().is_on("enable-keypad"));
        line.load_inputrc_str(inputrc).unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(result, ReadlineResult::Line(Vec::new()));
        assert_eq!(
            line.terminal().keypad_enabled,
            expected,
            "keypad mode calls for {inputrc:?}"
        );
    }
}

#[test]
fn csi_skip_commands_handle_terminal_escape_sequence() {
    for command in ["skip-csi-sequence", "arrow-key-prefix"] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(vec![0x0f]),
            TerminalEvent::Bytes(b"\x1b[1;5C".to_vec()),
            TerminalEvent::Bytes(b"X".to_vec()),
            TerminalEvent::Bytes(b"\r".to_vec()),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str(&format!("\"\\C-o\": {command}"))
            .unwrap();
        let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
        // A nested ESC ends GNU's skip-csi-sequence after that ESC, so the
        // CSI tail is inserted. Its arrow-key-prefix switches to the arrow
        // keymap, where `[` is unbound, leaving the tail as input too. Pinned
        // against Bash 5.3 by bash_readline_and_sushline_custom_skip_starts_at_the_next_byte
        // and bash_readline_and_sushline_custom_arrow_key_prefix_bindings.
        let expected = "[1;5CX";
        assert_eq!(
            result,
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "{command}"
        );
    }
}

#[test]
fn less_common_variables_have_observable_side_effects() {
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"ab".to_vec()),
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    // C-p normally selects previous history; this synthetic tty setting makes it delete.
    terminal.tty_special = vec![(0x10, "backward-delete-char")];
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set bind-tty-special-chars on")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("a".as_bytes().to_vec()));

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"[a]{\x1b1}".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.set_paren_blink_timeout(std::time::Duration::ZERO);
    line.load_inputrc_str("set blink-matching-paren on")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"[a]{}".to_vec()));
    // The square bracket blinks, but an explicit argument suppresses the brace blink.
    assert_eq!(line.terminal().out.matches("\x1b[s").count(), 1);
    assert!(line.terminal().out.contains("\x1b[u"));

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes("é".as_bytes().to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set output-meta on\nset byte-oriented on")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("é".as_bytes().to_vec()));
    assert!(line.terminal().out.contains("é"));
}

#[test]
fn tty_special_bindings_preserve_prior_user_bindings_while_on() {
    // With bind-tty-special-chars on, an explicit inputrc binding for the
    // same byte wins over the terminal-special refresh.
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"ab".to_vec()),
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.tty_special = vec![(0x10, "backward-delete-char")];
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set bind-tty-special-chars on\n\"\\C-p\": \"Q\"")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abQ".as_bytes().to_vec()));

    // Control without a user binding: synthetic C-p is normally history
    // navigation, but the tty special binding makes it delete the prior byte.
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"ab".to_vec()),
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.tty_special = vec![(0x10, "backward-delete-char")];
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set bind-tty-special-chars on")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("a".as_bytes().to_vec()));
}

#[test]
fn blink_matching_paren_uses_rendered_control_char_width() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x16]),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(b"(".to_vec()),
        TerminalEvent::Bytes(b")".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.set_paren_blink_timeout(std::time::Duration::ZERO);
    line.load_inputrc_str("set blink-matching-paren on")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(vec![0x01, b'(', b')']));
    // Prompt `> ` is 2 cells and `\x01` renders as `^A` (2 cells), so `(` sits at column 4.
    // Blink moves there between the final render's reset to column 0 and its move
    // to the end of `^A()` (column 6).
    let moved = &line.terminal().moved_columns;
    assert!(
        moved.len() >= 3 && moved[moved.len() - 3..] == [4, 0, 6],
        "blink then final render should be [4, 0, 6], got {moved:?}"
    );
}

#[test]
fn blink_matching_paren_moves_up_on_wrapped_lines() {
    let mut terminal = MemoryTerminal::with_events(
        b"{aaaaaaaa}\r"
            .iter()
            .map(|&byte| TerminalEvent::Bytes(vec![byte]))
            .collect(),
    );
    terminal.columns = 10;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.set_paren_blink_timeout(std::time::Duration::ZERO);
    line.load_inputrc_str("set blink-matching-paren on")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"{aaaaaaaa}".to_vec()));
    // Prompt `> ` is 2 cells; `{` sits at (row 0, col 2) while point after `}`
    // is on row 1, so blink must move up one row before moving to column 2.
    assert_eq!(line.terminal().moved_up.last(), Some(&1));
    let moved = &line.terminal().moved_columns;
    assert!(
        moved.len() >= 4 && moved[moved.len() - 4..] == [2, 0, 0, 2],
        "blink then final render should be [2, 0, 0, 2], got {moved:?}"
    );
}

#[test]
fn show_mode_in_prompt_adds_mode_string() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set show-mode-in-prompt on\nset emacs-mode-string EMACS:")
        .unwrap();
    let _ = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert!(line.terminal().out.contains("EMACS:"));
    assert!(line.terminal().out.contains("> "));
}

#[test]
fn inputrc_explicitly_overrides_terminal_sensitive_defaults() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str(
        "set enable-active-region on\nset enable-bracketed-paste on\nset active-region-start-color \"START\"\nset active-region-end-color \"END\"",
    )
    .unwrap();
    assert!(line.variables().is_on("enable-active-region"));
    assert!(line.variables().is_on("enable-bracketed-paste"));
    assert_eq!(
        line.variables().get_bytes("active-region-start-color"),
        Some(&b"START".to_vec())
    );
    assert_eq!(
        line.variables().get_bytes("active-region-end-color"),
        Some(&b"END".to_vec())
    );

    line.load_inputrc_str("set enable-active-region off\nset enable-bracketed-paste off")
        .unwrap();
    assert!(!line.variables().is_on("enable-active-region"));
    assert!(!line.variables().is_on("enable-bracketed-paste"));
}

#[test]
fn bracketed_paste_off_still_pastes_without_terminal_mode() {
    // Oracle (patch 0 baseline, Bash 5.3 PTY): the variable gates terminal
    // DEC mode only; injected `ESC[200~...ESC[201~` still pastes literally
    // when off, including framed controls, and sets the mark.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1b[200~".to_vec()),
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(b"\x1b[201~".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set enable-bracketed-paste off")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"a".to_vec()));
    assert!(!line.terminal().out.contains("\x1b[?2004h"));
    // Framed control byte stays literal inside the paste (outside it would
    // dispatch as a command); the paste sets the mark like the on case.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1b[200~".to_vec()),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(b"\x1b[201~".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set enable-bracketed-paste off")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(vec![0x01]));
    assert!(!line.terminal().out.contains("\x1b[?2004h"));
}

#[test]
fn bracketed_paste_off_guards_mark_hold_and_lone_end() {
    // Pasted text sets the mark: C-x C-x exchanges point with the paste
    // start, so `X` lands before the pasted `a`.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1b[200~".to_vec()),
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(b"\x1b[201~".to_vec()),
        TerminalEvent::Bytes(b"\x18\x18".to_vec()),
        TerminalEvent::Bytes(b"X".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set enable-bracketed-paste off")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"Xa".to_vec()));
    assert!(!line.terminal().out.contains("\x1b[?2004h"));
    // Sushline normalizes an intermediate CR to LF inside the paste; only
    // the CR after the end marker accepts the line.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1b[200~".to_vec()),
        TerminalEvent::Bytes(b"a".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
        TerminalEvent::Bytes(b"b".to_vec()),
        TerminalEvent::Bytes(b"\x1b[201~".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set enable-bracketed-paste off")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(vec![b'a', b'\n', b'b']));
    assert!(!line.terminal().out.contains("\x1b[?2004h"));
    // A lone unbound end marker rings once and redispatches its final `~`,
    // even with bracketed-paste terminal mode disabled.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1b[201~".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set enable-bracketed-paste off")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"~".to_vec()));
    assert_eq!(line.terminal().out.matches('\x07').count(), 1);
    assert!(!line.terminal().out.contains("\x1b[?2004h"));
}

#[test]
fn convert_meta_applies_only_after_the_literal_paste_terminator() {
    // Mapping 0xdb to ESC [ would end the paste early and accept on CR.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        b"\x1b[200~\xdb201~\r\xe1\x1b[201~\xe1\r".to_vec(),
    )]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set enable-bracketed-paste on\nset convert-meta on\n\"\\ea\": \"META\"")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"\xdb201~\n\xe1META".to_vec()));
}

#[test]
fn bracketed_paste_variable_enables_terminal_mode_and_pastes_literal_text() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1b[200~".to_vec()),
        TerminalEvent::Bytes(b"literal".to_vec()),
        TerminalEvent::Bytes(b"\x03".to_vec()),
        TerminalEvent::Bytes(b"\ntext\x1b[201~".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set enable-bracketed-paste on")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"literal\x03\ntext".to_vec()));
    assert!(line.terminal().out.contains("\x1b[?2004h"));
    assert!(line.terminal().out.contains("\x1b[?2004l"));
}

#[test]
fn meta_aliases_share_all_public_views_and_setters() {
    use readline::Variables;

    fn check(variables: &Variables, raw: &[u8], on: bool) {
        let rendered = String::from_utf8_lossy(raw);
        let strings = variables.strings();
        let bytes = variables.bytes();
        for name in ["input-meta", "meta-flag"] {
            assert!(variables.contains_key(name));
            assert_eq!(
                variables.get(name).map(String::as_str),
                Some(rendered.as_ref())
            );
            assert_eq!(variables.get_bytes(name).map(Vec::as_slice), Some(raw));
            assert_eq!(variables[name], rendered);
            assert_eq!(variables.is_on(name), on);
            assert_eq!(strings[name], rendered);
            assert_eq!(bytes[name], raw);
            assert_eq!(
                variables
                    .iter()
                    .filter(|(key, _)| *key == name)
                    .collect::<Vec<_>>(),
                vec![(name, rendered.as_ref())]
            );
        }
        assert_eq!(
            variables.iter().collect::<Vec<_>>(),
            strings
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect::<Vec<_>>()
        );
    }

    for (first, second) in [("input-meta", "meta-flag"), ("meta-flag", "input-meta")] {
        for mut variables in [Variables::new(), Variables::default()] {
            for name in [first, second] {
                assert!(!variables.contains_key(name));
                assert!(variables.get(name).is_none());
                assert!(variables.get_bytes(name).is_none());
                assert!(!variables.is_on(name));
            }
            assert!(variables.iter().next().is_none());
            assert!(variables.strings().is_empty());
            assert!(variables.bytes().is_empty());
            assert_eq!(variables.insert(first.into(), "on".into()), None);
            check(&variables, b"on", true);
            assert_eq!(
                variables.insert(second.into(), "off".into()),
                Some("on".into())
            );
            check(&variables, b"off", false);
            assert_eq!(
                variables.insert(first.into(), "on".into()),
                Some("off".into())
            );
            check(&variables, b"on", true);
            // Both setters and both names preserve raw bytes, rendering only
            // the string view lossily. Direct insertion does not normalize.
            for name in [first, second] {
                for (raw, on) in [(b"off".as_slice(), false), (b"ON", true), (b"\xff", false)] {
                    variables.insert_bytes(name.into(), raw.to_vec());
                    check(&variables, raw, on);
                }
            }
            assert_eq!(
                variables.insert(second.into(), "on".into()),
                Some("\u{fffd}".into())
            );
            check(&variables, b"on", true);
            let mut strings = variables.strings();
            let mut bytes = variables.bytes();
            strings.insert(first.into(), "off".into());
            bytes.insert(second.into(), b"off".to_vec());
            check(&variables, b"on", true);
        }
    }
    let variables = Variables::default_for_config(&Config::default());
    check(
        &variables,
        variables.get_bytes("input-meta").unwrap(),
        variables.is_on("input-meta"),
    );
}
