mod common;

use common::MemoryTerminal;
use readline::{
    Config, Editor, History, HistoryBackend, HistoryChars, HistoryCursorState, HistoryDirection,
    HistoryEntry, HistoryExpansion, HistoryExpansionContext, HistoryExpansionPolicy,
    HistorySearchMatch, HistoryUndoEntry, HistoryWordIndex, HookEditor, Hooks, InputrcPath, Prompt,
    ReadlineResult, TerminalEvent, get_history_event, history_arg_extract, history_tokenize,
};
use std::task::Poll;

struct CustomHistory {
    inner: History,
    accepted: usize,
}

impl HistoryBackend for CustomHistory {
    fn len(&self) -> usize {
        self.inner.len()
    }

    fn get(&self, index: usize) -> Option<&HistoryEntry> {
        self.inner.get(index)
    }

    fn get_event_entry(&self, event: usize) -> Option<&HistoryEntry> {
        HistoryBackend::get_event_entry(&self.inner, event)
    }

    fn event_base(&self) -> Option<usize> {
        HistoryBackend::event_base(&self.inner)
    }

    fn push_bytes(&mut self, line: Vec<u8>) {
        self.accepted += 1;
        self.inner.push_bytes(line)
    }

    fn enforce_max_len_preserving_position(&mut self, max_len: Option<usize>) {
        self.inner.enforce_max_len_preserving_position(max_len)
    }

    fn where_history(&self) -> usize {
        self.inner.where_history()
    }

    fn set_pos(&mut self, pos: usize) -> bool {
        self.inner.set_pos(pos)
    }

    fn reset_cursor(&mut self) {
        self.inner.reset_cursor()
    }

    fn cursor_state(&self) -> HistoryCursorState {
        self.inner.cursor_state()
    }

    fn restore_cursor_state(&mut self, state: HistoryCursorState) -> usize {
        self.inner.restore_cursor_state(state)
    }

    fn navigate_bytes(&mut self, direction: HistoryDirection, current: Vec<u8>) -> Option<Vec<u8>> {
        self.inner.navigate_bytes(direction, current)
    }

    fn beginning_bytes(&mut self, current: Vec<u8>) -> Option<Vec<u8>> {
        self.inner.beginning_bytes(current)
    }

    fn end_bytes(&mut self) -> Option<Vec<u8>> {
        self.inner.end_bytes()
    }

    fn history_search_bytes_with_case(
        &mut self,
        needle: &[u8],
        direction: HistoryDirection,
        ignore_case: bool,
    ) -> Option<HistorySearchMatch> {
        self.inner
            .history_search_bytes_with_case(needle, direction, ignore_case)
    }

    fn search_prefix_backward_bytes_with_case(
        &mut self,
        prefix: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        self.inner
            .search_prefix_backward_bytes_with_case(prefix, current, ignore_case)
    }

    fn search_prefix_forward_bytes_with_case(
        &mut self,
        prefix: &[u8],
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        self.inner
            .search_prefix_forward_bytes_with_case(prefix, ignore_case)
    }

    fn search_containing_backward_from_cursor_bytes_with_case(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        self.inner
            .search_containing_backward_from_cursor_bytes_with_case(needle, current, ignore_case)
    }

    fn search_containing_forward_from_cursor_bytes_with_case(
        &mut self,
        needle: &[u8],
        current: Vec<u8>,
        ignore_case: bool,
    ) -> Option<Vec<u8>> {
        self.inner
            .search_containing_forward_from_cursor_bytes_with_case(needle, current, ignore_case)
    }

    fn set_line_bytes(&mut self, index: usize, line: Vec<u8>) -> bool {
        self.inner.set_line_bytes(index, line)
    }

    fn set_undo_list(&mut self, index: usize, undo_list: Vec<HistoryUndoEntry>) -> bool {
        self.inner.set_undo_list(index, undo_list)
    }

    fn restore_line_and_undo(
        &mut self,
        index: usize,
        line: Vec<u8>,
        undo_list: Vec<HistoryUndoEntry>,
        modified: bool,
    ) -> bool {
        self.inner
            .restore_line_and_undo(index, line, undo_list, modified)
    }
}
#[test]
fn refetching_the_current_entry_keeps_undo_with_the_live_edit() {
    let mut history = History::new();
    history.push("abc");
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        b"\x10\x05\x7f\x0f\r\x10\x1f\r".to_vec(),
    )]);
    let mut editor = Editor::new(Config::default(), terminal, history);
    editor.load_inputrc_str(r#""\C-o": fetch-history"#).unwrap();
    for expected in ["ab", "abc"] {
        assert_eq!(
            editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
            ReadlineResult::Line(expected.as_bytes().to_vec())
        );
    }
}

