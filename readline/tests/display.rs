mod common;

use common::MemoryTerminal;
use readline::{
    Config, Editor, History, HookAccess, Prompt, ReadlineResult, TerminalEvent, TerminalSize,
};

fn output_through_last_newline(out: &str) -> &str {
    let end = out
        .rfind("\r\n")
        .expect("rendered output ends with a newline")
        + 2;
    &out[..end]
}

#[test]
fn mark_modified_lines_adds_prompt_marker_for_changed_history_line() {
    let mut history = History::new();
    history.push("abcdef");
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(b"Z".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str("set mark-modified-lines on").unwrap();
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("abcdefZ".as_bytes().to_vec()));
    assert!(line.terminal().out.contains("*> abcdefZ"));
}

#[test]
fn horizontal_scroll_mode_renders_window_around_point() {
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcdefghijkl".to_vec()),
        TerminalEvent::Bytes(vec![1]),
        TerminalEvent::Bytes(vec![5]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.columns = 8;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set horizontal-scroll-mode on")
        .unwrap();
    let _ = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert!(line.terminal().out.contains("<jkl"));
    assert!(line.terminal().out.contains("> abcd>"));
    assert_eq!(line.terminal().moved_columns.last(), Some(&4));
    assert!(!line.terminal().out.contains("> abcdefghijkl"));
}

#[test]
fn horizontal_scroll_mode_retains_margin_between_render_events() {
    let text = "0123456789".repeat(10);
    for chunk in [1, 10, 100] {
        let mut events: Vec<_> = text
            .as_bytes()
            .chunks(chunk)
            .map(|bytes| TerminalEvent::Bytes(bytes.to_vec()))
            .collect();
        events.push(TerminalEvent::Bytes(vec![1]));
        events.push(TerminalEvent::Bytes(vec![5]));
        events.push(TerminalEvent::Bytes(vec![b'\r']));
        let terminal = MemoryTerminal::with_events(events);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("set horizontal-scroll-mode on")
            .unwrap();
        assert_eq!(
            line.read_line(Prompt::new("P>"), &mut ()).unwrap(),
            ReadlineResult::Line(text.as_bytes().to_vec())
        );
        let end = text.len() / chunk;
        let col = match chunk {
            1 => 76,
            10 => 72,
            _ => 52,
        };
        // Two column moves per redisplay: return to origin, then place point.
        assert_eq!(line.terminal().moved_columns[2 * end + 1], col);
        assert_eq!(line.terminal().moved_columns[2 * (end + 1) + 1], 2);
        assert_eq!(line.terminal().moved_columns[2 * (end + 2) + 1], 52);
        assert!(line.terminal().out.contains(&format!("P>{}>", &text[..76])));
        assert!(line.terminal().out.contains(&format!("<{}", &text[49..])));
    }
}

#[test]
fn horizontal_scroll_mode_matches_bytewise_ascii_prompt_checkpoint() {
    let mut events = vec![TerminalEvent::Bytes(vec![b'a']); 90];
    events.push(TerminalEvent::Bytes(vec![b'\r']));
    let mut line = Editor::new(
        Config::default(),
        MemoryTerminal::with_events(events),
        History::new(),
    );
    line.load_inputrc_str("set horizontal-scroll-mode on")
        .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("SUSHLINE_READY>"), &mut ())
            .unwrap(),
        ReadlineResult::Line(vec![b'a'; 90])
    );
    assert!(
        output_through_last_newline(&line.terminal().out)
            .ends_with(&format!("<{}\r\n", "a".repeat(52)))
    );
    assert_eq!(line.terminal().moved_columns.last(), Some(&53));
}

