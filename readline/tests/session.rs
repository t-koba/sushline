mod common;
#[allow(dead_code)]
#[path = "oracle/screen.rs"]
mod screen;

use common::MemoryTerminal;
use readline::{
    CommandContext, CommandEditor, CompletionCandidate, CompletionDisplayContext,
    CompletionRequest, CompletionResponse, Config, Edit, EditingMode, Editor, EventEditor,
    HighlightSpan, History, HookAccess, HookEditor, Hooks, InputrcPath, KeyMapName, LineHint,
    Prompt, ReadLimit, ReadLineCompletionPrompt, ReadLineRuntimeFlags, ReadLineSearchMode,
    ReadLineSnapshot, ReadOptions, ReadlineError, ReadlineResult, SavedPrompt, SavedReadLineState,
    SigintPolicy, StartupEditor, TerminalEvent, TimeoutEvent, UndoRecord,
};
use std::cell::Cell;
use std::io;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant};

fn editor(rows: u16) -> Editor<MemoryTerminal> {
    editor_with_mode(rows, EditingMode::Emacs)
}

fn editor_with_mode(rows: u16, editing_mode: EditingMode) -> Editor<MemoryTerminal> {
    editor_with_config(
        rows,
        Config {
            editing_mode,
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        },
    )
}

fn pin_terminal_defaults(editor: &mut Editor<MemoryTerminal>) {
    // Session tests assert raw output chunks, so TERM-sensitive defaults must
    // not leak through the Disabled-inputrc fixture: xterm terminfo enables
    // both bracketed paste (\x1b[?2004h/l framing) and the active region
    // (standout wrapping the selection), while dumb enables neither. Tests
    // that need either behavior opt back in with an explicit inputrc setting.
    editor
        .variables_mut()
        .insert("enable-bracketed-paste".into(), "off".into());
    editor
        .variables_mut()
        .insert("enable-active-region".into(), "off".into());
}

fn editor_with_config(rows: u16, config: Config) -> Editor<MemoryTerminal> {
    let mut terminal = MemoryTerminal::with_events(Vec::new());
    terminal.reject_reads = true;
    terminal.rows = rows;
    let mut editor = Editor::new(config, terminal, History::new());
    pin_terminal_defaults(&mut editor);
    editor
}

fn editor_with_utf8_byte_io(rows: u16) -> Editor<MemoryTerminal> {
    let mut terminal = MemoryTerminal::with_events(Vec::new()).with_utf8_byte_io();
    terminal.reject_reads = true;
    terminal.rows = rows;
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    pin_terminal_defaults(&mut editor);
    editor
}

fn bytes(input: &[u8]) -> TerminalEvent {
    TerminalEvent::Bytes(input.to_vec())
}

fn assert_clean_row_before_prompt(output: &str, rendered: &str, next_prompt: &str) {
    let rendered_end = output.find(rendered).expect("rendered display") + rendered.len();
    let next_prompt = rendered_end
        + output[rendered_end..]
            .find(next_prompt)
            .expect("next prompt");
    assert!(
        output[rendered_end..next_prompt].contains("\r\n"),
        "rendered display was not finalized before the next prompt: {output:?}"
    );
}

fn assert_restore_cleared_current_frame(output: &str) {
    let clear = output
        .find("\x1b[J")
        .unwrap_or_else(|| panic!("clear current display frame: {output:?}"));
    assert!(
        output[..clear].ends_with('A'),
        "restore did not move up to the current frame before clearing: {output:?}"
    );
    assert!(
        output[clear + "\x1b[J".len()..].contains("> "),
        "restore did not redraw the saved prompt after clearing: {output:?}"
    );
}

#[test]
fn active_session_configuration_updates_bindings_and_variables() {
    let mut editor = editor(24);
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    read.with_configuration(|configuration| {
        configuration
            .bind_api()
            .apply_line(r#""\C-a": end-of-line"#)
            .unwrap();
        configuration
            .variables_mut()
            .insert("completion-ignore-case".into(), "on".into());
    })
    .unwrap();

    assert_eq!(
        read.feed(bytes(b"ab\x01c\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"abc".to_vec()))
    );
    drop(read);
    assert_eq!(
        editor
            .variables()
            .get("completion-ignore-case")
            .map(String::as_str),
        Some("on")
    );
}

#[test]
fn redisplay_callback_tracks_host_resize_events() {
    use readline::{RedisplayFrame, TerminalSize};

    let mut editor = editor(24);
    editor.terminal_mut().columns = 80;
    let sizes = Arc::new(Mutex::new(Vec::new()));
    let seen = sizes.clone();
    editor.set_redisplay_callback(move |ctx, _| {
        seen.lock().unwrap().push(ctx.terminal_size);
        Ok(RedisplayFrame::single_line())
    });

    let mut session = editor.start_read_line(Prompt::new(""), &mut ()).unwrap();
    for (columns, rows) in [(40, 12), (100, 30)] {
        let size = TerminalSize { columns, rows };
        assert!(
            session
                .feed(TerminalEvent::Resize(size), &mut ())
                .unwrap()
                .is_pending()
        );
        assert_eq!(sizes.lock().unwrap().last(), Some(&size));
    }
}

#[test]
fn host_driven_read_applies_initial_column_once() {
    use readline::{RedisplayFrame, RedisplayIo};

    let mut editor = editor(24);
    editor.terminal_mut().columns = 80;
    let columns = Arc::new(Mutex::new(Vec::new()));
    let seen = columns.clone();
    editor.set_initial_column(4);
    editor.set_redisplay_callback(move |ctx, mut io: RedisplayIo<'_>| {
        seen.lock().unwrap().push(ctx.start_column);
        io.move_to_column(ctx.start_column as u16)?;
        io.write("> ")?;
        Ok(RedisplayFrame::single_line())
    });

    let mut first_read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        first_read.feed(bytes(b"\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
    drop(first_read);
    assert_eq!(columns.lock().unwrap().first(), Some(&4));
    assert!(editor.terminal().moved_columns.contains(&4));

    columns.lock().unwrap().clear();
    let mut second_read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        second_read.feed(bytes(b"\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
    drop(second_read);
    assert_eq!(columns.lock().unwrap().first(), Some(&0));
    assert!(editor.terminal().moved_columns.contains(&0));
}

#[test]
fn active_session_history_limit_change_preserves_the_current_entry() {
    let mut editor = editor(24);
    for entry in ["one", "two", "three", "four"] {
        editor.history_mut().push(entry);
    }
    editor.history_mut().reset_cursor();
    let mut read = editor.start_read_line(Prompt::new(""), &mut ()).unwrap();

    assert_eq!(read.feed(bytes(b"\x10"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.feed(bytes(b"\x10"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"three");
    read.with_configuration(|configuration| {
        configuration
            .variables_mut()
            .insert("history-size".into(), "2".into());
    })
    .unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"three");
    assert_eq!(
        read.feed(bytes(b"\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"three".to_vec()))
    );
    drop(read);
    assert_eq!(editor.history().len(), 2);
}

#[test]
fn screen_size_override_and_terminal_resize_update_active_read_geometry() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 8;
    editor.set_screen_size(readline::TerminalSize {
        columns: 4,
        rows: 4,
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"abcdef"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"abcdef");
    let initial_output = output.lock().unwrap().clone();
    assert!(initial_output.contains("\r\n"));

    let before_widening = initial_output.len();
    assert_eq!(
        read.set_screen_size(readline::TerminalSize {
            columns: 20,
            rows: 12,
        })
        .unwrap(),
        readline::TerminalSize {
            columns: 20,
            rows: 12,
        }
    );
    let widened_output = output.lock().unwrap().clone();
    let after_widening = widened_output.len();
    assert!(after_widening > before_widening);
    assert!(!widened_output[before_widening..].contains("\r\n"));

    assert_eq!(
        read.resize_terminal().unwrap(),
        readline::TerminalSize {
            columns: 8,
            rows: 24,
        }
    );
    let resized_output = output.lock().unwrap().clone();
    assert!(resized_output.len() > after_widening);
    assert!(resized_output[after_widening..].contains("\r\n"));
    assert_eq!(read.snapshot().unwrap().line, b"abcdef");
    drop(read);
    assert_eq!(
        editor.resize_terminal(),
        readline::TerminalSize {
            columns: 8,
            rows: 24,
        }
    );
}

#[test]
fn pre_prompt_set_screen_size_then_prompt_emits_only_final_prompt() {
    struct ResizePrompt;
    impl Hooks for ResizePrompt {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.set_screen_size(readline::TerminalSize {
                columns: 10,
                rows: 10,
            });
            editor.set_prompt(Prompt::new("new> "));
        }
    }

    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = ResizePrompt;
    let mut read = editor
        .start_read_line(Prompt::new("old> "), &mut hooks)
        .unwrap();
    let rendered = output.lock().unwrap().clone();
    assert_eq!(
        rendered, "new> ",
        "pre-prompt resize painted the pre-hook prompt early: {rendered:?}"
    );
    assert_eq!(read.snapshot().unwrap().line, b"");
    // `new> abcde` is 10 cells: one flat row at 80 columns, but exactly at
    // the staged 10-column margin, so typing proves the staged size governs
    // the read without any extra repaint.
    assert_eq!(
        read.feed(bytes(b"abcde"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let typed = output.lock().unwrap().clone();
    assert_eq!(
        &typed[rendered.len()..],
        "new> abcde\r\n",
        "typed line did not wrap at the staged width: {typed:?}"
    );
    assert_eq!(read.snapshot().unwrap().line, b"abcde");
    drop(read);
}

#[test]
fn command_set_screen_size_resizes_the_active_read() {
    struct Resize {
        before: Cell<Option<(u16, u16)>>,
        after: Cell<Option<(u16, u16)>>,
    }

    impl Hooks for Resize {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "resize");
            let before = editor.screen_size();
            self.before.set(Some((before.columns, before.rows)));
            editor.set_screen_size(readline::TerminalSize {
                columns: 17,
                rows: 9,
            });
            let after = editor.screen_size();
            self.after.set(Some((after.columns, after.rows)));
            editor.force_display_update();
        }
    }

    let mut editor = editor(24);
    editor
        .bind_api()
        .bind_application_command(r#""\C-g""#, "resize")
        .unwrap();
    let output = editor.terminal_mut().capture_output();
    let mut hooks = Resize {
        before: Cell::new(None),
        after: Cell::new(None),
    };
    let mut read = editor
        .start_read_line(Prompt::new("s> "), &mut hooks)
        .unwrap();
    // `s> abcdefghijklmn` is 17 cells: one flat row at 80 columns.
    assert_eq!(
        read.feed(bytes(b"abcdefghijklmn"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let before_resize = output.lock().unwrap().clone();
    assert!(!before_resize.contains("\r\n"));
    assert_eq!(
        read.feed(bytes(b"\x07"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(hooks.before.get(), Some((80, 24)));
    assert_eq!(hooks.after.get(), Some((17, 9)));
    // The forced repaint after the resize re-emits prompt and draft, and the
    // same 17 cells now end exactly at the 17-column margin, so the renderer
    // emits its wrap sequence where the 80-column render emitted nothing.
    let after_command = output.lock().unwrap().clone();
    let resized = &after_command[before_resize.len()..];
    assert!(
        resized.contains("s> abcdefghijklmn"),
        "forced repaint after the resize did not re-emit prompt and draft: {resized:?}"
    );
    assert!(
        resized.contains("\r\n"),
        "repaint did not use the new width: {resized:?}"
    );
    assert_eq!(read.snapshot().unwrap().line, b"abcdefghijklmn");
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"abcdefghijklmn".to_vec()))
    );
}

#[test]
fn command_set_screen_size_alone_skips_the_extra_repaint() {
    struct ResizeCommand {
        resize: bool,
        force: bool,
        before: Cell<Option<(u16, u16)>>,
        after: Cell<Option<(u16, u16)>>,
    }

    impl Hooks for ResizeCommand {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor<'_>) {
            assert_eq!(context.command, "resize");
            let before = editor.screen_size();
            self.before.set(Some((before.columns, before.rows)));
            if self.resize {
                editor.set_screen_size(readline::TerminalSize {
                    columns: 17,
                    rows: 9,
                });
            }
            if self.force {
                editor.force_display_update();
            }
            // The staged size reads back immediately within the same hook.
            let after = editor.screen_size();
            self.after.set(Some((after.columns, after.rows)));
        }
    }

    // `s> abcdefghijklmn` is 17 cells: one flat row at 80 columns, but
    // exactly at the staged 17-column margin, so the first render at the new
    // geometry emits its wrap sequence where the 80-column render emits none.
    for (resize, force, expected_after, expected_delta) in [
        (false, false, (80, 24), "s> abcdefghijklmn"),
        (true, false, (17, 9), "s> abcdefghijklmn\r\n"),
        (
            true,
            true,
            (17, 9),
            "s> abcdefghijklmn\r\ns> abcdefghijklmn\r\n",
        ),
    ] {
        let mut editor = editor(24);
        editor
            .bind_api()
            .bind_application_command("\"\\C-g\"", "resize")
            .unwrap();
        let output = editor.terminal_mut().capture_output();
        let mut hooks = ResizeCommand {
            resize,
            force,
            before: Cell::new(None),
            after: Cell::new(None),
        };
        let mut read = editor
            .start_read_line(Prompt::new("s> "), &mut hooks)
            .unwrap();
        assert_eq!(
            read.feed(bytes(b"abcdefghijklmn"), &mut hooks).unwrap(),
            Poll::Pending
        );
        let before_resize = output.lock().unwrap().clone();
        assert!(!before_resize.contains("\r\n"));
        assert_eq!(
            read.feed(bytes(b"\x07"), &mut hooks).unwrap(),
            Poll::Pending
        );
        assert_eq!(hooks.before.get(), Some((80, 24)));
        assert_eq!(hooks.after.get(), Some(expected_after));
        // A resize alone repaints only through the normal post-command
        // redisplay at the new geometry: one copy of the rewrapped line,
        // exactly like the no-op command's single flat render. Only an
        // explicit forced update draws a second time.
        let after_command = output.lock().unwrap().clone();
        assert_eq!(
            after_command[before_resize.len()..],
            *expected_delta,
            "resize={resize} force={force}"
        );
        assert_eq!(read.snapshot().unwrap().line, b"abcdefghijklmn");
        assert_eq!(
            read.feed(bytes(b"\r"), &mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(b"abcdefghijklmn".to_vec()))
        );
        drop(read);
        if resize && !force {
            // The staged size outlives the read: a later read still wraps at
            // 17 columns even though the backend still reports 80x24.
            let output = editor.terminal_mut().capture_output();
            let mut hooks = ResizeCommand {
                resize: false,
                force: false,
                before: Cell::new(None),
                after: Cell::new(None),
            };
            let mut read = editor
                .start_read_line(Prompt::new("s> "), &mut hooks)
                .unwrap();
            assert_eq!(
                read.feed(bytes(b"abcdefghijklmn"), &mut hooks).unwrap(),
                Poll::Pending
            );
            assert!(output.lock().unwrap().contains("\r\n"));
            drop(read);
        }
    }
}

#[test]
fn pre_input_set_message_with_screen_size_keeps_single_message_prompt() {
    struct ResizeMessage {
        message_first: bool,
        before: Cell<Option<(u16, u16)>>,
        after: Cell<Option<(u16, u16)>>,
    }

    impl Hooks for ResizeMessage {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            let before = editor.screen_size();
            self.before.set(Some((before.columns, before.rows)));
            if self.message_first {
                editor.set_message("message");
                editor.set_screen_size(readline::TerminalSize {
                    columns: 17,
                    rows: 9,
                });
            } else {
                editor.set_screen_size(readline::TerminalSize {
                    columns: 17,
                    rows: 9,
                });
                editor.set_message("message");
            }
            let after = editor.screen_size();
            self.after.set(Some((after.columns, after.rows)));
        }
    }

    for message_first in [true, false] {
        let mut editor = editor(24);
        let output = editor.terminal_mut().capture_output();
        let mut hooks = ResizeMessage {
            message_first,
            before: Cell::new(None),
            after: Cell::new(None),
        };
        let mut read = editor
            .start_read_line(Prompt::new("s> "), &mut hooks)
            .unwrap();
        assert_eq!(hooks.before.get(), Some((80, 24)));
        assert_eq!(hooks.after.get(), Some((17, 9)));
        // Either order leaves the queued message for the normal end-of-hook
        // replay: one prompt plus the message, with no extra repaint and no
        // swallowed message.
        assert_eq!(
            output.lock().unwrap().clone(),
            "s> message",
            "message_first={message_first}"
        );
        assert_eq!(read.snapshot().unwrap().line, b"");
        assert_eq!(
            read.feed(bytes(b"\r"), &mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(Vec::new()))
        );
    }
}

#[test]
fn event_hook_set_screen_size_alone_emits_nothing_until_typing() {
    struct IdleResize {
        before: Cell<Option<(u16, u16)>>,
        after: Cell<Option<(u16, u16)>>,
    }

    impl Hooks for IdleResize {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            let before = editor.screen_size();
            self.before.set(Some((before.columns, before.rows)));
            editor.set_screen_size(readline::TerminalSize {
                columns: 17,
                rows: 9,
            });
            let after = editor.screen_size();
            self.after.set(Some((after.columns, after.rows)));
        }
    }

    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = IdleResize {
        before: Cell::new(None),
        after: Cell::new(None),
    };
    let mut read = editor
        .start_read_line(Prompt::new("s> "), &mut hooks)
        .unwrap();
    assert_eq!(read.feed(bytes(b"ab"), &mut hooks).unwrap(), Poll::Pending);
    output.lock().unwrap().clear();
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(hooks.before.get(), Some((80, 24)));
    assert_eq!(hooks.after.get(), Some((17, 9)));
    // An idle resize stages the geometry without repainting: the poll emits
    // no terminal bytes at all.
    assert!(
        output.lock().unwrap().is_empty(),
        "idle resize repainted: {:?}",
        output.lock().unwrap().clone()
    );
    // `s> abcdefghijklmn` is 17 cells, so continued typing proves the staged
    // size governs the next redraw.
    assert_eq!(
        read.feed(bytes(b"cdefghijklmn"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(output.lock().unwrap().clone(), "s> abcdefghijklmn\r\n");
    assert_eq!(read.snapshot().unwrap().line, b"abcdefghijklmn");
    drop(read);
}

#[test]
fn pre_input_set_screen_size_governs_the_first_render() {
    struct Shrink {
        before: Cell<Option<(u16, u16)>>,
        after: Cell<Option<(u16, u16)>>,
    }

    impl Hooks for Shrink {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            let before = editor.screen_size();
            self.before.set(Some((before.columns, before.rows)));
            editor.set_screen_size(readline::TerminalSize {
                columns: 6,
                rows: 4,
            });
            let after = editor.screen_size();
            self.after.set(Some((after.columns, after.rows)));
            editor.insert_text(b"abcd");
        }
    }

    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = Shrink {
        before: Cell::new(None),
        after: Cell::new(None),
    };
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(hooks.before.get(), Some((80, 24)));
    assert_eq!(hooks.after.get(), Some((6, 4)));
    let initial = output.lock().unwrap().clone();
    // `> abcd` is 6 cells: one flat row at 80 columns, but exactly at the
    // staged 6-column margin, so the first render emits its wrap sequence.
    // Exact output proves the staged resize did not paint an extra frame:
    // the initial `> ` prompt plus the single first display `> abcd\r\n`
    // at the new geometry, with no intermediate empty prompt.
    assert_eq!(
        initial, "> > abcd\r\n",
        "staged resize painted an extra frame: {initial:?}"
    );
    assert_eq!(read.snapshot().unwrap().line, b"abcd");
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"abcd".to_vec()))
    );
}

#[test]
fn session_redisplay_controls_surround_host_output() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 4;
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        read.feed(bytes(b"abcdef\x01"), &mut ()).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().point, 0);

    let before_clear = output.lock().unwrap().clone();
    read.clear_visible_line().unwrap();
    let after_clear = output.lock().unwrap().clone();
    assert_eq!(
        after_clear.matches("> abcdef").count(),
        before_clear.matches("> abcdef").count()
    );
    assert_eq!(read.snapshot().unwrap().line, b"abcdef");

    read.crlf().unwrap();
    assert!(output.lock().unwrap().ends_with("\r\n"));
    output.lock().unwrap().push_str("host output\r\n");
    read.on_new_line().unwrap();
    let before_redraw = output.lock().unwrap().clone();
    assert_eq!(
        before_redraw.matches("> abcdef").count(),
        before_clear.matches("> abcdef").count()
    );

    read.force_display_update().unwrap();
    let final_output = output.lock().unwrap().clone();
    assert!(final_output.find("host output").unwrap() < final_output.rfind("> abcdef").unwrap());
    assert_eq!(read.snapshot().unwrap().line, b"abcdef");
}

const TEN_COMPLETION_NAMES: [&str; 10] = [
    "alpha-00",
    "bravo-01",
    "charlie-02",
    "delta-03",
    "echo-04",
    "foxtrot-05",
    "golf-06",
    "hotel-07",
    "india-08",
    "juliet-09",
];

struct TenCompletion;
impl Hooks for TenCompletion {
    fn complete(
        &mut self,
        _: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        Some(CompletionResponse {
            candidates: TEN_COMPLETION_NAMES
                .into_iter()
                .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
                .collect(),
            ..Default::default()
        })
    }
}

fn assert_pager_rows(output: &str, expected: &[&str]) {
    assert!(
        output.ends_with(&format!("{}\r\n--More--", expected.join("\r\n"))),
        "expected pager rows {expected:?} before the prompt: {output:?}"
    );
}

#[test]
fn pending_pager_resize_clears_using_rendered_width() {
    let mut editor = editor(3);
    editor.terminal_mut().columns = 20;
    editor.terminal_mut().rows = 3;
    editor.terminal_mut().trace_cursor_ops = true;
    editor
        .load_inputrc_str(
            "\"\\C-o\": possible-completions\nset completion-query-items 0\nset page-completions on",
        )
        .unwrap();
    let output = editor.terminal_mut().capture_output();
    let mut hooks = TenCompletion;
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert!(output.lock().unwrap().contains("--More--"));

    let before_resize = output.lock().unwrap().len();
    assert_eq!(
        read.set_screen_size(readline::TerminalSize {
            columns: 4,
            rows: 3,
        })
        .unwrap(),
        readline::TerminalSize {
            columns: 4,
            rows: 3,
        }
    );
    let after_resize = output.lock().unwrap().clone();
    let resized = &after_resize[before_resize..];
    assert!(
        resized.starts_with("\x1b[3A\x1b[J"),
        "resize did not clear using the original pager width: {resized:?}"
    );
    assert!(
        resized.contains("--More--"),
        "pager was not redrawn: {resized:?}"
    );
    assert_pager_rows(resized, &TEN_COMPLETION_NAMES[..2]);
    read.force_display_update().unwrap();
    let after_redraw = output.lock().unwrap().clone();
    let redrawn = &after_redraw[after_resize.len()..];
    assert!(
        redrawn.starts_with("\x1b[6A\x1b[J"),
        "redraw did not clear the wrapped pager frame: {redrawn:?}"
    );
    assert_pager_rows(redrawn, &TEN_COMPLETION_NAMES[..2]);
    assert_eq!(read.snapshot().unwrap().line, b"");
    assert_eq!(read.feed(bytes(b" "), &mut hooks).unwrap(), Poll::Pending);
    let after_next_page = output.lock().unwrap().clone();
    let next_page = &after_next_page[after_redraw.len()..];
    assert_pager_rows(next_page, &TEN_COMPLETION_NAMES[2..4]);
    for name in &TEN_COMPLETION_NAMES[..2] {
        assert!(
            !next_page.contains(name),
            "pager repeated {name}: {next_page:?}"
        );
    }
    assert_eq!(read.feed(bytes(b"q"), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
}

#[test]
fn session_resize_redraws_pending_completion_prompts_without_losing_pager_position() {
    for pager in [false, true] {
        let mut editor = editor(24);
        editor.terminal_mut().columns = if pager { 20 } else { 80 };
        editor.terminal_mut().rows = if pager { 3 } else { 24 };
        editor
            .load_inputrc_str(if pager {
                "\"\\C-o\": possible-completions\nset completion-query-items 0\nset page-completions on"
            } else {
                "\"\\C-o\": possible-completions\nset completion-query-items 2"
            })
            .unwrap();
        let output = editor.terminal_mut().capture_output();
        let mut hooks = TenCompletion;
        let mut read = editor
            .start_read_line(Prompt::new("> "), &mut hooks)
            .unwrap();
        assert_eq!(
            read.feed(bytes(b"\x0f"), &mut hooks).unwrap(),
            Poll::Pending
        );
        let prompt = if pager {
            "--More--"
        } else {
            "Display all 10 possibilities?"
        };
        let initial = output.lock().unwrap().clone();
        assert!(
            initial.contains(prompt),
            "pager={pager}, output={initial:?}"
        );
        if pager {
            assert_eq!(read.feed(bytes(b"\r"), &mut hooks).unwrap(), Poll::Pending);
        }
        let before_resize = output.lock().unwrap().clone();
        let displayed_before_resize: Vec<_> = TEN_COMPLETION_NAMES
            .iter()
            .filter(|name| before_resize.contains(**name))
            .copied()
            .collect();
        if pager {
            assert!(
                !displayed_before_resize.is_empty(),
                "pager output={before_resize:?}"
            );
        }

        read.clear_visible_line().unwrap();
        read.crlf().unwrap();
        output.lock().unwrap().push_str("host output\r\n");
        read.on_new_line().unwrap();

        let before_set_size = output.lock().unwrap().len();
        read.set_screen_size(readline::TerminalSize {
            columns: if pager { 20 } else { 60 },
            rows: if pager { 4 } else { 12 },
        })
        .unwrap();
        let after_set_size = output.lock().unwrap().clone();
        assert!(
            after_set_size[before_set_size..].contains(prompt),
            "set-screen-size pager={pager}, output={after_set_size:?}"
        );
        if pager {
            assert_pager_rows(
                &after_set_size[before_set_size..],
                &TEN_COMPLETION_NAMES[2..3],
            );
        }

        let before_resize_terminal = after_set_size.len();
        read.resize_terminal().unwrap();
        let after_resize = output.lock().unwrap().clone();
        assert!(
            after_resize[before_resize_terminal..].contains(prompt),
            "resize-terminal pager={pager}, output={after_resize:?}"
        );
        if pager {
            assert_pager_rows(
                &after_resize[before_resize_terminal..],
                &TEN_COMPLETION_NAMES[2..3],
            );
        }

        let before_redraw = after_resize.len();
        read.force_display_update().unwrap();
        let after_redraw = output.lock().unwrap().clone();
        assert!(
            after_redraw[before_redraw..].contains(prompt),
            "force-display-update pager={pager}, output={after_redraw:?}"
        );
        if pager {
            assert_pager_rows(&after_redraw[before_redraw..], &TEN_COMPLETION_NAMES[2..3]);
        }
        assert_eq!(read.snapshot().unwrap().line, b"");

        if pager {
            let saved = read.save_state().unwrap();
            read.restore_state(saved).unwrap();
            let after_restore = output.lock().unwrap().clone();
            assert_pager_rows(
                &after_restore[after_redraw.len()..],
                &TEN_COMPLETION_NAMES[2..3],
            );
            assert_eq!(read.feed(bytes(b" "), &mut hooks).unwrap(), Poll::Pending);
            let after_next_page = output.lock().unwrap().clone();
            let next_page = &after_next_page[after_restore.len()..];
            assert_pager_rows(next_page, &TEN_COMPLETION_NAMES[3..5]);
            for name in &displayed_before_resize {
                assert_eq!(
                    after_next_page.matches(name).count(),
                    after_restore.matches(name).count(),
                    "pager repeated {name} after resize: {after_next_page:?}"
                );
            }
            if next_page.contains("--More--") {
                assert_eq!(read.feed(bytes(b"q"), &mut hooks).unwrap(), Poll::Pending);
            }
        } else {
            assert_eq!(read.feed(bytes(b"n"), &mut hooks).unwrap(), Poll::Pending);
        }
        assert_eq!(
            read.feed(bytes(b"\r"), &mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(Vec::new()))
        );
    }
}

#[test]
fn erase_empty_line_is_opt_in_and_only_applies_to_accept_line() {
    let mut editor = editor(24);
    assert_eq!(
        editor
            .variables()
            .get("erase-empty-line")
            .map(String::as_str),
        Some("off")
    );
    let mut hooks = ();

    let mut read = editor
        .start_read_line(Prompt::new("default> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
    drop(read);
    assert_eq!(editor.terminal().cleared_screen, 0);
    assert!(editor.terminal().out.ends_with("\r\n"));

    editor.load_inputrc_str("set erase-empty-line on").unwrap();
    assert_eq!(
        editor
            .variables()
            .get("erase-empty-line")
            .map(String::as_str),
        Some("off")
    );
    assert_eq!(
        editor
            .inputrc_diagnostics()
            .last()
            .map(|item| item.variable.as_str()),
        Some("erase-empty-line")
    );
    editor
        .variables_mut()
        .insert("erase-empty-line".into(), "on".into());
    let lines_before_erase = editor.terminal().cleared_lines;
    editor.terminal_mut().below_content = true;
    editor.terminal_mut().columns = 8;
    let mut read = editor
        .start_read_line(Prompt::new("empty> prompt"), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
    drop(read);
    assert_eq!(editor.terminal().cleared_screen, 0);
    assert!(editor.terminal().cleared_lines > lines_before_erase);
    assert!(editor.terminal().below_content);
    assert_eq!(editor.terminal().moved_columns.last(), Some(&0));
    assert!(
        editor
            .terminal()
            .moved_up
            .last()
            .is_some_and(|rows| *rows > 0)
    );
    assert!(editor.terminal().out.contains("empty> prompt"));

    let mut read = editor
        .start_read_line(Prompt::new("nonempty> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"x\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"x".to_vec()))
    );
    drop(read);
    assert!(editor.terminal().out.ends_with("\r\n"));
}

#[test]
fn empty_line_erasure_of_tall_prompt_does_not_scroll() {
    let mut editor = editor(24);
    editor
        .variables_mut()
        .insert("erase-empty-line".into(), "on".into());
    editor.terminal_mut().track_screen_rows = true;
    let prompt = format!("{}row", "row\n".repeat(29));

    let mut read = editor
        .start_read_line(Prompt::new(prompt), &mut ())
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
    drop(read);

    assert_eq!(editor.terminal().scrolls, 6);
    assert_eq!(editor.terminal().screen_row, 0);
    assert_eq!(editor.terminal().cleared_screen, 0);
}

#[test]
fn pending_macro_replay_makes_the_next_session_ready() {
    let mut editor = editor(24);
    editor.load_inputrc_str(r#""\C-p": "a\rb\r""#).unwrap();
    editor.queue_input(b"\x10");
    for line in [b"a", b"b"] {
        let mut read = editor.start_read_line(Prompt::new(""), &mut ()).unwrap();
        assert_eq!(read.next_timeout(), Some(Duration::ZERO));
        assert_eq!(
            read.poll(&mut ()).unwrap(),
            Poll::Ready(ReadlineResult::Line(line.to_vec()))
        );
    }
}

#[test]
fn host_and_queued_input_notify_but_macro_replay_does_not() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str(
            r#"
set enable-bracketed-paste on
"\C-o": "\rreplay\r"
"#,
        )
        .unwrap();
    let mut hooks = Notifications::default();
    let prompt = || Prompt::new("> ");
    let mut read = editor.start_read_line(prompt(), &mut hooks).unwrap();
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    for event in [bytes(b""), TerminalEvent::Timeout, TerminalEvent::Wakeup] {
        assert_eq!(read.feed(event, &mut hooks).unwrap(), Poll::Pending);
    }
    assert_eq!(hooks.input_batches, 0);
    assert_eq!(
        read.feed(bytes(b"hello"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(hooks.input_batches, 1);
    assert_eq!(
        read.feed(bytes(b"\x0fnext\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"hello".to_vec()))
    );
    assert_eq!(hooks.input_batches, 2);
    assert!(read.poll(&mut hooks).is_err());
    drop(read);
    assert!(editor.terminal().out.ends_with("\x1b[?2004l"));

    let mut read = editor.start_read_line(prompt(), &mut hooks).unwrap();
    assert_eq!(
        read.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"replay".to_vec()))
    );
    assert_eq!(hooks.input_batches, 2);
    drop(read);

    let mut read = editor.start_read_line(prompt(), &mut hooks).unwrap();
    assert_eq!(
        read.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"next".to_vec()))
    );
    assert_eq!(hooks.input_batches, 3);
}

#[test]
fn host_accept_line_returns_edited_bytes_and_finishes_the_session() {
    let config = Config {
        auto_add_history: true,
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut terminal = MemoryTerminal::with_events(Vec::new());
    terminal.reject_reads = true;
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .load_inputrc_str(
            r#""\C-m": beginning-of-line
"\C-j": beginning-of-line"#,
        )
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    let line = b"\xffedited";
    read.apply_edit(Edit {
        line: Some(line.to_vec()),
        point: Some(1),
        ..Edit::default()
    })
    .unwrap();

    assert_eq!(
        read.accept_line().unwrap(),
        ReadlineResult::Line(line.to_vec())
    );
    assert!(read.snapshot().is_none());
    assert!(read.accept_line().is_err());
    drop(read);
    assert_eq!(editor.terminal().restores, 1);
    assert_eq!(editor.history().entries().len(), 1);
    assert_eq!(editor.history().entries()[0].line_bytes, line);
}

#[test]
fn host_accept_line_leaves_queued_input_and_events_for_the_next_read() {
    let mut editor = editor(24);
    editor.queue_input(b"queued-");
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    // Expire the seed read before it processes either source of input.
    read.set_deadline(Some(Instant::now())).unwrap();
    assert_eq!(
        read.feed(bytes(b"event\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::TimedOut)
    );
    drop(read);

    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    read.apply_edit(Edit {
        line: Some(b"host".to_vec()),
        ..Edit::default()
    })
    .unwrap();
    assert_eq!(
        read.accept_line().unwrap(),
        ReadlineResult::Line(b"host".to_vec())
    );
    drop(read);

    let mut next = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        next.poll(&mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"queued-event".to_vec()))
    );
}

#[test]
fn host_accept_line_restores_terminal_modes_on_output_error() {
    let mut editor = editor(24);
    editor.terminal_mut().fail_on_write = Some("\r\n");
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert!(matches!(
        read.accept_line(),
        Err(ReadlineError::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe
    ));
    assert!(read.snapshot().is_none());
    drop(read);
    assert_eq!(editor.terminal().restores, 1);
}

#[test]
fn byte_count_session_accepts_at_raw_line_length_and_keeps_batch_tail() {
    let mut editor = editor(24);
    let mut hooks = ();
    let mut read = editor
        .start_read_line_with(
            Prompt::new("> "),
            ReadOptions::default()
                .with_limit(ReadLimit::AfterDispatch(NonZeroUsize::new(3).unwrap())),
            &mut hooks,
        )
        .unwrap();

    assert_eq!(
        read.feed(bytes(b"ab\x7fcde"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"acd".to_vec()))
    );
    drop(read);
    {
        let output = &editor.terminal().out;
        assert!(
            output.contains("acd"),
            "accepted line was not rendered: {output:?}"
        );
    }

    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"e".to_vec()))
    );
}

#[test]
fn bytewise_byte_count_session_accepts_partial_utf8_and_keeps_batch_tail() {
    let mut editor = editor(24);
    // Keep the batch malformed in every locale: the ASCII byte breaks the
    // incomplete UTF-8 prefix, so the byte cutoff must retain the raw prefix
    // and queue the untouched tail rather than wait for a complete character.
    // Disable convert-meta so the high-bit bytes stay raw insertions
    // independent of locale instead of becoming meta-prefixed keys.
    editor
        .variables_mut()
        .insert("byte-oriented".to_string(), "on".to_string());
    editor
        .variables_mut()
        .insert("convert-meta".to_string(), "off".to_string());
    let mut hooks = ();
    let mut read = editor
        .start_read_line_with(
            Prompt::new("> "),
            ReadOptions::default()
                .with_limit(ReadLimit::PerInputByte(NonZeroUsize::new(2).unwrap())),
            &mut hooks,
        )
        .unwrap();

    assert_eq!(
        read.feed(bytes(&[0xe3, 0x81, b'z', b'\r']), &mut hooks)
            .unwrap(),
        Poll::Ready(ReadlineResult::Line(vec![0xe3, 0x81]))
    );
    drop(read);

    let mut next = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        next.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"z".to_vec()))
    );
}

#[test]
fn nested_bytewise_byte_count_ignores_noninserting_keys_and_keeps_batch_tail() {
    let mut editor = editor(24);
    let mut hooks = ();
    let outer = editor
        .start_read_line(Prompt::new("outer> "), &mut hooks)
        .unwrap();
    let mut suspended = outer.suspend().unwrap();
    let mut nested = suspended
        .start_nested_read_line_with(
            Prompt::new("nested> "),
            ReadOptions::default()
                .with_limit(ReadLimit::PerInputByte(NonZeroUsize::new(2).unwrap())),
            &mut hooks,
        )
        .unwrap();

    assert_eq!(
        nested.feed(bytes(b"\x01abtail\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"ab".to_vec()))
    );
    drop(nested);

    let mut outer = suspended.resume().unwrap();
    assert_eq!(
        outer.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"tail".to_vec()))
    );
}

#[test]
fn suspended_read_resumes_after_host_action_without_nested_read() {
    let mut editor = editor(24);
    let mut hooks = ();
    let mut read = editor
        .start_read_line(Prompt::new("external> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"command"), &mut hooks).unwrap(),
        Poll::Pending
    );

    let suspended = read.suspend().unwrap();
    let mut read = suspended.resume().unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"command");
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"command".to_vec()))
    );
    drop(read);
    assert_eq!(editor.terminal().restores, 2);
}

#[test]
fn nested_byte_count_read_keeps_tail_for_the_outer_session() {
    let mut editor = editor(24);
    let mut hooks = ();
    let outer = editor
        .start_read_line(Prompt::new("outer> "), &mut hooks)
        .unwrap();
    let mut suspended = outer.suspend().unwrap();
    let mut nested = suspended
        .start_nested_read_line_with(
            Prompt::new("nested> "),
            ReadOptions::default()
                .with_limit(ReadLimit::AfterDispatch(NonZeroUsize::new(2).unwrap())),
            &mut hooks,
        )
        .unwrap();

    assert_eq!(
        nested.feed(bytes(b"abc"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"ab".to_vec()))
    );
    drop(nested);

    let mut outer = suspended.resume().unwrap();
    assert_eq!(
        outer.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"c".to_vec()))
    );
    drop(outer);
    assert!(
        editor.terminal().out.contains("ab"),
        "nested accepted line was not rendered: {:?}",
        editor.terminal().out
    );
}

#[test]
fn nested_character_limit_accepts_at_char_count_with_multibyte_input() {
    let mut editor = editor_with_utf8_byte_io(24);
    let mut hooks = ();
    let outer = editor
        .start_read_line(Prompt::new("outer> "), &mut hooks)
        .unwrap();
    let mut suspended = outer.suspend().unwrap();
    let mut nested = suspended
        .start_nested_read_line_with(
            Prompt::new("nested> "),
            ReadOptions::default().with_limit(ReadLimit::Characters(NonZeroUsize::new(2).unwrap())),
            &mut hooks,
        )
        .unwrap();

    assert_eq!(
        nested
            .feed(bytes("あいtail\r".as_bytes()), &mut hooks)
            .unwrap(),
        Poll::Ready(ReadlineResult::Line("あい".as_bytes().to_vec()))
    );
    drop(nested);

    let mut outer = suspended.resume().unwrap();
    assert_eq!(
        outer.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"tail".to_vec()))
    );
}

#[test]
fn blocking_read_combines_already_prompted_limit_and_timeout() {
    let terminal = MemoryTerminal::with_events(vec![bytes(b"abcd\r")]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let prompt = Prompt::new("host> ");
    editor.terminal_mut().out.push_str(prompt.visible());

    assert_eq!(
        editor
            .read_line_with(
                prompt,
                ReadOptions::default()
                    .already_prompted()
                    .with_limit(ReadLimit::AfterDispatch(NonZeroUsize::new(2).unwrap()))
                    .with_timeout(Duration::from_secs(5)),
                &mut (),
            )
            .unwrap(),
        ReadlineResult::Line(b"ab".to_vec())
    );
    assert_eq!(
        editor.read_line(Prompt::new("next> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"cd".to_vec())
    );
}

#[test]
fn count_session_accepts_prefilled_line_before_supplied_input() {
    for (name, chars) in [("bytes", false), ("chars", true)] {
        let mut editor = editor(24);
        let mut hooks = RawPrefill;
        let mut read = if chars {
            editor.start_read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::Characters(NonZeroUsize::new(1).unwrap())),
                &mut hooks,
            )
        } else {
            editor.start_read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::AfterDispatch(NonZeroUsize::new(1).unwrap())),
                &mut hooks,
            )
        }
        .unwrap();

        assert_eq!(
            read.feed(bytes(b"z"), &mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(vec![0xff, b'a'])),
            "{name}"
        );
        drop(read);

        let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(read.poll(&mut ()).unwrap(), Poll::Pending);
        assert_eq!(
            read.feed(bytes(b"\r"), &mut ()).unwrap(),
            Poll::Ready(ReadlineResult::Line(b"z".to_vec())),
            "{name}"
        );
    }
}

#[test]
fn startup_queued_input_waits_for_both_hooks_and_preserves_the_tail() {
    #[derive(Default)]
    struct Stuff(usize);
    impl Hooks for Stuff {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.queue_input(b"S");
            editor.queue_input(b"");
        }
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            assert_eq!(self.0, 0);
            assert!(editor.snapshot().line.is_empty());
            editor.queue_input(b"P\x01>\rT\r");
        }
        fn input_available_hook(&mut self, _: &mut HookEditor<'_>) {
            self.0 += 1;
        }
    }

    let mut editor = editor(24);
    editor.queue_input(b"B");
    let mut hooks = Stuff::default();
    let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
    assert_eq!(read.next_timeout(), Some(Duration::ZERO));
    assert_eq!(
        read.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b">BSP".to_vec()))
    );
    assert_eq!(hooks.0, 3);
    drop(read);
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut ()).unwrap(),
        ReadlineResult::Line(b"T".to_vec())
    );
}

