//! Public contracts for application-command input continuations.

mod common;

use common::MemoryTerminal;
use readline::{
    CommandContext, CommandEditor, CompletionCandidate, CompletionDisplayContext,
    CompletionOptions, CompletionRequest, CompletionResponse, CompletionType, Config, Edit, Editor,
    History, HookAccess, HookEditor, Hooks, InputrcPath, KeyMapName, Prompt, ReadlineResult,
    SavedPrompt, SigintPolicy, TerminalEvent, TerminalSize, UndoRecord,
};
use std::num::NonZeroUsize;
use std::task::Poll;
use std::time::Instant;

fn bytes(bytes: &[u8]) -> TerminalEvent {
    TerminalEvent::Bytes(bytes.to_vec())
}

fn editor(terminal: MemoryTerminal) -> Editor<MemoryTerminal> {
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "ask")
        .unwrap();
    editor
}

fn host_editor() -> Editor<MemoryTerminal> {
    let mut terminal = MemoryTerminal::with_events(vec![]);
    terminal.reject_reads = true;
    editor(terminal)
}

#[test]
fn nonediting_application_commands_preserve_insert_undo_grouping() {
    struct Feedback(Option<bool>);
    impl Hooks for Feedback {
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
            if self.0.take().expect("one bound command") {
                editor.ring_bell();
            }
        }
    }

    for bell in [None, Some(false), Some(true)] {
        for (len, retained) in [(2, 0), (19, 0), (20, 20)] {
            let mut editor = host_editor();
            let mut hooks = Feedback(bell);
            let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
            let mut input = vec![b'a'; len];
            if bell.is_some() {
                input.push(0x0f);
            }
            input.extend_from_slice(b"b\x1f");
            assert_eq!(read.feed(bytes(&input), &mut hooks).unwrap(), Poll::Pending);
            assert_eq!(hooks.0, None);
            let draft = read.snapshot().unwrap();
            assert_eq!(draft.line, &input[..retained]);
            assert_eq!(draft.point, retained);
        }
    }
}

#[test]
fn application_command_can_undo_queued_edits_in_order() {
    struct Undo;
    impl Hooks for Undo {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "ask");
            editor.insert_text(b"temporary");
            editor.undo();
            editor.insert_text(b"kept");
        }
    }

    let mut editor = editor(MemoryTerminal::with_events(vec![bytes(b"\x0f\r")]));
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut Undo).unwrap(),
        ReadlineResult::Line(b"kept".to_vec())
    );
}

#[test]
fn application_command_group_is_visible_in_order_and_undoes_as_one_edit() {
    struct Group;
    impl Hooks for Group {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            match ctx.command {
                "ask" => {
                    assert!(ctx.undo_list.is_empty());
                    editor.apply_edit(Edit {
                        line: Some(b"base!".to_vec()),
                        ..Edit::default()
                    });
                    editor.apply_edit(Edit::default());
                    editor.apply_edit_group([Edit::default()]);
                    editor.invoke_application_command("pending");
                    editor.apply_edit_group([
                        Edit {
                            line: Some(b"bore!".to_vec()),
                            mark: Some(Some(2)),
                            ..Edit::default()
                        },
                        Edit {
                            line: Some(b"bone!".to_vec()),
                            point: Some(1),
                            ..Edit::default()
                        },
                    ]);
                    editor.invoke_application_command("inspect");
                    editor.apply_edit_group([
                        Edit {
                            line: Some(b"temporary".to_vec()),
                            ..Edit::default()
                        },
                        Edit {
                            line: Some(b"bone!".to_vec()),
                            point: Some(1),
                            ..Edit::default()
                        },
                    ]);
                    editor.apply_edit(Edit {
                        line: Some(b"done!".to_vec()),
                        ..Edit::default()
                    });
                }
                "pending" => assert!(ctx.undo_list.is_empty()),
                "inspect" => {
                    assert_eq!((ctx.line, ctx.point, ctx.mark), (&b"bone!"[..], 1, Some(2)));
                    let [first, group] = ctx.undo_list else {
                        panic!("expected one entry for the first edit and one for the group");
                    };
                    assert_eq!(first.removed_bytes(), b"base!");
                    assert_eq!(group.start(), 1);
                    assert_eq!(group.restored_bytes(), b"as");
                    assert_eq!(group.removed_bytes(), b"on");
                }
                name => panic!("unexpected command {name}"),
            }
        }
    }

    let mut editor = host_editor();
    let mut read = editor.start_read_line(Prompt::new(""), &mut Group).unwrap();
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut Group).unwrap(),
        Poll::Pending
    );
    let snapshot = read.snapshot().unwrap();
    assert_eq!(snapshot.line, b"done!");
    assert_eq!(snapshot.undo_list.len(), 3);
    for expected in [&b"bone!"[..], b"base!", b""] {
        assert_eq!(
            read.feed(bytes(b"\x1f"), &mut Group).unwrap(),
            Poll::Pending
        );
        assert_eq!(read.snapshot().unwrap().line, expected);
    }
}

#[test]
fn application_command_owns_redisplay_controls() {
    struct DisplayOperations {
        clear: bool,
        crlf: bool,
        force: bool,
    }

    impl Hooks for DisplayOperations {
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
            if self.clear {
                editor.clear_visible_line();
            }
            if self.crlf {
                editor.crlf();
            }
            editor.message("status");
            if self.force {
                editor.force_display_update();
            }
        }
    }

    fn run(clear: bool, crlf: bool, force: bool) -> (String, usize) {
        let terminal = MemoryTerminal::with_events(vec![bytes(b"abc\x0f\r")]);
        let mut editor = editor(terminal);
        assert_eq!(
            editor
                .read_line(
                    Prompt::new("> "),
                    &mut DisplayOperations { clear, crlf, force },
                )
                .unwrap(),
            ReadlineResult::Line(b"abc".to_vec())
        );
        (
            editor.terminal().out.clone(),
            editor.terminal().cleared_lines,
        )
    }

    let (baseline, baseline_clears) = run(false, false, false);
    let (cleared, clear_calls) = run(true, false, false);
    assert_eq!(clear_calls, baseline_clears + 1);

    let (with_crlf, _) = run(false, true, false);
    assert_eq!(
        with_crlf.matches("\r\n").count(),
        baseline.matches("\r\n").count() + 1
    );

    let (forced, _) = run(false, false, true);
    assert_eq!(
        forced.matches("> abc").count(),
        baseline.matches("> abc").count() + 1
    );
    assert!(cleared.contains("status"));
    assert!(cleared.rfind("> abc").unwrap() > cleared.find("status").unwrap());
}

#[test]
fn application_command_sets_and_clears_a_temporary_message() {
    struct Message(bool);

    impl Hooks for Message {
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
            if self.0 {
                editor.clear_message();
            } else {
                editor.set_message("working");
            }
            self.0 = !self.0;
        }
    }

    let mut editor = editor(MemoryTerminal::with_events(vec![bytes(b"abc\x0f\x0f\r")]));
    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut Message(false))
            .unwrap(),
        ReadlineResult::Line(b"abc".to_vec())
    );
    assert!(editor.terminal().out.contains("workingabc"));
    assert!(editor.terminal().out.ends_with("> abc\r\n"));
}

#[test]
fn application_command_clears_wrapped_rows_below_cursor() {
    fn cleared_rows(clear: bool) -> (usize, Vec<u16>) {
        struct Clear(bool);
        impl Hooks for Clear {
            fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
                if self.0 {
                    editor.clear_visible_line();
                }
            }
        }

        let mut terminal = MemoryTerminal::with_events(vec![bytes(b"abcdef\x01\x0f\r")]);
        terminal.columns = 4;
        let mut editor = editor(terminal);
        assert_eq!(
            editor
                .read_line(Prompt::new(""), &mut Clear(clear))
                .unwrap(),
            ReadlineResult::Line(b"abcdef".to_vec())
        );
        (
            editor.terminal().cleared_lines,
            editor.terminal().moved_down.clone(),
        )
    }

    let (baseline_clears, _) = cleared_rows(false);
    let (clear_calls, moved_down) = cleared_rows(true);
    assert_eq!(clear_calls, baseline_clears + 2);
    assert!(moved_down.contains(&1));
}

