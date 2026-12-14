use super::*;

#[test]
fn terminal_size_query_error_uses_default_dimensions() {
    let mut terminal = MemoryTerminal::with_events(Vec::new());
    terminal.size_error = true;
    let line = Editor::new(Config::default(), terminal, History::new());

    assert_eq!(
        line.usable_terminal_size(),
        TerminalSize {
            columns: 80,
            rows: 24,
        }
    );
}

/// The display model follows the diagnostic sink.
///
/// A diagnostic that reaches the terminal's own screen moves the terminal
/// cursor, so the tracked cursor row moves with it. A diagnostic that goes
/// to a separate sink leaves the terminal display untouched, so the next
/// redisplay starts at the rendered line again instead of erasing what the
/// terminal already showed above it.
#[test]
fn diagnostic_row_tracking_follows_the_sink() {
    let message = "readline: maximum macro execution nesting level exceeded";

    // A sink on the terminal's own screen: the message is written below
    // the rendered line and occupies the rows it wraps to.
    let mut line = Editor::new(
        Config::default(),
        MemoryTerminal::with_events(Vec::new()),
        History::new(),
    );
    line.terminal.columns = 20;
    line.terminal.diagnostics_on_screen = true;
    let mut state = EditorState::new(Prompt::new("> "), None);
    // The rendered line occupies two terminal rows and the cursor is on
    // the second one.
    state.display.rendered_rows = 1;
    state.display.rendered_cursor_row = 1;

    line.write_diagnostic_below_rendered_line(&mut state, message)
        .unwrap();

    // The message wraps to two rows at twenty columns, and its terminator
    // takes the row below them.
    assert_eq!(state.display.rendered_cursor_row, 5);
    assert!(line.terminal.out.contains("\r\n"));

    // A sink on another stream: the message never reaches the screen, so
    // the tracked cursor row stays where the last redisplay left it.
    let mut line = Editor::new(
        Config::default(),
        MemoryTerminal::with_events(Vec::new()),
        History::new(),
    );
    line.terminal.columns = 20;
    let mut state = EditorState::new(Prompt::new("> "), None);
    state.display.rendered_rows = 1;
    state.display.rendered_cursor_row = 1;

    line.write_diagnostic_below_rendered_line(&mut state, message)
        .unwrap();

    assert_eq!(state.display.rendered_cursor_row, 1);
    assert_eq!(line.terminal.out, "");
    assert_eq!(line.terminal.diagnostics, format!("{message}\n"));
}

/// The redisplay after a diagnostic must not start above the rendered line.
///
/// The rendered line fills two terminal rows at twenty columns, so a
/// redisplay that starts above its first row erases output the terminal
/// already showed.
#[test]
fn diagnostic_to_a_separate_sink_keeps_the_redisplay_on_the_rendered_line() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"0123456789ABCDEFGHIJ".to_vec()),
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"Z".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.terminal.columns = 20;
    line.load_inputrc_str("\"\\C-o\": \"x\\C-oS\"").unwrap();

    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();

    assert!(
        line.terminal
            .diagnostics
            .contains("readline: maximum macro execution nesting level exceeded")
    );
    // The rendered line fills two rows, so the redisplay never moves the
    // cursor above its first row.
    assert!(
        line.terminal.moved_up.iter().all(|&rows| rows <= 1),
        "{:?}",
        line.terminal.moved_up
    );
    assert!(matches!(result, ReadlineResult::Line(_)));
}

/// The pending numeric argument is drawn in place of the prompt.
///
/// GNU Readline 8.3 draws `(arg: N) ` where the prompt would be while a
/// numeric argument is pending, and the indicator grows with the argument
/// (Bash 5.3 PTY observation on the host's Readline 8.3).
#[test]
fn a_pending_numeric_argument_draws_the_gnu_indicator_in_place_of_the_prompt() {
    let line = Editor::new(
        Config::default(),
        MemoryTerminal::with_events(Vec::new()),
        History::new(),
    );
    let mut state = EditorState::new(Prompt::new("P> "), None);

    assert_eq!(line.effective_prompt(&state).0, "P> ");

    state.numeric_arg = Some(3);
    let (prompt, width) = line.effective_prompt(&state);
    assert_eq!(prompt, "(arg: 3) ");
    assert_eq!(width, 9);

    // The indicator grows with the argument, and a sign-only prefix shows
    // its sign.
    state.numeric_arg = Some(34);
    assert_eq!(line.effective_prompt(&state).0, "(arg: 34) ");
    state.numeric_arg = Some(-1);
    assert_eq!(line.effective_prompt(&state).0, "(arg: -1) ");

    // A leading zero is an argument of its own.
    state.numeric_arg = Some(0);
    assert_eq!(line.effective_prompt(&state).0, "(arg: 0) ");

    state.numeric_arg = None;
    assert_eq!(line.effective_prompt(&state).0, "P> ");
}

