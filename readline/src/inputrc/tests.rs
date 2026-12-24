use super::*;
use crate::config::Config;

// ---------------------------------------------------------------------------
// Table harness
// ---------------------------------------------------------------------------

/// One expected diagnostic: line, variable, message and directive flag.
/// `None` fields are not asserted, so each row keeps the strength of the test
/// case it came from.
type Diag = (
    Option<usize>,
    Option<&'static str>,
    &'static str,
    Option<bool>,
);

const fn plain(message: &'static str) -> Diag {
    (None, None, message, None)
}

const fn at(line: usize, message: &'static str) -> Diag {
    (Some(line), None, message, None)
}

const fn var(variable: &'static str, message: &'static str) -> Diag {
    (None, Some(variable), message, None)
}

const fn full(line: usize, variable: &'static str, message: &'static str) -> Diag {
    (Some(line), Some(variable), message, None)
}

const fn flagged(
    line: usize,
    variable: &'static str,
    message: &'static str,
    directive: bool,
) -> Diag {
    (Some(line), Some(variable), message, Some(directive))
}

const fn directive(line: usize, message: &'static str) -> Diag {
    (Some(line), None, message, Some(true))
}

fn check_diagnostics(label: &str, reported: &[InputrcDiagnostic], expected: &[Diag]) {
    assert_eq!(reported.len(), expected.len(), "{label}: {reported:?}");
    for (actual, (line, variable, message, directive)) in reported.iter().zip(expected) {
        assert!(
            actual.path.is_none(),
            "{label}: string input reports no path"
        );
        if let Some(line) = line {
            assert_eq!(actual.line, *line, "{label}: diagnostic line");
        }
        if let Some(variable) = variable {
            assert_eq!(actual.variable, *variable, "{label}: diagnostic variable");
        }
        assert_eq!(actual.message, *message, "{label}: diagnostic message");
        if let Some(directive) = directive {
            assert_eq!(
                actual.directive_message, *directive,
                "{label}: directive message flag"
            );
        }
    }
}

/// A binding a row expects at one key sequence.
#[derive(Clone, Copy, Debug)]
enum Want {
    Command(EditCommand),
    Macro(&'static [u8]),
    Named(&'static str),
    Unbound,
    NotCommand(EditCommand),
}

impl Want {
    fn binding(self) -> Option<KeyBinding> {
        match self {
            Want::Command(command) => Some(KeyBinding::Command(command)),
            Want::Macro(bytes) => Some(KeyBinding::Macro(bytes.to_vec())),
            Want::Named(name) => Some(KeyBinding::NamedCommand(name.to_string())),
            Want::Unbound | Want::NotCommand(_) => None,
        }
    }
}

const fn cmd(command: EditCommand) -> Want {
    Want::Command(command)
}

const fn mac(bytes: &'static [u8]) -> Want {
    Want::Macro(bytes)
}

const fn named(name: &'static str) -> Want {
    Want::Named(name)
}

const UNBOUND: Want = Want::Unbound;

#[derive(Clone, Copy, Debug)]
enum Map {
    EmacsStandard,
    ViCommand,
    ViInsert,
}

impl Map {
    fn name(self) -> KeyMapName {
        match self {
            Map::EmacsStandard => KeyMapName::EmacsStandard,
            Map::ViCommand => KeyMapName::ViCommand,
            Map::ViInsert => KeyMapName::ViInsert,
        }
    }
}

const EMACS: Map = Map::EmacsStandard;
const VI_COMMAND: Map = Map::ViCommand;
const VI_INSERT: Map = Map::ViInsert;

/// One expected binding: keymap, key sequence and binding.
type Bind = (Map, &'static [u8], Want);

fn check_bindings(label: &str, keymap: &KeyMap, expected: &[Bind]) {
    for (map, key, want) in expected {
        let actual = keymap.lookup(&map.name(), key);
        match want {
            Want::NotCommand(command) => assert_ne!(
                actual,
                Some(&KeyBinding::Command(*command)),
                "{label}: binding for {key:?}"
            ),
            _ => assert_eq!(
                actual,
                want.binding().as_ref(),
                "{label}: binding for {key:?}"
            ),
        }
    }
}

fn parse_text(input: &str) -> (KeyMap, Variables, Vec<InputrcDiagnostic>) {
    parse_text_with(input, &Config::default(), false)
}

fn parse_text_with(
    input: &str,
    config: &Config,
    defaults: bool,
) -> (KeyMap, Variables, Vec<InputrcDiagnostic>) {
    let mut keymap = KeyMap::emacs_default();
    let mut variables = if defaults {
        Variables::default_for_config(config)
    } else {
        Variables::new()
    };
    let reported = InputrcParser::new()
        .parse_str(input, config, &mut keymap, &mut variables)
        .unwrap_or_else(|error| panic!("{input:?}: {error:?}"));
    (keymap, variables, reported)
}

fn parse_bytes(input: &[u8]) -> (KeyMap, Variables, Vec<InputrcDiagnostic>) {
    let config = Config::default();
    let mut keymap = KeyMap::emacs_default();
    let mut variables = Variables::new();
    let reported = InputrcParser::new()
        .parse_bytes(input, &config, &mut keymap, &mut variables)
        .unwrap_or_else(|error| panic!("{input:?}: {error:?}"));
    (keymap, variables, reported)
}

// ---------------------------------------------------------------------------
// set directives
// ---------------------------------------------------------------------------

#[test]
fn set_directive_table() {
    type Case = (
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str)],
        &'static [&'static str],
        &'static [Diag],
        Option<Map>,
    );
    const CASES: &[Case] = &[
        (
            "invalid set directives report and a later directive still applies",
            "set bell-style no-such-style\nset no-such-variable on\nset editing-mode vi\n",
            &[],
            &[],
            &[
                full(1, "bell-style", "could not set value to `no-such-style'"),
                full(2, "no-such-variable", "unknown variable name"),
            ],
            Some(VI_INSERT),
        ),
        (
            "GNU-accepted set values are normalized",
            concat!(
                "set bell-style on\n",
                "set bell-style visible\n",
                "set bell-style NONE\n",
                "set editing-mode vi-command\n",
                "set editing-mode emacs-standard\n",
                "set comment-begin ##\n",
            ),
            &[("bell-style", "none"), ("editing-mode", "emacs")],
            &[],
            &[],
            Some(EMACS),
        ),
        (
            "quoted set values are unquoted before use and reporting",
            concat!(
                "set comment-begin \"\"\n",
                "set bell-style \"none\"\n",
                "set editing-mode \"vi-command\"\n",
                "set bell-style \"bogus\"\n",
            ),
            &[
                ("bell-style", "none"),
                ("editing-mode", "vi"),
                ("keymap", "vi-insert"),
            ],
            &[],
            &[
                full(1, "comment-begin", "could not set value to `'"),
                full(4, "bell-style", "could not set value to `bogus'"),
            ],
            Some(VI_INSERT),
        ),
        (
            "empty quoted bell-style selects audible",
            "set bell-style none\nset bell-style \"\"\n",
            &[("bell-style", "audible")],
            &[],
            &[],
            None,
        ),
        (
            "empty bare bell-style selects audible",
            "set bell-style none\nset bell-style \n",
            &[("bell-style", "audible")],
            &[],
            &[],
            None,
        ),
        (
            "GNU-rejected set values report",
            "set comment-begin\nset editing-mode em\nset keymap not-a-keymap\n",
            &[],
            &[],
            &[
                full(1, "comment-begin", "could not set value to `'"),
                full(2, "editing-mode", "could not set value to `em'"),
                full(3, "keymap", "could not set value to `not-a-keymap'"),
            ],
            None,
        ),
        (
            "set keyword accepts TAB after set",
            "set\tbell-style none\n",
            &[("bell-style", "none")],
            &[],
            &[],
            None,
        ),
        (
            "set keyword accepts repeated spaces",
            "set  bell-style none\n",
            &[("bell-style", "none")],
            &[],
            &[],
            None,
        ),
        (
            "set keyword is case-insensitive",
            "SET bell-style none\n",
            &[("bell-style", "none")],
            &[],
            &[],
            None,
        ),
        (
            "set keyword accepts mixed case and TAB",
            "Set\t bell-style none\n",
            &[("bell-style", "none")],
            &[],
            &[],
            None,
        ),
    ];

