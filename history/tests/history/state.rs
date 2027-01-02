use super::*;

#[test]
fn navigates_history_and_restores_current_edit() {
    let mut h = History::new();
    h.push("one");
    h.push("two");
    h.reset_cursor();
    assert_eq!(
        h.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
        Some(b"two".to_vec())
    );
    assert_eq!(
        h.navigate_bytes(HistoryDirection::Previous, b"two".to_vec()),
        Some(b"one".to_vec())
    );
    assert_eq!(
        h.navigate_bytes(HistoryDirection::Next, b"one".to_vec()),
        Some(b"two".to_vec())
    );
    assert_eq!(
        h.navigate_bytes(HistoryDirection::Next, b"two".to_vec()),
        Some(b"draft".to_vec())
    );
}

#[test]
fn fresh_appends_preserve_position_zero() {
    for bytes in [false, true] {
        let mut history = History::new();
        for (index, line) in ["alpha", "beta", "alpha gamma", "delta"].iter().enumerate() {
            if bytes {
                history.push_bytes(line.as_bytes().to_vec());
            } else {
                history.push(*line);
            }
            assert_eq!(history.len(), index + 1);
            assert_eq!(history.where_history(), 0);
            assert_eq!(history.current_history().unwrap().line_bytes, b"alpha");
        }
        assert!(history.previous_history().is_none());
        assert_eq!(history.where_history(), 0);
    }
}

#[test]
fn set_pos_accepts_end_and_preserves_position_on_invalid_target() {
    // The pinned GNU 8.3 fixture tests each target from a fresh history.
    for start in 0..=3 {
        for target in [3, 4] {
            let mut history = History::new();
            for line in ["A", "B", "C"] {
                history.push(line);
            }
            assert!(history.set_pos(start));
            assert_eq!(history.set_pos(target), target == 3);
            let expected = if target == 3 { 3 } else { start };
            assert_eq!(history.where_history(), expected);
            assert_eq!(
                history
                    .current_history()
                    .map(|entry| entry.line_bytes.as_slice()),
                [Some(&b"A"[..]), Some(&b"B"[..]), Some(&b"C"[..]), None][expected]
            );
        }
    }

    let mut empty = History::new();
    empty.push("A");
    empty.clear();
    assert!(empty.set_pos(0));
    assert!(!empty.set_pos(1));
    assert_eq!(empty.where_history(), 0);
    assert!(empty.current_history().is_none());
}

#[test]
fn previous_and_next_match_gnu_boundary_positions() {
    // Each call starts in a fresh A/B/C history, as in the pinned GNU 8.3 fixture.
    for (previous, expected) in [
        (
            true,
            [(None, 0), (Some("A"), 0), (Some("B"), 1), (Some("C"), 2)],
        ),
        (
            false,
            [(Some("B"), 1), (Some("C"), 2), (None, 3), (None, 3)],
        ),
    ] {
        for (start, (entry, position)) in expected.into_iter().enumerate() {
            let mut history = History::new();
            for line in ["A", "B", "C"] {
                history.push(line);
            }
            assert!(history.set_pos(start));
            let actual = if previous {
                history.previous_history()
            } else {
                history.next_history()
            };
            assert_eq!(
                actual.map(|entry| entry.line_bytes.as_slice()),
                entry.map(str::as_bytes),
                "previous={previous} start={start}"
            );
            assert_eq!(
                history.where_history(),
                position,
                "previous={previous} start={start}"
            );
        }
    }
}

#[test]
fn removal_preserves_numeric_position() {
    for position in 0..=4 {
        for index in 0..4 {
            let mut history = History::new();
            for line in ["A", "B", "C", "D"] {
                history.push(line);
            }
            assert!(history.set_pos(position));
            let mut expected = vec!["A", "B", "C", "D"];
            let removed = expected.remove(index);
            assert_eq!(
                history.remove(index).unwrap().line_bytes,
                removed.as_bytes()
            );
            assert_eq!(history.where_history(), position);
            assert_eq!(
                history
                    .entries()
                    .iter()
                    .map(|entry| entry.line_bytes.as_slice())
                    .collect::<Vec<_>>(),
                expected
                    .iter()
                    .map(|line| line.as_bytes())
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                history
                    .current_history()
                    .map(|entry| entry.line_bytes.as_slice()),
                expected.get(position).map(|line| line.as_bytes())
            );
            assert!(history.remove(3).is_none());
            assert_eq!(history.where_history(), position);
        }
    }

    for (position, index, removed, remaining) in [
        (1, 0, "C", "D"),
        (2, 0, "C", "D"),
        (4, 0, "C", "D"),
        (2, 1, "D", "C"),
    ] {
        let mut history = History::new();
        for line in ["A", "B", "C", "D"] {
            history.push(line);
        }
        assert!(history.set_pos(position));
        history.stifle(2);
        assert_eq!(
            history.remove(index).unwrap().line_bytes,
            removed.as_bytes()
        );
        assert_eq!(history.where_history(), position);
        assert_eq!(history.len(), 1);
        assert_eq!(history.entries()[0].line_bytes, remaining.as_bytes());
        assert!(history.current_history().is_none());
    }
}

#[test]
fn adding_history_preserves_explicit_middle_and_old_end_positions() {
    for bytes in [false, true] {
        for position in [1, 3] {
            let mut history = History::new();
            for line in ["alpha", "beta", "alpha gamma"] {
                history.push(line);
            }
            assert!(history.set_pos(position));
            if bytes {
                history.push_bytes(b"delta".to_vec());
            } else {
                history.push("delta");
            }
            assert_eq!(history.len(), 4);
            assert_eq!(history.where_history(), position);
            let current = history.current_history().unwrap();
            assert_eq!(
                current.line_bytes,
                if position == 1 {
                    &b"beta"[..]
                } else {
                    &b"delta"[..]
                }
            );
            let previous = history.previous_history().unwrap();
            assert_eq!(
                previous.line_bytes,
                if position == 1 {
                    &b"alpha"[..]
                } else {
                    &b"alpha gamma"[..]
                }
            );
            assert_eq!(history.where_history(), position - 1);
        }
    }
}