#[test]
fn idle_queued_input_runs_in_the_same_poll_unless_accepted() {
    struct Stuff(bool);
    impl Hooks for Stuff {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::ZERO)
        }
        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            assert_eq!(editor.snapshot().line, b"B");
            editor.queue_input(b"I");
            if self.0 {
                editor.accept_line();
            }
            editor.queue_input(b"\x01>\rT\r");
        }
    }

    for accept in [false, true] {
        let mut editor = editor(24);
        let mut hooks = Stuff(accept);
        let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
        assert_eq!(read.feed(bytes(b"B"), &mut hooks).unwrap(), Poll::Pending);
        assert_eq!(read.next_timeout(), Some(Duration::ZERO));
        let expected: &[u8] = if accept { b"B" } else { b">BI" };
        assert_eq!(
            read.poll(&mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(expected.to_vec()))
        );
        drop(read);
        if accept {
            assert_eq!(
                editor.read_line(Prompt::new(""), &mut ()).unwrap(),
                ReadlineResult::Line(b">I".to_vec())
            );
        }
        assert_eq!(
            editor.read_line(Prompt::new(""), &mut ()).unwrap(),
            ReadlineResult::Line(b"T".to_vec())
        );
    }
}

#[test]
fn queued_raw_bytes_are_consumed_by_a_later_blocking_read() {
    let mut editor = editor_with_utf8_byte_io(24);
    editor.queue_input(b"\xffx\r");
    assert!(editor.terminal().out.is_empty());

    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"\xffx".to_vec())
    );
}

#[test]
fn queued_input_follows_buffered_remainder_and_precedes_new_terminal_reads() {
    let terminal = MemoryTerminal::with_events(vec![
        bytes(b"first\rbuffered-"),
        bytes(b"terminal\r"),
        TerminalEvent::Eof,
    ]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"first".to_vec())
    );

    editor.terminal_mut().reject_reads = true;
    editor.queue_input(b"queued-");
    editor.queue_input(b"");
    editor.queue_input(b"again\r");
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"buffered-queued-again".to_vec())
    );

    editor.terminal_mut().reject_reads = false;
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"terminal".to_vec())
    );
}

#[test]
fn accepted_session_keeps_hook_input_between_the_batch_tail_and_later_queueing() {
    struct Inject;
    impl Hooks for Inject {
        fn input_available_hook(&mut self, editor: &mut HookEditor<'_>) {
            match editor.snapshot().line {
                b"" => editor
                    .bind_api()
                    .bind_application_command(r#""\C-o""#, "inject")
                    .unwrap(),
                b"first" => {
                    editor.insert_text(b"+"); // Reach the cutoff while waiting for a key.
                    assert_eq!(editor.snapshot().line, b"first");
                    editor.queue_input(b"input-");
                }
                _ => {}
            }
        }
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.request_key();
            editor.insert_text(b"done");
            editor.accept_line();
            editor.queue_input(b"ignored");
        }

        fn on_command_key(
            &mut self,
            _: CommandContext<'_>,
            key: Option<u8>,
            editor: &mut CommandEditor,
        ) {
            assert_eq!(key, Some(b'!'));
            editor.queue_input(b"hook-");
        }
    }

    let mut editor = editor(24);
    let mut read = editor
        .start_read_line_with(
            Prompt::new(""),
            ReadOptions::default()
                .with_limit(ReadLimit::PerInputByte(NonZeroUsize::new(6).unwrap())),
            &mut Inject,
        )
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"first\x0f"), &mut Inject).unwrap(),
        Poll::Pending
    );
    assert_eq!(
        read.feed(bytes(b"!tail-"), &mut Inject).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"first+done".to_vec()))
    );
    drop(read);

    editor.queue_input(b"later\r");
    let mut read = editor
        .start_read_line(Prompt::new(""), &mut Inject)
        .unwrap();
    assert_eq!(
        read.poll(&mut Inject).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"tail-input-hook-later".to_vec()))
    );
}

#[test]
fn blocking_byte_count_read_accepts_raw_bytes_and_keeps_batch_tail() {
    let terminal =
        MemoryTerminal::with_events(vec![bytes(&[0xff, b'x', b'\r'])]).with_utf8_byte_io();
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::AfterDispatch(NonZeroUsize::new(1).unwrap())),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(vec![0xff])
    );
    assert_eq!(
        editor.read_line(Prompt::new("next> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"x".to_vec())
    );
}

#[test]
fn blocking_byte_count_keeps_complete_multibyte_dispatch_behavior() {
    let terminal = MemoryTerminal::with_events(vec![bytes(&[0xe3, 0x81, 0x82, b'z', b'\r'])])
        .with_utf8_byte_io();
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::AfterDispatch(NonZeroUsize::new(2).unwrap())),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(vec![0xe3, 0x81, 0x82])
    );
    assert_eq!(
        editor.read_line(Prompt::new("next> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"z".to_vec())
    );
}

#[test]
fn blocking_bytewise_byte_count_accepts_partial_utf8_and_keeps_batch_tail() {
    let terminal = MemoryTerminal::with_events(vec![bytes(&[0xe3, 0x81, 0x82, b'z', b'\r'])])
        .with_utf8_byte_io();
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::PerInputByte(NonZeroUsize::new(2).unwrap())),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(vec![0xe3, 0x81])
    );
    assert_eq!(
        editor.read_line(Prompt::new("next> "), &mut ()).unwrap(),
        ReadlineResult::Line(vec![0x82, b'z'])
    );
}

#[test]
fn blocking_hook_raises_exact_cutoff_two_to_four_and_accepts_abcd() {
    struct Raise;
    impl Hooks for Raise {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "raise");
            editor.set_limit(Some(ReadLimit::PerInputByte(NonZeroUsize::new(4).unwrap())));
        }
    }

    let terminal = MemoryTerminal::with_events(vec![bytes(b"a\x0fbcde\r")]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "raise")
        .unwrap();

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::PerInputByte(NonZeroUsize::new(2).unwrap())),
                &mut Raise
            )
            .unwrap(),
        ReadlineResult::Line(b"abcd".to_vec())
    );
    assert_eq!(
        editor.read_line(Prompt::new("next> "), &mut Raise).unwrap(),
        ReadlineResult::Line(b"e".to_vec())
    );
}

#[test]
fn blocking_hook_lowers_exact_cutoff_and_accepts_before_batch_tail() {
    struct Lower {
        chars: bool,
    }
    impl Hooks for Lower {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "lower");
            if self.chars {
                editor.set_limit(Some(ReadLimit::Characters(NonZeroUsize::new(2).unwrap())));
            } else {
                editor.set_limit(Some(ReadLimit::PerInputByte(NonZeroUsize::new(2).unwrap())));
            }
        }
    }

    for (name, chars) in [("bytes", false), ("chars", true)] {
        let terminal = MemoryTerminal::with_events(vec![bytes(b"ab\x0fcd\r")]);
        let config = Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        };
        let mut editor = Editor::new(config, terminal, History::new());
        editor
            .bind_api()
            .bind_application_command(r#""\C-o""#, "lower")
            .unwrap();
        let mut hooks = Lower { chars };

        let result = if chars {
            editor.read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::Characters(NonZeroUsize::new(4).unwrap())),
                &mut hooks,
            )
        } else {
            editor.read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::PerInputByte(NonZeroUsize::new(4).unwrap())),
                &mut hooks,
            )
        }
        .unwrap();
        assert_eq!(result, ReadlineResult::Line(b"ab".to_vec()), "{name}");
        assert_eq!(
            editor.read_line(Prompt::new("next> "), &mut hooks).unwrap(),
            ReadlineResult::Line(b"cd".to_vec()),
            "{name}"
        );
    }
}

#[test]
fn host_session_raises_exact_cutoff_two_to_four_and_accepts_abcd() {
    let mut editor = editor(24);
    let mut hooks = ();
    let mut read = editor
        .start_read_line_with(
            Prompt::new("> "),
            ReadOptions::default()
                .with_limit(ReadLimit::PerInputByte(NonZeroUsize::new(2).unwrap())),
            &mut hooks,
        )
        .unwrap();

    assert_eq!(read.feed(bytes(b"a"), &mut hooks).unwrap(), Poll::Pending);
    read.set_limit(Some(ReadLimit::PerInputByte(NonZeroUsize::new(4).unwrap())))
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"bcde"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"abcd".to_vec()))
    );
    drop(read);

    let mut next = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(next.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(
        next.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"e".to_vec()))
    );
}

#[test]
fn host_session_lowered_exact_cutoff_accepts_before_new_input() {
    for (name, chars) in [("bytes", false), ("chars", true)] {
        let mut editor = editor(24);
        let mut hooks = ();
        let mut read = if chars {
            editor.start_read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::Characters(NonZeroUsize::new(4).unwrap())),
                &mut hooks,
            )
        } else {
            editor.start_read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::PerInputByte(NonZeroUsize::new(4).unwrap())),
                &mut hooks,
            )
        }
        .unwrap();

        assert_eq!(
            read.feed(bytes(b"ab"), &mut hooks).unwrap(),
            Poll::Pending,
            "{name}"
        );
        if chars {
            read.set_limit(Some(ReadLimit::Characters(NonZeroUsize::new(2).unwrap())))
        } else {
            read.set_limit(Some(ReadLimit::PerInputByte(NonZeroUsize::new(2).unwrap())))
        }
        .unwrap();
        assert_eq!(
            read.poll(&mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(b"ab".to_vec())),
            "{name}"
        );
        drop(read);

        // A lowered limit observed before consuming host input keeps a supplied
        // event for the next read.
        let mut read = if chars {
            editor.start_read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::Characters(NonZeroUsize::new(4).unwrap())),
                &mut hooks,
            )
        } else {
            editor.start_read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::PerInputByte(NonZeroUsize::new(4).unwrap())),
                &mut hooks,
            )
        }
        .unwrap();
        assert_eq!(
            read.feed(bytes(b"ab"), &mut hooks).unwrap(),
            Poll::Pending,
            "{name}"
        );
        if chars {
            read.set_limit(Some(ReadLimit::Characters(NonZeroUsize::new(2).unwrap())))
        } else {
            read.set_limit(Some(ReadLimit::PerInputByte(NonZeroUsize::new(2).unwrap())))
        }
        .unwrap();
        assert_eq!(
            read.feed(bytes(b"cd\r"), &mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(b"ab".to_vec())),
            "{name}"
        );
        drop(read);
        let mut next = editor
            .start_read_line(Prompt::new("> "), &mut hooks)
            .unwrap();
        assert_eq!(
            next.poll(&mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(b"cd".to_vec())),
            "{name}"
        );
    }
}

#[test]
fn host_session_lowered_cutoff_waits_for_requested_key_continuation() {
    struct Ask {
        received_key: Option<u8>,
    }
    impl Hooks for Ask {
        fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(context.line, b"ab");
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

    let mut editor = editor(24);
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "ask")
        .unwrap();
    let mut hooks = Ask { received_key: None };
    let mut read = editor
        .start_read_line_with(
            Prompt::new("> "),
            ReadOptions::default()
                .with_limit(ReadLimit::PerInputByte(NonZeroUsize::new(4).unwrap())),
            &mut hooks,
        )
        .unwrap();

    assert_eq!(
        read.feed(bytes(b"ab\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    read.set_limit(Some(ReadLimit::PerInputByte(NonZeroUsize::new(2).unwrap())))
        .unwrap();
    // The lowered cutoff must not accept before the requested-key
    // continuation and its queued insert run.
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(
        read.feed(bytes(b"!tail\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"abz".to_vec()))
    );
    assert_eq!(hooks.received_key, Some(b'!'));
    drop(read);

    let mut next = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        next.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"tail".to_vec()))
    );
}

#[test]
fn blocking_byte_count_read_renders_the_accepted_line() {
    let terminal = MemoryTerminal::with_events(vec![bytes(b"ab")]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::AfterDispatch(NonZeroUsize::new(2).unwrap())),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(b"ab".to_vec())
    );
    assert!(
        editor.terminal().out.contains("ab"),
        "accepted line was not rendered: {:?}",
        editor.terminal().out
    );
}

struct RawPrefill;

impl Hooks for RawPrefill {
    fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
        editor.apply_edit(Edit {
            line: Some(vec![0xff, b'a']),
            point: Some(2),
            mark: Some(None),
        });
    }
}

