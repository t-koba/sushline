use super::*;
use crate::hooks::HighlightSpan;

#[test]
fn highlight_ranges_expand_to_rendered_utf8_units_and_reject_invalid_sets() {
    let buffer = LineBuffer::from("éx");
    let spans = buffer.normalize_highlight_spans(vec![HighlightSpan::new(1, 2, "\x1b[31m")]);
    assert_eq!(spans, [HighlightSpan::new(0, 2, "\x1b[31m")]);

    assert!(
        buffer
            .normalize_highlight_spans(vec![
                HighlightSpan::new(0, 2, "\x1b[31m"),
                HighlightSpan::new(1, 3, "\x1b[32m"),
            ])
            .is_empty()
    );
    assert!(
        buffer
            .normalize_highlight_spans(vec![HighlightSpan::new(0, 1, "\x1b[2J")])
            .is_empty()
    );
}

#[test]
fn edits_unicode_buffer_by_graphemes() {
    let mut b = LineBuffer::from("a界b");
    assert_eq!(b.len_bytes(), "a界b".len());
    let (rendered, point_width) = b.render_text(None, RenderOptions::default(), 0);
    assert_eq!(rendered, "a界b");
    assert_eq!(point_width, 4);
    b.move_backward();
    b.backward_delete_char();
    assert_eq!(b.as_string(), "ab");
    assert_eq!(b.point(), 1);

    let mut b = LineBuffer::from("e\u{301}x");
    b.move_beginning();
    b.move_forward();
    assert_eq!(b.point(), "e\u{301}".len());
    b.delete_char();
    assert_eq!(b.as_string(), "e\u{301}");
}

#[test]
fn preserves_invalid_utf8_bytes_through_normal_edits() {
    let mut b = LineBuffer::from_bytes(vec![b'a', 0xff, b'b']);
    b.set_point(1);
    b.insert_char('X');
    assert_eq!(b.as_bytes(), &[b'a', b'X', 0xff, b'b']);
    assert!(b.delete_char());
    assert_eq!(b.as_bytes(), b"aXb");
    b.insert_bytes(&[0xfe]);
    b.set_point(3);
    assert!(b.backward_delete_char());
    assert_eq!(b.as_bytes(), b"aXb");
}

#[test]
fn kills_and_moves_by_words() {
    let mut b = LineBuffer::from("one two-three");
    assert_eq!(b.backward_kill_word(None, true), b"three");
    assert_eq!(b.as_string(), "one two-");
    assert_eq!(b.backward_kill_word(None, true), b"two-");
    assert_eq!(b.as_string(), "one ");

    let mut b = LineBuffer::from("one two");
    b.move_beginning();
    assert!(b.forward_word(None, true));
    assert_eq!(b.point(), 3);
    assert!(b.forward_word(None, true));
    assert_eq!(b.point(), 7);
}

#[test]
fn emacs_word_classification_follows_unicode_flag() {
    let mut b = LineBuffer::from("a\u{e9}bc d\u{e9}fg");
    b.move_beginning();
    assert!(b.forward_word(None, false));
    assert_eq!(b.point(), 1);

    let mut b = LineBuffer::from("a\u{e9}bc d\u{e9}fg");
    b.move_beginning();
    assert!(b.forward_word(None, true));
    assert_eq!(b.point(), "a\u{e9}bc".len());

    let mut b = LineBuffer::from("a\u{e9}bc d\u{e9}fg");
    b.move_beginning();
    assert_eq!(b.kill_word(None, false), b"a");
    assert_eq!(b.as_string(), "\u{e9}bc d\u{e9}fg");

    let mut b = LineBuffer::from("a\u{e9}bc d\u{e9}fg");
    b.move_beginning();
    assert_eq!(b.kill_word(None, true), "a\u{e9}bc".as_bytes().to_vec());
    assert_eq!(b.as_string(), " d\u{e9}fg");

    let mut b = LineBuffer::from("a\u{e9}bc");
    b.move_beginning();
    assert!(b.upcase_word(None, false));
    assert_eq!(b.as_string(), "A\u{e9}bc");
}