    for (label, input, expected_variables, absent, diagnostics, current) in CASES {
        let (keymap, variables, reported) = parse_text(input);
        check_diagnostics(label, &reported, diagnostics);
        for (name, value) in expected_variables.iter() {
            assert_eq!(&variables[*name], value, "{label}: variable {name}");
        }
        for name in absent.iter() {
            assert!(
                !variables.contains_key(name),
                "{label}: {name} must stay unset"
            );
        }
        if let Some(current) = current {
            assert_eq!(keymap.current(), &current.name(), "{label}: current keymap");
        }
    }
}
#[test]
fn set_variable_table() {
    type Case = (
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str)],
        &'static [&'static str],
        Option<Map>,
    );
    const CASES: &[Case] = &[
        (
            "unknown variables are ignored and unknown booleans are off",
            concat!(
                "set completion-query-items many\n",
                "set not-a-readline-variable on\n",
                "set completion-ignore-case maybe\n",
                "set disable-completion",
            ),
            &[
                ("completion-query-items", "0"),
                ("completion-ignore-case", "off"),
                ("disable-completion", "on"),
            ],
            &["not-a-readline-variable"],
            None,
        ),
        (
            "history-search-delimiter-chars is not a Readline variable",
            "set history-search-delimiter-chars X",
            &[],
            &["history-search-delimiter-chars"],
            None,
        ),
        (
            "the histchars family is not Readline variables",
            concat!(
                "set histchars %~#\n",
                "set history-word-delimiters XYZ\n",
                "set history-no-expand-chars XYZ\n",
                "set history-quotes-inhibit-expansion on",
            ),
            &[],
            &[
                "histchars",
                "history-word-delimiters",
                "history-no-expand-chars",
                "history-quotes-inhibit-expansion",
            ],
            None,
        ),
        (
            "invalid editing-mode and keymap values are ignored",
            concat!(
                "set editing-mode vi\n",
                "set editing-mode readline-but-not-real\n",
                "set keymap vi-command\n",
                "set keymap not-a-keymap",
            ),
            &[("editing-mode", "vi"), ("keymap", "vi")],
            &[],
            Some(VI_INSERT),
        ),
    ];

    for (label, input, expected_variables, absent, current) in CASES {
        let (keymap, variables, _reported) = parse_text(input);
        for (name, value) in expected_variables.iter() {
            assert_eq!(&variables[*name], value, "{label}: variable {name}");
        }
        for name in absent.iter() {
            assert!(
                !variables.contains_key(name),
                "{label}: {name} must stay unset"
            );
        }
        if let Some(current) = current {
            assert_eq!(keymap.current(), &current.name(), "{label}: current keymap");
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

// ---------------------------------------------------------------------------
// bindings
// ---------------------------------------------------------------------------

#[test]
fn variables_bindings_and_conditionals_parse_together() {
    let config = Config {
        application_name: "Bash".to_string(),
        ..Config::default()
    };
    let (keymap, variables, reported) = parse_text_with(
        r#"
                set editing-mode emacs
                "\C-x\C-a": beginning-of-line
                $if Bash
                "\C-o": "echo hi"
                $endif
                "#,
        &config,
        false,
    );
    assert!(reported.is_empty(), "{reported:?}");
    assert_eq!(variables["editing-mode"], "emacs");
    check_bindings(
        "variables, bindings and conditionals",
        &keymap,
        &[
            (EMACS, &[0x18, 0x01], cmd(EditCommand::BeginningOfLine)),
            (EMACS, &[0x0f], mac(b"echo hi")),
        ],
    );
}

#[test]
fn binding_table() {
    type Case = (&'static str, &'static str, &'static [Bind], Option<Map>);
    const CASES: &[Case] = &[
        (
            "the keymap variable selects the binding target, not the runtime map",
            "set editing-mode vi\nset keymap vi-command\nq: accept-line",
            &[
                (VI_COMMAND, b"q", cmd(EditCommand::AcceptLine)),
                (VI_INSERT, b"q", cmd(EditCommand::SelfInsert)),
            ],
            Some(VI_INSERT),
        ),
        (
            "GNU-style conditions and trailing function text",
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
            &[
                (EMACS, &[0x01], cmd(EditCommand::BeginningOfLine)),
                (EMACS, &[0x0f], mac(b"mode")),
                (EMACS, &[0x18, 0x02], UNBOUND),
                (EMACS, &[0x1d], named("character-search")),
            ],
            None,
        ),
        (
            "quoted macros parse before valid trailing text",
            "\n\"\\C-o\": \"hello\" trailing\n\"\\C-p\": 'world' # comment\n",
            &[
                (EMACS, &[0x0f], mac(b"hello")),
                (EMACS, &[0x10], mac(b"world")),
            ],
            None,
        ),
        (
            "an unclosed conditional at EOF is recovered",
            "$if mode=emacs\n\"\\C-o\": \"C\"\n",
            &[(EMACS, &[0x0f], mac(b"C"))],
            None,
        ),
        (
            "space-terminated quoted key binds",
            "\"\\C-o\" abort\n",
            &[(EMACS, &[0x0f], cmd(EditCommand::Abort))],
            None,
        ),
        (
            "TAB-terminated quoted key binds",
            "\"\\C-o\"\tabort\n",
            &[(EMACS, &[0x0f], cmd(EditCommand::Abort))],
            None,
        ),
        (
            "space-terminated bare key binds its first byte",
            "abc abort\n",
            &[(EMACS, b"a", cmd(EditCommand::Abort))],
            None,
        ),
        (
            "TAB-terminated bare key binds its first byte",
            "abc\tabort\n",
            &[(EMACS, b"a", cmd(EditCommand::Abort))],
            None,
        ),
        (
            "a bare key before a separator binds its first byte",
            "abc: abort\n",
            &[(EMACS, b"a", cmd(EditCommand::Abort))],
            None,
        ),
        (
            "an escaped control sequence decodes to one byte",
            "\\C-a\\C-o: abort\n",
            &[(EMACS, &[0x0f], cmd(EditCommand::Abort))],
            None,
        ),
        (
            "a prefix character combines with a control escape",
            "xC-y: abort\n",
            &[(EMACS, &[0x19], cmd(EditCommand::Abort))],
            None,
        ),
        (
            "control-meta decodes to the high-bit byte",
            "C-M-x: abort\n",
            &[(EMACS, &[0x98], cmd(EditCommand::Abort))],
            None,
        ),
        (
            "DEL decodes to 0x7f",
            "DEL: abort\n",
            &[(EMACS, &[0x7f], cmd(EditCommand::Abort))],
            None,
        ),
        (
            "a single-quoted key is its quote byte",
            "'x': abort\n",
            &[(EMACS, b"'", cmd(EditCommand::Abort))],
            None,
        ),
        (
            "meta escape binds ESC plus the key with convert-meta on",
            "set convert-meta on\n\\M-a: abort\n",
            &[(EMACS, &[0x1b, b'a'], cmd(EditCommand::Abort))],
            None,
        ),
        (
            "trailing junk without whitespace joins the macro",
            "\"\\C-o\": \"echo hi\"junk\n",
            &[(EMACS, &[0x0f], mac(b"echo hi\"junk"))],
            None,
        ),
        (
            "an equivalency is a silent no-op",
            "\"\\C-o\":=abort\n",
            &[(EMACS, &[0x0f], Want::NotCommand(EditCommand::Abort))],
            None,
        ),
        (
            "empty quoted keys and garbage lines never stop the file",
            "\"\": abort\ngarbage line here\n\"\\C-p\": abort\n",
            &[(EMACS, &[0x10], cmd(EditCommand::Abort))],
            None,
        ),
        (
            "junk after a quoted key still binds it",
            "\"\\C-o\"x: abort\n",
            &[(EMACS, &[0x0f], cmd(EditCommand::Abort))],
            None,
        ),
    ];

    for (label, input, expected, current) in CASES {
        let (keymap, _variables, reported) = parse_text(input);
        assert!(reported.is_empty(), "{label}: {reported:?}");
        check_bindings(label, &keymap, expected);
        if let Some(current) = current {
            assert_eq!(keymap.current(), &current.name(), "{label}: current keymap");
        }
    }
}

#[test]
fn binding_diagnostic_table() {
    type Case = (
        &'static str,
        &'static str,
        &'static [Diag],
        &'static [(&'static str, &'static str)],
        &'static [Bind],
    );
    const CASES: &[Case] = &[
        (
            "unknown directives report while unknown functions unbind silently",
            "$unknown directive\n\"\\C-x\\C-a\": not-a-real-function\n\"\\C-o\": end-of-line\n",
            &[full(1, "unknown", "unknown parser directive")],
            &[],
            &[
                (EMACS, &[0x18, 0x01], UNBOUND),
                (EMACS, &[0x0f], cmd(EditCommand::EndOfLine)),
            ],
        ),
        (
            "an unknown key modifier reports and parsing continues",
            "x-y: abort\n\"\\C-p\": abort\nset bell-style audible\n",
            &[directive(1, "x-y: unknown key modifier")],
            &[("bell-style", "audible")],
            &[(EMACS, &[0x10], cmd(EditCommand::Abort))],
        ),
        (
            "an unterminated quoted key reports and parsing continues",
            "\"\\C-o\n\"\\C-p\": abort\nset bell-style audible\n",
            &[directive(1, "\"\\C-o: no closing `\"' in key binding")],
            &[("bell-style", "audible")],
            &[(EMACS, &[0x10], cmd(EditCommand::Abort))],
        ),
        (
            "a quoted key without a terminator reports and parsing continues",
            "\"\\C-o\"\n\"\\C-p\": abort\n",
            &[at(1, "\"\\C-o\": no key sequence terminator")],
            &[],
            &[(EMACS, &[0x10], cmd(EditCommand::Abort))],
        ),
        (
            "a bare key without a terminator reports and parsing continues",
            "abc\n\"\\C-p\": abort\n",
            &[at(1, "abc: no key sequence terminator")],
            &[],
            &[(EMACS, &[0x10], cmd(EditCommand::Abort))],
        ),
        (
            "a separator-first line reports a missing key sequence",
            ": abort\n\"\\C-p\": abort\n",
            &[plain(
                "`: abort': invalid key binding: missing key sequence",
            )],
            &[],
            &[(EMACS, &[0x10], cmd(EditCommand::Abort))],
        ),
        (
            "an unterminated macro reports and parsing continues",
            "\"\\C-o\": \"unterminated\n\"\\C-p\": abort\n",
            &[plain("`\"unterminated': missing closing quote for macro")],
            &[],
            &[(EMACS, &[0x10], cmd(EditCommand::Abort))],
        ),
        (
            "an empty quoted key without a separator reports",
            "\"\"\n",
            &[plain("\"\": no key sequence terminator")],
            &[],
            &[],
        ),
    ];

    for (label, input, diagnostics, expected_variables, expected_bindings) in CASES {
        let (keymap, variables, reported) = parse_text(input);
        check_diagnostics(label, &reported, diagnostics);
        for (name, value) in expected_variables.iter() {
            assert_eq!(&variables[*name], value, "{label}: variable {name}");
        }
        check_bindings(label, &keymap, expected_bindings);
    }
}

#[test]
fn binding_stage_table() {
    type Case = (
        &'static str,
        &'static [&'static str],
        &'static [Bind],
        &'static [Bind],
        &'static [Diag],
    );
    const CASES: &[Case] = &[
        (
            "an unknown function name unbinds silently",
            &["\"\\C-o\": abort\n", "\"\\C-o\": nosuchfunc\n"],
            &[(EMACS, &[0x0f], cmd(EditCommand::Abort))],
            &[(EMACS, &[0x0f], UNBOUND)],
            &[],
        ),
        (
            "an empty function name after a space unbinds silently",
            &["\"\\C-o\": abort\n", "\"\\C-o\": \n"],
            &[(EMACS, &[0x0f], cmd(EditCommand::Abort))],
            &[(EMACS, &[0x0f], UNBOUND)],
            &[],
        ),
        (
            "a missing function name unbinds silently",
            &["\"\\C-o\": abort\n", "\"\\C-o\":\n"],
            &[(EMACS, &[0x0f], cmd(EditCommand::Abort))],
            &[(EMACS, &[0x0f], UNBOUND)],
            &[],
        ),
        (
            "an equivalency still checks its macro",
            &["\"\\C-o\":=abort\n", "\"\\C-o\":= \"unterminated\n"],
            &[],
            &[],
            &[plain("`\"unterminated': missing closing quote for macro")],
        ),
        (
            "a space before the separator makes the colon the function token",
            &["\"\\C-o\": abort\n", "\"\\C-o\" : abort\n"],
            &[(EMACS, &[0x0f], cmd(EditCommand::Abort))],
            &[(EMACS, &[0x0f], UNBOUND)],
            &[],
        ),
    ];

    for (label, stages, after_first, final_bindings, diagnostics) in CASES {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        let mut reported = Vec::new();
        for (index, input) in stages.iter().enumerate() {
            reported = InputrcParser::new()
                .parse_str(input, &Config::default(), &mut keymap, &mut variables)
                .unwrap_or_else(|error| panic!("{label}: {error:?}"));
            if index == 0 {
                check_bindings(label, &keymap, after_first);
            }
            if index + 1 < stages.len() {
                assert!(reported.is_empty(), "{label}: setup reported {reported:?}");
            }
        }
        check_diagnostics(label, &reported, diagnostics);
        check_bindings(label, &keymap, final_bindings);
    }
}

#[test]
fn vi_register_binding_is_opt_in() {
    type Case = (&'static str, &'static [&'static str], bool, &'static [Bind]);
    const CASES: &[Case] = &[
        (
            "the sushline vi register command is disabled by default",
            &["set keymap vi-command\n\"Q\": vi-set-register"],
            false,
            &[(VI_COMMAND, b"Q", UNBOUND)],
        ),
        (
            "the sushline vi register command binds when enabled",
            &[
                "set keymap vi-command\n\"Q\": vi-set-register",
                "set sushline-vi-registers on\nset keymap vi-command\n\"Q\": vi-set-register",
            ],
            true,
            &[(VI_COMMAND, b"Q", named("vi-set-register"))],
        ),
    ];

    for (label, stages, enabled, expected) in CASES {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        for input in stages.iter() {
            InputrcParser::new()
                .parse_str(input, &Config::default(), &mut keymap, &mut variables)
                .unwrap_or_else(|error| panic!("{label}: {error:?}"));
        }
        assert_eq!(
            variables.is_on("sushline-vi-registers"),
            *enabled,
            "{label}"
        );
        check_bindings(label, &keymap, expected);
    }
}

// ---------------------------------------------------------------------------
// raw bytes and non-UTF-8 input
// ---------------------------------------------------------------------------

#[test]
fn non_utf8_binding_table() {
    type Case = (&'static str, &'static [u8], &'static [u8], Want);
    const CASES: &[Case] = &[
        (
            "a binding before non-UTF-8 trailing bytes still parses",
            b"\"\\C-o\": beginning-of-line # comment \xff\n",
            &[0x0f],
            cmd(EditCommand::BeginningOfLine),
        ),
        (
            "a binding before non-UTF-8 trailing text still parses",
            b"\"\\C-o\": beginning-of-line trailing \xff\n",
            &[0x0f],
            cmd(EditCommand::BeginningOfLine),
        ),
        (
            "a quoted macro parses before non-UTF-8 trailing text",
            b"\"\\C-o\": \"hello\" trailing \xff\n",
            &[0x0f],
            mac(b"hello"),
        ),
        (
            "a single-quoted macro parses before a non-UTF-8 comment",
            b"\"\\C-p\": 'world' # comment \xff\n",
            &[0x10],
            mac(b"world"),
        ),
        (
            "a raw non-UTF-8 byte inside a double-quoted key binds",
            b"\"\xff\": beginning-of-line\n",
            &[0xff],
            cmd(EditCommand::BeginningOfLine),
        ),
        (
            "the ASCII octal spelling of the same key binds",
            b"\"\\377\": beginning-of-line\n",
            &[0xff],
            cmd(EditCommand::BeginningOfLine),
        ),
        (
            "a raw non-UTF-8 key does not salvage an invalid command value",
            b"\"\xff\": beginning-of-line\xff\n",
            &[0xff],
            cmd(EditCommand::SelfInsert),
        ),
        (
            "a raw non-UTF-8 key does not salvage an invalid macro value",
            b"\"\xff\": \"before \xff after\"\n",
            &[0xff],
            cmd(EditCommand::SelfInsert),
        ),
    ];

    for (label, input, key, want) in CASES {
        let (keymap, _variables, reported) = parse_bytes(input);
        assert!(reported.is_empty(), "{label}: {reported:?}");
        check_bindings(label, &keymap, &[(EMACS, *key, *want)]);
    }
}

// ---------------------------------------------------------------------------
// CRLF line endings
// ---------------------------------------------------------------------------

#[test]
fn crlf_bytes_table() {
    for (input, binds) in [
        (b"\"\\C-o\": backward-char\r".as_slice(), false),
        (b"\"\\C-o\": backward-char".as_slice(), true),
    ] {
        let (keymap, _variables, _reported) = parse_bytes(input);
        let expected = binds.then_some(KeyBinding::Command(EditCommand::BackwardChar));
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            expected.as_ref(),
            "{input:?}",
        );
    }
}

#[test]
fn crlf_table() {
    type Case = (
        &'static str,
        &'static str,
        bool,
        &'static [Diag],
        &'static [(&'static str, &'static str)],
        &'static [Bind],
    );
    const CASES: &[Case] = &[
        (
            "a CRLF boolean set value does not select the LF condition",
            "set completion-ignore-case on\r\n$if completion-ignore-case = on\n\"\\C-o\": \"M\"\n$endif\n",
            false,
            &[],
            &[("completion-ignore-case", "off")],
            &[(EMACS, &[0x0f], named("operate-and-get-next"))],
        ),
        (
            "an LF boolean set value selects the LF condition",
            "set completion-ignore-case on\n$if completion-ignore-case = on\n\"\\C-o\": \"M\"\n$endif\n",
            false,
            &[],
            &[("completion-ignore-case", "on")],
            &[(EMACS, &[0x0f], mac(b"M"))],
        ),
        (
            "a CRLF boolean set value does not select the LF condition: second variable",
            "set show-all-if-ambiguous on\r\n$if show-all-if-ambiguous = on\n\"\\C-o\": \"M\"\n$endif\n",
            false,
            &[],
            &[("show-all-if-ambiguous", "off")],
            &[(EMACS, &[0x0f], named("operate-and-get-next"))],
        ),
        (
            "an LF boolean set value selects the LF condition: second variable",
            "set show-all-if-ambiguous on\n$if show-all-if-ambiguous = on\n\"\\C-o\": \"M\"\n$endif\n",
            false,
            &[],
            &[("show-all-if-ambiguous", "on")],
            &[(EMACS, &[0x0f], mac(b"M"))],
        ),
        (
            "a CRLF binding is unbound unlike LF",
            "\"\\C-o\": backward-char\r\n",
            false,
            &[],
            &[],
            &[(EMACS, &[0x0f], UNBOUND)],
        ),
        (
            "an LF binding binds",
            "\"\\C-o\": backward-char\n",
            false,
            &[],
            &[],
            &[(EMACS, &[0x0f], cmd(EditCommand::BackwardChar))],
        ),
        (
            "a CRLF quoted macro includes the quote and CR",
            "\"\\C-o\": \"TRUE\"\r\n",
            false,
            &[],
            &[],
            &[(EMACS, &[0x0f], mac(b"TRUE\"\r"))],
        ),
        (
            "an LF quoted macro is clean",
            "\"\\C-o\": \"TRUE\"\n",
            false,
            &[],
            &[],
            &[(EMACS, &[0x0f], mac(b"TRUE"))],
        ),
        (
            "a final bare CR quoted macro includes the quote and CR",
            "\"\\C-o\": \"TRUE\"\r",
            false,
            &[],
            &[],
            &[(EMACS, &[0x0f], mac(b"TRUE\"\r"))],
        ),
        (
            "a lone CRLF $endif reports and parsing continues",
            "$endif\r\n\"\\C-o\": backward-char\n",
            false,
            &[var("endif\r", "unknown parser directive")],
            &[],
            &[(EMACS, &[0x0f], cmd(EditCommand::BackwardChar))],
        ),
        (
            "a nested CRLF $endif reports and parsing continues",
            "$if version >= 8.0\n\"\\C-o\": beginning-of-line\n$endif\r\n\"\\C-o\": backward-char\n",
            false,
            &[var("endif\r", "unknown parser directive")],
            &[],
            &[(EMACS, &[0x0f], cmd(EditCommand::BackwardChar))],
        ),
        (
            "a bare $endif reports and parsing continues",
            "$endif\n\"\\C-o\": \"X\"\n",
            false,
            &[flagged(1, "", "$endif without matching $if", true)],
            &[],
            &[(EMACS, &[0x0f], mac(b"X"))],
        ),
        (
            "a CRLF $endif reports twice and parsing continues",
            "$endif\r\n\"\\C-o\": backward-char\n$endif\n\"\\C-t\": \"Z\"\n",
            false,
            &[
                flagged(1, "endif\r", "unknown parser directive", false),
                flagged(3, "", "$endif without matching $if", true),
            ],
            &[],
            &[
                (EMACS, &[0x0f], cmd(EditCommand::BackwardChar)),
                (EMACS, &[0x14], mac(b"Z")),
            ],
        ),
        (
            "CRLF conditional directives: all LF",
            "$if version >= 8.0\n\"\\C-o\": beginning-of-line\n$else\n\"\\C-o\": end-of-line\n$endif\n\"\\C-t\": \"Z\"\n",
            false,
            &[],
            &[],
            &[
                (EMACS, &[0x0f], cmd(EditCommand::BeginningOfLine)),
                (EMACS, &[0x14], mac(b"Z")),
            ],
        ),
        (
            "CRLF conditional directives: CR on $if",
            "$if version >= 8.0\r\n\"\\C-o\": beginning-of-line\n$else\n\"\\C-o\": end-of-line\n$endif\n\"\\C-t\": \"Z\"\n",
            false,
            &[full(1, "", "trailing garbage on line: `\r'")],
            &[],
            &[
                (EMACS, &[0x0f], cmd(EditCommand::EndOfLine)),
                (EMACS, &[0x14], mac(b"Z")),
            ],
        ),
        (
            "CRLF conditional directives: CR on $else",
            "$if version >= 8.0\n\"\\C-o\": beginning-of-line\n$else\r\n\"\\C-o\": end-of-line\n$endif\n\"\\C-t\": \"Z\"\n",
            false,
            &[full(3, "else\r", "unknown parser directive")],
            &[],
            &[
                (EMACS, &[0x0f], cmd(EditCommand::EndOfLine)),
                (EMACS, &[0x14], mac(b"Z")),
            ],
        ),
        (
            "CRLF conditional directives: CR on $endif",
            "$if version >= 8.0\n\"\\C-o\": beginning-of-line\n$else\n\"\\C-o\": end-of-line\n$endif\r\n\"\\C-t\": \"Z\"\n",
            false,
            &[full(5, "endif\r", "unknown parser directive")],
            &[],
            &[
                (EMACS, &[0x0f], cmd(EditCommand::BeginningOfLine)),
                (EMACS, &[0x14], cmd(EditCommand::TransposeChars)),
            ],
        ),
        (
            "CRLF conditional directives: CR everywhere",
            "$if version >= 8.0\r\n\"\\C-o\": beginning-of-line\n$else\r\n\"\\C-o\": end-of-line\n$endif\r\n\"\\C-t\": \"Z\"\n",
            false,
            &[
                full(1, "", "trailing garbage on line: `\r'"),
                full(3, "else\r", "unknown parser directive"),
                full(5, "endif\r", "unknown parser directive"),
            ],
            &[],
            &[
                (EMACS, &[0x0f], named("operate-and-get-next")),
                (EMACS, &[0x14], cmd(EditCommand::TransposeChars)),
            ],
        ),
    ];

    for (label, input, defaults, diagnostics, expected_variables, expected_bindings) in CASES {
        let (keymap, variables, reported) = parse_text_with(input, &Config::default(), *defaults);
        check_diagnostics(label, &reported, diagnostics);
        for (name, value) in expected_variables.iter() {
            assert_eq!(&variables[*name], value, "{label}: variable {name}");
        }
        check_bindings(label, &keymap, expected_bindings);
    }
}
#[test]
fn crlf_bell_style_table() {
    type Case = (
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str)],
        &'static [Bind],
    );
    const CASES: &[Case] = &[
        (
            "a CRLF bell-style enum does not select the LF condition",
            "set bell-style visible\r\n$if bell-style = visible\n\"\\C-o\": \"M\"\n$endif\n",
            &[("bell-style", "audible")],
            &[(EMACS, &[0x0f], named("operate-and-get-next"))],
        ),
        (
            "an LF bell-style enum selects the LF condition",
            "set bell-style visible\n$if bell-style = visible\n\"\\C-o\": \"M\"\n$endif\n",
            &[("bell-style", "visible")],
            &[(EMACS, &[0x0f], mac(b"M"))],
        ),
    ];

    for (label, input, expected_variables, expected_bindings) in CASES {
        let (keymap, variables, _reported) = parse_text_with(input, &Config::default(), true);
        for (name, value) in expected_variables.iter() {
            assert_eq!(&variables[*name], value, "{label}: variable {name}");
        }
        check_bindings(label, &keymap, expected_bindings);
    }
}

#[cfg(unix)]
#[test]
fn explicit_inputrc_path_preserves_non_utf8_bytes() {
    use std::os::unix::ffi::OsStrExt;

    let path = std::ffi::OsStr::from_bytes(b"/tmp/inputrc-\xff");
    let selected =
        discover_inputrc_path_from_env(Some(path), None, None, Path::new("/etc/inputrc")).unwrap();
    assert_eq!(selected.as_os_str().as_bytes(), path.as_bytes());
}

#[test]
fn inputrc_discovery_prefers_inputrc_then_home_then_xdg_then_etc() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let xdg = dir.path().join("xdg");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(xdg.join("readline")).unwrap();
    let home_inputrc = home.join(".inputrc");
    let xdg_inputrc = xdg.join("readline").join("inputrc");
    let system_inputrc = dir.path().join("etc").join("inputrc");
    fs::create_dir_all(system_inputrc.parent().unwrap()).unwrap();
    fs::write(&system_inputrc, "").unwrap();
    let discover = |inputrc: Option<&OsStr>| {
        discover_inputrc_path_from_env(
            inputrc,
            Some(home.as_os_str()),
            Some(xdg.as_os_str()),
            &system_inputrc,
        )
    };

    assert_eq!(discover(None), Some(system_inputrc.clone()));

    fs::write(&xdg_inputrc, "").unwrap();
    assert_eq!(discover(None), Some(xdg_inputrc));

    fs::write(&home_inputrc, "").unwrap();
    assert_eq!(discover(None), Some(home_inputrc));

    assert_eq!(
        discover(Some(OsStr::new("/tmp/explicit-inputrc"))),
        Some(PathBuf::from("/tmp/explicit-inputrc"))
    );
}