#[test]
fn stifled_raw_appends_preserve_numeric_positions() {
    for bytes in [false, true] {
        let append = |history: &mut History, line: &str| {
            if bytes {
                history.push_bytes(line.as_bytes().to_vec());
            } else {
                history.push(line);
            }
        };
        for limit in [0, 1, 2] {
            let mut history = History::new();
            history.stifle(limit);
            for (index, line) in ["alpha", "beta", "gamma"].iter().enumerate() {
                append(&mut history, line);
                assert_eq!(history.where_history(), 0);
                assert_eq!(history.len(), (index + 1).min(limit));
                let expected_current = match limit {
                    0 => None,
                    1 => Some(line.as_bytes()),
                    2 => Some(["alpha", "beta", "gamma"][index.saturating_sub(1)].as_bytes()),
                    _ => unreachable!(),
                };
                assert_eq!(
                    history
                        .current_history()
                        .map(|entry| entry.line_bytes.as_slice()),
                    expected_current
                );
                assert!(history.previous_history().is_none());
            }
        }

        let mut history = History::new();
        for line in ["alpha", "beta", "gamma"] {
            history.push(line);
        }
        history.stifle(1);
        assert_eq!(history.entries()[0].line_bytes, b"gamma");
        assert!(history.set_pos(1));
        append(&mut history, "delta");
        assert_eq!(history.where_history(), 1);
        assert_eq!(history.entries()[0].line_bytes, b"delta");
        assert!(history.current_history().is_none());
        assert_eq!(history.previous_history().unwrap().line_bytes, b"delta");
        assert_eq!(history.where_history(), 0);

        for position in 0..=2 {
            let mut history = History::new();
            for line in ["alpha", "beta", "gamma"] {
                history.push(line);
            }
            history.stifle(2);
            assert_eq!(
                history
                    .entries()
                    .iter()
                    .map(|entry| entry.line_bytes.as_slice())
                    .collect::<Vec<_>>(),
                vec![&b"beta"[..], &b"gamma"[..]]
            );
            assert!(history.set_pos(position));
            append(&mut history, "delta");
            assert_eq!(
                history
                    .entries()
                    .iter()
                    .map(|entry| entry.line_bytes.as_slice())
                    .collect::<Vec<_>>(),
                vec![&b"gamma"[..], &b"delta"[..]]
            );
            assert_eq!(history.where_history(), position);
            assert_eq!(
                history
                    .current_history()
                    .map(|entry| entry.line_bytes.as_slice()),
                [Some(&b"gamma"[..]), Some(&b"delta"[..]), None][position]
            );
            assert_eq!(
                history
                    .previous_history()
                    .map(|entry| entry.line_bytes.as_slice()),
                [None, Some(&b"gamma"[..]), Some(&b"delta"[..])][position]
            );
            assert_eq!(history.where_history(), position.saturating_sub(1));
        }

        // Stifled pushes also discard the saved edit, not just the cursor.
        let mut history = History::new();
        history.stifle(2);
        append(&mut history, "old");
        history.reset_cursor();
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
            Some(b"old".to_vec())
        );
        append(&mut history, "new");
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Next, b"old".to_vec()),
            Some(b"new".to_vec())
        );
        assert_eq!(
            history.navigate_bytes(HistoryDirection::Next, b"new".to_vec()),
            Some(Vec::new())
        );
    }

    let mut wrapped = History::new();
    wrapped.stifle(3);
    for line in ["old", "middle", "tail", "aba-live", "latest"] {
        wrapped.push(line);
    }
    assert_eq!(
        wrapped
            .entries()
            .iter()
            .map(|entry| entry.line_bytes.as_slice())
            .collect::<Vec<_>>(),
        vec![&b"tail"[..], &b"aba-live"[..], &b"latest"[..]]
    );
    assert_eq!(wrapped.event_base(), Some(3));
    wrapped.reset_cursor();
    let found = wrapped
        .history_search_bytes(b"aba", HistoryDirection::Previous)
        .unwrap();
    assert_eq!(
        (found.entry_index, found.byte_offset, found.line_bytes),
        (1, 0, b"aba-live".to_vec())
    );
}

#[test]
fn event_base_advances_on_cap_trims_and_resets_after_clear() {
    let mut history = History::new();
    for line in ["alpha", "bravo", "charlie"] {
        history.push(line);
    }
    assert_eq!(history.event_base(), Some(1));

    history.enforce_max_len_preserving_position(Some(2));
    assert_eq!(history.event_base(), Some(2));

    history.push("delta");
    history.stifle(1);
    assert_eq!(history.event_base(), Some(4));
    history.push("echo");
    assert_eq!(history.event_base(), Some(5));

    history.clear();
    assert_eq!(history.event_base(), Some(1));
}

#[test]
fn append_clears_current_edit_and_preserves_import_cursor() {
    let mut history = History::new();
    history.push("old");
    history.reset_cursor();
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
        Some(b"old".to_vec())
    );
    history.push_bytes(b"new".to_vec());
    assert_eq!(history.where_history(), 0);
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Next, b"old".to_vec()),
        Some(b"new".to_vec())
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Next, b"new".to_vec()),
        Some(Vec::new())
    );

    let (dir, path) = tmp_history_path();
    fs::write(&path, "imported\n").unwrap();
    let mut history = History::new();
    history.push("old");
    history.load_file(&path, None).unwrap();
    assert_eq!(history.where_history(), 0);
    assert_eq!(history.current_history().unwrap().line(), "old");
}

#[test]
fn single_entry_history_search_matches_pinned_fixtures() {
    // Pinned GNU 8.3 `history_search` rows: forward finds first, backward finds last.
    use HistoryDirection::{Next as N, Previous as P};
    let a1: &[&str] = &["echo alpha-first alpha-last"];
    let u1: &[&str] = &["\u{03bb} alpha \u{03bb} alpha"];
    assert_eq!((a1[0].len(), u1[0].len()), (27, 17));
    let n2: &[&str] = &["needle one", "needle two"];
    let p2: &[&str] = &["echo alpha-first alpha-last", "echo second"];
    let cases: [(_, _, _, &[u8], _, _); 17] = [
        ("alpha prev", a1, Some(0), b"alpha", P, Some((0, 17))),
        ("alpha next", a1, Some(0), b"alpha", N, Some((0, 5))),
        ("utf8 prev", u1, Some(0), b"alpha", P, Some((0, 12))),
        ("utf8 next", u1, Some(0), b"alpha", N, Some((0, 3))),
        ("missing prev", a1, Some(0), b"missing", P, None),
        ("missing next", a1, Some(0), b"missing", N, None),
        ("case prev", a1, Some(0), b"ALPHA", P, None),
        ("case next", a1, Some(0), b"ALPHA", N, None),
        ("empty prev", a1, Some(0), b"", P, None),
        ("empty next", a1, Some(0), b"", N, None),
        ("nul prev", a1, Some(0), b"alpha\0suffix", P, None),
        ("nul next", a1, Some(0), b"alpha\0suffix", N, None),
        ("needle next", n2, Some(0), b"needle", N, Some((0, 0))),
        ("pos end prev", p2, None, b"alpha", P, Some((0, 17))),
        ("pos next", p2, Some(0), b"alpha", N, Some((0, 5))),
        ("pos ahead", p2, Some(1), b"second", N, Some((1, 5))),
        ("pos prev", p2, Some(0), b"alpha", P, Some((0, 17))),
    ];
    for (name, entries, pos, query, dir, expected) in cases {
        let mut h = History::new();
        for entry in entries {
            h.push(*entry);
        }
        assert_eq!(h.len(), entries.len(), "{name}");
        if let Some(target) = pos {
            assert!(h.set_pos(target), "{name}");
            assert_eq!(h.where_history(), target, "{name}");
        }
        match h.history_search_bytes(query, dir) {
            Some(found) => {
                let (index, offset) = expected.expect("{name}");
                assert_eq!(found.entry_index, index, "{name}");
                assert_eq!(found.byte_offset, offset, "{name}");
                assert_eq!(found.line_bytes, entries[index].as_bytes(), "{name}");
            }
            None => assert_eq!(expected, None, "{name}"),
        }
        if entries.len() == 1 {
            assert_eq!(h.where_history(), 0, "{name}");
            let cur = h.current_history().unwrap();
            assert_eq!(cur.line_bytes, entries[0].as_bytes(), "{name}");
        }
    }
}