#[test]
fn copies_current_word_when_point_is_inside_word() {
    let mut b = LineBuffer::from("one two three");
    b.set_point("one two thre".len());
    assert_eq!(b.copy_backward_word(None, true), b"three");
    assert_eq!(b.point(), "one two thre".len());

    let mut b = LineBuffer::from("one two three");
    b.set_point(1);
    assert_eq!(b.copy_forward_word(None, true), b"one");
    assert_eq!(b.point(), 1);
}

#[test]
fn replaces_ranges_and_updates_point() {
    let mut b = LineBuffer::from("abcdef");
    b.replace_range(2, 5, "XY");
    assert_eq!(b.as_string(), "abXYf");
    assert_eq!(b.point(), 4);
}

#[test]
fn edits_words_and_horizontal_space() {
    let mut b = LineBuffer::from("one   two");
    b.set_point(3);
    b.delete_horizontal_space();
    assert_eq!(b.as_string(), "onetwo");

    let mut b = LineBuffer::from("one two");
    b.move_beginning();
    assert!(b.upcase_word(None, true));
    assert_eq!(b.as_string(), "ONE two");
    assert!(b.capitalize_word(None, true));
    assert_eq!(b.as_string(), "ONE Two");

    let mut b = LineBuffer::from("one two");
    b.move_end();
    assert!(b.transpose_words(None, true));
    assert_eq!(b.as_string(), "two one");
}

#[test]
fn transpose_words_inside_word_uses_whole_word_boundaries() {
    // Paired PTY, Readline 8.3 patch level 6: `alpha three` is unchanged at offsets
    // 1..=4 and becomes `three alpha` at offsets 7..=10.
    for point in 1..=4 {
        let mut b = LineBuffer::from("alpha three");
        b.set_point(point);
        assert!(!b.transpose_words_by_count(1, None, true));
        assert_eq!(b.as_string(), "alpha three");
        assert_eq!(b.point(), point);
    }
    for point in 7..=10 {
        let mut b = LineBuffer::from("alpha three");
        b.set_point(point);
        assert!(b.transpose_words_by_count(1, None, true));
        assert_eq!(b.as_string(), "three alpha");
        assert_eq!(b.point(), 11);
    }
}

#[test]
fn command_word_motion_treats_command_metacharacters_as_separators() {
    let mut b = LineBuffer::from("echo foo|bar 'baz qux'");
    b.move_beginning();
    assert!(b.forward_command_word());
    assert_eq!(b.point(), 4);
    assert!(b.forward_command_word());
    assert_eq!(b.point(), 8);
    assert!(b.forward_command_word());
    assert_eq!(b.point(), 12);
    assert!(b.forward_command_word());
    assert_eq!(b.point(), 22);
    assert!(b.backward_command_word());
    assert_eq!(b.point(), 13);
    assert!(b.backward_command_word());
    assert_eq!(b.point(), 9);
}

#[test]
fn tab_expands_to_next_eight_column_stop() {
    // GNU `DISPLAY_TABS` (patch 0 Bash 5.3 PTY oracle): TAB expands to
    // spaces up to the next multiple-of-8 stop, never `^I`.
    let mut b = LineBuffer::from("a\tb");
    let (rendered, point_width) = b.render_text(None, RenderOptions::default(), 0);
    assert_eq!(rendered, "a       b");
    assert_eq!(point_width, 9);
    // Prompt-offset basis: `a` ends at column 16, so TAB takes 8 spaces.
    let (rendered, _) = b.render_text(None, RenderOptions::default(), 15);
    assert_eq!(rendered, "a        b");
    // Lone TAB at column 15 takes a single space.
    let t = LineBuffer::from("\t");
    let (rendered, point_width) = t.render_text(None, RenderOptions::default(), 15);
    assert_eq!(rendered, " ");
    assert_eq!(point_width, 1);
    // Point inside the expansion measures displayed cells.
    b.set_point(1);
    let (_, point_width) = b.render_text(None, RenderOptions::default(), 0);
    assert_eq!(point_width, 1);
    b.set_point(2);
    let (_, point_width) = b.render_text(None, RenderOptions::default(), 0);
    assert_eq!(point_width, 8);
    b.set_point(3);
    let (rendered, _) = b.render_text(None, RenderOptions::default(), 0);
    assert_eq!(rendered, "a       b");
}