#[test]
fn horizontal_scroll_mode_restores_full_line_after_deletion() {
    let text = "0123456789".repeat(10);
    let mut events: Vec<_> = text
        .bytes()
        .map(|byte| TerminalEvent::Bytes(vec![byte]))
        .collect();
    events.push(TerminalEvent::Bytes(vec![5])); // Ctrl-E
    events.extend((0..80).map(|_| TerminalEvent::Bytes(vec![0x7f])));
    events.push(TerminalEvent::Bytes(vec![b'\r']));
    let mut line = Editor::new(
        Config::default(),
        MemoryTerminal::with_events(events),
        History::new(),
    );
    line.load_inputrc_str("set horizontal-scroll-mode on")
        .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("P>"), &mut ()).unwrap(),
        ReadlineResult::Line(text.as_bytes()[..20].to_vec())
    );
    // Initial activation at width 78, before the line overflows the row.
    for (len, column) in [(75, 77), (76, 52), (77, 53)] {
        assert_eq!(line.terminal().moved_columns[2 * len + 1], column);
    }
    // Deletion retains the scrolled margin at widths 79/78/77. Width 76
    // restores the full prompt; merely fitting columns-1 is not enough.
    for len in [77, 76, 75, 74] {
        let column = if len >= 75 { len + 2 - 26 } else { len + 2 };
        let render = 101 + (100 - len);
        assert_eq!(
            line.terminal().moved_columns[2 * render + 1] as usize,
            column
        );
    }
    assert!(
        line.terminal()
            .out
            .contains(&format!("P>{}\r\n", &text[..20]))
    );
    assert_eq!(line.terminal().moved_columns.last(), Some(&22));
}

#[test]
fn horizontal_scroll_mode_keeps_long_line_history_below_activation_edge() {
    let text = "0123456789".repeat(10);
    let mut events = vec![
        TerminalEvent::Bytes(text.as_bytes().to_vec()),
        TerminalEvent::Bytes(vec![1]),
        TerminalEvent::Bytes(vec![5]),
    ];
    events.extend(vec![TerminalEvent::Bytes(vec![2]); 50]);
    events.push(TerminalEvent::Bytes(vec![b'\r']));
    let mut line = Editor::new(
        Config::default(),
        MemoryTerminal::with_events(events),
        History::new(),
    );
    line.load_inputrc_str("set horizontal-scroll-mode on")
        .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("P>"), &mut ()).unwrap(),
        ReadlineResult::Line(text.as_bytes().to_vec())
    );
    for point in [77, 76, 75, 74, 50] {
        let column = if point >= 75 {
            point + 2 - 50
        } else {
            point + 2
        };
        let render = 3 + (100 - point);
        assert_eq!(
            line.terminal().moved_columns[2 * render + 1] as usize,
            column
        );
    }
    assert!(
        output_through_last_newline(&line.terminal().out)
            .ends_with(&format!("P>{}>\r\n", &text[..76]))
    );
}

#[test]
fn horizontal_scroll_mode_restores_full_line_after_widening() {
    let text = "0123456789".repeat(10);
    let mut events: Vec<_> = text
        .bytes()
        .map(|byte| TerminalEvent::Bytes(vec![byte]))
        .collect();
    events.push(TerminalEvent::Resize(TerminalSize {
        columns: 120,
        rows: 24,
    }));
    events.push(TerminalEvent::Bytes(vec![b'\r']));
    let mut line = Editor::new(
        Config::default(),
        MemoryTerminal::with_events(events),
        History::new(),
    );
    line.load_inputrc_str("set horizontal-scroll-mode on")
        .unwrap();
    assert_eq!(
        line.read_line(Prompt::new("P>"), &mut ()).unwrap(),
        ReadlineResult::Line(text.as_bytes().to_vec())
    );
    assert!(line.terminal().out.contains(&format!("P>{text}\r\n")));
    assert_eq!(line.terminal().moved_columns.last(), Some(&102));
}

