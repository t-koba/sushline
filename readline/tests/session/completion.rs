use super::*;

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