#[test]
fn replaced_history_bytes_do_not_keep_the_old_undo_chain() {
    for (replace, expected) in [(false, "echo OLD!"), (true, "echo NEW")] {
        let mut history = History::new();
        history.push("echo OLD!");
        history.reset_cursor();
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"\x10\x7f\x0e\r".to_vec()),
            TerminalEvent::Bytes(b"\x10\x1f\r".to_vec()),
        ]);
        let mut editor = Editor::new(Config::default(), terminal, history);
        assert_eq!(
            editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
            ReadlineResult::Line(Vec::new())
        );
        if replace {
            editor.history_mut().replace(0, "echo NEW").unwrap();
        }
        assert_eq!(
            editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
            ReadlineResult::Line(expected.as_bytes().to_vec()),
            "replace={replace}"
        );
    }
}

#[test]
fn undo_stops_at_a_stale_history_edit() {
    let mut history = History::new();
    history.push("old");
    let edit = |text: &[u8], previous: &[u8]| HistoryUndoEntry {
        start: 0,
        inserted: text.to_vec(),
        deleted: previous.to_vec(),
        undo_point: None,
    };
    history.set_undo_list(0, vec![edit(b"new", b""), edit(b"old", b"new")]);
    history.replace(0, "new");
    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x10\x1f\x1f\r".to_vec())]);
    let mut editor = Editor::new(Config::default(), terminal, history);
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"new".to_vec())
    );
}

