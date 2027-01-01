use super::*;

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
