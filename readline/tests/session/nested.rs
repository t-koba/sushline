use super::*;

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