#[test]
fn history_search_bytes_matches_pinned_multi_entry_fixtures() {
    // Mirrors the GNU 8.3 history-search-offset.sh fixtures: traversal moves
    // the cursor to the nearest match, a failed search preserves it, and an
    // all-matching fixture keeps the explicitly positioned entry.
    let traversal: [&[u8]; 3] = [b"echo needle first", b"middle", b"echo needle last"];
    let current: [&[u8]; 3] = [
        b"a needle before",
        b"echo needle current",
        b"longer needle after",
    ];
    type Case<'a> = (
        &'a str,
        &'a [&'a [u8]],
        usize,
        &'a [u8],
        HistoryDirection,
        Option<(usize, usize)>,
        usize,
    );
    let cases: [Case; 6] = [
        (
            "traversal previous",
            &traversal,
            1,
            b"needle",
            HistoryDirection::Previous,
            Some((0, 5)),
            0,
        ),
        (
            "traversal next",
            &traversal,
            1,
            b"needle",
            HistoryDirection::Next,
            Some((2, 5)),
            2,
        ),
        (
            "failed previous",
            &traversal,
            1,
            b"missing",
            HistoryDirection::Previous,
            None,
            1,
        ),
        (
            "failed next",
            &traversal,
            1,
            b"missing",
            HistoryDirection::Next,
            None,
            1,
        ),
        (
            "current previous",
            &current,
            1,
            b"needle",
            HistoryDirection::Previous,
            Some((1, 5)),
            1,
        ),
        (
            "current next",
            &current,
            1,
            b"needle",
            HistoryDirection::Next,
            Some((1, 5)),
            1,
        ),
    ];
    for (name, lines, pos, needle, direction, expected, cursor) in cases {
        let mut history = History::new();
        for line in lines {
            history.push_bytes(line.to_vec());
        }
        assert_eq!(history.len(), lines.len(), "{name}");
        assert!(history.set_pos(pos), "{name}");
        assert_eq!(history.where_history(), pos, "{name}");
        let found = history.history_search_bytes(needle, direction);
        match expected {
            Some((index, offset)) => {
                let found = found.expect(name);
                assert_eq!(found.entry_index, index, "{name}");
                assert_eq!(found.byte_offset, offset, "{name}");
                assert_eq!(found.line_bytes, lines[index], "{name}");
            }
            None => assert!(found.is_none(), "{name}"),
        }
        assert_eq!(history.where_history(), cursor, "{name}");
        assert_eq!(
            history.current_history().unwrap().line_bytes,
            lines[cursor],
            "{name}"
        );
    }
}

#[test]
fn history_search_matches_pinned_invalid_byte_needle_fixture() {
    // Mirrors the primary and fresh-replica GNU 8.3 raw-byte fixture in
    // history-search-offset.sh: offsets count bytes even for a non-UTF-8 needle.
    let mut history = History::new();
    let line: &[u8] = b"pre\xffx\xfftail";
    history.push_bytes(line.to_vec());
    assert_eq!(history.len(), 1);

    for (direction, offset) in [(HistoryDirection::Previous, 5), (HistoryDirection::Next, 3)] {
        assert!(history.set_pos(0));
        assert_eq!(history.where_history(), 0);
        let found = history
            .history_search_bytes(&[0xff], direction)
            .expect("raw-byte needle match");
        assert_eq!(found.entry_index, 0);
        assert_eq!(found.byte_offset, offset);
        assert_eq!(found.line_bytes, line);
        assert_eq!(history.where_history(), 0);
        assert_eq!(history.current_history().unwrap().line_bytes, line);
    }
}

#[test]
fn case_insensitive_search_folds_ascii_bytes_only() {
    // A non-ASCII case pair does not match; an ASCII pair does.
    {
        let mut h = History::new();
        h.push("ÄLPHA");

        assert!(
            h.history_search_bytes_with_case("älpha".as_bytes(), HistoryDirection::Previous, true)
                .is_none()
        );

        h.push("ALPHA");
        h.reset_cursor();
        let found = h
            .history_search_bytes_with_case(b"alpha", HistoryDirection::Previous, true)
            .expect("ASCII case-insensitive search");
        assert_eq!(found.entry_index, 1);
        assert_eq!(found.byte_offset, 0);
    }
    // The prefix and containing variants fold ASCII case only.
    {
        let mut h = History::new();
        h.push("ALPHA old");
        h.push("beta");
        h.push("ALPHA new");
        h.reset_cursor();

        assert_eq!(
            h.search_prefix_backward_bytes_with_case(b"alpha", b"alpha".to_vec(), true),
            Some(b"ALPHA new".to_vec())
        );
        assert_eq!(
            h.search_prefix_backward_bytes_with_case(b"alpha", b"alpha".to_vec(), true),
            Some(b"ALPHA old".to_vec())
        );
        assert_eq!(
            h.search_prefix_forward_bytes_with_case(b"alpha", true),
            Some(b"ALPHA new".to_vec())
        );

        let mut substring = History::new();
        substring.push("ALPHA old");
        substring.push("beta");
        substring.push("ALPHA new");
        substring.reset_cursor();
        assert_eq!(
            substring.search_containing_backward_from_cursor_bytes_with_case(
                b"alpha",
                b"alpha".to_vec(),
                true,
            ),
            Some(b"ALPHA new".to_vec())
        );
        assert_eq!(
            substring.search_containing_backward_from_cursor_bytes_with_case(
                b"alpha",
                b"alpha".to_vec(),
                true,
            ),
            Some(b"ALPHA old".to_vec())
        );

        let mut forward = History::new();
        forward.push("alpha old");
        forward.push("ALPHA new");
        forward.set_pos(0);
        assert_eq!(
            forward.search_containing_forward_from_cursor_bytes_with_case(
                b"alpha",
                b"alpha old".to_vec(),
                true,
            ),
            Some(b"ALPHA new".to_vec())
        );

        let mut non_ascii = History::new();
        non_ascii.push("ÄLPHA old");
        assert!(
            non_ascii
                .search_prefix_backward_bytes_with_case("älpha".as_bytes(), Vec::new(), true)
                .is_none()
        );
    }
}

#[test]
fn history_search_pos_preserves_cursor_across_boundaries_and_fallbacks() {
    // Mirrors the pinned GNU 8.3 position-search cases. Position zero and the
    // end are searchable; an invalid position falls back to the caller cursor.
    use HistoryDirection::{Next, Previous};

    let mut h = History::new();
    h.push("needle first");
    h.push("middle");
    h.push("needle last");

    let cases = [
        ("zero-prev", 1, "needle", Previous, 0, Some(0)),
        ("zero-next", 1, "needle", Next, 0, Some(0)),
        ("end-prev", 1, "needle", Previous, 3, Some(2)),
        ("end-next", 1, "needle", Next, 3, None),
        ("invalid-prev-middle", 1, "needle", Previous, 99, Some(0)),
        ("invalid-next-middle", 1, "needle", Next, 99, Some(2)),
        ("missing-prev", 1, "missing", Previous, 99, None),
        ("missing-next-max", 1, "missing", Next, usize::MAX, None),
        ("invalid-prev-end", 3, "needle", Previous, 99, Some(2)),
        ("invalid-next-end", 3, "needle", Next, 99, None),
    ];
    for (name, cursor, needle, direction, position, expected) in cases {
        h.set_pos(cursor);
        assert_eq!(h.where_history(), cursor, "{name}: before");
        assert_eq!(
            h.history_search_pos(needle, direction, position)
                .map(|found| found.entry_index),
            expected,
            "{name}: result"
        );
        assert_eq!(h.where_history(), cursor, "{name}: after");
    }
}