#[test]
fn horizontal_scroll_mode_preserves_hidden_spans_in_the_mode_prefix() {
    for horizontal in [false, true] {
        let terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(b"abc".to_vec()),
            TerminalEvent::Bytes(vec![b'\r']),
        ]);
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str(&format!(
            "set horizontal-scroll-mode {}\nset show-mode-in-prompt on\nset emacs-mode-string \"\\001hidden\\002M\"",
            if horizontal { "on" } else { "off" }
        )).unwrap();
        assert_eq!(
            line.read_line(Prompt::new("P>"), &mut ()).unwrap(),
            ReadlineResult::Line(b"abc".to_vec())
        );
        assert!(line.terminal().out.contains("hiddenMP>abc"));
        assert_eq!(line.terminal().moved_columns[1], 3);
        assert_eq!(line.terminal().moved_columns.last(), Some(&6));
        assert!(!line.terminal().out.contains('\x01'));
        assert!(!line.terminal().out.contains('\x02'));
    }
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcdefghi".to_vec()),
        TerminalEvent::Bytes(vec![1]),
        TerminalEvent::Bytes(vec![b'\r']),
    ]);
    terminal.columns = 12;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str(
        "set horizontal-scroll-mode on\nset show-mode-in-prompt on\nset emacs-mode-string \"\\001hidden\\002M\"",
    ).unwrap();
    let _ = line.read_line(Prompt::new("P>"), &mut ()).unwrap();
    assert!(line.terminal().out.contains("hiddenMP>abcdefg>"));
    assert_eq!(line.terminal().moved_columns.last(), Some(&3));
}

#[test]
fn horizontal_scroll_mode_keeps_modified_marker_after_a_hidden_mode_prefix() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x10]),
        TerminalEvent::Bytes(vec![b'Z']),
        TerminalEvent::Bytes(vec![b'\r']),
    ]);
    let mut history = History::new();
    history.push("abcdef");
    let mut line = Editor::new(Config::default(), terminal, history);
    line.load_inputrc_str(
        "set horizontal-scroll-mode on\nset mark-modified-lines on\nset show-mode-in-prompt on\nset emacs-mode-string \"\\001hidden\\002M\"",
    ).unwrap();
    assert_eq!(
        line.read_line(Prompt::new("P>"), &mut ()).unwrap(),
        ReadlineResult::Line(b"abcdefZ".to_vec())
    );
    assert!(line.terminal().out.contains("hiddenM*P>abcdefZ"));
    assert_eq!(line.terminal().moved_columns.last(), Some(&11));
}

#[test]
fn horizontal_scroll_blink_maps_a_visible_opener_after_scrolling() {
    for (length, tab) in [(0, false), (100, false), (100, true)] {
        let text = "a".repeat(length);
        let mut events = vec![TerminalEvent::Bytes(text.as_bytes().to_vec())];
        if tab {
            events.push(TerminalEvent::Bytes(vec![0x16])); // quoted TAB
            events.push(TerminalEvent::Bytes(vec![b'\t']));
        }
        events.extend([
            TerminalEvent::Bytes(vec![b'(']),
            TerminalEvent::Bytes(vec![b')']),
            TerminalEvent::Bytes(vec![b'\r']),
        ]);
        let mut line = Editor::new(
            Config::default(),
            MemoryTerminal::with_events(events),
            History::new(),
        );
        let initial_column = if length == 0 { 2 } else { 0 };
        line.set_initial_column(initial_column);
        line.load_inputrc_str("set horizontal-scroll-mode on\nset blink-matching-paren on")
            .unwrap();
        let result = line.read_line(Prompt::new("P>"), &mut ()).unwrap();
        assert_eq!(
            result,
            ReadlineResult::Line(format!("{text}{}()", if tab { "\t" } else { "" }).into_bytes())
        );
        // Short input blinks at column 2. After scrolling, the absolute opener
        // is at 102 (104 with the prompt-based TAB), outside the row; its
        // viewport column is 52 (54), not the absolute buffer column.
        let column = match (length, tab) {
            (0, _) => 2,
            (_, false) => 52,
            (_, true) => 54,
        };
        let moved = &line.terminal().moved_columns;
        let expected_moved = [
            (column + initial_column) as u16,
            initial_column as u16,
            (column + initial_column + 2) as u16,
        ];
        assert_eq!(&moved[moved.len() - 3..], &expected_moved);
        assert!(moved.iter().all(|col| *col < 80));
        assert!(line.terminal().out.contains("\x1b[s\x1b[u"));
        assert!(line.terminal().moved_up.is_empty());
    }
}