#[test]
fn application_command_on_new_line_resets_wrapped_display_geometry() {
    fn message_rows(after_new_line: bool) -> usize {
        struct NewLineMessage(bool);
        impl Hooks for NewLineMessage {
            fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
                if self.0 {
                    editor.on_new_line();
                }
                editor.message("status");
            }
        }

        let mut terminal = MemoryTerminal::with_events(vec![bytes(b"abcdef\x01\x0f\r")]);
        terminal.columns = 4;
        let mut editor = editor(terminal);
        assert_eq!(
            editor
                .read_line(Prompt::new(""), &mut NewLineMessage(after_new_line))
                .unwrap(),
            ReadlineResult::Line(b"abcdef".to_vec())
        );
        let output = &editor.terminal().out;
        output[..output.find("status").unwrap()]
            .matches("\r\n")
            .count()
    }

    assert!(message_rows(true) < message_rows(false));
}

#[test]
fn application_command_undo_without_history_uses_the_configured_bell() {
    struct Undo;
    impl Hooks for Undo {
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.undo();
        }
    }

    let mut editor = editor(MemoryTerminal::with_events(vec![bytes(b"\x0f\r")]));
    editor.load_inputrc_str("set bell-style audible").unwrap();
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut Undo).unwrap(),
        ReadlineResult::Line(Vec::new())
    );
    assert!(editor.terminal().out.contains('\x07'));
}

#[test]
fn blocking_command_input_runs_after_the_batch_and_before_the_terminal() {
    struct Inject;
    impl Hooks for Inject {
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.queue_input(b"injected");
            editor.queue_input(b"");
            editor.queue_input(b"\x01>\r"); // Move to the start, insert, and accept.
        }
    }

    let mut editor = editor(MemoryTerminal::with_events(vec![
        bytes(b"\x0ftail-"),
        bytes(b"terminal\r"),
        TerminalEvent::Eof,
    ]));
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut Inject).unwrap(),
        ReadlineResult::Line(b">tail-injected".to_vec())
    );
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut Inject).unwrap(),
        ReadlineResult::Line(b"terminal".to_vec())
    );
}

#[test]
fn blocking_cutoff_update_waits_for_requested_key_continuation() {
    struct Ask {
        received_key: Option<u8>,
    }
    impl Hooks for Ask {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(context.line, b"ab");
            editor.set_exact_byte_count_limit(NonZeroUsize::new(2).unwrap());
            editor.request_key();
            editor.insert_text(b"z");
        }

        fn on_command_key(
            &mut self,
            context: CommandContext<'_>,
            key: Option<u8>,
            _: &mut CommandEditor,
        ) {
            assert_eq!(context.line, b"ab");
            self.received_key = key;
        }
    }

    let mut editor = editor(MemoryTerminal::with_events(vec![bytes(b"ab\x0f!tail\r")]));
    let mut hooks = Ask { received_key: None };
    assert_eq!(
        editor
            .read_line_with_exact_byte_count(
                Prompt::new(""),
                NonZeroUsize::new(4).unwrap(),
                &mut hooks,
            )
            .unwrap(),
        ReadlineResult::Line(b"abz".to_vec())
    );
    assert_eq!(hooks.received_key, Some(b'!'));
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(b"tail".to_vec())
    );
}

#[test]
fn blocking_request_observes_current_context_and_keeps_the_batch_tail() {
    struct Ask;
    impl Hooks for Ask {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.argument, Some(2));
            assert_eq!(ctx.key, b"\x0f");
            editor.apply_edit(Edit {
                line: Some(b"ab".to_vec()),
                point: Some(1),
                mark: Some(Some(0)),
            });
            editor.request_key();
            editor.insert_text(b"!");
        }

        fn on_command_key(
            &mut self,
            ctx: CommandContext<'_>,
            key: Option<u8>,
            editor: &mut CommandEditor,
        ) {
            assert_eq!(ctx.command, "ask");
            assert_eq!(ctx.line, b"ab");
            assert_eq!(ctx.point, 1);
            assert_eq!(ctx.mark, Some(0));
            assert_eq!(ctx.keymap, KeyMapName::EmacsStandard);
            assert_eq!(ctx.argument, None);
            assert!(ctx.key.is_empty());
            assert_eq!(key, Some(0xe1));
            editor.insert_text(b"K");
        }
    }

    let mut editor = editor(MemoryTerminal::with_events(vec![
        bytes(b"\x1b2\x0f"),
        bytes(b"\xe1tail\rnext\r"),
        TerminalEvent::Eof,
    ]));
    editor.load_inputrc_str("set convert-meta on").unwrap();
    let mut hooks = Ask;
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(b"aK!tailb".to_vec())
    );
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(b"next".to_vec())
    );
}

#[test]
fn named_command_preserves_argument_and_reports_its_invocation_key() {
    #[derive(Default)]
    struct Probe {
        contexts: Vec<(Option<i32>, Vec<u8>)>,
    }

    impl Hooks for Probe {
        fn named_command_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
            vec![b"ask".to_vec()]
        }

        fn on_command(&mut self, ctx: CommandContext<'_>, _: &mut CommandEditor) {
            assert_eq!(ctx.command, "ask");
            self.contexts.push((ctx.argument, ctx.key.to_vec()));
        }
    }

    fn run(input: &[u8]) -> Vec<(Option<i32>, Vec<u8>)> {
        let config = Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        };
        let mut editor = Editor::new(
            config,
            MemoryTerminal::with_events(vec![bytes(input)]),
            History::new(),
        );
        let mut hooks = Probe::default();
        assert_eq!(
            editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
            ReadlineResult::Line(Vec::new())
        );
        hooks.contexts
    }

    assert_eq!(run(b"\x1bxask\r\r"), vec![(None, b"x".to_vec())]);
    assert_eq!(run(b"\x1b1\x1bxask\r\r"), vec![(Some(1), b"x".to_vec())]);
}

#[test]
fn command_can_enable_idle_ticks_until_its_extra_key_arrives() {
    use std::time::Duration;

    struct Ask;
    impl Hooks for Ask {
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(editor.set_event_hook_interval(Some(Duration::ZERO)), None);
            editor.request_key();
        }

        fn on_command_key(
            &mut self,
            _: CommandContext<'_>,
            _: Option<u8>,
            editor: &mut CommandEditor,
        ) {
            assert_eq!(editor.event_hook_interval(), Some(Duration::ZERO));
            assert_eq!(editor.set_event_hook_interval(None), Some(Duration::ZERO));
        }
    }

    let mut editor = host_editor();
    let mut read = editor.start_read_line(Prompt::new(""), &mut Ask).unwrap();
    assert_eq!(read.feed(bytes(b"\x0f"), &mut Ask).unwrap(), Poll::Pending);
    assert_eq!(read.next_timeout(), Some(Duration::ZERO));
    assert_eq!(read.feed(bytes(b"x"), &mut Ask).unwrap(), Poll::Pending);
    assert_eq!(read.next_timeout(), None);
}