#[test]
fn tab_cursor_column_agrees_between_render_and_positions() {
    let b = LineBuffer::from("a\tb");
    let options = RenderOptions::default();
    let (rendered, point_width) = b.render_text(None, options.clone(), 15);
    assert_eq!(rendered, "a        b");
    let (last_row, point_row, point_col) = b.rendered_rows_and_point(15, 80, options);
    assert_eq!((last_row, point_row), (0, 0));
    assert_eq!(point_col, 15 + point_width);
}

#[test]
fn tab_basis_agrees_after_newline_and_in_horizontal_line() {
    // Multiline: TAB after `\\n` restarts at column 0, matching
    // `screen_positions` (8 spaces), not the pre-newline width (6).
    let b = LineBuffer::from("ab\n\t");
    let (rendered, _) = b.render_text(None, RenderOptions::default(), 0);
    assert_eq!(rendered, "ab\r\n        ");
    let (_, _, point_col) = b.rendered_rows_and_point(0, 80, RenderOptions::default());
    assert_eq!(point_col, 8);
    // H-scroll window sizing is cumulative window-relative: `a\\tb`
    // renders 9 cells (1 + 7 + 1) and reports the same point width.
    let mut w = LineBuffer::from("a\tb");
    w.move_end();
    let line = w.horizontal_line(None, RenderOptions::default(), 0);
    let (visible, point_width) =
        crate::display::horizontal::HorizontalViewport::default().layout(&line, 80);
    assert_eq!(visible, "a       b");
    assert_eq!(point_width, 9);
}

#[test]
fn interior_point_keeps_bytes_and_maps_prefix_in_byte_split_modes() {
    // This checks the logical byte-split render model, not physical glyph width.
    let bytes = b"\xe4\xb8\xadx";
    for (byte_oriented, utf8_locale) in [(false, false), (true, false), (true, true)] {
        for output_meta in [true, false] {
            let options = RenderOptions {
                byte_oriented,
                utf8_locale,
                output_meta,
                ..RenderOptions::default()
            };
            let expected_bytes: &[u8] = if output_meta {
                bytes
            } else {
                br"\344\270\255x"
            };
            let expected_widths = if output_meta {
                [0, 1, 2, 3, 4]
            } else {
                [0, 4, 8, 12, 13]
            };
            for (point, expected_width) in expected_widths.into_iter().enumerate() {
                let mut buffer = LineBuffer::from_bytes(bytes.to_vec());
                buffer.set_point(point);
                let (rendered, point_width) = buffer.render_text(None, options.clone(), 1);
                assert_eq!(rendered_string_to_bytes(&rendered), expected_bytes);
                assert_eq!(point_width, expected_width);

                let line = buffer.horizontal_line(None, options.clone(), 1);
                let (visible, visible_point) =
                    crate::display::horizontal::HorizontalViewport::default().layout(&line, 80);
                assert_eq!(rendered_string_to_bytes(&visible), expected_bytes);
                assert_eq!(line.point, expected_width);
                assert_eq!(visible_point, expected_width);

                for columns in [2, 80] {
                    let expected_position = (
                        (1 + expected_width) / columns,
                        (1 + expected_width) % columns,
                    );
                    let (total_row, row, col) =
                        buffer.rendered_rows_and_point(1, columns, options.clone());
                    assert_eq!((row, col), expected_position);
                    assert_eq!(total_row, (1 + expected_bytes.len()) / columns);
                    assert_eq!(
                        buffer.rendered_position(point, 1, columns, options.clone()),
                        expected_position
                    );
                }
                assert_eq!(buffer.as_bytes(), bytes);
            }
        }
    }
}

