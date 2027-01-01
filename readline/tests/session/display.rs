use super::*;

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