#[test]
fn horizontal_scroll_blink_does_not_move_to_a_clipped_opener() {
    for columns in [1, 80] {
        let text = format!("({}", "a".repeat(100));
        let mut terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(text.as_bytes().to_vec()),
            TerminalEvent::Bytes(vec![b')']),
            TerminalEvent::Bytes(vec![b'\r']),
        ]);
        terminal.columns = columns;
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("set horizontal-scroll-mode on\nset blink-matching-paren on")
            .unwrap();
        assert_eq!(
            line.read_line(Prompt::new("P>"), &mut ()).unwrap(),
            ReadlineResult::Line(format!("{text})").into_bytes())
        );
        assert!(!line.terminal().out.contains("\x1b[s"));
        assert!(!line.terminal().out.contains("\x1b[u"));
        assert!(
            line.terminal()
                .moved_columns
                .iter()
                .all(|col| *col < columns)
        );
    }
}

#[test]
fn redisplay_accounts_for_multiline_prompt_and_wrap_column() {
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcdef".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.columns = 6;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let _ = line
        .read_line(Prompt::new("ignored\nλ> "), &mut ())
        .unwrap();
    assert!(line.terminal().out.contains("ignored\nλ> abcdef"));
    assert_eq!(line.terminal().moved_columns.last(), Some(&3));
    assert!(line.terminal().moved_up.iter().any(|rows| *rows > 0));
    assert!(line.terminal().cleared_screen > 0);
}

#[test]
fn redisplay_after_point_moves_to_previous_visual_row_does_not_overshoot_origin() {
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcdef".to_vec()),
        TerminalEvent::Bytes(b"\x02".to_vec()),
        TerminalEvent::Bytes(b"\x02".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.columns = 8;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"abcdef".to_vec()));
    assert_eq!(line.terminal().moved_up, vec![1, 1, 1]);
}

#[test]
fn accept_line_from_previous_visual_row_moves_below_rendered_input() {
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcdef".to_vec()),
        TerminalEvent::Bytes(b"\x02".to_vec()),
        TerminalEvent::Bytes(b"\x02".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.columns = 8;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"abcdef".to_vec()));
    assert!(line.terminal().out.contains("\r\n\r\n"));
}

#[test]
fn multiline_history_entry_renders_as_multiple_terminal_lines() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"\x1b[A".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut history = History::new();
    history.push_bytes(b"echo one\necho two".to_vec());
    let mut line = Editor::new(Config::default(), terminal, history);

    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"echo one\necho two".to_vec()));
    assert!(line.terminal().out.contains("> echo one\r\necho two"));
    assert!(!line.terminal().out.contains("echo one^Jecho two"));
}

#[test]
fn quoted_insert_newline_renders_as_multiline_input() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"one".to_vec()),
        TerminalEvent::Bytes(b"\x16".to_vec()),
        TerminalEvent::Bytes(b"\n".to_vec()),
        TerminalEvent::Bytes(b"two".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());

    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"one\ntwo".to_vec()));
    assert!(line.terminal().out.contains("> one\r\ntwo"));
    assert!(!line.terminal().out.contains("one^Jtwo"));
}

#[test]
fn redisplay_forces_newline_when_point_lands_on_wrap_boundary() {
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"ab".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.columns = 4;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"ab".to_vec()));
    assert!(line.terminal().out.contains("> ab\r\n\r\n"));
}

#[test]
fn redisplay_normalizes_wrap_boundary_before_returning_to_previous_visual_row() {
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"ab".to_vec()),
        TerminalEvent::Bytes(b"\x02".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.columns = 4;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();

    assert_eq!(result, ReadlineResult::Line(b"ab".to_vec()));
    assert!(line.terminal().out.contains("> ab\r\n"));
    assert!(line.terminal().moved_up.contains(&1));
}