#[test]
fn interior_utf8_scalar_point_maps_to_scalar_start_on_wrapped_line() {
    // Internal coordinate consistency: interior bytes of a valid scalar
    // share the scalar-start screen position, matching `render_text`.
    let bytes = "abc中x".as_bytes().to_vec();
    let options = RenderOptions::default();
    let prompt_width = 2;
    let columns = 4;

    let mut at_start = LineBuffer::from_bytes(bytes.clone());
    at_start.set_point(3);
    let (start_rendered, start_width) = at_start.render_text(None, options.clone(), prompt_width);
    let start_pos = at_start.rendered_position(3, prompt_width, columns, options.clone());
    // Nonzero prompt with wrapping puts the scalar start on row 1.
    assert_eq!(start_width, 3);
    assert_eq!(start_pos, (1, 1));
    let start_line = at_start.horizontal_line(None, options.clone(), prompt_width);
    assert_eq!(start_line.point, start_width);

    for point in [4, 5] {
        let mut buffer = LineBuffer::from_bytes(bytes.clone());
        buffer.set_point(point);
        let (rendered, point_width) = buffer.render_text(None, options.clone(), prompt_width);
        assert_eq!(rendered, start_rendered);
        assert_eq!(rendered_string_to_bytes(&rendered), bytes);
        assert_eq!(point_width, start_width);
        let line = buffer.horizontal_line(None, options.clone(), prompt_width);
        assert_eq!(line.point, start_line.point);
        assert_eq!(
            buffer.rendered_position(point, prompt_width, columns, options.clone()),
            start_pos
        );
        let (total_row, row, col) =
            buffer.rendered_rows_and_point(prompt_width, columns, options.clone());
        assert_eq!((row, col), start_pos);
        assert_eq!(total_row, 2);
        assert_eq!(buffer.as_bytes(), bytes);

        buffer.move_screen_line(prompt_width, columns, 1, options.clone());
        assert_eq!(buffer.point(), bytes.len());
        assert_eq!(buffer.as_bytes(), bytes);
    }
}

#[test]
fn interior_point_in_utf8_scalar_mode_keeps_bytes_at_unit_start() {
    // UTF-8 `byte-oriented off` keeps valid scalars intact; an interior byte
    // point is only reachable via byte commands and must not change rendered bytes.
    let bytes = "中x".as_bytes().to_vec();
    let options = RenderOptions::default();
    let mut baseline = None;
    let mut widths = Vec::new();
    for point in 0..=bytes.len() {
        let mut buffer = LineBuffer::from_bytes(bytes.clone());
        buffer.set_point(point);
        let (rendered, point_width) = buffer.render_text(None, options.clone(), 0);
        let rendered_bytes = rendered_string_to_bytes(&rendered);
        if let Some(first) = &baseline {
            assert_eq!(&rendered_bytes, first, "point={point}");
        } else {
            baseline = Some(rendered_bytes);
        }
        widths.push(point_width);
    }
    assert_eq!(widths[1], widths[0], "widths={widths:?}");
    assert_eq!(widths[2], widths[0], "widths={widths:?}");
    assert!(widths[3] > widths[0], "widths={widths:?}");
    assert!(widths[4] > widths[3], "widths={widths:?}");
}

#[test]
fn vertical_move_down_lands_on_scalar_boundary() {
    // Interior bytes share the scalar-start cell for coordinate lookup;
    // the lower-column fallback must keep the first index at that cell,
    // which is the scalar boundary, so editing keeps the scalar intact.
    let bytes = "a中".as_bytes().to_vec();
    let mut buffer = LineBuffer::from_bytes(bytes.clone());
    buffer.set_point(0);
    buffer.move_screen_line(1, 2, 1, RenderOptions::default());
    assert_eq!(buffer.point(), 1);
    buffer.insert_char('X');
    assert_eq!(buffer.as_bytes(), "aX中".as_bytes());
    assert_eq!(std::str::from_utf8(buffer.as_bytes()).unwrap(), "aX中");
}