#[test]
fn session_snapshot_tracks_raw_line_point_and_mark_until_read_finishes() {
    let mut editor = editor(24);
    editor.load_inputrc_str("\"\\C-o\": set-mark").unwrap();
    let mut hooks = RawPrefill;
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();

    let state = read.snapshot().unwrap();
    assert_eq!(state.line, [0xff, b'a']);
    assert_eq!(state.point, 2);
    assert_eq!(state.mark, None);

    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, [0xff, b'a']);
    assert_eq!(
        read.feed(bytes(b"\x02"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let state = read.snapshot().unwrap();
    assert_eq!(state.line, [0xff, b'a']);
    assert_eq!(state.point, 1);
    assert_eq!(state.mark, None);

    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().mark, Some(1));
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(vec![0xff, b'a']))
    );
    assert!(read.snapshot().is_none());
}

#[test]
fn session_snapshot_separates_a_partial_utf8_binding_from_the_last_dispatch() {
    struct Marker;
    impl Hooks for Marker {
        fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
            editor.insert_text(b"!");
        }
    }
    let mut editor = editor_with_utf8_byte_io(24);
    editor.load_inputrc_str("set keyseq-timeout 60000").unwrap();
    editor
        .bind_api()
        .bind_application_command(r#""é""#, "marker")
        .unwrap();
    let mut read = editor
        .start_read_line(Prompt::new(""), &mut Marker)
        .unwrap();
    let initial = read.snapshot().unwrap();
    assert!(initial.executing_key_sequence.is_empty());
    assert!(initial.pending_key_sequence.is_empty());

    assert_eq!(
        read.feed(bytes(b"a\xc3"), &mut Marker).unwrap(),
        Poll::Pending
    );
    let waiting = read.snapshot().unwrap();
    assert_eq!(waiting.executing_key_sequence, b"a");
    assert_eq!(waiting.pending_key_sequence, b"\xc3");
    assert_eq!(waiting.line, b"a");

    assert_eq!(
        read.feed(bytes(b"\xa9"), &mut Marker).unwrap(),
        Poll::Pending
    );
    let dispatched = read.snapshot().unwrap();
    assert_eq!(dispatched.executing_key_sequence, "é".as_bytes());
    assert!(dispatched.pending_key_sequence.is_empty());
    assert_eq!(dispatched.line, b"a!");
    assert_eq!(
        read.feed(bytes(b"\r"), &mut Marker).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"a!".to_vec()))
    );
    drop(read);
    let next = editor
        .start_read_line(Prompt::new(""), &mut Marker)
        .unwrap();
    assert!(next.snapshot().unwrap().executing_key_sequence.is_empty());
}

#[test]
fn session_buffers_only_possible_utf8_prefixes() {
    for (name, prefix, incomplete) in [
        ("three-byte-valid", &[0xe0, 0xa0][..], true),
        ("three-byte-surrogate", &[0xed, 0xa0][..], false),
        ("four-byte-valid", &[0xf0, 0x90, 0x80][..], true),
        ("four-byte-out-of-range", &[0xf4, 0x90][..], false),
    ] {
        let mut editor = editor_with_utf8_byte_io(24);
        let mut read = editor.start_read_line(Prompt::new(""), &mut ()).unwrap();
        assert_eq!(
            read.feed(bytes(prefix), &mut ()).unwrap(),
            Poll::Pending,
            "{name}"
        );
        let snapshot = read.snapshot().unwrap();
        if incomplete {
            assert_eq!(snapshot.pending_key_sequence, prefix, "{name}");
            assert!(snapshot.line.is_empty(), "{name}");
        } else {
            assert!(snapshot.pending_key_sequence.is_empty(), "{name}");
            assert_eq!(snapshot.line, prefix, "{name}");
        }
    }
}

#[test]
fn session_snapshot_reports_original_bytes_of_a_meta_prefix_and_dispatch() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str(
            r#"
set convert-meta on
set keyseq-timeout 60000
"\C-o": prefix-meta
"\eax": beginning-of-line
"\eayw": beginning-of-line
"\C-t": end-of-line
"\C-t\eayz": beginning-of-line
"#,
        )
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new(""), &mut ()).unwrap();
    for (input, previous, pending) in [
        (b"z\xe1".as_slice(), b"z".as_slice(), b"\xe1".as_slice()),
        (b"\x0fa", b"\x0f", b"a"),
        (b"\x1ba", b"ax", b"\x1ba"),
    ] {
        assert_eq!(read.feed(bytes(input), &mut ()).unwrap(), Poll::Pending);
        let waiting = read.snapshot().unwrap();
        assert_eq!(waiting.executing_key_sequence, previous);
        assert_eq!(waiting.pending_key_sequence, pending);

        assert_eq!(read.feed(bytes(b"x"), &mut ()).unwrap(), Poll::Pending);
        let dispatched = read.snapshot().unwrap();
        assert_eq!(dispatched.executing_key_sequence, [pending, b"x"].concat());
        assert!(dispatched.pending_key_sequence.is_empty());
        assert_eq!(dispatched.line, b"z");
        assert_eq!(dispatched.point, 0);
    }

    // A failed longer lookup dispatches C-t, then looks up the Meta suffix
    // on its own. Its original bytes must survive the second lookup.
    assert_eq!(
        read.feed(bytes(b"\x14\xe1y"), &mut ()).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().pending_key_sequence, b"\x14\xe1y");
    assert_eq!(read.feed(bytes(b"w"), &mut ()).unwrap(), Poll::Pending);
    let fallback = read.snapshot().unwrap();
    assert_eq!(fallback.executing_key_sequence, b"\xe1yw");
    assert!(fallback.pending_key_sequence.is_empty());
}

#[test]
fn session_snapshot_reports_the_last_binding_in_macro_execution_order() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str(
            r#"
"\C-o": "a\C-p"
"\C-p": "b\C-xq"
"\C-xq": beginning-of-line
"#,
        )
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new(""), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"\x0f"), &mut ()).unwrap(), Poll::Pending);
    let expanded = read.snapshot().unwrap();
    assert_eq!(expanded.line, b"ab");
    assert_eq!(expanded.point, 0);
    assert_eq!(expanded.executing_key_sequence, b"\x18q");
    assert!(expanded.pending_key_sequence.is_empty());

    assert_eq!(
        read.feed(bytes(b"\x18(c\x18q\x18)"), &mut ()).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().executing_key_sequence, b"\x18)");
    assert_eq!(read.feed(bytes(b"\x18e"), &mut ()).unwrap(), Poll::Pending);
    let replayed = read.snapshot().unwrap();
    assert_eq!(replayed.line, b"ccab");
    assert_eq!(replayed.point, 0);
    assert_eq!(replayed.executing_key_sequence, b"\x18q");
    assert!(replayed.pending_key_sequence.is_empty());
}