#[test]
fn resize_event_recomputes_wrap_using_new_terminal_size() {
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcdef".to_vec()),
        TerminalEvent::Resize(TerminalSize {
            columns: 12,
            rows: 24,
        }),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.columns = 4;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let _ = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(line.terminal().moved_columns.last(), Some(&8));
    assert!(line.terminal().moved_up.iter().any(|rows| *rows >= 1));
}

#[test]
fn enable_active_region_highlights_marked_region() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(b"\x01".to_vec()),
        TerminalEvent::Bytes(b"\x00".to_vec()),
        TerminalEvent::Bytes(b"\x06".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str(
        "set enable-active-region on\nset active-region-start-color \"\\e[7m\"\nset active-region-end-color \"\\e[0m\"",
    )
        .unwrap();
    let _ = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert!(line.terminal().out.contains("\x1b[7ma\x1b[0m"));
}

#[test]
fn redisplay_renders_control_characters_visibly() {
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x11]),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("\x01".as_bytes().to_vec()));
    assert!(line.terminal().out.contains("^A"));
}

#[test]
fn horizontal_scroll_mode_measures_the_window_in_bytes() {
    // The display layer measures the horizontal-scroll window in bytes, as
    // GNU Readline does: the window holds the last 51 bytes of the line, so
    // a multibyte tail leaves fewer columns visible and the cursor sits
    // one column past the window's column width. The oracle test
    // `bash_horizontal_scroll_window_holds_the_last_line_bytes` records the
    // GNU side of the same fixtures.
    let base = "0123456789".repeat(10);
    let cases: [(&str, usize, usize); 5] = [
        ("e", 50, 52),
        ("e\u{301}", 52, 50),
        ("\u{e9}", 51, 51),
        ("\u{b7}", 51, 51),
        ("\u{4e2d}", 52, 51),
    ];
    for (tail, start, cursor) in cases {
        let text = format!("{base}{tail}");
        let mut terminal = MemoryTerminal::with_events(vec![
            TerminalEvent::Bytes(text.clone().into_bytes()),
            TerminalEvent::Bytes(vec![b'\r']),
        ]);
        terminal.columns = 80;
        let mut line = Editor::new(Config::default(), terminal, History::new());
        line.load_inputrc_str("set horizontal-scroll-mode on")
            .unwrap();
        assert_eq!(
            line.read_line(Prompt::new("P>"), &mut ()).unwrap(),
            ReadlineResult::Line(text.into_bytes())
        );
        assert!(
            line.terminal()
                .out
                .contains(&format!("<{}{}", &base[start..], tail)),
            "tail={tail:?}"
        );
        // Two column moves per redisplay: return to origin, then place point.
        // The prompt render moves to its end first; the redisplay after the
        // batched input then returns to the origin and places the point.
        assert_eq!(
            usize::from(line.terminal().moved_columns[3]),
            cursor,
            "tail={tail:?}"
        );
    }
}

#[test]
fn a_private_use_character_in_the_prompt_and_the_line_is_written_as_itself() {
    // An application may use the private-use area for its own glyphs, both
    // in the prompt it sets and in the text the user types. Each character
    // reaches the terminal as its own bytes.
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes("\u{e0ff}".as_bytes().to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    let result = line.read_line(Prompt::new("\u{e0b0}> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line("\u{e0ff}".as_bytes().to_vec()));
    let out = &line.terminal().out;
    assert!(out.contains("\u{e0b0}> "), "out: {out:?}");
    assert!(out.contains('\u{e0ff}'), "out: {out:?}");
}

#[test]
fn horizontal_search_prompt_counts_literal_tab_physical_width() {
    let terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x12a\x16\t\r\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set horizontal-scroll-mode on")
        .unwrap();
    let _ = line.read_line(Prompt::new(""), &mut ()).unwrap();
    // The prompt and query occupy 38 cells; the synthetic CSI-C moves are
    // physical corrections, not three logical columns each.
    assert_eq!(line.terminal().moved_columns.last(), Some(&38));
}

#[test]
fn horizontal_search_prompt_does_not_replay_clipped_tab_cursor_moves() {
    let mut terminal =
        MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"\x12a\x16\t\r\r".to_vec())]);
    terminal.columns = 32;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set horizontal-scroll-mode on")
        .unwrap();
    let _ = line.read_line(Prompt::new(""), &mut ()).unwrap();
    assert!(
        !line.terminal().out.contains("\x1b[C"),
        "a clipped TAB must not replay its cursor moves: {:?}",
        line.terminal().out
    );
}