#[test]
fn prefix_and_position_searches_cover_boundaries_and_invalid_utf8() {
    // Anchored prefix search is position-inclusive and preserves the cursor on failure.
    {
        // GNU Readline 8.3 histsearch.c implements anchored prefix search through
        // the same position-inclusive history search as substring search.
        let mut h = History::new();
        h.push("alpha first");
        h.push("middle");
        h.push("alpha last");

        h.set_pos(0);
        assert_eq!(
            h.history_search_prefix("alpha", HistoryDirection::Previous)
                .map(|found| found.entry_index),
            Some(0)
        );
        h.set_pos(0);
        assert_eq!(
            h.history_search_prefix("alpha", HistoryDirection::Next)
                .map(|found| found.entry_index),
            Some(0)
        );
        h.set_pos(3);
        assert_eq!(
            h.history_search_prefix("alpha", HistoryDirection::Previous)
                .map(|found| found.entry_index),
            Some(2)
        );
        h.set_pos(3);
        assert!(
            h.history_search_prefix("alpha", HistoryDirection::Next)
                .is_none()
        );
        assert_eq!(
            h.where_history(),
            3,
            "a failed forward prefix search leaves the end cursor unchanged"
        );

        h.set_pos(1);
        assert!(
            h.history_search_prefix("missing", HistoryDirection::Previous)
                .is_none()
        );
        assert_eq!(
            h.where_history(),
            1,
            "a failed prefix search preserves the cursor"
        );
    }
    // The byte variants accept invalid UTF-8.
    {
        let mut h = History::new();
        h.push_bytes(b"pre \xffix".to_vec());
        h.push("middle");
        h.push_bytes(b"pre \xfeix".to_vec());

        h.set_pos(3);
        let found = h
            .history_search_prefix_bytes(b"pre \xff", HistoryDirection::Previous)
            .expect("byte prefix should match");
        assert_eq!(found.entry_index, 0);
        assert_eq!(found.line_bytes, b"pre \xffix");
        assert_eq!(h.where_history(), 0, "prefix search moves to the match");

        h.set_pos(1);
        let found = h
            .history_search_pos_bytes(b"\xff", HistoryDirection::Previous, 2)
            .expect("byte position search should match");
        assert_eq!(found.entry_index, 0);
        assert_eq!(h.where_history(), 1, "position search keeps the cursor");

        assert!(
            h.history_search_prefix_bytes(b"pre \x80", HistoryDirection::Previous)
                .is_none()
        );
    }
}

#[test]
fn searches_history_by_prefix_and_substring() {
    // Prefix searches move through matching entries in each direction.
    {
        let mut h = History::new();
        h.push("alpha one");
        h.push("beta");
        h.push("alpha two");
        h.reset_cursor();
        assert_eq!(
            h.search_prefix_backward_bytes(b"alp", b"alp".to_vec()),
            Some(b"alpha two".to_vec())
        );
        assert_eq!(
            h.search_prefix_backward_bytes(b"alp", b"alpha two".to_vec()),
            Some(b"alpha one".to_vec())
        );
        assert_eq!(
            h.search_prefix_forward_bytes(b"alp"),
            Some(b"alpha two".to_vec())
        );
        assert_eq!(h.search_prefix_forward_bytes(b"alp"), Some(b"alp".to_vec()));
    }
    // Substring search reports the match index.
    {
        let mut h = History::new();
        h.push("alpha one");
        h.push("beta");
        h.push("alpha two");
        assert_eq!(
            h.search_containing_backward_index_bytes(b"two", None),
            Some((2, b"alpha two".to_vec()))
        );
        assert_eq!(
            h.search_containing_backward_index_bytes(b"alp", None),
            Some((2, b"alpha two".to_vec()))
        );
    }
}

#[test]
fn forward_substring_search_at_end_preserves_current_edit_and_cursor() {
    let mut h = History::new();
    h.push("needle old");
    h.push("other");
    h.push("needle new");
    h.reset_cursor();

    assert!(
        h.search_containing_forward_from_cursor_bytes(b"needle", b"needle".to_vec())
            .is_none()
    );
    assert_eq!(
        h.where_history(),
        3,
        "forward search at history end must not wrap"
    );
    assert_eq!(
        h.navigate_bytes(HistoryDirection::Previous, b"needle".to_vec()),
        Some(b"needle new".to_vec())
    );
    assert_eq!(
        h.navigate_bytes(HistoryDirection::Next, b"needle new".to_vec()),
        Some(b"needle".to_vec()),
        "navigating back to the end must restore the current edit"
    );
}

#[test]
fn forward_index_substring_search_handles_after_boundaries_without_overflow() {
    let mut h = History::new();
    h.push("needle first");
    h.push("middle");
    h.push("needle last");

    assert_eq!(
        h.search_containing_forward_index_bytes(b"needle", None),
        Some((0, b"needle first".to_vec()))
    );
    assert_eq!(
        h.search_containing_forward_index_bytes(b"needle", Some(0)),
        Some((2, b"needle last".to_vec()))
    );
    assert!(
        h.search_containing_forward_index_bytes(b"needle", Some(2))
            .is_none()
    );
    assert!(
        h.search_containing_forward_index_bytes(b"needle", Some(3))
            .is_none()
    );
    assert!(
        h.search_containing_forward_index_bytes(b"needle", Some(usize::MAX))
            .is_none()
    );
    assert!(
        h.search_containing_forward_index_bytes(b"", Some(usize::MAX))
            .is_none()
    );
}

#[test]
fn backward_index_substring_search_handles_before_boundaries_without_underflow() {
    let mut h = History::new();
    h.push("needle first");
    h.push("middle");
    h.push("needle last");
    h.reset_cursor();

    for (name, before, expected) in [
        ("default", None, Some((2, b"needle last".to_vec()))),
        (
            "exclusive bound",
            Some(2),
            Some((0, b"needle first".to_vec())),
        ),
        ("zero bound", Some(0), None),
        (
            "past end",
            Some(usize::MAX),
            Some((2, b"needle last".to_vec())),
        ),
    ] {
        assert_eq!(
            h.search_containing_backward_index_bytes(b"needle", before),
            expected,
            "{name}"
        );
        assert_eq!(h.where_history(), 3, "{name}: search must not move cursor");
    }
}

#[test]
fn index_substring_search_returns_none_for_empty_needle_without_moving_cursor() {
    let mut h = History::new();
    h.push("first");
    h.push("middle");
    h.push("last");
    assert!(h.set_pos(1));

    assert!(
        h.search_containing_forward_index_bytes(b"", Some(0))
            .is_none()
    );
    assert_eq!(h.where_history(), 1);
    assert!(
        h.search_containing_backward_index_bytes(b"", Some(2))
            .is_none()
    );
    assert_eq!(h.where_history(), 1);
}

#[test]
fn index_substring_search_follows_entry_mutations() {
    let mut h = History::new();
    h.push("first");
    h.push("rare needle");
    h.push("last");

    assert_eq!(
        h.search_containing_forward_index_bytes(b"needle", None),
        Some((1, b"rare needle".to_vec()))
    );
    assert_eq!(
        h.search_containing_backward_index_bytes(b"needle", None),
        Some((1, b"rare needle".to_vec()))
    );
    assert!(h.set_line_bytes(1, b"changed".to_vec()));
    assert_eq!(
        h.search_containing_forward_index_bytes(b"needle", None),
        None
    );
    assert_eq!(
        h.search_containing_backward_index_bytes(b"needle", None),
        None
    );
    assert!(h.set_line_bytes(1, b"restored needle".to_vec()));
    assert_eq!(
        h.search_containing_forward_index_bytes(b"needle", Some(0)),
        Some((1, b"restored needle".to_vec()))
    );
    assert!(h.remove(0).is_some());
    assert_eq!(
        h.search_containing_backward_index_bytes(b"needle", None),
        Some((0, b"restored needle".to_vec()))
    );
}