#[test]
fn inputrc_discovery_uses_home_config_for_unset_empty_or_relative_xdg() {
    for xdg in [None, Some(OsStr::new("")), Some(OsStr::new("relative"))] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let default_xdg_inputrc = home.join(".config").join("readline").join("inputrc");
        fs::create_dir_all(default_xdg_inputrc.parent().unwrap()).unwrap();
        fs::write(&default_xdg_inputrc, "").unwrap();
        let system_inputrc = dir.path().join("etc").join("inputrc");
        assert_eq!(
            discover_inputrc_path_from_env(None, Some(home.as_os_str()), xdg, &system_inputrc,),
            Some(default_xdg_inputrc),
            "xdg={xdg:?}"
        );
    }
}

#[test]
fn inputrc_discovery_falls_through_a_home_inputrc_that_is_not_a_readable_file() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let xdg = dir.path().join("xdg");
    fs::create_dir_all(home.join(".inputrc")).unwrap();
    let xdg_inputrc = xdg.join("readline").join("inputrc");
    fs::create_dir_all(xdg_inputrc.parent().unwrap()).unwrap();
    fs::write(&xdg_inputrc, "").unwrap();
    let system_inputrc = dir.path().join("etc").join("inputrc");
    assert_eq!(
        discover_inputrc_path_from_env(
            None,
            Some(home.as_os_str()),
            Some(xdg.as_os_str()),
            &system_inputrc,
        ),
        Some(xdg_inputrc)
    );
}