/// The indicator is drawn while the argument is pending, and the prompt
/// returns once the argument is consumed.
#[test]
fn the_numeric_argument_indicator_is_drawn_until_the_argument_is_consumed() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x1b3x\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("P> "), &mut ());

    assert_eq!(result.unwrap(), ReadlineResult::Line(b"xxx".to_vec()));
    let out = line.terminal.out.clone();
    assert!(
        out.contains("(arg: 3) "),
        "the pending argument must be drawn: {out:?}"
    );
    assert!(
        out.contains("P> xxx"),
        "the prompt must return with the consumed argument: {out:?}"
    );
}

/// A wide prompt glyph that cannot fit at the origin wraps before the glyph.
#[test]
fn wide_prompt_wraps_before_using_the_nonzero_origin_buffer() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.terminal.columns = 8;
    line.set_initial_column(7);

    line.read_line(Prompt::new("界"), &mut ()).unwrap();

    assert_eq!(line.terminal.moved_columns.first(), Some(&7));
    assert_eq!(line.terminal.moved_columns.last(), Some(&2));
}

/// Host-supplied starting columns keep unterminated output on the first row.
///
/// With a nonzero origin the first render moves to that column instead of
/// column zero, the cursor math includes the origin, and the value is
/// one-shot: the next read returns to column zero.
#[test]
fn initial_column_is_one_shot_and_offsets_the_first_frame() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.terminal.columns = 80;
    line.set_initial_column(4);
    line.read_line(Prompt::new("P> "), &mut ()).unwrap();
    // First render starts at the origin; the cursor ends after it.
    assert_eq!(line.terminal.moved_columns[0], 4);
    assert_eq!(line.terminal.moved_columns.last(), Some(&7));
    assert!(!line.terminal.moved_columns.contains(&0));

    // The one-shot value is consumed: the next read starts at column zero.
    line.terminal
        .events
        .push_back(TerminalEvent::Bytes(b"\r".to_vec()));
    line.terminal.moved_columns.clear();
    line.read_line(Prompt::new("P> "), &mut ()).unwrap();
    assert_eq!(line.terminal.moved_columns[0], 0);
}

/// Reprints within the same read preserve the origin.
///
/// Typing after the initial render redraws from the origin instead of
/// clearing the host's preceding text.
#[test]
fn initial_column_survives_reprints_within_the_read() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"a\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.terminal.columns = 80;
    line.set_initial_column(3);
    let result = line.read_line(Prompt::new("P> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"a".to_vec()));
    assert!(!line.terminal.moved_columns.is_empty());
    assert!(
        line.terminal.moved_columns.iter().all(|col| *col >= 3),
        "reprints must not return to column zero: {:?}",
        line.terminal.moved_columns
    );
    assert!(line.terminal.out.contains("P> a"));
}

/// Origins beyond the right margin clamp to the last column.
#[test]
fn initial_column_clamps_to_the_last_visible_column() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.terminal.columns = 80;
    line.set_initial_column(10_000);
    line.read_line(Prompt::new("P> "), &mut ()).unwrap();
    assert_eq!(line.terminal.moved_columns[0], 79);
}

/// Cursor math honors the origin for single-row prompts only.
#[test]
fn a_new_display_frame_resets_the_initial_column() {
    let mut line = Editor::new(
        Config::default(),
        MemoryTerminal::with_events(Vec::new()),
        History::new(),
    );
    line.terminal.columns = 80;
    let mut state = EditorState::new(Prompt::new("P> "), None);
    state.display.initial_column = 4;
    assert_eq!(line.origin_column(&state), 4);

    line.end_display_output(&mut state).unwrap();

    assert_eq!(line.origin_column(&state), 0);
}

#[test]
fn prompt_base_column_uses_actual_prompt_cell_geometry() {
    let mut line = Editor::new(
        Config::default(),
        MemoryTerminal::with_events(Vec::new()),
        History::new(),
    );
    let mut state = EditorState::new(Prompt::new("P> "), None);
    state.display.initial_column = 4;
    let geometry = Prompt::new("P> ").horizontal_line();
    assert_eq!(line.buffer_base_column(&state, &geometry), 7);
    assert_eq!(line.current_buffer_base_column(&state), 7);

    // A row after an explicit CR/LF starts at column zero. A tab uses the
    // terminal's stop from the host-observed origin.
    let newline = Prompt::new("a\nb").horizontal_line();
    assert_eq!(line.buffer_base_column(&state, &newline), 1);
    let carriage_return = Prompt::new("a\rb").horizontal_line();
    assert_eq!(line.buffer_base_column(&state, &carriage_return), 1);
    let tab = Prompt::new("\t").horizontal_line();
    assert_eq!(line.buffer_base_column(&state, &tab), 8);

    // A wide prompt cell that cannot fit at the origin moves the edit point
    // past the skipped margin cell on the next row.
    line.terminal.columns = 8;
    state.display.initial_column = 7;
    let wide = Prompt::new("界").horizontal_line();
    assert_eq!(line.buffer_base_column(&state, &wide), 10);

    // Explicitly hidden spans stay at zero width for cursor math.
    let hidden = Prompt::new("\x01hidden\x02M").horizontal_line();
    line.terminal.columns = 80;
    state.display.initial_column = 0;
    assert_eq!(line.buffer_base_column(&state, &hidden), 1);
}