#[test]
fn session_exposes_nested_requests_and_acceptance_discards_all_suspended_operations() {
    struct Chain;
    impl Hooks for Chain {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            match ctx.command {
                "ask" => {
                    editor.insert_text(b"A");
                }
                "inner" => {
                    assert!(ctx.key.is_empty());
                    assert_eq!(ctx.line, b"AB");
                    editor.insert_text(b"C");
                }
                _ => unreachable!(),
            }
            editor.request_key();
            editor.insert_text(b"discard");
        }

        fn on_command_key(
            &mut self,
            ctx: CommandContext<'_>,
            key: Option<u8>,
            editor: &mut CommandEditor,
        ) {
            match ctx.command {
                "ask" => {
                    assert_eq!(key, Some(0x03)); // Raw C-c is not an interrupt.
                    editor.insert_text(b"B");
                    editor.invoke_application_command("inner");
                }
                "inner" if key == Some(b'\r') => {
                    assert_eq!(ctx.line, b"ABC"); // Raw CR is not accept-line.
                    editor.insert_text(b"D");
                    editor.request_key();
                }
                "inner" => {
                    assert_eq!(key, Some(0));
                    assert_eq!(ctx.line, b"ABCD");
                    editor.accept_line();
                }
                _ => unreachable!(),
            }
            editor.insert_text(b"discard");
        }
    }

    let mut editor = host_editor();
    editor.set_sigint_policy(SigintPolicy::Continue);
    let mut hooks = Chain;
    let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(read.pending_command_key_request(), None);
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"A");
    assert_eq!(read.next_timeout(), None);
    for event in [
        TerminalEvent::Resize(TerminalSize {
            columns: 40,
            rows: 12,
        }),
        TerminalEvent::Timeout,
        TerminalEvent::Wakeup,
        bytes(b""),
    ] {
        assert_eq!(read.feed(event, &mut hooks).unwrap(), Poll::Pending);
        assert_eq!(read.pending_command_key_request(), Some("ask"));
    }
    #[cfg(unix)]
    {
        assert_eq!(
            read.feed(TerminalEvent::Signal(libc::SIGINT), &mut hooks)
                .unwrap(),
            Poll::Pending
        );
        assert_eq!(read.pending_command_key_request(), Some("ask"));
    }
    assert_eq!(
        read.feed(bytes(b"\x03"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.pending_command_key_request(), Some("inner"));
    assert_eq!(read.snapshot().unwrap().line, b"ABC");
    assert_eq!(
        read.feed(bytes(b"\r\0later\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"ABCD".to_vec()))
    );
    assert_eq!(read.pending_command_key_request(), None);
    drop(read);
    let mut next = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(
        next.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"later".to_vec()))
    );
}

struct AskOnce;
impl Hooks for AskOnce {
    fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
        editor.request_key();
        editor.insert_text(b"end");
    }

    fn on_command_key(
        &mut self,
        _: CommandContext<'_>,
        key: Option<u8>,
        editor: &mut CommandEditor,
    ) {
        assert_eq!(key, None);
        editor.insert_text(b"EOF-");
    }
}

#[test]
fn eof_answers_only_the_pending_request_in_both_drivers() {
    let mut blocking = editor(MemoryTerminal::with_events(vec![
        bytes(b"\x0f"),
        TerminalEvent::Eof,
        bytes(b"!\r"),
        TerminalEvent::Eof,
    ]));
    assert_eq!(
        blocking.read_line(Prompt::new(""), &mut AskOnce).unwrap(),
        ReadlineResult::Line(b"EOF-end!".to_vec())
    );

    let mut editor = host_editor();
    let mut read = editor
        .start_read_line(Prompt::new(""), &mut AskOnce)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut AskOnce).unwrap(),
        Poll::Pending
    );
    assert_eq!(
        read.feed(TerminalEvent::Eof, &mut AskOnce).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.pending_command_key_request(), None);
    assert_eq!(read.snapshot().unwrap().line, b"EOF-end");
    assert_eq!(
        read.feed(TerminalEvent::Eof, &mut AskOnce).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"EOF-end".to_vec()))
    );
}

#[test]
fn session_deadline_ends_the_request_without_consuming_the_supplied_event() {
    let mut editor = host_editor();
    let mut read = editor
        .start_read_line(Prompt::new(""), &mut AskOnce)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut AskOnce).unwrap(),
        Poll::Pending
    );
    read.set_deadline(Some(Instant::now())).unwrap();
    assert_eq!(
        read.feed(bytes(b"next\r"), &mut AskOnce).unwrap(),
        Poll::Ready(ReadlineResult::TimedOut)
    );
    assert_eq!(read.pending_command_key_request(), None);
    drop(read);
    let mut next = editor
        .start_read_line(Prompt::new(""), &mut AskOnce)
        .unwrap();
    assert_eq!(
        next.poll(&mut AskOnce).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"next".to_vec()))
    );
}

#[test]
fn deep_command_and_key_chain_is_iterative() {
    const COUNT: usize = 20_000;
    #[derive(Default)]
    struct Chain {
        keys: usize,
        unwound: usize,
    }
    impl Hooks for Chain {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            if ctx.command == "unwind" {
                assert_eq!(self.keys, COUNT);
                self.unwound += 1;
                return;
            }
            editor.request_key();
            editor.invoke_application_command("unwind");
        }

        fn on_command_key(
            &mut self,
            _: CommandContext<'_>,
            key: Option<u8>,
            editor: &mut CommandEditor,
        ) {
            assert_eq!(key, Some(b'x'));
            self.keys += 1;
            if self.keys < COUNT {
                editor.invoke_application_command("ask");
            } else {
                editor.insert_text(b"done");
            }
        }
    }

    let mut editor = host_editor();
    let mut hooks = Chain::default();
    let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
    let mut batch = vec![0x0f];
    batch.extend(std::iter::repeat_n(b'x', COUNT));
    batch.push(b'\r');
    assert_eq!(
        read.feed(TerminalEvent::Bytes(batch), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"done".to_vec()))
    );
    assert_eq!(hooks.unwound, COUNT);
}

#[derive(Default)]
struct MacroAsk(usize);
impl Hooks for MacroAsk {
    fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
        editor.request_key();
    }

    fn on_command_key(
        &mut self,
        _: CommandContext<'_>,
        key: Option<u8>,
        editor: &mut CommandEditor,
    ) {
        assert_eq!(key, Some(0xe1));
        self.0 += 1;
        if self.0 == 2 {
            editor.insert_text(b"accepted");
            editor.accept_line();
        }
    }
}

#[test]
fn keyboard_macro_records_the_raw_byte_and_replays_its_tail_before_physical_input() {
    let mut editor = host_editor();
    let mut hooks = MacroAsk::default();
    let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(
        read.feed(bytes(b"\x18(\x0f\xe1z\x18)\r"), &mut hooks)
            .unwrap(),
        Poll::Ready(ReadlineResult::Line(b"z".to_vec()))
    );
    drop(read);

    let mut replay = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(
        replay.feed(bytes(b"\x18e!\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"accepted".to_vec()))
    );
    drop(replay);
    let mut next = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(
        next.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"z!".to_vec()))
    );
}

#[test]
fn nested_inputrc_macros_leave_both_suffixes_when_a_requested_key_accepts() {
    let mut editor = host_editor();
    editor
        .load_inputrc_str(
            r#"
set convert-meta on
"\C-p": "\C-]outer"
"\C-]": "\C-o\341inner"
"#,
        )
        .unwrap();
    let mut hooks = MacroAsk(1);
    let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(
        read.feed(bytes(b"\x10physical\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"accepted".to_vec()))
    );
    drop(read);
    let mut next = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(
        next.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"innerouterphysical".to_vec()))
    );
}

#[test]
fn a_fallback_binding_can_request_the_raw_byte_buffered_during_key_lookup() {
    let mut editor = host_editor();
    editor
        .load_inputrc_str(
            r#"
set convert-meta on
"\C-o\eaB": end-of-line
"#,
        )
        .unwrap();
    let mut hooks = MacroAsk(1);
    let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(
        read.feed(bytes(b"\x0f\xe1"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.pending_command_key_request(), None); // Still a keymap prefix.
    assert_eq!(
        read.feed(bytes(b"x!\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"accepted".to_vec()))
    );
    drop(read);
    let mut next = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(
        next.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"x!".to_vec()))
    );
}

#[test]
fn application_command_bell_uses_audible_policy_in_order() {
    struct Bell;
    impl Hooks for Bell {
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.ring_bell();
            editor.message("feedback");
            editor.insert_text(b"x");
        }
    }

    let mut editor = editor(MemoryTerminal::with_events(vec![
        bytes(b"\x0f"),
        bytes(b"\r"),
    ]));
    editor.load_inputrc_str("set bell-style audible").unwrap();
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut Bell).unwrap(),
        ReadlineResult::Line(b"x".to_vec())
    );
    let output = &editor.terminal().out;
    let bell = output.find('\x07').unwrap();
    let message = output.find("feedback").unwrap();
    assert!(bell < message);
}

