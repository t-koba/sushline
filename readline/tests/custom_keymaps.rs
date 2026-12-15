mod common;

use common::MemoryTerminal;
use readline::{
    BindQuery, CommandContext, CommandEditor, Config, EditCommand, Editor, History, HookAccess,
    Hooks, InputrcPath, KeyBinding, KeyMapError, KeyMapName, KeySequence, Prompt, ReadlineResult,
    TerminalEvent,
};
use std::task::Poll;

fn editor() -> Editor<MemoryTerminal> {
    let mut terminal = MemoryTerminal::with_events(Vec::new());
    terminal.reject_reads = true;
    Editor::new(
        Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    )
}

fn read(
    editor: &mut Editor<MemoryTerminal>,
    hooks: &mut impl Hooks,
    keys: &[u8],
) -> ReadlineResult {
    let mut session = editor.start_read_line(Prompt::new(""), hooks).unwrap();
    match session
        .feed(TerminalEvent::Bytes(keys.to_vec()), hooks)
        .unwrap()
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("read did not finish after keys {keys:?}"),
    }
}

#[derive(Default)]
struct InsertMarker(Vec<KeyMapName>);

impl Hooks for InsertMarker {
    fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
        assert_eq!(context.command, "marker");
        self.0.push(context.keymap);
        editor.insert_text(b"X");
    }
}