#[test]
fn session_snapshot_tracks_active_keymap() {
    let mut emacs = editor(24);
    let mut read = emacs.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.snapshot().unwrap().keymap, &KeyMapName::EmacsStandard);
    assert_eq!(read.snapshot().unwrap().editing_mode, EditingMode::Emacs);
    assert_eq!(read.feed(bytes(b"a"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().keymap, &KeyMapName::EmacsStandard);
    assert_eq!(read.snapshot().unwrap().editing_mode, EditingMode::Emacs);
    drop(read);

    let mut inputrc_vi = editor(24);
    inputrc_vi.load_inputrc_str("set editing-mode vi").unwrap();
    let read = inputrc_vi
        .start_read_line(Prompt::new("inputrc vi> "), &mut ())
        .unwrap();
    assert_eq!(read.snapshot().unwrap().keymap, &KeyMapName::ViInsert);
    assert_eq!(read.snapshot().unwrap().editing_mode, EditingMode::Vi);
    drop(read);

    let mut vi = editor_with_mode(24, EditingMode::Vi);
    vi.load_inputrc_str("set keyseq-timeout 1").unwrap();
    let mut read = vi.start_read_line(Prompt::new("vi> "), &mut ()).unwrap();
    assert_eq!(read.snapshot().unwrap().keymap, &KeyMapName::ViInsert);
    assert_eq!(read.snapshot().unwrap().editing_mode, EditingMode::Vi);
    assert_eq!(
        read.feed(bytes(b"abc\x1b0"), &mut ()).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().keymap, &KeyMapName::ViCommand);
    assert_eq!(read.snapshot().unwrap().editing_mode, EditingMode::Vi);
    assert_eq!(read.snapshot().unwrap().executing_key_sequence, b"0");
    assert_eq!(read.feed(bytes(b"i"), &mut ()).unwrap(), Poll::Pending);
    let insert_mode = read.snapshot().unwrap();
    assert_eq!(insert_mode.keymap, &KeyMapName::ViInsert);
    assert_eq!(insert_mode.editing_mode, EditingMode::Vi);
    assert_eq!(insert_mode.executing_key_sequence, b"i");

    assert_eq!(read.feed(bytes(b"\x1b"), &mut ()).unwrap(), Poll::Pending);
    let waiting = read.snapshot().unwrap();
    assert_eq!(waiting.keymap, &KeyMapName::ViInsert);
    assert_eq!(waiting.executing_key_sequence, b"i");
    assert_eq!(waiting.pending_key_sequence, b"\x1b");
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(
        read.feed(TerminalEvent::Timeout, &mut ()).unwrap(),
        Poll::Pending
    );
    let command_mode = read.snapshot().unwrap();
    assert_eq!(command_mode.keymap, &KeyMapName::ViCommand);
    assert_eq!(command_mode.executing_key_sequence, b"\x1b");
    assert!(command_mode.pending_key_sequence.is_empty());
    drop(read);

    let mut custom = editor(24);
    let map = custom.create_keymap("snapshot").unwrap();
    custom.select_keymap(&map).unwrap();
    let mut read = custom
        .start_read_line(Prompt::new("custom> "), &mut ())
        .unwrap();
    assert_eq!(read.snapshot().unwrap().keymap, &map);
    assert_eq!(read.snapshot().unwrap().editing_mode, EditingMode::Emacs);
    assert_eq!(read.feed(bytes(b"x"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().keymap, &map);
    assert_eq!(read.snapshot().unwrap().editing_mode, EditingMode::Emacs);
    drop(read);

    let mut vi_custom = editor_with_mode(24, EditingMode::Vi);
    let map = vi_custom
        .copy_keymap(&KeyMapName::ViInsert, "snapshot-vi")
        .unwrap();
    vi_custom.select_keymap(&map).unwrap();
    let read = vi_custom
        .start_read_line(Prompt::new("custom vi> "), &mut ())
        .unwrap();
    assert_eq!(read.snapshot().unwrap().keymap, &map);
    assert_eq!(read.snapshot().unwrap().editing_mode, EditingMode::Vi);
}

#[test]
fn session_snapshot_exposes_runtime_flags_across_state_transitions() {
    let mut first_editor = editor(24);
    first_editor
        .load_inputrc_str(
            "\"\\C-o\": universal-argument\n\"\\C-p\": start-kbd-macro\n\"\\C-q\": end-kbd-macro",
        )
        .unwrap();
    let mut read = first_editor
        .start_read_line(Prompt::new("> "), &mut ())
        .unwrap();
    assert_eq!(
        read.snapshot().unwrap().runtime_flags,
        ReadLineRuntimeFlags::default()
    );
    assert_eq!(read.feed(bytes(b"\x0f"), &mut ()).unwrap(), Poll::Pending);
    assert!(
        read.snapshot()
            .unwrap()
            .runtime_flags
            .numeric_argument_pending
    );
    assert_eq!(read.feed(bytes(b"x"), &mut ()).unwrap(), Poll::Pending);
    assert!(
        !read
            .snapshot()
            .unwrap()
            .runtime_flags
            .numeric_argument_pending
    );
    assert_eq!(read.feed(bytes(b"\x10"), &mut ()).unwrap(), Poll::Pending);
    assert!(
        read.snapshot()
            .unwrap()
            .runtime_flags
            .keyboard_macro_definition_active
    );
    assert_eq!(read.feed(bytes(b"m"), &mut ()).unwrap(), Poll::Pending);
    assert!(
        read.snapshot()
            .unwrap()
            .runtime_flags
            .keyboard_macro_definition_active
    );
    assert_eq!(read.feed(bytes(b"\x11"), &mut ()).unwrap(), Poll::Pending);
    assert!(
        !read
            .snapshot()
            .unwrap()
            .runtime_flags
            .keyboard_macro_definition_active
    );
    drop(read);

    let mut search_editor = editor(24);
    search_editor.history_mut().push("needle");
    search_editor.history_mut().reset_cursor();
    search_editor
        .load_inputrc_str("\"\\C-o\": non-incremental-reverse-search-history")
        .unwrap();
    let mut read = search_editor
        .start_read_line(Prompt::new("> "), &mut ())
        .unwrap();
    assert_eq!(read.feed(bytes(b"\x12"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.search_mode,
        ReadLineSearchMode::Incremental
    );
    assert_eq!(read.feed(bytes(b"\x07"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.search_mode,
        ReadLineSearchMode::None
    );
    assert_eq!(read.feed(bytes(b"\x0f"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.search_mode,
        ReadLineSearchMode::NonIncremental
    );
    assert_eq!(read.feed(bytes(b"\x07"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.search_mode,
        ReadLineSearchMode::None
    );
    drop(read);

    let mut vi_editor = editor_with_mode(24, EditingMode::Vi);
    let mut read = vi_editor
        .start_read_line(Prompt::new("vi> "), &mut ())
        .unwrap();
    assert_eq!(read.feed(bytes(b"\x1bR"), &mut ()).unwrap(), Poll::Pending);
    assert!(read.snapshot().unwrap().runtime_flags.overwrite_mode);
    assert_eq!(read.feed(bytes(b"\x1b0"), &mut ()).unwrap(), Poll::Pending);
    assert!(!read.snapshot().unwrap().runtime_flags.overwrite_mode);
    assert_eq!(read.feed(bytes(b"d"), &mut ()).unwrap(), Poll::Pending);
    assert!(read.snapshot().unwrap().runtime_flags.vi_motion_pending);
    assert_eq!(read.feed(bytes(b"w"), &mut ()).unwrap(), Poll::Pending);
    assert!(!read.snapshot().unwrap().runtime_flags.vi_motion_pending);
    assert_eq!(read.feed(bytes(b"f"), &mut ()).unwrap(), Poll::Pending);
    assert!(
        read.snapshot()
            .unwrap()
            .runtime_flags
            .vi_character_search_pending
    );
    assert_eq!(read.feed(bytes(b"a"), &mut ()).unwrap(), Poll::Pending);
    assert!(
        !read
            .snapshot()
            .unwrap()
            .runtime_flags
            .vi_character_search_pending
    );
    drop(read);

    let mut confirmation_editor = editor(24);
    confirmation_editor
        .load_inputrc_str("\"\\C-o\": possible-completions\nset completion-query-items 2")
        .unwrap();
    let mut hooks = TenCompletion;
    let mut read = confirmation_editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.completion_prompt,
        ReadLineCompletionPrompt::Confirmation
    );
    assert_eq!(read.feed(bytes(b"n"), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.completion_prompt,
        ReadLineCompletionPrompt::None
    );
    drop(read);

    let mut pager_editor = editor(24);
    pager_editor.terminal_mut().columns = 20;
    pager_editor.terminal_mut().rows = 3;
    pager_editor
        .load_inputrc_str(
            "\"\\C-o\": possible-completions\nset completion-query-items 0\nset page-completions on",
        )
        .unwrap();
    let mut hooks = TenCompletion;
    let mut read = pager_editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.completion_prompt,
        ReadLineCompletionPrompt::Pager
    );
    assert_eq!(read.feed(bytes(b"q"), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.completion_prompt,
        ReadLineCompletionPrompt::None
    );
}

#[test]
fn host_can_update_prompt_without_changing_raw_edit_state_or_consuming_input() {
    let mut editor = editor(24);
    editor.load_inputrc_str("\"\\C-o\": set-mark").unwrap();
    let mut hooks = RawPrefill;
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();

    assert_eq!(
        read.feed(bytes(b"\x02\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let undo_list = read.snapshot().unwrap().undo_list.to_vec();
    let expected = ReadLineSnapshot {
        line: b"\xffa",
        point: 1,
        mark: Some(1),
        undo_list: &undo_list,
        editing_mode: EditingMode::Emacs,
        keymap: &KeyMapName::EmacsStandard,
        executing_key_sequence: b"\x0f",
        pending_key_sequence: b"",
        runtime_flags: ReadLineRuntimeFlags::default(),
    };
    assert_eq!(read.snapshot(), Some(expected));

    read.set_prompt(Prompt::new("async> ")).unwrap();
    assert_eq!(read.snapshot(), Some(expected));
    assert_eq!(
        read.feed(bytes(b"X\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"\xffXa".to_vec()))
    );
    assert!(read.set_prompt(Prompt::new("not shown> ")).is_err());
    drop(read);

    assert!(editor.terminal().out.contains("async> "));
    assert!(!editor.terminal().out.contains("not shown> "));
}

#[test]
fn host_prompt_update_redraws_a_complete_replacement_ansi_sequence() {
    let mut editor = editor(24);
    let red = Prompt::new("\x01\x1b[31m\x02> \x01\x1b[0m\x02");
    let green = Prompt::new("\x01\x1b[32m\x02> \x01\x1b[0m\x02");
    let mut read = editor.start_read_line(red, &mut ()).unwrap();

    assert_eq!(read.feed(bytes(b"x"), &mut ()).unwrap(), Poll::Pending);
    read.set_prompt(green).unwrap();

    let snapshot = read.snapshot().unwrap();
    assert_eq!(snapshot.line, b"x");
    assert_eq!(snapshot.point, 1);
    drop(read);
    assert!(editor.terminal().out.contains("\x1b[32m> \x1b[0m"));
}

#[test]
fn already_prompted_session_skips_initial_write_and_redraws_prompt() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 8;
    // The trailing reset is invisible and lands on the old last row. Widening
    // must still place the cursor after the visible prompt, not those bytes.
    let prompt = Prompt::new("\x01\x1b[31m\x02host> prompt\x01\x1b[00m\x02");
    let prompt_visible = prompt.visible().to_owned();
    editor.terminal_mut().out.push_str(&prompt_visible);
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line_with(
            prompt.clone(),
            ReadOptions::default().already_prompted(),
            &mut (),
        )
        .unwrap();

    assert_eq!(output.lock().unwrap().as_str(), prompt_visible.as_str());
    assert_eq!(read.snapshot().unwrap().line, b"");

    read.set_prompt(prompt).unwrap();
    assert_eq!(output.lock().unwrap().matches("host> prompt").count(), 2);
    assert_eq!(
        read.feed(
            TerminalEvent::Resize(readline::TerminalSize {
                columns: 32,
                rows: 24,
            }),
            &mut (),
        )
        .unwrap(),
        Poll::Pending
    );
    let output = output.lock().unwrap();
    assert_eq!(output.matches("host> prompt").count(), 3);
    assert!(output.ends_with(&prompt_visible));
    drop(output);
    drop(read);
    assert!(editor.terminal().moved_up.iter().any(|rows| *rows > 0));
    assert_eq!(editor.terminal().moved_columns.last().copied(), Some(12));
}

#[test]
fn already_prompted_read_uses_screen_size_override_for_wrapping() {
    let mut editor = editor(24);
    editor.set_screen_size(readline::TerminalSize {
        columns: 4,
        rows: 24,
    });
    editor.terminal_mut().trace_cursor_ops = true;
    editor.terminal_mut().out.push_str("> ");
    let mut read = editor
        .start_read_line_with(
            Prompt::new("> "),
            ReadOptions::default().already_prompted(),
            &mut (),
        )
        .unwrap();

    assert_eq!(read.feed(bytes(b"abc"), &mut ()).unwrap(), Poll::Pending);
    read.set_prompt(Prompt::new("> ")).unwrap();
    drop(read);

    assert!(
        editor.terminal().moved_up.iter().any(|rows| *rows > 0),
        "override width must make the prompt and input wrap: {:?}",
        editor.terminal().moved_up
    );
}

#[test]
fn already_prompted_prompt_geometry_keeps_the_cursor_row() {
    let cases: [(&str, u16, &str, Option<u16>); 3] = [
        (
            "multiline prompt with zero-width text",
            8,
            "abc\n\u{0301}",
            None,
        ),
        ("tab prompt", 16, "12345678\t> ", Some(2)),
        ("exact width crlf", 8, "12345678\r\n> ", None),
    ];
    for (name, columns, prompt, last_column) in cases {
        let mut editor = editor(24);
        editor.terminal_mut().columns = columns;
        let prompt = Prompt::new(prompt);
        editor.terminal_mut().out.push_str(prompt.visible());
        let mut read = editor
            .start_read_line_with(prompt, ReadOptions::default().already_prompted(), &mut ())
            .unwrap();

        assert_eq!(read.feed(bytes(b"x"), &mut ()).unwrap(), Poll::Pending);
        drop(read);
        assert_eq!(editor.terminal().moved_up, [1], "{name}");
        if let Some(column) = last_column {
            assert_eq!(
                editor.terminal().moved_columns.last(),
                Some(&column),
                "{name}"
            );
        }
    }
}

#[test]
fn ordinary_tab_prompt_positions_wrapped_input_with_terminal_geometry() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 8;
    let prompt = Prompt::new("\t");
    assert_eq!(prompt.width(), 1);
    let mut read = editor.start_read_line(prompt, &mut ()).unwrap();

    assert_eq!(read.feed(bytes(b"x"), &mut ()).unwrap(), Poll::Pending);
    drop(read);
    assert_eq!(editor.terminal().moved_columns.last(), Some(&0));
}

#[test]
fn set_prompt_tab_uses_terminal_geometry_for_cursor_position() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 8;
    let mut read = editor.start_read_line(Prompt::new(">"), &mut ()).unwrap();

    read.set_prompt(Prompt::new("\t")).unwrap();
    drop(read);
    assert_eq!(editor.terminal().moved_columns.last(), Some(&7));
}

#[test]
fn literal_carriage_return_prompt_positions_input_at_physical_cursor() {
    for horizontal in [false, true] {
        let mut editor = editor(24);
        editor.terminal_mut().columns = 24;
        if horizontal {
            editor
                .load_inputrc_str("set horizontal-scroll-mode on")
                .unwrap();
        }
        let prompt = Prompt::new("abcd\r> ");
        assert_eq!(prompt.width(), 6);
        let mut read = editor.start_read_line(prompt, &mut ()).unwrap();

        assert_eq!(read.feed(bytes(b"x"), &mut ()).unwrap(), Poll::Pending);
        drop(read);

        assert!(editor.terminal().out.contains("abcd\r> x"));
        assert_eq!(editor.terminal().moved_columns.last().copied(), Some(3));
    }
}

#[test]
fn prompt_tab_counts_as_a_visible_column_when_positioning_the_line() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 24;
    let prompt = Prompt::new("123456789012345\t1234567> ");
    assert_eq!(prompt.width(), 25);

    let mut read = editor.start_read_line(prompt, &mut ()).unwrap();
    assert_eq!(
        read.feed(bytes(b"x\x01\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"x".to_vec()))
    );
    drop(read);

    // The prompt's TAB advances one cell to the in-range stop at column 16;
    // the following text fills the row and its trailing space wraps.
    assert_eq!(editor.terminal().moved_columns.last().copied(), Some(1));
}

#[test]
fn already_prompted_start_applies_pre_prompt_edits_before_pre_input() {
    struct StartupHooks(Vec<&'static str>);

    impl Hooks for StartupHooks {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            self.0.push("pre_prompt");
            editor.apply_edit(Edit {
                line: Some(b"ready".to_vec()),
                point: Some(5),
                mark: None,
            });
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            self.0.push("pre_input");
            editor.apply_edit(Edit::default());
        }
    }

    let mut editor = editor(24);
    let prompt = Prompt::new("host> ");
    editor.terminal_mut().out.push_str(prompt.visible());
    let output = editor.terminal_mut().capture_output();
    let mut hooks = StartupHooks(Vec::new());
    let read = editor
        .start_read_line_with(
            prompt,
            ReadOptions::default().already_prompted(),
            &mut hooks,
        )
        .unwrap();

    assert_eq!(hooks.0, ["pre_prompt", "pre_input"]);
    assert!(read.snapshot().unwrap().undo_list.is_empty());
    assert_eq!(read.snapshot().unwrap().line, b"ready");
    assert_eq!(read.snapshot().unwrap().point, 5);
    assert!(output.lock().unwrap().contains("host> ready"));
}

#[test]
fn already_prompted_read_preserves_the_blocking_read_path() {
    let terminal = MemoryTerminal::with_events(vec![bytes(b"x"), bytes(b"\r")]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor.terminal_mut().out.push_str("host> ");

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("host> "),
                ReadOptions::default().already_prompted(),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(b"x".to_vec())
    );
    assert_eq!(editor.terminal().out.matches("host> ").count(), 2);
}

#[test]
fn line_highlighter_styles_raw_byte_ranges_without_changing_input() {
    let mut editor = editor_with_utf8_byte_io(24);
    let observed = Arc::new(Mutex::new(Vec::new()));
    let callback_observed = Arc::clone(&observed);
    editor.set_line_highlighter(move |line, _point| {
        callback_observed.lock().unwrap().push(line.to_vec());
        if line == b"a\xffb" {
            vec![HighlightSpan::new(1, 2, "\x1b[31m")]
        } else {
            Vec::new()
        }
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("raw> "), &mut ())
        .unwrap();

    assert_eq!(read.feed(bytes(b"a\xffb"), &mut ()).unwrap(), Poll::Pending);
    let snapshot = read.snapshot().unwrap();
    assert_eq!(snapshot.line, b"a\xffb");
    assert_eq!(snapshot.point, 3);
    assert!(
        observed
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == b"a\xffb")
    );
    assert!(output.lock().unwrap().contains("\x1b[31m�\x1b[0m"));
}

#[test]
fn line_highlighter_receives_the_current_raw_byte_point() {
    let mut editor = editor(24);
    editor.set_line_highlighter(|line, point| {
        if line.get(point) == Some(&b'&') {
            vec![HighlightSpan::new(point, point + 1, "\x1b[36m")]
        } else {
            Vec::new()
        }
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(read.feed(bytes(b"a&b"), &mut ()).unwrap(), Poll::Pending);
    read.apply_edit(Edit {
        point: Some(1),
        ..Edit::default()
    })
    .unwrap();
    assert_eq!(read.snapshot().unwrap().point, 1);
    assert!(output.lock().unwrap().contains("\x1b[36m&\x1b[0m"));
}

#[test]
fn line_highlighter_keeps_cursor_and_mark_geometry_through_prompt_redraw() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set enable-active-region on")
        .unwrap();
    editor.set_line_highlighter(|line, _point| {
        if line == b"abc" {
            vec![HighlightSpan::new(0, 3, "\x1b[32m")]
        } else {
            Vec::new()
        }
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("P> "), &mut ()).unwrap();

    assert_eq!(read.feed(bytes(b"abc"), &mut ()).unwrap(), Poll::Pending);
    read.apply_edit(Edit {
        point: Some(3),
        mark: Some(Some(1)),
        ..Edit::default()
    })
    .unwrap();
    read.set_prompt(Prompt::new("long> ")).unwrap();
    let snapshot = read.snapshot().unwrap();
    assert_eq!(snapshot.line, b"abc");
    assert_eq!(snapshot.point, 3);
    assert_eq!(snapshot.mark, Some(1));
    assert!(output.lock().unwrap().matches("\x1b[32m").count() >= 2);

    drop(read);
    assert_eq!(editor.terminal().moved_columns.last(), Some(&9));
}

#[test]
fn line_highlighter_styles_visible_bytes_after_horizontal_scroll() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set horizontal-scroll-mode on")
        .unwrap();
    editor.set_line_highlighter(|line, _point| {
        if line.len() >= 2 {
            vec![HighlightSpan::new(line.len() - 2, line.len(), "\x1b[36m")]
        } else {
            Vec::new()
        }
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("P> "), &mut ()).unwrap();
    let line = b"0123456789".repeat(10);

    assert_eq!(
        read.feed(TerminalEvent::Bytes(line.clone()), &mut ())
            .unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, line);
    assert!(output.lock().unwrap().contains("\x1b[36m89\x1b[0m"));
}

#[test]
fn no_line_highlighter_keeps_empty_callback_output_identical() {
    fn output(with_empty_callback: bool) -> String {
        let mut editor = editor(24);
        if with_empty_callback {
            editor.set_line_highlighter(|_, _| Vec::new());
        }
        let output = editor.terminal_mut().capture_output();
        let mut read = editor
            .start_read_line(Prompt::new("plain> "), &mut ())
            .unwrap();
        assert_eq!(read.feed(bytes(b"abc"), &mut ()).unwrap(), Poll::Pending);
        drop(read);
        output.lock().unwrap().clone()
    }

    assert_eq!(output(false), output(true));
}

#[test]
fn disabled_or_ignored_line_hint_keeps_default_output() {
    fn output(setup: impl FnOnce(&mut Editor<MemoryTerminal>)) -> String {
        let mut editor = editor(24);
        editor.terminal_mut().trace_cursor_ops = true;
        setup(&mut editor);
        let mut read = editor
            .start_read_line(Prompt::new("plain> "), &mut ())
            .unwrap();
        assert_eq!(
            read.feed(bytes(b"abc\r"), &mut ()).unwrap(),
            Poll::Ready(ReadlineResult::Line(b"abc".to_vec()))
        );
        drop(read);
        editor.terminal().out.clone()
    }

    let plain = output(|_| {});
    assert_eq!(
        plain,
        output(|editor| editor.set_line_hinter(|_, _, _| None))
    );
    assert_eq!(
        plain,
        output(|editor| editor.set_line_hinter(|_, _, _| Some(LineHint::new([], "\x1b[2m"))))
    );
    assert_eq!(
        plain,
        output(|editor| editor.set_line_hinter(|_, _, _| Some(LineHint::new(b"hint", "\x1b[2J"))))
    );
    assert_eq!(
        plain,
        output(|editor| {
            editor.set_line_hinter(|_, _, _| panic!("cleared hinter must not run"));
            editor.clear_line_hinter();
        })
    );
}

#[derive(Default)]
struct AcceptLineHint(Option<Edit>);

impl Hooks for AcceptLineHint {
    fn named_command_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
        vec![b"take-hint".to_vec()]
    }

    fn on_command(&mut self, _: CommandContext<'_>, command: &mut CommandEditor) {
        if let Some(edit) = self.0.take() {
            command.apply_edit(edit);
        }
        command.accept_line_hint();
    }
}

#[test]
fn line_hint_renders_raw_suffix_and_accepts_as_one_undoable_append() {
    let mut editor = editor_with_utf8_byte_io(24);
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "take-hint")
        .unwrap();
    // The first hint would complete a UTF-8 scalar if it were joined to the
    // actual buffer before decoding. The two byte sequences render separately.
    let calls = std::cell::Cell::new(0);
    editor.set_line_hinter(move |line, point, _history| {
        if line != b"a\xc3" || point != 1 {
            return None;
        }
        calls.set(calls.get() + 1);
        let suffix = if calls.get() == 1 {
            b"\xa9\xff!"
        } else {
            b"new"
        };
        Some(LineHint::new(suffix, "\x1b[2m"))
    });
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Editor<MemoryTerminal>>();
    let output = editor.terminal_mut().capture_output();
    let mut hooks = AcceptLineHint::default();
    let mut read = editor
        .start_read_line(Prompt::new("P> "), &mut hooks)
        .unwrap();
    read.apply_edit(Edit {
        line: Some(b"a\xc3".to_vec()),
        point: Some(1),
        mark: Some(Some(0)),
    })
    .unwrap();

    let snapshot = read.snapshot().unwrap();
    assert_eq!(
        (snapshot.line, snapshot.point, snapshot.mark),
        (b"a\xc3".as_slice(), 1, Some(0))
    );
    assert!(output.lock().unwrap().contains("a�\x1b[2m��!\x1b[0m"));
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let snapshot = read.snapshot().unwrap();
    assert_eq!(
        (snapshot.line, snapshot.point, snapshot.mark),
        (b"a\xc3\xa9\xff!".as_slice(), 5, Some(0))
    );

    assert_eq!(
        read.feed(bytes(b"\x1f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let snapshot = read.snapshot().unwrap();
    assert_eq!(
        (snapshot.line, snapshot.point, snapshot.mark),
        (b"a\xc3".as_slice(), 1, Some(0))
    );
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"a\xc3".to_vec()))
    );
    drop(read);
    assert!(editor.history().entries().is_empty());
}

#[test]
fn accepted_line_does_not_leave_a_display_only_hint_on_screen() {
    let mut editor = editor(24);
    editor.set_line_hinter(|line, point, _history| {
        (line == b"run" && point == line.len()).then(|| LineHint::new(b" suggestion", "\x1b[2m"))
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("P> "), &mut ()).unwrap();
    assert_eq!(
        read.feed(bytes(b"run\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"run".to_vec()))
    );
    drop(read);
    let output = output.lock().unwrap();
    let last_render = output.rfind("P> run").unwrap();
    assert!(
        !output[last_render..].contains("\x1b[2m suggestion"),
        "{}",
        output[last_render..].escape_debug()
    );
}

#[test]
fn eof_does_not_leave_a_display_only_line_hint_on_screen() {
    let mut editor = editor(24);
    editor.set_line_hinter(|line, point, _history| {
        (line.is_empty() && point == 0).then(|| LineHint::new(b" suggestion", "\x1b[2m"))
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("P> "), &mut ()).unwrap();
    assert_eq!(
        read.feed(TerminalEvent::Eof, &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Eof)
    );
    drop(read);
    let output = output.lock().unwrap();
    let last_render = output.rfind("P> ").unwrap();
    assert!(output[..last_render].contains("\x1b[2m suggestion"));
    assert!(
        !output[last_render..].contains("\x1b[2m suggestion"),
        "{}",
        output[last_render..].escape_debug()
    );
}

#[test]
fn line_hint_callback_can_read_the_editor_owned_history() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut history = History::new();
    history.push("echo historical suggestion");
    let mut editor = Editor::new(config, terminal, history);
    editor.set_line_hinter(|line, point, history| {
        if line.is_empty() || point != line.len() {
            return None;
        }
        history.entries().iter().rev().find_map(|entry| {
            entry
                .line_bytes
                .strip_prefix(line)
                .filter(|suffix| !suffix.is_empty())
                .map(|suffix| LineHint::new(suffix.to_vec(), "\x1b[2m"))
        })
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("P> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"echo"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"echo");
    assert!(
        output
            .lock()
            .unwrap()
            .contains("echo\x1b[2m historical suggestion\x1b[0m")
    );
}

#[test]
fn line_hint_rejects_source_changes_from_earlier_queued_operations() {
    let mut editor = editor(24);
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "take-hint")
        .unwrap();
    editor.set_line_hinter(|_, _, _| Some(LineHint::new(b"!", "\x1b[2m")));
    for (edit, line, point) in [
        (
            Edit {
                line: Some(b"xyz".to_vec()),
                point: Some(3),
                ..Edit::default()
            },
            b"xyz",
            3,
        ),
        (
            Edit {
                point: Some(1),
                ..Edit::default()
            },
            b"abc",
            1,
        ),
    ] {
        let mut hooks = AcceptLineHint(Some(edit));
        let mut read = editor
            .start_read_line(Prompt::new("P> "), &mut hooks)
            .unwrap();
        assert_eq!(
            read.feed(bytes(b"abc\x0f"), &mut hooks).unwrap(),
            Poll::Pending
        );
        let snapshot = read.snapshot().unwrap();
        assert_eq!((snapshot.line, snapshot.point), (line.as_slice(), point));
    }
}

#[test]
fn line_hint_is_discarded_after_source_changes_even_if_the_line_is_restored() {
    struct RestoreSource;

    impl Hooks for RestoreSource {
        fn named_command_names(&mut self, _editor: &mut HookEditor<'_>) -> Vec<Vec<u8>> {
            vec![b"restore-source".to_vec()]
        }

        fn on_command(&mut self, _: CommandContext<'_>, command: &mut CommandEditor) {
            command.apply_edit(Edit {
                line: Some(b"xyz".to_vec()),
                point: Some(3),
                ..Edit::default()
            });
            command.accept_line_hint();
            command.apply_edit(Edit {
                line: Some(b"abc".to_vec()),
                point: Some(3),
                ..Edit::default()
            });
            command.accept_line_hint();
        }
    }

    let mut editor = editor(24);
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "restore-source")
        .unwrap();
    editor.set_line_hinter(|_, _, _| Some(LineHint::new(b"!", "\x1b[2m")));
    let mut read = editor
        .start_read_line(Prompt::new("P> "), &mut RestoreSource)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"abc\x0f"), &mut RestoreSource).unwrap(),
        Poll::Pending
    );
    let snapshot = read.snapshot().unwrap();
    assert_eq!((snapshot.line, snapshot.point), (b"abc".as_slice(), 3));
}

#[test]
fn line_hint_uses_horizontal_viewport_and_wrapped_cursor_geometry() {
    for horizontal in [false, true] {
        let mut editor = editor(24);
        editor.terminal_mut().columns = 12;
        if horizontal {
            editor
                .load_inputrc_str("set horizontal-scroll-mode on")
                .unwrap();
        }
        editor.set_line_hinter(|line, _, _history| {
            (line == b"0123456789AB").then(|| LineHint::new(b"hint that wraps", "\x1b[2m"))
        });
        let mut read = editor.start_read_line(Prompt::new("P>"), &mut ()).unwrap();
        assert_eq!(
            read.feed(bytes(b"0123456789AB"), &mut ()).unwrap(),
            Poll::Pending
        );
        let snapshot = read.snapshot().unwrap();
        assert_eq!(
            (snapshot.line, snapshot.point),
            (b"0123456789AB".as_slice(), 12)
        );
        drop(read);
        let terminal = editor.terminal();
        if horizontal {
            assert!(
                terminal.out.contains("<789AB\x1b[2mhint\x1b[0m>"),
                "{}",
                terminal.out.escape_debug()
            );
            assert_eq!(terminal.moved_columns.last(), Some(&6));
        } else {
            assert!(
                terminal
                    .out
                    .contains("P>0123456789AB\x1b[2mhint that wraps\x1b[0m")
            );
            assert_eq!(terminal.moved_up, [1]);
            assert_eq!(terminal.moved_columns.last(), Some(&2));
        }
    }
}

#[test]
fn hidden_line_does_not_render_or_offer_its_previous_line_hint() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str(
            r#""\C-o": execute-named-command
"\C-]": non-incremental-reverse-search-history"#,
        )
        .unwrap();
    let calls = Arc::new(Mutex::new(0));
    let observed = Arc::clone(&calls);
    editor.set_line_hinter(move |line, _, _history| {
        *observed.lock().unwrap() += 1;
        (line == b"abc").then(|| LineHint::new(b"hint!", "\x1b[2m"))
    });
    let output = editor.terminal_mut().capture_output();
    let mut hooks = AcceptLineHint(Some(Edit {
        mark: Some(Some(1)),
        ..Edit::default()
    }));
    let mut read = editor
        .start_read_line(Prompt::new("P> "), &mut hooks)
        .unwrap();
    assert_eq!(read.feed(bytes(b"abc"), &mut hooks).unwrap(), Poll::Pending);
    assert!(output.lock().unwrap().contains("abc\x1b[2mhint!\x1b[0m"));
    for open in [b"\x1dsearch".as_slice(), b"\x0ftake-hint".as_slice()] {
        let before = *calls.lock().unwrap();
        let output_start = output.lock().unwrap().len();
        assert_eq!(read.feed(bytes(open), &mut hooks).unwrap(), Poll::Pending);
        assert_eq!(*calls.lock().unwrap(), before);
        let frame = output.lock().unwrap();
        assert!(!frame[output_start..].contains("\x1b[2mhint!"));
        drop(frame);
        // Abort the search; submit the named command before the edit line
        // has been made visible and offered a fresh hint.
        let close = if open.starts_with(b"\x1d") {
            b"\x07"
        } else {
            b"\r"
        };
        assert_eq!(read.feed(bytes(close), &mut hooks).unwrap(), Poll::Pending);
        assert_eq!(read.snapshot().unwrap().line, b"abc");
    }
    assert_eq!(read.snapshot().unwrap().mark, Some(1));
}

#[derive(Default)]
struct Notifications {
    input_batches: usize,
    timeouts: Vec<TimeoutEvent>,
    signals: Vec<i32>,
    pending_signal: Option<i32>,
}

impl Hooks for Notifications {
    fn input_available_hook(&mut self, _: &mut HookEditor<'_>) {
        self.input_batches += 1;
    }

    fn timeout_event_hook(&mut self, kind: TimeoutEvent, _: &mut HookEditor<'_>) {
        self.timeouts.push(kind);
    }

    fn check_signals(&mut self, _editor: &mut HookEditor<'_>) -> Option<i32> {
        self.pending_signal.take()
    }

    fn signal_event_hook(&mut self, signal: i32, _: &mut HookEditor<'_>) {
        self.signals.push(signal);
    }
}

struct IdleEdit {
    accept: bool,
}

impl Hooks for IdleEdit {
    fn event_hook_interval(&self) -> Option<Duration> {
        Some(Duration::from_millis(1))
    }

    fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
        editor.apply_edit(Edit {
            line: Some(b"idle".to_vec()),
            point: Some(4),
            ..Edit::default()
        });
        editor.set_prompt(Prompt::new("event> "));
        editor
            .bind_api()
            .bind_application_command(r#""\C-a""#, "insert-qq")
            .unwrap();
        if self.accept {
            editor.accept_line();
        }
    }

    fn on_command(&mut self, context: CommandContext<'_>, editor: &mut CommandEditor) {
        assert_eq!(context.command, "insert-qq");
        editor.insert_text(b"QQ");
    }
}

fn replace_externally(
    read: &mut readline::ReadLineSession<'_, MemoryTerminal>,
    hooks: &mut IdleEdit,
    idle: bool,
) {
    if idle {
        std::thread::sleep(read.next_timeout().unwrap());
        assert_eq!(read.poll(hooks).unwrap(), Poll::Pending);
    } else {
        read.apply_edit(Edit {
            line: Some(b"idle".to_vec()),
            point: Some(4),
            ..Edit::default()
        })
        .unwrap();
    }
}

#[test]
fn check_signals_edit_redraws_before_waiting_for_input() {
    struct EditingSignals {
        pending_edit: bool,
    }

    impl Hooks for EditingSignals {
        fn check_signals(&mut self, editor: &mut HookEditor<'_>) -> Option<i32> {
            if self.pending_edit {
                self.pending_edit = false;
                editor.insert_text(b"x");
            }
            None
        }
    }

    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = EditingSignals {
        pending_edit: false,
    };
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    output.lock().unwrap().clear();
    hooks.pending_edit = true;
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    let display = output.lock().unwrap().clone();
    assert!(
        display.contains("> x"),
        "the queued edit must redraw before the poll waits: {display:?}"
    );
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"x".to_vec()))
    );
}

#[test]
fn external_edits_cancel_history_search() {
    for idle in [false, true] {
        let mut editor = editor(24);
        editor.history_mut().push("previous needle");
        editor.history_mut().reset_cursor();
        let output = editor.terminal_mut().capture_output();
        let mut hooks = IdleEdit { accept: false };
        let mut read = editor
            .start_read_line(Prompt::new("event> "), &mut hooks)
            .unwrap();
        assert_eq!(
            read.feed(bytes(b"draft\x12need"), &mut hooks).unwrap(),
            Poll::Pending
        );
        assert!(output.lock().unwrap().contains("`need': previous needle"));
        output.lock().unwrap().clear();
        replace_externally(&mut read, &mut hooks, idle);
        let display = output.lock().unwrap().clone();
        let accepted = read.feed(bytes(b"\x07!\r"), &mut hooks).unwrap();
        assert_eq!(
            accepted,
            Poll::Ready(ReadlineResult::Line(b"idle!".to_vec())),
            "idle={idle}, display={display:?}"
        );
        assert!(
            display.contains("event> idle"),
            "idle={idle}, display={display:?}"
        );
    }
}

#[test]
fn external_edits_end_yank_cycles() {
    for idle in [false, true] {
        for (start, yanked, resume, expected) in [
            (b"\x1b.".as_slice(), b"new", b"\x1b.", b"idlenew".as_slice()),
            (b"cut\x01\x0b\x19", b"cut", b"\x1by", b"idle"),
        ] {
            let mut editor = editor(24);
            editor.history_mut().push("echo old");
            editor.history_mut().push("echo new");
            editor.history_mut().reset_cursor();
            let mut hooks = IdleEdit { accept: false };
            let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
            assert_eq!(read.feed(bytes(start), &mut hooks).unwrap(), Poll::Pending);
            assert_eq!(read.snapshot().unwrap().line, yanked);
            replace_externally(&mut read, &mut hooks, idle);
            assert_eq!(read.feed(bytes(resume), &mut hooks).unwrap(), Poll::Pending);
            assert_eq!(read.snapshot().unwrap().line, expected, "idle={idle}");
        }
    }
}

#[test]
fn hook_register_undo_edit_validates_in_queue_order() {
    struct Order;
    impl Hooks for Order {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            let line = |text: &[u8]| Edit {
                line: Some(text.to_vec()),
                point: Some(text.len()),
                ..Edit::default()
            };
            editor.apply_edit(line(b"baseX"));
            editor.register_undo_edit(4, b"X", b"");
            editor.apply_edit(line(b"baseXtail"));
            editor.undo();
            editor.undo();
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            let snapshot = editor.snapshot();
            assert_eq!((snapshot.line, snapshot.point), (&b"base"[..], 4));
            editor.register_undo_edit(4, b"", b"!");
            editor.register_undo_edit(5, b"", b"?");
            editor.register_undo_edit(usize::MAX, b"X", b"");
            editor.register_undo_edit(0, b"B", b"");
            editor.register_undo_edit(0, b"", b"");
            editor.undo();
        }
    }

    let mut editor = editor(24);
    let read = editor.start_read_line(Prompt::new(""), &mut Order).unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"base!");
}

#[test]
fn hook_bells_bracket_the_initial_render() {
    struct Bell;
    impl Hooks for Bell {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit_group([Edit {
                line: Some(b"abc".to_vec()),
                ..Edit::default()
            }]);
            editor.ring_bell();
        }
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.ring_bell();
        }
    }

    let render = |style: &str| {
        let mut editor = editor(24);
        editor
            .load_inputrc_str(&format!("set bell-style {style}"))
            .unwrap();
        let output = editor.terminal_mut().capture_output();
        let read = editor
            .start_read_line(Prompt::new("> "), &mut Bell)
            .unwrap();
        let draft = read.snapshot().unwrap();
        assert_eq!(draft.line, b"abc");
        assert_eq!(draft.undo_list.len(), 1);
        output.lock().unwrap().clone()
    };
    let silent = render("none");
    assert!(silent.contains("> abc"));
    assert!(!silent.contains('\x07'));
    let flash = "\x1b[?5h\x1b[?5l";
    assert_eq!(render("visible"), format!("{flash}{silent}{flash}"));
}

#[test]
fn hook_register_undo_edit_and_bell_preserve_search() {
    struct Undo;
    impl Hooks for Undo {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            editor.apply_edit(Edit::default());
            editor.apply_edit_group([]);
            editor.apply_edit_group([Edit::default()]);
            editor.insert_text(b"");
            editor.undo(); // Empty stack: ring once.
            editor.ring_bell();
            editor.register_undo_edit(0, b"previous", b"next");
        }
    }

    let mut editor = editor(24);
    editor.history_mut().push("previous needle");
    editor.history_mut().reset_cursor();
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut Undo)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x12need"), &mut Undo).unwrap(),
        Poll::Pending
    );
    output.lock().unwrap().clear();
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(read.poll(&mut Undo).unwrap(), Poll::Pending);
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.search_mode,
        ReadLineSearchMode::Incremental
    );
    assert_eq!(read.snapshot().unwrap().undo_list.len(), 1);
    assert_eq!(*output.lock().unwrap(), "\x07\x07");
}

#[test]
fn hook_undo_follows_edit_order_and_redraws_before_acceptance() {
    fn line(text: &str) -> Edit {
        Edit {
            line: Some(text.as_bytes().to_vec()),
            ..Edit::default()
        }
    }

    struct Undo;
    impl Hooks for Undo {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.undo(); // Empty stack: ring before applying the edits.
            editor.apply_edit(line("base"));
            editor.apply_edit_group([line("baseAB"), Edit::default(), line("baseABCD")]);
            editor.apply_edit(line("discard"));
            editor.undo();
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit_group([line("temp"), line("remove")]);
            editor.undo();
            editor.undo();
            assert_eq!(editor.snapshot().line, b"baseABCD");
        }

        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            assert_eq!(editor.snapshot().line, b"base");
            editor.apply_edit_group([line("idle"), line("idle draft")]);
            editor.undo();
            editor.undo();
            editor.accept_line();
        }
    }

    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut Undo)
        .unwrap();
    assert_eq!(output.lock().unwrap().matches('\x07').count(), 1);
    assert!(output.lock().unwrap().contains("> base"));
    output.lock().unwrap().clear();
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(
        read.poll(&mut Undo).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
    assert!(output.lock().unwrap().contains("> "));
}

#[test]
fn hook_undo_boundaries_separate_insert_text_from_typing() {
    struct Boundary(fn(&mut StartupEditor<'_>, Edit));
    impl Hooks for Boundary {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.insert_text(b"a");
            (self.0)(
                editor,
                Edit {
                    line: Some(b"AB".to_vec()),
                    point: Some(2),
                    ..Edit::default()
                },
            );
        }
    }

    for (mut hooks, draft, previous) in [
        (
            Boundary(|e, edit| e.apply_edit_group([edit])),
            &b"AB"[..],
            &b"a"[..],
        ),
        (Boundary(|e, edit| e.apply_edit(edit)), b"AB", b"a"),
        (
            Boundary(|e, _| e.register_undo_edit(0, b"a", b"b")),
            b"a",
            b"b",
        ),
    ] {
        let mut editor = editor(24);
        let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
        assert_eq!(
            read.feed(bytes(b"x\x1f"), &mut hooks).unwrap(),
            Poll::Pending
        );
        let snapshot = read.snapshot().unwrap();
        assert_eq!((snapshot.line, snapshot.point), (draft, draft.len()));
        assert_eq!(
            read.feed(bytes(b"\x1f"), &mut hooks).unwrap(),
            Poll::Pending
        );
        assert_eq!(read.snapshot().unwrap().line, previous);
    }
}

#[test]
fn hook_insert_text_groups_a_following_byte_only_below_twenty_bytes() {
    struct Insert(usize);
    impl Hooks for Insert {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"bab".to_vec()),
                point: Some(1),
                ..Edit::default()
            });
            editor.insert_text(&[b'a'; 20][..self.0]);
        }
    }

    for (len, keys, retained) in [(19, &b"x\x1f"[..], 0), (20, b"x\x1f", 20), (20, b"\x1f", 0)] {
        let mut editor = editor(24);
        let mut hooks = Insert(len);
        let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
        assert_eq!(read.feed(bytes(keys), &mut hooks).unwrap(), Poll::Pending);
        let draft = read.snapshot().unwrap();
        assert_eq!(draft.point, 1 + retained);
        assert_eq!(
            draft.line,
            format!("b{}ab", "a".repeat(retained)).as_bytes()
        );
    }
}

#[test]
fn hook_insert_text_uses_the_queued_byte_point_and_undo_order() {
    struct Insert;
    impl Hooks for Insert {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"ab".to_vec()),
                point: Some(1),
                ..Edit::default()
            });
            editor.insert_text(b"\xffX");
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            let draft = editor.snapshot();
            assert_eq!(draft.line, b"a\xffXb");
            assert_eq!(draft.point, 3);
            editor.undo();
            editor.insert_text(b"\xfeY");
        }

        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            editor.undo();
            editor.insert_text(b"discard");
            editor.undo();
            editor.insert_text(b"\xff!");
            assert_eq!(editor.snapshot().line, b"a\xfeYb");
            editor.accept_line();
        }
    }

    let mut editor = editor(24);
    let mut read = editor
        .start_read_line(Prompt::new(""), &mut Insert)
        .unwrap();
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(
        read.poll(&mut Insert).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"a\xff!b".to_vec()))
    );
}

#[test]
fn hook_grouped_inserts_undo_as_one_step_in_startup_and_preinput() {
    fn line(text: &str) -> Edit {
        Edit {
            line: Some(text.as_bytes().to_vec()),
            point: Some(text.len()),
            ..Edit::default()
        }
    }

    #[derive(Clone, Copy)]
    enum Moment {
        StartupGrouped,
        StartupUngrouped,
        PreInputGrouped,
        PreInputUngrouped,
    }

    struct Grouped(Moment);
    impl Hooks for Grouped {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            if let Moment::StartupGrouped = self.0 {
                // Mirrors the pinned GNU 8.3-p6 probe's startup_group stage:
                // base ungrouped, AB and CD as one group, one undo clears the group.
                editor.apply_edit(line("base"));
                editor.apply_edit_group([line("baseAB"), line("baseABCD")]);
                editor.undo();
            }
            if let Moment::StartupUngrouped = self.0 {
                // Ungrouped control: the same inserts without grouping clear one insert.
                editor.apply_edit(line("base"));
                editor.apply_edit(line("baseAB"));
                editor.apply_edit(line("baseABCD"));
                editor.undo();
            }
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            match self.0 {
                Moment::StartupGrouped => {
                    assert_eq!(editor.snapshot().line, b"base");
                    assert_eq!(editor.snapshot().point, 4);
                }
                Moment::StartupUngrouped => {
                    assert_eq!(editor.snapshot().line, b"baseAB");
                    assert_eq!(editor.snapshot().point, 6);
                }
                Moment::PreInputGrouped => {
                    editor.apply_edit(line("base"));
                    editor.apply_edit_group([line("baseAB"), line("baseABCD")]);
                    editor.undo();
                }
                Moment::PreInputUngrouped => {
                    editor.apply_edit(line("base"));
                    editor.apply_edit(line("baseAB"));
                    editor.apply_edit(line("baseABCD"));
                    editor.undo();
                }
            }
        }
    }

    for (moment, expected) in [
        (Moment::StartupGrouped, &b"base"[..]),
        (Moment::StartupUngrouped, &b"baseAB"[..]),
        (Moment::PreInputGrouped, &b"base"[..]),
        (Moment::PreInputUngrouped, &b"baseAB"[..]),
    ] {
        let mut editor = editor(24);
        let mut hooks = Grouped(moment);
        let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
        let (draft_line, draft_point) = {
            let draft = read.snapshot().unwrap();
            (draft.line.to_vec(), draft.point)
        };
        assert_eq!(
            read.feed(bytes(b"\r"), &mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(expected.to_vec()))
        );
        let accepted_point = match expected {
            b"base" => 4,
            _ => 6,
        };
        assert_eq!(draft_line, expected);
        assert_eq!(draft_point, accepted_point);
    }
}