#[test]
fn right_prompt_is_drawn_when_it_fits_without_changing_accepted_input() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"x\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.terminal.columns = 40;

    let result = line
        .read_line(Prompt::new("> ").with_right_prompt("status"), &mut ())
        .unwrap();

    assert_eq!(result, ReadlineResult::Line(b"x".to_vec()));
    assert!(line.terminal.out.contains("status"));
    assert!(line.terminal.moved_columns.contains(&33));
    assert_eq!(line.terminal.moved_columns.last(), Some(&3));
}

#[test]
fn right_prompt_is_suppressed_when_it_overlaps_or_wraps() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.terminal.columns = 8;

    let result = line
        .read_line(Prompt::new("1234").with_right_prompt("abc"), &mut ())
        .unwrap();

    assert_eq!(result, ReadlineResult::Line(Vec::new()));
    assert!(!line.terminal.out.contains("abc"));

    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.terminal.columns = 8;

    line.read_line(Prompt::new("123456789").with_right_prompt("abc"), &mut ())
        .unwrap();

    assert!(!line.terminal.out.contains("abc"));
}

#[test]
fn right_prompt_preserves_genuine_marker_and_private_use_characters() {
    for text in ["x\u{200b}\u{200b}y", "x\u{200b}\u{e041}y"] {
        let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.terminal.columns = 40;

        line.read_line(Prompt::new("> ").with_right_prompt(text), &mut ())
            .unwrap();

        assert!(
            line.terminal.out.contains(text),
            "right prompt text {text:?} was corrupted in {:?}",
            line.terminal.out
        );
    }
}

/// Invalid prompt bytes are drawn verbatim and do not change acceptance.
///
/// GNU Readline 8.3-p6 emits `P\xff> ` verbatim (hex 50ff3e20) under LC_ALL=C
/// and C.UTF-8 and accepts `ok`. The built-in renderer must keep the raw byte
/// through wrapped and horizontal rendering; the lossy `visible()` view is
/// only for display as text.
#[test]
fn invalid_prompt_bytes_draw_verbatim_and_accept_unchanged() {
    use crate::buffer::rendered_string_to_bytes;
    let prompt = Prompt::from_bytes(vec![b'P', 0xff, b'>', b' ']);
    assert_eq!(prompt.width(), 4);
    assert_eq!(prompt.visible_bytes(), b"P\xff> ");
    // Both wrapped and horizontal rendering carry the raw byte.
    let rendered = prompt.horizontal_line().rendered_text();
    assert_eq!(
        rendered_string_to_bytes(&rendered),
        vec![b'P', 0xff, b'>', b' ']
    );
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"ok\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(prompt, &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"ok".to_vec()));
    // The effective frame renders to the exact prompt bytes plus the line.
    let state = EditorState::new(Prompt::from_bytes(vec![b'P', 0xff, b'>', b' ']), None);
    let (text, width) = line.effective_prompt(&state);
    assert_eq!(width, 4);
    assert_eq!(
        rendered_string_to_bytes(&text),
        vec![b'P', 0xff, b'>', b' ']
    );
}

/// A custom redisplay callback sees the exact prompt bytes.
#[test]
fn custom_redisplay_receives_exact_prompt_bytes() {
    use crate::redisplay::{RedisplayFrame, RedisplayIo};
    use std::sync::{Arc, Mutex};
    let seen: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let capture = seen.clone();
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.set_redisplay_callback(move |ctx, mut io: RedisplayIo<'_>| {
        capture.lock().unwrap().push(ctx.prompt_bytes.to_vec());
        io.write_bytes(ctx.prompt_bytes)?;
        Ok(RedisplayFrame::single_line())
    });
    let result = line
        .read_line(Prompt::from_bytes(vec![b'P', 0xff, b'>', b' ']), &mut ())
        .unwrap();
    assert_eq!(result, ReadlineResult::Line(Vec::new()));
    let seen = seen.lock().unwrap();
    assert!(!seen.is_empty());
    for bytes in seen.iter() {
        assert_eq!(bytes, &vec![b'P', 0xff, b'>', b' ']);
    }
}
