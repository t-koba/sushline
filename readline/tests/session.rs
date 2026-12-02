mod common;

use common::MemoryTerminal;
use readline::{
    CompletionCandidate, CompletionRequest, CompletionResponse, Config, Edit, Editor, History,
    Hooks, InputrcPath, Prompt, ReadlineError, ReadlineResult, TerminalEvent,
};
use std::io;
use std::task::Poll;
use std::time::Duration;

fn editor(rows: u16) -> Editor<MemoryTerminal> {
    let mut terminal = MemoryTerminal::with_events(Vec::new());
    terminal.reject_reads = true;
    terminal.rows = rows;
    let config = Config {
        inputrc_path: InputrcPath::Disabled,
        ..Config::default()
    };
    Editor::new(config, terminal, History::new())
}

fn bytes(input: &[u8]) -> TerminalEvent {
    TerminalEvent::Bytes(input.to_vec())
}

#[test]
fn host_feeds_a_line_and_polls_the_next_lines_queued_bytes() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set enable-bracketed-paste on")
        .unwrap();
    let mut hooks = ();
    let prompt = || Prompt::new("> ");
    let mut read = editor.start_read_line(prompt(), &mut hooks).unwrap();
    assert_eq!(read.poll(&mut hooks).unwrap(), Poll::Pending);
    assert_eq!(
        read.feed(bytes(b"hello"), &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(
        read.feed(bytes(b"\rnext\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"hello".to_vec()))
    );
    assert!(read.poll(&mut hooks).is_err());
    drop(read);
    assert!(editor.terminal().out.ends_with("\x1b[?2004l"));

    let mut read = editor.start_read_line(prompt(), &mut hooks).unwrap();
    assert_eq!(
        read.poll(&mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"next".to_vec()))
    );
}

struct RawPrefill;

impl Hooks for RawPrefill {
    fn pre_input(&mut self) -> Option<Edit> {
        Some(Edit {
            line: Some(vec![0xff, b'a']),
            point: Some(2),
            mark: Some(None),
        })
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

#[test]
fn completion_confirmation_and_pager_wait_for_host_events() {
    struct Completions;
    impl Hooks for Completions {
        fn complete(&mut self, _: CompletionRequest) -> Option<CompletionResponse> {
            Some(CompletionResponse {
                common_prefix: None,
                candidates: ["first", "second"]
                    .into_iter()
                    .map(|text| CompletionCandidate {
                        replacement: text.as_bytes().to_vec(),
                        display: None,
                    })
                    .collect(),
                options: Default::default(),
            })
        }
    }
    let mut editor = editor(2);
    editor
        .load_inputrc_str(
            "set completion-query-items 1\nset page-completions on\nset completion-display-width 8",
        )
        .unwrap();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut Completions)
        .unwrap();
    assert_eq!(
        read.feed(bytes(b"\x1b?"), &mut Completions).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.poll(&mut Completions).unwrap(), Poll::Pending);
    read.write_message("waiting for confirmation").unwrap();
    assert_eq!(
        read.feed(bytes(b"y"), &mut Completions).unwrap(),
        Poll::Pending
    );
    read.write_message("waiting for pager").unwrap();
    assert_eq!(
        read.feed(bytes(b"qhello\r"), &mut Completions).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"hello".to_vec()))
    );
    drop(read);
    let output = &editor.terminal().out;
    assert!(
        output.contains(
            "\r\nwaiting for confirmation\r\n> \r\nDisplay all 2 possibilities? (y or n)"
        )
    );
    assert!(output.contains("\r\nwaiting for pager\r\n> \r\n--More--"));
    assert!(!output.contains("second"));
}

#[test]
fn host_timeout_resolves_a_partial_key_sequence() {
    let mut editor = editor(24);
    editor
        .load_inputrc_str("set keyseq-timeout 60000\n\"ab\": accept-line")
        .unwrap();
    let mut hooks = ();
    let mut read = editor
        .start_read_line(Prompt::new("> "), &mut hooks)
        .unwrap();

    assert_eq!(read.feed(bytes(b"a"), &mut hooks).unwrap(), Poll::Pending);
    assert!(read.next_timeout().is_some());
    assert_eq!(
        read.feed(TerminalEvent::Timeout, &mut hooks).unwrap(),
        Poll::Pending
    );
    assert_eq!(read.next_timeout(), None);
    assert_eq!(
        read.feed(bytes(b"\r"), &mut hooks).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"a".to_vec()))
    );
}