#[test]
fn hook_grouped_inserts_undo_as_one_step_in_event_hook() {
    fn line(text: &str) -> Edit {
        Edit {
            line: Some(text.as_bytes().to_vec()),
            point: Some(text.len()),
            ..Edit::default()
        }
    }

    struct Grouped(bool);
    impl Hooks for Grouped {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            if self.0 {
                editor.apply_edit(line("base"));
                editor.apply_edit_group([line("baseAB"), line("baseABCD")]);
            } else {
                editor.apply_edit(line("base"));
                editor.apply_edit(line("baseAB"));
                editor.apply_edit(line("baseABCD"));
            }
            editor.undo();
            editor.accept_line();
        }
    }

    for (grouped, expected) in [(true, &b"base"[..]), (false, &b"baseAB"[..])] {
        let mut editor = editor(24);
        let mut hooks = Grouped(grouped);
        let mut read = editor.start_read_line(Prompt::new(""), &mut hooks).unwrap();
        std::thread::sleep(read.next_timeout().unwrap());
        assert_eq!(
            read.poll(&mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(expected.to_vec()))
        );
    }
}

#[test]
fn idle_edit_redraws_before_input_and_can_finish_the_poll() {
    for accept in [false, true] {
        let mut editor = editor(24);
        let output = editor.terminal_mut().capture_output();
        let mut hooks = IdleEdit { accept };
        let mut read = editor
            .start_read_line(Prompt::new("old> "), &mut hooks)
            .unwrap();
        std::thread::sleep(read.next_timeout().unwrap());
        let result = read.poll(&mut hooks).unwrap();
        assert!(output.lock().unwrap().contains("event> idle"));
        if accept {
            assert_eq!(result, Poll::Ready(ReadlineResult::Line(b"idle".to_vec())));
        } else {
            assert_eq!(result, Poll::Pending);
            assert_eq!(
                read.feed(bytes(b"\x01ab\r"), &mut hooks).unwrap(),
                Poll::Ready(ReadlineResult::Line(b"idleQQab".to_vec()))
            );
        }
        assert!(read.snapshot().is_none());
        drop(read);
        assert_eq!(editor.terminal().restores, 1);
    }
}

#[test]
fn blocking_idle_acceptance_needs_no_further_terminal_read() {
    let mut editor = editor(24);
    let terminal = editor.terminal_mut();
    terminal.reject_reads = false;
    let mut waited = false;
    terminal.read_from = Some(Mutex::new(Box::new(move |timeout| {
        assert!(!waited, "read again after idle acceptance");
        waited = true;
        std::thread::sleep(timeout.unwrap());
        TerminalEvent::Timeout
    })));
    let result = editor
        .read_line(Prompt::new("old> "), &mut IdleEdit { accept: true })
        .unwrap();
    assert_eq!(result, ReadlineResult::Line(b"idle".to_vec()));
}

#[test]
fn blocking_read_wakes_for_idle_hooks_without_a_read_deadline() {
    const INTERVAL: Duration = Duration::from_millis(5);
    struct IdleHook {
        calls: Vec<&'static str>,
    }
    impl Hooks for IdleHook {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(INTERVAL)
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            self.calls.push("idle");
            if self.calls.len() == 2 {
                editor.queue_input(b"ready\x0f\r");
            }
        }

        fn input_available_hook(&mut self, _: &mut HookEditor<'_>) {
            self.calls.push("input");
        }

        fn on_command(&mut self, _: CommandContext<'_>, _: &mut CommandEditor) {
            self.calls.push("command");
        }

        fn timeout_event_hook(&mut self, kind: TimeoutEvent, _: &mut HookEditor<'_>) {
            panic!("idle wakeup is not an editor timeout: {kind:?}");
        }
    }

    let mut terminal = MemoryTerminal::with_events(Vec::new());
    let mut waits = 0;
    terminal.read_from = Some(Mutex::new(Box::new(move |timeout| {
        let timeout = timeout.expect("idle hook must set a finite wait");
        assert!(timeout <= INTERVAL);
        waits += 1;
        assert!(waits <= 8, "idle callbacks failed to supply input");
        std::thread::sleep(timeout);
        TerminalEvent::Timeout
    })));
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        keyseq_timeout_ms: 0,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "observe-dispatch")
        .unwrap();
    let mut hooks = IdleHook { calls: Vec::new() };
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"ready".to_vec())
    );
    assert_eq!(hooks.calls, ["idle", "idle", "input", "command"]);
}

#[test]
fn blocking_signal_poll_wait_is_not_a_key_sequence_timeout() {
    const WAIT: Duration = Duration::from_millis(1);
    let mut terminal = MemoryTerminal::with_events(Vec::new());
    let mut events = [TerminalEvent::Timeout, bytes(b"ready\r")].into_iter();
    terminal.read_from = Some(Mutex::new(Box::new(move |timeout| {
        assert_eq!(timeout, Some(WAIT));
        let event = events.next().expect("read should finish on ready input");
        if event == TerminalEvent::Timeout {
            std::thread::sleep(WAIT);
        }
        event
    })));
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        keyseq_timeout_ms: 1,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let mut hooks = Notifications::default();
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut hooks).unwrap(),
        ReadlineResult::Line(b"ready".to_vec())
    );
    assert!(hooks.timeouts.is_empty());
}

#[test]
fn session_polls_idle_hooks_at_the_interval_sampled_after_startup() {
    struct IdleHook {
        interval: Duration,
        initialized: bool,
        samples: Cell<usize>,
        ticks: usize,
    }
    impl Hooks for IdleHook {
        fn pre_input(&mut self, _editor: &mut StartupEditor<'_>) {
            self.initialized = true;
        }

        fn event_hook_interval(&self) -> Option<Duration> {
            assert!(self.initialized);
            self.samples.set(self.samples.get() + 1);
            Some(self.interval)
        }

        fn event_hook(&mut self, _: &mut EventEditor<'_>) {
            self.ticks += 1;
        }
    }

    let mut editor = editor(24);
    let mut hooks = IdleHook {
        interval: Duration::MAX,
        initialized: false,
        samples: Cell::new(0),
        ticks: 0,
    };
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    hooks.interval = Duration::from_millis(5);
    assert!(read.next_timeout().unwrap() > Duration::from_secs(60));
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(hooks.ticks, 0);
    drop(read);

    hooks.initialized = false;
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    let wait = read.next_timeout().unwrap();
    assert!(wait <= hooks.interval);
    std::thread::sleep(wait + hooks.interval * 2);
    assert_eq!(read.next_timeout(), Some(Duration::ZERO));
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(hooks.ticks, 1, "missed ticks must not replay");
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(
        read.feed(bytes(b"ready\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"ready".to_vec()))
    );
    assert_eq!(hooks.ticks, 1, "ready input must precede idle work");
    assert_eq!(hooks.samples.get(), 2);
    assert_eq!(read.next_timeout(), None);
}

#[test]
fn startup_can_disable_initial_zero_idle_interval() {
    struct Disabled;
    impl Hooks for Disabled {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::ZERO)
        }
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.set_event_hook_interval(None);
        }
        fn event_hook(&mut self, _: &mut EventEditor<'_>) {
            panic!("startup disabled idle callbacks");
        }
    }
    let mut editor = editor(24);
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut Disabled)
        .unwrap();
    assert_eq!(read.next_timeout(), None);
    assert_eq!(read.poll(&mut Disabled).unwrap(), Poll::Pending);
}

#[test]
fn zero_idle_polls_once_per_call_and_restores_terminal() {
    struct Idle(usize);
    impl Hooks for Idle {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::ZERO)
        }
        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            self.0 += 1;
            assert!(self.0 <= 2);
            if self.0 == 2 {
                assert_eq!(editor.set_event_hook_interval(None), Some(Duration::ZERO));
                assert_eq!(editor.event_hook_interval(), None);
            }
        }
        fn input_available_hook(&mut self, editor: &mut HookEditor<'_>) {
            assert_eq!(editor.set_event_hook_interval(Some(Duration::ZERO)), None);
        }
    }
    let mut editor = editor(24);
    let mut hooks = Idle(0);
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    for tick in 1..=2 {
        assert_eq!(read.next_timeout(), Some(Duration::ZERO));
        assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
        assert_eq!(hooks.0, tick);
    }
    assert_eq!(read.next_timeout(), None);
    assert_eq!(read.feed(bytes(b"x"), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(read.next_timeout(), Some(Duration::ZERO));
    read.set_deadline(Some(Instant::now())).unwrap();
    assert_eq!(
        read.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::TimedOut)
    );
    drop(read);
    assert!(editor.terminal().out.ends_with("\r\n"));
    assert_eq!(editor.terminal().restores, 1);
}

#[test]
fn sigint_skips_signal_notification_without_changing_policy() {
    let mut editor = editor(24);
    let mut hooks = Notifications::default();
    editor.set_sigint_policy(SigintPolicy::Continue);
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(TerminalEvent::Signal(libc::SIGINT), &mut hooks)
            .unwrap(),
        Poll::Pending
    );
    assert!(hooks.signals.is_empty());
    assert_eq!(
        read.feed(bytes(b"continue\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"continue".to_vec()))
    );
    drop(read);

    editor.set_sigint_policy(SigintPolicy::Interrupted);
    hooks.pending_signal = Some(libc::SIGINT);
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Interrupted)
    );
    assert!(hooks.signals.is_empty());
}

#[test]
fn zero_duration_blocking_timeout_finalizes_the_prompt() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    pin_terminal_defaults(&mut editor);

    struct Deadline;
    impl Hooks for Deadline {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"draft".to_vec()),
                point: Some(4),
                mark: None,
            });
        }

        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::ReadDeadline);
            assert_eq!(editor.timeout_remaining(), Some(Duration::ZERO));
            editor.insert_text(b"!");
            let entry = editor.snapshot();
            assert_eq!((entry.line, entry.point), (&b"draft"[..], 4));
            editor.queue_input(b"next\r");
        }
    }
    editor.set_redisplay_callback(|ctx, mut io| {
        io.write(&format!(
            "{}:{}",
            std::str::from_utf8(ctx.line).unwrap(),
            ctx.point
        ))?;
        Ok(readline::RedisplayFrame::single_line())
    });
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut Deadline
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    assert!(editor.terminal().out.ends_with("draf!t:5\r\n"));
    assert!(editor.history().entries().is_empty());
    assert_eq!(editor.terminal().restores, 1);
    assert_eq!(
        editor.read_line(Prompt::new(""), &mut ()).unwrap(),
        ReadlineResult::Line(b"next".to_vec())
    );
}

#[test]
fn read_deadline_hook_refuses_completion_invocation() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .load_inputrc_str("set completion-query-items 1")
        .unwrap();
    struct Deadline {
        complete_calls: usize,
    }
    impl Hooks for Deadline {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"a".to_vec()),
                point: Some(1),
                mark: None,
            });
        }
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::ReadDeadline);
            assert!(editor.invoke_named_command("possible-completions", 1));
            // Point is at end of line, so this name takes its listing branch.
            assert!(editor.invoke_named_command("delete-char-or-list", 1));
        }
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.complete_calls += 1;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: ["alpha", "apricot"]
                    .into_iter()
                    .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
                    .collect(),
                ..Default::default()
            })
        }
    }
    let mut hooks = Deadline { complete_calls: 0 };
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut hooks
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    // Invoked completions still dispatch and generate at the deadline; only
    // their listing display is suppressed, so no confirmation starts.
    assert_eq!(hooks.complete_calls, 2);
    assert!(
        !editor.terminal().out.contains("Display all"),
        "suppressed listing must not prompt: {:?}",
        editor.terminal().out
    );
}

#[test]
fn read_deadline_hook_preserves_noninteractive_completion() {
    // Export lists through terminal writes, not the confirmation/pager
    // display, so a deadline invocation still generates and exports.
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    struct ExportDeadline {
        complete_calls: usize,
    }
    impl Hooks for ExportDeadline {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"a".to_vec()),
                point: Some(1),
                mark: None,
            });
        }
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::ReadDeadline);
            assert!(editor.invoke_named_command("export-completions", 1));
        }
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.complete_calls += 1;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: ["alpha", "apricot"]
                    .into_iter()
                    .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
                    .collect(),
                ..Default::default()
            })
        }
    }
    let mut hooks = ExportDeadline { complete_calls: 0 };
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut hooks
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    assert_eq!(hooks.complete_calls, 1);
    assert!(
        editor.terminal().out.contains("alpha") && editor.terminal().out.contains("apricot"),
        "export must still write candidates at ReadDeadline: {:?}",
        editor.terminal().out
    );

    // A single-match `complete` inserts into the draft without starting a
    // listing, so the deadline invocation still applies it.
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    struct SingleDeadline {
        complete_calls: usize,
    }
    impl Hooks for SingleDeadline {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"a".to_vec()),
                point: Some(1),
                mark: None,
            });
        }
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::ReadDeadline);
            assert!(editor.invoke_named_command("complete", 1));
        }
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.complete_calls += 1;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: vec![CompletionCandidate::plain(b"alpha".to_vec())],
                ..Default::default()
            })
        }
    }
    editor.set_redisplay_callback(|ctx, mut io| {
        io.write(&format!(
            "{}:{}",
            std::str::from_utf8(ctx.line).unwrap(),
            ctx.point
        ))?;
        Ok(readline::RedisplayFrame::single_line())
    });
    let mut hooks = SingleDeadline { complete_calls: 0 };
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut hooks
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    assert_eq!(hooks.complete_calls, 1);
    assert!(
        editor.terminal().out.contains("alpha"),
        "single-match insertion must apply at ReadDeadline: {:?}",
        editor.terminal().out
    );
}

#[test]
fn read_deadline_hook_preserves_noninteractive_invocation() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    pin_terminal_defaults(&mut editor);
    struct Deadline;
    impl Hooks for Deadline {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"ab".to_vec()),
                point: Some(2),
                mark: None,
            });
        }
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::ReadDeadline);
            assert!(editor.invoke_named_command("backward-char", 1));
        }
    }
    editor.set_redisplay_callback(|ctx, mut io| {
        io.write(&format!(
            "{}:{}",
            std::str::from_utf8(ctx.line).unwrap(),
            ctx.point
        ))?;
        Ok(readline::RedisplayFrame::single_line())
    });
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut Deadline
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    assert!(
        editor.terminal().out.ends_with("ab:1\r\n"),
        "backward-char must dispatch at ReadDeadline: {:?}",
        editor.terminal().out
    );
}

#[test]
fn key_sequence_hook_allows_completion_invocation() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set keyseq-timeout 1\n\"ab\": accept-line\nset completion-query-items 1")
        .unwrap();
    struct KeySeq {
        complete_calls: usize,
    }
    impl Hooks for KeySeq {
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::KeySequence);
            assert!(editor.invoke_named_command("possible-completions", 1));
        }
        fn complete(
            &mut self,
            _: CompletionRequest,
            _: &mut HookEditor<'_>,
        ) -> Option<CompletionResponse> {
            self.complete_calls += 1;
            Some(CompletionResponse {
                common_prefix: None,
                candidates: ["alpha", "apricot"]
                    .into_iter()
                    .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
                    .collect(),
                ..Default::default()
            })
        }
    }
    let mut hooks = KeySeq { complete_calls: 0 };
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(read.feed(bytes(b"a"), &mut hooks).unwrap(), Poll::Pending);
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(
        read.feed(TerminalEvent::Timeout, &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(hooks.complete_calls, 1);
    assert!(
        output
            .lock()
            .unwrap()
            .contains("Display all 2 possibilities? (y or n)"),
        "KeySequence completion must prompt: {:?}",
        output.lock().unwrap().clone()
    );
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.completion_prompt,
        ReadLineCompletionPrompt::Confirmation
    );
    assert_eq!(read.feed(bytes(b"n"), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.completion_prompt,
        ReadLineCompletionPrompt::None
    );
    assert!(matches!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(_))
    ));
}

#[test]
fn unrepresentable_blocking_timeout_reports_invalid_input_and_cleans_up() {
    if Instant::now().checked_add(Duration::MAX).is_some() {
        return;
    }
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    let error = editor
        .read_line_with(
            Prompt::new("timed> "),
            ReadOptions::default().with_timeout(Duration::MAX),
            &mut (),
        )
        .unwrap_err();
    assert!(matches!(
        error,
        ReadlineError::Io(ref error) if error.kind() == io::ErrorKind::InvalidInput
    ));
    assert_eq!(editor.terminal().restores, 1);
}

#[test]
fn blocking_timeout_accepts_input_before_expiration() {
    let terminal = MemoryTerminal::with_events(vec![bytes(b"ready\r")]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::from_secs(1)),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(b"ready".to_vec())
    );
}

#[test]
fn session_deadline_is_reported_and_can_be_cleared() {
    let mut editor = editor(24);
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(read.next_timeout(), None);
    let checkpoint = read.save_state().unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    read.set_deadline(Some(deadline)).unwrap();
    read.restore_state(checkpoint).unwrap();
    let timeout = read.next_timeout().unwrap();
    assert!(timeout <= Duration::from_secs(120));

    read.set_deadline(None).unwrap();
    assert_eq!(read.next_timeout(), None);
    assert_eq!(read.poll(&mut ()).unwrap(), Poll::Pending);
}

#[test]
fn session_deadline_preempts_late_input_and_preserves_it_for_the_next_read() {
    let mut editor = editor(24);
    let mut hooks = Notifications::default();
    let mut read = editor
        .start_read_line(Prompt::new("old> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"abandoned"), &mut hooks).unwrap(),
        Poll::Pending
    );
    read.set_deadline(Some(Instant::now() - Duration::from_secs(1)))
        .unwrap();
    assert_eq!(read.next_timeout(), Some(Duration::ZERO));
    assert_eq!(
        read.feed(bytes(b"later"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::TimedOut)
    );
    assert!(read.snapshot().is_none());
    assert!(read.poll(&mut hooks).is_err());
    assert_eq!(hooks.timeouts, [TimeoutEvent::ReadDeadline]);
    drop(read);
    assert!(editor.history().entries().is_empty());

    let mut next = editor
        .start_read_line(Prompt::new("fresh> "), &mut hooks)
        .unwrap();
    assert_eq!(next.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(next.snapshot().unwrap().line, b"later");
    assert_eq!(
        next.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"later".to_vec()))
    );
    drop(next);

    let output = &editor.terminal().out;
    let abandoned = output.find("old> abandoned").unwrap();
    let fresh = abandoned + output[abandoned..].find("fresh> ").unwrap();
    assert!(
        output[abandoned..fresh].contains("\r\n"),
        "timed-out display was not finalized before the next prompt: {output:?}"
    );
    assert!(
        editor
            .history()
            .entries()
            .iter()
            .all(|entry| entry.line() != "abandoned")
    );
}

#[test]
fn session_deadline_finalizes_wrapped_display_before_the_next_prompt() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 8;
    let abandoned = "x".repeat(20);
    let mut read = editor
        .start_read_line(Prompt::new("old> "), &mut ())
        .unwrap();
    assert_eq!(
        read.feed(bytes(abandoned.as_bytes()), &mut ()).unwrap(),
        Poll::Pending
    );
    read.set_deadline(Some(Instant::now() - Duration::from_secs(1)))
        .unwrap();
    assert_eq!(
        read.poll(&mut ()).unwrap(),
        Poll::Ready(ReadlineResult::TimedOut)
    );
    drop(read);

    let next = editor
        .start_read_line(Prompt::new("fresh> "), &mut ())
        .unwrap();
    drop(next);
    assert_clean_row_before_prompt(
        &editor.terminal().out,
        &format!("old> {abandoned}"),
        "fresh> ",
    );
}

#[test]
fn session_deadline_finalizes_completion_prompts_before_the_next_prompt() {
    for pager in [false, true] {
        let mut editor = completion_editor();
        let mut hooks = Completions;
        let mut read = editor
            .start_read_line(Prompt::new("old> "), &mut hooks)
            .unwrap();
        assert_eq!(
            read.feed(bytes(b"\x1b?"), &mut hooks).unwrap(),
            Poll::Pending
        );
        if pager {
            assert_eq!(read.feed(bytes(b"y"), &mut hooks).unwrap(), Poll::Pending);
        }
        let rendered = if pager {
            "--More--"
        } else {
            "Display all 2 possibilities? (y or n)"
        };
        read.set_deadline(Some(Instant::now() - Duration::from_secs(1)))
            .unwrap();
        assert_eq!(
            read.poll(&mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::TimedOut)
        );
        drop(read);
        assert!(editor.terminal().out.contains(rendered));

        let next = editor
            .start_read_line(Prompt::new("fresh> "), &mut hooks)
            .unwrap();
        drop(next);
        assert_clean_row_before_prompt(&editor.terminal().out, rendered, "fresh> ");
    }
}

#[test]
fn session_deadline_and_partial_key_timeout_report_the_nearest_wait() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set keyseq-timeout 3600000\n\"\\eX\": accept-line")
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"\x1b"), &mut ()).unwrap(), Poll::Pending);
    let key_timeout = read.next_timeout().unwrap();
    assert!(key_timeout <= Duration::from_secs(3600));

    read.set_deadline(Some(Instant::now() + Duration::from_secs(600)))
        .unwrap();
    assert!(read.next_timeout().unwrap() < Duration::from_secs(3600));
    read.set_deadline(Some(Instant::now() + Duration::from_secs(7200)))
        .unwrap();
    assert!(read.next_timeout().unwrap() <= key_timeout);
    assert_eq!(
        read.feed(bytes(b"X"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
}

#[test]
fn host_prompt_update_preserves_partial_key_and_its_deadline() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set keyseq-timeout 60000\n\"\\eX\": accept-line")
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(read.feed(bytes(b"\x1b"), &mut ()).unwrap(), Poll::Pending);
    let before = read.next_timeout().unwrap();
    read.set_prompt(Prompt::new("async> ")).unwrap();
    assert!(read.next_timeout().is_some_and(|after| after <= before));
    assert_eq!(
        read.feed(bytes(b"X"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
    drop(read);
    assert!(editor.terminal().out.contains("async> "));
}

#[test]
fn failed_host_prompt_redraw_ends_the_session_and_restores_terminal_modes() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 4;
    editor.terminal_mut().fail_on_write = Some("\r\n");
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert!(matches!(
        read.set_prompt(Prompt::new("abcd")),
        Err(ReadlineError::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe
    ));
    assert!(read.snapshot().is_none());
    assert!(read.poll(&mut ()).is_err());
    drop(read);
    assert_eq!(editor.terminal().restores, 1);
}

#[test]
fn host_edit_sets_raw_line_point_and_mark_and_cancels_a_partial_key() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set keyseq-timeout 60000\n\"\\eX\": accept-line")
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"\x1b"), &mut ()).unwrap(), Poll::Pending);
    assert!(read.next_timeout().is_some());
    // An empty edit is a no-op and does not discard the pending sequence.
    read.apply_edit(Edit::default()).unwrap();
    assert!(read.next_timeout().is_some());

    read.apply_edit(Edit {
        line: Some(b"\xffab".to_vec()),
        point: Some(1),
        mark: Some(Some(2)),
    })
    .unwrap();
    assert!(matches!(
        read.snapshot(),
        Some(ReadLineSnapshot {
            line: b"\xffab",
            point: 1,
            mark: Some(2),
            editing_mode: EditingMode::Emacs,
            keymap: &KeyMapName::EmacsStandard,
            executing_key_sequence: b"",
            pending_key_sequence: b"",
            ..
        })
    ));
    assert_eq!(read.next_timeout(), None);
    assert_eq!(
        read.feed(bytes(b"X\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"\xffXab".to_vec()))
    );
    assert!(read.apply_edit(Edit::default()).is_err());
}

#[test]
fn host_edit_is_one_undo_group_between_typed_edits() {
    let mut editor = editor(24);
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"before"), &mut ()).unwrap(), Poll::Pending);
    read.apply_edit(Edit {
        line: Some(b"host".to_vec()),
        ..Edit::default()
    })
    .unwrap();
    assert_eq!(read.feed(bytes(b"!\x1f"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"host");
    assert_eq!(read.feed(bytes(b"\x1f"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"before");
    assert_eq!(read.feed(bytes(b"\x1f"), &mut ()).unwrap(), Poll::Pending);
    assert!(read.snapshot().unwrap().line.is_empty());
}

#[test]
fn host_edit_group_commits_one_raw_diff_between_separate_edits() {
    let mut editor = editor(24);
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"abc!"), &mut ()).unwrap(), Poll::Pending);
    assert!(read.snapshot().unwrap().undo_list.is_empty());
    read.apply_edit_group([]).unwrap();
    read.apply_edit_group([Edit::default(), Edit::default()])
        .unwrap();
    assert!(read.snapshot().unwrap().undo_list.is_empty());

    read.apply_edit_group([
        Edit::default(),
        Edit {
            line: Some(b"aXc!".to_vec()),
            mark: Some(Some(1)),
            ..Edit::default()
        },
        Edit {
            line: Some(b"aX\xff!".to_vec()),
            point: Some(2),
            ..Edit::default()
        },
    ])
    .unwrap();
    let snapshot = read.snapshot().unwrap();
    assert_eq!(
        (snapshot.line, snapshot.point, snapshot.mark),
        (&b"aX\xff!"[..], 2, Some(1))
    );
    let [typed, group]: &[UndoRecord] = snapshot.undo_list else {
        panic!("expected one entry for typing and one for the group");
    };
    assert_eq!(typed.removed_bytes(), b"abc!");
    assert_eq!(typed.restored_point(), Some(0));
    assert_eq!(group.start(), 1);
    assert_eq!(group.restored_bytes(), b"bc");
    assert_eq!(group.removed_bytes(), b"X\xff");
    assert_eq!(group.restored_point(), None);

    read.apply_edit_group([Edit {
        point: Some(0),
        mark: Some(None),
        ..Edit::default()
    }])
    .unwrap();
    let snapshot = read.snapshot().unwrap();
    assert_eq!(
        (snapshot.point, snapshot.mark, snapshot.undo_list.len()),
        (0, None, 2)
    );

    read.apply_edit(Edit {
        line: Some(b"after".to_vec()),
        ..Edit::default()
    })
    .unwrap();
    assert_eq!(read.snapshot().unwrap().undo_list.len(), 3);
    for (expected, remaining) in [(&b"aX\xff!"[..], 2), (b"abc!", 1), (b"", 0)] {
        assert_eq!(read.feed(bytes(b"\x1f"), &mut ()).unwrap(), Poll::Pending);
        let snapshot = read.snapshot().unwrap();
        assert_eq!(snapshot.line, expected);
        assert_eq!(snapshot.undo_list.len(), remaining);
    }
    assert_eq!(read.snapshot().unwrap().point, 0);
}