#[test]
fn push_preserves_adjacent_duplicates() {
    let mut h = History::new();
    h.push("same");
    h.push("same");
    assert_eq!(h.entries().len(), 2);
}

#[test]
fn explicit_empty_entries_affect_event_expansion_and_stifling() {
    let mut history = History::new();
    history.push("first");
    history.push("");
    assert_eq!(history.len(), 2);
    assert_eq!(history.entries()[0].line_bytes, b"first");
    assert!(history.entries()[1].line_bytes.is_empty());
    assert_eq!(
        expand_history(
            b"!!",
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
        Vec::<u8>::new()
    );
    assert!(history.add_time("#123"));
    assert_eq!(
        history.entries()[1].timestamp.as_deref(),
        Some(b"#123" as &[u8])
    );

    history.push_bytes(Vec::new());
    assert_eq!(history.len(), 3);
    assert!(history.entries()[2].line_bytes.is_empty());
    assert!(history.add_time("#456"));
    assert_eq!(
        history.entries()[2].timestamp.as_deref(),
        Some(b"#456" as &[u8])
    );

    let mut bounded = History::new();
    bounded.stifle(2);
    bounded.push("first");
    bounded.push("");
    bounded.push("last");
    assert_eq!(
        bounded
            .entries()
            .iter()
            .map(|entry| entry.line_bytes.clone())
            .collect::<Vec<_>>(),
        vec![Vec::new(), b"last".to_vec()]
    );

    let mut zero = History::new();
    zero.stifle(0);
    zero.push("");
    assert!(zero.is_empty());
}

#[test]
fn supports_history_library_state_and_stifle_operations() {
    let mut h = History::new();
    // Byte accounting here assumes unstamped creation; keep the default
    // add-time marker off so the pushes stay bare.
    h.set_comment_char(0);
    h.push("one");
    h.push("two");
    h.push("three");
    assert!(h.add_time("#1700000000"));
    assert_eq!(
        h.entries()[2].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    assert_eq!(
        h.total_bytes(),
        "one".len() + "two".len() + "three".len() + "#1700000000".len()
    );

    h.stifle(2);
    assert!(h.is_stifled());
    assert_eq!(h.max_entries(), Some(2));
    assert_eq!(h.len(), 2);
    assert_eq!(h.get(0).map(|entry| entry.line()), Some("two".into()));
    let state = h.state();
    h.set_state(state.clone());
    assert_eq!(h.state(), state);
    assert_eq!(h.unstifle(), Some(2));
    assert!(!h.is_stifled());

    let old = h.replace(1, "THREE").unwrap();
    assert_eq!(old.line(), "three");
    assert!(h.entries()[1].modified);
    let removed = h.remove(0).unwrap();
    assert_eq!(removed.line(), "two");
    assert_eq!(h.get(0).map(|entry| entry.line()), Some("THREE".into()));
    // Explicit removal does not advance the base like a retention trim.
    assert_eq!(h.event_base(), Some(2));
    assert_eq!(
        HistoryBackend::get_event_entry(&h, 2).unwrap().line(),
        "THREE"
    );
    h.clear();
    assert!(h.is_empty());
}

#[test]
fn total_bytes_counts_resident_timestamps() {
    let mut history = History::new();
    // This test accounts explicit `add_time` bytes; keep creation unstamped.
    history.set_comment_char(0);

    // An explicitly empty timestamp adds nothing.
    history.push("one");
    assert!(history.add_time(""));
    assert_eq!(history.total_bytes(), 3);

    // Multibyte bytes; replacement keeps the empty timestamp and recounts.
    history.push("\u{e9}");
    assert!(history.add_time(""));
    history.replace(0, "changed").unwrap();
    assert_eq!(history.total_bytes(), 7 + 2);
}

#[test]
fn entry_replacement_preserves_metadata_and_marks_changes() {
    // set_line_bytes keeps the timestamp, invalidates stale undo on changed content, and marks edits.
    {
        let mut history = History::new();
        history.push("old timed");
        assert!(history.add_time("#1700000000"));
        let undo = vec![HistoryUndoEntry {
            start: 1,
            deleted: b"old".to_vec(),
            inserted: b"new".to_vec(),
            undo_point: None,
        }];
        assert!(history.set_undo_list(0, undo.clone()));

        assert!(history.set_line_bytes(0, b"old timed".to_vec()));
        assert!(!history.entries()[0].modified);
        assert_eq!(history.undo_list(0), Some(undo.as_slice()));
        assert!(history.set_line_bytes(0, b"new timed".to_vec()));
        assert!(history.entries()[0].modified);
        assert_eq!(history.entries()[0].line_bytes, b"new timed");
        assert_eq!(
            history.entries()[0].timestamp.as_deref(),
            Some(b"#1700000000" as &[u8])
        );
        assert_eq!(history.undo_list(0), Some([].as_slice()));
        assert!(!history.set_line_bytes(1, b"missing".to_vec()));
    }
    // replace returns the previous entry, preserves its metadata and serializes stamped entries.
    {
        let mut history = History::new();
        // The second line must stay unstamped to exercise the bare-write tail,
        // so creation stamping stays off for both pushes here.
        history.set_comment_char(0);
        history.push("old timed");
        assert!(history.add_time("#1700000000"));
        history.push("old untimed");
        let undo = vec![HistoryUndoEntry {
            start: 1,
            deleted: b"old".to_vec(),
            inserted: b"new".to_vec(),
            undo_point: None,
        }];
        assert!(history.set_undo_list(0, undo.clone()));

        let previous = history.replace(0, "new timed").unwrap();
        assert_eq!(previous.line_bytes, b"old timed");
        assert_eq!(previous.timestamp.as_deref(), Some(b"#1700000000" as &[u8]));
        assert!(!previous.modified);
        assert_eq!(previous.undo_list, undo);
        assert_eq!(history.entries()[0].line_bytes, b"new timed");
        assert_eq!(
            history.entries()[0].timestamp.as_deref(),
            Some(b"#1700000000" as &[u8])
        );
        assert!(history.entries()[0].modified);
        assert!(history.undo_list(0).unwrap().is_empty());

        let previous = history.replace(1, "new untimed").unwrap();
        assert_eq!(previous.line_bytes, b"old untimed");
        assert_eq!(previous.timestamp, None);
        assert_eq!(history.entries()[1].timestamp, None);
        assert!(history.entries()[1].modified);

        assert!(history.replace(2, "invalid").is_none());
        assert_eq!(history.entries().len(), 2);
        assert_eq!(history.entries()[1].line_bytes, b"new untimed");

        // The pinned GNU 8.3 position fixture covers selected cases in this matrix.
        let (dir, path) = tmp_history_path();
        history
            .write_file_with_options(&path, write_options(true))
            .unwrap();
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "#1700000000\nnew timed\nnew untimed\n"
        );
    }
}

#[test]
fn replace_bytes_preserves_raw_line_metadata_and_cursor() {
    let mut history = History::new();
    history.push_bytes(b"old \xff".to_vec());
    assert!(history.add_time_bytes(b"#time \xfe".to_vec()));
    let undo = vec![HistoryUndoEntry {
        start: 1,
        deleted: b"old".to_vec(),
        inserted: b"new".to_vec(),
        undo_point: None,
    }];
    assert!(history.set_undo_list(0, undo.clone()));
    assert!(history.set_pos(0));

    let previous = history.replace_bytes(0, b"x\xffy".to_vec()).unwrap();
    assert_eq!(previous.line_bytes, b"old \xff");
    assert_eq!(previous.timestamp.as_deref(), Some(b"#time \xfe" as &[u8]));
    assert!(!previous.modified);
    assert_eq!(previous.undo_list, undo);
    assert_eq!(history.entries()[0].line_bytes, b"x\xffy");
    assert_eq!(
        history.entries()[0].timestamp.as_deref(),
        Some(b"#time \xfe" as &[u8])
    );
    assert!(history.entries()[0].modified);
    assert!(history.undo_list(0).unwrap().is_empty());
    assert_eq!(history.where_history(), 0);
    assert_eq!(history.current_history().unwrap().line_bytes, b"x\xffy");
    assert!(history.replace_bytes(1, b"missing".to_vec()).is_none());
    assert_eq!(history.where_history(), 0);
}

#[test]
fn replacement_preserves_numeric_position_for_valid_and_invalid_indexes() {
    for (stifled, positions, indexes) in [
        (false, &[0, 1, 2, 3, 4][..], &[0, 1, 2, 3, 4][..]),
        (true, &[1, 2, 4][..], &[0, 1, 2][..]),
    ] {
        for &pos in positions {
            for &index in indexes {
                let mut history = History::new();
                for line in ["A", "B", "C", "D"] {
                    history.push(line);
                }
                assert!(history.set_pos(pos));
                if stifled {
                    history.stifle(2);
                }
                let mut expected = if stifled {
                    vec!["C", "D"]
                } else {
                    vec!["A", "B", "C", "D"]
                };
                let old = expected.get(index).copied();
                let previous = history.replace(index, "R");
                assert_eq!(previous.as_ref().map(|entry| entry.line()).as_deref(), old);
                if index < expected.len() {
                    expected[index] = "R";
                }
                assert_eq!(
                    history.where_history(),
                    pos,
                    "stifled={stifled} pos={pos} index={index}"
                );
                assert_eq!(
                    history
                        .current_history()
                        .map(|entry| entry.line())
                        .as_deref(),
                    expected.get(pos).copied()
                );
                assert_eq!(
                    history
                        .entries()
                        .iter()
                        .map(|entry| entry.line())
                        .collect::<Vec<_>>(),
                    expected
                );
            }
        }
    }
}

#[test]
fn replace_preserves_cursor_and_invalid_remove_is_noop() {
    let mut history = History::new();
    history.push("first");
    history.push("second");

    // Replacing the positioned entry keeps the cursor in place.
    assert!(history.set_pos(0));
    let previous = history.replace(0, "changed").unwrap();
    assert_eq!(previous.line_bytes, b"first");
    assert_eq!(history.where_history(), 0);
    assert_eq!(history.current_history().unwrap().line_bytes, b"changed");
    assert_eq!(history.next_history().unwrap().line_bytes, b"second");
    assert_eq!(history.previous_history().unwrap().line_bytes, b"changed");

    // Replacing the middle entry keeps a middle cursor too.
    history.push("third");
    assert!(history.set_pos(1));
    history.replace(1, "middle").unwrap();
    assert_eq!(history.where_history(), 1);
    assert_eq!(history.current_history().unwrap().line_bytes, b"middle");

    // Removing an invalid index changes nothing, not even the cursor.
    assert!(history.set_pos(0));
    assert!(history.remove(99).is_none());
    assert_eq!(history.where_history(), 0);
    assert_eq!(history.current_history().unwrap().line_bytes, b"changed");
    assert_eq!(history.entries().len(), 3);
}

#[test]
fn remove_keeps_append_new_pending_entries_aligned() {
    let (dir, path) = tmp_history_path();
    std::fs::write(&path, "old1\nold2\n").unwrap();

    // Removing a loaded entry keeps the surviving unsaved entry in append-new.
    let mut loaded = History::read_file(&path).unwrap();
    loaded.push("unsaved");
    assert!(loaded.remove(0).is_some());
    loaded.push("fresh");
    loaded.append_new_to_file(&path).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "old1\nold2\nunsaved\nfresh\n"
    );

    // Control: removing the unsaved entry appends only the later entry.
    std::fs::write(&path, "old1\nold2\n").unwrap();
    let mut loaded = History::read_file(&path).unwrap();
    loaded.push("unsaved");
    assert!(loaded.remove(2).is_some());
    loaded.push("fresh");
    loaded.append_new_to_file(&path).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "old1\nold2\nfresh\n"
    );

    // Invalid removal appends everything after the loaded prefix.
    std::fs::write(&path, "old1\nold2\n").unwrap();
    let mut loaded = History::read_file(&path).unwrap();
    loaded.push("unsaved");
    assert!(loaded.remove(9).is_none());
    loaded.push("fresh");
    loaded.append_new_to_file(&path).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "old1\nold2\nunsaved\nfresh\n"
    );
}

