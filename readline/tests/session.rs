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

#[path = "session/completion.rs"]
mod completion;
#[path = "session/deadlines.rs"]
mod deadlines;
#[path = "session/display.rs"]
mod display;
#[path = "session/geometry.rs"]
mod geometry;
#[path = "session/hooks.rs"]
mod hooks;
#[path = "session/input.rs"]
mod input;
#[path = "session/nested.rs"]
mod nested;
#[path = "session/rendering.rs"]
mod rendering;