#[test]
fn horizontal_search_prompt_uses_absolute_columns_for_repeated_tabs() {
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(
        b"\x12a\x16\t\x16\t\r\r".to_vec(),
    )]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set horizontal-scroll-mode on")
        .unwrap();
    let _ = line.read_line(Prompt::new(""), &mut ()).unwrap();
    assert_eq!(
        line.terminal().moved_columns.last(),
        Some(&46),
        "both TABs must use the cumulative physical column"
    );
}

#[test]
fn redisplay_callback_clears_previous_single_row_before_redraw() {
    use readline::{RedisplayFrame, RedisplayIo};
    use std::sync::{Arc, Mutex};

    let calls = Arc::new(Mutex::new(0));
    let callback_calls = calls.clone();
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x01]), // Ctrl-A
        TerminalEvent::Bytes(vec![0x0b]), // Ctrl-K
        TerminalEvent::Bytes(vec![b'\r']),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.set_redisplay_callback(move |ctx, mut io: RedisplayIo<'_>| {
        *callback_calls.lock().unwrap() += 1;
        io.write_bytes(ctx.line)?;
        Ok(RedisplayFrame::single_line())
    });

    assert_eq!(
        line.read_line(Prompt::new("DEFAULT> "), &mut ()).unwrap(),
        ReadlineResult::Line(Vec::new())
    );
    let calls = *calls.lock().unwrap();
    assert!(calls >= 4, "expected multiple redraws, got {calls}");
    assert!(
        line.terminal().cleared_lines >= calls - 1,
        "each redraw after the first must clear the previous single-row frame"
    );
}

#[test]
fn redisplay_callback_rejects_cursor_outside_reported_frame() {
    use readline::RedisplayFrame;

    let mut line = Editor::new(
        Config::default(),
        MemoryTerminal::with_events(Vec::new()),
        History::new(),
    );
    line.set_redisplay_callback(|_, _| Ok(RedisplayFrame::new(0, 1)));

    let error = line
        .read_line(Prompt::new("DEFAULT> "), &mut ())
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("redisplay cursor row exceeds last rendered row")
    );
}

#[test]
fn redisplay_callback_replaces_prompt_and_reports_cursor_moves() {
    use readline::{RedisplayFrame, RedisplayIo};
    use std::sync::{Arc, Mutex};

    type Observation = (Vec<u8>, usize);
    let observations: Arc<Mutex<Vec<Observation>>> = Arc::new(Mutex::new(Vec::new()));
    let seen = observations.clone();
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abc".to_vec()),
        TerminalEvent::Bytes(vec![0x01]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.set_redisplay_callback(move |ctx, mut io: RedisplayIo<'_>| {
        seen.lock().unwrap().push((ctx.line.to_vec(), ctx.point));
        io.write("[CUSTOM_REDISPLAY]")?;
        io.write_bytes(ctx.line)?;
        Ok(RedisplayFrame::single_line())
    });
    let result = line.read_line(Prompt::new("DEFAULT> "), &mut ()).unwrap();
    assert_eq!(result, ReadlineResult::Line(b"abc".to_vec()));
    let observations = observations.lock().unwrap();
    assert!(
        observations.len() >= 3,
        "expected at least initial, typed, and moved redraws: {observations:?}"
    );
    assert_eq!(observations[0], (Vec::new(), 0));
    assert_eq!(observations[1], (b"abc".to_vec(), 3));
    assert_eq!(observations[2], (b"abc".to_vec(), 0));
    let out = &line.terminal().out;
    assert!(
        !out.contains("DEFAULT> "),
        "the built-in prompt must stay suppressed: {out:?}"
    );
    assert!(
        out.contains("[CUSTOM_REDISPLAY]"),
        "the replacement marker must reach the terminal: {out:?}"
    );
    assert!(
        out.contains("abc"),
        "the replacement must draw the line: {out:?}"
    );
}