#[test]
fn vi_redo_rejects_a_recursive_binding_and_resumes_typed_input() {
    let mut editor = editor_with_mode(24, EditingMode::Vi);
    let mut read = editor.start_read_line(Prompt::new(""), &mut ()).unwrap();
    assert_eq!(
        read.feed(bytes(b"abc\x1b0x"), &mut ()).unwrap(),
        Poll::Pending
    );
    read.with_configuration(|config| {
        config.bind_api().apply_line(r#""x": vi-redo"#).unwrap();
    })
    .unwrap();
    assert_eq!(
        read.feed(bytes(b".iZ\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"Zbc".to_vec()))
    );
}

#[test]
fn host_edit_group_keeps_its_undo_boundary_on_history_recall_in_vi() {
    let mut editor = editor_with_mode(24, EditingMode::Vi);
    editor.history_mut().push("old");
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.feed(bytes(b"\x1bk"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"old");
    read.apply_edit_group([b"odd".as_slice(), b"ox"].map(|line| Edit {
        line: Some(line.to_vec()),
        ..Edit::default()
    }))
    .unwrap();
    assert_eq!(read.feed(bytes(b"j"), &mut ()).unwrap(), Poll::Pending);
    assert!(read.snapshot().unwrap().undo_list.is_empty());
    assert_eq!(read.feed(bytes(b"k"), &mut ()).unwrap(), Poll::Pending);
    let snapshot = read.snapshot().unwrap();
    assert_eq!(snapshot.line, b"ox");
    assert_eq!(snapshot.undo_list.len(), 1);
    assert_eq!(read.feed(bytes(b"u"), &mut ()).unwrap(), Poll::Pending);
    let snapshot = read.snapshot().unwrap();
    assert_eq!((snapshot.line, snapshot.point), (&b"old"[..], 2));
    assert!(snapshot.undo_list.is_empty());
}

#[test]
fn host_edit_clears_vi_replace_backspace_history_but_preserves_replace_mode() {
    let mut editor = editor_with_mode(24, EditingMode::Vi);
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(
        read.feed(bytes(b"abc\x1b0RX"), &mut ()).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"Xbc");
    read.apply_edit(Edit {
        line: Some(b"123".to_vec()),
        point: Some(1),
        ..Edit::default()
    })
    .unwrap();

    assert_eq!(read.feed(bytes(b"\x08"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"123");
    assert_eq!(read.feed(bytes(b"Y"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"1Y3");
    assert_eq!(read.feed(bytes(b"\x08"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"123");
    assert_eq!(
        read.feed(TerminalEvent::Eof, &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"123".to_vec()))
    );
}

#[test]
fn failed_host_edit_redraw_ends_the_session_and_restores_terminal_modes() {
    let mut editor = editor(24);
    // The edited prompt plus line wraps at column four and writes CRLF.
    editor.terminal_mut().columns = 4;
    editor.terminal_mut().fail_on_write = Some("\r\n");
    editor
        .load_inputrc_str("set enable-bracketed-paste on")
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert!(matches!(
        read.apply_edit(Edit { line: Some(b"ab".to_vec()), ..Edit::default() }),
        Err(ReadlineError::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe
    ));
    assert!(read.snapshot().is_none());
    assert!(read.poll(&mut ()).is_err());
    drop(read);
    assert_eq!(editor.terminal().restores, 1);
    assert!(editor.terminal().out.ends_with("\x1b[?2004l"));
}

#[test]
fn host_edit_rebases_an_in_progress_bracketed_paste() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set enable-bracketed-paste on")
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        read.feed(bytes(b"old\x1b[200~one\x1b[20"), &mut ())
            .unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"old");
    read.apply_edit(Edit {
        line: Some(b"ab".to_vec()),
        point: Some(1),
        ..Edit::default()
    })
    .unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"ab");
    assert_eq!(read.feed(bytes(b"1~"), &mut ()).unwrap(), Poll::Pending);
    assert!(matches!(
        read.snapshot(),
        Some(ReadLineSnapshot {
            line: b"aoneb",
            point: 4,
            mark: Some(1),
            editing_mode: EditingMode::Emacs,
            keymap: &KeyMapName::EmacsStandard,
            executing_key_sequence: b"[200~",
            pending_key_sequence: b"",
            ..
        })
    ));
}

#[test]
fn application_message_does_not_hide_search_feedback() {
    for horizontal in [false, true] {
        let config = Config {
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        };
        let mut terminal = MemoryTerminal::with_events(Vec::new());
        terminal.reject_reads = true;
        let mut history = History::new();
        history.push("previous");
        let mut editor = Editor::new(config, terminal, history);
        if horizontal {
            editor
                .load_inputrc_str("set horizontal-scroll-mode on")
                .unwrap();
        }
        let output = editor.terminal_mut().capture_output();
        let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
        read.set_message("working").unwrap();
        assert_eq!(read.feed(bytes(b"\x12"), &mut ()).unwrap(), Poll::Pending);
        assert_eq!(read.feed(bytes(b"prev"), &mut ()).unwrap(), Poll::Pending);
        let visible = output.lock().unwrap().clone();
        assert!(
            visible.contains("(reverse-i-search)`prev': previous"),
            "horizontal={horizontal}, output={visible:?}"
        );
        assert_eq!(read.feed(bytes(b"z"), &mut ()).unwrap(), Poll::Pending);
        let visible = output.lock().unwrap().clone();
        assert!(
            visible.contains("failed reverse-i-search"),
            "horizontal={horizontal}, output={visible:?}"
        );
        assert_eq!(read.feed(bytes(b"\x07"), &mut ()).unwrap(), Poll::Pending);
        assert_eq!(read.snapshot().unwrap().line, b"");
        assert!(output.lock().unwrap().ends_with("working"));
        read.clear_message().unwrap();
        assert!(output.lock().unwrap().ends_with("> "));
    }
}

#[test]
fn hook_display_controls_draw_in_order_through_the_callback() {
    struct Draw;
    impl Hooks for Draw {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.insert_text(b"a");
            editor.force_display_update();
            editor.set_prompt(Prompt::new("Q"));
        }
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.clear_visible_line();
            editor.crlf();
            editor.set_message("M");
            editor.force_display_update();
            editor.insert_text(b"b");
            editor.clear_message();
            editor.force_display_update();
            editor.set_prompt(Prompt::new("R"));
        }
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }
        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            editor.on_new_line();
            editor.force_display_update();
            editor.undo();
        }
    }
    let mut editor = editor(24);
    editor.set_redisplay_callback(|ctx, mut io| {
        io.write(ctx.prompt)?;
        io.write(std::str::from_utf8(ctx.line).unwrap())?;
        Ok(readline::RedisplayFrame::single_line())
    });
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("P"), &mut Draw).unwrap();
    assert_eq!(*output.lock().unwrap(), "PaQa\r\nMaQab");
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(read.poll(&mut Draw).unwrap(), Poll::Pending);
    assert_eq!(*output.lock().unwrap(), "PaQa\r\nMaQabRabR");
    assert_eq!(read.snapshot().unwrap().line, b"");
    drop(read);
    // One explicit clear plus replacement of Pa, Ma and Rab. The idle
    // on_new_line starts a fresh frame instead of clearing Qab.
    assert_eq!(editor.terminal().cleared_lines, 4);
}

#[test]
fn hook_display_controls_leave_completion_in_front() {
    struct Tick(usize);
    impl Hooks for Tick {
        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::ZERO)
        }
        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            self.0 += 1;
            editor.clear_visible_line();
            editor.crlf();
            editor.force_display_update();
        }
    }
    let mut editor = completion_editor();
    editor.terminal_mut().trace_screen_ops = true;
    let output = editor.terminal_mut().capture_output();
    let mut hooks = Tick(0);
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    for key in [&b"\x1b?"[..], b"y"] {
        assert_eq!(
            read.feed(bytes(key), &mut Completions).unwrap(),
            Poll::Pending
        );
        output.lock().unwrap().clear();
        assert_eq!(read.next_timeout(), Some(Duration::ZERO));
        assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
        assert!(output.lock().unwrap().is_empty());
    }
    assert_eq!(hooks.0, 2);
    assert_eq!(
        read.feed(bytes(b"qx\r"), &mut Completions).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"x".to_vec()))
    );
}

#[test]
fn hook_messages_redraw_only_on_visible_changes_and_preserve_the_draft() {
    struct Status(Option<&'static str>);
    impl Hooks for Status {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.apply_edit(Edit {
                line: Some(b"ab".to_vec()),
                point: Some(1),
                mark: Some(Some(0)),
            });
            editor.set_message("starting> ");
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.set_prompt(Prompt::new("new> "));
            editor.clear_message();
        }

        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            match self.0 {
                Some(text) => editor.set_message(text),
                None => editor.clear_message(),
            }
        }
    }

    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = Status(None);
    let mut read = editor
        .start_read_line(Prompt::new("old> "), &mut hooks)
        .unwrap();
    let initial = std::mem::take(&mut *output.lock().unwrap());
    assert_eq!(initial.matches("starting> ab").count(), 1);
    assert!(!initial.contains("old> "));
    assert!(initial.contains("new> ab"));
    let undo = read.snapshot().unwrap().undo_list.to_vec();
    let mut tick = |message| {
        hooks.0 = message;
        output.lock().unwrap().clear();
        std::thread::sleep(read.next_timeout().unwrap());
        assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
        std::mem::take(&mut *output.lock().unwrap())
    };
    assert!(tick(None).is_empty());
    assert!(tick(Some("busy> ")).contains("busy> ab"));
    assert!(tick(Some("busy> ")).is_empty());
    assert!(tick(None).contains("new> ab"));
    let draft = read.snapshot().unwrap();
    assert_eq!((draft.point, draft.mark), (1, Some(0)));
    assert_eq!(draft.undo_list, undo);
    assert_eq!(
        read.feed(bytes(b"X\x12"), &mut hooks).unwrap(),
        Poll::Pending
    );
    hooks.0 = Some("ready> ");
    output.lock().unwrap().clear();
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert!(output.lock().unwrap().is_empty());
    assert_eq!(
        read.feed(bytes(b"\x07"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert!(output.lock().unwrap().contains("ready> aXb"));
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"aXb".to_vec()))
    );
}

#[test]
fn startup_and_idle_hooks_restore_the_prompt_without_rewinding_the_draft() {
    struct Swap(Option<SavedPrompt>);
    impl Hooks for Swap {
        fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
            editor.set_prompt(Prompt::new("new> "));
            self.0 = Some(editor.save_prompt());
        }

        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            editor.restore_prompt(self.0.take().unwrap());
            editor.set_message("discarded");
            editor.clear_message();
            self.0 = Some(editor.save_prompt());
        }

        fn event_hook_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }

        fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
            let original = editor.save_prompt();
            editor.set_prompt(Prompt::new("ignored> "));
            editor.restore_prompt(self.0.take().unwrap());
            assert_eq!(editor.save_prompt(), original);
        }
    }

    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = Swap(None);
    let mut read = editor
        .start_read_line(Prompt::new("old> "), &mut hooks)
        .unwrap();
    assert!(output.lock().unwrap().contains("new> "));
    assert!(!output.lock().unwrap().contains("old> "));
    read.apply_edit(Edit {
        line: Some(b"ab".to_vec()),
        point: Some(1),
        mark: Some(Some(0)),
    })
    .unwrap();
    assert!(output.lock().unwrap().contains("old> ab"));
    let undo = read.snapshot().unwrap().undo_list.to_vec();
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert!(output.lock().unwrap().contains("new> ab"));
    let draft = read.snapshot().unwrap();
    assert_eq!(draft.line, b"ab");
    assert_eq!((draft.point, draft.mark), (1, Some(0)));
    assert_eq!(draft.undo_list, undo);
    assert_eq!(
        read.feed(bytes(b"X\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"aXb".to_vec()))
    );
}

#[derive(Clone, Copy)]
enum IdleDisplayControl {
    Clear,
    NewLine,
    NoOp,
}

struct IdleDisplayHook(IdleDisplayControl);

impl Hooks for IdleDisplayHook {
    fn event_hook_interval(&self) -> Option<Duration> {
        Some(Duration::from_millis(1))
    }

    fn event_hook(&mut self, editor: &mut EventEditor<'_>) {
        match self.0 {
            IdleDisplayControl::Clear => editor.clear_visible_line(),
            IdleDisplayControl::NewLine => editor.on_new_line(),
            IdleDisplayControl::NoOp => {}
        }
    }
}

fn run_idle_display_control(control: IdleDisplayControl) -> String {
    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = IdleDisplayHook(control);
    let mut read = editor
        .start_read_line(Prompt::new("P> "), &mut hooks)
        .unwrap();
    assert_eq!(read.feed(bytes(b"ab"), &mut hooks).unwrap(), Poll::Pending);
    output.lock().unwrap().clear();
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    let rendered = output.lock().unwrap().clone();
    let draft = read.snapshot().unwrap();
    assert_eq!(draft.line, b"ab");
    assert_eq!(draft.point, 2);
    assert_eq!(draft.mark, None);
    rendered
}

#[test]
fn idle_display_controls_redraw_the_prompt_and_draft() {
    for (name, control, expect_prompt) in [
        ("clear", IdleDisplayControl::Clear, true),
        ("on new line", IdleDisplayControl::NewLine, true),
        ("no-op", IdleDisplayControl::NoOp, false),
    ] {
        let rendered = run_idle_display_control(control);
        if expect_prompt {
            assert!(
                rendered.contains("P> ab"),
                "{name}: idle display control left the prompt invisible: {rendered:?}"
            );
        } else {
            assert!(
                rendered.is_empty(),
                "{name}: idle no-op hook redrew unexpectedly: {rendered:?}"
            );
        }
    }
}

#[derive(Clone, Copy)]
enum PreInputDisplayControl {
    Clear,
    NewLine,
    NoOp,
    Force,
}

struct PreInputDisplayHook(PreInputDisplayControl);

impl Hooks for PreInputDisplayHook {
    fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
        match self.0 {
            PreInputDisplayControl::Clear => editor.clear_visible_line(),
            PreInputDisplayControl::NewLine => editor.on_new_line(),
            PreInputDisplayControl::NoOp => {}
            PreInputDisplayControl::Force => editor.force_display_update(),
        }
    }
}

fn run_pre_input_display_control(control: PreInputDisplayControl) -> String {
    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = PreInputDisplayHook(control);
    let read = editor
        .start_read_line(Prompt::new("P> "), &mut hooks)
        .unwrap();
    let rendered = output.lock().unwrap().clone();
    drop(read);
    rendered
}

#[test]
fn pre_input_display_controls_redraw_only_when_forced() {
    for (name, control, expected) in [
        ("clear", PreInputDisplayControl::Clear, 1),
        ("on new line", PreInputDisplayControl::NewLine, 1),
        ("no-op", PreInputDisplayControl::NoOp, 1),
        ("forced update", PreInputDisplayControl::Force, 2),
    ] {
        let rendered = run_pre_input_display_control(control);
        assert_eq!(
            rendered.matches("P> ").count(),
            expected,
            "{name}: unexpected initial prompt count: {rendered:?}"
        );
    }
}

#[test]
fn saved_prompt_and_temporary_message_restore_without_changing_the_line() {
    for horizontal in [false, true] {
        let mut editor = editor(24);
        if horizontal {
            editor
                .load_inputrc_str("set horizontal-scroll-mode on")
                .unwrap();
        }
        let output = editor.terminal_mut().capture_output();
        let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(read.feed(bytes(b"abc"), &mut ()).unwrap(), Poll::Pending);
        let saved = read.save_prompt().unwrap();
        let original_line = read.snapshot().unwrap().line.to_vec();

        read.set_message("working").unwrap();
        assert_eq!(read.snapshot().unwrap().line, original_line);
        read.set_prompt(Prompt::new("temporary> ")).unwrap();
        read.restore_prompt(saved).unwrap();
        assert_eq!(read.snapshot().unwrap().line, original_line);
        read.clear_message().unwrap();
        assert_eq!(read.snapshot().unwrap().line, original_line);
        assert_eq!(
            read.feed(bytes(b"\r"), &mut ()).unwrap(),
            Poll::Ready(ReadlineResult::Line(b"abc".to_vec()))
        );
        drop(read);

        let output = output.lock().unwrap();
        assert!(output.contains("workingabc"));
        assert!(output.ends_with("> abc\r\n"));
        assert!(!output.ends_with("temporary> abc\r\n"));
    }
}

#[test]
fn right_prompt_returns_after_the_edit_line_no_longer_overlaps() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 12;
    editor.terminal_mut().trace_screen_ops = true;
    let output = editor.terminal_mut().capture_output();
    let prompt = Prompt::new("> ").with_right_prompt("STA");
    let mut read = editor.start_read_line(prompt, &mut ()).unwrap();

    for (input, row, column) in [
        (b"abcde".as_slice(), "> abcde STA", 7),
        (b"f", "> abcdef", 8),
        (b"\x7f", "> abcde STA", 7),
    ] {
        assert_eq!(read.feed(bytes(input), &mut ()).unwrap(), Poll::Pending);
        let mut screen = screen::Screen::new(24, 12);
        screen.feed(output.lock().unwrap().as_bytes());
        assert_eq!(screen.rows_text()[0], row);
        assert_eq!(screen.cursor(), (0, column));
    }
    assert_eq!(
        read.feed(bytes(b"\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"abcde".to_vec()))
    );
}

#[test]
fn temporary_message_on_multiline_prompt_preserves_banner_and_restores_input() {
    let mut editor = editor(24);
    editor.terminal_mut().trace_screen_ops = true;
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("BANNER\r\nprompt> "), &mut ())
        .unwrap();
    assert_eq!(read.feed(bytes(b"ab"), &mut ()).unwrap(), Poll::Pending);

    let render = |output: &str| {
        let mut screen = screen::Screen::new(24, 80);
        screen.feed(output.as_bytes());
        screen
    };
    let initial = output.lock().unwrap().clone();
    let initial = render(&initial);
    let mut p6 = screen::Screen::new(24, 80);
    p6.feed(b"BANNER\r\r\nprompt> ab");
    assert_eq!(initial.rows_text(), p6.rows_text());
    assert_eq!(initial.cursor(), p6.cursor());

    read.set_message("P6_ECHO_AREA_MARKER").unwrap();
    let message = output.lock().unwrap().clone();
    let message = render(&message);
    p6.feed(b"\r\x1b[11@P6_ECHO_AREA_MARKER\x1b[C\x1b[C");
    assert_eq!(message.rows_text(), p6.rows_text());
    assert_eq!(message.cursor(), p6.cursor());
    assert_eq!(message.rows_text()[0], "BANNER");
    assert_eq!(message.rows_text()[1], "P6_ECHO_AREA_MARKERab");

    read.clear_message().unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"ab");
    let cleared = output.lock().unwrap().clone();
    let cleared = render(&cleared);
    // The measured p6 clear bytes redraw the banner after the prompt on the
    // old row, then print another prompt on the next row. Keep the screen
    // capture visible here rather than claiming that redraw is equivalent.
    p6.feed(b"\r\x1b[11Pprompt> \x1b[C\x1b[CBANNER\r\r\nprompt> ab");
    assert_eq!(p6.rows_text()[0], "BANNER");
    assert_eq!(p6.rows_text()[1], "prompt> abBANNER");
    assert_eq!(p6.rows_text()[2], "prompt> ab");
    assert_eq!(p6.cursor(), (2, 10));
    assert_eq!(cleared.rows_text()[0], "BANNER");
    assert_eq!(cleared.rows_text()[1], "prompt> ab");
    assert_eq!(cleared.cursor(), (1, 10));
    assert!(!cleared.shows("P6_ECHO_AREA_MARKER"));

    assert_eq!(
        read.feed(bytes(b"cd\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"abcd".to_vec()))
    );
    let accepted = output.lock().unwrap().clone();
    let accepted = render(&accepted);
    assert_eq!(accepted.rows_text()[0], "BANNER");
    assert!(accepted.shows("prompt> abcd"));
}

#[test]
fn temporary_message_keeps_multiline_prompt_terminal_resets() {
    for horizontal in [false, true] {
        let mut editor = editor(24);
        if horizontal {
            editor
                .load_inputrc_str("set horizontal-scroll-mode on")
                .unwrap();
        }
        let output = editor.terminal_mut().capture_output();
        let prompt = Prompt::new("\x01\x1b[31m\x02BANNER\r\n\x01\x1b[0m\x02prompt> ");
        let mut read = editor.start_read_line(prompt, &mut ()).unwrap();
        assert_eq!(read.feed(bytes(b"ab"), &mut ()).unwrap(), Poll::Pending);

        read.set_message("working").unwrap();
        let visible = output.lock().unwrap().clone();
        assert!(
            visible.contains("\x1b[31mBANNER\r\n\x1b[0mworkingab"),
            "horizontal={horizontal}, output={visible:?}"
        );

        read.clear_message().unwrap();
        assert!(output.lock().unwrap().ends_with("\x1b[0mprompt> ab"));
        assert_eq!(
            read.feed(bytes(b"cd\r"), &mut ()).unwrap(),
            Poll::Ready(ReadlineResult::Line(b"abcd".to_vec()))
        );
    }
}

#[test]
fn temporary_message_clear_restores_prompt_and_preserves_continued_input() {
    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("prompt> "), &mut ())
        .unwrap();

    assert_eq!(read.feed(bytes(b"ab"), &mut ()).unwrap(), Poll::Pending);
    read.set_message("P6_ECHO_AREA_MARKER").unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"ab");
    assert!(output.lock().unwrap().ends_with("P6_ECHO_AREA_MARKERab"));

    read.clear_message().unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"ab");
    assert!(output.lock().unwrap().ends_with("prompt> ab"));
    assert_eq!(
        read.feed(bytes(b"cd\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"abcd".to_vec()))
    );
    drop(read);
    assert!(output.lock().unwrap().ends_with("prompt> abcd\r\n"));
}

#[test]
fn host_message_redraws_the_line_without_changing_the_edit_or_history() {
    let mut editor = editor(24);
    editor.history_mut().push("previous");
    editor.history_mut().reset_cursor();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    // Edit a recalled entry, leaving point before the final character.
    assert_eq!(
        read.feed(bytes(b"\x10\x02X"), &mut ()).unwrap(),
        Poll::Pending
    );
    read.write_message("café").unwrap();
    assert_eq!(read.feed(bytes(b"!"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(
        read.feed(bytes(b"\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"previouX!s".to_vec()))
    );
    assert!(read.write_message("not written").is_err());
    drop(read);

    let terminal = editor.terminal();
    assert_eq!(
        terminal.out,
        "> > previous> previous> previouXs\r\ncafé\r\n> previouXs> previouX!s\r\n"
    );
    assert_eq!(
        terminal.moved_columns,
        [0, 2, 0, 10, 0, 9, 0, 10, 0, 10, 0, 11]
    );
    assert_eq!(editor.history().where_history(), 0);
    assert_eq!(editor.history().entries().len(), 1);
    assert_eq!(editor.history().entries()[0].line(), "previous");
}

#[test]
fn failed_host_message_ends_the_session_and_restores_terminal_modes() {
    let mut editor = editor(24);
    editor.terminal_mut().fail_on_write = Some("failed message");
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert!(matches!(
        read.write_message("failed message"),
        Err(ReadlineError::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe
    ));
    assert!(read.poll(&mut ()).is_err());
    drop(read);
    assert_eq!(editor.terminal().restores, 1);
}

#[test]
fn host_can_wait_for_a_partial_key_and_cancel_or_finish_the_stream() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str(
            "set enable-bracketed-paste on\nset keyseq-timeout 60000\n\"\\eX\": accept-line",
        )
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.next_timeout(), None);
    assert_eq!(read.feed(bytes(b"\x1b"), &mut ()).unwrap(), Poll::Pending);
    let before = read.next_timeout().unwrap();
    assert!(before <= Duration::from_secs(60));
    read.write_message("still waiting").unwrap();
    assert!(read.next_timeout().unwrap() <= before);
    assert_eq!(
        read.feed(TerminalEvent::Wakeup, &mut ()).unwrap(),
        Poll::Pending
    );
    assert!(read.next_timeout().unwrap() <= before);
    drop(read);
    assert!(editor.terminal().out.ends_with("\x1b[?2004l"));

    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        read.feed(bytes(b"partial"), &mut ()).unwrap(),
        Poll::Pending
    );
    assert_eq!(
        read.feed(TerminalEvent::Eof, &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"partial".to_vec()))
    );
}

struct Completions;
impl Hooks for Completions {
    fn complete(
        &mut self,
        _: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        Some(CompletionResponse {
            common_prefix: None,
            candidates: ["first", "second"]
                .into_iter()
                .map(|text| CompletionCandidate::plain(text.as_bytes().to_vec()))
                .collect(),
            options: Default::default(),
        })
    }
}

fn completion_editor() -> Editor<MemoryTerminal> {
    let mut editor = editor_with_config(
        2,
        Config {
            auto_add_history: true,
            inputrc_path: InputrcPath::Disabled,
            ..Config::default()
        },
    );
    editor
        .load_inputrc_str(
            "set completion-query-items 1\nset page-completions on\nset completion-display-width 8",
        )
        .unwrap();
    editor
}

#[test]
fn active_configuration_diagnostics_restore_completion_prompts() {
    let mut editor = completion_editor();
    let output = editor.terminal_mut().capture_output();
    let mut hooks = Completions;
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x1b?"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.completion_prompt,
        ReadLineCompletionPrompt::Confirmation
    );

    let before_confirmation_diagnostic = output.lock().unwrap().len();
    read.with_configuration(|configuration| {
        configuration.load_inputrc_str("set unknown-variable on")
    })
    .unwrap()
    .unwrap();
    let after_confirmation_diagnostic = output.lock().unwrap().clone();
    let confirmation_redraw = &after_confirmation_diagnostic[before_confirmation_diagnostic..];
    assert!(confirmation_redraw.contains("unknown-variable: unknown variable name"));
    assert!(confirmation_redraw.contains("Display all 2 possibilities? (y or n)"));
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.completion_prompt,
        ReadLineCompletionPrompt::Confirmation
    );

    assert_eq!(read.feed(bytes(b"y"), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.completion_prompt,
        ReadLineCompletionPrompt::Pager
    );
    let before_pager_diagnostic = output.lock().unwrap().len();
    read.with_configuration(|configuration| {
        configuration.load_inputrc_str("set unknown-variable on")
    })
    .unwrap()
    .unwrap();
    let after_pager_diagnostic = output.lock().unwrap().clone();
    let pager_redraw = &after_pager_diagnostic[before_pager_diagnostic..];
    assert!(pager_redraw.contains("unknown-variable: unknown variable name"));
    assert!(pager_redraw.contains("--More--"));
    assert_eq!(
        read.snapshot().unwrap().runtime_flags.completion_prompt,
        ReadLineCompletionPrompt::Pager
    );
    assert_eq!(
        read.feed(bytes(b"qhello\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"hello".to_vec()))
    );
}

#[test]
fn completion_confirmation_and_pager_wait_for_host_events() {
    let mut editor = completion_editor();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut Completions)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x1b?"), &mut Completions).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.poll(&mut Completions).unwrap(), Poll::Pending);
    read.set_prompt(Prompt::new("confirm> ")).unwrap();
    read.write_message("waiting for confirmation").unwrap();
    assert_eq!(
        read.feed(bytes(b"y"), &mut Completions).unwrap(),
        Poll::Pending
    );
    read.set_prompt(Prompt::new("pager> ")).unwrap();
    read.write_message("waiting for pager").unwrap();
    assert_eq!(
        read.feed(bytes(b"qhello\r"), &mut Completions).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"hello".to_vec()))
    );
    drop(read);
    let output = &editor.terminal().out;
    assert!(output.contains(
        "\r\nwaiting for confirmation\r\nconfirm> \r\nDisplay all 2 possibilities? (y or n)"
    ));
    assert!(output.contains("\r\nwaiting for pager\r\npager> \r\nfirst\r\n--More--"));
    assert!(output.contains("pager> hello"));
    assert!(!output.contains("second"));
}

#[test]
fn host_accept_line_dismisses_completion_confirmation_and_pager() {
    for (keys, pending, prompt, dismissal) in [
        (
            &b"\x1b?"[..],
            ReadLineCompletionPrompt::Confirmation,
            "Display all 2 possibilities? (y or n)",
            "\r\n",
        ),
        (
            &b"\x1b?y"[..],
            ReadLineCompletionPrompt::Pager,
            "--More--",
            "\x1b[1A\x1b[J\r\n",
        ),
    ] {
        let mut editor = completion_editor();
        editor.terminal_mut().trace_cursor_ops = true;
        let mut hooks = Completions;
        let mut read = editor
            .start_read_line(Prompt::new("> "), &mut hooks)
            .unwrap();
        let line = b"\xffhost";
        read.apply_edit(Edit {
            line: Some(line.to_vec()),
            ..Edit::default()
        })
        .unwrap();
        assert_eq!(read.feed(bytes(keys), &mut hooks).unwrap(), Poll::Pending);
        if pending == ReadLineCompletionPrompt::Pager {
            // At four columns, clearing the entire pager prompt requires moving up one row.
            read.set_screen_size(readline::TerminalSize {
                columns: 4,
                rows: 4,
            })
            .unwrap();
        }
        assert_eq!(
            read.snapshot().unwrap().runtime_flags.completion_prompt,
            pending
        );
        assert_eq!(
            read.accept_line().unwrap(),
            ReadlineResult::Line(line.to_vec())
        );
        assert!(read.snapshot().is_none());
        drop(read);

        let output = &editor.terminal().out;
        let (_, after_prompt) = output.rsplit_once(prompt).expect("completion prompt");
        assert!(after_prompt.starts_with(dismissal), "{output:?}");
        assert!(!output.contains("second"));
        assert_eq!(editor.terminal().restores, 1);
        assert_eq!(editor.history().entries().len(), 1);
        assert_eq!(editor.history().entries()[0].line_bytes, line);
    }
}

#[test]
fn host_edit_dismisses_completion_confirmation_and_pager() {
    for (keys, prompt) in [
        (&b"\x1b?"[..], "Display all 2 possibilities? (y or n)"),
        (&b"\x1b?y"[..], "--More--"),
    ] {
        let mut editor = completion_editor();
        let mut hooks = Completions;
        let mut read = editor
            .start_read_line(Prompt::new("> "), &mut hooks)
            .unwrap();
        assert_eq!(read.feed(bytes(keys), &mut hooks).unwrap(), Poll::Pending);
        read.apply_edit(Edit {
            line: Some(b"host".to_vec()),
            ..Edit::default()
        })
        .unwrap();
        assert_eq!(
            read.feed(bytes(b"y\r"), &mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(b"hosty".to_vec()))
        );
        drop(read);
        let output = &editor.terminal().out;
        assert!(
            output.contains(&format!("{prompt}\r\n> host")),
            "{output:?}"
        );
        assert!(!output.contains("second"));
    }
}

#[test]
fn host_edit_discards_the_saved_menu_candidates() {
    let mut editor = editor(24);
    editor.load_inputrc_str("\"\\C-o\": menu-complete").unwrap();
    let mut hooks = Completions;
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"first ");
    read.apply_edit(Edit {
        line: Some(b"host ".to_vec()),
        ..Edit::default()
    })
    .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x0f\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"host first ".to_vec()))
    );
}