#[test]
fn a_private_use_character_in_the_line_is_rendered_as_itself() {
    // An application may use the private-use area for its own glyphs, so a
    // character there is drawn as itself and reaches the terminal as its
    // own bytes.
    for text in ["\u{e000}", "\u{e0b0}", "\u{e0ff}"] {
        let bytes = text.as_bytes().to_vec();
        let buffer = LineBuffer::from_bytes(bytes.clone());
        let (rendered, point_width) = buffer.render_text(None, RenderOptions::default(), 0);
        assert_eq!(rendered, text, "{text}");
        assert_eq!(rendered_string_to_bytes(&rendered), bytes, "{text}");
        assert_eq!(point_width, 1, "{text}");
    }
}

#[test]
fn a_raw_byte_and_a_private_use_character_keep_their_own_bytes() {
    // A byte that spells out no character is written as itself, and the
    // private-use character beside it is not read as a byte.
    let mut bytes = vec![0xff];
    bytes.extend_from_slice("\u{e0ff}".as_bytes());
    bytes.push(0xfe);
    let buffer = LineBuffer::from_bytes(bytes.clone());
    let (rendered, _) = buffer.render_text(None, RenderOptions::default(), 0);
    assert_eq!(rendered_string_to_bytes(&rendered), bytes);
}

#[test]
fn a_raw_byte_is_rendered_one_cell_wide() {
    // The mark that carries a byte is a zero-width character, so the byte
    // keeps the cell width of the character it stands for.
    let mut bytes = vec![0xff];
    bytes.extend_from_slice(b"x");
    let buffer = LineBuffer::from_bytes(bytes);
    let (rendered, point_width) = buffer.render_text(None, RenderOptions::default(), 0);
    assert_eq!(rendered_string_to_bytes(&rendered), vec![0xff, b'x']);
    assert_eq!(point_width, 2);
}

#[test]
fn backward_grapheme_boundary_stays_linear_on_long_mark_runs() {
    let line = format!("a{}", "\u{301}".repeat(4_000));
    let buffer = LineBuffer::from(line.as_str());
    let start = std::time::Instant::now();
    let boundary = buffer.prev_grapheme_boundary_checked(buffer.bytes.len());
    let elapsed = start.elapsed();
    assert_eq!(boundary, Some(0));
    assert!(
        elapsed.as_millis() < 200,
        "backward grapheme scan took {elapsed:?}"
    );
}

#[test]
fn backward_decoder_matches_forward_decoder_on_raw_bytes() {
    let alphabet = [b'a', 0xc3, 0xa9, 0x80, 0xe0, 0xff, 0xcc, 0x81];
    let mut lengths = vec![Vec::new()];
    for _ in 0..4 {
        let mut next = Vec::new();
        for prefix in &lengths {
            for byte in alphabet {
                let mut candidate = prefix.clone();
                candidate.push(byte);
                next.push(candidate);
            }
        }
        lengths.extend(next);
    }
    for bytes in lengths {
        let buffer = LineBuffer::from_bytes(bytes.clone());
        for idx in 0..=bytes.len() {
            assert_eq!(
                buffer.decoded_prev_char_backward(idx),
                buffer.decoded_prev_char(idx),
                "bytes={bytes:?} idx={idx}"
            );
        }
    }
}

#[test]
fn backward_decoder_matches_forward_on_long_random_sequences() {
    let alphabet = [
        b'a', 0xc3, 0xa9, 0xe2, 0x80, 0x8b, 0xf0, 0x90, 0x81, 0x82, 0xff,
    ];
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for len in 0..=12 {
        for _ in 0..2_000 {
            let mut bytes = Vec::with_capacity(len);
            for _ in 0..len {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                bytes.push(alphabet[(state >> 32) as usize % alphabet.len()]);
            }
            let buffer = LineBuffer::from_bytes(bytes.clone());
            for idx in 0..=bytes.len() {
                assert_eq!(
                    buffer.decoded_prev_char_backward(idx),
                    buffer.decoded_prev_char(idx),
                    "bytes={bytes:?} idx={idx}"
                );
            }
        }
    }
}

