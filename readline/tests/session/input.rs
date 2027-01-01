use super::*;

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