#[test]
fn application_command_bell_uses_visible_policy_in_sessions() {
    struct Bell;
    impl Hooks for Bell {
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.ring_bell();
            editor.insert_text(b"x");
        }
    }

    let mut terminal = MemoryTerminal::with_events(vec![]);
    terminal.reject_reads = true;
    let mut editor = editor(terminal);
    editor.load_inputrc_str("set bell-style visible").unwrap();
    let output = editor.terminal_mut().capture_output();
    let mut hooks = Bell;
    let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"x");
    assert!(output.lock().unwrap().contains("\x1b[?5h\x1b[?5l"));
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"x".to_vec()))
    );
}

#[test]
fn application_command_bell_propagates_terminal_write_errors() {
    struct Bell;
    impl Hooks for Bell {
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.ring_bell();
        }
    }

    let mut terminal = MemoryTerminal::with_events(vec![bytes(b"\x0f")]);
    terminal.fail_on_write = Some("\x07");
    let mut editor = editor(terminal);
    editor.load_inputrc_str("set bell-style audible").unwrap();
    assert!(editor.read_line(Prompt::new(""), &mut Bell).is_err());
}

fn completion_response(names: &[&str]) -> CompletionResponse {
    CompletionResponse {
        common_prefix: None,
        candidates: names
            .iter()
            .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
            .collect(),
        options: CompletionOptions::default(),
    }
}

struct ListCompletions {
    names: &'static [&'static str],
    custom_display: bool,
    cutoff: Option<NonZeroUsize>,
    types: Vec<CompletionType>,
    display_calls: usize,
}

impl Hooks for ListCompletions {
    fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
        assert_eq!(context.command, "ask");
        assert_eq!(context.line, b"a");
        assert_eq!(context.point, 1);
        assert_eq!(context.key, b"\x0f");
        if let Some(cutoff) = self.cutoff {
            editor.set_exact_byte_count_limit(cutoff);
        }
        editor.list_completions();
        editor.insert_text(b"!");
    }

    fn complete(
        &mut self,
        request: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        assert_eq!(request.context.line, b"a");
        assert_eq!(request.context.point, 1);
        assert_eq!(request.context.key, b"\x0f");
        self.types.push(request.context.completion_type);
        Some(completion_response(self.names))
    }

    fn display_completion_matches(
        &mut self,
        _context: CompletionDisplayContext<'_>,
        editor: &mut readline::HookEditor<'_>,
    ) -> Option<String> {
        self.display_calls += 1;
        self.custom_display.then(|| {
            assert_eq!(editor.snapshot().line, b"a");
            editor.insert_text(b"+");
            "custom completion list".to_owned()
        })
    }
}

#[test]
fn application_command_lists_default_candidates_before_later_operations() {
    for prompt in ["", "this prompt wraps at twenty columns> "] {
        let mut terminal = MemoryTerminal::with_events(vec![bytes(b"a\x0f\r")]);
        terminal.columns = 20;
        terminal.rows = 24;
        terminal.trace_cursor_ops = true;
        let mut editor = editor(terminal);
        editor
            .load_inputrc_str("set completion-query-items 1")
            .unwrap();
        let mut hooks = ListCompletions {
            names: &["alphanumeric", "application"],
            custom_display: false,
            cutoff: None,
            types: Vec::new(),
            display_calls: 0,
        };

        assert_eq!(
            editor.read_line(Prompt::new(prompt), &mut hooks).unwrap(),
            ReadlineResult::Line(b"a!".to_vec())
        );
        assert_eq!(hooks.types, [CompletionType::PossibleCompletions]);
        assert_eq!(hooks.display_calls, 1);
        let output = &editor.terminal().out;
        // No cursor-up or screen erase may intervene between the listing
        // and the redraw of the edited line on the next row.
        assert!(
            output.contains(&format!("\r\nalphanumeric\r\napplication\r\n{prompt}a!")),
            "{output:?}"
        );
        assert!(!output.contains("Display all"), "{output:?}");
    }
}

#[test]
fn application_command_uses_custom_completion_display_in_a_session() {
    let mut terminal = MemoryTerminal::with_events(vec![]);
    terminal.reject_reads = true;
    let mut editor = editor(terminal);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = ListCompletions {
        names: &["alpha", "apricot"],
        custom_display: true,
        cutoff: None,
        types: Vec::new(),
        display_calls: 0,
    };
    let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();

    assert_eq!(
        read.feed(bytes(b"a\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"a+!");
    assert_eq!(hooks.types, [CompletionType::PossibleCompletions]);
    assert_eq!(hooks.display_calls, 1);
    let output = output.lock().unwrap();
    assert!(output.contains("custom completion list"), "{output:?}");
    assert!(!output.contains("alpha"), "{output:?}");
    drop(output);
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"a+!".to_vec()))
    );
}