#[test]
fn redisplay_callback_scrolls_long_ascii_line_and_positions_cursor() {
    use readline::{RedisplayFrame, RedisplayIo};
    use std::sync::{Arc, Mutex};

    type Layout = (Vec<u8>, usize, Vec<u8>, usize, usize);
    let layouts: Arc<Mutex<Vec<Layout>>> = Arc::new(Mutex::new(Vec::new()));
    let seen = layouts.clone();
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(b"abcdefghij".to_vec()),
        TerminalEvent::Bytes(vec![0x01]), // Ctrl-A
        TerminalEvent::Bytes(vec![0x06]), // Ctrl-F
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.columns = 12;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.set_initial_column(2);
    line.set_redisplay_callback(move |ctx, mut io: RedisplayIo<'_>| {
        const PROMPT: &[u8] = b"[app] ";
        let columns = usize::from(ctx.terminal_size.columns.max(1));
        let available = columns.saturating_sub(ctx.start_column);
        let prompt_width = PROMPT.len().min(available.saturating_sub(1));
        let input_width = available.saturating_sub(prompt_width + 1);
        let point = ctx.point.min(ctx.line.len());
        let start = point.saturating_sub(input_width.saturating_sub(1));
        let end = (start + input_width).min(ctx.line.len());
        let cursor_column = ctx.start_column + prompt_width + point - start;
        let visible = ctx.line[start..end].to_vec();

        io.write_bytes(&PROMPT[..prompt_width])?;
        io.write_bytes(&visible)?;
        io.move_to_column(cursor_column as u16)?;
        seen.lock().unwrap().push((
            ctx.line.to_vec(),
            point,
            visible,
            cursor_column,
            ctx.start_column + prompt_width + end - start,
        ));
        Ok(RedisplayFrame::single_line())
    });

    assert_eq!(
        line.read_line(Prompt::new("DEFAULT> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"abcdefghij".to_vec())
    );
    let layouts = layouts.lock().unwrap();
    assert!(layouts.contains(&(b"abcdefghij".to_vec(), 10, b"ij".to_vec(), 10, 10)));
    assert!(layouts.contains(&(b"abcdefghij".to_vec(), 0, b"abc".to_vec(), 8, 11)));
    assert!(layouts.contains(&(b"abcdefghij".to_vec(), 1, b"abc".to_vec(), 9, 11)));
    assert!(layouts.iter().all(|layout| layout.4 < 12));

    let out = &line.terminal().out;
    assert!(!out.contains("DEFAULT> "), "{out:?}");
    assert!(out.contains("[app] ij"), "{out:?}");
    assert!(out.contains("[app] abc"), "{out:?}");
    for column in [2, 8, 9, 10] {
        assert!(
            line.terminal().moved_columns.contains(&column),
            "cursor column {column} was not rendered: {:?}",
            line.terminal().moved_columns
        );
    }
}

#[test]
fn command_hook_redisplay_callback_is_used_for_current_read() {
    use readline::{CommandContext, CommandEditor, Hooks, RedisplayFrame, RedisplayIo};
    use std::sync::{Arc, Mutex};

    struct InstallHook {
        calls: Arc<Mutex<usize>>,
    }
    impl Hooks for InstallHook {
        fn on_command(&mut self, ctx: CommandContext<'_>, editor: &mut CommandEditor) {
            assert_eq!(ctx.command, "ask");
            let calls = self.calls.clone();
            editor.set_redisplay_callback(move |ctx, mut io: RedisplayIo<'_>| {
                *calls.lock().unwrap() += 1;
                io.write("[HOOK]")?;
                io.write_bytes(ctx.line)?;
                Ok(RedisplayFrame::single_line())
            });
            editor.insert_text(b"hi");
        }
    }

    let calls = Arc::new(Mutex::new(0));
    let terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(vec![0x0f]),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    let mut line = Editor::new(
        Config {
            inputrc_path: readline::InputrcPath::Disabled,
            ..Config::default()
        },
        terminal,
        History::new(),
    );
    line.bind_api()
        .bind_application_command(r#""\C-o""#, "ask")
        .unwrap();
    let mut hooks = InstallHook {
        calls: calls.clone(),
    };
    assert_eq!(
        line.read_line(Prompt::new("DEFAULT> "), &mut hooks)
            .unwrap(),
        ReadlineResult::Line(b"hi".to_vec())
    );
    assert!(
        *calls.lock().unwrap() >= 1,
        "callback installed in the hook must run before the read ends"
    );
    let out = &line.terminal().out;
    assert!(
        out.contains("[HOOK]hi"),
        "the hook-installed replacement must draw the current read: {out:?}"
    );
}

#[test]
fn initial_column_is_one_shot_and_preserves_the_prelude_row() {
    // Host-supplied starting columns keep `printf 'test'`-style output on the
    // first row: the first render starts at the origin, reprints stay there,
    // and the next read returns to column zero.
    let terminal = MemoryTerminal::with_events(vec![TerminalEvent::Bytes(b"a\r".to_vec())]);
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.terminal_mut().columns = 80;
    line.set_initial_column(4);
    assert_eq!(
        line.read_line(Prompt::new("P> "), &mut ()).unwrap(),
        ReadlineResult::Line(b"a".to_vec())
    );
    let moves = &line.terminal().moved_columns;
    assert!(!moves.is_empty());
    assert_eq!(moves[0], 4);
    assert!(
        moves.iter().all(|col| *col >= 4),
        "reprints must not return to column zero: {moves:?}"
    );
    assert!(line.terminal().out.contains("P> a"));

    line.terminal_mut().moved_columns.clear();
    line.queue_input(b"\r");
    line.read_line(Prompt::new("P> "), &mut ()).unwrap();
    assert_eq!(line.terminal().moved_columns[0], 0);
}

#[test]
fn horizontal_scroll_mode_lists_completions_and_accepts_line() {
    // A scrolled horizontal window must survive a completion listing: the
    // double-Tab list draws below the line, the post-listing redisplay keeps
    // the scrolled window (with its hidden prompt escapes), and Enter still
    // accepts the line instead of stalling the redraw.
    let dir = tempfile::tempdir().expect("completion fixture directory");
    let sub = dir.path().join("a-very-long-directory-name-0123456789");
    std::fs::create_dir(&sub).expect("completion fixture subdirectory");
    std::fs::write(sub.join("match-alpha"), "").expect("write completion fixture");
    std::fs::write(sub.join("match-beta"), "").expect("write completion fixture");
    let prefix = format!("{}/match-", sub.display());
    let mut terminal = MemoryTerminal::with_events(vec![
        TerminalEvent::Bytes(prefix.as_bytes().to_vec()),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\t".to_vec()),
        TerminalEvent::Bytes(b"\r".to_vec()),
    ]);
    terminal.columns = 42;
    let mut line = Editor::new(Config::default(), terminal, History::new());
    line.load_inputrc_str("set horizontal-scroll-mode on")
        .unwrap();
    let result = line
        .read_line(
            Prompt::new("\x01\x1b[1m\x02shell\x01\x1b[0m\x02> "),
            &mut (),
        )
        .unwrap();
    assert_eq!(result, ReadlineResult::Line(prefix.into_bytes()));
    let out = &line.terminal().out;
    assert!(
        out.contains("match-alpha") && out.contains("match-beta"),
        "double-Tab must list both candidates: {out:?}"
    );
    assert!(
        out.contains('<'),
        "the scrolled window marker must survive the listing redisplay: {out:?}"
    );
}