#[test]
fn create_and_bind_without_selecting_then_read_on_one_editor_only() {
    let mut first = editor();
    let mut second = editor();
    let mut hooks = InsertMarker::default();
    let map = first.create_keymap("prompt").unwrap();
    {
        let mut bind = first.bind_api_for_keymap(&map).unwrap();
        let functions = bind.print(BindQuery::PrintFunctions);
        assert!(functions.starts_with("\n"), "{functions:?}");
        assert!(
            functions
                .lines()
                .filter(|line| !line.is_empty())
                .all(|line| line.ends_with("is not bound to any keys"))
        );
        bind.apply_line(r##""#": beginning-of-line"##).unwrap();
        bind.apply_line(r#""!": accept-line"#).unwrap();
        bind.bind_application_command(r#""@""#, "marker").unwrap();
    }
    assert_eq!(
        read(&mut first, &mut hooks, b"abc#@!\r"),
        ReadlineResult::Line(b"abc#@!".to_vec())
    );
    assert_eq!(
        second.select_keymap(&map),
        Err(KeyMapError::UnknownName("prompt".into()))
    );
    let other = second.copy_keymap(&KeyMapName::Emacs, "prompt").unwrap();
    assert_eq!(other, map);
    first.select_keymap(&map).unwrap();
    second.select_keymap(&other).unwrap();
    assert_eq!(
        read(&mut first, &mut hooks, b"abc#@!"),
        ReadlineResult::Line(b"Xabc".to_vec())
    );
    assert_eq!(
        read(&mut second, &mut hooks, b"abc#@!\r"),
        ReadlineResult::Line(b"abc#@!".to_vec())
    );
    assert_eq!(hooks.0, [map]);
}

#[test]
fn copies_snapshot_relative_bindings_and_unbinds_from_emacs_views() {
    for view in [KeyMapName::EmacsMeta, KeyMapName::EmacsCtlx] {
        let mut editor = editor();
        {
            let mut bind = editor.bind_api_for_keymap(&view).unwrap();
            bind.apply_line(r#""\C-a": beginning-of-line"#).unwrap();
            bind.unbind_key(r#""\C-e""#).unwrap();
            bind.apply_line(r#""!": accept-line"#).unwrap();
            for key in ['a', 'b', 'c', 'X', 'Y'] {
                bind.apply_line(&format!(r#""{key}": self-insert"#))
                    .unwrap();
            }
        }
        let copy = editor.copy_keymap(&view, "view").unwrap();
        let snapshot = editor.copy_keymap(&copy, "snapshot").unwrap();
        for source in [&view, &copy] {
            editor
                .bind_api_for_keymap(source)
                .unwrap()
                .apply_line(r#""\C-a": end-of-line"#)
                .unwrap();
        }
        editor.terminal_mut().tty_special = vec![(1, "end-of-line"), (5, "end-of-line")];
        editor.select_keymap(&snapshot).unwrap();
        // C-a remains explicitly bound, and C-e remains unbound after refresh.
        assert_eq!(
            read(&mut editor, &mut (), b"abc\x01X\x05Y!"),
            ReadlineResult::Line(b"XYabc".to_vec())
        );
    }
}

#[test]
fn vi_custom_defaults_use_vi_semantics_and_restore_after_builtin_transitions() {
    let mut editor = editor();
    let mut hooks = InsertMarker::default();
    let insert = editor.copy_keymap(&KeyMapName::ViInsert, "insert").unwrap();
    editor
        .bind_api_for_keymap(&insert)
        .unwrap()
        .bind_application_command(r#""@""#, "marker")
        .unwrap();
    editor.terminal_mut().tty_special = vec![(15, "end-of-file")];
    editor.select_keymap(&insert).unwrap();
    // In vi, the terminal EOF key is not ordinary delete-char.
    assert_eq!(read(&mut editor, &mut hooks, b"\x0f"), ReadlineResult::Eof);
    // ESC then 0x use built-in vi-command; i returns to built-in vi-insert,
    // where @ inserts literally even though @ invoked the hook before ESC.
    assert_eq!(
        read(&mut editor, &mut hooks, b"xy@\x1b0xi@\r"),
        ReadlineResult::Line(b"@yX".to_vec())
    );
    assert_eq!(
        read(&mut editor, &mut hooks, b"b@\r"),
        ReadlineResult::Line(b"bX".to_vec())
    );
    assert_eq!(hooks.0, [insert.clone(), insert]);
    let command = editor
        .copy_keymap(&KeyMapName::ViCommand, "command")
        .unwrap();
    editor
        .bind_api_for_keymap(&command)
        .unwrap()
        .unbind_key(r#""Q""#)
        .unwrap();
    editor.select_keymap(&command).unwrap();
    // Unlike in insert maps, an unbound printable key is not self-inserting.
    assert_eq!(
        read(&mut editor, &mut hooks, b"Q\r"),
        ReadlineResult::Line(Vec::new())
    );
}

#[test]
fn custom_keymaps_match_raw_key_bytes() {
    let mut editor = editor();
    let map = editor.create_keymap("raw").unwrap();
    editor
        .bind_api_for_keymap(&map)
        .unwrap()
        .apply_line(r#""\377": accept-line"#)
        .unwrap();
    editor.select_keymap(&map).unwrap();

    assert_eq!(
        read(&mut editor, &mut (), &[0xff]),
        ReadlineResult::Line(Vec::new())
    );
}

#[test]
fn names_are_validated_and_inputrc_cannot_target_a_custom_default() {
    let mut editor = editor();
    assert_eq!(
        editor.create_keymap("bad name"),
        Err(KeyMapError::InvalidName("bad name".into()))
    );
    assert_eq!(
        editor.create_keymap("VI-MOVE"),
        Err(KeyMapError::ReservedName("VI-MOVE".into()))
    );
    let map = editor.copy_keymap(&KeyMapName::Emacs, "prompt").unwrap();
    assert_eq!(
        editor.create_keymap("prompt"),
        Err(KeyMapError::DuplicateName("prompt".into()))
    );
    let unknown = KeyMapName::Custom("Prompt".into());
    assert!(matches!(
        editor.bind_api_for_keymap(&unknown),
        Err(KeyMapError::UnknownName(_))
    ));
    assert_eq!(
        editor.copy_keymap(&unknown, "new"),
        Err(KeyMapError::UnknownName("Prompt".into()))
    );
    assert_eq!(KeyMapName::parse(map.as_str()), None);
    let outcome = editor.bind_api().apply_builtin_args(&["-m", map.as_str()]);
    assert!(!outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        outcome.diagnostics[0].message,
        format!("`{}': invalid keymap name", map.as_str())
    );
    editor.select_keymap(&map).unwrap();
    assert_eq!(
        read(&mut editor, &mut (), b"abc\r"),
        ReadlineResult::Line(b"abc".to_vec())
    );
    editor
        .load_inputrc_str("set keymap prompt\n\"!\": beginning-of-line\nset editing-mode vi\n")
        .unwrap();
    assert!(!editor.inputrc_diagnostics().is_empty());
    assert_eq!(
        read(&mut editor, &mut (), b"abc!X\r"),
        ReadlineResult::Line(b"abc!X".to_vec())
    );
    editor.select_keymap(&KeyMapName::Emacs).unwrap();
    assert_eq!(
        read(&mut editor, &mut (), b"abc!X\r"),
        ReadlineResult::Line(b"Xabc".to_vec())
    );
}

#[test]
fn removing_selected_custom_map_falls_back_and_releases_its_name() {
    let mut editor = editor();
    let map = editor
        .copy_keymap(&KeyMapName::ViCommand, "temporary")
        .unwrap();
    editor.select_keymap(&map).unwrap();

    editor.remove_keymap(&map).unwrap();
    assert_eq!(editor.create_keymap("temporary").unwrap(), map);
    // Vi-command is the source base: @ remains unbound after the selected
    // custom map is removed, rather than resolving through a dangling name or
    // silently falling back to the Emacs default.
    assert_eq!(
        read(&mut editor, &mut (), b"@\r"),
        ReadlineResult::Line(Vec::new())
    );
}

#[test]
fn removing_builtin_unknown_or_invalid_maps_reports_errors() {
    let mut editor = editor();
    assert_eq!(
        editor.remove_keymap(&KeyMapName::Emacs),
        Err(KeyMapError::CannotRemoveBuiltIn("emacs".into()))
    );
    assert_eq!(
        editor.remove_keymap(&KeyMapName::Custom("missing".into())),
        Err(KeyMapError::UnknownName("missing".into()))
    );
    assert_eq!(
        editor.remove_keymap(&KeyMapName::Custom("bad name".into())),
        Err(KeyMapError::InvalidName("bad name".into()))
    );
}

#[test]
fn typed_bind_queries_respect_emacs_views_and_custom_maps() {
    let mut editor = editor();
    let control_u = KeySequence::parse(r#""\C-u""#).unwrap();
    let bind = editor.bind_api_for_keymap(&KeyMapName::EmacsCtlx).unwrap();
    assert_eq!(
        bind.binding_for_key_sequence(&control_u),
        Some(&KeyBinding::Command(EditCommand::Undo))
    );
    assert_eq!(
        bind.key_sequences_for_function("undo").unwrap(),
        vec![control_u]
    );
    drop(bind);

    let map = editor.create_keymap("typed").unwrap();
    let custom_key = KeySequence::new(vec![0xff]);
    let mut bind = editor.bind_api_for_keymap(&map).unwrap();
    bind.bind_application_command(r#""\377""#, "custom-command")
        .unwrap();
    assert_eq!(
        bind.binding_for_key_sequence(&custom_key),
        Some(&KeyBinding::ApplicationCommand(
            "custom-command".to_string()
        ))
    );
}