#[test]
fn editor_uses_a_custom_backend_through_nested_reads() {
    let mut inner = History::new();
    for line in [b"discard".as_slice(), b"older", b"echo \xff"] {
        inner.push_bytes(line.to_vec());
    }
    let history = CustomHistory { inner, accepted: 0 };
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        auto_add_history: true,
        ..Default::default()
    };
    let terminal = MemoryTerminal::with_events(Vec::new()).with_utf8_byte_io();
    let mut editor: Editor<_, CustomHistory> = Editor::new(config, terminal, history);
    editor.bind_api().apply_line("set history-size 2").unwrap();
    editor
        .bind_api()
        .apply_line(r#""\C-o": history-expand-line"#)
        .unwrap();
    assert_eq!(editor.history().get(0).unwrap().line_bytes, b"older");
    editor.history_mut().reset_cursor();

    let bytes = |input: &[u8]| TerminalEvent::Bytes(input.to_vec());
    let mut hooks = HistoryHook;
    let mut outer = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    // Edit the newest entry, leave it to commit the edit, then recall it again.
    assert_eq!(
        outer
            .feed(bytes(b"draft\x10!\x10\x0e"), &mut hooks)
            .unwrap(),
        Poll::Pending
    );
    assert_eq!(outer.snapshot().unwrap().line, b"echo \xff!");
    assert_eq!(outer.snapshot().unwrap().undo_list.len(), 1);
    let mut suspended = outer.suspend().unwrap();
    let mut nested = suspended
        .start_nested_read_line(Prompt::new("nested> "), &mut hooks)
        .unwrap();
    // Trimming event 1 leaves event 3 as the newest absolute event. Expansion
    // borrows the same backend; accepting the nested line trims "older".
    assert_eq!(
        nested.feed(bytes(b"!3\x0f\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"echo \xff!".to_vec()))
    );
    drop(nested);

    let mut outer = suspended.resume().unwrap();
    assert_eq!(
        outer.feed(bytes(b"\x1f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(outer.snapshot().unwrap().line, b"echo \xff");
    // Restored cursor points to the original entry after the trim, not to the
    // nested line. Step onto the nested line, then return to the saved draft.
    assert_eq!(
        outer.feed(bytes(b"\x0e"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(outer.snapshot().unwrap().line, b"echo \xff!");
    assert_eq!(
        outer.feed(bytes(b"\x0e\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"draft".to_vec()))
    );
    drop(outer);
    assert_eq!(editor.history().accepted, 2);
    assert_eq!(editor.history().get(1).unwrap().line_bytes, b"draft");
}

struct AliasHook;

impl Hooks for AliasHook {
    fn expand_aliases(&mut self, line: &[u8], _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
        line.strip_prefix(b"ll").map(|rest| {
            let mut out = b"ls -l".to_vec();
            out.extend_from_slice(rest);
            out
        })
    }
}

struct HistoryHook;

impl Hooks for HistoryHook {
    fn expand_history(
        &mut self,
        context: HistoryExpansionContext<'_>,
        editor: &mut HookEditor<'_>,
    ) -> Result<HistoryExpansion, String> {
        ().expand_history(context, editor)
    }
}

struct HistoryAndAliasHook;

impl Hooks for HistoryAndAliasHook {
    fn expand_aliases(&mut self, line: &[u8], _editor: &mut HookEditor<'_>) -> Option<Vec<u8>> {
        line.strip_prefix(b"ll").map(|rest| {
            let mut out = b"ls -l".to_vec();
            out.extend_from_slice(rest);
            out
        })
    }

    fn expand_history(
        &mut self,
        context: HistoryExpansionContext<'_>,
        editor: &mut HookEditor<'_>,
    ) -> Result<HistoryExpansion, String> {
        HistoryHook.expand_history(context, editor)
    }
}

#[test]
fn readline_reexports_history_helper_apis() {
    let policy = HistoryExpansionPolicy::default();
    let line = b"echo one | sed 's/o/O/'";
    assert_eq!(
        history_tokenize(line, &policy),
        vec![
            b"echo".to_vec(),
            b"one".to_vec(),
            b"|".to_vec(),
            b"sed".to_vec(),
            b"'s/o/O/'".to_vec(),
        ]
    );
    assert_eq!(
        history_arg_extract(1, 3, line, &policy),
        Some(b"one | sed".to_vec())
    );
    assert_eq!(
        history_arg_extract(
            HistoryWordIndex::Last,
            HistoryWordIndex::Last,
            line,
            &policy
        ),
        Some(b"'s/o/O/'".to_vec())
    );

    let mut history = History::new();
    history.push("echo previous");
    let event = get_history_event(b"!!", &history, HistoryChars::parse("!^#"), &policy)
        .unwrap()
        .expect("event");
    assert_eq!(event.line, b"echo previous");
    assert_eq!(event.next_index, 2);
}

#[test]
fn named_history_expansion_commands_expand_events() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!!:1-$:gs/e/E/".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut history = History::new();
    history.push("echo previous value");
    let config = Config {
        auto_add_history: true,
        ..Default::default()
    };
    let mut line = Editor::new(config, terminal, history);
    line.load_inputrc_str("\"\\C-o\": history-expand-line")
        .unwrap();
    let mut hooks = HistoryHook;
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("prEvious valuE".as_bytes().to_vec())
    );
}

#[test]
fn history_expansion_command_without_hook_uses_core_expander() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!!".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut history = History::new();
    history.push("echo previous");
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": history-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"echo previous".to_vec()));
}

#[test]
fn history_expansion_inhibits_expansion_in_single_quotes_by_default() {
    // GNU has no `history-quotes-inhibit-expansion` variable; single-quote
    // inhibition is the default behavior, so the unknown variable is
    // ignored and the quoted event stays literal anyway.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"'!!'".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut history = History::new();
    history.push("echo previous");
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str(
        "set history-quotes-inhibit-expansion on\n\"\\C-o\": history-expand-line",
    )
    .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"'!!'".to_vec()));
}

#[test]
fn history_expansion_print_only_status_is_observable() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!!:p".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut history = History::new();
    history.push("echo previous");
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": history-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"!!:p".to_vec()));
    assert!(line.terminal().out.contains("echo previous"));
}

#[test]
fn print_only_history_expansion_preserves_invalid_utf8_bytes() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!!:p".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut history = History::new();
    history.push_bytes(b"echo \xff tail".to_vec());
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": history-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"!!:p".to_vec()));
    assert_eq!(line.terminal().diagnostic_bytes, b"echo \xff tail\n");
}

#[test]
fn history_expansion_hook_can_return_print_only_status() {
    struct PrintOnlyHook;

    impl Hooks for PrintOnlyHook {
        fn expand_history(
            &mut self,
            context: HistoryExpansionContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Result<HistoryExpansion, String> {
            assert_eq!(context.line, b"!!");
            Ok(HistoryExpansion {
                line: b"hook-expanded".to_vec(),
                status: history::expansion::HistoryExpansionStatus::PrintOnly,
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!!".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = PrintOnlyHook;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": history-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"!!".to_vec()));
    assert!(line.terminal().out.contains("hook-expanded"));
}

#[test]
fn alias_expansion_uses_shell_hook_boundary() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"ll /tmp".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = AliasHook;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": alias-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("ls -l /tmp".as_bytes().to_vec())
    );
}

#[test]
fn history_and_alias_expansion_combines_history_then_shell_alias() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!!".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut history = History::new();
    history.push("ll /var");
    let mut hooks = HistoryAndAliasHook;
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": history-and-alias-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("ls -l /var".as_bytes().to_vec())
    );
}

#[test]
fn history_expansion_hook_can_replace_core_expander() {
    struct HistoryHook;

    impl Hooks for HistoryHook {
        fn expand_history(
            &mut self,
            context: HistoryExpansionContext<'_>,
            _editor: &mut HookEditor<'_>,
        ) -> Result<HistoryExpansion, String> {
            assert_eq!(context.line, b"!!");
            Ok(HistoryExpansion {
                line: b"hook-expanded".to_vec(),
                status: history::expansion::HistoryExpansionStatus::Expanded,
            })
        }
    }

    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!!".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut hooks = HistoryHook;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("\"\\C-o\": history-expand-line")
        .unwrap();
    let result = line.read_line(Prompt::new("> "), &mut hooks).unwrap();
    assert_eq!(
        result,
        ReadlineResult::Line("hook-expanded".as_bytes().to_vec())
    );
}

#[test]
fn history_size_trim_preserves_absolute_event_numbers() {
    let mut history = History::new();
    for line in ["A", "B", "C", "D", "E"] {
        history.push(line);
    }
    let mut line = Editor::new(
        Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        },
        MemoryTerminal::with_events(Vec::new()),
        history,
    );

    line.bind_api().apply_line("set history-size 3").unwrap();
    assert_eq!(line.history().event_base(), Some(3));
    assert!(line.history().get_event_entry(1).is_none());
    assert!(line.history().get_event_entry(2).is_none());
    assert_eq!(line.history().get_event_entry(3).unwrap().line_bytes, b"C");
    assert_eq!(line.history().get_event_entry(4).unwrap().line_bytes, b"D");
    assert_eq!(line.history().get_event_entry(5).unwrap().line_bytes, b"E");
}