#[test]
fn inputrc_discovery_returns_none_without_a_readable_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let xdg = dir.path().join("xdg");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&xdg).unwrap();
    let system_inputrc = dir.path().join("etc").join("inputrc");

    assert_eq!(
        discover_inputrc_path_from_env(
            None,
            Some(home.as_os_str()),
            Some(xdg.as_os_str()),
            &system_inputrc,
        ),
        None
    );
    assert_eq!(
        discover_inputrc_path_from_env(
            Some(OsStr::new("/tmp/missing-explicit-inputrc")),
            Some(home.as_os_str()),
            Some(xdg.as_os_str()),
            &system_inputrc,
        ),
        Some(PathBuf::from("/tmp/missing-explicit-inputrc"))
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
fn include_directive_spellings_load_child() {
    let dir = tempfile::tempdir().unwrap();
    let include = dir.path().join("included.inputrc");
    fs::write(&include, "set completion-ignore-case on").unwrap();
    for directive in ["$include", "$INCLUDE"] {
        for parser in [InputrcParser::new(), InputrcParser::default()] {
            let mut keymap = KeyMap::emacs_default();
            let mut variables = Variables::new();
            parser
                .parse_str(
                    &format!("{directive} {}\n", include.display()),
                    &Config::default(),
                    &mut keymap,
                    &mut variables,
                )
                .unwrap();
            assert!(
                variables.is_on("completion-ignore-case"),
                "{directive}: {parser:?}"
            );
        }
    }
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
fn unresolvable_includes_are_silently_skipped() {
    // GNU skips a literal `$...` path without env expansion (the pinned $HOME
    // case lives in the oracle include-path-rules test; no process environment
    // is mutated here) and skips an unknown `~user` account the same way.
    for (include, check_absent) in [
        (
            "$include $SUSHLINE_INPUTRC_INCLUDE_DIR/included.inputrc",
            true,
        ),
        (
            "$include ~sushline-nonexistent-user-xyz/definitely-not-present.inputrc",
            false,
        ),
    ] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        InputrcParser::new()
            .parse_str(
                &format!("{include}\n\"\\C-o\": end-of-line"),
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        if check_absent {
            // Would be `on` under env expansion; stays absent when left literal.
            assert!(!variables.contains_key("completion-ignore-case"));
        }
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            Some(&KeyBinding::Command(EditCommand::EndOfLine)),
            "{include:?}"
        );
    }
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
fn tilde_user_lookup_failures_preserve_relative_cwd_marker_path() {
    // Absent and failed lookups resolve to a CWD-relative marker path.
    for (spelling, user, is_error) in [
        (
            "~sushline-no-such-user/marker.inputrc",
            b"sushline-no-such-user".as_slice(),
            false,
        ),
        (
            "~sushline-lookup-error-inputrc/marker.inputrc",
            b"sushline-lookup-error-inputrc".as_slice(),
            true,
        ),
    ] {
        let lookup_error = std::io::Error::from(std::io::ErrorKind::Other);
        let path = expand_include_path_with_home(spelling, None, |actual| {
            assert_eq!(actual, Some(user));
            if is_error {
                Err::<std::ffi::OsString, _>(lookup_error).ok()
            } else {
                None
            }
        })
        .unwrap();
        assert_eq!(path, PathBuf::from(spelling));
        assert!(path.is_relative());

        let cwd = tempfile::tempdir().unwrap();
        let marker_dir = cwd.path().join(spelling.split('/').next().unwrap());
        fs::create_dir(&marker_dir).unwrap();
        let marker = marker_dir.join("marker.inputrc");
        let contents = "set completion-ignore-case on\n";
        fs::write(&marker, contents).unwrap();
        // Resolve against a test-owned CWD without changing the process CWD.
        let resolved = cwd.path().join(path);
        assert_eq!(resolved, marker);
        assert_eq!(fs::read_to_string(resolved).unwrap(), contents);
    }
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
fn include_cycles_hit_depth_protection() {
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
fn acyclic_include_chains_apply_leaf_setting() {
    for depth in [18, 32] {
        let dir = tempfile::tempdir().unwrap();
        let main = write_acyclic_include_chain(dir.path(), depth);
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        InputrcParser::new()
            .parse_file(&main, &Config::default(), &mut keymap, &mut variables)
            .unwrap_or_else(|err| {
                panic!("measured {depth}-deep acyclic $include chain is accepted: {err:?}")
            });
        assert!(variables.is_on("completion-ignore-case"), "depth={depth}");
    }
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
fn eight_bit_escapes_do_not_abort_later_lines() {
    // `"\\400"` wraps to NUL and `"\\x"` stays `x`; none fails the file.
    for (escape, key) in [
        ("\\400", &[0x00][..]),
        ("\\x", b"x".as_slice()),
        ("\\777", &[0xff][..]),
    ] {
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::new();
        InputrcParser::new()
            .parse_str(
                &format!("\"{escape}\": beginning-of-line\nset bell-style none"),
                &Config::default(),
                &mut keymap,
                &mut variables,
            )
            .unwrap();
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, key),
            Some(&KeyBinding::Command(EditCommand::BeginningOfLine)),
            "{escape:?}"
        );
        assert_eq!(variables["bell-style"], "none", "{escape:?}");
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
fn pinned_application_conditions_match_sushline() {
    // Pinned GNU 8.3 fixtures; no broader case-folding or prefix rule.
    for (application_name, condition, prefix, expected) in [
        (
            "sushline-inputrc-conditions-probe",
            "SUSHLINE-INPUTRC-CONDITIONS-PROBE",
            "",
            "IF_TRUE",
        ),
        (
            "SUSHLINE-INPUTRC-CONDITIONS-PROBE",
            "sushline-inputrc-conditions-probe",
            "",
            "IF_TRUE",
        ),
        (
            "sushline-inputrc-conditions-probe",
            "sushline-inputrc-conditions",
            "set editing-mode emacs\nset enable-bracketed-paste off\n",
            "IF_FALSE",
        ),
        (
            "sushline-inputrc-conditions",
            "sushline-inputrc-conditions-probe",
            "set editing-mode emacs\nset enable-bracketed-paste off\n",
            "IF_FALSE",
        ),
    ] {
        let config = Config {
            application_name: application_name.into(),
            ..Config::default()
        };
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::default_for_config(&config);
        let inputrc = format!(
            "{prefix}$if {condition}\n\"\\C-o\": \"IF_TRUE\"\n$else\n\"\\C-o\": \"IF_FALSE\"\n$endif\n"
        );
        let diagnostics = InputrcParser::new()
            .parse_str(&inputrc, &config, &mut keymap, &mut variables)
            .unwrap();
        assert!(diagnostics.is_empty(), "{condition}: {diagnostics:?}");
        assert_eq!(
            keymap.lookup(&KeyMapName::EmacsStandard, &[0x0f]),
            Some(&KeyBinding::Macro(expected.as_bytes().to_vec())),
            "{condition}"
        );
    }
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
    for (start, is_emacs) in [
        (KeyMapName::EmacsMeta, true),
        (KeyMapName::EmacsCtlx, true),
        (KeyMapName::ViCommand, false),
        (KeyMapName::ViInsert, false),
    ] {
        let mut keymap = KeyMap::emacs_default();
        keymap.set_current(start.clone());
        let variables = Variables::default_for_config(&config);
        assert_eq!(
            eval_condition(
                "mode=emacs",
                &config,
                &keymap,
                &variables,
                &start,
                "8.3",
                None,
            ),
            is_emacs,
            "start={start:?}"
        );
        assert_eq!(
            eval_condition("mode=vi", &config, &keymap, &variables, &start, "8.3", None,),
            !is_emacs,
            "start={start:?}"
        );
        if !is_emacs {
            continue;
        }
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
fn conditional_frames_span_includes() {
    for (child_name, child_contents, parent_before, parent_after, expected) in [
        (
            "child.inputrc",
            "$if mode=emacs\n\"\\C-o\": \"C\"\n",
            "$include ",
            "\n$endif\n",
            b"C".as_slice(),
        ),
        (
            "child2.inputrc",
            "$else\n\"\\C-o\": \"C\"\n",
            "$if mode=emacs\n\"\\C-o\": \"A\"\n$include ",
            "\n$endif\n",
            b"A".as_slice(),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let child = dir.path().join(child_name);
        let parent = dir.path().join("inputrc");
        fs::write(&child, child_contents).unwrap();
        fs::write(
            &parent,
            format!("{parent_before}{}{parent_after}", child.display()),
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
            Some(&KeyBinding::Macro(expected.to_vec()))
        );
    }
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
    for (condition, show_expected, eval_expected) in [
        ("completion-ignore-case =off", "on", true),
        ("nosuchvar > x", "off", false),
    ] {
        let config = Config::default();
        let keymap = KeyMap::emacs_default();
        let mut variables = Variables::default_for_config(&config);
        variables.insert("completion-ignore-case".into(), "off".into());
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
            eval_expected,
            "{condition}"
        );
        let inputrc = format!("$if {condition}\nset show-all-if-ambiguous on\n$endif\n");
        let mut keymap = KeyMap::emacs_default();
        let mut variables = Variables::default_for_config(&config);
        variables.insert("completion-ignore-case".into(), "off".into());
        let reported = InputrcParser::new()
            .parse_str(&inputrc, &config, &mut keymap, &mut variables)
            .unwrap();
        assert!(reported.is_empty(), "{condition}: {reported:?}");
        assert_eq!(
            variables["show-all-if-ambiguous"], show_expected,
            "{condition}"
        );
    }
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
    // A trailing CR is ordinary input for most conditions but trailing
    // garbage for `$if version`.
    for (condition, term, message) in [
        (
            "completion-ignore-case = off\r",
            Some("xterm-256-color"),
            None,
        ),
        ("term=xterm\r", Some("xterm-256-color"), None),
        ("mode=emacs\r", Some("xterm-256-color"), None),
        ("sushline\r", Some("xterm-256-color"), None),
        (
            "version > 8.0\r",
            None,
            Some("trailing garbage on line: `\r'"),
        ),
    ] {
        assert!(
            !eval_condition(
                condition,
                &config,
                &keymap,
                &variables,
                &KeyMapName::EmacsStandard,
                "8.3",
                term,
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
        match message {
            None => assert!(reported.is_empty(), "{condition:?}: {reported:?}"),
            Some(expected) => {
                assert_eq!(reported.len(), 1, "{reported:?}");
                assert_eq!(reported[0].variable, "");
                assert_eq!(reported[0].message, expected);
                assert!(reported[0].directive_message);
            }
        }
    }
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