#[test]
fn backward_decoder_keeps_interior_points_on_whole_scalars() {
    let cases = [
        vec![0xc3, 0xa9, 0xf0, 0x90, 0x81, 0xa9, 0xf0, b'a', 0xcc, 0x80],
        vec![0xf0, 0x90, 0x80, 0x80, 0xf0, 0x90, 0x80, 0x80],
    ];
    for bytes in cases {
        let buffer = LineBuffer::from_bytes(bytes.clone());
        for idx in 0..=bytes.len() {
            assert_eq!(
                buffer.decoded_prev_char_backward(idx),
                buffer.decoded_prev_char(idx),
                "bytes={bytes:?} idx={idx}"
            );
        }
    }

    let bytes = [0xf0, 0x90, 0x80, 0x80, 0xf0, 0x90, 0x80, 0x80];
    let mut buffer = LineBuffer::from_bytes(bytes.to_vec());
    buffer.set_point(5);
    assert!(buffer.move_backward());
    assert_eq!(buffer.point, 0);

    let mut buffer = LineBuffer::from_bytes(bytes.to_vec());
    buffer.set_point(5);
    buffer.backward_delete_char_bytes();
    assert_eq!(buffer.as_bytes(), &bytes[5..]);
    assert_eq!(buffer.point, 0);
}

#[test]
fn backward_steps_over_a_long_raw_run_are_exact() {
    let bytes = vec![0x80; 4_096];
    let mut buffer = LineBuffer::from_bytes(bytes.clone());
    buffer.set_point(bytes.len());
    for step in 1..=128 {
        assert!(buffer.move_backward());
        assert_eq!(buffer.point, bytes.len() - step);
    }
}

#[test]
fn vi_end_word_finds_the_leading_base_across_a_long_mark_run() {
    let line = format!("\u{301}a{}", "\u{301}".repeat(2_000));
    let mut buffer = LineBuffer::from(line.as_str());
    buffer.set_point(0);
    assert!(buffer.vi_end_word(None));
    assert_eq!(buffer.point, 2);
}

#[test]
fn backward_delete_removes_only_a_stray_continuation_byte() {
    let mut buffer = LineBuffer::from_bytes(vec![0xc3, 0x80, 0xa9]);
    buffer.set_point(3);
    buffer.backward_delete_char_bytes();
    assert_eq!(buffer.as_bytes(), &[0xc3, 0x80]);
    assert_eq!(buffer.point(), 2);
}

#[test]
fn len_chars_cache_tracks_content_mutations() {
    let mut buffer = LineBuffer::from("ab");
    assert_eq!(buffer.len_chars(), 2);
    buffer.insert_str("cd");
    assert_eq!(buffer.len_chars(), 4);
    assert!(buffer.backward_delete_char());
    assert_eq!(buffer.len_chars(), 3);
    buffer.replace_range_bytes(0, 1, &[0xff]);
    assert_eq!(buffer.len_chars(), 3);
    buffer.insert_char('\u{3042}');
    assert_eq!(buffer.len_chars(), 4);
    buffer.kill_to_start();
    assert_eq!(buffer.len_chars(), 2);
    buffer.kill_to_end();
    assert_eq!(buffer.len_chars(), 0);

    // Completing an incomplete trailing sequence keeps one character.
    let mut partial = LineBuffer::from_bytes(vec![0xe3, 0x81]);
    assert_eq!(partial.len_chars(), 1);
    partial.insert_bytes(&[0x82]);
    assert_eq!(partial.len_chars(), 1);
}

#[test]
fn line_buffer_remains_sync_and_cache_is_not_state() {
    fn check<T: Sync>() {}
    check::<LineBuffer>();

    // A warmed cache is derived state: equality ignores it.
    let warm = LineBuffer::from("ab");
    assert_eq!(warm.len_chars(), 2);
    assert_eq!(warm, LineBuffer::from("ab"));
    assert_eq!(warm.clone(), LineBuffer::from("ab"));
}