#[test]
fn early_host_timeout_leaves_a_partial_key_sequence_pending() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set keyseq-timeout 60000\n\"ab\": accept-line")
        .unwrap();
    let mut hooks = Notifications::default();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(read.feed(bytes(b"a"), &mut hooks).unwrap(), Poll::Pending);
    assert_eq!(
        read.feed(TerminalEvent::Timeout, &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().pending_key_sequence, b"a");
    assert!(hooks.timeouts.is_empty());
    assert_eq!(
        read.feed(bytes(b"b"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
}

#[test]
fn host_timeout_resolves_a_partial_key_sequence() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set keyseq-timeout 1\n\"ab\": accept-line")
        .unwrap();
    struct Fallback;
    impl Hooks for Fallback {
        fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
            assert_eq!(kind, TimeoutEvent::KeySequence);
            assert_eq!(editor.snapshot().pending_key_sequence, b"a");
            editor.insert_text(b"!");
        }
    }
    let mut hooks = Fallback;
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();

    assert_eq!(read.feed(bytes(b"a"), &mut hooks).unwrap(), Poll::Pending);
    std::thread::sleep(read.next_timeout().unwrap());
    assert_eq!(
        read.feed(TerminalEvent::Timeout, &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.next_timeout(), None);
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"!a".to_vec()))
    );
}

#[test]
fn nested_read_restores_outer_raw_edit_and_shares_history() {
    // Keep the invalid high byte a raw edit byte instead of a locale-dependent
    // Meta key so this snapshot exercises byte preservation on every host.
    let terminal = MemoryTerminal::with_events(Vec::new()).with_utf8_byte_io();
    let config = Config {
        auto_add_history: true,
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    let mut hooks = ();
    let mut outer = editor
        .start_read_line(Prompt::new("outer> "), &mut hooks)
        .unwrap();
    assert_eq!(
        outer.feed(bytes(&[0xff, b'a']), &mut hooks).unwrap(),
        Poll::Pending
    );
    let mut suspended = outer.suspend().unwrap();

    let mut nested = suspended
        .start_nested_read_line(Prompt::new("nested> "), &mut hooks)
        .unwrap();
    assert_eq!(
        nested.feed(bytes(b"inner\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"inner".to_vec()))
    );
    drop(nested);

    let mut outer = suspended.resume().unwrap();
    assert!(matches!(
        outer.snapshot(),
        Some(ReadLineSnapshot {
            line: b"\xffa",
            point: 2,
            mark: None,
            editing_mode: EditingMode::Emacs,
            keymap: &KeyMapName::EmacsStandard,
            executing_key_sequence: b"a",
            pending_key_sequence: b"",
            ..
        })
    ));
    assert_eq!(
        outer.feed(bytes(b"!\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(vec![0xff, b'a', b'!']))
    );
    drop(outer);
    assert!(
        editor
            .history()
            .entries()
            .iter()
            .any(|entry| entry.line_bytes == b"inner")
    );
}

#[test]
fn nested_read_starts_below_the_suspended_outer_edit() {
    let mut editor = editor(24);
    let output = editor.terminal_mut().capture_output();
    let mut hooks = ();
    let mut outer = editor
        .start_read_line(Prompt::new("outer> "), &mut hooks)
        .unwrap();
    assert_eq!(
        outer.feed(bytes(b"draft\x01"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let mut suspended = outer.suspend().unwrap();

    let mut nested = suspended
        .start_nested_read_line(Prompt::new("nested> "), &mut hooks)
        .unwrap();
    let transcript = output.lock().unwrap().clone();
    assert_clean_row_before_prompt(&transcript, "outer> draft", "nested> ");
    assert_eq!(
        nested.feed(bytes(b"inner\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"inner".to_vec()))
    );
    drop(nested);

    let mut outer = suspended.resume().unwrap();
    let transcript = output.lock().unwrap().clone();
    assert_clean_row_before_prompt(&transcript, "nested> inner", "outer> draft");
    let nested_end = transcript.find("nested> inner").unwrap() + "nested> inner".len();
    let outer_prompt = nested_end + transcript[nested_end..].find("outer> draft").unwrap();
    assert_eq!(
        transcript[nested_end..outer_prompt].matches("\r\n").count(),
        1
    );
    assert_eq!(
        outer
            .snapshot()
            .map(|snapshot| (snapshot.line.to_vec(), snapshot.point)),
        Some((b"draft".to_vec(), 0))
    );
    assert_eq!(
        outer.feed(bytes(b"\x05!\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"draft!".to_vec()))
    );
}

#[test]
fn dropping_a_pending_nested_read_leaves_a_clean_row_before_the_outer_prompt() {
    for columns in [80, 10] {
        let mut editor = editor(24);
        editor.terminal_mut().columns = columns;
        let output = editor.terminal_mut().capture_output();
        let mut hooks = ();
        let mut outer = editor
            .start_read_line(Prompt::new("outer> "), &mut hooks)
            .unwrap();
        assert_eq!(
            outer.feed(bytes(b"draft"), &mut hooks).unwrap(),
            Poll::Pending
        );
        let mut suspended = outer.suspend().unwrap();

        let mut nested = suspended
            .start_nested_read_line(Prompt::new("nested> "), &mut hooks)
            .unwrap();
        assert_eq!(
            nested.feed(bytes(b"cancelled"), &mut hooks).unwrap(),
            Poll::Pending
        );
        drop(nested);

        let outer = suspended.resume().unwrap();
        let transcript = output.lock().unwrap().clone();
        assert_clean_row_before_prompt(&transcript, "nested> cancelled", "outer> draft");
        assert_eq!(outer.snapshot().unwrap().line, b"draft");
    }
}

#[test]
fn nested_read_preserves_the_outer_kill_ring_when_resumed() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("\"\\C-u\": unix-line-discard")
        .unwrap();
    let mut hooks = ();
    let mut outer = editor
        .start_read_line(Prompt::new("outer> "), &mut hooks)
        .unwrap();
    assert_eq!(
        outer.feed(bytes(b"abc\x15"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(outer.snapshot().unwrap().line, b"");

    let mut suspended = outer.suspend().unwrap();
    let mut nested = suspended
        .start_nested_read_line(Prompt::new("nested> "), &mut hooks)
        .unwrap();
    assert_eq!(
        nested.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
    drop(nested);

    let mut outer = suspended.resume().unwrap();
    assert_eq!(
        outer.feed(bytes(b"\x19\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"abc".to_vec()))
    );
}

#[test]
fn nested_read_preserves_outer_mark_and_undo_history() {
    let mut editor = editor(24);
    editor.load_inputrc_str("\"\\C-o\": set-mark").unwrap();
    let mut hooks = ();
    let mut outer = editor
        .start_read_line(Prompt::new("outer> "), &mut hooks)
        .unwrap();
    assert_eq!(
        outer.feed(bytes(b"abc\x02\x0f\x01"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let undo_list = outer.snapshot().unwrap().undo_list.to_vec();
    let expected = ReadLineSnapshot {
        line: b"abc",
        point: 0,
        mark: Some(2),
        undo_list: &undo_list,
        editing_mode: EditingMode::Emacs,
        keymap: &KeyMapName::EmacsStandard,
        executing_key_sequence: b"\x01",
        pending_key_sequence: b"",
        runtime_flags: ReadLineRuntimeFlags::default(),
    };
    assert_eq!(outer.snapshot(), Some(expected));

    let mut suspended = outer.suspend().unwrap();
    let mut nested = suspended
        .start_nested_read_line(Prompt::new("nested> "), &mut hooks)
        .unwrap();
    assert_eq!(
        nested.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
    drop(nested);

    let mut outer = suspended.resume().unwrap();
    assert_eq!(outer.snapshot(), Some(expected));
    assert_eq!(
        outer.feed(bytes(b"\x1f\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
}

#[test]
fn nested_read_preserves_completion_confirmation_and_pager_state() {
    for (show_matches, answer) in [(false, b"n\r".as_slice()), (true, b"q\r")] {
        let mut editor = completion_editor();
        let output = editor.terminal_mut().capture_output();
        let mut hooks = Completions;
        let mut outer = editor
            .start_read_line(Prompt::new("outer> "), &mut hooks)
            .unwrap();
        assert_eq!(
            outer.feed(bytes(b"\x1b?"), &mut hooks).unwrap(),
            Poll::Pending
        );
        if show_matches {
            assert_eq!(outer.feed(bytes(b"y"), &mut hooks).unwrap(), Poll::Pending);
        }

        let mut suspended = outer.suspend().unwrap();
        let mut nested = suspended
            .start_nested_read_line(Prompt::new("nested> "), &mut hooks)
            .unwrap();
        let nested_transcript = output.lock().unwrap().clone();
        let transient_prompt = if show_matches {
            "--More--"
        } else {
            "Display all 2 possibilities? (y or n)"
        };
        assert_clean_row_before_prompt(&nested_transcript, transient_prompt, "nested> ");
        assert_eq!(
            nested.feed(bytes(b"\r"), &mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(Vec::new()))
        );
        drop(nested);

        let output_len = output.lock().unwrap().len();
        let mut outer = suspended.resume().unwrap();
        let restored = output.lock().unwrap().clone();
        let prompt = if show_matches {
            "--More--"
        } else {
            "Display all 2 possibilities? (y or n)"
        };
        let resumed_frame = &restored[output_len..];
        assert!(
            resumed_frame.contains("outer> "),
            "outer line was not redrawn after resume (show_matches={show_matches}): {restored:?}"
        );
        assert!(
            resumed_frame.contains(prompt),
            "outer prompt was not redrawn after resume (show_matches={show_matches}): {restored:?}"
        );
        if show_matches {
            assert_pager_rows(resumed_frame, &["first"]);
            assert!(!resumed_frame.contains("second"));
        }
        assert_eq!(
            outer.feed(bytes(answer), &mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(Vec::new())),
            "show_matches={show_matches}"
        );
    }
}

#[test]
fn nested_read_preserves_queued_input_and_events_for_the_outer_session() {
    let mut editor = editor(24);
    editor.set_sigint_policy(SigintPolicy::Interrupted);
    let mut hooks = ();
    let mut seed = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        seed.feed(bytes(b"seed\rqueued\router-queued\r"), &mut hooks)
            .unwrap(),
        Poll::Ready(ReadlineResult::Line(b"seed".to_vec()))
    );
    drop(seed);

    // The queued line completes before this event, so the event belongs to the
    // following session rather than to this completed one.
    let mut consume = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        consume.feed(TerminalEvent::Signal(2), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"queued".to_vec()))
    );
    drop(consume);

    let outer = editor
        .start_read_line(Prompt::new("outer> "), &mut hooks)
        .unwrap();
    let mut suspended = outer.suspend().unwrap();
    let mut nested = suspended
        .start_nested_read_line(Prompt::new("nested> "), &mut hooks)
        .unwrap();
    assert_eq!(
        nested.feed(bytes(b"nested\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"nested".to_vec()))
    );
    drop(nested);

    let mut outer = suspended.resume().unwrap();
    assert_eq!(
        outer.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"outer-queued".to_vec()))
    );
    drop(outer);
    let mut next = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        next.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Interrupted)
    );
}

#[test]
fn nested_start_error_cleans_up_without_losing_the_suspended_outer_read() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 7;
    editor.terminal_mut().fail_on_write_bytes = Some(b"nested!");
    let mut hooks = ();
    let mut outer = editor
        .start_read_line(Prompt::new(">"), &mut hooks)
        .unwrap();
    assert_eq!(
        outer.feed(bytes(b"outer"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let mut suspended = outer.suspend().unwrap();

    assert!(matches!(
        suspended.start_nested_read_line(Prompt::new("nested!"), &mut hooks),
        Err(ReadlineError::Io(error)) if error.kind() == io::ErrorKind::BrokenPipe
    ));
    let outer = suspended.resume().unwrap();
    assert_eq!(outer.snapshot().unwrap().line, b"outer");
    drop(outer);
    assert_eq!(editor.terminal().restores, 3);
}

#[test]
fn nested_eof_and_interruptions_leave_the_outer_session_resumable() {
    for (event, expected) in [
        (TerminalEvent::Eof, ReadlineResult::Eof),
        (TerminalEvent::Signal(2), ReadlineResult::Interrupted),
    ] {
        let mut editor = editor(24);
        editor.set_sigint_policy(SigintPolicy::Interrupted);
        let mut hooks = ();
        let mut outer = editor
            .start_read_line(Prompt::new("outer> "), &mut hooks)
            .unwrap();
        assert_eq!(
            outer.feed(bytes(b"keep"), &mut hooks).unwrap(),
            Poll::Pending
        );
        let mut suspended = outer.suspend().unwrap();
        let mut nested = suspended
            .start_nested_read_line(Prompt::new("nested> "), &mut hooks)
            .unwrap();
        assert_eq!(
            nested.feed(event, &mut hooks).unwrap(),
            Poll::Ready(expected)
        );
        drop(nested);

        let mut outer = suspended.resume().unwrap();
        assert_eq!(outer.snapshot().unwrap().line, b"keep");
        assert_eq!(
            outer.feed(bytes(b"!\r"), &mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(b"keep!".to_vec()))
        );
    }
}

#[test]
fn suspended_read_drop_restores_queued_input_for_a_later_read() {
    let mut editor = editor(24);
    let mut hooks = ();
    let mut seed = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        seed.feed(bytes(b"seed\rnext\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"seed".to_vec()))
    );
    drop(seed);

    let outer = editor
        .start_read_line(Prompt::new("outer> "), &mut hooks)
        .unwrap();
    drop(outer.suspend().unwrap());
    let mut next = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        next.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"next".to_vec()))
    );
    drop(next);
    assert_eq!(editor.terminal().restores, 3);
}

#[test]
fn nested_read_preserves_partial_key_sequence_and_absolute_deadline() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set keyseq-timeout 60000\n\"\\eX\": accept-line")
        .unwrap();
    let mut hooks = ();
    let mut outer = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        outer.feed(bytes(b"\x1b"), &mut hooks).unwrap(),
        Poll::Pending
    );
    outer
        .set_deadline(Some(Instant::now() + Duration::from_secs(30)))
        .unwrap();
    let before = outer.next_timeout().unwrap();
    let mut suspended = outer.suspend().unwrap();

    let mut nested = suspended
        .start_nested_read_line(Prompt::new("nested> "), &mut hooks)
        .unwrap();
    assert_eq!(
        nested.feed(bytes(b"inner\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"inner".to_vec()))
    );
    drop(nested);

    let mut outer = suspended.resume().unwrap();
    assert!(outer.next_timeout().is_some_and(|after| after <= before));
    assert_eq!(
        outer.feed(bytes(b"X"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );
}

#[test]
fn nested_read_mode_switch_does_not_change_the_suspended_editor_mode() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("\"\\C-o\": vi-editing-mode")
        .unwrap();
    let mut hooks = ();
    let mut outer = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        outer.feed(bytes(b"outer"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let mut suspended = outer.suspend().unwrap();

    let mut nested = suspended
        .start_nested_read_line(Prompt::new("nested> "), &mut hooks)
        .unwrap();
    assert_eq!(
        nested.feed(bytes(b"\x0finner\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"inner".to_vec()))
    );
    drop(nested);

    let mut outer = suspended.resume().unwrap();
    assert_eq!(
        outer.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"outer".to_vec()))
    );
    drop(outer);
    assert_eq!(
        editor.variables().get("editing-mode").map(String::as_str),
        Some("emacs")
    );
}

#[test]
fn saved_state_restores_line_point_mark_keymap_mode_and_history_cursor() {
    let mut editor = editor(24);
    editor.history_mut().push("hist-one");
    editor.history_mut().push("hist-two");
    editor.history_mut().reset_cursor();
    editor
        .load_inputrc_str("\"\\C-o\": set-mark\n\"\\C-t\": vi-editing-mode")
        .unwrap();
    let mut hooks = ();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    // Build a known edit: line `abc`, point 0, mark 2.
    assert_eq!(
        read.feed(bytes(b"abc\x02\x0f\x01"), &mut hooks).unwrap(),
        Poll::Pending
    );
    // Recall the newest history entry; the stored line stays stashed for next-history.
    assert_eq!(
        read.feed(bytes(b"\x10"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let saved_snapshot = read.snapshot().unwrap();
    assert_eq!(saved_snapshot.line, b"hist-two");
    assert_eq!(saved_snapshot.keymap, &KeyMapName::EmacsStandard);
    assert_eq!(saved_snapshot.editing_mode, EditingMode::Emacs);
    let saved_mark = saved_snapshot.mark;
    let saved_point = saved_snapshot.point;
    let saved_undo_len = saved_snapshot.undo_list.len();

    let token: SavedReadLineState = read.save_state().unwrap();

    // Mutate everything the checkpoint owns: raw line/point/mark via a host
    // edit, history position via navigation, and keymap/mode via a command.
    read.apply_edit(Edit {
        line: Some(b"mutated".to_vec()),
        point: Some(1),
        mark: Some(None),
    })
    .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x10"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(
        read.feed(bytes(b"\x14"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let mutated = read.snapshot().unwrap();
    assert_eq!(mutated.line, b"hist-one");
    assert_eq!(mutated.keymap, &KeyMapName::ViInsert);
    assert_eq!(mutated.editing_mode, EditingMode::Vi);

    read.restore_state(token).unwrap();
    let restored = read.snapshot().unwrap();
    assert_eq!(restored.line, b"hist-two");
    assert_eq!(restored.point, saved_point);
    assert_eq!(restored.mark, saved_mark);
    assert_eq!(restored.keymap, &KeyMapName::EmacsStandard);
    assert_eq!(restored.editing_mode, EditingMode::Emacs);
    assert_eq!(restored.undo_list.len(), saved_undo_len);

    // The restored history cursor still stashes the pre-recall line, so
    // next-history returns to it instead of staying inside history.
    assert_eq!(
        read.feed(bytes(b"\x0e"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"abc");
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"abc".to_vec()))
    );
}

#[test]
fn saved_state_composes_with_suspend_and_nested_read_queues() {
    // Use auto-add history for the nested append check.
    let mut terminal = MemoryTerminal::with_events(Vec::new());
    terminal.reject_reads = true;
    terminal.rows = 24;
    let config = Config {
        auto_add_history: true,
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor.set_sigint_policy(SigintPolicy::Interrupted);
    editor.history_mut().push("h1");
    editor.history_mut().reset_cursor();
    let mut hooks = ();
    // Seed editor queues: `seed` leaves `outer-queued` plus a signal for later reads.
    let mut seed = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        seed.feed(bytes(b"seed\rqueued\router-queued\r"), &mut hooks)
            .unwrap(),
        Poll::Ready(ReadlineResult::Line(b"seed".to_vec()))
    );
    drop(seed);
    let mut consume = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        consume.feed(TerminalEvent::Signal(2), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"queued".to_vec()))
    );
    drop(consume);
    // Outer read starts with `outer-queued` and the signal still queued behind it.
    let mut outer = editor
        .start_read_line(Prompt::new("outer> "), &mut hooks)
        .unwrap();
    // Set the outer line without consuming the queued input/events.
    outer
        .apply_edit(Edit {
            line: Some(b"draft".to_vec()),
            point: Some(5),
            mark: None,
        })
        .unwrap();
    assert_eq!(outer.snapshot().unwrap().line, b"draft");
    let token = outer.save_state().unwrap();
    let mut suspended = outer.suspend().unwrap();

    let mut nested = suspended
        .start_nested_read_line(Prompt::new("nested> "), &mut hooks)
        .unwrap();
    // The nested line leaves `c` plus its newline for the outer read.
    assert_eq!(
        nested.feed(bytes(b"nested\rc\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"nested".to_vec()))
    );
    drop(nested);

    let mut outer = suspended.resume().unwrap();
    // Diverge the outer line after resuming; the checkpoint must revert it
    // while keeping the suspension-merged queues.
    outer
        .apply_edit(Edit {
            line: Some(b"mutated".to_vec()),
            point: Some(7),
            mark: None,
        })
        .unwrap();
    assert_eq!(outer.snapshot().unwrap().line, b"mutated");
    outer.restore_state(token).unwrap();
    assert_eq!(outer.snapshot().unwrap().line, b"draft");
    assert_eq!(outer.snapshot().unwrap().point, 5);
    // Suspension order is outer-saved input before nested leftovers: the
    // first poll accepts the stashed `outer-queued` line with the restored
    // draft as its prefix, leaving the nested `c` line queued.
    assert_eq!(
        outer.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"draftouter-queued".to_vec()))
    );
    drop(outer);
    // The nested leftover follows the outer-saved input.
    let mut next = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        next.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"c".to_vec()))
    );
    drop(next);
    // The signal queued before suspension is still last.
    let mut last = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        last.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Interrupted)
    );
    drop(last);
    // The nested line was shared through history.
    assert!(
        editor
            .history()
            .entries()
            .iter()
            .any(|entry| entry.line_bytes == b"nested")
    );
}

#[test]
fn saved_state_restore_erases_wrapped_and_completion_frames() {
    let mut wrapped_editor = editor(24);
    wrapped_editor.terminal_mut().columns = 4;
    wrapped_editor.terminal_mut().trace_cursor_ops = true;
    let output = wrapped_editor.terminal_mut().capture_output();
    let mut hooks = ();
    let mut read = wrapped_editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    let token = read.save_state().unwrap();
    assert_eq!(
        read.feed(bytes(b"abcdefghij"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let before_restore = output.lock().unwrap().len();
    read.restore_state(token).unwrap();
    let after_restore = output.lock().unwrap().clone();
    assert_restore_cleared_current_frame(&after_restore[before_restore..]);
    assert!(after_restore[before_restore..].contains("\x1b[3A"));
    assert_eq!(read.snapshot().unwrap().line, b"");
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(Vec::new()))
    );

    for pager in [false, true] {
        let mut editor = editor(24);
        editor.terminal_mut().columns = if pager { 20 } else { 80 };
        editor.terminal_mut().rows = if pager { 3 } else { 24 };
        editor.terminal_mut().trace_cursor_ops = true;
        editor
            .load_inputrc_str(if pager {
                "\"\\C-o\": possible-completions\nset completion-query-items 0\nset page-completions on"
            } else {
                "\"\\C-o\": possible-completions\nset completion-query-items 2"
            })
            .unwrap();
        let output = editor.terminal_mut().capture_output();
        let mut hooks = TenCompletion;
        let mut read = editor
            .start_read_line(Prompt::new("> "), &mut hooks)
            .unwrap();
        let token = read.save_state().unwrap();
        assert_eq!(
            read.feed(bytes(b"\x0f"), &mut hooks).unwrap(),
            Poll::Pending
        );
        let completion_prompt = if pager {
            "--More--"
        } else {
            "Display all 10 possibilities?"
        };
        assert!(output.lock().unwrap().contains(completion_prompt));

        let before_restore = output.lock().unwrap().len();
        read.restore_state(token).unwrap();
        let after_restore = output.lock().unwrap().clone();
        assert_restore_cleared_current_frame(&after_restore[before_restore..]);
        assert_eq!(read.snapshot().unwrap().line, b"");
        assert!(!after_restore[before_restore..].contains(completion_prompt));
        assert_eq!(
            read.feed(bytes(b"\r"), &mut hooks).unwrap(),
            Poll::Ready(ReadlineResult::Line(Vec::new()))
        );
    }
}

#[test]
fn saved_state_rejects_mismatched_and_ended_reads_before_mutation() {
    let mut hooks = ();
    // A token from one editor cannot restore on another editor.
    let mut editor = editor(24);
    let mut other = editor_with_mode(24, EditingMode::Emacs);
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"outer"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let token = read.save_state().unwrap();
    let mut other_read = other
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    let other_before = other_read.snapshot().unwrap().line.to_vec();
    assert!(matches!(
        other_read.restore_state(token),
        Err(ReadlineError::Io(error)) if error.kind() == io::ErrorKind::InvalidInput
    ));
    // The failed restore leaves the other session active and unchanged.
    assert_eq!(other_read.snapshot().unwrap().line, other_before);
    drop(other_read);
    drop(read);

    // A token from a completed read cannot restore on the next generation
    // of the same editor, and the rejected restore leaves that session intact.
    let mut editor = editor_with_mode(24, EditingMode::Emacs);
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(read.feed(bytes(b"one"), &mut hooks).unwrap(), Poll::Pending);
    let stale_for_next_read = read.save_state().unwrap();
    let token_for_ended_read = read.save_state().unwrap();
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"one".to_vec()))
    );
    // Saving or restoring after the read ended fails.
    assert!(read.save_state().is_err());
    assert!(matches!(
        read.restore_state(token_for_ended_read),
        Err(ReadlineError::Io(error)) if error.kind() == io::ErrorKind::Other
    ));
    drop(read);
    let mut next = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(next.feed(bytes(b"two"), &mut hooks).unwrap(), Poll::Pending);
    let before = next.snapshot().unwrap().line.to_vec();
    assert!(matches!(
        next.restore_state(stale_for_next_read),
        Err(ReadlineError::Io(error)) if error.kind() == io::ErrorKind::InvalidInput
    ));
    assert_eq!(next.snapshot().unwrap().line, before);
    assert_eq!(
        next.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"two".to_vec()))
    );
}

#[test]
fn restore_state_render_failure_ends_session_and_restores_terminal() {
    let mut editor = editor(24);
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(false));
    editor.terminal_mut().shared_fail = Some(Arc::clone(&fail));
    let mut hooks = ();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"draft"), &mut hooks).unwrap(),
        Poll::Pending
    );
    let token = read.save_state().unwrap();
    read.apply_edit(Edit {
        line: Some(b"mutated".to_vec()),
        point: Some(7),
        mark: None,
    })
    .unwrap();
    fail.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(matches!(
        read.restore_state(token),
        Err(ReadlineError::Io(error)) if error.kind() == io::ErrorKind::BrokenPipe
    ));
    assert!(read.snapshot().is_none());
    assert!(read.poll(&mut hooks).is_err());
    drop(read);
    assert_eq!(editor.terminal().restores, 1);
}

#[test]
fn session_register_undo_edit_applies_in_both_directions_like_p6() {
    struct Case {
        name: &'static str,
        history: &'static str,
        recall: &'static [u8],
        position: &'static [u8],
        start: usize,
        removed: &'static [u8],
        restored: &'static [u8],
        after_undo: (&'static [u8], usize),
        accepted: &'static [u8],
    }

    let cases = [
        Case {
            name: "restores deleted text",
            history: "ab",
            recall: b"\x10",
            position: b"\x02",
            start: 1,
            removed: b"",
            restored: b"X",
            after_undo: (b"aXb", 2),
            accepted: b"aXb",
        },
        Case {
            name: "removes inserted text",
            history: "aXb",
            recall: b"\x10",
            position: b"\x02\x02",
            start: 1,
            removed: b"X",
            restored: b"",
            after_undo: (b"ab", 1),
            accepted: b"ab",
        },
    ];
    for case in cases {
        let mut editor = editor(24);
        editor.history_mut().push(case.history);
        editor.history_mut().reset_cursor();
        let output = editor.terminal_mut().capture_output();
        let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
        assert_eq!(
            read.feed(bytes(case.recall), &mut ()).unwrap(),
            Poll::Pending,
            "{}",
            case.name
        );
        assert_eq!(read.snapshot().unwrap().line, case.history.as_bytes());
        assert!(read.snapshot().unwrap().undo_list.is_empty());
        assert_eq!(
            read.feed(bytes(case.position), &mut ()).unwrap(),
            Poll::Pending,
            "{}",
            case.name
        );
        assert_eq!(
            (
                read.snapshot().unwrap().line,
                read.snapshot().unwrap().point
            ),
            (case.history.as_bytes(), 1),
            "{}",
            case.name
        );

        let before_len = output.lock().unwrap().len();
        assert!(
            read.register_undo_edit(case.start, case.removed, case.restored)
                .unwrap(),
            "{}",
            case.name
        );
        let snapshot = read.snapshot().unwrap();
        assert_eq!(
            (snapshot.line, snapshot.point),
            (case.history.as_bytes(), 1),
            "{}",
            case.name
        );
        assert_eq!(snapshot.undo_list.len(), 1, "{}", case.name);
        let [record] = snapshot.undo_list else {
            panic!("expected one registered undo record");
        };
        assert_eq!(record.start(), case.start, "{}", case.name);
        assert_eq!(record.restored_bytes(), case.restored, "{}", case.name);
        assert_eq!(record.removed_bytes(), case.removed, "{}", case.name);
        assert_eq!(output.lock().unwrap().len(), before_len, "{}", case.name);

        assert_eq!(
            read.feed(bytes(b"\x1f"), &mut ()).unwrap(),
            Poll::Pending,
            "{}",
            case.name
        );
        let snapshot = read.snapshot().unwrap();
        assert_eq!(
            (snapshot.line, snapshot.point),
            case.after_undo,
            "{}",
            case.name
        );
        assert!(snapshot.undo_list.is_empty(), "{}", case.name);
        assert_eq!(
            read.feed(bytes(b"\r"), &mut ()).unwrap(),
            Poll::Ready(ReadlineResult::Line(case.accepted.to_vec())),
            "{}",
            case.name
        );
    }
}

#[test]
fn session_register_undo_edit_rejects_invalid_ranges_without_changing_undo() {
    let mut editor = editor(24);
    editor.history_mut().push("ab");
    editor.history_mut().reset_cursor();
    let output = editor.terminal_mut().capture_output();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(
        read.feed(bytes(b"\x10\x02"), &mut ()).unwrap(),
        Poll::Pending
    );
    assert_eq!(
        (
            read.snapshot().unwrap().line,
            read.snapshot().unwrap().point
        ),
        (&b"ab"[..], 1)
    );
    assert!(read.snapshot().unwrap().undo_list.is_empty());

    let before_len = output.lock().unwrap().len();
    for (start, removed, restored) in [
        (5usize, b"".as_slice(), b"X".as_slice()),
        (1usize, b"bX".as_slice(), b"Y".as_slice()),
        (1usize, b"X".as_slice(), b"Y".as_slice()),
        (1usize, b"".as_slice(), b"".as_slice()),
    ] {
        assert!(!read.register_undo_edit(start, removed, restored).unwrap());
        let snapshot = read.snapshot().unwrap();
        assert_eq!((snapshot.line, snapshot.point), (&b"ab"[..], 1));
        assert!(snapshot.undo_list.is_empty());
        assert_eq!(output.lock().unwrap().len(), before_len);
    }

    assert!(read.register_undo_edit(1, b"", b"X").unwrap());
    assert_eq!(read.snapshot().unwrap().undo_list.len(), 1);
    assert_eq!(read.feed(bytes(b"\x1f"), &mut ()).unwrap(), Poll::Pending);
    assert_eq!(read.snapshot().unwrap().line, b"aXb");
    assert!(read.snapshot().unwrap().undo_list.is_empty());
}

#[test]
fn command_register_undo_edit_validates_queued_edits_in_order() {
    struct Order;
    impl Hooks for Order {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "ask");
            assert_eq!(ctx.line, b"ab");
            editor.apply_edit(Edit {
                line: Some(b"aZb".to_vec()),
                ..Edit::default()
            });
            // Valid against the queued `aZb`; against the `ab` seen in the
            // context the `Z` match would fail.
            editor.register_undo_edit(1, b"Z", b"X");
            // Invalid even against the queued line; must be ignored.
            editor.register_undo_edit(9, b"", b"Y");
        }
    }

    let mut editor = editor(24);
    editor.history_mut().push("ab");
    editor.history_mut().reset_cursor();
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "ask")
        .unwrap();
    let mut read = editor.start_read_line(Prompt::new(""), &mut Order).unwrap();
    assert_eq!(
        read.feed(bytes(b"\x10"), &mut Order).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.snapshot().unwrap().line, b"ab");
    assert!(read.snapshot().unwrap().undo_list.is_empty());
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut Order).unwrap(),
        Poll::Pending
    );
    let snapshot = read.snapshot().unwrap();
    assert_eq!(snapshot.line, b"aZb");
    assert_eq!(snapshot.undo_list.len(), 2);

    assert_eq!(
        read.feed(bytes(b"\x1f"), &mut Order).unwrap(),
        Poll::Pending
    );
    let snapshot = read.snapshot().unwrap();
    assert_eq!((snapshot.line, snapshot.point), (&b"aXb"[..], 2));
    assert_eq!(snapshot.undo_list.len(), 1);

    assert_eq!(
        read.feed(bytes(b"\x1f"), &mut Order).unwrap(),
        Poll::Pending
    );
    let snapshot = read.snapshot().unwrap();
    assert_eq!((snapshot.line, snapshot.point), (&b"ab"[..], 1));
    assert!(snapshot.undo_list.is_empty());
}

struct DeadlineListingHooks {
    names: &'static [&'static str],
    display_text: Option<&'static str>,
    edit_draft: bool,
    complete_calls: usize,
    display_calls: usize,
}

impl Hooks for DeadlineListingHooks {
    fn pre_prompt(&mut self, editor: &mut StartupEditor<'_>) {
        editor.apply_edit(Edit {
            line: Some(b"a".to_vec()),
            point: Some(1),
            mark: None,
        });
    }

    fn timeout_event_hook(&mut self, kind: TimeoutEvent, editor: &mut HookEditor<'_>) {
        assert_eq!(kind, TimeoutEvent::ReadDeadline);
        assert!(editor.invoke_named_command("possible-completions", 1));
    }

    fn complete(
        &mut self,
        _: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        self.complete_calls += 1;
        Some(CompletionResponse {
            candidates: self
                .names
                .iter()
                .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
                .collect(),
            ..Default::default()
        })
    }

    fn display_completion_matches(
        &mut self,
        _: CompletionDisplayContext<'_>,
        editor: &mut HookEditor<'_>,
    ) -> Option<String> {
        self.display_calls += 1;
        if self.edit_draft {
            editor.insert_text(b"!");
        }
        self.display_text.map(str::to_owned)
    }
}

fn deadline_listing_editor(rows: u16) -> Editor<MemoryTerminal> {
    let mut terminal = MemoryTerminal::with_events(Vec::new());
    terminal.rows = rows;
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    pin_terminal_defaults(&mut editor);
    editor
}

#[test]
fn read_deadline_hook_runs_synchronous_completion_display_hook() {
    let mut editor = deadline_listing_editor(24);
    let mut hooks = DeadlineListingHooks {
        names: &["alpha", "apricot"],
        display_text: Some("custom listing"),
        edit_draft: true,
        complete_calls: 0,
        display_calls: 0,
    };
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut hooks
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    assert_eq!((hooks.complete_calls, hooks.display_calls), (1, 1));
    assert!(editor.terminal().out.contains("custom listing"));
    assert!(
        editor.terminal().out.contains("a!"),
        "{:?}",
        editor.terminal().out
    );
}

#[test]
fn read_deadline_hook_renders_completion_listing_that_fits_without_paging() {
    let mut editor = deadline_listing_editor(24);
    let mut hooks = DeadlineListingHooks {
        names: &["alpha", "apricot"],
        display_text: None,
        edit_draft: false,
        complete_calls: 0,
        display_calls: 0,
    };
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut hooks
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    assert_eq!((hooks.complete_calls, hooks.display_calls), (1, 1));
    let output = &editor.terminal().out;
    assert!(
        output.contains("alpha") && output.contains("apricot"),
        "{output:?}"
    );
    assert!(
        !output.contains("Display all") && !output.contains("--More--"),
        "{output:?}"
    );
}

#[test]
fn read_deadline_hook_does_not_enter_completion_pager() {
    let mut editor = deadline_listing_editor(2);
    editor.load_inputrc_str("set page-completions on").unwrap();
    let mut hooks = DeadlineListingHooks {
        names: &["alpha", "apricot", "avocado", "almond"],
        display_text: None,
        edit_draft: false,
        complete_calls: 0,
        display_calls: 0,
    };
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut hooks
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    assert_eq!((hooks.complete_calls, hooks.display_calls), (1, 1));
    let output = &editor.terminal().out;
    assert!(
        !output.contains("--More--") && !output.contains("Display all"),
        "{output:?}"
    );
}

#[test]
fn read_deadline_hook_suppressed_paging_leaves_no_blank_row() {
    // Narrow the listing so four candidates need four rows while the
    // two-row terminal pages after one: at the read deadline the pager is
    // suppressed, so no listing row may move the cursor below the line.
    let mut editor = deadline_listing_editor(2);
    editor.load_inputrc_str("set page-completions on").unwrap();
    editor
        .load_inputrc_str("set completion-display-width 10")
        .unwrap();
    let mut hooks = DeadlineListingHooks {
        names: &["alpha", "apricot", "avocado", "almond"],
        display_text: None,
        edit_draft: false,
        complete_calls: 0,
        display_calls: 0,
    };
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut hooks
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    assert_eq!((hooks.complete_calls, hooks.display_calls), (1, 1));
    let output = &editor.terminal().out;
    assert!(
        !output.contains("alpha")
            && !output.contains("apricot")
            && !output.contains("--More--")
            && !output.contains("Display all"),
        "{output:?}"
    );
    assert_eq!(output, "timed> a\r\n");
}

#[test]
fn blocking_char_count_read_accepts_three_multibyte_chars_and_keeps_batch_tail() {
    let line = "あいう".as_bytes().to_vec();
    assert_eq!(line.len(), 9);
    let mut input = line.clone();
    input.extend_from_slice(b"z\r");
    let terminal = MemoryTerminal::with_events(vec![bytes(&input)]).with_utf8_byte_io();
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::Characters(NonZeroUsize::new(3).unwrap())),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(line)
    );
    assert_eq!(
        editor.read_line(Prompt::new("next> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"z".to_vec())
    );
}

#[test]
fn blocking_char_count_counts_invalid_bytes_as_single_characters() {
    let terminal =
        MemoryTerminal::with_events(vec![bytes(&[0xff, 0xfe, b'x', b'\r'])]).with_utf8_byte_io();
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());

    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("> "),
                ReadOptions::default()
                    .with_limit(ReadLimit::Characters(NonZeroUsize::new(2).unwrap())),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(vec![0xff, 0xfe])
    );
    assert_eq!(
        editor.read_line(Prompt::new("next> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"x".to_vec())
    );
}

#[test]
fn temporary_message_on_wrapped_prompt_matches_p6_message_rows_and_restores_input() {
    let mut editor = editor(24);
    editor.terminal_mut().columns = 20;
    editor.terminal_mut().trace_screen_ops = true;
    let output = editor.terminal_mut().capture_output();
    let mut read = editor
        .start_read_line(Prompt::new("prompt> "), &mut ())
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"abcdefghijklmnopqrstuvwxy"), &mut ())
            .unwrap(),
        Poll::Pending
    );

    let render = |output: &str| {
        let mut screen = screen::Screen::new(24, 20);
        screen.feed(output.as_bytes());
        screen
    };
    let initial = output.lock().unwrap().clone();
    let initial = render(&initial);
    let mut p6 = screen::Screen::new(24, 20);
    p6.feed(b"prompt> abcdefghijklmnopqrstuvwxy");
    assert_eq!(initial.rows_text(), p6.rows_text());
    assert_eq!(initial.cursor(), p6.cursor());

    read.set_message("P6_ECHO_AREA_MARKER").unwrap();
    let message = output.lock().unwrap().clone();
    let message = render(&message);
    p6.feed(b"\x1b[A\rP6_ECHO_AREA_MARKERabcdefghijklmnopqrstuvwxy");
    assert_eq!(message.rows_text(), p6.rows_text());
    assert_eq!(message.cursor(), p6.cursor());

    assert_eq!(read.feed(bytes(b"z"), &mut ()).unwrap(), Poll::Pending);
    let typed = output.lock().unwrap().clone();
    let typed = render(&typed);
    p6.feed(b"z");
    assert_eq!(typed.rows_text(), p6.rows_text());
    assert_eq!(typed.cursor(), p6.cursor());

    read.clear_message().unwrap();
    assert_eq!(read.snapshot().unwrap().line, b"abcdefghijklmnopqrstuvwxyz");
    let cleared = output.lock().unwrap().clone();
    let cleared = render(&cleared);
    // The captured p6 clear+forced stage applied unmodified.
    p6.feed(b"\x1b[A\x1b[A\rprompt> abcdefghijklm\x1b[6Pnopqrstuvwxyz\r\n\r\x1b[K\x1b[A\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[Cprompt> abcdefghijklmnopqrstuvwxyz");
    assert_eq!(p6.rows_text()[0], "prompt> abcdefghijkl");
    assert_eq!(p6.rows_text()[1], "mnopqrstuvwxyzprompt");
    assert_eq!(p6.rows_text()[2], "> abcdefghijklmnopqr");
    assert_eq!(p6.rows_text()[3], "stuvwxyz");
    assert_eq!(p6.cursor(), (3, 8));
    assert!(!p6.shows("P6_ECHO_AREA_MARKER"));
    assert_eq!(cleared.rows_text()[0], "prompt> abcdefghijkl");
    assert_eq!(cleared.rows_text()[1], "mnopqrstuvwxyz");
    assert_eq!(cleared.cursor(), (1, 14));
    assert!(!cleared.shows("P6_ECHO_AREA_MARKER"));

    assert_eq!(
        read.feed(bytes(b"\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"abcdefghijklmnopqrstuvwxyz".to_vec()))
    );
}

#[test]
fn persistent_read_timeout_applies_to_next_blocking_read_until_cleared() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    assert_eq!(editor.read_timeout(), None);

    editor.set_read_timeout(Duration::ZERO);
    assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
    assert_eq!(
        editor.read_line(Prompt::new("timed> "), &mut ()).unwrap(),
        ReadlineResult::TimedOut
    );
    // The setting persists across the timed-out read.
    assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
    assert_eq!(
        editor.read_line(Prompt::new("timed> "), &mut ()).unwrap(),
        ReadlineResult::TimedOut
    );

    editor.clear_read_timeout();
    assert_eq!(editor.read_timeout(), None);
    editor.queue_input(b"ok\r");
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"ok".to_vec())
    );
}

#[test]
fn explicit_blocking_timeout_wins_over_persistent_setting() {
    let terminal = MemoryTerminal::with_events(Vec::new());
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor.set_read_timeout(Duration::from_secs(60));
    // Explicit zero expires immediately even though the persistent budget is long.
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("timed> "),
                ReadOptions::default().with_timeout(Duration::ZERO),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::TimedOut
    );
    // The explicit read does not change the stored setting.
    assert_eq!(editor.read_timeout(), Some(Duration::from_secs(60)));

    // Explicit long budget wins over a stored immediate timeout.
    editor.set_read_timeout(Duration::ZERO);
    editor.queue_input(b"ok\r");
    assert_eq!(
        editor
            .read_line_with(
                Prompt::new("> "),
                ReadOptions::default().with_timeout(Duration::from_secs(60)),
                &mut ()
            )
            .unwrap(),
        ReadlineResult::Line(b"ok".to_vec())
    );
    assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
}