#[test]
fn lowered_cutoff_waits_for_paged_completion_operations() {
    let mut terminal = MemoryTerminal::with_events(vec![]);
    terminal.reject_reads = true;
    terminal.columns = 8;
    terminal.rows = 2;
    let mut editor = editor(terminal);
    editor.load_inputrc_str("set page-completions on").unwrap();
    let mut hooks = ListCompletions {
        names: &["alpha", "bravo", "charlie"],
        custom_display: false,
        cutoff: Some(NonZeroUsize::new(1).unwrap()),
        types: Vec::new(),
        display_calls: 0,
    };
    let mut read = editor
        .start_read_line_with_exact_byte_count(
            Prompt::new(""),
            NonZeroUsize::new(4).unwrap(),
            &mut hooks,
        )
        .unwrap();

    assert_eq!(
        read.feed(bytes(b"a\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"a");
    assert_eq!(read.feed(bytes(b" "), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"a");
    assert_eq!(
        read.feed(bytes(b" "), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"a!".to_vec()))
    );
}

#[test]
fn host_lowered_cutoff_waits_for_paged_completion_operations() {
    let mut terminal = MemoryTerminal::with_events(vec![]);
    terminal.reject_reads = true;
    terminal.columns = 8;
    terminal.rows = 2;
    let mut editor = editor(terminal);
    editor.load_inputrc_str("set page-completions on").unwrap();
    let mut hooks = ListCompletions {
        names: &["alpha", "bravo", "charlie"],
        custom_display: false,
        cutoff: None,
        types: Vec::new(),
        display_calls: 0,
    };
    let mut read = editor
        .start_read_line_with_exact_byte_count(
            Prompt::new(""),
            NonZeroUsize::new(4).unwrap(),
            &mut hooks,
        )
        .unwrap();

    assert_eq!(
        read.feed(bytes(b"a\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"a");
    read.set_exact_byte_count_limit(NonZeroUsize::new(1).unwrap())
        .unwrap();
    // The host lowered the cutoff while paged completion suspends the command;
    // acceptance must wait for the pager and the queued insert.
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"a");
    assert_eq!(read.feed(bytes(b" "), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"a");
    assert_eq!(
        read.feed(bytes(b" "), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"a!".to_vec()))
    );
}

#[test]
fn paged_application_completion_list_resumes_remaining_operations_afterward() {
    let mut terminal = MemoryTerminal::with_events(vec![]);
    terminal.reject_reads = true;
    terminal.columns = 8;
    terminal.rows = 2;
    let mut editor = editor(terminal);
    editor.load_inputrc_str("set page-completions on").unwrap();
    let output = editor.terminal_mut().capture_output();
    let mut hooks = ListCompletions {
        names: &["alpha", "bravo", "charlie"],
        custom_display: false,
        cutoff: None,
        types: Vec::new(),
        display_calls: 0,
    };
    let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();

    assert_eq!(
        read.feed(bytes(b"a\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"a");
    assert!(output.lock().unwrap().contains("--More--"));
    assert_eq!(read.feed(bytes(b" "), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"a");
    assert_eq!(read.feed(bytes(b" "), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"a!");
    let output = output.lock().unwrap();
    for name in ["alpha", "bravo", "charlie"] {
        assert!(output.contains(name), "missing {name:?} in {output:?}");
    }
    drop(output);
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"a!".to_vec()))
    );
}

#[test]
fn application_completion_listing_propagates_terminal_write_errors() {
    let mut terminal = MemoryTerminal::with_events(vec![bytes(b"a\x0f"), TerminalEvent::Eof]);
    terminal.fail_on_write_bytes = Some(b"alpha");
    let mut editor = editor(terminal);
    let mut hooks = ListCompletions {
        names: &["alpha"],
        custom_display: false,
        cutoff: None,
        types: Vec::new(),
        display_calls: 0,
    };

    let result = editor.read_line(Prompt::new(""), &mut hooks);
    assert!(
        matches!(
            &result,
            Err(readline::ReadlineError::Io(error))
                if error.kind() == std::io::ErrorKind::BrokenPipe
        ),
        "unexpected result: {result:?}"
    );
}

#[test]
fn host_edit_cancels_a_command_chain_paused_by_completion_paging() {
    let mut terminal = MemoryTerminal::with_events(vec![]);
    terminal.reject_reads = true;
    terminal.columns = 8;
    terminal.rows = 2;
    let mut editor = editor(terminal);
    editor.load_inputrc_str("set page-completions on").unwrap();
    let mut hooks = ListCompletions {
        names: &["alpha", "bravo", "charlie"],
        custom_display: false,
        cutoff: None,
        types: Vec::new(),
        display_calls: 0,
    };
    let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();

    assert_eq!(
        read.feed(bytes(b"a\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"a");
    read.apply_edit(Edit {
        line: Some(b"z".to_vec()),
        point: Some(1),
        mark: None,
    })
    .unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"z");
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"z".to_vec()))
    );
}

#[test]
fn in_hook_binding_and_variable_apply_before_next_dispatch() {
    use readline::KeySequence;

    struct Rebind;
    impl Hooks for Rebind {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            match ctx.command {
                "ask" => {
                    editor
                        .bind_api()
                        .bind_application_command(r#""\C-n""#, "second")
                        .unwrap();
                    let seq = KeySequence::parse(r#""\C-n""#).expect("valid test key sequence");
                    let binding = editor
                        .bind_api_for_keymap(&KeyMapName::EmacsStandard)
                        .unwrap()
                        .binding_for_key_sequence(&seq)
                        .cloned();
                    assert!(
                        matches!(
                            binding,
                            Some(readline::KeyBinding::ApplicationCommand(ref name))
                                if name == "second"
                        ),
                        "new binding must be visible synchronously: {binding:?}"
                    );
                    editor
                        .variables_mut()
                        .insert("bell-style".to_string(), "none".to_string());
                    assert_eq!(
                        editor.variables().get("bell-style").map(String::as_str),
                        Some("none")
                    );
                    editor
                        .load_inputrc_str("set show-all-if-ambiguous on")
                        .unwrap();
                    assert_eq!(
                        editor
                            .variables()
                            .get("show-all-if-ambiguous")
                            .map(String::as_str),
                        Some("on")
                    );
                    editor.select_keymap(&KeyMapName::EmacsStandard).unwrap();
                    editor.insert_text(b"first-");
                }
                "second" => {
                    assert_eq!(
                        editor.variables().get("bell-style").map(String::as_str),
                        Some("none"),
                        "variable set by the previous command must persist"
                    );
                    assert_eq!(
                        editor
                            .variables()
                            .get("show-all-if-ambiguous")
                            .map(String::as_str),
                        Some("on")
                    );
                    editor.insert_text(b"second");
                }
                name => panic!("unexpected command {name}"),
            }
        }
    }

    let mut editor = editor(MemoryTerminal::with_events(vec![bytes(b"\x0f\x0e\r")]));
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut Rebind).unwrap(),
        ReadlineResult::Line(b"first-second".to_vec())
    );
    assert_eq!(
        editor.variables().get("bell-style").map(String::as_str),
        Some("none")
    );
}

#[test]
fn in_hook_active_keymap_switch_uses_a_custom_map_for_the_next_key() {
    let terminal = MemoryTerminal::with_events(vec![bytes(b"\x0f"), bytes(b"a\r")]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    let map = editor.create_keymap("hook-map").unwrap();
    editor
        .bind_api_for_keymap(&map)
        .unwrap()
        .bind_application_command(r#""a""#, "selected")
        .unwrap();
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "switch")
        .unwrap();

    struct Switch;
    impl Hooks for Switch {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            match ctx.command {
                "switch" => editor
                    .select_keymap(&KeyMapName::Custom("hook-map".into()))
                    .unwrap(),
                "selected" => {
                    assert_eq!(ctx.keymap, KeyMapName::Custom("hook-map".into()));
                    editor.select_keymap(&KeyMapName::EmacsStandard).unwrap();
                    editor.insert_text(b"selected");
                }
                name => panic!("unexpected command {name}"),
            }
        }
    }

    assert_eq!(
        editor.read_line(Prompt::new(""), &mut Switch).unwrap(),
        ReadlineResult::Line(b"selected".to_vec())
    );
}

#[test]
fn in_hook_inputrc_file_uses_updated_application_name() {
    let directory = tempfile::tempdir().unwrap();
    let inputrc = directory.path().join("inputrc");
    std::fs::write(&inputrc, "$if in-read-name\nset bell-style none\n$endif\n").unwrap();

    let mut editor = Editor::new(
        Config {
            application_name: "before-read".to_string(),
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        },
        MemoryTerminal::with_events(vec![bytes(b"\x0f\r")]),
        History::new(),
    );
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "configure")
        .unwrap();

    struct Configure(std::path::PathBuf);
    impl Hooks for Configure {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "configure");
            editor.set_application_name("in-read-name");
            editor.load_inputrc_file(&self.0).unwrap();
            assert_eq!(editor.application_name(), "in-read-name");
        }
    }

    let mut hooks = Configure(inputrc);
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(Vec::new())
    );
    assert_eq!(
        editor.variables().get("bell-style").map(String::as_str),
        Some("none")
    );
}

#[test]
fn direct_in_hook_history_limit_change_preserves_active_history_entry() {
    let mut history = History::new();
    for entry in ["one", "two", "three", "four"] {
        history.push(entry);
    }
    history.reset_cursor();
    let mut editor = Editor::new(
        Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        },
        MemoryTerminal::with_events(vec![
            bytes(b"\x10"),
            bytes(b"\x10"),
            bytes(b"\x0f"),
            bytes(b"\r"),
        ]),
        history,
    );
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "configure")
        .unwrap();

    struct Configure;
    impl Hooks for Configure {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "configure");
            assert_eq!(ctx.line, b"three");
            editor
                .variables_mut()
                .insert("history-size".to_string(), "2".to_string());
        }
    }

    assert_eq!(
        editor.read_line(Prompt::new(""), &mut Configure).unwrap(),
        ReadlineResult::Line(b"three".to_vec())
    );
    assert_eq!(editor.history().len(), 2);
}