#[test]
fn stifle_preserves_offsets_and_state_across_trimming_and_noop_caps() {
    for limit in 0..=4 {
        for position in 0..=3 {
            let mut h = History::new();
            for line in ["alpha", "beta", "gamma"] {
                h.push(line);
            }
            assert!(h.set_pos(position));
            h.stifle(limit);
            let expected = &["alpha", "beta", "gamma"][3 - limit.min(3)..];
            let lines: Vec<_> = h.entries().iter().map(|e| e.line()).collect();
            assert_eq!(lines, expected, "limit={limit} position={position}");
            assert_eq!(h.where_history(), position);
            assert_eq!(
                h.current_index(),
                (position < expected.len()).then_some(position)
            );
            assert_eq!(
                h.current_history().map(|e| e.line().into_owned()),
                expected.get(position).map(|s| s.to_string())
            );
            let state = h.state();
            assert!(h.set_pos(0));
            h.set_state(state.clone());
            assert_eq!(h.state(), state);
        }
    }
}

#[test]
fn unstifle_preserves_measured_offsets_and_entries() {
    for (limit, positions, expected) in [
        (0, &[0, 2, 4][..], &[][..]),
        (2, &[0, 1, 2, 3, 4][..], &["C", "D"][..]),
    ] {
        for &position in positions {
            let mut history = History::new();
            for line in ["A", "B", "C", "D"] {
                history.push(line);
            }
            assert!(history.set_pos(position));
            history.stifle(limit);
            assert!(history.is_stifled());
            assert_eq!(history.unstifle(), Some(limit));
            assert!(!history.is_stifled());
            assert_eq!(history.max_entries(), None);
            assert_eq!(history.where_history(), position);
            assert_eq!(
                history
                    .entries()
                    .iter()
                    .map(|e| e.line())
                    .collect::<Vec<_>>(),
                expected,
                "limit={limit} position={position}"
            );
            assert_eq!(
                history.current_history().map(|e| e.line().into_owned()),
                expected.get(position).map(|s| s.to_string())
            );
        }
    }
}