#[test]
fn history_size_variable_limits_accepted_history() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"new".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut history = History::new();
    history.push("old1");
    history.push("old2");
    let config = Config {
        auto_add_history: true,
        ..Default::default()
    };
    let mut line = Editor::new(config, terminal, history);
    line.load_inputrc_str("set history-size 2").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("new".as_bytes().to_vec()));
    assert_eq!(
        line.history()
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["old2", "new"]
    );
}

#[test]
fn zero_history_size_skips_automatic_push_and_preserves_next_event_number() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"discarded".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
        TerminalEvent::Bytes(b"retained".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        auto_add_history: true,
        ..Default::default()
    };
    let history = CustomHistory {
        inner: History::new(),
        accepted: 0,
    };
    let mut line: Editor<_, CustomHistory> = Editor::new(config, terminal, history);

    line.bind_api().apply_line("set history-size 0").unwrap();
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"discarded".to_vec())
    );
    assert_eq!(line.history().accepted, 0);
    assert!(line.history().is_empty());
    assert_eq!(line.history().event_base(), Some(1));

    line.bind_api().apply_line("set history-size 2").unwrap();
    assert_eq!(
        line.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"retained".to_vec())
    );
    assert_eq!(line.history().accepted, 1);
    assert_eq!(line.history().event_base(), Some(1));
    assert_eq!(
        line.history().get_event_entry(1).unwrap().line_bytes,
        b"retained"
    );
}

#[test]
fn history_expansion_retains_substring_search_across_editor_expansions() {
    // Editor owns GNU most-recent-search memory across expansions and reads:
    // `!??` reuses the previous `!?` needle and `!:%` reuses its matched word.
    let mut history = History::new();
    history.push("echo alpha");
    history.push("echo beta");
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!?alpha?".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": history-expand-line")
        .unwrap();
    let first = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(first, ReadlineResult::Line(b"echo alpha".to_vec()));

    *line.terminal_mut() = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!??".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let second = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(second, ReadlineResult::Line(b"echo alpha".to_vec()));

    *line.terminal_mut() = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!:%".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let third = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(third, ReadlineResult::Line(b"alpha".to_vec()));
}

#[test]
fn history_expansion_retains_substitution_across_editor_expansions() {
    // Editor owns GNU History-library substitution memory across expansions
    // and reads: `&` and empty-old reuse the previous substitution.
    let mut history = History::new();
    history.push("echo alpha beta alpha");
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!!:s/alpha/OMEGA/".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("\"\\C-o\": history-expand-line")
        .unwrap();
    let first = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        first,
        ReadlineResult::Line(b"echo OMEGA beta alpha".to_vec())
    );

    *line.terminal_mut() = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!!:&".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let second = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        second,
        ReadlineResult::Line(b"echo OMEGA beta alpha".to_vec())
    );

    *line.terminal_mut() = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"!!:s//Z/".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let third = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(third, ReadlineResult::Line(b"echo Z beta alpha".to_vec()));
}
