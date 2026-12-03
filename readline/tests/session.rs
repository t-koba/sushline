mod common;

use common::MemoryTerminal;
use readline::{
    CompletionCandidate, CompletionRequest, CompletionResponse, Config, Edit, EditingMode, Editor,
    History, Hooks, InputrcPath, Prompt, ReadLineSnapshot, ReadlineError, ReadlineResult,
    TerminalEvent,
};
use std::io;
use std::task::Poll;
use std::time::{Duration, Instant};

fn editor(rows: u16) -> Editor<MemoryTerminal> {
    editor_with_mode(rows, EditingMode::Emacs)
}

fn editor_with_mode(rows: u16, editing_mode: EditingMode) -> Editor<MemoryTerminal> {
    let mut terminal = MemoryTerminal::with_events(Vec::new());
    terminal.reject_reads = true;
    terminal.rows = rows;
    let config = Config {
        editing_mode,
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
    assert_eq!(
        read.snapshot(),
        Some(ReadLineSnapshot {
            line: b"\xffa",
            point: 1,
            mark: Some(1),
        })
    );

    read.set_prompt(Prompt::new("async> ")).unwrap();
    assert_eq!(
        read.snapshot(),
        Some(ReadLineSnapshot {
            line: b"\xffa",
            point: 1,
            mark: Some(1),
        })
    );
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
fn session_deadline_is_reported_and_can_be_cleared() {
    let mut editor = editor(24);
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(read.next_timeout(), None);
    let deadline = Instant::now() + Duration::from_secs(120);
    read.set_deadline(Some(deadline)).unwrap();
    let timeout = read.next_timeout().unwrap();
    assert!(timeout <= Duration::from_secs(120));

    read.set_deadline(None).unwrap();
    assert_eq!(read.next_timeout(), None);
    assert_eq!(read.poll(&mut ()).unwrap(), Poll::Pending);
}

#[test]
fn session_deadline_preempts_late_input_and_preserves_it_for_the_next_read() {
    let mut editor = editor(24);
    let mut read = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    read.set_deadline(Some(Instant::now() - Duration::from_secs(1)))
        .unwrap();
    assert_eq!(read.next_timeout(), Some(Duration::ZERO));
    assert_eq!(
        read.feed(bytes(b"later"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::TimedOut)
    );
    assert!(read.snapshot().is_none());
    assert!(read.poll(&mut ()).is_err());
    drop(read);

    let mut next = editor.start_read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(next.poll(&mut ()).unwrap(), Poll::Pending);
    assert_eq!(next.snapshot().unwrap().line, b"later");
    assert_eq!(
        next.feed(bytes(b"\r"), &mut ()).unwrap(),
        Poll::Ready(ReadlineResult::Line(b"later".to_vec()))
    );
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
    assert_eq!(
        read.snapshot(),
        Some(ReadLineSnapshot {
            line: b"\xffab",
            point: 1,
            mark: Some(2),
        })
    );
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
    assert_eq!(
        read.snapshot(),
        Some(ReadLineSnapshot {
            line: b"aoneb",
            point: 4,
            mark: Some(1),
        })
    );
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

fn completion_editor() -> Editor<MemoryTerminal> {
    let mut editor = editor(2);
    editor
        .load_inputrc_str(
            "set completion-query-items 1\nset page-completions on\nset completion-display-width 8",
        )
        .unwrap();
    editor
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
    assert!(output.contains("\r\nwaiting for pager\r\npager> \r\n--More--"));
    assert!(output.contains("pager> hello"));
    assert!(!output.contains("second"));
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