#[test]
fn grapheme_cluster_width_maps_cursor_positions_and_wrap_geometry() {
    let options = RenderOptions::default();
    for cluster in ["👨‍👩‍👧‍👦", "🇯🇵", "1\u{fe0f}\u{20e3}", "\u{263a}\u{fe0f}"]
    {
        let text = format!("a{cluster}b");
        let before = 1;
        let end = before + cluster.len();
        let mut expectations = vec![(0, 0), (before, 1)];
        let mut cursor = before;
        for ch in cluster.chars() {
            let scalar_start = cursor;
            cursor += ch.len_utf8();
            if cursor < end {
                expectations.push((cursor, 3));
            }
            if scalar_start == before {
                for interior in (scalar_start + 1)..cursor {
                    expectations.push((interior, 1));
                }
            }
        }
        expectations.push((end, 3));
        expectations.push((end + 1, 4));
        let mut buffer = LineBuffer::from(&text);
        for (point, expected) in expectations {
            buffer.set_point(point);
            let (rendered, point_width) = buffer.render_text(None, options.clone(), 0);
            assert_eq!(rendered_string_to_bytes(&rendered), text.as_bytes());
            assert_eq!(point_width, expected, "{cluster:?} point={point}");
            let line = buffer.horizontal_line(None, options.clone(), 0);
            assert_eq!(line.point, expected, "{cluster:?} point={point}");
            assert_eq!(line.width, 4, "{cluster:?}");
            assert_eq!(
                buffer.rendered_position(point, 0, 80, options.clone()),
                (0, expected),
                "{cluster:?} point={point}"
            );
        }

        let columns = 3;
        buffer.set_point(end);
        let (rendered, _) = buffer.render_text(None, options.clone(), 0);
        let (last_row, point_row, point_col) =
            buffer.rendered_rows_and_point(0, columns, options.clone());
        let (measured_rows, pending_wrap) =
            crate::width::measured_rows_for_output(&rendered, columns);
        assert_eq!(measured_rows, last_row as u16, "{cluster:?}");
        assert!(!pending_wrap, "{cluster:?}");
        assert_eq!(
            buffer.rendered_position(end, 0, columns, options.clone()),
            (point_row, point_col),
            "{cluster:?}"
        );
    }

    let cluster = "🇯🇵";
    for options in [
        RenderOptions {
            byte_oriented: true,
            ..RenderOptions::default()
        },
        RenderOptions {
            utf8_locale: false,
            ..RenderOptions::default()
        },
    ] {
        let mut buffer = LineBuffer::from(cluster);
        for (point, expected_width) in [(0, 0), (1, 1), (4, 4), (5, 5), (8, 8)] {
            buffer.set_point(point);
            let (rendered, point_width) = buffer.render_text(None, options.clone(), 0);
            assert_eq!(rendered_string_to_bytes(&rendered), cluster.as_bytes());
            assert_eq!(
                point_width, expected_width,
                "point={point} options={options:?}"
            );
            assert_eq!(
                buffer.rendered_position(point, 0, 80, options.clone()),
                (0, expected_width),
                "point={point} options={options:?}"
            );
        }
    }
}

#[test]
fn editing_boundaries_follow_rendered_graphemes() {
    let cases: &[(&[u8], &[usize])] = &[
        ("\u{301}a".as_bytes(), &[0, 2, 3]),
        ("\u{600}a".as_bytes(), &[0, 3]),
        ("a\r\n\u{301}b".as_bytes(), &[0, 1, 2, 3, 5, 6]),
        ("👍🏽x".as_bytes(), &[0, 8, 9]),
        ("🇯🇵🇺🇸x".as_bytes(), &[0, 8, 16, 17]),
        ("e\u{301}x".as_bytes(), &[0, 3, 4]),
        ("👨‍👩‍👧‍👦x".as_bytes(), &[0, 25, 26]),
        ("a\u{600}\u{600}b".as_bytes(), &[0, 1, 6]),
        ("🇦🇧🇨".as_bytes(), &[0, 8, 12]),
        ("👨\u{301}\u{200d}👩x".as_bytes(), &[0, 13, 14]),
        ("क\u{94d}क".as_bytes(), &[0, 9]),
        (b"a\xff\xcce\xcc\x81", &[0, 1, 2, 3, 6]),
        (b"\xe0\x80\x80", &[0, 1, 2, 3]),
    ];
    for &(bytes, boundaries) in cases {
        let mut line = LineBuffer::from_bytes(bytes.to_vec());
        line.move_beginning();
        for &end in &boundaries[1..] {
            assert!(line.move_forward());
            assert_eq!(line.point(), end, "forward {bytes:?}");
        }
        for pair in boundaries.windows(2).rev() {
            let (start, end) = (pair[0], pair[1]);
            let mut backspace = line.clone();
            assert!(backspace.backward_delete_char());
            assert!(line.move_backward());
            assert_eq!(line.point(), start, "backward {bytes:?}");

            let mut delete = line.clone();
            assert!(delete.delete_char());
            let expected = [&bytes[..start], &bytes[end..]].concat();
            assert_eq!(delete.as_bytes(), expected);
            assert_eq!(backspace.as_bytes(), expected);

            let mut replace = line.clone();
            assert!(replace.replace_char_at_point_bytes(b"#"));
            assert_eq!(
                replace.as_bytes(),
                [&bytes[..start], b"#", &bytes[end..]].concat()
            );
        }
    }
}