#[test]
fn bound_command_replaces_prompt_without_changing_edit_state() {
    struct ReplacePrompt {
        seen_line: Option<Vec<u8>>,
        seen_point: Option<usize>,
        seen_mark: Option<Option<usize>>,
        seen_undo_len: Option<usize>,
    }

    impl Hooks for ReplacePrompt {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(context.command, "replace-prompt");
            assert_eq!(context.line, b"abc");
            assert_eq!(context.point, 3);
            assert_eq!(context.mark, None);
            self.seen_line = Some(context.line.to_vec());
            self.seen_point = Some(context.point);
            self.seen_mark = Some(context.mark);
            self.seen_undo_len = Some(context.undo_list.len());
            // Narrow editor-owned prompt replacement: no mutable editor or
            // terminal access, no manual display manipulation.
            editor.set_prompt(Prompt::new("new> "));
        }
    }

    let terminal = MemoryTerminal::with_events(vec![bytes(b"abc\x0f"), bytes(b"d\r")]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "replace-prompt")
        .unwrap();
    let mut hooks = ReplacePrompt {
        seen_line: None,
        seen_point: None,
        seen_mark: None,
        seen_undo_len: None,
    };
    assert_eq!(
        editor.read_line(Prompt::new("old> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"abcd".to_vec())
    );
    assert_eq!(hooks.seen_line.as_deref(), Some(b"abc".as_slice()));
    assert_eq!(hooks.seen_point, Some(3));
    assert_eq!(hooks.seen_mark, Some(None));
    assert_eq!(hooks.seen_undo_len, Some(0));
    let output = &editor.terminal().out;
    assert!(
        output.contains("new> "),
        "replacement prompt was not redrawn: {output:?}"
    );
    assert!(
        output.contains("new> abc"),
        "replacement prompt did not keep the edit visible: {output:?}"
    );
}

#[test]
fn bound_command_replaces_shared_prefix_sgr_prompt_at_line_start_without_changing_edit_state() {
    struct ReplaceSharedPrefix {
        seen_line: Option<Vec<u8>>,
        seen_point: Option<usize>,
        seen_mark: Option<Option<usize>>,
        seen_undo_len: Option<usize>,
    }

    impl Hooks for ReplaceSharedPrefix {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(context.command, "replace-prompt");
            assert_eq!(context.line, b"abc");
            assert_eq!(context.point, 0);
            assert_eq!(context.mark, None);
            self.seen_line = Some(context.line.to_vec());
            self.seen_point = Some(context.point);
            self.seen_mark = Some(context.mark);
            self.seen_undo_len = Some(context.undo_list.len());
            // SGR-only zero visible width: zero prompt width plus point 0 is the
            // targeted setup (no separate cursor-geometry measurement). The
            // shared raw prefix `\x01\x1b[3` inside the SGR escape means the
            // full green sequence must be redrawn, not just the differing byte.
            editor.set_prompt(Prompt::new("\x01\x1b[32m\x02"));
        }
    }

    let terminal = MemoryTerminal::with_events(vec![bytes(b"abc\x01\x0f"), bytes(b"d\r")]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "replace-prompt")
        .unwrap();
    let mut hooks = ReplaceSharedPrefix {
        seen_line: None,
        seen_point: None,
        seen_mark: None,
        seen_undo_len: None,
    };
    // Record the redisplay and accepted line before asserting the contract.
    // Zero prompt width plus point 0 is the targeted setup.
    let red = Prompt::new("\x01\x1b[31m\x02");
    let outcome = editor.read_line(red, &mut hooks).unwrap();
    let output = editor.terminal().out.clone();
    assert_eq!(outcome, ReadlineResult::Line(b"dabc".to_vec()));
    assert_eq!(hooks.seen_line.as_deref(), Some(b"abc".as_slice()));
    assert_eq!(hooks.seen_point, Some(0));
    assert_eq!(hooks.seen_mark, Some(None));
    assert_eq!(hooks.seen_undo_len, Some(0));
    assert!(
        output.contains("\x1b[32m"),
        "shared-prefix replacement must redraw the full green SGR sequence: {output:?}"
    );
    assert!(
        output.contains("\x1b[32mabc"),
        "shared-prefix replacement must keep the edit visible at line start: {output:?}"
    );
}

#[test]
fn bound_command_replaces_shared_prefix_sgr_prompt_mid_line_without_changing_edit_state() {
    struct ReplaceSharedPrefixMidLine {
        seen_line: Option<Vec<u8>>,
        seen_point: Option<usize>,
        seen_mark: Option<Option<usize>>,
        seen_undo_len: Option<usize>,
    }

    impl Hooks for ReplaceSharedPrefixMidLine {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(context.command, "replace-prompt");
            assert_eq!(context.line, b"abc");
            assert_eq!(context.point, 2);
            assert_eq!(context.mark, None);
            self.seen_line = Some(context.line.to_vec());
            self.seen_point = Some(context.point);
            self.seen_mark = Some(context.mark);
            self.seen_undo_len = Some(context.undo_list.len());
            editor.set_prompt(Prompt::new("\x01\x1b[32m\x02"));
        }
    }

    let terminal = MemoryTerminal::with_events(vec![bytes(b"abc\x01\x06\x06\x0f"), bytes(b"X\r")]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "replace-prompt")
        .unwrap();
    let mut hooks = ReplaceSharedPrefixMidLine {
        seen_line: None,
        seen_point: None,
        seen_mark: None,
        seen_undo_len: None,
    };

    let red = Prompt::new("\x01\x1b[31m\x02");
    let outcome = editor.read_line(red, &mut hooks).unwrap();
    let output = editor.terminal().out.clone();
    assert_eq!(outcome, ReadlineResult::Line(b"abXc".to_vec()));
    assert_eq!(hooks.seen_line.as_deref(), Some(b"abc".as_slice()));
    assert_eq!(hooks.seen_point, Some(2));
    assert_eq!(hooks.seen_mark, Some(None));
    assert_eq!(hooks.seen_undo_len, Some(0));
    assert!(
        output.contains("\x1b[32m"),
        "shared-prefix mid-line replacement must redraw the full green SGR sequence: {output:?}"
    );
    assert!(
        output.contains("\x1b[32mabc"),
        "shared-prefix mid-line replacement must keep the edit visible: {output:?}"
    );
}