#[test]
fn clear_resets_measured_offsets_and_preserves_stifling() {
    for (limit, positions) in [
        (None, &[0, 1, 2, 3, 4][..]),
        (Some(2), &[1, 4][..]),
        (Some(0), &[4][..]),
    ] {
        for &position in positions {
            let mut history = History::new();
            for line in ["A", "B", "C", "D"] {
                history.push(line);
            }
            assert!(history.set_pos(position));
            if let Some(limit) = limit {
                history.stifle(limit);
            }
            assert_eq!(history.where_history(), position);
            history.clear();
            assert_eq!(
                history.where_history(),
                0,
                "limit={limit:?} position={position}"
            );
            assert!(history.entries().is_empty());
            assert_eq!(history.is_stifled(), limit.is_some());
            assert_eq!(history.max_entries(), limit);
        }
    }
}

#[test]
fn post_stifle_append_preserves_even_beyond_end_offsets() {
    for bytes in [false, true] {
        for limit in 0..=2 {
            for position in [1, 3] {
                let mut h = History::new();
                for line in ["alpha", "beta", "gamma"] {
                    h.push(line);
                }
                assert!(h.set_pos(position));
                h.stifle(limit);
                if bytes {
                    h.push_bytes(b"delta".to_vec());
                } else {
                    h.push("delta");
                }
                let expected: &[&str] = match limit {
                    0 => &[],
                    1 => &["delta"],
                    _ => &["gamma", "delta"],
                };
                assert_eq!(
                    h.entries().iter().map(|e| e.line()).collect::<Vec<_>>(),
                    expected
                );
                assert_eq!(h.where_history(), position);
                assert_eq!(
                    h.current_history().map(|e| e.line().into_owned()),
                    expected.get(position).map(|s| s.to_string())
                );
            }
        }
    }
}

#[test]
fn beyond_end_cursor_operations_are_safe_and_recoverable() {
    for offset in [3, usize::MAX] {
        let mut h = History::new();
        for line in ["alpha", "beta", "gamma"] {
            h.push(line);
        }
        assert!(h.set_pos(3));
        h.stifle(2);
        let mut state = h.state();
        state.offset = offset;
        h.set_state(state.clone());
        assert_eq!(h.current_index(), None);
        assert!(h.current_history().is_none());
        assert!(h.previous_history().is_none());
        assert!(h.next_history().is_none());
        for direction in [HistoryDirection::Previous, HistoryDirection::Next] {
            assert!(h.navigate_bytes(direction, b"edit".to_vec()).is_none());
            assert!(h.history_search_bytes(b"a", direction).is_none());
            assert!(h.history_search_prefix("a", direction).is_none());
            assert!(h.history_search_pos("a", direction, usize::MAX).is_none());
        }
        assert!(h.next_after_current_cursor_bytes().is_none());
        assert!(h.search_prefix_backward_bytes(b"a", vec![]).is_none());
        assert!(h.search_prefix_forward_bytes(b"a").is_none());
        assert!(
            h.search_containing_backward_from_cursor_bytes(b"a", vec![])
                .is_none()
        );
        assert!(
            h.search_containing_forward_from_cursor_bytes(b"a", vec![])
                .is_none()
        );
        assert_eq!(h.where_history(), offset);
        // An explicit valid search position is independent of the invalid cursor.
        assert!(
            h.history_search_pos("beta", HistoryDirection::Next, 0)
                .is_some()
        );
        assert_eq!(h.where_history(), offset);
        assert!(!h.set_pos(3));
        assert_eq!(h.where_history(), offset);
        assert_eq!(
            h.beginning_bytes(b"edit".to_vec())
                .map(|line| String::from_utf8(line).unwrap()),
            Some("beta".to_string())
        );
        assert_eq!(h.where_history(), 0);
        assert_eq!(h.end_bytes(), Some(Vec::new()));
        assert_eq!(h.where_history(), h.len());
        h.set_state(state);
        assert_eq!(h.where_history(), offset);
        h.push("delta");
        assert_eq!(h.where_history(), offset);
        assert!(h.set_pos(2));
        assert_eq!(
            h.previous_history().map(|e| e.line().into_owned()),
            Some("delta".to_string())
        );
    }

    // The same safety holds when stifling leaves no resident entries.
    let mut empty = History::new();
    empty.push("alpha");
    assert!(empty.set_pos(1));
    empty.stifle(0);
    assert!(empty.previous_history().is_none());
    assert!(empty.next_history().is_none());
    assert!(
        empty
            .history_search_bytes(b"a", HistoryDirection::Previous)
            .is_none()
    );
    assert_eq!(empty.where_history(), 1);
    assert_eq!(empty.end_bytes(), Some(Vec::new()));
    assert_eq!(empty.where_history(), 0);
    assert!(empty.set_pos(0));
    assert_eq!(empty.where_history(), 0);
}

#[test]
fn file_import_preserves_numeric_cursor() {
    let (dir, path) = tmp_history_path();
    fs::write(&path, "file-alpha\nfile-beta\nfile-gamma\n").unwrap();

    for ranged in [false, true] {
        let fresh = if ranged {
            History::read_file_range(&path, 0, Some(3)).unwrap()
        } else {
            History::read_file(&path).unwrap()
        };
        assert_eq!(fresh.where_history(), 0);
        assert_eq!(fresh.current_history().unwrap().line(), "file-alpha");
        assert_eq!(fresh.len(), 3);

        for position in [0, 1, 2, 3] {
            let mut history = History::new();
            for line in ["old-a", "old-b", "old-c"] {
                history.push(line);
            }
            assert!(history.set_pos(position));
            if ranged {
                history.load_file_range(&path, 0, Some(3), None).unwrap();
            } else {
                history.load_file(&path, None).unwrap();
            }
            assert_eq!(history.where_history(), position);
            assert_eq!(
                history.current_history().unwrap().line(),
                ["old-a", "old-b", "old-c", "file-alpha"][position]
            );
            assert_eq!(
                history
                    .entries()
                    .iter()
                    .map(|e| e.line())
                    .collect::<Vec<_>>(),
                [
                    "old-a",
                    "old-b",
                    "old-c",
                    "file-alpha",
                    "file-beta",
                    "file-gamma"
                ]
            );
        }

        for position in [1, 3] {
            for explicit_cap in [false, true] {
                let mut history = History::new();
                for line in ["old-a", "old-b", "old-c"] {
                    history.push(line);
                }
                assert!(history.set_pos(position));
                if !explicit_cap {
                    history.stifle(2);
                }
                let cap = explicit_cap.then_some(2);
                if ranged {
                    history.load_file_range(&path, 0, Some(3), cap).unwrap();
                } else {
                    history.load_file(&path, cap).unwrap();
                }
                assert_eq!(history.where_history(), position);
                assert_eq!(
                    history
                        .entries()
                        .iter()
                        .map(|e| e.line())
                        .collect::<Vec<_>>(),
                    ["file-beta", "file-gamma"]
                );
                assert_eq!(
                    history.current_history().map(|e| e.line_bytes.as_slice()),
                    (position == 1).then_some(b"file-gamma".as_slice())
                );
                // Imported entries are part of the loaded watermark, even after trimming.
                let output = dir.path().join("appended");
                fs::write(&output, "").unwrap();
                history.append_new_to_file(&output).unwrap();
                assert_eq!(fs::read(&output).unwrap(), b"");
            }
        }
    }
}