#[test]
fn persistent_timeout_set_from_bound_command_leaves_active_blocking_read_live() {
    struct SetTimeout;
    impl Hooks for SetTimeout {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "set-timeout");
            assert_eq!(editor.read_timeout(), None);
            editor.set_read_timeout(Duration::ZERO);
            assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
            // The active read keeps its sampled (unlimited) deadline.
            assert_eq!(editor.timeout_remaining(), None);
        }
    }

    let terminal = MemoryTerminal::with_events(vec![bytes(b"\x0fhi\r")]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "set-timeout")
        .unwrap();
    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut SetTimeout)
            .unwrap(),
        ReadlineResult::Line(b"hi".to_vec())
    );
    // The command's setting persists for the next read.
    assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
    assert_eq!(
        editor.read_line(Prompt::new("> "), &mut ()).unwrap(),
        ReadlineResult::TimedOut
    );
}

#[test]
fn persistent_timeout_set_from_hook_leaves_active_read_live() {
    struct SetFromPreInput;
    impl Hooks for SetFromPreInput {
        fn pre_input(&mut self, editor: &mut StartupEditor<'_>) {
            assert_eq!(editor.read_timeout(), None);
            editor.set_read_timeout(Duration::ZERO);
            assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
            assert_eq!(editor.timeout_remaining(), None);
        }
    }

    let terminal = MemoryTerminal::with_events(vec![bytes(b"hi\r")]);
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    let mut editor = Editor::new(config, terminal, History::new());
    assert_eq!(
        editor
            .read_line(Prompt::new("> "), &mut SetFromPreInput)
            .unwrap(),
        ReadlineResult::Line(b"hi".to_vec())
    );
    assert_eq!(editor.read_timeout(), Some(Duration::ZERO));
}

#[test]
fn host_session_inherits_persistent_timeout_and_command_change_keeps_active_deadline() {
    struct SetTimeout;
    impl Hooks for SetTimeout {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "set-timeout");
            editor.set_read_timeout(Duration::from_secs(60));
        }
    }

    let mut editor = editor(24);
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "set-timeout")
        .unwrap();

    // No persistent budget: host reads start unlimited.
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut SetTimeout)
        .unwrap();
    assert_eq!(read.next_timeout(), None);
    assert_eq!(
        read.with_configuration(|config| config.read_timeout())
            .unwrap(),
        None
    );
    // The bound command stores a 60 s budget but the active read stays live.
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut SetTimeout).unwrap(),
        Poll::Pending
    );
    assert_eq!(
        read.with_configuration(|config| config.read_timeout())
            .unwrap(),
        Some(Duration::from_secs(60))
    );
    // The active read sampled no deadline, so it stays unlimited even though
    // a 60 s budget is now stored for later reads.
    assert_eq!(read.next_timeout(), None);
    // Accept the line.
    assert_eq!(
        read.feed(bytes(b"hi\r"), &mut SetTimeout).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"hi".to_vec()))
    );
    drop(read);
    // The next host read inherits the stored budget.
    let read = editor
        .start_read_line(Prompt::new("> "), &mut SetTimeout)
        .unwrap();
    let wait = read.next_timeout().unwrap();
    assert!(wait <= Duration::from_secs(60));
    assert!(wait > Duration::ZERO);
    drop(read);
}

#[test]
fn host_session_clear_keeps_active_deadline_but_frees_next_read() {
    struct ClearTimeout;
    impl Hooks for ClearTimeout {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "clear-timeout");
            editor.clear_read_timeout();
        }
    }

    let mut editor = editor(24);
    editor.set_read_timeout(Duration::from_secs(60));
    editor
        .bind_api()
        .bind_application_command(r#""\C-o""#, "clear-timeout")
        .unwrap();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut ClearTimeout)
        .unwrap();
    let before = read.next_timeout().unwrap();
    assert!(before <= Duration::from_secs(60));
    assert_eq!(
        read.feed(bytes(b"\x0f"), &mut ClearTimeout).unwrap(),
        Poll::Pending
    );
    // The stored budget is cleared but the active deadline keeps elapsing.
    assert_eq!(
        read.with_configuration(|config| config.read_timeout())
            .unwrap(),
        None
    );
    let after = read.next_timeout().unwrap();
    assert!(after <= before);
    drop(read);
    assert_eq!(editor.read_timeout(), None);
    // The next read starts unlimited.
    let mut next = editor
        .start_read_line(Prompt::new("> "), &mut ClearTimeout)
        .unwrap();
    assert_eq!(next.next_timeout(), None);
    assert_eq!(
        next.feed(bytes(b"ok\r"), &mut ClearTimeout).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"ok".to_vec()))
    );
    drop(next);
}

#[test]
fn host_with_configuration_timeout_change_keeps_active_deadline() {
    let mut editor = editor(24);
    assert_eq!(
        editor.set_paren_blink_timeout(Duration::from_millis(20)),
        Duration::from_millis(500)
    );
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(read.next_timeout(), None);
    read.with_configuration(|config| {
        assert_eq!(
            config.set_paren_blink_timeout(Duration::ZERO),
            Duration::from_millis(20)
        );
        config.set_read_timeout(Duration::from_secs(60));
    })
    .unwrap();
    assert_eq!(
        read.with_configuration(|config| config.read_timeout())
            .unwrap(),
        Some(Duration::from_secs(60))
    );
    // The active read sampled no deadline, so it stays pending without a timer.
    assert_eq!(read.next_timeout(), None);
    assert_eq!(
        read.feed(bytes(b"ok\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"ok".to_vec()))
    );
    drop(read);
    let read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    let wait = read.next_timeout().unwrap();
    assert!(wait <= Duration::from_secs(60));
    drop(read);
}

#[test]
fn nested_host_read_inherits_persistent_timeout_while_outer_keeps_deadline() {
    let mut editor = editor(24);
    editor.set_read_timeout(Duration::from_secs(60));
    let outer = editor
        .start_read_line(Prompt::new("outer> "), &mut ())
        .unwrap();
    let outer_wait = outer.next_timeout().unwrap();
    assert!(outer_wait <= Duration::from_secs(60));
    let mut suspended = outer.suspend().unwrap();
    let nested = suspended
        .start_nested_read_line(Prompt::new("inner> "), &mut ())
        .unwrap();
    let nested_wait = nested.next_timeout().unwrap();
    assert!(nested_wait <= Duration::from_secs(60));
    assert!(nested_wait > Duration::ZERO);
    drop(nested);
    let mut outer = suspended.resume().unwrap();
    let resumed_wait = outer.next_timeout().unwrap();
    assert!(resumed_wait <= Duration::from_secs(60));
    assert_eq!(
        outer.feed(bytes(b"ok\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"ok".to_vec()))
    );
    drop(outer);
}