#[test]
fn bound_commands_save_and_restore_prompt_preserving_edit_state() {
    struct SaveRestore {
        saved: Option<SavedPrompt>,
        reference: Option<SavedPrompt>,
        save_line: Option<Vec<u8>>,
        save_point: Option<usize>,
        save_mark: Option<Option<usize>>,
        save_undo: Option<Vec<UndoRecord>>,
        restore_line: Option<Vec<u8>>,
        restore_point: Option<usize>,
        restore_mark: Option<Option<usize>>,
        restore_undo: Option<Vec<UndoRecord>>,
        verified_line: Option<Vec<u8>>,
        verified_point: Option<usize>,
        verified_mark: Option<Option<usize>>,
        verified_undo: Option<Vec<UndoRecord>>,
    }

    impl Hooks for SaveRestore {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            match ctx.command {
                "save-replace" => {
                    assert_eq!(ctx.line, b"abc");
                    assert_eq!(ctx.point, 3);
                    let first = editor.save_prompt();
                    editor.set_prompt(Prompt::new("new> "));
                    let second = editor.save_prompt();
                    assert_eq!(
                        first, second,
                        "a queued replacement must not retroactively change the snapshot"
                    );
                    self.save_line = Some(ctx.line.to_vec());
                    self.save_point = Some(ctx.point);
                    self.save_mark = Some(ctx.mark);
                    self.save_undo = Some(ctx.undo_list.to_vec());
                    self.reference = Some(first.clone());
                    self.saved = Some(first);
                }
                "restore-saved" => {
                    assert_eq!(ctx.line, b"abcd");
                    assert_eq!(ctx.point, 4);
                    self.restore_line = Some(ctx.line.to_vec());
                    self.restore_point = Some(ctx.point);
                    self.restore_mark = Some(ctx.mark);
                    self.restore_undo = Some(ctx.undo_list.to_vec());
                    assert_eq!(
                        self.save_mark, self.restore_mark,
                        "mark must survive continued editing before restore"
                    );
                    assert_eq!(
                        self.save_undo.as_ref().map(Vec::len),
                        self.restore_undo.as_ref().map(Vec::len),
                        "committed undo must survive continued editing before restore"
                    );
                    // The entry snapshot now sees the replacement prompt, not the saved one.
                    assert_ne!(
                        Some(editor.save_prompt()),
                        self.reference,
                        "key entry must snapshot the current replacement prompt"
                    );
                    let saved = self.saved.take().expect("missing saved prompt");
                    editor.restore_prompt(saved);
                    editor.invoke_application_command("verify-after-restore");
                }
                "verify-after-restore" => {
                    assert_eq!(ctx.line, b"abcd");
                    assert_eq!(ctx.point, 4);
                    self.verified_line = Some(ctx.line.to_vec());
                    self.verified_point = Some(ctx.point);
                    self.verified_mark = Some(ctx.mark);
                    self.verified_undo = Some(ctx.undo_list.to_vec());
                    assert_eq!(
                        self.restore_line, self.verified_line,
                        "restore must not change the line"
                    );
                    assert_eq!(
                        self.restore_point, self.verified_point,
                        "restore must not move point"
                    );
                    assert_eq!(
                        self.restore_mark, self.verified_mark,
                        "restore must not change the mark"
                    );
                    assert_eq!(
                        self.restore_undo, self.verified_undo,
                        "restore must not change undo records"
                    );
                    assert_eq!(
                        Some(editor.save_prompt()),
                        self.reference,
                        "nested entry must snapshot the restored prompt"
                    );
                }
                name => panic!("unexpected command {name}"),
            }
        }
    }

    let terminal =
        MemoryTerminal::with_events(vec![bytes(b"abc\x00\x0f"), bytes(b"d\x0e"), bytes(b"e\r")]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "save-replace")
        .unwrap();
    editor
        .bind_api()
        .bind_application_command(r#""\C-n""#, "restore-saved")
        .unwrap();
    let mut hooks = SaveRestore {
        saved: None,
        reference: None,
        save_line: None,
        save_point: None,
        save_mark: None,
        save_undo: None,
        restore_line: None,
        restore_point: None,
        restore_mark: None,
        restore_undo: None,
        verified_line: None,
        verified_point: None,
        verified_mark: None,
        verified_undo: None,
    };
    assert_eq!(
        editor.read_line(Prompt::new("old> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"abcde".to_vec())
    );
    assert_eq!(hooks.save_line.as_deref(), Some(b"abc".as_slice()));
    assert_eq!(hooks.save_point, Some(3));
    assert_eq!(hooks.save_mark, Some(Some(3)));
    assert_eq!(hooks.restore_line.as_deref(), Some(b"abcd".as_slice()));
    assert_eq!(hooks.restore_point, Some(4));
    assert_eq!(hooks.verified_line.as_deref(), Some(b"abcd".as_slice()));
    assert_eq!(hooks.verified_point, Some(4));
    assert_eq!(hooks.verified_mark, hooks.restore_mark);
    assert_eq!(hooks.verified_undo, hooks.restore_undo);
    assert!(
        hooks.saved.is_none(),
        "restore must consume the saved token"
    );
    let output = editor.terminal().out.as_bytes();
    let contains_bytes = |expected: &[u8]| {
        output
            .windows(expected.len())
            .any(|actual| actual == expected)
    };
    assert!(
        contains_bytes(b"new> abc"),
        "save stage must redraw the replacement prompt with line 616263: {output:?}"
    );
    assert!(
        contains_bytes(b"old> abcd"),
        "restore stage must redraw the saved prompt with line 61626364: {output:?}"
    );
    assert!(
        contains_bytes(b"old> abcde"),
        "continued input must edit the restored line: {output:?}"
    );
}

#[test]
fn command_key_continuation_snapshots_the_current_prompt() {
    struct KeyPrompt {
        saved: Option<SavedPrompt>,
        replacement: Option<SavedPrompt>,
        key_line: Option<Vec<u8>>,
    }

    impl Hooks for KeyPrompt {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "ask-key");
            assert_eq!(ctx.line, b"abc");
            self.saved = Some(editor.save_prompt());
            editor.set_prompt(Prompt::new("new> "));
            editor.request_key();
        }

        fn on_command_key(
            &mut self,
            ctx: CommandContext<'_>,
            key: Option<u8>,
            editor: &mut CommandEditor,
        ) {
            assert_eq!(ctx.command, "ask-key");
            assert_eq!(key, Some(b'q'));
            assert_eq!(ctx.line, b"abc");
            assert_eq!(ctx.point, 3);
            // The continuation entry sees the replacement queued before the key request.
            self.replacement = Some(editor.save_prompt());
            assert_ne!(self.replacement, self.saved);
            self.key_line = Some(ctx.line.to_vec());
            let saved = self.saved.take().expect("missing saved prompt");
            editor.restore_prompt(saved);
        }
    }

    let terminal = MemoryTerminal::with_events(vec![bytes(b"abc\x0f"), bytes(b"q\r")]);
    let mut editor = Editor::new(
        Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "ask-key")
        .unwrap();
    let mut hooks = KeyPrompt {
        saved: None,
        replacement: None,
        key_line: None,
    };
    assert_eq!(
        editor.read_line(Prompt::new("old> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"abc".to_vec())
    );
    assert_eq!(hooks.key_line.as_deref(), Some(b"abc".as_slice()));
    assert!(
        hooks.saved.is_none(),
        "restore must consume the saved token"
    );
    assert!(hooks.replacement.is_some());
    let output = &editor.terminal().out;
    assert!(
        output.contains("new> abc"),
        "continuation entry must see new> : {output:?}"
    );
    assert!(
        output.contains("old> abc"),
        "restore must redraw old> : {output:?}"
    );
}

#[test]
fn hook_completion_listing_resumes_before_trailing_input() {
    use readline::{EventEditor, StartupEditor};
    use std::time::Duration;

    enum Listing {
        Startup,
        PreInput,
        Custom,
        Idle,
    }
    impl Listing {
        fn list(editor: &mut StartupEditor<'_>) {
            editor.insert_text(b"go a end");
            editor.apply_edit(Edit {
                point: Some(4),
                ..Edit::default()
            });
            editor.list_completions();
            editor.insert_text(b"!");
        }
    }
    impl Hooks for Listing {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            if matches!(self, Self::Startup | Self::Custom) {
                Self::list(editor);
                if matches!(self, Self::Startup) {
                    editor.set_exact_byte_count_limit(NonZeroUsize::new(8).unwrap());
                    editor.queue_input(b"ytail\r");
                }
            }
        }
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            match self {
                Self::Startup => assert_eq!(editor.snapshot().line, b"go a! end"),
                Self::Custom => assert_eq!(editor.snapshot().line, b"go a+! end"),
                Self::PreInput => Self::list(editor),
                Self::Idle => (),
            }
        }
        fn event_hook_interval(&self) -> Option<Duration> {
            matches!(self, Self::Idle).then_some(Duration::from_nanos(1))
        }
        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            if editor.snapshot().line.is_empty() {
                Self::list(editor);
                editor.accept_line();
            } else {
                editor.list_completions(); // Must not replace the pending dialog.
            }
        }
        fn complete(
            &mut self,
            request: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            let c = request.context;
            assert_eq!(c.line, b"go a end");
            assert_eq!(c.point, 4);
            assert_eq!(c.word, b"a");
            assert_eq!(c.word_start..c.word_end, 3..4);
            assert_eq!(c.completion_type, CompletionType::PossibleCompletions);
            assert!(c.key.is_empty());
            Some(completion_response(&["amber", "azure"]))
        }
        fn select_completion_candidate(
            &mut self,
            _: readline::CompletionPickerContext<'_>,
            _editor: &mut readline::HookEditor<'_>,
        ) -> Option<usize> {
            panic!("listing must not pick a candidate")
        }
        fn display_completion_matches(
            &mut self,
            c: CompletionDisplayContext<'_>,
            editor: &mut readline::HookEditor<'_>,
        ) -> Option<String> {
            assert_eq!(c.candidates.len(), 2);
            assert_eq!(c.longest_match_width, 5);
            matches!(self, Self::Custom).then(|| {
                assert_eq!(editor.snapshot().point, 4);
                editor.insert_text(b"+");
                editor.queue_input(b"?\r");
                "custom list".into()
            })
        }
    }

    for mut hook in [
        Listing::Startup,
        Listing::PreInput,
        Listing::Custom,
        Listing::Idle,
    ] {
        let mut terminal = MemoryTerminal::with_events(vec![]);
        terminal.reject_reads = true;
        if matches!(hook, Listing::Idle) {
            terminal.columns = 10;
            terminal.rows = 2;
        }
        let mut editor = editor(terminal);
        editor
            .load_inputrc_str("set completion-query-items 1\nset page-completions on")
            .unwrap();
        let mut read = editor
            .start_read_line(Prompt::new("> "), &mut hook)
            .unwrap();
        let result = match hook {
            Listing::Startup => {
                assert_eq!(read.snapshot().unwrap().line, b"go a end");
                read.poll(&mut hook)
            }
            Listing::PreInput => read.feed(bytes(b"n?\r"), &mut hook),
            Listing::Custom => read.poll(&mut hook),
            Listing::Idle => {
                std::thread::sleep(read.next_timeout().unwrap());
                assert_eq!(read.poll(&mut hook).unwrap(), Poll::Pending);
                assert_eq!(read.feed(bytes(b"y"), &mut hook).unwrap(), Poll::Pending);
                assert_eq!(read.snapshot().unwrap().line, b"go a end");
                std::thread::sleep(read.next_timeout().unwrap());
                assert_eq!(read.poll(&mut hook).unwrap(), Poll::Pending);
                read.feed(bytes(b"qtail\r"), &mut hook)
            }
        }
        .unwrap();
        let expected: &[u8] = if matches!(hook, Listing::PreInput) {
            b"go a!? end"
        } else if matches!(hook, Listing::Custom) {
            b"go a+!? end"
        } else {
            b"go a! end"
        };
        assert_eq!(result, Poll::Ready(ReadlineResult::Line(expected.to_vec())));
        drop(read);
        let out = &editor.terminal().out;
        assert_eq!(
            out.matches("Display all").count(),
            usize::from(!matches!(hook, Listing::Custom)),
            "{out:?}"
        );
        match hook {
            Listing::Startup => assert!(out.find("azure").unwrap() < out.find("> ").unwrap()),
            Listing::Custom => assert!(out.find("custom list").unwrap() < out.find("> ").unwrap()),
            Listing::PreInput => assert!(!out.contains("amber")),
            Listing::Idle => assert!(out.contains("--More--")),
        }
        if matches!(hook, Listing::Startup | Listing::Idle) {
            assert_eq!(
                editor.read_line(Prompt::new(""), &mut ()).unwrap(),
                ReadlineResult::Line(b"tail".to_vec())
            );
        }
    }
}