#[test]
fn cursor_snapshot_restores_saved_edit_and_tracks_front_trims() {
    let mut history = History::new();
    history.push("first");
    history.push("second");
    history.reset_cursor();
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
        Some(b"second".to_vec())
    );
    let state = history.cursor_state();

    history.stifle(1);
    assert_eq!(history.entries()[0].line_bytes, b"second");
    let removed = history.restore_cursor_state(state);

    assert_eq!(removed, 1);
    assert_eq!(history.current_history().unwrap().line_bytes, b"second");
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Next, Vec::new()),
        Some(b"draft".to_vec())
    );
}

#[test]
fn cursor_snapshot_after_saved_entry_removal_returns_to_end() {
    let mut history = History::new();
    for line in ["first", "second", "third"] {
        history.push(line);
    }
    history.reset_cursor();
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
        Some(b"third".to_vec())
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, b"third".to_vec()),
        Some(b"second".to_vec())
    );
    let state = history.cursor_state();

    assert_eq!(history.remove(1).unwrap().line_bytes, b"second");
    assert_eq!(history.restore_cursor_state(state), 0);

    assert_eq!(history.where_history(), history.len());
    assert!(history.current_history().is_none());
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"third".to_vec())
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Next, b"third".to_vec()),
        Some(b"draft".to_vec())
    );
}

#[test]
fn cursor_snapshot_after_clear_does_not_point_into_reloaded_entries() {
    let mut history = History::new();
    history.push("old");
    history.reset_cursor();
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
        Some(b"old".to_vec())
    );
    let state = history.cursor_state();

    history.clear();
    history.push("new");
    assert_eq!(history.restore_cursor_state(state), 1);

    assert!(history.current_history().is_none());
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"new".to_vec())
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Next, Vec::new()),
        Some(b"draft".to_vec())
    );
}

#[test]
fn stifle_effective_streaming_matches_callcap_parity() {
    fn assert_observable_parity(stifled: &History, capped: &History) {
        assert_eq!(
            stifled.entries().len(),
            capped.entries().len(),
            "entry count parity"
        );
        for (left, right) in stifled.entries().iter().zip(capped.entries().iter()) {
            assert_eq!(
                left.line_bytes, right.line_bytes,
                "merge/content bytes parity"
            );
            assert_eq!(left.timestamp, right.timestamp, "timestamp parity");
        }
        assert_eq!(
            stifled.event_base(),
            capped.event_base(),
            "event_base parity"
        );
        assert_eq!(
            stifled.multiline_entries(),
            capped.multiline_entries(),
            "counter parity"
        );
        assert_eq!(
            stifled.where_history(),
            capped.where_history(),
            "cursor parity"
        );
        assert_eq!(
            stifled.cursor_state(),
            capped.cursor_state(),
            "front-trim/cursor-state parity"
        );
    }

    fn load_default_pair(file: &std::path::Path, write_timestamps: bool, preset_ml: i64) {
        // Both sides stay stifled so the effective limit is 1 either way:
        // `None` relies on the stifle cap while `Some(1)` intersects it.
        // This checks the stifle-effective dispatch against the call-cap
        // oracle without mixing stifled/unstrifled event numbering.
        let mut stifled = History::new();
        stifled.set_write_timestamps(write_timestamps);
        stifled.set_multiline_entries(preset_ml);
        stifled.stifle(1);
        stifled.load_file(file, None).unwrap();
        let mut capped = History::new();
        capped.set_write_timestamps(write_timestamps);
        capped.set_multiline_entries(preset_ml);
        capped.stifle(1);
        capped.load_file(file, Some(1)).unwrap();
        assert_observable_parity(&stifled, &capped);
    }

    fn load_options_pair(file: &std::path::Path, options: HistoryReadOptions, seed: &[&str]) {
        let mut stifled = History::new();
        for line in seed {
            stifled.push(*line);
        }
        stifled.stifle(1);
        stifled.load_file_with_options(file, None, options).unwrap();
        let mut capped = History::new();
        for line in seed {
            capped.push(*line);
        }
        capped.stifle(1);
        capped
            .load_file_with_options(file, Some(1), options)
            .unwrap();
        assert_observable_parity(&stifled, &capped);
    }

    fn load_range_pair(
        file: &std::path::Path,
        from: usize,
        to: Option<usize>,
        write_timestamps: bool,
        preset_ml: i64,
        seed: &[&str],
    ) {
        let mut stifled = History::new();
        for line in seed {
            stifled.push(*line);
        }
        stifled.set_write_timestamps(write_timestamps);
        stifled.set_multiline_entries(preset_ml);
        stifled.stifle(1);
        stifled.load_file_range(file, from, to, None).unwrap();
        let mut capped = History::new();
        for line in seed {
            capped.push(*line);
        }
        capped.set_write_timestamps(write_timestamps);
        capped.set_multiline_entries(preset_ml);
        capped.stifle(1);
        capped.load_file_range(file, from, to, Some(1)).unwrap();
        assert_observable_parity(&stifled, &capped);
    }

    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain");
    // Five plain entries exercise suffix truncation with an effective limit of 1.
    fs::write(&plain, b"one\ntwo\nthree\nfour\nfive\n").unwrap();
    let stamped = dir.path().join("stamped");
    fs::write(
        &stamped,
        b"#1700000000\none\n#1700000001\ntwo\n#1700000002\nthree\n#1700000003\nfour\n#1700000004\nfive\n",
    )
    .unwrap();

    // Default loads: PerLine plain (wt=false) and Joined stamped (wt=true).
    load_default_pair(&plain, false, 0);
    load_default_pair(&stamped, true, 0);
    load_default_pair(&stamped, false, 0);
    // Default Joined plain merge: preset Joined grouping joins the plain
    // suffix onto the resident last entry.
    {
        let mut stifled = History::new();
        stifled.push("resident");
        stifled.set_multiline_entries(1);
        stifled.stifle(1);
        stifled.load_file(&plain, None).unwrap();
        let mut capped = History::new();
        capped.push("resident");
        capped.set_multiline_entries(1);
        capped.stifle(1);
        capped.load_file(&plain, Some(1)).unwrap();
        assert_observable_parity(&stifled, &capped);
        // The merge keeps a single entry joining resident and file bytes.
        assert_eq!(stifled.entries().len(), 1);
        assert_eq!(
            stifled.entries()[0].line_bytes,
            capped.entries()[0].line_bytes
        );
    }

    // Options PerLine into empty and seeded stifled histories.
    let perline = per_line_opts();
    load_options_pair(&plain, perline, &[]);
    load_options_pair(&stamped, perline, &[]);
    load_options_pair(&plain, perline, &["old-a", "old-b"]);
    load_options_pair(&stamped, perline, &["old-a", "old-b"]);

    // Options Joined: stamped and plain-merge cases.
    let joined = HistoryReadOptions {
        multiline: HistoryMultiline::Joined,
        ..Default::default()
    };
    load_options_pair(&stamped, joined, &[]);
    load_options_pair(&plain, joined, &["resident"]);
    load_options_pair(&plain, joined, &[]);

    // Range loads retain the same parity on full and bounded selections.
    load_range_pair(&plain, 0, None, false, 0, &[]);
    load_range_pair(&stamped, 0, None, false, 0, &[]);
    load_range_pair(&plain, 1, Some(4), false, 0, &[]);
    load_range_pair(&plain, 1, Some(4), false, 0, &["old-a"]);
    load_range_pair(&stamped, 0, None, true, 0, &["old-a"]);
}