#[test]
fn long_grapheme_sequences_move_symmetrically_across_chunks() {
    let mark_run = format!("a{}b", "\u{301}".repeat(100));
    let precends = "\u{600}".repeat(50);
    let ri = "🇦".repeat(40);
    let zwj = "👩‍🔬".repeat(12);
    let japanese = "あ".repeat(100);
    let ri_bounds: Vec<_> = (0..=20).map(|pair| pair * 8).collect();
    let zwj_bounds: Vec<_> = (0..=12).map(|cluster| cluster * 11).collect();
    let japanese_bounds: Vec<_> = (0..=100).map(|scalar| scalar * 3).collect();
    let cases: Vec<(&[u8], Vec<usize>)> = vec![
        (mark_run.as_bytes(), vec![0, 201, 202]),
        (precends.as_bytes(), vec![0, 100]),
        (ri.as_bytes(), ri_bounds),
        (zwj.as_bytes(), zwj_bounds),
        (japanese.as_bytes(), japanese_bounds),
    ];
    for (bytes, boundaries) in cases {
        let mut line = LineBuffer::from_bytes(bytes.to_vec());
        line.move_beginning();
        for &end in &boundaries[1..] {
            assert!(line.move_forward());
            assert_eq!(line.point(), end, "forward len={}", bytes.len());
        }
        assert!(!line.move_forward());
        for &start in boundaries[..boundaries.len() - 1].iter().rev() {
            assert!(line.move_backward());
            assert_eq!(line.point(), start, "backward len={}", bytes.len());
        }
        assert!(!line.move_backward());
    }
}

#[test]
fn grapheme_motion_preserves_interior_point_behavior() {
    type Case = (&'static [u8], usize, Option<usize>, Option<usize>);
    let cases: &[Case] = &[
        ("éx".as_bytes(), 1, Some(2), None),
        ("aéx".as_bytes(), 2, Some(3), Some(0)),
        ("e\u{301}x".as_bytes(), 1, Some(3), Some(0)),
        ("👨‍👩‍👧‍👦x".as_bytes(), 2, Some(25), None),
        ("👨‍👩‍👧‍👦x".as_bytes(), 4, Some(25), Some(0)),
        (b"a\xff\xcce\xcc\x81", 4, Some(6), Some(3)),
    ];
    for &(bytes, point, next, previous) in cases {
        let line = LineBuffer::from_bytes(bytes.to_vec());
        assert_eq!(
            line.next_boundary(point),
            next,
            "next bytes={bytes:?} point={point}"
        );
        assert_eq!(
            line.prev_grapheme_boundary_checked(point),
            previous,
            "prev bytes={bytes:?} point={point}"
        );
    }
}

#[test]
fn grapheme_motion_does_not_scan_long_japanese_prefix() {
    let line = "あ".repeat(50_000);
    let mut buffer = LineBuffer::from(line.as_str());
    let start = std::time::Instant::now();
    for _ in 0..500 {
        assert!(buffer.move_backward());
    }
    for _ in 0..500 {
        assert!(buffer.move_forward());
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed.as_millis() < 200,
        "grapheme motion over a long prefix took {elapsed:?}"
    );
}