#[test]
fn canceling_pre_prompt_listing_keeps_pre_input_due() {
    use readline::{EventEditor, StartupEditor};
    use std::time::Duration;

    struct Startup {
        idle: bool,
        called: bool,
    }
    impl Hooks for Startup {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.list_completions();
            editor.insert_text(b"discard");
        }
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(completion_response(&["amber", "azure"]))
        }
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            assert!(!self.called);
            self.called = true;
            assert_eq!(editor.snapshot().line, b"ab");
            if !self.idle {
                editor.list_completions();
            }
            editor.insert_text(b"!");
        }
        fn event_hook_interval(&self) -> Option<Duration> {
            self.idle.then_some(Duration::from_nanos(1))
        }
        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            assert_eq!(editor.snapshot().line, b"ab!");
            editor.insert_text(b"?");
        }
    }

    for idle in [false, true] {
        let mut hook = Startup {
            idle,
            called: false,
        };
        let mut editor = editor(MemoryTerminal::with_events(vec![]));
        editor
            .load_inputrc_str("set completion-query-items 1")
            .unwrap();
        let mut read = editor
            .start_read_line(Prompt::new("> "), &mut hook)
            .unwrap();
        for line in [b"a".as_slice(), b"ab"] {
            read.apply_edit(Edit {
                line: Some(line.to_vec()),
                point: Some(line.len()),
                ..Edit::default()
            })
            .unwrap();
        }
        assert!(!hook.called);
        assert_eq!(read.next_timeout(), Some(Duration::ZERO));
        if idle {
            std::thread::sleep(Duration::from_nanos(1));
            assert_eq!(read.poll(&mut hook).unwrap(), Poll::Pending);
            assert_eq!(
                read.feed(bytes(b"x\r"), &mut hook).unwrap(),
                Poll::Ready(ReadlineResult::Line(b"ab!?x".to_vec()))
            );
        } else {
            read.set_exact_byte_count_limit(NonZeroUsize::new(2).unwrap())
                .unwrap();
            assert_eq!(
                read.feed(bytes(b"ntail\r"), &mut hook).unwrap(),
                Poll::Ready(ReadlineResult::Line(b"ab!".to_vec()))
            );
            drop(read);
            assert_eq!(
                editor.read_line(Prompt::new(""), &mut ()).unwrap(),
                ReadlineResult::Line(b"tail".to_vec())
            );
        }
        assert!(hook.called);
    }
}

#[test]
fn idle_accept_waits_for_pending_listings_and_their_continuations() {
    use readline::{EventEditor, StartupEditor};
    use std::time::Duration;

    #[derive(Debug)]
    enum Listing {
        Startup,
        Idle,
        Ordinary,
        Command,
        Canceled,
    }
    impl Hooks for Listing {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            if matches!(self, Self::Startup | Self::Canceled) {
                editor.insert_text(b"a");
                editor.list_completions();
                editor.insert_text(b"b");
            }
        }
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            if matches!(self, Self::Startup) {
                editor.list_completions();
                editor.insert_text(b"c");
            }
        }
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.list_completions();
            editor.insert_text(b"b");
        }
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            Some(completion_response(&["abc", "abd"]))
        }
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_nanos(1))
        }
        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            if matches!(self, Self::Idle) && editor.snapshot().line.is_empty() {
                editor.insert_text(b"a");
                editor.list_completions();
                editor.insert_text(b"b");
            } else {
                editor.accept_line();
            }
        }
    }
    for (mut hook, opening, ticks, answer, expected) in [
        (Listing::Startup, "", 1, "nntail\r", "abc"),
        (Listing::Idle, "", 2, "ntail\r", "ab"),
        (Listing::Ordinary, "a?", 1, "ntail\r", "a"),
        (Listing::Command, "a\x0f", 1, "qtail\r", "ab"),
        (Listing::Canceled, "", 1, "n\rtail\r", "an"),
    ] {
        let mut terminal = MemoryTerminal::with_events(vec![]);
        terminal.columns = 8;
        terminal.rows = 2;
        let mut editor = editor(terminal);
        editor
            .load_inputrc_str("\"?\": possible-completions\nset completion-query-items 1\nset page-completions on")
            .unwrap();
        let mut read = editor.start_read_line(Prompt::new(""), &mut hook).unwrap();
        if !opening.is_empty() {
            assert_eq!(
                read.feed(bytes(opening.as_bytes()), &mut hook).unwrap(),
                Poll::Pending
            );
        }
        for _ in 0..ticks {
            std::thread::sleep(read.next_timeout().unwrap());
            assert_eq!(read.poll(&mut hook).unwrap(), Poll::Pending, "{hook:?}");
        }
        if matches!(hook, Listing::Canceled) {
            read.apply_edit(Edit {
                point: Some(1),
                ..Edit::default()
            })
            .unwrap();
        }
        assert_eq!(
            read.feed(bytes(answer.as_bytes()), &mut hook).unwrap(),
            Poll::Ready(ReadlineResult::Line(expected.into())),
            "{hook:?}"
        );
        drop(read);
        assert_eq!(
            editor.read_line(Prompt::new(""), &mut ()).unwrap(),
            ReadlineResult::Line(b"tail".to_vec())
        );
    }
}

#[test]
fn blocking_char_cutoff_update_waits_for_requested_key_continuation() {
    struct Ask {
        received_key: Option<u8>,
    }
    impl Hooks for Ask {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(context.line, b"ab");
            editor.set_exact_char_count_limit(NonZeroUsize::new(2).unwrap());
            editor.request_key();
            editor.insert_text(b"z");
        }

        fn on_command_key(
            &mut self,
            context: CommandContext<'_>,
            key: Option<u8>,
            _: &mut CommandEditor,
        ) {
            assert_eq!(context.line, b"ab");
            self.received_key = key;
        }
    }

    let mut editor = editor(MemoryTerminal::with_events(vec![bytes(b"ab\x0f!tail\r")]));
    let mut hooks = Ask { received_key: None };
    assert_eq!(
        editor
            .read_line_with_char_count(Prompt::new(""), NonZeroUsize::new(4).unwrap(), &mut hooks,)
            .unwrap(),
        ReadlineResult::Line(b"abz".to_vec())
    );
    assert_eq!(hooks.received_key, Some(b'!'));
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(b"tail".to_vec())
    );
}

#[test]
fn application_command_insert_text_returns_queued_byte_count() {
    struct InsertReturns {
        nonempty: Option<usize>,
        empty: Option<usize>,
    }

    impl Hooks for InsertReturns {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "ask");
            self.nonempty = Some(editor.insert_text(b"QQ"));
            self.empty = Some(editor.insert_text(b""));
        }
    }

    let mut editor = editor(MemoryTerminal::with_events(vec![bytes(b"\x0f\r")]));
    let mut hooks = InsertReturns {
        nonempty: None,
        empty: None,
    };
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut hooks).unwrap(),
        ReadlineResult::Line(b"QQ".to_vec())
    );
    assert_eq!(hooks.nonempty, Some(2));
    assert_eq!(hooks.empty, Some(0));
}
