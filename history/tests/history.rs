use std::fs;
#[cfg(unix)]
use std::num::NonZeroUsize;

#[cfg(unix)]
use history::HistoryWriteOptions;
use history::expansion::{
    HistoryChars, HistoryExpansionError, HistoryExpansionPolicy, HistoryExpansionState,
    HistoryExpansionStatus, expand_history, expand_history_with_state, expand_history_with_status,
    expand_history_with_status_with_state, get_history_event, history_arg_extract,
    history_tokenize,
};
use history::{
    History, HistoryAppendOptions, HistoryDirection, HistoryEntry, HistoryMultiline,
    HistoryNulPolicy, HistoryRangePolicy, HistoryReadOptions, HistoryUndoEntry,
};

#[cfg(unix)]
fn write_options_with_hops(hops: usize) -> HistoryWriteOptions {
    let mut options = HistoryWriteOptions::default();
    options.maximum_symlink_hops = NonZeroUsize::new(hops).unwrap();
    options
}

#[cfg(unix)]
fn write_options_preserving_mode(preserve: bool) -> HistoryWriteOptions {
    let mut options = HistoryWriteOptions::default();
    options.preserve_symlink_target_mode = preserve;
    options
}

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
}

#[test]
fn event_base_survives_non_append_trims_and_resets_after_clear() {
    let mut history = History::new();
    for line in ["alpha", "bravo", "charlie"] {
        history.push(line);
    }
    assert_eq!(history.event_base(), Some(1));

    history.enforce_max_len_preserving_position(Some(2));
    assert_eq!(history.event_base(), Some(1));
    history.remove(0).unwrap();
    assert_eq!(history.event_base(), Some(1));

    history.push("delta");
    history.stifle(1);
    assert_eq!(history.event_base(), Some(1));
    history.push("echo");
    assert_eq!(history.event_base(), Some(2));

    history.clear();
    assert_eq!(history.event_base(), Some(1));
}

#[test]
fn history_expansion_absolute_numbers_follow_stifled_append_base() {
    // Pinned GNU History 8.3's `stifle-after-add` and `stifle-before-add`
    // fixtures distinguish resident ordinals from absolute event numbers once
    // appending while capped advances history_base.
    let policy = HistoryExpansionPolicy::default();
    let expand = |history: &History, line: &[u8]| {
        expand_history(line, history, HistoryChars::parse("!^#"), &policy, |_| {
            false
        })
    };

    let mut stifled_after_add = History::new();
    for line in ["echo alpha", "echo bravo", "echo charlie"] {
        stifled_after_add.push(line);
    }
    assert_eq!(stifled_after_add.event_base(), Some(1));
    stifled_after_add.stifle(2);
    assert_eq!(stifled_after_add.event_base(), Some(1));
    assert_eq!(expand(&stifled_after_add, b"!1").unwrap(), b"echo bravo");
    assert_eq!(expand(&stifled_after_add, b"!2").unwrap(), b"echo charlie");
    assert!(expand(&stifled_after_add, b"!3").is_err());
    stifled_after_add.push("echo delta");
    assert_eq!(stifled_after_add.event_base(), Some(2));
    assert!(expand(&stifled_after_add, b"!1").is_err());
    assert_eq!(expand(&stifled_after_add, b"!2").unwrap(), b"echo charlie");
    assert_eq!(expand(&stifled_after_add, b"!3").unwrap(), b"echo delta");
    assert!(expand(&stifled_after_add, b"!4").is_err());
    assert_eq!(expand(&stifled_after_add, b"!-1").unwrap(), b"echo delta");
    assert_eq!(expand(&stifled_after_add, b"!-2").unwrap(), b"echo charlie");
    assert_eq!(
        stifled_after_add.get_1_based_entry(1).unwrap().line_bytes,
        b"echo charlie"
    );

    let mut stifled_before_add = History::new();
    stifled_before_add.stifle(2);
    for line in ["echo alpha", "echo bravo", "echo charlie"] {
        stifled_before_add.push(line);
    }
    assert_eq!(stifled_before_add.event_base(), Some(2));
    assert!(expand(&stifled_before_add, b"!1").is_err());
    assert_eq!(expand(&stifled_before_add, b"!2").unwrap(), b"echo bravo");
    assert_eq!(expand(&stifled_before_add, b"!3").unwrap(), b"echo charlie");
    assert_eq!(
        expand(&stifled_before_add, b"!-1").unwrap(),
        b"echo charlie"
    );
    assert_eq!(expand(&stifled_before_add, b"!-2").unwrap(), b"echo bravo");
    stifled_before_add.push("echo delta");
    assert_eq!(stifled_before_add.event_base(), Some(3));
    assert!(expand(&stifled_before_add, b"!1").is_err());
    assert!(expand(&stifled_before_add, b"!2").is_err());
    assert_eq!(expand(&stifled_before_add, b"!3").unwrap(), b"echo charlie");
    assert_eq!(expand(&stifled_before_add, b"!4").unwrap(), b"echo delta");
    assert_eq!(expand(&stifled_before_add, b"!-1").unwrap(), b"echo delta");
    assert_eq!(
        expand(&stifled_before_add, b"!-2").unwrap(),
        b"echo charlie"
    );

    stifled_before_add.clear();
    assert_eq!(stifled_before_add.event_base(), Some(1));
    stifled_before_add.push("echo fresh");
    assert_eq!(expand(&stifled_before_add, b"!1").unwrap(), b"echo fresh");

    // The pinned stifle-clear-reseed sequence resets the absolute event base.
    let mut stifled_clear_reseed = History::new();
    stifled_clear_reseed.stifle(2);
    for line in ["echo alpha", "echo bravo", "echo charlie"] {
        stifled_clear_reseed.push(line);
    }
    stifled_clear_reseed.clear();
    assert!(stifled_clear_reseed.is_empty());
    assert_eq!(stifled_clear_reseed.max_entries(), Some(2));
    stifled_clear_reseed.stifle(2);
    for line in ["echo delta", "echo echo", "echo foxtrot"] {
        stifled_clear_reseed.push(line);
    }
    assert_eq!(stifled_clear_reseed.len(), 2);
    assert_eq!(
        stifled_clear_reseed
            .entries()
            .iter()
            .map(|entry| entry.line_bytes.as_slice())
            .collect::<Vec<_>>(),
        [b"echo echo".as_slice(), b"echo foxtrot".as_slice()]
    );
    assert!(expand(&stifled_clear_reseed, b"!1").is_err());
    for (input, expected) in [
        (b"!2".as_slice(), b"echo echo".as_slice()),
        (b"!3", b"echo foxtrot"),
        (b"!-1", b"echo foxtrot"),
        (b"!-2", b"echo echo"),
    ] {
        assert_eq!(expand(&stifled_clear_reseed, input).unwrap(), expected);
    }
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

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "imported\n").unwrap();
    let mut history = History::new();
    history.push("old");
    history.load_file(&path, None).unwrap();
    assert_eq!(history.where_history(), 0);
    assert_eq!(history.current_history().unwrap().line(), "old");
}

#[test]
fn history_import_cursor_matches_pinned_gnu_cases() {
    const OLD: &[&str] = &["old-a", "old-b", "old-c"];
    const FILE: &[&str] = &["file-alpha", "file-beta", "file-gamma"];
    const FULL: &[&str] = &[
        "old-a",
        "old-b",
        "old-c",
        "file-alpha",
        "file-beta",
        "file-gamma",
    ];
    const STIFLED: &[&str] = &["file-beta", "file-gamma"];

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "file-alpha\nfile-beta\nfile-gamma\n").unwrap();

    // Mirror the full-read and range-read rows in the pinned GNU fixture.
    let cases = [
        (
            "full empty pos0 cap0",
            false,
            false,
            0,
            false,
            FILE,
            0,
            Some("file-alpha"),
        ),
        (
            "full old pos0 cap0",
            false,
            true,
            0,
            false,
            FULL,
            0,
            Some("old-a"),
        ),
        (
            "full old pos2 cap0",
            false,
            true,
            2,
            false,
            FULL,
            2,
            Some("old-c"),
        ),
        (
            "full old pos3 cap0",
            false,
            true,
            3,
            false,
            FULL,
            3,
            Some("file-alpha"),
        ),
        (
            "range old pos1 cap0",
            true,
            true,
            1,
            false,
            FULL,
            1,
            Some("old-b"),
        ),
        (
            "full old pos1 cap1",
            false,
            true,
            1,
            true,
            STIFLED,
            1,
            Some("file-gamma"),
        ),
        ("full old pos3 cap1", false, true, 3, true, STIFLED, 3, None),
        ("range old pos3 cap1", true, true, 3, true, STIFLED, 3, None),
    ];

    for (name, ranged, populated, position, stifled, expected, expected_pos, current) in cases {
        let mut history = History::new();
        if populated {
            for entry in OLD {
                history.push(*entry);
            }
            assert!(history.set_pos(position), "{name}");
        }
        if stifled {
            history.stifle(2);
        }

        if ranged {
            history.load_file_range(&path, 0, Some(3), None).unwrap();
        } else {
            history.load_file(&path, None).unwrap();
        }

        let entries: Vec<_> = history
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect();
        assert_eq!(
            entries,
            expected
                .iter()
                .map(|entry| (*entry).to_owned())
                .collect::<Vec<_>>(),
            "{name}"
        );
        assert_eq!(history.where_history(), expected_pos, "{name}");
        assert_eq!(
            history
                .current_history()
                .map(|entry| entry.line().into_owned()),
            current.map(str::to_owned),
            "{name}"
        );
    }
}

#[test]
fn forward_history_search_includes_current_position() {
    // Like GNU `history_search`, the positioned entry is included in both
    // directions; repeat commands step past it at their own call sites.
    let mut h = History::new();
    h.push("needle one");
    h.push("needle two");
    h.set_pos(0);

    let found = h
        .history_search_bytes(b"needle", HistoryDirection::Next)
        .expect("next match");
    assert_eq!(found.entry_index, 0);
    assert_eq!(found.line_bytes, b"needle one");
}

#[test]
fn history_search_offsets_match_pinned_single_entry_fixture() {
    // Mirrors history-search-offset.sh's primary/fresh-replica GNU 8.3 fixture.
    let mut h = History::new();
    let line = b"echo alpha-first alpha-last";
    h.push_bytes(line.to_vec());
    assert_eq!(h.len(), 1);
    assert_eq!(line.len(), 27);

    for (direction, offset) in [
        (HistoryDirection::Previous, 17),
        (HistoryDirection::Next, 5),
    ] {
        assert!(h.set_pos(0));
        assert_eq!(h.where_history(), 0);
        let found = h.history_search_bytes(b"alpha", direction).expect("match");
        assert_eq!(found.byte_offset, offset);
        assert_eq!(found.entry_index, 0);
        assert_eq!(found.line_bytes, line);
        assert_eq!(h.where_history(), 0);
        assert_eq!(h.current_history().unwrap().line_bytes, line);
    }
}

#[test]
fn failed_nonempty_history_search_matches_pinned_single_entry_fixture() {
    // GNU 8.3 returns -1 in both directions and preserves this cursor and entry.
    let mut h = History::new();
    let line = b"echo alpha-first alpha-last";
    h.push_bytes(line.to_vec());
    assert_eq!(h.len(), 1);
    assert_eq!(line.len(), 27);

    for direction in [HistoryDirection::Previous, HistoryDirection::Next] {
        assert!(h.set_pos(0));
        assert_eq!(h.where_history(), 0);
        assert_eq!(h.history_search_bytes(b"missing", direction), None);
        assert_eq!(h.where_history(), 0);
        assert_eq!(h.current_history().unwrap().line_bytes, line);
    }
}

#[test]
fn history_search_is_case_sensitive_in_pinned_single_entry_fixture() {
    // GNU 8.3 does not match uppercase ALPHA against lowercase history text.
    let mut h = History::new();
    let line = b"echo alpha-first alpha-last";
    h.push_bytes(line.to_vec());

    for direction in [HistoryDirection::Previous, HistoryDirection::Next] {
        assert!(h.set_pos(0));
        assert_eq!(h.history_search_bytes(b"ALPHA", direction), None);
        assert_eq!(h.where_history(), 0);
        assert_eq!(h.current_history().unwrap().line_bytes, line);
    }
}

#[test]
fn history_search_offsets_match_pinned_utf8_single_entry_fixture() {
    // Mirrors history-search-offset.sh's primary/fresh-replica GNU 8.3 fixture.
    let mut h = History::new();
    let line = b"\xce\xbb alpha \xce\xbb alpha";
    h.push_bytes(line.to_vec());
    assert_eq!(h.len(), 1);
    assert_eq!(line.len(), 17);

    for (direction, offset) in [
        (HistoryDirection::Previous, 12),
        (HistoryDirection::Next, 3),
    ] {
        assert!(h.set_pos(0));
        assert_eq!(h.where_history(), 0);
        let found = h.history_search_bytes(b"alpha", direction).expect("match");
        assert_eq!(found.byte_offset, offset);
        assert_eq!(found.entry_index, 0);
        assert_eq!(found.line_bytes, line);
        assert_eq!(h.where_history(), 0);
        assert_eq!(h.current_history().unwrap().line_bytes, line);
    }
}

#[test]
fn empty_history_search_matches_pinned_single_entry_fixture() {
    // GNU 8.3 returns -1 in both directions for this positioned-entry fixture.
    let mut h = History::new();
    let line = b"echo alpha-first alpha-last";
    h.push_bytes(line.to_vec());
    assert_eq!(h.len(), 1);
    assert_eq!(line.len(), 27);

    for direction in [HistoryDirection::Previous, HistoryDirection::Next] {
        assert!(h.set_pos(0));
        assert_eq!(h.where_history(), 0);
        assert_eq!(h.history_search_bytes(b"", direction), None);
        assert_eq!(h.where_history(), 0);
        assert_eq!(h.current_history().unwrap().line_bytes, line);
    }
}

#[test]
fn history_search_nul_query_uses_full_byte_slice_in_single_entry_fixture() {
    // Rust byte-slice behavior, not the GNU C-string result in the NUL-query probe.
    let mut h = History::new();
    let line = b"echo alpha-first alpha-last";
    h.push_bytes(line.to_vec());
    assert_eq!(h.len(), 1);
    assert_eq!(line.len(), 27);

    for direction in [HistoryDirection::Previous, HistoryDirection::Next] {
        assert!(h.set_pos(0));
        assert_eq!(h.where_history(), 0);
        assert_eq!(h.history_search_bytes(b"alpha\0suffix", direction), None);
        assert_eq!(h.where_history(), 0);
        assert_eq!(h.current_history().unwrap().line_bytes, line);
    }
}

#[test]
fn history_search_includes_positioned_entry_with_directional_offsets() {
    // GNU `history_search` fixtures: the positioned entry is included in
    // both directions, forward offsets are the first occurrence, and
    // backward offsets are the last occurrence in the line.
    let mut h = History::new();
    h.push("echo alpha-first alpha-last");
    h.push("echo second");

    // End position 2, backward alpha: entry 0, last-occurrence offset 17.
    let backward = h
        .history_search_bytes(b"alpha", HistoryDirection::Previous)
        .expect("backward match");
    assert_eq!(backward.entry_index, 0);
    assert_eq!(backward.byte_offset, 17);
    assert_eq!(backward.line_bytes, b"echo alpha-first alpha-last");

    // Position 0, forward alpha: entry 0, first-occurrence offset 5.
    h.set_pos(0);
    let forward = h
        .history_search_bytes(b"alpha", HistoryDirection::Next)
        .expect("forward match");
    assert_eq!(forward.entry_index, 0);
    assert_eq!(forward.byte_offset, 5);

    // Position 1, forward second: entry 1, offset 5.
    h.set_pos(1);
    let ahead = h
        .history_search_bytes(b"second", HistoryDirection::Next)
        .expect("forward match");
    assert_eq!(ahead.entry_index, 1);
    assert_eq!(ahead.byte_offset, 5);

    // Position 0, backward alpha: entry 0, last-occurrence offset 17.
    h.set_pos(0);
    let behind = h
        .history_search_bytes(b"alpha", HistoryDirection::Previous)
        .expect("backward match");
    assert_eq!(behind.entry_index, 0);
    assert_eq!(behind.byte_offset, 17);
}

#[test]
fn history_search_traversal_matches_pinned_multi_entry_fixture() {
    // Mirrors the primary and fresh-replica GNU 8.3 fixture in
    // history-search-offset.sh: the middle entry does not match, so each
    // direction finds the nearest matching entry and moves the cursor there.
    let mut history = History::new();
    let lines: [&[u8]; 3] = [b"echo needle first", b"middle", b"echo needle last"];
    for line in lines {
        history.push_bytes(line.to_vec());
    }
    assert_eq!(history.len(), 3);

    for (direction, entry_index, line) in [
        (HistoryDirection::Previous, 0, lines[0]),
        (HistoryDirection::Next, 2, lines[2]),
    ] {
        assert!(history.set_pos(1));
        assert_eq!(history.where_history(), 1);
        let found = history
            .history_search_bytes(b"needle", direction)
            .expect("match in the requested direction");
        assert_eq!(found.entry_index, entry_index);
        assert_eq!(found.byte_offset, 5);
        assert_eq!(found.line_bytes, line);
        assert_eq!(history.where_history(), entry_index);
        assert_eq!(history.current_history().unwrap().line_bytes, line);
    }
}

#[test]
fn failed_multi_entry_history_search_matches_pinned_fixture() {
    // Mirrors the pinned GNU 8.3 failed-search rows for the same three-entry
    // fixture: both directions return no match and preserve position 1 on `middle`.
    let mut history = History::new();
    let lines: [&[u8]; 3] = [b"echo needle first", b"middle", b"echo needle last"];
    for line in lines {
        history.push_bytes(line.to_vec());
    }
    assert_eq!(history.len(), 3);
    assert_eq!(lines[1].len(), 6);

    for direction in [HistoryDirection::Previous, HistoryDirection::Next] {
        assert!(history.set_pos(1));
        assert_eq!(history.where_history(), 1);
        assert_eq!(history.history_search_bytes(b"missing", direction), None);
        assert_eq!(history.where_history(), 1);
        assert_eq!(history.current_history().unwrap().line_bytes, lines[1]);
    }
}

#[test]
fn history_search_current_match_matches_pinned_multi_entry_fixture() {
    // Mirrors the primary and fresh-replica GNU 8.3 current-match fixture in
    // history-search-offset.sh: all entries match, so both directions retain
    // the explicitly positioned middle entry and return its byte offset.
    let mut history = History::new();
    let lines: [&[u8]; 3] = [
        b"a needle before",
        b"echo needle current",
        b"longer needle after",
    ];
    for line in lines {
        history.push_bytes(line.to_vec());
    }
    assert_eq!(history.len(), 3);

    for direction in [HistoryDirection::Previous, HistoryDirection::Next] {
        assert!(history.set_pos(1));
        assert_eq!(history.where_history(), 1);
        let found = history
            .history_search_bytes(b"needle", direction)
            .expect("the positioned entry matches");
        assert_eq!(found.entry_index, 1);
        assert_eq!(found.byte_offset, 5);
        assert_eq!(found.line_bytes, lines[1]);
        assert_eq!(history.where_history(), 1);
        assert_eq!(history.current_history().unwrap().line_bytes, lines[1]);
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
fn history_search_ignore_case_folds_ascii_bytes_only() {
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

#[test]
fn history_search_pos_preserves_in_range_cursor_for_pinned_cases() {
    // Mirrors the pinned GNU 8.3 history-position-search-pos fixture.
    let mut h = History::new();
    h.push("needle first");
    h.push("middle");
    h.push("needle last");
    h.set_pos(1);

    let cases = [
        (
            "pos0_previous",
            "needle",
            HistoryDirection::Previous,
            0,
            Some(0),
        ),
        ("pos0_next", "needle", HistoryDirection::Next, 0, Some(0)),
        (
            "pos3_previous",
            "needle",
            HistoryDirection::Previous,
            3,
            Some(2),
        ),
        ("pos3_next_miss", "needle", HistoryDirection::Next, 3, None),
        (
            "pos99_previous_fallback",
            "needle",
            HistoryDirection::Previous,
            99,
            Some(0),
        ),
        (
            "pos99_next_fallback",
            "needle",
            HistoryDirection::Next,
            99,
            Some(2),
        ),
        (
            "pos99_previous_miss",
            "missing",
            HistoryDirection::Previous,
            99,
            None,
        ),
    ];
    for (name, needle, direction, pos, expected) in cases {
        assert_eq!(h.where_history(), 1, "{name}: before");
        assert_eq!(
            h.history_search_pos(needle, direction, pos)
                .map(|found| found.entry_index),
            expected,
            "{name}: result"
        );
        assert_eq!(h.where_history(), 1, "{name}: after");
    }
}

#[test]
fn history_search_pos_matches_beginning_and_end_boundaries() {
    // GNU Readline 8.3 histsearch.c starts at the requested position: position
    // zero is searchable in both directions; one-past-end searches the newest
    // entry backward and has no forward entries. history_search_pos restores
    // the caller's cursor after either result.
    let mut h = History::new();
    h.push("needle first");
    h.push("middle");
    h.push("needle last");
    h.set_pos(1);

    assert_eq!(
        h.history_search_pos("needle", HistoryDirection::Previous, 0)
            .map(|found| found.entry_index),
        Some(0)
    );
    assert_eq!(
        h.history_search_pos("needle", HistoryDirection::Next, 0)
            .map(|found| found.entry_index),
        Some(0)
    );
    assert_eq!(
        h.history_search_pos("needle", HistoryDirection::Previous, 3)
            .map(|found| found.entry_index),
        Some(2)
    );
    assert!(
        h.history_search_pos("needle", HistoryDirection::Next, 3)
            .is_none()
    );
    assert_eq!(
        h.where_history(),
        1,
        "positional search must not move the cursor"
    );
}

#[test]
fn history_search_pos_beyond_end_falls_back_to_cursor() {
    // GNU History's `history_search_pos` ignores a failed `history_set_pos`,
    // leaving the search anchored at the pre-existing cursor.
    let mut h = History::new();
    h.push("needle first");
    h.push("middle");
    h.push("needle last");
    h.set_pos(1);

    assert_eq!(
        h.history_search_pos("needle", HistoryDirection::Previous, 99)
            .map(|found| found.entry_index),
        Some(0)
    );
    assert_eq!(
        h.history_search_pos("needle", HistoryDirection::Next, 99)
            .map(|found| found.entry_index),
        Some(2)
    );
    assert!(
        h.history_search_pos("missing", HistoryDirection::Next, usize::MAX)
            .is_none()
    );
    assert_eq!(h.where_history(), 1);

    h.set_pos(3);
    assert_eq!(
        h.history_search_pos("needle", HistoryDirection::Previous, 99)
            .map(|found| found.entry_index),
        Some(2)
    );
    assert!(
        h.history_search_pos("needle", HistoryDirection::Next, 99)
            .is_none()
    );
    assert_eq!(h.where_history(), 3);
}

#[test]
fn history_search_prefix_matches_beginning_and_end_boundaries() {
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

#[test]
fn byte_prefix_and_position_searches_accept_invalid_utf8() {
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

#[test]
fn searches_history_by_prefix() {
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

#[test]
fn case_insensitive_byte_search_variants_fold_ascii_only() {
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
fn searches_history_by_substring() {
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
fn reads_writes_appends_and_truncates_history_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");

    let mut h = History::new();
    h.push("one");
    h.push("two");
    h.write_file(&path).unwrap();

    let mut loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["one", "two"]
    );

    loaded.push("three");
    loaded.append_new_to_file(&path).unwrap();
    History::truncate_file(&path, 2).unwrap();

    let truncated = History::read_file(&path).unwrap();
    assert_eq!(
        truncated
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["two", "three"]
    );

    let appended_last = dir.path().join("append-last");
    loaded.append_last_to_file(&appended_last, 2).unwrap();
    assert_eq!(fs::read_to_string(appended_last).unwrap(), "two\nthree\n");
}

#[cfg(any(unix, windows))]
fn history_append_batch(writer: usize, records: usize, timestamps: bool) -> (History, Vec<u8>) {
    let mut history = History::new();
    let mut batch = Vec::new();
    for record in 0..records {
        let mut line = format!("writer {writer} record {record} ").into_bytes();
        line.push(0xff);
        let timestamp = format!("#{}", 1700000000 + writer * records + record);
        history.push_bytes(line.clone());
        history.add_time(&timestamp);
        if timestamps {
            batch.extend_from_slice(timestamp.as_bytes());
            batch.push(b'\n');
        }
        batch.extend_from_slice(&line);
        batch.push(b'\n');
    }
    (history, batch)
}

#[cfg(any(unix, windows))]
fn assert_whole_history_batches(
    path: &std::path::Path,
    mut expected: Vec<Vec<u8>>,
    timestamps: bool,
) {
    let bytes = fs::read(path).unwrap();
    let mut remaining = bytes.as_slice();
    // Batch order is unspecified, but each batch must appear exactly once.
    for batch in 0..expected.len() {
        let index = expected
            .iter()
            .position(|expected| remaining.starts_with(expected))
            .unwrap_or_else(|| {
                panic!("missing or interleaved batch {batch} (timestamps={timestamps})")
            });
        remaining = &remaining[expected.swap_remove(index).len()..];
    }
    assert!(
        remaining.is_empty(),
        "trailing bytes (timestamps={timestamps})"
    );
}

#[cfg(any(unix, windows))]
#[test]
fn concurrent_history_appends_keep_whole_batches_intact() {
    use std::sync::Barrier;
    use std::thread;

    const WRITERS: usize = 4;
    const RECORDS: usize = 256;
    let dir = tempfile::tempdir().unwrap();
    for timestamps in [false, true] {
        let path = dir
            .path()
            .join(if timestamps { "timestamped" } else { "plain" });
        let start = Barrier::new(WRITERS);
        let expected = thread::scope(|scope| {
            let mut expected = Vec::new();
            for writer in 0..WRITERS {
                let (history, batch) = history_append_batch(writer, RECORDS, timestamps);
                expected.push(batch);
                let (start, path) = (&start, &path);
                scope.spawn(move || {
                    start.wait();
                    history
                        .append_file_with_timestamps(path, 0, timestamps)
                        .unwrap();
                });
            }
            expected
        });
        assert_whole_history_batches(&path, expected, timestamps);
    }
}

#[cfg(any(unix, windows))]
#[test]
fn concurrent_history_appends_keep_whole_batches_intact_across_processes() {
    use std::env;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    const TEST: &str = "concurrent_history_appends_keep_whole_batches_intact_across_processes";
    const CHILD_DIR: &str = "SUSHLINE_TEST_APPEND_CHILD_DIR";
    const WRITERS: usize = 4;
    const RECORDS: usize = 2048;
    const TIMEOUT: Duration = Duration::from_secs(15);

    // Reap every spawned child, including on timeout, failed spawn, or assertion failure.
    struct AppendChild(Child);
    impl Drop for AppendChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn wait_until(
        deadline: Instant,
        what: impl std::fmt::Display,
        mut ready: impl FnMut() -> bool,
    ) {
        while !ready() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    // Re-enter only this test in each subprocess; signal readiness after building the batch.
    if let Some(dir) = env::var_os(CHILD_DIR) {
        let dir = PathBuf::from(dir);
        let writer = env::var("SUSHLINE_TEST_APPEND_WRITER")
            .unwrap()
            .parse()
            .unwrap();
        let timestamps = env::var("SUSHLINE_TEST_APPEND_TIMESTAMPS").unwrap() == "1";
        let (history, _) = history_append_batch(writer, RECORDS, timestamps);
        let release = dir.join("release");
        fs::write(dir.join(format!("ready-{writer}")), []).unwrap();
        wait_until(Instant::now() + TIMEOUT, "append release", || {
            release.try_exists().unwrap()
        });
        history
            .append_file_with_timestamps(dir.join("history"), 0, timestamps)
            .unwrap();
        return;
    }

    let exe = env::current_exe().unwrap();
    for timestamps in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let mut children: Vec<_> = (0..WRITERS)
            .map(|writer| {
                AppendChild(
                    Command::new(&exe)
                        .args(["--exact", TEST, "--nocapture"])
                        .env(CHILD_DIR, path)
                        .env("SUSHLINE_TEST_APPEND_WRITER", writer.to_string())
                        .env(
                            "SUSHLINE_TEST_APPEND_TIMESTAMPS",
                            if timestamps { "1" } else { "0" },
                        )
                        .stdout(Stdio::null())
                        .spawn()
                        .unwrap(),
                )
            })
            .collect();
        let ready_deadline = Instant::now() + TIMEOUT;
        for (writer, child) in children.iter_mut().enumerate() {
            let ready = path.join(format!("ready-{writer}"));
            wait_until(
                ready_deadline,
                format_args!("writer {writer} readiness"),
                || {
                    assert!(
                        child.0.try_wait().unwrap().is_none(),
                        "writer {writer} exited before release"
                    );
                    ready.try_exists().unwrap()
                },
            );
        }
        fs::write(path.join("release"), []).unwrap();

        let exit_deadline = Instant::now() + TIMEOUT;
        for (writer, child) in children.iter_mut().enumerate() {
            wait_until(exit_deadline, format_args!("writer {writer} exit"), || {
                let Some(status) = child.0.try_wait().unwrap() else {
                    return false;
                };
                assert!(status.success(), "writer {writer} failed: {status}");
                true
            });
        }
        let expected = (0..WRITERS)
            .map(|writer| history_append_batch(writer, RECORDS, timestamps).1)
            .collect();
        assert_whole_history_batches(&path.join("history"), expected, timestamps);
    }
}

#[test]
fn truncate_file_preserves_noop_bytes_and_truncates_when_needed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let cases: &[(&[u8], usize, &[u8])] = &[
        (b"", 0, b""),
        (b"unterminated", 0, b""),
        (b"unterminated", 1, b"unterminated"),
        (b"unterminated", usize::MAX, b"unterminated"),
        (b"A\nB\nC", usize::MAX, b"A\nB\nC"),
        (b"A\n\nB\n", 10, b"A\n\nB\n"),
        (b"A\n\nB\n", 1, b"B\n"),
        (b"A\nB", 10, b"A\nB"),
        (b"A\nB", 1, b"A\nB"),
        (b"A\nB", 0, b""),
        (b"A\nB\nC", 1, b"B\nC"),
        (b"A\nB\nC", 2, b"A\nB\nC"),
    ];

    for &(input, max_len, expected) in cases {
        fs::write(&path, input).unwrap();
        History::truncate_file(&path, max_len).unwrap();
        let output = fs::read(&path).unwrap();
        assert_eq!(
            output.as_slice(),
            expected,
            "fixture {input:?}, max_len {max_len}"
        );
    }
}

#[test]
fn truncate_file_streams_across_buffers_with_exact_suffixes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let mut inputs = vec![vec![b'\n'; 20_000], vec![0xff; 40_000]];
    // Put LF and CRLF boundaries on either side of the 64 KiB scan buffer,
    // including a CRLF split across buffers; retain a long non-text tail too.
    for prefix_len in (64 * 1024 - 2)..=(64 * 1024 + 2) {
        let mut input = vec![b'x'; prefix_len];
        input.extend_from_slice(b"\r\n#1700000000\r\n\ncommand\r\n");
        input.extend(vec![0xff; 40_000]);
        input.extend_from_slice(b"\0unterminated\r");
        inputs.push(input);
    }
    for input in inputs {
        let lf_count = input.iter().filter(|&&byte| byte == b'\n').count();
        for limit in [0, 1, 2, 3, lf_count, lf_count + 1, usize::MAX] {
            // The original in-memory definition is the oracle, independent
            // of scan buffer sizes or the length of the unterminated tail.
            let start = if limit == 0 {
                input.len()
            } else if lf_count <= limit {
                0
            } else {
                input
                    .iter()
                    .enumerate()
                    .filter(|&(_, byte)| *byte == b'\n')
                    .nth(lf_count - limit - 1)
                    .unwrap()
                    .0
                    + 1
            };
            fs::write(&path, &input).unwrap();
            History::truncate_file(&path, limit).unwrap();
            assert_eq!(fs::read(&path).unwrap(), input[start..], "limit {limit}");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }
}

#[test]
fn truncate_file_scans_back_across_multiple_buffers_with_unterminated_tail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let scan_buffer = 64 * 1024;
    let prefix = b"discarded\n";
    let tail = b"unterminated";
    let retained_len = 2 * scan_buffer;
    let retained_line_len = retained_len - tail.len() - 1;
    let mut input = Vec::with_capacity(prefix.len() + retained_len);
    input.extend_from_slice(prefix);
    input.extend(vec![b'r'; retained_line_len]);
    input.push(b'\n');
    input.extend_from_slice(tail);

    assert_eq!(input.len(), prefix.len() + retained_len);
    // The discarded LF is one byte before the suffix start; the retained
    // suffix spans two reverse-read chunks and ends in an unfinished tail.
    assert_eq!(input.len() - 2 * scan_buffer, prefix.len());
    fs::write(&path, &input).unwrap();
    History::truncate_file(&path, 1).unwrap();
    assert_eq!(fs::read(&path).unwrap(), &input[prefix.len()..]);
}

#[test]
fn truncate_crlf_history_preserves_measured_gnu_bytes() {
    // Truncation is raw-byte based, unlike CRLF-normalizing history imports.
    let cases: &[(&[u8], &[&[u8]])] = &[
        (
            b"A0\r\nA1\r\nB0\r\n",
            &[b"", b"B0\r\n", b"A1\r\nB0\r\n", b"A0\r\nA1\r\nB0\r\n"],
        ),
        (
            b"#1700000000\r\nA0\r\nA1\r\n#1700000001\r\nB0\r\nB1\r\n",
            &[
                b"",
                b"B1\r\n",
                b"B0\r\nB1\r\n",
                b"#1700000001\r\nB0\r\nB1\r\n",
                b"A1\r\n#1700000001\r\nB0\r\nB1\r\n",
                b"A0\r\nA1\r\n#1700000001\r\nB0\r\nB1\r\n",
                b"#1700000000\r\nA0\r\nA1\r\n#1700000001\r\nB0\r\nB1\r\n",
            ],
        ),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    for &(input, expected_by_limit) in cases {
        for (limit, &expected) in expected_by_limit.iter().enumerate() {
            fs::write(&path, input).unwrap();
            History::truncate_file(&path, limit).unwrap();
            assert_eq!(
                fs::read(&path).unwrap(),
                expected,
                "fixture {input:?}, limit {limit}"
            );
        }
    }
}

#[test]
fn appends_to_unterminated_history_file_tails() {
    // GNU History 8.3 append_history counts the last N entries; these APIs
    // select the same suffix by its starting index.
    type Fixture = (&'static [u8], bool, [&'static [u8]; 3]);
    let fixtures: &[Fixture] = &[
        (
            b"old-tail",
            false,
            [b"old-tail", b"old-tailnew2\n", b"old-tailnew1\nnew2\n"],
        ),
        (
            b"#1700000000\nold-tail",
            true,
            [
                b"#1700000000\nold-tail",
                b"#1700000000\nold-tail#1700000002\nnew2\n",
                b"#1700000000\nold-tail#1700000001\nnew1\n#1700000002\nnew2\n",
            ],
        ),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let mut history = History::new();
    history.push("new1");
    history.add_time("#1700000001");
    history.push("new2");
    history.add_time("#1700000002");
    for &(source, timestamps, expected) in fixtures {
        for (count, bytes) in expected.iter().enumerate() {
            fs::write(&path, source).unwrap();
            if timestamps {
                history
                    .append_file_with_timestamps(&path, 2 - count, true)
                    .unwrap();
            } else {
                history.append_file(&path, 2 - count).unwrap();
            }
            assert_eq!(
                fs::read(&path).unwrap(),
                *bytes,
                "timestamps={timestamps} count={count}"
            );
        }
    }
}

#[test]
fn oversized_append_history_count_matches_pinned_fixture() {
    // GNU History 8.3 append_history(3) selects both available entries and
    // does not separate the first appended line from this unterminated tail.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"old-tail").unwrap();

    let mut history = History::new();
    history.push("new1");
    history.push("new2");
    history.append_last_to_file(&path, 3).unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"old-tailnew1\nnew2\n");
}

#[test]
fn failed_full_write_cleans_up_sibling_tmp() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::create_dir(&path).unwrap();

    let mut h = History::new();
    h.push("one");
    assert!(h.write_file(&path).is_err());
    assert!(
        !dir.path().join("history.tmp").exists(),
        "failed write must not leak sibling tmp"
    );
    assert!(
        fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .all(|entry| {
                !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("history.tmp.")
            }),
        "failed write must not leak unique sibling tmp"
    );
}

#[test]
fn append_file_missing_path_policy_with_or_without_entries() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::new();
    history.push("alpha");
    assert!(HistoryAppendOptions::default().create_missing);
    let options = HistoryAppendOptions {
        create_missing: false,
        sync_data: false,
    };
    for (from, expected) in [(0, &b"alpha\n"[..]), (1, &b""[..])] {
        let path = dir.path().join(format!("history-{from}"));
        // These selections correspond to GNU's pinned count-1/count-0 cases.
        let error = history
            .append_file_with_options(&path, from, options)
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(!path.exists());
        let error = history
            .append_file_with_timestamps_and_options(&path, from, true, options)
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(!path.exists());
        let error = history
            .append_last_to_file_with_options(&path, 1 - from, options)
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(!path.exists());

        history.append_file(&path, from).unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected);
        history
            .append_file_with_options(&path, from, options)
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected.repeat(2));
    }
}

#[test]
fn append_file_sync_data_option_defaults_off_and_writes_through() {
    assert!(!HistoryAppendOptions::default().sync_data);
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::new();
    history.push("alpha");
    history.push("beta");
    let default_path = dir.path().join("default");
    history.append_file(&default_path, 0).unwrap();
    assert_eq!(fs::read(&default_path).unwrap(), b"alpha\nbeta\n");
    let synced_path = dir.path().join("synced");
    let options = HistoryAppendOptions {
        create_missing: true,
        sync_data: true,
    };
    history
        .append_file_with_options(&synced_path, 0, options)
        .unwrap();
    assert_eq!(fs::read(&synced_path).unwrap(), b"alpha\nbeta\n");
    history
        .append_file_with_timestamps_and_options(&synced_path, 1, false, options)
        .unwrap();
    assert_eq!(fs::read(&synced_path).unwrap(), b"alpha\nbeta\nbeta\n");
}

#[test]
fn append_new_missing_path_failure_preserves_boundary_and_timestamp_selection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let options = HistoryAppendOptions {
        create_missing: false,
        sync_data: false,
    };
    let mut history = History::new();
    history.push("alpha");
    history.add_time("#123");
    for write_timestamps in [false, true] {
        let error = history
            .append_new_to_file_with_timestamps_and_options(&path, write_timestamps, options)
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(!path.exists());
    }
    let error = history
        .append_new_to_file_with_options(&path, options)
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert!(!path.exists());
    fs::write(&path, b"old\n").unwrap();
    history
        .append_new_to_file_with_timestamps_and_options(&path, true, options)
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"old\n#123\nalpha\n");
    history
        .append_new_to_file_with_options(&path, options)
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"old\n#123\nalpha\n");
    history.push("beta");
    history
        .append_new_to_file_with_options(&path, options)
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"old\n#123\nalpha\nbeta\n");
}

#[test]
#[cfg(unix)]
fn append_file_options_preserve_existing_wider_file_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::new();
    history.push("new");
    for (name, options) in [
        ("default", HistoryAppendOptions::default()),
        (
            "existing-only",
            HistoryAppendOptions {
                create_missing: false,
                sync_data: false,
            },
        ),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, b"old\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        history.append_file_with_options(&path, 0, options).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"old\nnew\n");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o644
        );
    }
}

#[test]
#[cfg(unix)]
fn append_file_follows_relative_symlink_to_existing_target() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("history-target");
    let link = dir.path().join("history-link");
    fs::write(&target, b"old\n").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
    symlink("history-target", &link).unwrap();

    let mut history = History::new();
    history.push("new");
    history.append_file(&link, 0).unwrap();

    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read_link(&link).unwrap(),
        std::path::Path::new("history-target")
    );
    assert_eq!(fs::read(&target).unwrap(), b"old\nnew\n");
    assert_eq!(fs::read(&link).unwrap(), b"old\nnew\n");
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o644
    );
}

#[test]
#[cfg(unix)]
fn full_write_creates_restrictive_file_mode_for_missing_path() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let mut h = History::new();
    h.push("two");
    h.write_file(&path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "two\n");
    let append_only = dir.path().join("append-only");
    let mut a = History::new();
    a.push("appended secret");
    a.append_file(&append_only, 0).unwrap();
    assert_eq!(
        fs::metadata(&append_only).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(
        fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .all(|entry| {
                !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("history.tmp.")
            }),
        "successful write must not leak sibling tmp"
    );
}

#[test]
#[cfg(unix)]
fn full_write_preserves_restrictive_file_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let mut h = History::new();
    h.push("one");
    h.write_file(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let mut rewritten = History::new();
    rewritten.push("two");
    rewritten.write_file(&path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "two\n");
    History::truncate_file(&path, 1).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
#[cfg(unix)]
fn full_write_resets_wider_existing_file_mode_to_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "one\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let mut h = History::new();
    h.push("two");
    h.write_file(&path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600,
        "full write resets wider pre-existing mode to owner-only 0600 (pinned GNU 8.3 fixture)"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "two\n");
}

#[test]
#[cfg(unix)]
fn truncate_file_preserves_mode_for_noop_and_sets_owner_only_for_rewrite() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    for (limit, expected, expected_mode) in [(2, &b"A\nB\n"[..], 0o644), (1, &b"B\n"[..], 0o600)] {
        fs::write(&path, b"A\nB\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        History::truncate_file(&path, limit).unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            expected_mode
        );
    }
}

#[test]
fn load_file_limits_entries_and_append_new_tracks_loaded_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");

    let mut initial = History::new();
    initial.push("one");
    initial.push("two");
    initial.push("three");
    initial.write_file(&path).unwrap();

    let mut loaded = History::new();
    loaded.load_file(&path, Some(2)).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["two", "three"]
    );

    loaded.push("four");
    loaded.append_new_to_file(&path).unwrap();
    let appended = History::read_file(&path).unwrap();
    assert_eq!(
        appended
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["one", "two", "three", "four"]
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
fn history_files_write_readline_compatible_raw_multiline_entries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let mut h = History::new();
    h.push("printf 'one\ntwo'");
    h.write_file(&path).unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"printf 'one\ntwo'\n");
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        vec!["printf 'one", "two'"]
    );
}

#[test]
fn history_files_join_timestamp_delimited_multiline_and_preserve_blanks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(
        &path,
        "#1700000000\nline one\n\nline two\n#1700000001\nnext\n",
    )
    .unwrap();

    // The exact Readline 8.3-p6 fixture in
    // `.github/scripts/history-multiline-blank.sh` uses these same bytes.
    // This assertion covers the Sushline side of that joined-entry comparison.
    // Explicit PerLine is one entry per physical line: the first line
    // after a timestamp record carries the timestamp, the lines after it
    // carry none, and a blank line carries no entry. The default read now
    // joins this timestamped fixture same-read (GNU s2).
    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#1700000000" as &[u8]), "line one".to_string()),
            (None, "line two".to_string()),
            (Some(b"#1700000001" as &[u8]), "next".to_string()),
        ]
    );

    // The joined grouping makes the physical lines of a timestamp block one
    // entry and keeps the blank line inside it.
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (
                Some(b"#1700000000" as &[u8]),
                "line one\n\nline two".to_string()
            ),
            (Some(b"#1700000001" as &[u8]), "next".to_string()),
        ]
    );

    // Round-trip preserves the delimited byte layout.
    let reread = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(reread.entries().len(), 2);
    assert_eq!(reread.entries()[0].line_bytes, b"line one\n\nline two");

    // Default per-line grouping drops blanks in plain files.
    fs::write(&path, "line one\n\nline two\nnext\n").unwrap();
    let plain = History::read_file(&path).unwrap();
    assert_eq!(
        plain
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec![
            "line one".to_string(),
            "line two".to_string(),
            "next".to_string()
        ]
    );
    // Joined grouping preserves the selected plain physical lines.
    let plain_joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        plain_joined
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["line one\n\nline two\nnext".to_string()]
    );
}

#[test]
fn history_files_group_physical_lines_by_multiline_policy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "#123\none\ntwo\n#456\nthree\nfour\n").unwrap();

    // Explicit PerLine keeps one entry per physical line, GNU's default
    // `history_multiline_entries` mode: the first line of a timestamp block
    // carries the timestamp, the lines after it carry none. The default
    // `read_file` now joins this timestamped fixture same-read (GNU s2), so
    // PerLine coverage uses the explicit policy here.
    let per_line = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(
        per_line
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#123" as &[u8]), "one".to_string()),
            (None, "two".to_string()),
            (Some(b"#456" as &[u8]), "three".to_string()),
            (None, "four".to_string()),
        ]
    );

    // The joined grouping is GNU's `history_multiline_entries` mode 1: one
    // entry per timestamp block.
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#123" as &[u8]), "one\ntwo".to_string()),
            (Some(b"#456" as &[u8]), "three\nfour".to_string()),
        ]
    );
}

#[test]
fn joined_file_import_stifles_timestamped_blocks_like_pinned_gnu() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n").unwrap();

    let mut history = History::new();
    history.stifle(1);
    history
        .load_file_with_multiline(&path, None, HistoryMultiline::Joined)
        .unwrap();

    assert!(history.is_stifled());
    assert_eq!(history.max_entries(), Some(1));
    assert_eq!(history.entries().len(), 1);
    assert_eq!(history.entries()[0].line_bytes, b"B0\nB1");
}

#[test]
fn history_multiline_joined_joins_plain_range_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "C0\nC1\nC2\nC3\n").unwrap();

    let joined =
        History::read_file_range_with_multiline(&path, 0, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["C0\nC1\nC2".to_string()]
    );
}

#[test]
fn timestamped_load_changes_only_subsequent_default_grouping() {
    // Pinned GNU s2 with wt=1: a fresh default load of a leading-stamped file
    // flips 0->1 and joins same-read; the second load with the flag set joins
    // across the whole file. wt=0 stays PerLine (pinned s3).
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"#123\none\ntwo\n#456\nthree\n").unwrap();
    let mut history = History::new();
    history.set_write_timestamps(true);
    assert_eq!(history.multiline_entries(), 0);
    history.load_file(&path, None).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history.entries()[0].line_bytes, b"one\ntwo");
    assert_eq!(history.entries()[1].line_bytes, b"three");
    assert_eq!(history.multiline_entries(), 1);
    history.write_file(&path).unwrap();
    assert_eq!(history.multiline_entries(), 1);
    history.clear();
    assert_eq!(history.multiline_entries(), 1);
    history.load_file(&path, None).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history.entries()[0].line_bytes, b"one\ntwo\nthree");
    assert_eq!(history.multiline_entries(), 1);
}

#[test]
fn default_loads_detect_timestamped_format_and_continue_joined_plain_loads() {
    // Pinned GNU s2/s2b: a fresh default load of the timestamped fixture
    // joins same-read (2 entries), and a following default plain load with
    // the flag set appends to the resident last entry instead of adding one.
    let dir = tempfile::tempdir().unwrap();
    let stamped = dir.path().join("stamped");
    let plain = dir.path().join("plain");
    fs::write(
        &stamped,
        b"#1700000000\ncmd1\n#1700000001\ncmd2 line1\ncmd2 line2\n",
    )
    .unwrap();
    fs::write(&plain, b"a\nb\n").unwrap();

    // (a) Fresh default load of the stamped fixture with wt=1 joins.
    let mut history = History::new();
    history.set_write_timestamps(true);
    assert_eq!(history.multiline_entries(), 0);
    history.load_file(&stamped, None).unwrap();
    assert_eq!(history.multiline_entries(), 1);
    assert_eq!(history.len(), 2);
    assert_eq!(history.entries()[0].line_bytes, b"cmd1");
    assert_eq!(
        history.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    assert_eq!(history.entries()[1].line_bytes, b"cmd2 line1\ncmd2 line2");
    assert_eq!(
        history.entries()[1].timestamp.as_deref(),
        Some(b"#1700000001" as &[u8])
    );

    // (b) A default plain load with Joined grouping continues the last entry.
    history.load_file(&plain, None).unwrap();
    assert_eq!(history.multiline_entries(), 1);
    assert_eq!(history.len(), 2);
    assert_eq!(history.entries()[0].line_bytes, b"cmd1");
    assert_eq!(
        history.entries()[1].line_bytes,
        b"cmd2 line1\ncmd2 line2\na\nb"
    );
    assert_eq!(
        history.entries()[1].timestamp.as_deref(),
        Some(b"#1700000001" as &[u8])
    );

    // (c) Explicit PerLine with wt=0 never flips: stamped lines stay
    // separate and the flag stays 0, so a following default plain load stays
    // PerLine.
    let mut per_line = History::new();
    per_line
        .load_file_with_options(
            &stamped,
            None,
            HistoryReadOptions {
                multiline: HistoryMultiline::PerLine,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(per_line.multiline_entries(), 0);
    assert_eq!(per_line.len(), 3);
    assert_eq!(per_line.entries()[0].line_bytes, b"cmd1");
    assert_eq!(per_line.entries()[1].line_bytes, b"cmd2 line1");
    assert_eq!(per_line.entries()[2].line_bytes, b"cmd2 line2");
    per_line.load_file(&plain, None).unwrap();
    assert_eq!(per_line.multiline_entries(), 0);
    assert_eq!(per_line.len(), 5);
    assert_eq!(per_line.entries()[3].line_bytes, b"a");
    assert_eq!(per_line.entries()[4].line_bytes, b"b");

    // (c2) Explicit Joined stamped load with wt=1 flips the flag and joins.
    let mut joined_stamped = History::new();
    joined_stamped
        .load_file_with_options(
            &stamped,
            None,
            HistoryReadOptions {
                multiline: HistoryMultiline::Joined,
                write_timestamps: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(joined_stamped.multiline_entries(), 1);
    assert_eq!(joined_stamped.len(), 2);
    assert_eq!(joined_stamped.entries()[0].line_bytes, b"cmd1");
    assert_eq!(
        joined_stamped.entries()[1].line_bytes,
        b"cmd2 line1\ncmd2 line2"
    );

    // (d) Joined load of a plain file into an empty history stays one entry.
    let mut joined_empty = History::new();
    joined_empty
        .load_file_with_multiline(&plain, None, HistoryMultiline::Joined)
        .unwrap();
    assert_eq!(joined_empty.len(), 1);
    assert_eq!(joined_empty.entries()[0].line_bytes, b"a\nb");
    assert_eq!(joined_empty.entries()[0].timestamp, None);
}

#[test]
fn explicit_per_line_skips_flip_while_joined_flips() {
    // Leading-only transition: stamped-only and leading-stamped files flip
    // when wt=1, late markers never flip, and wt=0 never flips.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"#123\n").unwrap();
    // Stamped-only flips via an explicit wt=1 range read (peek at file line 1).
    let mut history = History::read_file_range_with_options(
        &path,
        0,
        None,
        HistoryReadOptions {
            write_timestamps: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(history.is_empty());
    assert_eq!(history.multiline_entries(), 1);
    fs::write(&path, b"#123\none\ntwo\n").unwrap();
    // Explicit PerLine with wt=0 never flips.
    history
        .load_file_with_options(
            &path,
            Some(2),
            HistoryReadOptions {
                multiline: HistoryMultiline::PerLine,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history.multiline_entries(), 1);
    // Default stamped load with stored wt=1 flips and joins same-read.
    history.set_write_timestamps(true);
    history.load_file(&path, Some(1)).unwrap();
    assert_eq!(history.entries()[0].line_bytes, b"one\ntwo");
    assert_eq!(history.multiline_entries(), 2);
    // Explicit Joined stamped load with wt=1 flips from a fresh history.
    let mut joined = History::new();
    joined
        .load_file_with_options(
            &path,
            None,
            HistoryReadOptions {
                multiline: HistoryMultiline::Joined,
                write_timestamps: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(joined.multiline_entries(), 1);
    assert_eq!(joined.entries().len(), 1);
    assert_eq!(joined.entries()[0].line_bytes, b"one\ntwo");
}

#[test]
fn leading_transition_probe_matrix_auditor() {
    // (a) Explicit `!` wt-on Joined read of a late-stamped file stays joined
    // without flipping: the late `!123` record never triggers the transition.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"x\nz\n!123\ny\nw\n").unwrap();
    let late = History::read_file_with_options(
        &path,
        HistoryReadOptions {
            multiline: HistoryMultiline::Joined,
            timestamp_marker: Some(b'!'),
            write_timestamps: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(late.multiline_entries(), 0);
    assert_eq!(late.len(), 2);
    assert_eq!(late.entries()[0].line_bytes, b"x\nz");
    assert_eq!(late.entries()[1].line_bytes, b"y\nw");
    assert_eq!(
        late.entries()[1].timestamp.as_deref(),
        Some(b"!123" as &[u8])
    );

    // (b) Default with stored wt=1 and ml=-1 on a leading-stamped file flips
    // to 0 and splits per physical line (ml_after == 0 => PerLine).
    fs::write(&path, b"#123\nx\ny\n").unwrap();
    let mut negative = History::new();
    negative.set_write_timestamps(true);
    negative.set_multiline_entries(-1);
    negative.load_file(&path, None).unwrap();
    assert_eq!(negative.multiline_entries(), 0);
    assert_eq!(negative.len(), 2);
    assert_eq!(negative.entries()[0].line_bytes, b"x");
    assert_eq!(
        negative.entries()[0].timestamp.as_deref(),
        Some(b"#123" as &[u8])
    );
    assert_eq!(negative.entries()[1].line_bytes, b"y");

    // (c) Default with stored wt=0 and ml=1 on a leading-stamped file stays
    // joined without flipping.
    let mut resident = History::new();
    resident.set_multiline_entries(1);
    resident.load_file(&path, None).unwrap();
    assert_eq!(resident.multiline_entries(), 1);
    assert_eq!(resident.len(), 1);
    assert_eq!(resident.entries()[0].line_bytes, b"x\ny");
    assert_eq!(
        resident.entries()[0].timestamp.as_deref(),
        Some(b"#123" as &[u8])
    );
}

#[test]
fn leading_transition_forces_flip_without_forcing_grouping() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"#123\nx\ny\n").unwrap();

    // Explicit PerLine with wt=1 on a leading-stamped file flips yet splits.
    let per_line = History::read_file_with_options(
        &path,
        HistoryReadOptions {
            multiline: HistoryMultiline::PerLine,
            write_timestamps: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(per_line.multiline_entries(), 1);
    assert_eq!(per_line.len(), 2);
    assert_eq!(per_line.entries()[0].line_bytes, b"x");
    assert_eq!(per_line.entries()[1].line_bytes, b"y");

    // Range-from>0 still peeks at file line 1: the suffix starting past the
    // marker flips a default wt=1 load and joins that same read.
    let mut ranged = History::new();
    ranged.set_write_timestamps(true);
    ranged.load_file_range(&path, 1, Some(9), None).unwrap();
    assert_eq!(ranged.multiline_entries(), 1);
    assert_eq!(ranged.len(), 1);
    assert_eq!(ranged.entries()[0].line_bytes, b"y");

    // Stamped-only flips with no entries imported.
    fs::write(&path, b"#123\n").unwrap();
    let mut stamped_only = History::new();
    stamped_only.set_write_timestamps(true);
    stamped_only.load_file(&path, None).unwrap();
    assert!(stamped_only.is_empty());
    assert_eq!(stamped_only.multiline_entries(), 1);

    // wt=0 explicit Joined never flips, even on a leading-stamped file.
    fs::write(&path, b"#123\nx\ny\n").unwrap();
    let wt0 = History::read_file_with_options(
        &path,
        HistoryReadOptions {
            multiline: HistoryMultiline::Joined,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(wt0.multiline_entries(), 0);
    assert_eq!(wt0.len(), 1);
    assert_eq!(wt0.entries()[0].line_bytes, b"x\ny");

    // Recognizer: leading `#` does not count for `Some(b'!')` (pinned s8b),
    // while leading `!` counts only for `!`.
    fs::write(&path, b"#123\nx\ny\n").unwrap();
    let hash_under_bang = History::read_file_with_options(
        &path,
        HistoryReadOptions {
            timestamp_marker: Some(b'!'),
            write_timestamps: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(hash_under_bang.multiline_entries(), 0);
    fs::write(&path, b"!123\nx\ny\n").unwrap();
    let bang_under_bang = History::read_file_with_options(
        &path,
        HistoryReadOptions {
            timestamp_marker: Some(b'!'),
            write_timestamps: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(bang_under_bang.multiline_entries(), 1);

    // Leading `#` counts even with stored comment 0; generated stamps stay
    // stored-only there (no generated trailing stamp).
    fs::write(&path, b"#123\nx\ny\n").unwrap();
    let mut zero = History::new();
    zero.set_comment_char(0);
    zero.set_write_timestamps(true);
    zero.set_multiline_entries(-1);
    zero.load_file(&path, None).unwrap();
    assert_eq!(zero.multiline_entries(), 0);
    assert_eq!(zero.len(), 2);
    assert_eq!(zero.entries()[1].timestamp, None);
}

#[test]
fn multiline_setting_controls_plain_loads_without_detecting_late_hashes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"one\n#123\ntwo\n").unwrap();
    let mut history = History::read_file(&path).unwrap();
    assert_eq!(history.multiline_entries(), 0);
    history.clear();
    history.set_multiline_entries(1);
    history.load_file_range(&path, 0, None, None).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history.entries()[0].line_bytes, b"one\n#123\ntwo");
    assert_eq!(history.multiline_entries(), 1);
    history.clear();
    history.set_multiline_entries(0);
    history.load_file(&path, None).unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history.multiline_entries(), 0);
}

#[test]
fn load_file_variants_take_the_multiline_policy() {
    // Default loads with wt=1 join leading-stamped files same-read (GNU s2);
    // wt=0 stays PerLine (GNU s3).
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "#123\none\ntwo\n").unwrap();

    let mut loaded = History::new();
    loaded.set_write_timestamps(true);
    loaded.load_file(&path, None).unwrap();
    assert_eq!(loaded.entries().len(), 1);
    assert_eq!(loaded.entries()[0].line_bytes, b"one\ntwo");
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#123" as &[u8])
    );

    let mut joined = History::new();
    joined
        .load_file_with_multiline(&path, None, HistoryMultiline::Joined)
        .unwrap();
    assert_eq!(joined.entries().len(), 1);
    assert_eq!(joined.entries()[0].line_bytes, b"one\ntwo");

    let mut ranged = History::new();
    ranged
        .load_file_range_with_multiline(&path, 1, Some(2), None, HistoryMultiline::Joined)
        .unwrap();
    assert_eq!(ranged.entries().len(), 1);
    assert_eq!(ranged.entries()[0].line_bytes, b"two");
}

#[test]
fn joined_timestamped_import_with_one_entry_cap_keeps_last_group() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n").unwrap();

    // Pinned GNU History 8.3 primary/replica retain this exact second group.
    let mut loaded = History::new();
    loaded
        .load_file_with_multiline(&path, Some(1), HistoryMultiline::Joined)
        .unwrap();
    assert_eq!(loaded.entries().len(), 1);
    assert_eq!(loaded.entries()[0].line_bytes, b"B0\nB1");
}

#[test]
fn plain_joined_full_file_import_matches_pinned_eof_fixtures() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");

    // Pinned GNU History 8.3 primary/replica agree on both exact EOF fixtures.
    for (input, expected) in [
        (b"A\nB\nunterminated".as_slice(), b"A\nB".as_slice()),
        (
            b"A\nB\nunterminated\n".as_slice(),
            b"A\nB\nunterminated".as_slice(),
        ),
    ] {
        fs::write(&path, input).unwrap();
        let loaded = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
        assert_eq!(loaded.entries().len(), 1);
        assert_eq!(loaded.entries()[0].line_bytes, expected);
    }
}

#[test]
fn plain_joined_loads_selected_physical_lines_and_handles_empty_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"\nA\n\nB\n\nunterminated").unwrap();

    let mut loaded = History::new();
    loaded
        .load_file_with_multiline(&path, None, HistoryMultiline::Joined)
        .unwrap();
    assert_eq!(loaded.entries().len(), 1);
    assert_eq!(loaded.entries()[0].line_bytes, b"\nA\n\nB\n");
    assert_eq!(loaded.entries()[0].timestamp, None);

    let mut ranged = History::new();
    ranged
        .load_file_range_with_multiline(&path, 2, Some(5), None, HistoryMultiline::Joined)
        .unwrap();
    assert_eq!(ranged.entries().len(), 1);
    assert_eq!(ranged.entries()[0].line_bytes, b"\nB\n");
    assert!(
        History::read_file_range_with_multiline(&path, 5, None, HistoryMultiline::Joined)
            .unwrap()
            .entries()
            .is_empty()
    );
    fs::write(&path, b"").unwrap();
    assert!(
        History::read_file_with_multiline(&path, HistoryMultiline::Joined)
            .unwrap()
            .entries()
            .is_empty()
    );
}

#[test]
fn history_files_preserve_non_utf8_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let mut h = History::new();
    h.push_bytes(vec![b'a', 0xff, b'\n', b'b']);
    h.write_file(&path).unwrap();

    let loaded = History::read_file(&path).unwrap();
    assert_eq!(loaded.entries()[0].line_bytes, vec![b'a', 0xff]);
    assert_eq!(
        fs::read(&path).unwrap(),
        vec![b'a', 0xff, b'\n', b'b', b'\n']
    );
}

fn current_unix_seconds_for_marker_tests() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn assert_generated_marker_timestamp(
    timestamp: Option<&[u8]>,
    marker: u8,
    before: u64,
    after: u64,
) {
    let bytes = timestamp.expect("unmarked command must carry a generated timestamp");
    assert_eq!(
        bytes.first().copied(),
        Some(marker),
        "generated record must start with the selected marker"
    );
    let digits = &bytes[1..];
    assert!(
        !digits.is_empty() && digits.iter().all(|byte| byte.is_ascii_digit()),
        "generated record must be marker plus decimal seconds"
    );
    let text = std::str::from_utf8(digits).expect("generated seconds must be ASCII");
    let seconds: u64 = text.parse().expect("generated seconds must parse");
    assert!(
        seconds >= before && seconds <= after,
        "generated seconds {seconds} must lie within [{before}, {after}]"
    );
}

#[test]
fn custom_timestamp_marker_recognizes_records_after_a_plain_first_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let custom = HistoryReadOptions {
        timestamp_marker: Some(b'!'),
        ..Default::default()
    };
    fs::write(&path, b"plain-first\n!1700000000\nbang-later\n").unwrap();

    // The guarded GNU 8.3-p6 `!` fixture for this exact file reports a dynamic
    // timestamp for the unmarked command; the explicit record is preserved.
    let before = current_unix_seconds_for_marker_tests();
    let full = History::read_file_with_options(&path, custom).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    // Explicit PerLine (`custom` keeps the default grouping) never flips,
    // even when it detects timestamp records.
    assert_eq!(full.multiline_entries(), 0);
    assert_eq!(full.entries().len(), 2);
    assert_eq!(full.entries()[0].line_bytes, b"plain-first");
    assert_generated_marker_timestamp(full.entries()[0].timestamp.as_deref(), b'!', before, after);
    assert_eq!(full.entries()[1].line_bytes, b"bang-later");
    assert_eq!(
        full.entries()[1].timestamp.as_deref(),
        Some(b"!1700000000" as &[u8])
    );

    let before = current_unix_seconds_for_marker_tests();
    let range_all = History::read_file_range_with_options(&path, 0, None, custom).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(range_all.entries().len(), 2);
    assert_eq!(range_all.entries()[0].line_bytes, b"plain-first");
    assert_generated_marker_timestamp(
        range_all.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );
    assert_eq!(
        range_all.entries()[1].timestamp.as_deref(),
        Some(b"!1700000000" as &[u8])
    );
    let before = current_unix_seconds_for_marker_tests();
    let range_first = History::read_file_range_with_options(&path, 0, Some(1), custom).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(range_first.entries().len(), 1);
    assert_eq!(range_first.entries()[0].line_bytes, b"plain-first");
    assert_generated_marker_timestamp(
        range_first.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );
    let range = History::read_file_range_with_options(&path, 1, None, custom).unwrap();
    assert_eq!(range.entries().len(), 1);
    assert_eq!(range.entries()[0].line_bytes, b"bang-later");
    assert_eq!(
        range.entries()[0].timestamp.as_deref(),
        Some(b"!1700000000" as &[u8])
    );
    let before = current_unix_seconds_for_marker_tests();
    let mut capped = History::new();
    capped
        .load_file_with_options(&path, Some(2), custom)
        .unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(capped.entries().len(), 2);
    assert_generated_marker_timestamp(
        capped.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );
    assert_eq!(
        capped.entries()[1].timestamp.as_deref(),
        Some(b"!1700000000" as &[u8])
    );
    let mut capped_last = History::new();
    capped_last
        .load_file_with_options(&path, Some(1), custom)
        .unwrap();
    assert_eq!(capped_last.entries(), &full.entries()[1..]);
    let mut capped_range = History::new();
    capped_range
        .load_file_range_with_options(&path, 1, None, Some(1), custom)
        .unwrap();
    assert_eq!(capped_range.entries(), &full.entries()[1..]);

    let joined = HistoryReadOptions {
        multiline: HistoryMultiline::Joined,
        ..custom
    };
    let before = current_unix_seconds_for_marker_tests();
    let joined_full = History::read_file_with_options(&path, joined).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(joined_full.entries().len(), 2);
    assert_eq!(joined_full.entries()[0].line_bytes, b"plain-first");
    assert_generated_marker_timestamp(
        joined_full.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );
    assert_eq!(joined_full.entries()[1].line_bytes, b"bang-later");
    assert_eq!(
        joined_full.entries()[1].timestamp.as_deref(),
        Some(b"!1700000000" as &[u8])
    );

    fs::write(&path, b"plain-first\n#1700000000\nhash-later\n").unwrap();
    let default = History::read_file_with_options(&path, HistoryReadOptions::default()).unwrap();
    assert_eq!(default.entries().len(), 3);
    assert_eq!(default.entries()[0].line_bytes, b"plain-first");
    assert_eq!(default.entries()[1].line_bytes, b"#1700000000");
    assert_eq!(default.entries()[2].line_bytes, b"hash-later");
    assert!(
        default
            .entries()
            .iter()
            .all(|entry| entry.timestamp.is_none())
    );
}

#[test]
fn custom_marker_timestamp_records_survive_enabled_writes() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("history");
    let output = dir.path().join("written");
    let options = HistoryReadOptions {
        timestamp_marker: Some(b'!'),
        ..Default::default()
    };
    fs::write(&input, b"plain-first\n!1700000000\nbang-later\n").unwrap();

    let before = current_unix_seconds_for_marker_tests();
    let history = History::read_file_with_options(&input, options).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(history.entries().len(), 2);
    assert_eq!(history.entries()[0].line_bytes, b"plain-first");
    assert_generated_marker_timestamp(
        history.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );
    assert_eq!(history.entries()[1].line_bytes, b"bang-later");
    assert_eq!(
        history.entries()[1].timestamp.as_deref(),
        Some(b"!1700000000" as &[u8])
    );

    history.write_file_with_timestamps(&output, false).unwrap();
    assert_eq!(fs::read(&output).unwrap(), b"plain-first\nbang-later\n");

    history.write_file_with_timestamps(&output, true).unwrap();
    let mut expected = Vec::new();
    expected.extend_from_slice(history.entries()[0].timestamp.as_deref().unwrap());
    expected.extend_from_slice(b"\nplain-first\n!1700000000\nbang-later\n");
    assert_eq!(fs::read(&output).unwrap(), expected);
}

#[test]
fn custom_marker_assigns_generated_timestamps_to_plain_commands() {
    // The guarded GNU 8.3-p6 plain-only fixture establishes a generated
    // timestamp for its unmarked entry. This per-line test also exercises
    // Sushline's policy across multiple entries without claiming that this
    // exact multi-entry fixture was measured against GNU.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let custom = HistoryReadOptions {
        timestamp_marker: Some(b'!'),
        ..Default::default()
    };
    fs::write(&path, b"plain-one\nplain-two\n").unwrap();

    let before = current_unix_seconds_for_marker_tests();
    let full = History::read_file_with_options(&path, custom).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(full.entries().len(), 2);
    assert_eq!(full.entries()[0].line_bytes, b"plain-one");
    assert_eq!(full.entries()[1].line_bytes, b"plain-two");
    for entry in full.entries() {
        assert_generated_marker_timestamp(entry.timestamp.as_deref(), b'!', before, after);
    }

    let before = current_unix_seconds_for_marker_tests();
    let range = History::read_file_range_with_options(&path, 0, Some(1), custom).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(range.entries().len(), 1);
    assert_eq!(range.entries()[0].line_bytes, b"plain-one");
    assert_generated_marker_timestamp(range.entries()[0].timestamp.as_deref(), b'!', before, after);

    let before = current_unix_seconds_for_marker_tests();
    let mut capped = History::new();
    capped
        .load_file_with_options(&path, Some(1), custom)
        .unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(capped.entries().len(), 1);
    assert_eq!(capped.entries()[0].line_bytes, b"plain-two");
    assert_generated_marker_timestamp(
        capped.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );

    let before = current_unix_seconds_for_marker_tests();
    let mut capped_range = History::new();
    capped_range
        .load_file_range_with_options(&path, 0, Some(1), Some(1), custom)
        .unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(capped_range.entries().len(), 1);
    assert_eq!(capped_range.entries()[0].line_bytes, b"plain-one");
    assert_generated_marker_timestamp(
        capped_range.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );

    let joined = HistoryReadOptions {
        multiline: HistoryMultiline::Joined,
        ..custom
    };
    let before = current_unix_seconds_for_marker_tests();
    let joined_full = History::read_file_with_options(&path, joined).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(joined_full.entries().len(), 1);
    assert_eq!(joined_full.entries()[0].line_bytes, b"plain-one\nplain-two");
    assert_generated_marker_timestamp(
        joined_full.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );

    // Explicit `Some(b'#')` also generates `<marker><current Unix seconds>`
    // timestamps for plain commands without an explicit record; the implicit
    // default read leaves them untimestamped.
    let explicit_hash = HistoryReadOptions {
        timestamp_marker: Some(b'#'),
        ..Default::default()
    };
    let before = current_unix_seconds_for_marker_tests();
    let hashed = History::read_file_with_options(&path, explicit_hash).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(hashed.entries().len(), 2);
    assert_eq!(hashed.entries()[0].line_bytes, b"plain-one");
    assert_eq!(hashed.entries()[1].line_bytes, b"plain-two");
    for entry in hashed.entries() {
        assert_generated_marker_timestamp(entry.timestamp.as_deref(), b'#', before, after);
    }
    let default = History::read_file(&path).unwrap();
    assert!(
        default
            .entries()
            .iter()
            .all(|entry| entry.timestamp.is_none())
    );
}

#[test]
fn file_version_matches_the_pinned_gnu_constant() {
    // Pinned GNU History 8.3-p6 reports `history_file_version == 1` before
    // any read and after plain, timestamped, and range reads, timestamped
    // writes, and clears (see
    // `.github/scripts/readline-history-file-version.py`); the value never
    // derives from file contents. Sushline records the same value per
    // `History` on every successful read or load.
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain");
    let stamped = dir.path().join("stamped");
    fs::write(&plain, b"alpha\nbeta\n").unwrap();
    fs::write(&stamped, b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n").unwrap();

    assert_eq!(History::new().file_version(), 1);
    assert_eq!(History::default().file_version(), 1);

    let history = History::read_file(&plain).unwrap();
    assert_eq!(history.file_version(), 1);
    let history = History::read_file(&stamped).unwrap();
    assert_eq!(history.file_version(), 1);
    let options = HistoryReadOptions {
        timestamp_marker: Some(b'#'),
        ..Default::default()
    };
    let history = History::read_file_with_options(&stamped, options).unwrap();
    assert_eq!(history.file_version(), 1);
    let history = History::read_file_range(&stamped, 0, Some(2)).unwrap();
    assert_eq!(history.file_version(), 1);

    let mut history = History::new();
    history.load_file(&plain, None).unwrap();
    assert_eq!(history.file_version(), 1);
    history.load_file_range(&stamped, 0, Some(2), None).unwrap();
    assert_eq!(history.file_version(), 1);

    // Clearing keeps the recorded version, as in the pinned probe.
    history.clear();
    assert_eq!(history.file_version(), 1);

    // A failed load leaves the recorded version unchanged.
    let missing = history.load_file(dir.path().join("missing"), None);
    assert!(missing.is_err());
    assert_eq!(history.file_version(), 1);
}

#[test]
fn explicit_hash_marker_recognizes_records_after_a_plain_first_line() {
    // Guarded GNU History 8.3 patch-level-6 observation for the exact
    // `plain-first\n#1700000000\nhash-later\n` fixture: with
    // `history_comment_char` left at zero the file reads as three commands
    // (`plain-first`, `#1700000000`, `hash-later`) with empty timestamp
    // strings, while explicitly setting it to `#` reads as two entries
    // (`plain-first` with a generated `#<decimal-seconds>` timestamp and
    // `hash-later` with the literal `#1700000000` record). The implicit
    // `None`/`Some(0)` readers keep the three-command result; the explicit
    // `Some(b'#')` readers below exercise full, ranged, and capped option
    // reads.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"plain-first\n#1700000000\nhash-later\n").unwrap();

    for options in [
        HistoryReadOptions::default(),
        HistoryReadOptions {
            timestamp_marker: Some(0),
            ..Default::default()
        },
    ] {
        let control = History::read_file_with_options(&path, options).unwrap();
        assert_eq!(control.entries().len(), 3);
        assert_eq!(control.entries()[0].line_bytes, b"plain-first");
        assert_eq!(control.entries()[1].line_bytes, b"#1700000000");
        assert_eq!(control.entries()[2].line_bytes, b"hash-later");
        assert!(
            control
                .entries()
                .iter()
                .all(|entry| entry.timestamp.is_none())
        );
    }

    let explicit_hash = HistoryReadOptions {
        timestamp_marker: Some(b'#'),
        ..Default::default()
    };
    let before = current_unix_seconds_for_marker_tests();
    let full = History::read_file_with_options(&path, explicit_hash).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(full.entries().len(), 2);
    assert_eq!(full.entries()[0].line_bytes, b"plain-first");
    assert_generated_marker_timestamp(full.entries()[0].timestamp.as_deref(), b'#', before, after);
    assert_eq!(full.entries()[1].line_bytes, b"hash-later");
    assert_eq!(
        full.entries()[1].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );

    let before = current_unix_seconds_for_marker_tests();
    let range_first =
        History::read_file_range_with_options(&path, 0, Some(1), explicit_hash).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(range_first.entries().len(), 1);
    assert_eq!(range_first.entries()[0].line_bytes, b"plain-first");
    assert_generated_marker_timestamp(
        range_first.entries()[0].timestamp.as_deref(),
        b'#',
        before,
        after,
    );

    let range_second =
        History::read_file_range_with_options(&path, 1, None, explicit_hash).unwrap();
    assert_eq!(range_second.entries().len(), 1);
    assert_eq!(range_second.entries()[0].line_bytes, b"hash-later");
    assert_eq!(
        range_second.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );

    let before = current_unix_seconds_for_marker_tests();
    let mut capped = History::new();
    capped
        .load_file_with_options(&path, Some(2), explicit_hash)
        .unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(capped.entries().len(), 2);
    assert_eq!(capped.entries()[0].line_bytes, b"plain-first");
    assert_generated_marker_timestamp(
        capped.entries()[0].timestamp.as_deref(),
        b'#',
        before,
        after,
    );
    assert_eq!(
        capped.entries()[1].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );

    let before = current_unix_seconds_for_marker_tests();
    let mut capped_first = History::new();
    capped_first
        .load_file_range_with_options(&path, 0, Some(1), Some(1), explicit_hash)
        .unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(capped_first.entries().len(), 1);
    assert_eq!(capped_first.entries()[0].line_bytes, b"plain-first");
    assert_generated_marker_timestamp(
        capped_first.entries()[0].timestamp.as_deref(),
        b'#',
        before,
        after,
    );
}

#[test]
fn history_files_preserve_embedded_nul_bytes() {
    // The pinned GNU History 8.3 direct-library fixtures truncate each tested
    // command at its first NUL, skip a leading-NUL command, and read later
    // lines. The default Rust reader preserves the raw file bytes.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");

    std::fs::write(&path, b"one\0two\nthree\n").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line_bytes.clone())
            .collect::<Vec<_>>(),
        vec![b"one\0two".to_vec(), b"three".to_vec()]
    );

    std::fs::write(&path, b"\0hidden\nnext\n").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line_bytes.clone())
            .collect::<Vec<_>>(),
        vec![b"\0hidden".to_vec(), b"next".to_vec()]
    );

    std::fs::write(&path, b"#123\nalpha\0tail\nbeta\n#456\nlast\n").unwrap();
    // Explicit PerLine: the default read now joins this timestamped fixture
    // same-read (GNU s2).
    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(loaded.entries().len(), 3);
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#123" as &[u8])
    );
    assert_eq!(loaded.entries()[0].line_bytes, b"alpha\0tail");
    assert_eq!(loaded.entries()[1].timestamp.as_deref(), None);
    assert_eq!(loaded.entries()[1].line_bytes, b"beta");
    assert_eq!(
        loaded.entries()[2].timestamp.as_deref(),
        Some(b"#456" as &[u8])
    );
    assert_eq!(loaded.entries()[2].line_bytes, b"last");

    // The joined grouping keeps the physical lines of the block together.
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(joined.entries().len(), 2);
    assert_eq!(
        joined.entries()[0].timestamp.as_deref(),
        Some(b"#123" as &[u8])
    );
    assert_eq!(joined.entries()[0].line_bytes, b"alpha\0tail\nbeta");
    assert_eq!(
        joined.entries()[1].timestamp.as_deref(),
        Some(b"#456" as &[u8])
    );
    assert_eq!(joined.entries()[1].line_bytes, b"last");

    // Retain timestamp metadata while exposing the pinned GNU 8.3 text view;
    // command-line NUL bytes remain covered separately above. Explicit
    // PerLine: the default now joins this timestamped fixture (GNU s2).
    std::fs::write(&path, b"#1700000000\0suffix\nalpha\nbeta\n").unwrap();
    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(loaded.entries().len(), 2);
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000\0suffix" as &[u8])
    );
    assert_eq!(
        loaded.entries()[0].gnu_timestamp_text().as_deref(),
        Some("#1700000000")
    );
    assert_eq!(
        loaded.entries()[0].gnu_timestamp_bytes(),
        Some(b"#1700000000" as &[u8])
    );
    assert_eq!(loaded.entries()[0].timestamp_seconds(), Some(1_700_000_000));
    assert_eq!(loaded.entries()[0].line_bytes, b"alpha");
    assert_eq!(loaded.entries()[1].timestamp.as_deref(), None);
    assert_eq!(loaded.entries()[1].line_bytes, b"beta");

    loaded.write_file_with_timestamps(&path, true).unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"#1700000000\0suffix\nalpha\nbeta\n"
    );
    // Explicit PerLine to match `loaded`; the default now joins (GNU s2).
    let roundtrip = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(roundtrip.entries().len(), 2);
    assert_eq!(
        roundtrip.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000\0suffix" as &[u8])
    );
    assert_eq!(roundtrip.entries()[0].line_bytes, b"alpha");
    assert_eq!(roundtrip.entries()[1].timestamp.as_deref(), None);
    assert_eq!(roundtrip.entries()[1].line_bytes, b"beta");
}

#[test]
fn timestamp_marker_option_applies_to_full_range_and_capped_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let custom = HistoryReadOptions {
        timestamp_marker: Some(b'!'),
        ..Default::default()
    };
    let assert_custom = |history: &History| {
        assert_eq!(history.entries().len(), 1);
        assert_eq!(history.entries()[0].line_bytes, b"bang-entry");
        assert_eq!(
            history.entries()[0].timestamp.as_deref(),
            Some(b"!1700000000" as &[u8])
        );
    };

    fs::write(&path, b"!1700000000\nbang-entry\n").unwrap();
    let full = History::read_file_with_options(&path, custom).unwrap();
    assert_custom(&full);
    assert_eq!(full.entries()[0].timestamp_seconds(), None);
    assert_eq!(full.entries()[0].gnu_timestamp_seconds(b'!'), 1_700_000_000);
    let range = History::read_file_range_with_options(&path, 0, None, custom).unwrap();
    assert_custom(&range);
    let mut capped = History::new();
    capped
        .load_file_with_options(&path, Some(1), custom)
        .unwrap();
    assert_custom(&capped);
    let mut capped_range = History::new();
    capped_range
        .load_file_range_with_options(&path, 0, None, Some(1), custom)
        .unwrap();
    assert_custom(&capped_range);

    fs::write(&path, b"!1700000000\nbang-one\nbang-two\n").unwrap();
    let joined = HistoryReadOptions {
        multiline: HistoryMultiline::Joined,
        timestamp_marker: Some(b'!'),
        ..Default::default()
    };
    let mut joined_capped = History::new();
    joined_capped
        .load_file_with_options(&path, Some(1), joined)
        .unwrap();
    assert_eq!(joined_capped.entries().len(), 1);
    assert_eq!(joined_capped.entries()[0].line_bytes, b"bang-one\nbang-two");
    assert_eq!(
        joined_capped.entries()[0].timestamp.as_deref(),
        Some(b"!1700000000" as &[u8])
    );

    fs::write(&path, b"#1700000000\nhash-entry\n").unwrap();
    let default = History::read_file_with_options(&path, HistoryReadOptions::default()).unwrap();
    assert_eq!(default.entries().len(), 1);
    assert_eq!(default.entries()[0].line_bytes, b"hash-entry");
    assert_eq!(
        default.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    let zero_marker = History::read_file_with_options(
        &path,
        HistoryReadOptions {
            timestamp_marker: Some(0),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(zero_marker.entries(), default.entries());
    // Without an explicit `!` record, both commands carry a generated
    // `<marker><current Unix seconds>` timestamp for the custom marker.
    let before = current_unix_seconds_for_marker_tests();
    let mismatched = History::read_file_with_options(&path, custom).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(mismatched.entries().len(), 2);
    assert_eq!(mismatched.entries()[0].line_bytes, b"#1700000000");
    assert_generated_marker_timestamp(
        mismatched.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );
    assert_eq!(mismatched.entries()[1].line_bytes, b"hash-entry");
    assert_generated_marker_timestamp(
        mismatched.entries()[1].timestamp.as_deref(),
        b'!',
        before,
        after,
    );

    let joined_mismatched = HistoryReadOptions {
        multiline: HistoryMultiline::Joined,
        ..custom
    };
    let before = current_unix_seconds_for_marker_tests();
    let joined = History::read_file_with_options(&path, joined_mismatched).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(joined.entries().len(), 1);
    assert_eq!(joined.entries()[0].line_bytes, b"#1700000000\nhash-entry");
    assert_generated_marker_timestamp(
        joined.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );

    // Explicit `Some(b'#')` keeps the explicit `#1700000000` record here;
    // unmarked commands under an explicitly selected marker instead carry a
    // generated timestamp (see the explicit-`#` plain-first fixture test).
    let explicit_hash = History::read_file_with_options(
        &path,
        HistoryReadOptions {
            timestamp_marker: Some(b'#'),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(explicit_hash.entries().len(), 1);
    assert_eq!(explicit_hash.entries()[0].line_bytes, b"hash-entry");
    assert_eq!(
        explicit_hash.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
}

#[test]
fn explicit_nul_truncation_matches_pinned_full_file_fixtures() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let options = HistoryReadOptions {
        nul_policy: HistoryNulPolicy::TruncateAtNul,
        ..Default::default()
    };
    assert_eq!(
        HistoryReadOptions::default().multiline,
        HistoryMultiline::PerLine
    );
    assert_eq!(
        HistoryReadOptions::default().nul_policy,
        HistoryNulPolicy::Preserve
    );
    // Pinned GNU History 8.3 full-file command and timestamp NUL fixtures.
    type ExpectedEntry<'a> = (&'a [u8], Option<&'a [u8]>);
    let fixtures: &[(&[u8], &[ExpectedEntry<'_>])] = &[
        (
            b"one\0hidden\nnext\0tail\nfinal\n",
            &[(b"one", None), (b"next", None), (b"final", None)],
        ),
        (b"\0hidden\nnext\n", &[(b"next", None)]),
        (
            b"#123\nalpha\0tail\nbeta\n#456\nlast\n",
            &[
                (b"alpha", Some(b"#123" as &[u8])),
                (b"beta", None),
                (b"last", Some(b"#456" as &[u8])),
            ],
        ),
        (
            b"#1700000000\0suffix\nalpha\nbeta\n",
            &[(b"alpha", Some(b"#1700000000" as &[u8])), (b"beta", None)],
        ),
    ];
    for &(bytes, expected) in fixtures {
        fs::write(&path, bytes).unwrap();
        let loaded = History::read_file_with_options(&path, options).unwrap();
        assert_eq!(loaded.entries().len(), expected.len());
        for (entry, &(line, timestamp)) in loaded.entries().iter().zip(expected) {
            assert_eq!(entry.line_bytes, line);
            assert_eq!(entry.timestamp.as_deref(), timestamp);
        }
        // Fresh defaults carry wt=false, so the default Preserve read stays
        // PerLine even for leading-stamped fixtures (GNU s3); it matches
        // explicit PerLine there.
        let preserved = History::read_file(&path).unwrap();
        let expected_preserved =
            History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
        assert_eq!(preserved.entries(), expected_preserved.entries());
        // Writing remains independent: stored command and timestamp NUL bytes
        // from a preserving read are emitted unchanged.
        preserved.write_file_with_timestamps(&path, true).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    // Additional product cases, not GNU fixture claims: truncation precedes
    // recognition and decoding, but does not make #\0digits a timestamp.
    fs::write(&path, b"#\x00123\n#456\nraw\xff\0tail\nignored\0tail").unwrap();
    let loaded = History::read_file_with_options(&path, options).unwrap();
    assert_eq!(loaded.entries()[0].line_bytes, b"#");
    assert_eq!(loaded.entries()[1].line_bytes, b"#456");
    assert_eq!(loaded.entries()[2].line_bytes, b"raw\xff");
    assert_eq!(loaded.entries().len(), 3); // unterminated fragment still ignored
    assert!(
        loaded
            .entries()
            .iter()
            .all(|entry| entry.timestamp.is_none())
    );
    fs::write(&path, b"#1\0\xff\nalpha\n").unwrap();
    let loaded = History::read_file_with_options(&path, options).unwrap();
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#1" as &[u8])
    );
    let preserved = History::read_file(&path).unwrap();
    assert_eq!(
        preserved.entries()[0].timestamp.as_deref(),
        Some(b"#1\0\xff" as &[u8])
    );
}

#[test]
fn pinned_gnu_history_8_3_nul_eof_fixture_matches_sushline_policies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let preserve_options = HistoryReadOptions {
        multiline: HistoryMultiline::PerLine,
        nul_policy: HistoryNulPolicy::Preserve,
        ..Default::default()
    };
    let truncate_options = HistoryReadOptions {
        nul_policy: HistoryNulPolicy::TruncateAtNul,
        ..preserve_options
    };
    // The workflow asserts GNU 8.3's result in history-full-nul-eof.expected:
    // it ignores the unfinished fragment and truncates the final-LF command
    // at NUL. Default Preserve keeps that suffix; TruncateAtNul matches it.
    struct Fixture {
        bytes: &'static [u8],
        preserved: &'static [&'static [u8]],
        truncated: &'static [&'static [u8]],
    }
    let fixtures = [
        Fixture {
            bytes: b"one\nignored\0tail",
            preserved: &[b"one"],
            truncated: &[b"one"],
        },
        Fixture {
            bytes: b"one\nignored\0tail\n",
            preserved: &[b"one", b"ignored\0tail"],
            truncated: &[b"one", b"ignored"],
        },
    ];
    for fixture in fixtures {
        fs::write(&path, fixture.bytes).unwrap();
        let preserved = History::read_file_with_options(&path, preserve_options).unwrap();
        assert_eq!(
            preserved
                .entries()
                .iter()
                .map(|entry| entry.line_bytes.as_slice())
                .collect::<Vec<_>>(),
            fixture.preserved
        );
        assert_eq!(
            History::read_file(&path).unwrap().entries(),
            preserved.entries()
        );
        let truncated = History::read_file_with_options(&path, truncate_options).unwrap();
        assert_eq!(
            truncated
                .entries()
                .iter()
                .map(|entry| entry.line_bytes.as_slice())
                .collect::<Vec<_>>(),
            fixture.truncated
        );
    }
}

#[test]
fn joined_nul_eof_inputs_match_both_sushline_policies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let preserve_options = HistoryReadOptions {
        multiline: HistoryMultiline::Joined,
        nul_policy: HistoryNulPolicy::Preserve,
        ..Default::default()
    };
    let truncate_options = HistoryReadOptions {
        nul_policy: HistoryNulPolicy::TruncateAtNul,
        ..preserve_options
    };
    // Product-side expectations for the exact byte sequences sent to the
    // pinned GNU probe; this test does not assert a GNU result.
    struct Fixture {
        bytes: &'static [u8],
        preserved: &'static [&'static [u8]],
        truncated: &'static [&'static [u8]],
    }
    let fixtures = [
        Fixture {
            bytes: b"one\nignored\0tail",
            preserved: &[b"one"],
            truncated: &[b"one"],
        },
        Fixture {
            bytes: b"one\nignored\0tail\n",
            preserved: &[b"one\nignored\0tail"],
            truncated: &[b"one\nignored"],
        },
    ];
    for fixture in fixtures {
        fs::write(&path, fixture.bytes).unwrap();
        let preserved_history = History::read_file_with_options(&path, preserve_options).unwrap();
        assert_eq!(
            preserved_history
                .entries()
                .iter()
                .map(|entry| entry.line_bytes.as_slice())
                .collect::<Vec<_>>(),
            fixture.preserved
        );
        let truncated_history = History::read_file_with_options(&path, truncate_options).unwrap();
        assert_eq!(
            truncated_history
                .entries()
                .iter()
                .map(|entry| entry.line_bytes.as_slice())
                .collect::<Vec<_>>(),
            fixture.truncated
        );
    }
}

#[test]
fn nul_policies_apply_to_range_capped_and_joined_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(
        &path,
        b"#1\0suffix\nalpha\0tail\n\0hidden\nbeta\0tail\n#2\nlast\0tail\n",
    )
    .unwrap();
    for nul_policy in [HistoryNulPolicy::Preserve, HistoryNulPolicy::TruncateAtNul] {
        for multiline in [HistoryMultiline::PerLine, HistoryMultiline::Joined] {
            let options = HistoryReadOptions {
                multiline,
                nul_policy,
                ..Default::default()
            };
            let full = History::read_file_with_options(&path, options).unwrap();
            if nul_policy == HistoryNulPolicy::TruncateAtNul {
                let expected: &[&[u8]] = match multiline {
                    HistoryMultiline::PerLine => &[b"alpha", b"beta", b"last"],
                    HistoryMultiline::Joined => &[b"alpha\n\nbeta", b"last"],
                };
                assert_eq!(
                    full.entries()
                        .iter()
                        .map(|entry| entry.line_bytes.as_slice())
                        .collect::<Vec<_>>(),
                    expected
                );
            }
            let mut uncapped = History::new();
            uncapped
                .load_file_with_options(&path, None, options)
                .unwrap();
            assert_eq!(uncapped.entries(), full.entries());
            for cap in [0, 1, 2, 10] {
                let mut capped = History::new();
                capped
                    .load_file_with_options(&path, Some(cap), options)
                    .unwrap();
                assert_eq!(
                    capped.entries(),
                    &full.entries()[full.len().saturating_sub(cap)..]
                );
            }
            let range = History::read_file_range_with_options(&path, 0, Some(2), options).unwrap();
            let expected: &[&[u8]] = match (nul_policy, multiline) {
                (HistoryNulPolicy::Preserve, HistoryMultiline::PerLine) => {
                    &[b"alpha\0tail", b"\0hidden"]
                }
                (HistoryNulPolicy::Preserve, HistoryMultiline::Joined) => {
                    &[b"alpha\0tail\n\0hidden"]
                }
                (HistoryNulPolicy::TruncateAtNul, HistoryMultiline::PerLine) => &[b"alpha"],
                (HistoryNulPolicy::TruncateAtNul, HistoryMultiline::Joined) => &[b"alpha"],
            };
            assert_eq!(
                range
                    .entries()
                    .iter()
                    .map(|entry| entry.line_bytes.as_slice())
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                range.entries()[0].timestamp.as_deref(),
                Some(if nul_policy == HistoryNulPolicy::Preserve {
                    b"#1\0suffix".as_slice()
                } else {
                    b"#1".as_slice()
                })
            );
            for cap in [None, Some(0), Some(1)] {
                let mut loaded = History::new();
                loaded
                    .load_file_range_with_options(&path, 0, Some(2), cap, options)
                    .unwrap();
                let start = cap.map_or(0, |cap| range.len().saturating_sub(cap));
                assert_eq!(loaded.entries(), &range.entries()[start..]);
            }
            if nul_policy == HistoryNulPolicy::Preserve {
                assert_eq!(
                    full.entries(),
                    History::read_file_with_multiline(&path, multiline)
                        .unwrap()
                        .entries()
                );
                assert_eq!(
                    range.entries(),
                    History::read_file_range_with_multiline(&path, 0, Some(2), multiline)
                        .unwrap()
                        .entries()
                );
            }
        }
    }
}

#[test]
fn gnu_timestamp_text_views_first_nul_or_absent_timestamp() {
    let mut entry = HistoryEntry {
        line_bytes: Vec::new(),
        timestamp: None,
        modified: false,
        undo_list: Vec::new(),
    };
    assert_eq!(entry.gnu_timestamp_text().as_deref(), None);
    assert_eq!(entry.gnu_timestamp_bytes(), None);
    entry.timestamp = Some(b"#123".to_vec());
    assert_eq!(entry.gnu_timestamp_bytes(), Some(b"#123" as &[u8]));
    assert_eq!(entry.gnu_timestamp_text().as_deref(), Some("#123"));
    entry.timestamp = Some(b"#123\0suffix\0more".to_vec());
    assert_eq!(entry.gnu_timestamp_bytes(), Some(b"#123" as &[u8]));
    assert_eq!(entry.gnu_timestamp_text().as_deref(), Some("#123"));
}

#[test]
fn history_entry_timestamp_seconds_parse_decimal_prefixes_and_overflow() {
    let cases = [
        ("#0", Some(0)),
        ("#1700000000", Some(1_700_000_000)),
        ("#+17", Some(17)),
        ("# -17tail", Some(-17)),
        ("# \t+17tail", Some(17)),
        // The C library's number conversion counts the vertical tab as
        // whitespace, so a record whose text carries one after the marker
        // still carries a time.
        ("#\u{b}1700000000", Some(1_700_000_000)),
        ("#\u{b}-17", Some(-17)),
        ("#17tail", Some(17)),
        ("#9223372036854775807", Some(i64::MAX)),
        ("#-9223372036854775808", Some(i64::MIN)),
        ("#9223372036854775808", None),
        ("#-9223372036854775809", None),
        ("#18446744073709551616", None),
        ("#", None),
        ("#+", None),
        ("#not-a-number", None),
        ("1700000000", None),
    ];

    for (timestamp, expected) in cases {
        let entry = HistoryEntry {
            line_bytes: Vec::new(),
            timestamp: Some(timestamp.as_bytes().to_vec()),
            modified: false,
            undo_list: Vec::new(),
        };
        assert_eq!(
            entry.timestamp_seconds(),
            expected,
            "timestamp {timestamp:?}"
        );
    }

    let entry_without_timestamp = HistoryEntry {
        line_bytes: Vec::new(),
        timestamp: None,
        modified: false,
        undo_list: Vec::new(),
    };
    assert_eq!(entry_without_timestamp.timestamp_seconds(), None);
}

#[test]
fn gnu_timestamp_seconds_respects_explicit_comment_marker() {
    let cases = [
        (Some(b"#1700000000" as &[u8]), b'#', 1_700_000_000),
        (Some(b"#1700000000" as &[u8]), b'!', 0),
        (Some(b"#1700000000" as &[u8]), 0, 0),
        (Some(b"! -17tail" as &[u8]), b'!', -17),
        (Some(b"#\x0b1700000000" as &[u8]), b'#', 1_700_000_000),
        (Some(b"#9223372036854775808" as &[u8]), b'#', 0),
        (Some(b"#1700000000\0suffix" as &[u8]), b'#', 1_700_000_000),
        (None, b'#', 0),
    ];

    for (timestamp, comment_char, expected) in cases {
        let entry = HistoryEntry {
            line_bytes: Vec::new(),
            timestamp: timestamp.map(|bytes| bytes.to_vec()),
            modified: false,
            undo_list: Vec::new(),
        };
        assert_eq!(
            entry.gnu_timestamp_seconds(comment_char),
            expected,
            "timestamp {timestamp:?} with comment character {comment_char:?}"
        );
    }
}

#[test]
fn history_file_entries_expose_their_timestamp_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "#0\nepoch\n#1700000000\nlater\n").unwrap();

    let loaded = History::read_file(&path).unwrap();
    assert_eq!(loaded.entries()[0].timestamp_seconds(), Some(0));
    assert_eq!(loaded.entries()[1].timestamp_seconds(), Some(1_700_000_000));
}

#[test]
fn timestamp_records_survive_a_write_and_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let mut history = History::new();
    history.push("echo one");
    assert!(history.add_time("#1700000000"));
    history.write_file_with_timestamps(&path, true).unwrap();

    let loaded = History::read_file(&path).unwrap();
    assert_eq!(loaded.entries().len(), 1);
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    assert_eq!(loaded.entries()[0].line(), "echo one");
}

#[test]
fn treats_digits_with_trailing_junk_as_timestamp() {
    // Explicit PerLine: the default read now joins this timestamped fixture
    // same-read (GNU s2).
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "#1700000000abc\nfoo\n# not timestamp\n").unwrap();

    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#1700000000abc" as &[u8]), "foo".to_string()),
            (None, "# not timestamp".to_string()),
        ]
    );

    // The joined grouping keeps the block together.
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(
            Some(b"#1700000000abc" as &[u8]),
            "foo\n# not timestamp".to_string()
        ),]
    );
}

#[test]
fn recognizes_timestamp_delimiters_before_utf8_decoding() {
    // Explicit PerLine: the default read now joins this timestamped fixture
    // same-read (GNU s2).
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"#123\xff\none\ntwo\n#456\nlast\n").unwrap();

    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(loaded.entries().len(), 3);
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#123\xff" as &[u8])
    );
    assert_eq!(loaded.entries()[0].line_bytes, b"one");
    assert_eq!(loaded.entries()[1].timestamp.as_deref(), None);
    assert_eq!(loaded.entries()[1].line_bytes, b"two");
    assert_eq!(
        loaded.entries()[2].timestamp.as_deref(),
        Some(b"#456" as &[u8])
    );
    assert_eq!(loaded.entries()[2].line_bytes, b"last");

    // The joined grouping keeps the block together.
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(joined.entries().len(), 2);
    assert_eq!(joined.entries()[0].line_bytes, b"one\ntwo");
    assert_eq!(
        joined.entries()[1].timestamp.as_deref(),
        Some(b"#456" as &[u8])
    );
    assert_eq!(joined.entries()[1].line_bytes, b"last");

    assert_eq!(
        loaded.entries()[0].gnu_timestamp_bytes(),
        Some(b"#123\xff" as &[u8])
    );
    assert_eq!(
        loaded.entries()[0].gnu_timestamp_text().as_deref(),
        Some("#123\u{fffd}")
    );
    assert_eq!(loaded.entries()[0].timestamp_seconds(), Some(123));
    assert_eq!(loaded.entries()[0].gnu_timestamp_seconds(b'#'), 123);

    let output = dir.path().join("roundtrip");
    loaded.write_file_with_timestamps(&output, true).unwrap();
    assert_eq!(
        fs::read(&output).unwrap(),
        b"#123\xff\none\ntwo\n#456\nlast\n"
    );
    // Explicit PerLine to match `loaded` above; the default now joins (GNU s2).
    let reread = History::read_file_with_multiline(&output, HistoryMultiline::PerLine).unwrap();
    assert_eq!(reread.entries(), loaded.entries());
}

#[test]
fn preserves_non_utf8_timestamp_record_bytes_like_pinned_gnu() {
    // Pinned GNU History 8.3 patch-level-6 probe artifact
    // `b4c839b6345e47229ef0255ecf3e348e` measured this exact fixture:
    // a `#1700000000` record with a trailing `0xff` byte stamps
    // `plain-entry`. This asserts the measured read/write/reread bytes for
    // that fixture only, not general GNU equivalence for other byte values.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let fixture = b"#1700000000\xff\nplain-entry\n";
    fs::write(&path, fixture).unwrap();

    let loaded = History::read_file(&path).unwrap();
    assert_eq!(loaded.entries().len(), 1);
    assert_eq!(loaded.entries()[0].line_bytes, b"plain-entry");
    assert_eq!(
        loaded.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000\xff" as &[u8])
    );
    assert_eq!(
        loaded.entries()[0].gnu_timestamp_bytes(),
        Some(b"#1700000000\xff" as &[u8])
    );
    assert_eq!(
        loaded.entries()[0].gnu_timestamp_text().as_deref(),
        Some("#1700000000\u{fffd}")
    );
    assert_eq!(loaded.entries()[0].timestamp_seconds(), Some(1_700_000_000));
    assert_eq!(
        loaded.entries()[0].gnu_timestamp_seconds(b'#'),
        1_700_000_000
    );

    let output = dir.path().join("roundtrip");
    loaded.write_file_with_timestamps(&output, true).unwrap();
    assert_eq!(fs::read(&output).unwrap(), fixture);

    let reread = History::read_file(&output).unwrap();
    assert_eq!(reread.entries(), loaded.entries());
}

#[test]
fn add_time_bytes_writes_raw_timestamp_record_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let fixture = b"#1700000000\xff\nplain-entry\n";
    let mut history = History::new();
    history.push("plain-entry");
    assert!(history.add_time_bytes(b"#1700000000\xff".to_vec()));

    history.write_file_with_timestamps(&path, true).unwrap();
    assert_eq!(fs::read(&path).unwrap(), fixture);
    let reread = History::read_file(&path).unwrap();
    assert_eq!(
        reread.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000\xff" as &[u8])
    );
}

#[test]
fn preserves_timestamped_history_file_records() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(
        &path,
        "#1700000000\necho one\n# not timestamp\n#1700000001\nprintf two\n",
    )
    .unwrap();

    // Explicit PerLine: the default read now joins this timestamped fixture
    // same-read (GNU s2).
    let mut loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#1700000000" as &[u8]), "echo one".to_string()),
            (None, "# not timestamp".to_string()),
            (Some(b"#1700000001" as &[u8]), "printf two".to_string()),
        ]
    );

    loaded.push("printf three");
    loaded.add_time("#1700000002");
    loaded.append_file_with_timestamps(&path, 2, true).unwrap();
    History::truncate_file(&path, 2).unwrap();

    let truncated = History::read_file(&path).unwrap();
    assert_eq!(
        truncated
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#1700000002" as &[u8]), "printf three".to_string())]
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "#1700000002\nprintf three\n"
    );

    let timestamped = dir.path().join("timestamped");
    loaded
        .write_file_with_timestamps(&timestamped, true)
        .unwrap();
    assert_eq!(
        fs::read_to_string(timestamped).unwrap(),
        "#1700000000\necho one\n# not timestamp\n#1700000001\nprintf two\n#1700000002\nprintf three\n"
    );
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks")]
fn full_write_preserves_symlinked_history_path() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target-history");
        fs::write(&target, "target-v1\n").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        let link = dir.path().join("link-history");
        symlink("target-history", &link).unwrap();

        let mut h = History::new();
        h.push("target-v2");
        h.write_file(&link).unwrap();

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "full write must preserve symlink instead of replacing it"
        );
        assert_eq!(
            fs::read_link(&link).unwrap(),
            std::path::Path::new("target-history")
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "target-v2\n");
        assert_eq!(fs::read_to_string(&link).unwrap(), "target-v2\n");
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600,
            "full rewrite through symlink keeps the target owner-only"
        );
    }
}

#[test]
#[cfg(unix)]
fn rewrite_permission_policy_only_preserves_existing_symlink_targets() {
    use history::HistoryWriteOptions;
    use std::os::unix::fs::{PermissionsExt, symlink};

    assert!(!HistoryWriteOptions::default().preserve_symlink_target_mode);
    for linked in [false, true] {
        for preserve in [false, true] {
            // Full write (with and without timestamps), emptying truncation,
            // and suffix truncation all share the replacement policy.
            for operation in 0..4 {
                let dir = tempfile::tempdir().unwrap();
                let target = dir.path().join("target");
                fs::write(&target, b"one\ntwo\n").unwrap();
                fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
                let link = dir.path().join("link");
                let path = if linked {
                    symlink("target", &link).unwrap();
                    &link
                } else {
                    &target
                };
                let options = write_options_preserving_mode(preserve);
                let expected: &[u8] = match operation {
                    0 | 1 => {
                        let mut history = History::new();
                        history.push("replacement");
                        history.add_time("#123");
                        if operation == 0 {
                            history.write_file_with_options(path, options).unwrap();
                            b"replacement\n"
                        } else {
                            history
                                .write_file_with_timestamps_and_options(path, true, options)
                                .unwrap();
                            b"#123\nreplacement\n"
                        }
                    }
                    _ => {
                        History::truncate_file_with_options(path, operation - 2, options).unwrap();
                        if operation == 2 { b"" } else { b"two\n" }
                    }
                };
                assert_eq!(fs::read(&target).unwrap(), expected);
                let expected_mode = if linked && preserve { 0o644 } else { 0o600 };
                assert_eq!(
                    fs::metadata(&target).unwrap().permissions().mode() & 0o7777,
                    expected_mode
                );
                if linked {
                    assert_eq!(
                        fs::read_link(&link).unwrap(),
                        std::path::Path::new("target")
                    );
                }
                assert_eq!(
                    fs::read_dir(dir.path()).unwrap().count(),
                    if linked { 2 } else { 1 }
                );
            }
        }
    }
}

#[test]
#[cfg(unix)]
fn write_permission_opt_in_keeps_missing_symlink_target_owner_only() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    let link = dir.path().join("link");
    symlink("target", &link).unwrap();
    let mut history = History::new();
    history.push("new");
    history
        .write_file_with_options(&link, write_options_preserving_mode(true))
        .unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"new\n");
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o7777,
        0o600
    );
    assert_eq!(
        fs::read_link(&link).unwrap(),
        std::path::Path::new("target")
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks")]
fn full_write_preserves_relative_symlink_chain() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        use std::path::PathBuf;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target-history");
        fs::write(&target, "target-v1\n").unwrap();
        let intermediate = dir.path().join("intermediate-history");
        symlink("target-history", &intermediate).unwrap();
        let link = dir.path().join("link-history");
        symlink("intermediate-history", &link).unwrap();

        let mut history = History::new();
        history.push("target-v2");
        history.write_file(&link).unwrap();

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(
            fs::symlink_metadata(&intermediate)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_link(&link).unwrap(),
            PathBuf::from("intermediate-history")
        );
        assert_eq!(
            fs::read_link(&intermediate).unwrap(),
            PathBuf::from("target-history")
        );
        assert_eq!(fs::read_to_string(target).unwrap(), "target-v2\n");
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks")]
fn full_write_obeys_configured_symlink_hop_limit() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target-history");
        fs::write(&target, "old\n").unwrap();
        let intermediate = dir.path().join("intermediate-history");
        symlink("target-history", &intermediate).unwrap();
        let link = dir.path().join("link-history");
        symlink("intermediate-history", &link).unwrap();

        assert_eq!(
            HistoryWriteOptions::default().maximum_symlink_hops.get(),
            40
        );
        let mut history = History::new();
        history.push("new");
        let two_hops = write_options_with_hops(2);
        history.write_file_with_options(&link, two_hops).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "new\n");

        let one_hop = write_options_with_hops(1);
        assert_eq!(
            history
                .write_file_with_options(&link, one_hop)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::InvalidInput
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "new\n");
        assert_eq!(
            fs::read_link(&link).unwrap(),
            std::path::Path::new("intermediate-history")
        );
        assert_eq!(
            fs::read_link(&intermediate).unwrap(),
            std::path::Path::new("target-history")
        );
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks")]
fn truncate_file_obeys_configured_symlink_hop_limit() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target-history");
        fs::write(&target, "one\ntwo\nthree\n").unwrap();
        let intermediate = dir.path().join("intermediate-history");
        symlink("target-history", &intermediate).unwrap();
        let link = dir.path().join("link-history");
        symlink("intermediate-history", &link).unwrap();

        let one_hop = write_options_with_hops(1);
        assert_eq!(
            History::truncate_file_with_options(&link, 2, one_hop)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::InvalidInput
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "one\ntwo\nthree\n");

        let two_hops = write_options_with_hops(2);
        History::truncate_file_with_options(&link, 2, two_hops).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "two\nthree\n");
        assert_eq!(
            fs::read_link(&link).unwrap(),
            std::path::Path::new("intermediate-history")
        );
        assert_eq!(
            fs::read_link(&intermediate).unwrap(),
            std::path::Path::new("target-history")
        );
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks")]
fn truncate_file_uses_resolved_path_beyond_os_symlink_limit() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        use std::path::PathBuf;

        const LINK_COUNT: usize = 41;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target-history");
        fs::write(&target, "one\ntwo\nthree\n").unwrap();

        let mut next = PathBuf::from("target-history");
        let mut links = Vec::with_capacity(LINK_COUNT);
        for index in (0..LINK_COUNT).rev() {
            let name = PathBuf::from(format!("link-{index}"));
            let link = dir.path().join(&name);
            symlink(&next, &link).unwrap();
            links.push((link, next));
            next = name;
        }

        let options = write_options_with_hops(LINK_COUNT);
        History::truncate_file_with_options(dir.path().join("link-0"), 2, options).unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "two\nthree\n");
        for (link, expected_target) in links {
            assert_eq!(fs::read_link(link).unwrap(), expected_target);
        }
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks")]
fn truncate_preserves_relative_symlink_chain() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target-history");
        fs::write(&target, "one\ntwo\nthree\n").unwrap();
        let intermediate = dir.path().join("intermediate-history");
        symlink("target-history", &intermediate).unwrap();
        let link = dir.path().join("link-history");
        symlink("intermediate-history", &link).unwrap();

        History::truncate_file(&link, 2).unwrap();

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(
            fs::symlink_metadata(&intermediate)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(target).unwrap(), "two\nthree\n");
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks")]
fn full_write_rejects_symlink_loops_without_replacing_links() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        use std::path::PathBuf;
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        symlink("second", &first).unwrap();
        symlink("first", &second).unwrap();

        let mut history = History::new();
        history.push("new");
        let error = history.write_file(&first).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert!(
            fs::symlink_metadata(&first)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(
            fs::symlink_metadata(&second)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_link(&first).unwrap(), PathBuf::from("second"));
        assert_eq!(fs::read_link(&second).unwrap(), PathBuf::from("first"));
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires Unix symlinks and /dev/null")]
fn symlinked_special_history_discards_and_preserves_link() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("history");
        symlink("/dev/null", &link).unwrap();

        let mut h = History::new();
        h.push("hello");
        h.write_file(&link).unwrap();
        h.append_file(&link, 0).unwrap();
        assert!(
            History::truncate_file(&link, 10).is_err(),
            "truncate of a non-regular destination must error like GNU"
        );

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "special-file writes must preserve the symlink"
        );
        assert!(!dir.path().join("history.tmp").exists());
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires /dev/null and symlinks")]
fn non_regular_history_reads_error_like_gnu() {
    use std::io::ErrorKind;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "one\ntwo\n").unwrap();

    // Regular positive control for all four read/load paths.
    assert_eq!(History::read_file(&path).unwrap().len(), 2);
    assert_eq!(History::read_file_range(&path, 0, None).unwrap().len(), 2);
    let mut loaded = History::new();
    loaded.load_file(&path, None).unwrap();
    assert_eq!(loaded.len(), 2);
    let mut ranged = History::new();
    ranged.load_file_range(&path, 0, None, None).unwrap();
    assert_eq!(ranged.len(), 2);

    // Non-regular reads reject like GNU (EINVAL) instead of loading as empty.
    for result in [
        History::read_file("/dev/null").map(|history| history.len()),
        History::read_file_range("/dev/null", 0, None).map(|history| history.len()),
        History::read_file_range("/dev/null", 0, Some(1)).map(|history| history.len()),
    ] {
        let err = result.expect_err("reading /dev/null must error like GNU");
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
    }
    let mut history = History::new();
    history.push("kept");
    assert_eq!(
        history
            .load_file("/dev/null", None)
            .expect_err("loading /dev/null must error")
            .kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(history.len(), 1, "failed load must keep existing entries");
    assert_eq!(
        history
            .load_file_range("/dev/null", 0, None, None)
            .expect_err("range loading /dev/null must error")
            .kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(history.len(), 1, "failed range load must keep entries");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let link = dir.path().join("link-history");
        symlink(&path, &link).unwrap();
        assert_eq!(History::read_file(&link).unwrap().len(), 2);
        assert_eq!(History::read_file_range(&link, 0, None).unwrap().len(), 2);
        let mut linked = History::new();
        linked.load_file(&link, None).unwrap();
        assert_eq!(linked.len(), 2);
        let mut linked_range = History::new();
        linked_range.load_file_range(&link, 0, None, None).unwrap();
        assert_eq!(linked_range.len(), 2);

        let null_link = dir.path().join("null-history");
        symlink("/dev/null", &null_link).unwrap();
        assert!(
            History::read_file(&null_link).is_err(),
            "reading through a symlink to a special file must error"
        );
        assert!(
            fs::symlink_metadata(&null_link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "failed read must preserve the symlink"
        );
    }
}

#[test]
#[cfg_attr(not(unix), ignore = "requires /dev/null")]
fn truncate_non_regular_destination_errors() {
    assert!(
        History::truncate_file("/dev/null", 10).is_err(),
        "truncate of /dev/null must error like GNU history_truncate_file"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("history");
        symlink("/dev/null", &link).unwrap();
        assert!(
            History::truncate_file(&link, 10).is_err(),
            "truncate through a symlink to a special file must error"
        );
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "failed truncate must preserve the symlink"
        );
    }
}

#[test]
fn reads_history_file_ranges_and_controls_timestamp_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "#1700000000\none\n#1700000001\ntwo\nthree\n").unwrap();

    // The range bounds count physical command lines: "one", "two" and
    // "three". Explicit PerLine keeps the per-line view; the default now
    // joins timestamped ranges same-read (GNU s2).
    let ranged =
        History::read_file_range_with_multiline(&path, 1, Some(3), HistoryMultiline::PerLine)
            .unwrap();
    assert_eq!(
        ranged
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#1700000001" as &[u8]), "two".to_string()),
            (None, "three".to_string()),
        ]
    );

    let single =
        History::read_file_range_with_multiline(&path, 1, Some(2), HistoryMultiline::PerLine)
            .unwrap();
    assert_eq!(
        single
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#1700000001" as &[u8]), "two".to_string())]
    );

    let to_end =
        History::read_file_range_with_multiline(&path, 1, None, HistoryMultiline::PerLine).unwrap();
    assert_eq!(
        to_end
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["two".to_string(), "three".to_string()]
    );

    let reversed_range = History::read_file_range_with_options(
        &path,
        1,
        Some(0),
        HistoryReadOptions {
            range_policy: HistoryRangePolicy::Sushline,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        reversed_range
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["two".to_string(), "three".to_string()]
    );

    // The joined grouping applies to the selected lines.
    let joined =
        History::read_file_range_with_multiline(&path, 1, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#1700000001" as &[u8]), "two\nthree".to_string())]
    );

    let no_timestamps = dir.path().join("no-timestamps");
    ranged
        .write_file_with_timestamps(&no_timestamps, false)
        .unwrap();
    assert_eq!(fs::read_to_string(no_timestamps).unwrap(), "two\nthree\n");
}

#[test]
fn finite_ranges_preserve_carriers_and_grouping_at_crlf_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    // Blanks count toward the bound, consecutive timestamps do not, and
    // the final unterminated fragment is never a command line.
    fs::write(
        &path,
        b"#1\r\n\r\nA\r\n\r\nB\r\n#2\r\n#3\r\n\r\nC\r\n\r\nD\r\nfragment",
    )
    .unwrap();
    type Entries = &'static [(&'static str, Option<&'static [u8]>)];
    let cases: &[(usize, Option<usize>, Entries, Entries)] = &[
        (0, Some(1), &[], &[("", None)]),
        (
            0,
            Some(3),
            &[("A", Some(b"#1" as &[u8]))],
            &[("A", Some(b"#1" as &[u8]))],
        ),
        // The #1 carrier A was discarded. The block must still use
        // timestamped Joined rules: trim boundary blanks, do not inherit
        // the timestamp, and emit an empty entry only for a one-line cut.
        (2, Some(2), &[], &[("", None)]),
        (2, Some(4), &[("B", None)], &[("B", None)]),
        (
            2,
            Some(8),
            &[("B", None), ("C", Some(b"#3" as &[u8])), ("D", None)],
            &[("B", None), ("C\n\nD", Some(b"#3" as &[u8]))],
        ),
        (
            4,
            Some(6),
            &[("C", Some(b"#3" as &[u8]))],
            &[("C", Some(b"#3" as &[u8]))],
        ),
        (
            5,
            Some(7),
            &[("C", Some(b"#3" as &[u8]))],
            &[("C", Some(b"#3" as &[u8]))],
        ),
        (6, Some(6), &[], &[("", None)]),
        (
            5,
            Some(8),
            &[("C", Some(b"#3" as &[u8])), ("D", None)],
            &[("C\n\nD", Some(b"#3" as &[u8]))],
        ),
        (8, Some(9), &[], &[]),
        (7, Some(0), &[("D", None)], &[("D", None)]),
        (7, None, &[("D", None)], &[("D", None)]),
    ];
    for &(from, to, per_line, joined) in cases {
        for (mode, expected) in [
            (HistoryMultiline::PerLine, per_line),
            (HistoryMultiline::Joined, joined),
        ] {
            let history = History::read_file_range_with_multiline(&path, from, to, mode).unwrap();
            let actual: Vec<_> = history
                .entries()
                .iter()
                .map(|entry| (entry.line().into_owned(), entry.timestamp.as_deref()))
                .collect();
            let expected: Vec<_> = expected
                .iter()
                .map(|&(line, timestamp)| (line.to_owned(), timestamp))
                .collect();
            assert_eq!(actual, expected, "{from}..{to:?} {mode:?}");
        }
    }
}

#[test]
fn finite_timestamped_ranges_discard_carriers_but_not_block_grouping() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"#1\nold\n\n\nB\n\n#2\n#3\n\nC\n\n#4\nfragment").unwrap();
    type Entries = &'static [(&'static str, Option<&'static [u8]>)];
    let cases: &[(usize, usize, Entries, Entries)] = &[
        (1, 3, &[], &[]), // Multiple blanks do not make a timestamped entry.
        (1, 5, &[("B", None)], &[("B", None)]),
        (
            1,
            8,
            &[("B", None), ("C", Some(b"#3" as &[u8]))],
            &[("B", None), ("C", Some(b"#3" as &[u8]))],
        ),
        (
            5,
            8,
            &[("C", Some(b"#3" as &[u8]))],
            &[("C", Some(b"#3" as &[u8]))],
        ),
        (8, 9, &[], &[]), // Empty trailing block and unterminated fragment.
    ];
    for &(from, to, per_line, joined) in cases {
        for (mode, expected) in [
            (HistoryMultiline::PerLine, per_line),
            (HistoryMultiline::Joined, joined),
        ] {
            let history =
                History::read_file_range_with_multiline(&path, from, Some(to), mode).unwrap();
            let actual: Vec<_> = history
                .entries()
                .iter()
                .map(|entry| (entry.line().into_owned(), entry.timestamp.as_deref()))
                .collect();
            let expected: Vec<_> = expected
                .iter()
                .map(|&(line, timestamp)| (line.to_owned(), timestamp))
                .collect();
            assert_eq!(actual, expected, "{from}..{to} {mode:?}");
        }
    }
}

#[test]
fn finite_plain_joined_ranges_keep_blanks_and_later_timestamp_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    // A blank first line selects plain format, even when the selected
    // range starts at a later timestamp-shaped command line.
    fs::write(&path, b"\r\nA\r\n#2\r\n\r\nB\r\nfragment").unwrap();
    for (from, to, expected) in [
        (1, 3, Some("A\n#2")),
        (2, 2, Some("#2")),
        (3, 4, Some("")),
        (1, 5, Some("A\n#2\n\nB")),
        (4, 9, Some("B")),
        (5, 9, None),
    ] {
        let history = History::read_file_range_with_multiline(
            &path,
            from,
            Some(to),
            HistoryMultiline::Joined,
        )
        .unwrap();
        let actual: Vec<_> = history
            .entries()
            .iter()
            .map(|entry| (entry.line().into_owned(), entry.timestamp.as_deref()))
            .collect();
        let expected: Vec<_> = expected
            .into_iter()
            .map(|line| (line.to_owned(), None))
            .collect();
        assert_eq!(actual, expected, "{from}..{to}");
    }
}

#[test]
fn suffix_timestamped_ranges_preserve_carriers_and_grouping() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    type Entries = &'static [(&'static str, Option<&'static [u8]>)];
    let cases: &[(usize, Entries, Entries)] = &[
        // Skipping only a blank leaves the first command's carrier intact.
        (
            1,
            &[
                ("old", Some(b"#1" as &[u8])),
                ("B", None),
                ("C", None),
                ("D", Some(b"#3" as &[u8])),
                ("E", None),
            ],
            &[
                ("old\n\nB\n\nC", Some(b"#1" as &[u8])),
                ("D\n\nE", Some(b"#3" as &[u8])),
            ],
        ),
        // Skipping the old carrier must not turn its block into plain grouping.
        (
            2,
            &[
                ("B", None),
                ("C", None),
                ("D", Some(b"#3" as &[u8])),
                ("E", None),
            ],
            &[("B\n\nC", None), ("D\n\nE", Some(b"#3" as &[u8]))],
        ),
        // Consecutive markers at the selected boundary replace the old carrier.
        (
            6,
            &[("D", Some(b"#3" as &[u8])), ("E", None)],
            &[("D\n\nE", Some(b"#3" as &[u8]))],
        ),
        (
            7,
            &[("D", Some(b"#3" as &[u8])), ("E", None)],
            &[("D\n\nE", Some(b"#3" as &[u8]))],
        ),
        (8, &[("E", None)], &[("E", None)]),
        (10, &[], &[]), // An open-ended blank-only block creates no entry.
        (11, &[], &[]), // EOF fragment is ignored, including beyond EOF.
        (20, &[], &[]),
        (usize::MAX, &[], &[]),
    ];
    for newline in ["\n", "\r\n"] {
        let contents = "#1\n\nold\n\nB\n\nC\n#2\n#3\n\nD\n\nE\n\n#4\nfragment";
        fs::write(&path, contents.replace('\n', newline)).unwrap();
        for &(from, per_line, joined) in cases {
            for to in [None, Some(0), Some(from - 1)] {
                for (mode, expected) in [
                    (HistoryMultiline::PerLine, per_line),
                    (HistoryMultiline::Joined, joined),
                ] {
                    let history = if to.is_none() {
                        History::read_file_range_with_multiline(&path, from, to, mode).unwrap()
                    } else {
                        History::read_file_range_with_options(
                            &path,
                            from,
                            to,
                            HistoryReadOptions {
                                multiline: mode,
                                range_policy: HistoryRangePolicy::Sushline,
                                ..Default::default()
                            },
                        )
                        .unwrap()
                    };
                    let actual: Vec<_> = history
                        .entries()
                        .iter()
                        .map(|entry| (entry.line().into_owned(), entry.timestamp.as_deref()))
                        .collect();
                    let expected: Vec<_> = expected
                        .iter()
                        .map(|&(line, timestamp)| (line.to_owned(), timestamp))
                        .collect();
                    assert_eq!(actual, expected, "{from}..{to:?} {mode:?} {newline:?}");
                }
            }
        }
    }
}

#[test]
fn suffix_plain_ranges_preserve_blanks_and_timestamp_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"\r\nA\r\n#2\r\n\r\nB\r\n\r\nfragment").unwrap();
    for (from, per_line, joined) in [
        (2, vec!["#2", "B"], vec!["#2\n\nB\n"]),
        (3, vec!["B"], vec!["\nB\n"]),
        (5, vec![], vec![""]),
        (6, vec![], vec![]),
        (20, vec![], vec![]),
        (usize::MAX, vec![], vec![]),
    ] {
        for to in [None, Some(0), Some(from - 1)] {
            for (mode, expected) in [
                (HistoryMultiline::PerLine, per_line.clone()),
                (HistoryMultiline::Joined, joined.clone()),
            ] {
                let history = if to.is_none() {
                    History::read_file_range_with_multiline(&path, from, to, mode).unwrap()
                } else {
                    History::read_file_range_with_options(
                        &path,
                        from,
                        to,
                        HistoryReadOptions {
                            multiline: mode,
                            range_policy: HistoryRangePolicy::Sushline,
                            ..Default::default()
                        },
                    )
                    .unwrap()
                };
                let actual: Vec<_> = history
                    .entries()
                    .iter()
                    .map(|entry| (entry.line().into_owned(), entry.timestamp.as_deref()))
                    .collect();
                let expected: Vec<_> = expected
                    .into_iter()
                    .map(|line| (line.to_owned(), None))
                    .collect();
                assert_eq!(actual, expected, "{from}..{to:?} {mode:?}");
            }
        }
    }
}

#[test]
fn range_policy_matches_the_pinned_gnu_readline_8_3_p6_matrix() {
    // Exact entry projections asserted by the history range probe in ci.yml,
    // not measurements against an arbitrary installed GNU version.
    use HistoryMultiline::{Joined, PerLine};
    use HistoryRangePolicy::{GnuReadline83, Sushline};
    assert_eq!(HistoryReadOptions::default().range_policy, GnuReadline83);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let check = |multiline, from, to, sushline: &[&str], gnu: &[&str]| {
        for (range_policy, expected) in [(Sushline, sushline), (GnuReadline83, gnu)] {
            let options = HistoryReadOptions {
                multiline,
                range_policy,
                ..Default::default()
            };
            let read =
                History::read_file_range_with_options(&path, from, Some(to), options).unwrap();
            let label = format!("{multiline:?} {range_policy:?} ({from},{to})");
            assert_eq!(
                read.entries().iter().map(|e| e.line()).collect::<Vec<_>>(),
                expected,
                "{label}"
            );
            if range_policy == GnuReadline83 {
                let convenience =
                    History::read_file_range_with_multiline(&path, from, Some(to), multiline)
                        .unwrap();
                assert_eq!(read.entries(), convenience.entries(), "{label}");
                // Fresh defaults carry wt=false, so default ranges stay PerLine
                // even for leading-stamped files (GNU s3); they match explicit
                // PerLine only.
                if multiline == PerLine {
                    let simple = History::read_file_range(&path, from, Some(to)).unwrap();
                    assert_eq!(read.entries(), simple.entries(), "{label}");
                }
            }
            for cap in [None, Some(1)] {
                let mut loaded = History::new();
                loaded
                    .load_file_range_with_options(&path, from, Some(to), cap, options)
                    .unwrap();
                let start = read.len().saturating_sub(cap.unwrap_or(usize::MAX));
                assert_eq!(loaded.entries(), &read.entries()[start..], "{label}");
                if range_policy == GnuReadline83 {
                    let mut convenience = History::new();
                    convenience
                        .load_file_range_with_multiline(&path, from, Some(to), cap, multiline)
                        .unwrap();
                    assert_eq!(loaded.entries(), convenience.entries(), "{label}");
                    // Fresh default loads carry wt=false and ml=0, so they stay
                    // PerLine; they match explicit PerLine only.
                    if multiline == PerLine {
                        let mut simple = History::new();
                        simple.load_file_range(&path, from, Some(to), cap).unwrap();
                        assert_eq!(loaded.entries(), simple.entries(), "{label}");
                    }
                }
            }
        }
    };

    fs::write(&path, "#1700000000\nA0\nA1\n#1700000001\nB0\nB1\nB2\n").unwrap();
    check(PerLine, 0, 3, &["A0", "A1", "B0"], &["A0", "A1", "B0"]);
    check(Joined, 0, 3, &["A0\nA1", "B0"], &["A0\nA1", "B0"]);
    check(PerLine, 0, 0, &["A0"], &[]);
    check(PerLine, 2, 2, &["B0"], &[]);
    check(PerLine, 2, 1, &["B0", "B1", "B2"], &[]);
    check(PerLine, 5, 9, &[], &[]);
    check(PerLine, 3, 9, &["B1", "B2"], &["B1", "B2"]);

    fs::write(&path, "C0\nC1\nC2\nC3\n").unwrap();
    check(Joined, 0, 3, &["C0\nC1\nC2"], &["C0\nC1\nC2"]);
    check(PerLine, 0, 0, &["C0"], &["C0"]);
    check(PerLine, 2, 2, &["C2"], &["C2"]);
    check(PerLine, 2, 1, &["C2", "C3"], &["C2"]);
    check(PerLine, 4, 9, &[], &[]);
    check(PerLine, 2, 9, &["C2", "C3"], &["C2", "C3"]);

    fs::write(&path, "A0\n#1700000000\nB0\n").unwrap();
    check(
        PerLine,
        0,
        3,
        &["A0", "#1700000000", "B0"],
        &["A0", "#1700000000", "B0"],
    );

    for (contents, joined_suffix, joined_from_blank) in [
        (
            "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
            vec!["A1", "B0\nB1"],
            vec!["A1", "B0\nB1"],
        ),
        (
            "A0\n\nA1\nB0\nB1\n",
            vec!["A1\nB0\nB1"],
            vec!["\nA1\nB0\nB1"],
        ),
    ] {
        fs::write(&path, contents).unwrap();
        for multiline in [PerLine, Joined] {
            let forward: &[&str] = if multiline == PerLine {
                &["A0", "A1"]
            } else {
                &["A0\n\nA1"]
            };
            let blank: &[&str] = if multiline == PerLine { &[] } else { &[""] };
            let suffix: &[&str] = if multiline == PerLine {
                &["A1", "B0", "B1"]
            } else {
                &joined_suffix
            };
            check(multiline, 0, 3, forward, forward);
            check(multiline, 1, 1, blank, blank);
            check(multiline, 2, 1, suffix, &["A1"]);
            let from_blank: &[&str] = if multiline == PerLine {
                suffix
            } else {
                &joined_from_blank
            };
            check(multiline, 1, 0, from_blank, blank);
            check(multiline, 1, 2, blank, blank);
        }
    }
}

#[test]
fn range_policy_does_not_change_full_file_imports_or_explicit_suffixes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    for contents in [
        "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
        "A0\n\nA1\nB0\nB1\n",
    ] {
        fs::write(&path, contents).unwrap();
        for multiline in [HistoryMultiline::PerLine, HistoryMultiline::Joined] {
            let sushline = HistoryReadOptions {
                multiline,
                range_policy: HistoryRangePolicy::Sushline,
                ..Default::default()
            };
            let gnu = HistoryReadOptions {
                multiline,
                range_policy: HistoryRangePolicy::GnuReadline83,
                ..Default::default()
            };
            assert_eq!(
                HistoryReadOptions::default().range_policy,
                HistoryRangePolicy::GnuReadline83
            );
            let full = History::read_file_with_options(&path, sushline).unwrap();
            assert_eq!(
                History::read_file_with_options(&path, gnu)
                    .unwrap()
                    .entries(),
                full.entries()
            );
            for cap in [None, Some(0), Some(1)] {
                let mut expected = History::new();
                expected.push("existing");
                let mut loaded = expected.clone();
                expected
                    .load_file_with_options(&path, cap, sushline)
                    .unwrap();
                loaded.load_file_with_options(&path, cap, gnu).unwrap();
                assert_eq!(loaded.entries(), expected.entries());
            }
            for from in [0, 1, 2, 5] {
                let expected =
                    History::read_file_range_with_options(&path, from, None, sushline).unwrap();
                let read = History::read_file_range_with_options(&path, from, None, gnu).unwrap();
                assert_eq!(read.entries(), expected.entries());
                let convenience =
                    History::read_file_range_with_multiline(&path, from, None, multiline).unwrap();
                assert_eq!(convenience.entries(), expected.entries());
            }
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
    }
}

#[test]
fn range_bounds_match_the_measured_gnu_range_call() {
    // Measured against GNU's own range call: the bounds count the file's
    // command lines and the selected lines are grouped afterwards, so a
    // range can end with a partial block. The oracle job measures the same
    // against the pinned release, and there the pinned release's own range
    // call answers and selects the same command lines.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "#1700000000\nA0\nA1\n#1700000001\nB0\nB1\nB2\n").unwrap();

    // The bounds count the command lines A0, A1 and B0: the TO bound is
    // exclusive, so B1 is outside the range. Explicit PerLine keeps the
    // per-line view; the default now joins this timestamped range (GNU s2).
    let per_line =
        History::read_file_range_with_multiline(&path, 0, Some(3), HistoryMultiline::PerLine)
            .unwrap();
    assert_eq!(
        per_line
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["A0".to_string(), "A1".to_string(), "B0".to_string()]
    );

    // The joined grouping applies to the selected lines, so the first
    // block is whole and the second one is partial.
    let joined =
        History::read_file_range_with_multiline(&path, 0, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["A0\nA1".to_string(), "B0".to_string()]
    );

    // A range that starts inside a block selects the rest of that block
    // alone, and the block that follows it as a partial one.
    let partial =
        History::read_file_range_with_multiline(&path, 1, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        partial
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["A1".to_string(), "B0".to_string()]
    );
}

#[test]
fn timestamped_range_bounds_count_blank_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n").unwrap();

    // Explicit PerLine: the default now joins timestamped ranges (GNU s2).
    let blank_only =
        History::read_file_range_with_multiline(&path, 1, Some(1), HistoryMultiline::PerLine)
            .unwrap();
    assert!(blank_only.entries().is_empty());

    let history =
        History::read_file_range_with_multiline(&path, 0, Some(3), HistoryMultiline::PerLine)
            .unwrap();
    assert_eq!(
        history
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["A0".to_string(), "A1".to_string()]
    );

    let joined =
        History::read_file_range_with_multiline(&path, 0, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["A0\n\nA1".to_string()]
    );
}

#[test]
fn joined_blank_only_ranges_preserve_one_untimestamped_entry() {
    let dir = tempfile::tempdir().unwrap();
    for (name, contents) in [
        (
            "timestamped",
            "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
        ),
        ("plain", "A0\n\nA1\nB0\nB1\n"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        for to in [1, 2] {
            let per_line = History::read_file_range_with_multiline(
                &path,
                1,
                Some(to),
                HistoryMultiline::PerLine,
            )
            .unwrap();
            assert!(per_line.entries().is_empty(), "{name}: to={to}");
            let joined = History::read_file_range_with_multiline(
                &path,
                1,
                Some(to),
                HistoryMultiline::Joined,
            )
            .unwrap();
            assert_eq!(joined.entries().len(), 1, "{name}: to={to}");
            assert!(joined.entries()[0].line_bytes.is_empty(), "{name}: to={to}");
            assert_eq!(joined.entries()[0].timestamp, None, "{name}: to={to}");
        }
    }

    let mut loaded = History::new();
    loaded
        .load_file_range_with_multiline(
            dir.path().join("timestamped"),
            1,
            Some(2),
            None,
            HistoryMultiline::Joined,
        )
        .unwrap();
    assert_eq!(loaded.entries().len(), 1);
    assert!(loaded.entries()[0].line_bytes.is_empty());
    assert_eq!(loaded.entries()[0].timestamp, None);
}

#[test]
fn timestamped_joined_ranges_do_not_create_entries_for_multiple_blanks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "#1700000000\nA0\n\n\nA1\n").unwrap();
    let joined =
        History::read_file_range_with_multiline(&path, 1, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert!(joined.entries().is_empty());
}

#[test]
fn explicit_sushline_range_edges_at_blank_physical_lines() {
    let dir = tempfile::tempdir().unwrap();
    let fixtures = [
        (
            "timestamped",
            "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
            "A1",
            vec!["A1", "B0", "B1"],
        ),
        ("plain", "C0\n\nC1\nC2\n", "C1", vec!["C1", "C2"]),
    ];

    for (name, contents, after_blank, from_blank_to_eof) in fixtures {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        let lines = |from, to| {
            History::read_file_range_with_options(
                &path,
                from,
                Some(to),
                HistoryReadOptions {
                    range_policy: HistoryRangePolicy::Sushline,
                    ..Default::default()
                },
            )
            .unwrap()
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>()
        };

        assert!(lines(1, 1).is_empty(), "{name}: equal blank-line bound");
        assert_eq!(lines(1, 3), vec![after_blank], "{name}: forward from blank");
        assert_eq!(
            lines(1, 0),
            from_blank_to_eof,
            "{name}: reversed bounds from blank"
        );
        assert_eq!(
            lines(2, 1),
            from_blank_to_eof,
            "{name}: reversed bounds ending at blank"
        );
        assert_eq!(
            lines(2, 2),
            vec![after_blank],
            "{name}: equal nonblank bound"
        );
    }
}

#[test]
fn plain_range_bounds_count_blank_lines_in_both_modes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "A0\n\nA1\nB0\nB1\n").unwrap();

    let per_line = History::read_file_range(&path, 0, Some(3)).unwrap();
    assert_eq!(
        per_line
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["A0".to_string(), "A1".to_string()]
    );

    let joined =
        History::read_file_range_with_multiline(&path, 0, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["A0\n\nA1".to_string()]
    );
}

#[test]
fn explicit_sushline_policy_keeps_equal_and_reversed_range_rules() {
    // Pinned GNU Readline 8.3-p6 returns no entries for these tested timestamped
    // equal/reversed bounds, but returns the FROM line for the tested plain
    // file bounds. Sushline retains its product rule: equal bounds select the
    // command line at FROM and a TO below FROM leaves the range open to EOF.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "#1700000000\nA0\nA1\n#1700000001\nB0\nB1\nB2\n").unwrap();

    let lines = |history: &History| -> Vec<String> {
        history
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect()
    };

    // Equal bounds select the command line at FROM under explicit Sushline
    // selection.
    let sushline = HistoryReadOptions {
        range_policy: HistoryRangePolicy::Sushline,
        ..Default::default()
    };
    let sushline_joined = HistoryReadOptions {
        multiline: HistoryMultiline::Joined,
        range_policy: HistoryRangePolicy::Sushline,
        ..Default::default()
    };
    let equal = History::read_file_range_with_options(&path, 0, Some(0), sushline).unwrap();
    assert_eq!(lines(&equal), vec!["A0".to_string()]);
    let equal = History::read_file_range_with_options(&path, 2, Some(2), sushline).unwrap();
    assert_eq!(lines(&equal), vec!["B0".to_string()]);

    // A TO below FROM leaves the range open to the end of the file under
    // explicit Sushline selection.
    let reversed = History::read_file_range_with_options(&path, 2, Some(1), sushline).unwrap();
    assert_eq!(
        lines(&reversed),
        vec!["B0".to_string(), "B1".to_string(), "B2".to_string()]
    );

    // The joined grouping applies to the selected lines, so a range that
    // starts inside a block selects the rest of that block alone.
    let joined = History::read_file_range_with_options(&path, 3, Some(3), sushline_joined).unwrap();
    assert_eq!(lines(&joined), vec!["B1".to_string()]);

    // Without timestamp records, equal bounds select FROM. The pinned GNU
    // fixture returns only C2 for reversed (2,1); Sushline retains C2 and C3.
    fs::write(&path, "C0\nC1\nC2\nC3\n").unwrap();
    let equal = History::read_file_range_with_options(&path, 0, Some(0), sushline).unwrap();
    assert_eq!(lines(&equal), vec!["C0".to_string()]);
    let equal = History::read_file_range_with_options(&path, 2, Some(2), sushline).unwrap();
    assert_eq!(lines(&equal), vec!["C2".to_string()]);
    let reversed = History::read_file_range_with_options(&path, 2, Some(1), sushline).unwrap();
    assert_eq!(lines(&reversed), vec!["C2".to_string(), "C3".to_string()]);
}

#[test]
fn ranges_beyond_eof_match_the_pinned_gnu_fixtures() {
    // The pinned GNU Readline 8.3-p6 out-of-file fixtures record these bounds;
    // FROM beyond EOF is empty, while TO beyond EOF selects the remaining
    // command lines, for both timestamped and plain files.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let lines = |history: &History| -> Vec<String> {
        history
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect()
    };

    fs::write(&path, "#1700000000\nA0\nA1\n#1700000001\nB0\nB1\nB2\n").unwrap();
    let beyond_from = History::read_file_range(&path, 5, Some(9)).unwrap();
    assert!(lines(&beyond_from).is_empty());
    // Explicit PerLine: the default now joins this timestamped range (GNU s2).
    let beyond_to =
        History::read_file_range_with_multiline(&path, 3, Some(9), HistoryMultiline::PerLine)
            .unwrap();
    assert_eq!(lines(&beyond_to), vec!["B1".to_string(), "B2".to_string()]);

    fs::write(&path, "C0\nC1\nC2\nC3\n").unwrap();
    let beyond_from = History::read_file_range(&path, 4, Some(9)).unwrap();
    assert!(lines(&beyond_from).is_empty());
    let beyond_to = History::read_file_range(&path, 2, Some(9)).unwrap();
    assert_eq!(lines(&beyond_to), vec!["C2".to_string(), "C3".to_string()]);
}

#[test]
fn range_bounds_count_physical_command_lines() {
    // FROM/TO bounds count physical command lines, including blanks; timestamp
    // records are metadata and do not count. The fixture has three nonempty
    // commands and one blank line across two timestamped blocks.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(
        &path,
        "#1700000000\nline one\n\nline two\n#1700000001\nnext\n",
    )
    .unwrap();

    // The blank is at physical line index 1, so "line two" is at range index 2.
    let second = History::read_file_range(&path, 2, Some(3)).unwrap();
    assert_eq!(
        second
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(None, "line two".to_string())]
    );

    let third = History::read_file_range(&path, 3, Some(4)).unwrap();
    assert_eq!(
        third
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#1700000001" as &[u8]), "next".to_string())]
    );

    // Equal bounds select the command line at FROM under explicit Sushline
    // selection, and a TO below FROM leaves the range open to the end of the
    // file.
    let sushline = HistoryReadOptions {
        range_policy: HistoryRangePolicy::Sushline,
        ..Default::default()
    };
    let equal = History::read_file_range_with_options(&path, 2, Some(2), sushline).unwrap();
    assert_eq!(
        equal
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(None, "line two".to_string())]
    );

    let reversed = History::read_file_range_with_options(&path, 2, Some(1), sushline).unwrap();
    assert_eq!(
        reversed
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (None, "line two".to_string()),
            (Some(b"#1700000001" as &[u8]), "next".to_string())
        ]
    );

    // The joined grouping applies to the selected lines, so the blank inside
    // the selected physical range remains inside the grouped entry.
    let joined =
        History::read_file_range_with_multiline(&path, 0, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(
            Some(b"#1700000000" as &[u8]),
            "line one\n\nline two".to_string()
        )]
    );

    let partial =
        History::read_file_range_with_multiline(&path, 1, Some(4), HistoryMultiline::Joined)
            .unwrap();
    assert_eq!(
        partial
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (None, "line two".to_string()),
            (Some(b"#1700000001" as &[u8]), "next".to_string()),
        ]
    );

    // Truncation counts all physical LF-delimited lines, including timestamps.
    History::truncate_file(&path, 1).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "next\n");
}

#[test]
fn truncates_timestamped_history_with_measured_gnu_bytes() {
    // Exact GNU History 8.3 fixtures with history_multiline_entries=0.
    let cases: &[(&[u8], usize, &[u8])] = &[
        (
            b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n",
            10,
            b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n",
        ),
        (b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n", 1, b"B1\n"),
        (
            b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n",
            2,
            b"B0\nB1\n",
        ),
        (
            b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n",
            3,
            b"#1700000001\nB0\nB1\n",
        ),
        (
            b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\n",
            4,
            b"A1\n#1700000001\nB0\nB1\n",
        ),
        (b"#1700000000\nA0\nA1\n", 1, b"A1\n"),
        (b"#1700000000\nA0\nA1\n", 2, b"A0\nA1\n"),
        (b"#1700000000\nA0\n\nB0\n", 1, b"B0\n"),
        (b"#1700000000\nA0\n\nB0\n", 2, b"\nB0\n"),
        (b"#1700000000\nA0\n#1700000001\n", 0, b""),
        (b"#1700000000\nA0\n#1700000001\n", 1, b"#1700000001\n"),
        (b"#1700000000\nA0\n#1700000001\n", 2, b"A0\n#1700000001\n"),
        (
            b"#1700000000\n#1700000001\nA0\n#1700000002\nA1\n",
            1,
            b"A1\n",
        ),
        (
            b"#1700000000\n#1700000001\nA0\n#1700000002\nA1\n",
            2,
            b"#1700000002\nA1\n",
        ),
        (b"#1700000000\nA\n#1700000001\nB", 1, b"#1700000001\nB"),
        (b"#1700000000\nA\n#1700000001\nB", 2, b"A\n#1700000001\nB"),
        (b"#1700000000\nA\n#1700000001", 1, b"A\n#1700000001"),
        (
            b"#1700000000\nA\n#1700000001",
            2,
            b"#1700000000\nA\n#1700000001",
        ),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    for &(input, limit, expected) in cases {
        fs::write(&path, input).unwrap();
        History::truncate_file(&path, limit).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            expected,
            "fixture {input:?}, limit {limit}"
        );
    }
}

#[test]
fn late_timestamp_line_is_command_text_in_an_untimestamped_file() {
    // The pinned GNU History 8.3 full-file and range probes both read this
    // input's late timestamp-looking line as command text: the first physical
    // line selects the file format.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "A0\n#1700000000\nB0\n").unwrap();

    let loaded = History::read_file(&path).unwrap();
    // Keep the full-file result available for the pinned CI comparison.
    println!("RUST_BASELINE|entry_count={}", loaded.entries().len());
    for (index, entry) in loaded.entries().iter().enumerate() {
        println!(
            "RUST_BASELINE|entry_{index}={}",
            entry.line().replace('\n', "\\n")
        );
    }
    let expected = vec![
        (None, "A0".to_string()),
        (None, "#1700000000".to_string()),
        (None, "B0".to_string()),
    ];
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        expected
    );

    let ranged = History::read_file_range(&path, 0, Some(3)).unwrap();
    assert_eq!(
        ranged
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn append_new_can_suppress_timestamp_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, "#1700000000\none\n").unwrap();

    let mut loaded = History::read_file(&path).unwrap();
    loaded.push("two");
    loaded.add_time("#1700000001");
    loaded
        .append_new_to_file_with_timestamps(&path, false)
        .unwrap();

    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "#1700000000\none\ntwo\n"
    );

    loaded.push("three");
    loaded.add_time("#1700000002");
    loaded.append_new_to_file(&path).unwrap();

    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "#1700000000\none\ntwo\nthree\n"
    );
}

#[test]
fn history_expansion_marker_matches_only_ascii() {
    let mut history = History::new();
    history.push("echo old");
    for (markers, input, expected) in [
        ("!^#", "!!", "echo old"),
        ("@^#", "@@", "echo old"),
        ("ġ^#", "!!", "!!"),
        ("ġ^#", "ġġ", "ġġ"),
    ] {
        assert_eq!(
            expand_history(
                input.as_bytes(),
                &history,
                HistoryChars::parse(markers),
                &HistoryExpansionPolicy::default(),
                |_| false,
            )
            .unwrap(),
            expected.as_bytes(),
            "markers {markers:?}, input {input:?}"
        );
    }
    assert!(
        get_history_event(
            b"!!",
            &history,
            HistoryChars::parse("ġ^#"),
            &HistoryExpansionPolicy::default(),
        )
        .is_err()
    );
}

#[test]
fn history_quick_substitution_marker_matches_only_ascii() {
    let mut history = History::new();
    history.push("echo old");
    for (markers, input, expected) in [
        ("!^#", "^old^new^", "echo new"),
        ("!#", "#old#new#", "echo new"),
        ("!ģ", "#old#new#", "#old#new#"),
        ("!ģ", "ģoldģnewģ", "ģoldģnewģ"),
    ] {
        assert_eq!(
            expand_history(
                input.as_bytes(),
                &history,
                HistoryChars::parse(markers),
                &HistoryExpansionPolicy::default(),
                |_| false,
            )
            .unwrap(),
            expected.as_bytes(),
            "markers {markers:?}, input {input:?}"
        );
    }
}

#[test]
fn history_comment_marker_matches_only_ascii() {
    let mut history = History::new();
    history.push("echo old");
    for (markers, input, expected) in [
        ("!^#", b"# !!".as_slice(), b"# !!".as_slice()),
        ("!^ģ", b"# !!", b"# echo old"),
        // A Latin-1 character must not match the same-valued raw input byte.
        ("!^£", b"\xa3 !!", b"\xa3 echo old"),
        ("!^£", "£ !!".as_bytes(), "£ echo old".as_bytes()),
    ] {
        assert_eq!(
            expand_history(
                input,
                &history,
                HistoryChars::parse(markers),
                &HistoryExpansionPolicy::default(),
                |_| false,
            )
            .unwrap(),
            expected,
            "markers {markers:?}, input {input:?}"
        );
    }
}

#[test]
fn history_expansion_supports_line_so_far_status_and_policy() {
    let mut history = History::new();
    history.push("echo alpha beta");

    assert_eq!(
        expand_history(
            b"printf !#",
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
        b"printf printf ".to_vec()
    );

    let printed = expand_history_with_status(
        b"!!:p",
        &history,
        HistoryChars::parse("!^#"),
        &HistoryExpansionPolicy::default(),
        |_| false,
    )
    .unwrap();
    assert_eq!(printed.line, b"echo alpha beta");
    assert_eq!(printed.status, HistoryExpansionStatus::PrintOnly);

    let policy = HistoryExpansionPolicy {
        quotes_inhibit_expansion: true,
        quote_state: Some(b'\''),
        ..HistoryExpansionPolicy::default()
    };
    assert_eq!(
        expand_history(b"!!", &history, HistoryChars::parse("!^#"), &policy, |_| {
            false
        },)
        .unwrap(),
        b"!!".to_vec()
    );
}

#[test]
fn history_expansion_inhibit_index_zero_matches_pinned_fixture() {
    // Paired with history_expand_probe's index-zero callback and index-one
    // control in the pinned GNU History 8.3 CI fixture.
    let mut history = History::new();
    for entry in ["echo previous", "echo a b", "echo a b"] {
        history.push(entry);
    }
    for (input, expected, status) in [
        (
            b"!!".as_slice(),
            b"!!".as_slice(),
            HistoryExpansionStatus::Unchanged,
        ),
        (
            b"x!!".as_slice(),
            b"xecho a b".as_slice(),
            HistoryExpansionStatus::Expanded,
        ),
    ] {
        let result = expand_history_with_status(
            input,
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |index| index == 0,
        )
        .unwrap();
        assert_eq!(result.line, expected, "input={input:?}");
        assert_eq!(result.status, status, "input={input:?}");
    }
}

#[test]
fn history_expansion_inherited_quote_state_matches_pinned_fixture() {
    // Paired with history_expand_probe's quote_state_single and
    // quote_state_unquoted_control fixtures in pinned GNU History 8.3 CI.
    let mut history = History::new();
    for entry in ["echo previous", "echo a b", "echo a b"] {
        history.push(entry);
    }
    for (quote_state, expected, status) in [
        (
            Some(b'\''),
            b"!!".as_slice(),
            HistoryExpansionStatus::Unchanged,
        ),
        (
            None,
            b"echo a b".as_slice(),
            HistoryExpansionStatus::Expanded,
        ),
    ] {
        let policy = HistoryExpansionPolicy {
            quotes_inhibit_expansion: true,
            quote_state,
            ..HistoryExpansionPolicy::default()
        };
        let result = expand_history_with_status(
            b"!!",
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap();
        assert_eq!(result.line, expected, "quote_state={quote_state:?}");
        assert_eq!(result.status, status, "quote_state={quote_state:?}");
    }
}

#[test]
fn bare_history_prefix_terminates_at_active_quote() {
    // Direct-library counterpart to the paired active-quote prompt fixture.
    let mut history = History::new();
    for entry in ["UNIQUEMARKER alpha", "BRACKETMATCH beta"] {
        history.push(entry);
    }
    let policy = HistoryExpansionPolicy::default();
    assert_eq!(
        expand_history(
            b"echo \"!UNIQUEMARKER\"",
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap(),
        b"echo \"UNIQUEMARKER alpha\"".to_vec()
    );

    let policy = HistoryExpansionPolicy {
        quote_state: Some(b'"'),
        ..HistoryExpansionPolicy::default()
    };
    let event = get_history_event(
        b"!UNIQUEMARKER\"",
        &history,
        HistoryChars::parse("!^#"),
        &policy,
    )
    .unwrap()
    .expect("event");
    assert_eq!(event.line, b"UNIQUEMARKER alpha");
    assert_eq!(event.next_index, 13);
}

#[test]
fn history_expansion_current_line_event_supports_shared_suffixes() {
    // Paired with the five current_line* rows in CI's history_expand_probe.
    // Local GNU 8.2 measurements are directional; pinned 8.3 CI must confirm.
    let mut history = History::new();
    history.push("echo previous");
    history.push("echo a b");
    history.push("echo a b");
    let policy = HistoryExpansionPolicy::default();
    for (input, expected) in [
        (b"printf !#".as_slice(), b"printf printf ".as_slice()),
        (
            b"echo a b !#:q".as_slice(),
            b"echo a b 'echo a b '".as_slice(),
        ),
        (b"echo a b !#:0".as_slice(), b"echo a b echo".as_slice()),
        (
            b"echo a b !#:s/a/X/".as_slice(),
            b"echo a b echo X b ".as_slice(),
        ),
        (b"echo a b !#:$".as_slice(), b"echo a b b".as_slice()),
    ] {
        let result = expand_history_with_status(
            input,
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap();
        assert_eq!(result.line, expected, "input={input:?}");
        assert_eq!(
            result.status,
            HistoryExpansionStatus::Expanded,
            "input={input:?}"
        );
    }
}

#[test]
fn history_expansion_tracks_escaped_quotes_in_context() {
    let mut history = History::new();
    history.push("echo previous");
    let policy = HistoryExpansionPolicy::default();
    let cases = [
        (
            br"echo \' !!".as_slice(),
            br"echo \' echo previous".as_slice(),
        ),
        (
            br#"echo \"'!!"#.as_slice(),
            br#"echo \"'echo previous"#.as_slice(),
        ),
        (
            br#"echo "a\"'!!"#.as_slice(),
            br#"echo "a\"'echo previous"#.as_slice(),
        ),
        (
            br"echo 'a\' !!".as_slice(),
            br"echo 'a\' echo previous".as_slice(),
        ),
    ];

    for (input, expected) in cases {
        assert_eq!(
            expand_history(input, &history, HistoryChars::parse("!^#"), &policy, |_| {
                false
            },)
            .unwrap(),
            expected,
            "input={input:?}"
        );
    }
}

#[test]
fn history_root_and_extension_modifiers_search_the_entire_selected_text() {
    let mut history = History::new();
    for (event, expected_root, expected_extension) in [
        ("a.b/c", "a", ".b/c"),
        ("foo", "foo", "foo"),
        ("foo/", "foo/", "foo/"),
        ("/", "/", "/"),
        ("echo foo", "echo foo", "echo foo"),
    ] {
        history.push(event);
        for (modifier, expected) in [
            (b"!!:r".as_slice(), expected_root.as_bytes()),
            (b"!!:e".as_slice(), expected_extension.as_bytes()),
        ] {
            assert_eq!(
                expand_history(
                    modifier,
                    &history,
                    HistoryChars::parse("!^#"),
                    &HistoryExpansionPolicy::default(),
                    |_| false,
                )
                .unwrap(),
                expected,
                "event={event:?} modifier={modifier:?}"
            );
        }
    }
}

#[test]
fn history_head_and_tail_modifiers_use_byte_string_slash_rules() {
    let mut history = History::new();
    for (event, expected_head, expected_tail) in [
        ("foo", "foo", "foo"),
        ("/foo", "", "foo"),
        ("foo/", "foo", ""),
        ("/", "", ""),
        ("a//", "a/", ""),
        ("a//b", "a/", "b"),
    ] {
        history.push(event);
        for (modifier, expected) in [
            (b"!!:h".as_slice(), expected_head.as_bytes()),
            (b"!!:t".as_slice(), expected_tail.as_bytes()),
        ] {
            assert_eq!(
                expand_history(
                    modifier,
                    &history,
                    HistoryChars::parse("!^#"),
                    &HistoryExpansionPolicy::default(),
                    |_| false,
                )
                .unwrap(),
                expected,
                "event={event:?} modifier={modifier:?}"
            );
        }
    }
}

#[test]
fn history_expansion_matches_readline_search_and_substitution_failures() {
    let mut history = History::new();
    history.push("grep needle middle needle-last tail");

    assert_eq!(
        expand_history(
            b"!?needle middle?",
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
        b"grep needle middle needle-last tail".to_vec()
    );

    history.clear();
    history.push("printf /a/b/c.txt alpha alpha beta");
    for expansion in [
        b"!!:s/missing/MISSING/".as_slice(),
        b"!!:gs/missing/MISSING/".as_slice(),
        b"!!:Gs/missing/MISSING/".as_slice(),
        b"!!:&".as_slice(),
        b"^missing^MISSING^".as_slice(),
        b"^^MISSING^".as_slice(),
    ] {
        assert_eq!(
            expand_history(
                expansion,
                &history,
                HistoryChars::parse("!^#"),
                &HistoryExpansionPolicy::default(),
                |_| false,
            ),
            Err(HistoryExpansionError::SubstitutionFailed),
            "{}",
            String::from_utf8_lossy(expansion)
        );
    }
}

#[test]
fn history_expansion_bare_percent_uses_last_matched_word() {
    let mut history = History::new();
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();

    assert_eq!(
        expand_history(b"!%", &history, histchars, &policy, |_| false),
        Err(HistoryExpansionError::EventNotFound("!%".to_string()))
    );

    history.push("alpha beta");
    history.push("gamma delta");
    for (typed, expected) in [
        ("!%", ""),
        ("!%:h", ""),
        ("!%:q", "''"),
        ("!?alpha? !%", "alpha beta alpha"),
        ("!?alpha? !%:h", "alpha beta alpha"),
        ("!?alpha? !%:q", "alpha beta 'alpha'"),
        ("!!:%", ""),
        ("!?alpha?:%", "alpha"),
    ] {
        assert_eq!(
            expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
            expected.as_bytes(),
            "{typed}"
        );
    }
}

#[test]
fn history_expansion_short_form_events_keep_colonless_suffixes_literal() {
    // Exact Bash 5.3 measurements: short forms already selected their words,
    // but ordinary events still accept colonless designators and modifiers.
    let mut history = History::new();
    history.push("alpha beta");
    history.push("gamma delta");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();

    for (typed, expected) in [
        ("!%$", "$"),
        ("!%*", "*"),
        ("!%^", "^"),
        ("!%-1", "-1"),
        ("!$*", "delta*"),
        ("!$^", "delta^"),
        ("!*$", "delta$"),
        ("!*%", "delta%"),
        ("!^*$", "delta$"),
        ("!!$", "delta"),
        ("!!*", "delta"),
        ("!%:h", ""),
        ("!$:h", "delta"),
        ("!?alpha? !%*", "alpha beta alpha*"),
    ] {
        assert_eq!(
            expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
            expected.as_bytes(),
            "{typed}"
        );
    }
}

#[test]
fn history_expansion_short_form_caret_ranges() {
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    for (entry, cases, failures) in [
        (
            "cmd a b c d",
            vec![
                ("!^-", "a b c"),
                ("!^-1", "a"),
                ("!^-2", "a b"),
                ("!^-3", "a b c"),
                ("!^-4", "a b c d"),
                ("!^-2$", "a b$"),
                ("!^-$", "a b c d"),
                ("!^-^", "a"),
                ("!^-^^", "a^"),
                ("!^-^aa", "aaa"),
                ("!^-x", "a b cx"),
                ("!^", "a"),
                ("!^*", "a b c d"),
                ("!^*$", "a b c d$"),
            ],
            vec![("!^-0", "^-0")],
        ),
        (
            "gamma delta",
            vec![("!^-", ""), ("!^-$", "delta"), ("!^-1", "delta")],
            vec![("!^-2", "^-2")],
        ),
    ] {
        let mut history = History::new();
        history.push(entry);
        for (typed, expected) in cases {
            assert_eq!(
                expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
                expected.as_bytes(),
                "{entry}: {typed}"
            );
        }
        for (typed, spec) in failures {
            assert_eq!(
                expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false),
                Err(HistoryExpansionError::BadWordSpecifier(spec.to_string())),
                "{entry}: {typed}"
            );
        }
    }

    let empty = History::new();
    assert_eq!(
        expand_history(b"!^-1", &empty, histchars, &policy, |_| false),
        Err(HistoryExpansionError::EventNotFound("!^".to_string()))
    );
}

#[test]
fn history_expansion_colon_form_caret_ranges() {
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    for (entry, cases, failures) in [
        (
            "cmd a b c d",
            vec![
                ("!!:^-", "a b c"),
                ("!!:^-1", "a"),
                ("!!:^-2", "a b"),
                ("!!:^-4", "a b c d"),
                ("!!:^-$", "a b c d"),
                ("!!:^-^", "a"),
                ("!!:^-^^", "a^"),
                ("!!:^-x", "a b cx"),
                ("!!:^-*", "a b c*"),
                ("!!:^-$x", "a b c dx"),
            ],
            vec![("!!:^-5", "^-5")],
        ),
        (
            "gamma delta",
            vec![("!!:^-", ""), ("!!:^-1", "delta"), ("!!:^-$", "delta")],
            vec![("!!:^-2", "^-2")],
        ),
    ] {
        let mut history = History::new();
        history.push(entry);
        for (typed, expected) in cases {
            assert_eq!(
                expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
                expected.as_bytes(),
                "{entry}: {typed}"
            );
        }
        for (typed, spec) in failures {
            assert_eq!(
                expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false),
                Err(HistoryExpansionError::BadWordSpecifier(spec.to_string())),
                "{entry}: {typed}"
            );
        }
    }
}

#[test]
fn history_expansion_only_allows_readline_colonless_word_designators() {
    let mut history = History::new();
    history.push("echo zero one two three");

    assert_eq!(
        expand_history(
            b"!!2",
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
        b"echo zero one two three2".to_vec()
    );
    assert_eq!(
        expand_history(
            b"!!0",
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
        b"echo zero one two three0".to_vec()
    );
    assert_eq!(
        expand_history(
            b"!!-2",
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
        b"echo zero one".to_vec()
    );
}

#[test]
fn caret_word_designator_errors_on_single_word_event() {
    let mut history = History::new();
    history.push("ls");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();

    // GNU defines `^` as word 1 with no single-word fallback (the zeroth-word
    // fallback is documented only for `$`), so `^` errors like numeric `:1`.
    for (typed, spec) in [
        (b"!!:^".as_slice(), "^"),
        (b"!!^".as_slice(), "^"),
        (b"!!:1".as_slice(), "1"),
    ] {
        let error = expand_history(typed, &history, histchars, &policy, |_| false).unwrap_err();
        assert_eq!(
            error,
            HistoryExpansionError::BadWordSpecifier(spec.to_string()),
            "{}",
            String::from_utf8_lossy(typed)
        );
        assert_eq!(error.message(), format!("{spec}: bad word specifier"));
    }

    // Documented single-word successes stay intact.
    for (typed, expected) in [
        ("!!:$", b"ls".as_slice()),
        ("!!:0", b"ls".as_slice()),
        ("!!:*", b"".as_slice()),
    ] {
        assert_eq!(
            expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
            expected.to_vec(),
            "{typed}"
        );
    }

    // Two-word control: `^`, `:1`, and `$` agree on the first argument.
    history.clear();
    history.push("echo hi");
    for typed in [b"!!:^".as_slice(), b"!!:1".as_slice(), b"!!:$".as_slice()] {
        assert_eq!(
            expand_history(typed, &history, histchars, &policy, |_| false).unwrap(),
            b"hi".to_vec(),
            "{}",
            String::from_utf8_lossy(typed)
        );
    }
}

#[test]
fn word_designator_stops_at_the_end_of_the_designator() {
    // GNU Bash 5.3 reads the designator and stops where the designator
    // ends, so the text that follows is literal: `!!:1/2` is the first word
    // with `/2` appended, and `!!:1h` keeps the letter with it.
    let mut history = History::new();
    history.push("echo zero one two three");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();

    for (typed, expected) in [
        ("!!:1/2", b"zero/2".as_slice()),
        ("!!:1.txt", b"zero.txt".as_slice()),
        ("!!:1,2", b"zero,2".as_slice()),
        ("!!:1]", b"zero]".as_slice()),
        ("!!:1=", b"zero=".as_slice()),
        ("!!:1/2/3", b"zero/2/3".as_slice()),
        ("!!:1h", b"zeroh".as_slice()),
        ("!!:1&", b"zero&".as_slice()),
    ] {
        assert_eq!(
            expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
            expected.to_vec(),
            "{typed}"
        );
    }
}

#[test]
fn word_designator_forms_select_the_words_gnu_selects() {
    // The designator forms GNU Bash 5.3 accepts, with the words it selects
    // from the entry `echo zero one two three`.
    let mut history = History::new();
    history.push("echo zero one two three");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();

    for (typed, expected) in [
        ("!!:0", b"echo".as_slice()),
        ("!!:1", b"zero".as_slice()),
        ("!!:^", b"zero".as_slice()),
        ("!!:$", b"three".as_slice()),
        ("!!:*", b"zero one two three".as_slice()),
        ("!!:1-2", b"zero one".as_slice()),
        ("!!:1-", b"zero one two".as_slice()),
        ("!!:-2", b"echo zero one".as_slice()),
        ("!!:1*", b"zero one two three".as_slice()),
        ("!!:2*", b"one two three".as_slice()),
        ("!!:0*", b"echo zero one two three".as_slice()),
        ("!!:1-$", b"zero one two three".as_slice()),
        ("!!:1-^", b"zero".as_slice()),
        ("!!:-$", b"echo zero one two three".as_slice()),
        ("!!:-^", b"echo zero".as_slice()),
    ] {
        assert_eq!(
            expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
            expected.to_vec(),
            "{typed}"
        );
    }
}

#[test]
fn history_expansion_honors_readline_backslash_inhibition() {
    let mut history = History::new();
    history.push("echo alpha");

    assert_eq!(
        expand_history(
            br"\!!",
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
        br"\!!".to_vec()
    );
    assert_eq!(
        expand_history(
            br"\\!!",
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
        br"\\echo alpha".to_vec()
    );
}

#[test]
fn history_quote_modifiers_apply_once_after_the_modifier_chain() {
    let mut history = History::new();
    history.push("echo one two");
    for (typed, expected) in [
        ("!!:q:q", b"'echo one two'".as_slice()),
        ("!!:x:x", b"'echo' 'one' 'two'".as_slice()),
        ("!!:q:x", b"'echo' 'one' 'two'".as_slice()),
        ("!!:x:q", b"'echo one two'".as_slice()),
        ("^one^new^:q:x", b"'echo' 'new' 'two'".as_slice()),
        ("^one^new^:x:q", b"'echo new two'".as_slice()),
    ] {
        assert_eq!(
            expand_history(
                typed.as_bytes(),
                &history,
                HistoryChars::parse("!^#"),
                &HistoryExpansionPolicy::default(),
                |_| false,
            )
            .unwrap(),
            expected,
            "{typed}"
        );
    }

    history.clear();
    history.push("echo /tmp/a.txt");
    for (typed, expected) in [
        ("!!:q:t", b"'a.txt'".as_slice()),
        ("!!:t:q", b"'a.txt'".as_slice()),
    ] {
        assert_eq!(
            expand_history(
                typed.as_bytes(),
                &history,
                HistoryChars::parse("!^#"),
                &HistoryExpansionPolicy::default(),
                |_| false,
            )
            .unwrap(),
            expected,
            "{typed}"
        );
    }
}

#[test]
fn history_prefix_modifiers_accept_non_substitution_modifiers() {
    let mut history = History::new();
    history.push("echo one two");
    let policy = HistoryExpansionPolicy::default();
    for (typed, expected) in [
        ("!!:gx", b"'echo' 'one' 'two'".as_slice()),
        ("!!:gq", b"'echo one two'".as_slice()),
        ("!!:Gx", b"'echo' 'one' 'two'".as_slice()),
        ("!!:ax", b"'echo' 'one' 'two'".as_slice()),
        ("!!:gx:q", b"'echo one two'".as_slice()),
        ("!!:gx:s/o/O/", b"'echO' 'One' 'twO'".as_slice()),
    ] {
        assert_eq!(
            expand_history(
                typed.as_bytes(),
                &history,
                HistoryChars::parse("!^#"),
                &policy,
                |_| false,
            )
            .unwrap(),
            expected,
            "{typed}"
        );
    }
    history.clear();
    history.push("echo foo foo");
    for (typed, expected) in [
        ("!!:Gx:s/o/O/", b"'echO' 'fOo' 'fOo'".as_slice()),
        ("!!:gx:s/o/O/", b"'echO' 'fOO' 'fOO'".as_slice()),
        ("!!:gx:s/o/O/:s/O/Q/", b"'echQ' 'fOO' 'fOO'".as_slice()),
        ("!!:Gh:s/o/O/:s/O/Q/", b"echQ fQo fQo".as_slice()),
        ("!!:Gx:s/o/O/:s/O/Q/", b"'echQ' 'fQo' 'fQo'".as_slice()),
        ("!!:Gx:s/o/x/:&", b"'echx' 'fxx' 'fxx'".as_slice()),
        ("!!:Gh:s/o/x/:&", b"echx fxx fxx".as_slice()),
        ("!!:gh:s/o/O/:s/O/Q/", b"echQ fOO fOO".as_slice()),
        // GNU keeps `g`/`a` one-shot and `G` sticky per event: a later
        // substitution sees `G` unless a global flag was still pending.
        ("!!:Gs/o/O/:s/O/Q/", b"echQ fQo fQo".as_slice()),
        ("!!:Gs/o/x/:&", b"echx fxx fxx".as_slice()),
        (
            "!!:s/o/x/ !!:G&:s/x/Q/",
            b"echx foo foo echQ fQo fQo".as_slice(),
        ),
        ("!!:s/o/x/:gx:&", b"'echx' 'fxx' 'fxx'".as_slice()),
        ("!!:s/o/x/:ax:&", b"'echx' 'fxx' 'fxx'".as_slice()),
        ("!!:as/o/O/:s/O/Q/", b"echQ fOO fOO".as_slice()),
        ("!!:gx:Gs/o/O/:s/O/Q/", b"'echQ' 'fQO' 'fQO'".as_slice()),
        ("!!:gx:Gx:s/o/O/:s/O/Q/", b"'echQ' 'fQO' 'fQO'".as_slice()),
        ("!!:Gx:gx:s/o/O/:s/O/Q/", b"'echQ' 'fQO' 'fQO'".as_slice()),
        ("!!:gs/o/O/:s/O/Q/", b"echQ fOO fOO".as_slice()),
        // `g&` has no `x` prefix, so GNU leaves the result unquoted.
        ("!!:s/o/x/:g&", b"echx fxx fxx".as_slice()),
    ] {
        assert_eq!(
            expand_history(
                typed.as_bytes(),
                &history,
                HistoryChars::parse("!^#"),
                &policy,
                |_| false,
            )
            .unwrap(),
            expected,
            "{typed}"
        );
    }
    for typed in ["!!:gp", "!!:Gp", "!!:ap"] {
        let printed = expand_history_with_status(
            typed.as_bytes(),
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap();
        assert_eq!(printed.line, b"echo foo foo", "{typed}");
        assert_eq!(printed.status, HistoryExpansionStatus::PrintOnly, "{typed}");
    }
    for typed in ["!!:gu", "!!:g"] {
        assert!(
            expand_history(
                typed.as_bytes(),
                &history,
                HistoryChars::parse("!^#"),
                &policy,
                |_| false,
            )
            .is_err(),
            "{typed}"
        );
    }
}

#[test]
fn history_x_modifier_preserves_separators_empty_fields_and_other_whitespace() {
    let mut history = History::new();
    let policy = HistoryExpansionPolicy::default();
    let histchars = HistoryChars::parse("!^#");
    let cases: &[(&[u8], &[u8], &[u8])] = &[
        (b"echo  one   two", b"!!:x", b"'echo' '' 'one' '' '' 'two'"),
        (b"  echo  one ", b"!!:x", b"'' '' 'echo' '' 'one' ''"),
        (
            b"echo\tone\t\ttwo\nlast",
            b"!!:x",
            b"'echo'\t'one'\t''\t'two'\n'last'",
        ),
        (
            b"echo\rone\x0c two\x0bone",
            b"!!:x",
            b"'echo\rone\x0c' 'two\x0bone'",
        ),
        (b"don't stop", b"!!:x", b"'don'\\''t' 'stop'"),
        (b"", b"!!:x", b"''"),
        (b"   ", b"!!:x", b"'' '' '' ''"),
        (
            b"echo  one   two",
            b"^one^new^:x",
            b"'echo' '' 'new' '' '' 'two'",
        ),
    ];

    for (entry, typed, expected) in cases {
        history.clear();
        history.push_bytes(entry.to_vec());
        assert_eq!(
            expand_history(typed, &history, histchars, &policy, |_| false).unwrap(),
            *expected,
            "entry={entry:?}, typed={typed:?}"
        );
    }
}

#[test]
fn history_expansion_preserves_quoted_history_words() {
    let mut history = History::new();
    history.push("printf \"two words\" $'ansi word' tail");

    assert_eq!(
        expand_history(
            b"!!:1",
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
        br#""two words""#.to_vec()
    );
    assert_eq!(
        expand_history(
            b"!!:2",
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
        b"$'ansi word'".to_vec()
    );
    assert_eq!(
        expand_history(
            b"!!:1:q",
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
        br#"'"two words"'"#.to_vec()
    );
    assert_eq!(
        expand_history(
            b"!!:1:x",
            &history,
            HistoryChars::parse("!^#"),
            &HistoryExpansionPolicy::default(),
            |_| false,
        )
        .unwrap(),
        b"'\"two' 'words\"'".to_vec()
    );

    history.clear();
    history
        .push("echo $foo foo=bar a@b a\\ b {a,b} $(printf hi) `printf hi` <(echo hi) >(cat) tail");
    for (typed, expected) in [
        ("!!:1", b"$foo".as_slice()),
        ("!!:2", b"foo=bar".as_slice()),
        ("!!:3", b"a@b".as_slice()),
        ("!!:4", b"a\\ b".as_slice()),
        ("!!:5", b"{a,b}".as_slice()),
        ("!!:6", b"$(printf hi)".as_slice()),
        ("!!:7", b"`printf hi`".as_slice()),
        ("!!:8", b"<(echo hi)".as_slice()),
        ("!!:9", b">(cat)".as_slice()),
    ] {
        assert_eq!(
            expand_history(
                typed.as_bytes(),
                &history,
                HistoryChars::parse("!^#"),
                &HistoryExpansionPolicy::default(),
                |_| false,
            )
            .unwrap(),
            expected.to_vec(),
            "{typed}"
        );
    }

    history.clear();
    history.push("echo arr=(one two) tail");
    for (typed, expected) in [
        ("!!:1", b"arr=".as_slice()),
        ("!!:2", b"(".as_slice()),
        ("!!:3", b"one".as_slice()),
        ("!!:4", b"two".as_slice()),
        ("!!:5", b")".as_slice()),
    ] {
        assert_eq!(
            expand_history(
                typed.as_bytes(),
                &history,
                HistoryChars::parse("!^#"),
                &HistoryExpansionPolicy::default(),
                |_| false,
            )
            .unwrap(),
            expected.to_vec(),
            "{typed}"
        );
    }

    history.clear();
    history.push("cat <in >out 2>&1 |& sed s/a/b/ && echo done");
    for (typed, expected) in [
        ("!!:1", b"<".as_slice()),
        ("!!:2", b"in".as_slice()),
        ("!!:3", b">".as_slice()),
        ("!!:4", b"out".as_slice()),
        ("!!:5", b"2>&1".as_slice()),
        ("!!:6", b"|".as_slice()),
        ("!!:7", b"&".as_slice()),
        ("!!:8", b"sed".as_slice()),
        ("!!:9", b"s/a/b/".as_slice()),
        ("!!:10", b"&&".as_slice()),
        ("!!:11", b"echo".as_slice()),
    ] {
        assert_eq!(
            expand_history(
                typed.as_bytes(),
                &history,
                HistoryChars::parse("!^#"),
                &HistoryExpansionPolicy::default(),
                |_| false,
            )
            .unwrap(),
            expected.to_vec(),
            "{typed}"
        );
    }

    history.clear();
    history.push("cmd 2>file 12>>file 3<in 4<&0 >&2 <&0 &>>file ;& ;;& <>rw");
    for (typed, expected) in [
        ("!!:1", b"2>".as_slice()),
        ("!!:2", b"file".as_slice()),
        ("!!:3", b"12>>".as_slice()),
        ("!!:4", b"file".as_slice()),
        ("!!:5", b"3<".as_slice()),
        ("!!:6", b"in".as_slice()),
        ("!!:7", b"4<&0".as_slice()),
        ("!!:8", b">&2".as_slice()),
        ("!!:9", b"<&0".as_slice()),
        ("!!:10", b"&>".as_slice()),
        ("!!:11", b">".as_slice()),
        ("!!:12", b"file".as_slice()),
        ("!!:13", b";".as_slice()),
        ("!!:14", b"&".as_slice()),
        ("!!:15", b";;".as_slice()),
        ("!!:16", b"&".as_slice()),
        ("!!:17", b"<".as_slice()),
        ("!!:18", b">".as_slice()),
        ("!!:19", b"rw".as_slice()),
    ] {
        assert_eq!(
            expand_history(
                typed.as_bytes(),
                &history,
                HistoryChars::parse("!^#"),
                &HistoryExpansionPolicy::default(),
                |_| false,
            )
            .unwrap(),
            expected.to_vec(),
            "{typed}"
        );
    }
}

#[test]
fn custom_history_word_delimiters_preserve_punctuation_fields() {
    let policy = HistoryExpansionPolicy {
        word_delimiters: b" \t\n;&()|<>,".to_vec(),
        ..HistoryExpansionPolicy::default()
    };
    // Paired with history_expand_probe's default/comma delimiter rows.
    // The selected punctuation field is a word, not a discarded separator.
    let mut history = History::new();
    history.push("echo alpha,beta gamma");
    for (selected_policy, expected) in [
        (&HistoryExpansionPolicy::default(), b"gamma".as_slice()),
        (&policy, b",".as_slice()),
    ] {
        let expanded = expand_history_with_status(
            b"!!:2",
            &history,
            HistoryChars::parse("!^#"),
            selected_policy,
            |_| false,
        )
        .unwrap();
        assert_eq!(expanded.line, expected);
        assert_eq!(expanded.status, HistoryExpansionStatus::Expanded);
    }

    for (line, expected) in [
        (
            b"echo alpha,beta gamma".as_slice(),
            vec![b"echo".as_slice(), b"alpha", b",", b"beta", b"gamma"],
        ),
        (
            b"echo alpha,,beta".as_slice(),
            vec![b"echo".as_slice(), b"alpha", b",,", b"beta"],
        ),
        (
            b"echo alpha,;beta".as_slice(),
            vec![b"echo".as_slice(), b"alpha", b",;", b"beta"],
        ),
        (
            b"echo alpha, & beta".as_slice(),
            vec![b"echo".as_slice(), b"alpha", b", & ", b"beta"],
        ),
        (
            b"echo alpha, beta".as_slice(),
            vec![b"echo".as_slice(), b"alpha", b", ", b"beta"],
        ),
        (
            b"echo alpha,beta,".as_slice(),
            vec![b"echo".as_slice(), b"alpha", b",", b"beta", b","],
        ),
        (
            b"echo 'alpha,beta' escaped\\,comma".as_slice(),
            vec![b"echo".as_slice(), b"'alpha,beta'", b"escaped\\,comma"],
        ),
        (
            b"cmd,2>&1 | echo out,".as_slice(),
            vec![
                b"cmd".as_slice(),
                b",",
                b"2>&1",
                b"|",
                b"echo",
                b"out",
                b",",
            ],
        ),
        (
            b"echo ; 2>&1".as_slice(),
            vec![b"echo".as_slice(), b";", b"2>&1"],
        ),
    ] {
        assert_eq!(
            history_tokenize(line, &policy),
            expected.into_iter().map(<[u8]>::to_vec).collect::<Vec<_>>(),
            "{}",
            String::from_utf8_lossy(line)
        );
    }

    // With punctuation as the only configured delimiter, whitespace after
    // the comma is skipped rather than absorbed into its field.
    let punctuation_only = HistoryExpansionPolicy {
        word_delimiters: b",".to_vec(),
        ..HistoryExpansionPolicy::default()
    };
    assert_eq!(
        history_tokenize(b"echo alpha, beta", &punctuation_only),
        vec![
            b"echo".to_vec(),
            b"alpha".to_vec(),
            b",".to_vec(),
            b"beta".to_vec()
        ],
    );

    let mut history = History::new();
    history.push("echo alpha,beta gamma");
    let histchars = HistoryChars::parse("!^#");
    assert_eq!(
        expand_history(b"!!:2", &history, histchars, &policy, |_| false).unwrap(),
        b",".to_vec(),
    );
    assert_eq!(
        expand_history(b"!?,?:%", &history, histchars, &policy, |_| false).unwrap(),
        b",".to_vec(),
    );
}

#[test]
fn history_tokenize_uses_gnu_history_default_whitespace_classes() {
    let policy = HistoryExpansionPolicy::default();
    for (line, expected) in [
        (
            b"echo a\x0cb".as_slice(),
            vec![b"echo".as_slice(), b"a\x0cb".as_slice()],
        ),
        (
            b"echo a\rb".as_slice(),
            vec![b"echo".as_slice(), b"a\rb".as_slice()],
        ),
        (
            b"echo a\x0bb".as_slice(),
            vec![b"echo".as_slice(), b"a\x0bb".as_slice()],
        ),
        (b"echo a b".as_slice(), vec![b"echo".as_slice(), b"a", b"b"]),
        (
            b"echo a\tb".as_slice(),
            vec![b"echo".as_slice(), b"a", b"b"],
        ),
        (
            b"echo a\nb".as_slice(),
            vec![b"echo".as_slice(), b"a", b"b"],
        ),
    ] {
        assert_eq!(
            history_tokenize(line, &policy),
            expected.into_iter().map(<[u8]>::to_vec).collect::<Vec<_>>(),
            "line={line:?}"
        );
    }

    let configurable_form_feed = HistoryExpansionPolicy {
        word_delimiters: b"\x0c".to_vec(),
        ..policy.clone()
    };
    assert_eq!(
        history_tokenize(b"echo a\x0cb", &configurable_form_feed),
        vec![
            b"echo".to_vec(),
            b"a".to_vec(),
            b"\x0c".to_vec(),
            b"b".to_vec()
        ]
    );

    let event = b"echo a\x0cb other";
    let mut history = History::new();
    history.push(std::str::from_utf8(event).unwrap());
    assert_eq!(
        expand_history(
            b"!!:1",
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap(),
        b"a\x0cb"
    );
    assert_eq!(
        history_arg_extract(1, 1, event, &policy),
        Some(b"a\x0cb".to_vec())
    );
}

#[test]
fn history_tokenize_retains_comment_looking_words() {
    let policy = HistoryExpansionPolicy::default();
    for (line, expected) in [
        (
            b"echo #comment trailing".as_slice(),
            vec![b"echo".as_slice(), b"#comment", b"trailing"],
        ),
        (
            b"#comment trailing".as_slice(),
            vec![b"#comment".as_slice(), b"trailing"],
        ),
        (
            b"echo foo#bar tail".as_slice(),
            vec![b"echo".as_slice(), b"foo#bar", b"tail"],
        ),
    ] {
        assert_eq!(
            history_tokenize(line, &policy),
            expected.into_iter().map(<[u8]>::to_vec).collect::<Vec<_>>(),
            "line={line:?}"
        );
    }

    let event = b"echo #comment trailing";
    let mut history = History::new();
    history.push(std::str::from_utf8(event).unwrap());
    assert_eq!(
        expand_history(
            b"!!:1",
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap(),
        b"#comment"
    );
    assert_eq!(
        history_arg_extract(1, 2, event, &policy),
        Some(b"#comment trailing".to_vec())
    );
}

#[test]
fn history_tokenize_splits_parameter_and_arithmetic_expansions_at_spaces() {
    let policy = HistoryExpansionPolicy::default();
    for (line, expected) in [
        (
            b"echo ${v:-a b} z".as_slice(),
            vec![b"echo".as_slice(), b"${v:-a", b"b}", b"z"],
        ),
        (
            b"echo $[1 + 2] z".as_slice(),
            vec![b"echo".as_slice(), b"$[1", b"+", b"2]", b"z"],
        ),
        (
            b"echo ${v:-${w:-a b}} z".as_slice(),
            vec![b"echo".as_slice(), b"${v:-${w:-a", b"b}}", b"z"],
        ),
        (
            b"echo $(echo a b) z".as_slice(),
            vec![b"echo".as_slice(), b"$(echo a b)", b"z"],
        ),
        (
            b"echo <(echo a b) z".as_slice(),
            vec![b"echo".as_slice(), b"<(echo a b)", b"z"],
        ),
    ] {
        assert_eq!(
            history_tokenize(line, &policy),
            expected.into_iter().map(<[u8]>::to_vec).collect::<Vec<_>>(),
            "line={line:?}"
        );
    }

    let event = b"echo ${v:-a b} z";
    let mut history = History::new();
    history.push(std::str::from_utf8(event).unwrap());
    assert_eq!(
        expand_history(
            b"!!:1",
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap(),
        b"${v:-a"
    );
    assert_eq!(
        history_arg_extract(1, 2, event, &policy),
        Some(b"${v:-a b}".to_vec())
    );
}

#[test]
fn history_tokenize_matches_gnu_nested_command_delimiter_scanning() {
    let policy = HistoryExpansionPolicy::default();
    for (line, expected) in [
        (
            br#"echo $(echo ")" a) z"#.as_slice(),
            vec![b"echo".as_slice(), br#"$(echo ")" a) z"#],
        ),
        (
            br#"echo $(echo `printf ")"` a) z"#.as_slice(),
            vec![b"echo".as_slice(), br#"$(echo `printf ")"` a) z"#],
        ),
        (
            br#"echo $(echo "a b") z"#.as_slice(),
            vec![b"echo".as_slice(), br#"$(echo "a b")"#, b"z"],
        ),
        (
            b"echo $(echo a b) z".as_slice(),
            vec![b"echo".as_slice(), b"$(echo a b)", b"z"],
        ),
        (
            b"echo <(echo a b) z".as_slice(),
            vec![b"echo".as_slice(), b"<(echo a b)", b"z"],
        ),
        (
            b"echo `echo a b` z".as_slice(),
            vec![b"echo".as_slice(), b"`echo a b`", b"z"],
        ),
    ] {
        assert_eq!(
            history_tokenize(line, &policy),
            expected.into_iter().map(<[u8]>::to_vec).collect::<Vec<_>>(),
            "line={line:?}"
        );
    }

    let event = br#"echo $(echo `printf ")"` a) z"#;
    let mut history = History::new();
    history.push(std::str::from_utf8(event).unwrap());
    assert_eq!(
        expand_history(
            b"!!:1",
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap(),
        br#"$(echo `printf ")"` a) z"#.to_vec()
    );
    assert_eq!(
        history_arg_extract(1, 1, event, &policy),
        Some(br#"$(echo `printf ")"` a) z"#.to_vec())
    );
}

#[test]
fn history_extended_glob_word_selection_matches_pinned_history_83() {
    // Pinned GNU History 8.3 keeps these unquoted, balanced forms together.
    // Quoted, escaped, command/process substitution, and arithmetic cases are
    // controls; this checks lexical word behavior, not glob expansion.
    let policy = HistoryExpansionPolicy::default();
    type LexicalCase = (&'static [u8], &'static [&'static [u8]], &'static [u8]);
    let cases: &[LexicalCase] = &[
        (b"echo @(a b) z", &[b"echo", b"@(a b)", b"z"], b"@(a b)"),
        (b"echo !(a b) z", &[b"echo", b"!(a b)", b"z"], b"!(a b)"),
        (b"echo ?(a b) z", &[b"echo", b"?(a b)", b"z"], b"?(a b)"),
        (b"echo +(a b) z", &[b"echo", b"+(a b)", b"z"], b"+(a b)"),
        (b"echo *(a b) z", &[b"echo", b"*(a b)", b"z"], b"*(a b)"),
        (
            b"echo @((a b) c) z",
            &[b"echo", b"@((a b) c)", b"z"],
            b"@((a b) c)",
        ),
        (
            b"echo '@(a b)' z",
            &[b"echo", b"'@(a b)'", b"z"],
            b"'@(a b)'",
        ),
        (
            b"echo \\@(a b) z",
            &[b"echo", b"\\@", b"(", b"a", b"b", b")", b"z"],
            b"\\@",
        ),
        (b"echo $(a b) z", &[b"echo", b"$(a b)", b"z"], b"$(a b)"),
        (b"echo <(a b) z", &[b"echo", b"<(a b)", b"z"], b"<(a b)"),
        (
            b"echo $((1 + 2)) z",
            &[b"echo", b"$((1 + 2))", b"z"],
            b"$((1 + 2))",
        ),
    ];
    for (input, expected_tokens, expected_arg) in cases {
        assert_eq!(
            history_tokenize(input, &policy),
            expected_tokens
                .iter()
                .map(|token| token.to_vec())
                .collect::<Vec<_>>(),
            "tokenization for {input:?}"
        );
        assert_eq!(
            history_arg_extract(1, 1, input, &policy).as_deref(),
            Some(*expected_arg),
            "argument extraction for {input:?}"
        );
        let mut history = History::new();
        history.push(std::str::from_utf8(input).unwrap());
        assert_eq!(
            expand_history(
                b"!!:1",
                &history,
                HistoryChars::parse("!^#"),
                &policy,
                |_| false,
            )
            .unwrap(),
            *expected_arg,
            "word-selection expansion for {input:?}"
        );
    }
}

#[test]
fn history_tokenize_keeps_here_string_redirections_together() {
    let policy = HistoryExpansionPolicy::default();
    assert_eq!(
        history_tokenize(b"echo 3<<<value", &policy),
        vec![b"echo".to_vec(), b"3<<<".to_vec(), b"value".to_vec()],
    );
    assert_eq!(
        history_tokenize(b"echo <<<value", &policy),
        vec![b"echo".to_vec(), b"<<<".to_vec(), b"value".to_vec()],
    );
    // GNU libhistory experiment 2d4373f5f4eb4578b36f89fbcbcd9cc1 keeps
    // an ampersand following the operator outside the `<<<` redirection word.
    assert_eq!(
        history_tokenize(b"echo 3<<<&1", &policy),
        vec![
            b"echo".to_vec(),
            b"3<<<".to_vec(),
            b"&".to_vec(),
            b"1".to_vec()
        ],
    );

    let mut history = History::new();
    history.push("echo 3<<<value tail");
    let histchars = HistoryChars::parse("!^#");
    for (typed, expected) in [
        ("!!:1", b"3<<<".as_slice()),
        ("!!:2", b"value".as_slice()),
        ("!!:$", b"tail".as_slice()),
    ] {
        assert_eq!(
            expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false,).unwrap(),
            expected.to_vec(),
            "{typed}"
        );
    }
    assert_eq!(
        history_arg_extract(1, 2, b"echo 3<<<value tail", &policy),
        Some(b"3<<< value".to_vec()),
    );
}

#[test]
fn history_expansion_exposes_helper_functions() {
    let policy = HistoryExpansionPolicy::default();
    let line = b"echo arr=(one two) | sed 's/ /_/g'";

    assert_eq!(
        history_tokenize(line, &policy),
        vec![
            b"echo".to_vec(),
            b"arr=".to_vec(),
            b"(".to_vec(),
            b"one".to_vec(),
            b"two".to_vec(),
            b")".to_vec(),
            b"|".to_vec(),
            b"sed".to_vec(),
            b"'s/ /_/g'".to_vec(),
        ]
    );
    assert_eq!(
        history_arg_extract(2, 5, line, &policy),
        Some(b"( one two )".to_vec())
    );
    assert_eq!(history_arg_extract(4, 2, line, &policy), None);

    let mut history = History::new();
    history.push("printf alpha beta");
    let event = get_history_event(b"!$", &history, HistoryChars::parse("!^#"), &policy)
        .unwrap()
        .expect("event");
    assert_eq!(event.line, b"beta");
    assert_eq!(event.next_index, 2);
    assert_eq!(event.matched_word, None);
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
    assert_eq!(state.offset, 0);
    assert_eq!(state.length, 2);
    assert!(state.size >= state.length);
    assert!(state.stifled);
    assert_eq!(state.max_entries, Some(2));
    assert_eq!(h.unstifle(), Some(2));
    assert!(!h.is_stifled());

    let old = h.replace(1, "THREE").unwrap();
    assert_eq!(old.line(), "three");
    assert!(h.entries()[1].modified);
    let removed = h.remove(0).unwrap();
    assert_eq!(removed.line(), "two");
    assert_eq!(h.get(0).map(|entry| entry.line()), Some("THREE".into()));
    h.clear();
    assert!(h.is_empty());
}

#[test]
fn total_bytes_counts_resident_timestamps() {
    let mut history = History::new();
    // This test accounts explicit `add_time` bytes; keep creation unstamped.
    history.set_comment_char(0);
    assert_eq!(history.total_bytes(), 0);

    // A line without timestamp counts only its own bytes.
    history.push("one");
    assert_eq!(history.total_bytes(), 3);

    // An explicitly empty timestamp adds nothing.
    assert!(history.add_time(""));
    assert_eq!(history.total_bytes(), 3);

    // An explicit timestamp adds its UTF-8 byte length.
    assert!(history.add_time("#123"));
    assert_eq!(history.total_bytes(), 3 + 4);

    // Multibyte lines count bytes, and empty timestamps stay free.
    history.push("\u{e9}");
    assert!(history.add_time(""));
    assert_eq!(history.total_bytes(), 3 + 4 + 2);

    assert!(history.add_time("#-45"));
    assert_eq!(history.total_bytes(), 3 + 4 + 2 + 4);

    // Replacement keeps the timestamp and recounts the new line.
    history.replace(0, "changed").unwrap();
    assert_eq!(history.total_bytes(), 7 + 4 + 2 + 4);

    // Removal subtracts the entry, clear returns to zero.
    history.remove(1).unwrap();
    assert_eq!(history.total_bytes(), 7 + 4);
    history.remove(0).unwrap();
    assert_eq!(history.total_bytes(), 0);
    history.push("last");
    history.clear();
    assert_eq!(history.total_bytes(), 0);

    history.push("aaa");
    history.push("bbbb");
    history.push("cc");
    assert_eq!(history.total_bytes(), 9);
    history.stifle(1);
    assert_eq!(history.entries()[0].line(), "cc");
    assert_eq!(history.total_bytes(), 2);
}
#[test]
fn set_line_bytes_preserves_metadata_and_marks_only_changed_content() {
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
    assert!(history.set_line_bytes(0, b"new timed".to_vec()));
    assert!(history.entries()[0].modified);
    assert_eq!(history.entries()[0].line_bytes, b"new timed");
    assert_eq!(
        history.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    assert_eq!(history.undo_list(0), Some(undo.as_slice()));
    assert!(!history.set_line_bytes(1, b"missing".to_vec()));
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
    assert_eq!(history.undo_list(0), Some(undo.as_slice()));
    assert_eq!(history.where_history(), 0);
    assert_eq!(history.current_history().unwrap().line_bytes, b"x\xffy");
    assert!(history.replace_bytes(1, b"missing".to_vec()).is_none());
    assert_eq!(history.where_history(), 0);
}

#[test]
fn replace_preserves_timestamps_undo_history_and_timestamped_serialization() {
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
    assert_eq!(history.undo_list(0), Some(undo.as_slice()));

    let previous = history.replace(1, "new untimed").unwrap();
    assert_eq!(previous.line_bytes, b"old untimed");
    assert_eq!(previous.timestamp, None);
    assert_eq!(history.entries()[1].timestamp, None);
    assert!(history.entries()[1].modified);

    assert!(history.replace(2, "invalid").is_none());
    assert_eq!(history.entries().len(), 2);
    assert_eq!(history.entries()[1].line_bytes, b"new untimed");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    history.write_file_with_timestamps(&path, true).unwrap();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "#1700000000\nnew timed\nnew untimed\n"
    );
}

// The pinned GNU 8.3 position fixture covers selected cases in this matrix.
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
fn supports_history_library_position_and_search_operations() {
    let mut h = History::new();
    h.push("alpha one");
    h.push("beta two");
    h.push("alpha three");
    h.reset_cursor();

    assert_eq!(h.where_history(), 3);
    assert!(h.set_pos(2));
    assert_eq!(
        h.current_history().map(|entry| entry.line()),
        Some("alpha three".into())
    );
    assert_eq!(
        h.previous_history().map(|entry| entry.line()),
        Some("beta two".into())
    );
    assert_eq!(
        h.next_history().map(|entry| entry.line()),
        Some("alpha three".into())
    );
    assert!(h.next_history().is_none());
    assert_eq!(h.where_history(), 3);
    assert!(!h.set_pos(4));

    let found = h
        .history_search_bytes(b"two", HistoryDirection::Previous)
        .expect("backward search");
    assert_eq!(found.entry_index, 1);
    assert_eq!(found.byte_offset, 5);
    assert_eq!(
        h.current_history().map(|entry| entry.line()),
        Some("beta two".into())
    );

    let prefix = h
        .history_search_prefix("alpha", HistoryDirection::Next)
        .expect("forward prefix search");
    assert_eq!(prefix.entry_index, 2);
    assert_eq!(prefix.byte_offset, 0);

    let pos = h
        .history_search_pos("one", HistoryDirection::Previous, 2)
        .expect("search from position");
    assert_eq!(pos.entry_index, 0);
    assert_eq!(pos.line_bytes, b"alpha one");
}

#[test]
fn quick_substitution_is_inhibited_by_single_quote_state() {
    let mut history = History::new();
    history.push("echo alpha");
    let histchars = HistoryChars::parse("!^#");

    // Baseline: no quote state expands, with and without trailing `^`.
    assert_eq!(
        expand_history(
            b"^alpha^beta^",
            &history,
            histchars,
            &HistoryExpansionPolicy::default(),
            |_| false
        )
        .unwrap(),
        b"echo beta".to_vec()
    );
    assert_eq!(
        expand_history(
            b"^alpha^beta",
            &history,
            histchars,
            &HistoryExpansionPolicy::default(),
            |_| false
        )
        .unwrap(),
        b"echo beta".to_vec()
    );

    // GNU Readline 8.3: single-quote state inhibits quick substitution even
    // when `quotes_inhibit_expansion` is off; the line passes through unchanged.
    for quotes_inhibit in [false, true] {
        let policy = HistoryExpansionPolicy {
            quote_state: Some(b'\''),
            quotes_inhibit_expansion: quotes_inhibit,
            ..HistoryExpansionPolicy::default()
        };
        for line in [b"^alpha^beta^".as_slice(), b"^alpha^beta".as_slice()] {
            assert_eq!(
                expand_history(line, &history, histchars, &policy, |_| false).unwrap(),
                line.to_vec(),
                "quotes_inhibit={quotes_inhibit}",
            );
        }
    }

    // The direct p6 history-library measurement is paired in
    // .github/scripts/readline-history-quick-substitution.sh.
    // Double-quote state does not inhibit quick substitution.
    let policy = HistoryExpansionPolicy {
        quote_state: Some(b'"'),
        ..HistoryExpansionPolicy::default()
    };
    assert_eq!(
        expand_history(b"^alpha^beta^", &history, histchars, &policy, |_| false).unwrap(),
        b"echo beta".to_vec()
    );
}

#[test]
fn quick_substitution_processes_suffix_modifiers_and_further_expansion() {
    // GNU treats `^old^new^` as `!!:s^old^new^`: the suffix after the closing
    // marker flows through modifier and history expansion handling.
    let mut history = History::new();
    history.push("echo old");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();

    for (typed, expected) in [
        ("^old^new^ trailing", b"echo new trailing".as_slice()),
        ("^old^new^:q trailing", b"'echo new' trailing".as_slice()),
        (
            "^old^new^:s/new/final/ trailing",
            b"echo final trailing".as_slice(),
        ),
        ("^old^new^; !!", b"echo new; echo old".as_slice()),
        (
            "^old^new^ !!:s/old/final/",
            b"echo new echo final".as_slice(),
        ),
    ] {
        assert_eq!(
            expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
            expected.to_vec(),
            "{typed}"
        );
    }

    let printed =
        expand_history_with_status(b"^old^new^:p", &history, histchars, &policy, |_| false)
            .unwrap();
    assert_eq!(printed.line, b"echo new");
    assert_eq!(printed.status, HistoryExpansionStatus::PrintOnly);

    let printed_trailing = expand_history_with_status(
        b"^old^new^:p trailing",
        &history,
        histchars,
        &policy,
        |_| false,
    )
    .unwrap();
    assert_eq!(printed_trailing.line, b"echo new trailing");
    assert_eq!(printed_trailing.status, HistoryExpansionStatus::PrintOnly);

    assert_eq!(
        expand_history(
            b"^missing^new^ trailing",
            &history,
            histchars,
            &policy,
            |_| false
        ),
        Err(HistoryExpansionError::SubstitutionFailed),
    );
}

#[test]
fn quick_substitution_honors_escaped_delimiters() {
    // GNU libhistory experiment 399d1d1b3a4a41e8a28adb79d1c13546: only a
    // backslash followed by the active quick marker escapes the delimiter and
    // emits the marker as field data; other backslashes are preserved.
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();

    let mut history = History::new();
    history.push("echo old^part");
    assert_eq!(
        expand_history(b"^old\\^part^new^", &history, histchars, &policy, |_| false).unwrap(),
        b"echo new".to_vec(),
    );

    let mut history = History::new();
    history.push("echo old");
    assert_eq!(
        expand_history(b"^old^new\\^part^", &history, histchars, &policy, |_| false).unwrap(),
        b"echo new^part".to_vec(),
    );

    // GNU libhistory experiment 2aae18ed91614a5084148ff5a7873df9 confirms
    // backslashes before ordinary bytes remain data in either field.
    let mut history = History::new();
    history.push("echo old");
    assert_eq!(
        expand_history(br"^old^new\z^", &history, histchars, &policy, |_| false).unwrap(),
        br"echo new\z".to_vec(),
    );

    let mut history = History::new();
    history.push(r"echo f\oo");
    assert_eq!(
        expand_history(br"^f\oo^BAR^", &history, histchars, &policy, |_| false).unwrap(),
        b"echo BAR".to_vec(),
    );
}

#[test]
fn quick_substitution_expands_and_escapes_replacement_ampersands() {
    // Pinned GNU History 8.3 primary fixture: quick and ordinary substitution
    // both expand `&` to the old field, while `\&` is literal; the expanded
    // replacement is also reused by a following `!!:&`.
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    let mut history = History::new();
    history.push("echo old");

    for (typed, expected) in [
        (b"^old^&tail^".as_slice(), b"echo oldtail".as_slice()),
        (b"!!:s^old^&tail^".as_slice(), b"echo oldtail".as_slice()),
        (b"^old^\\&tail^".as_slice(), b"echo &tail".as_slice()),
        (b"!!:s^old^\\&tail^".as_slice(), b"echo &tail".as_slice()),
    ] {
        assert_eq!(
            expand_history(typed, &history, histchars, &policy, |_| false).unwrap(),
            expected,
            "typed={typed:?}",
        );
    }

    let mut state = HistoryExpansionState::new();
    assert_eq!(
        expand_history_with_state(
            b"^old^&tail^",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        )
        .unwrap(),
        b"echo oldtail",
    );
    assert_eq!(
        expand_history_with_state(b"!!:&", &history, histchars, &policy, &mut state, |_| false,)
            .unwrap(),
        b"echo oldtail",
    );
}

#[test]
fn timestamped_reads_strip_leading_blanks_and_drop_blank_only_gaps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");

    // Leading blank after a timestamp is stripped like Bash.
    std::fs::write(&path, "#1700000000\n\nfoo\n#1700000001\nbar\n").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#1700000000" as &[u8]), "foo".to_string()),
            (Some(b"#1700000001" as &[u8]), "bar".to_string()),
        ]
    );
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#1700000000" as &[u8]), "foo".to_string()),
            (Some(b"#1700000001" as &[u8]), "bar".to_string()),
        ]
    );

    // A gap of only blank lines between timestamps drops the phantom entry.
    std::fs::write(&path, "#1700000000\n\n\n#1700000001\nfoo\n").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#1700000001" as &[u8]), "foo".to_string()),]
    );
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#1700000001" as &[u8]), "foo".to_string()),]
    );

    // Internal and trailing blanks are still preserved by the joined grouping.
    std::fs::write(&path, "#1700000000\nline one\n\nline two\n").unwrap();
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(joined.entries()[0].line_bytes, b"line one\n\nline two");

    // Explicit PerLine drops the blank line and splits the block; the
    // default now joins it (GNU s2).
    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(loaded.entries().len(), 2);
    assert_eq!(loaded.entries()[0].line_bytes, b"line one");
    assert_eq!(loaded.entries()[1].line_bytes, b"line two");
}

#[test]
fn ignores_unterminated_trailing_fragment_like_gnu() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");

    // Newline-terminated controls load every line.
    std::fs::write(&path, "one\ntwo\n").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["one".to_string(), "two".to_string()]
    );

    // A trailing fragment without LF is ignored; completed lines stay.
    std::fs::write(&path, "one\ntwo").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["one".to_string()]
    );

    // A single unterminated line loads nothing.
    std::fs::write(&path, "two").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert!(loaded.entries().is_empty());

    // Timestamped control keeps one entry per physical line with explicit
    // PerLine (the default now joins this fixture same-read, GNU s2).
    std::fs::write(&path, "#123\none\ntwo\n").unwrap();
    let loaded = History::read_file_with_multiline(&path, HistoryMultiline::PerLine).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![
            (Some(b"#123" as &[u8]), "one".to_string()),
            (None, "two".to_string()),
        ]
    );

    // The joined grouping joins the multiline entry.
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#123" as &[u8]), "one\ntwo".to_string()),]
    );

    // An unterminated trailing line drops out of the delimited entry.
    std::fs::write(&path, "#123\none\ntwo").unwrap();
    let loaded = History::read_file(&path).unwrap();
    assert_eq!(
        loaded
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#123" as &[u8]), "one".to_string()),]
    );
    let joined = History::read_file_with_multiline(&path, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| (entry.timestamp.as_deref(), entry.line().into_owned()))
            .collect::<Vec<_>>(),
        vec![(Some(b"#123" as &[u8]), "one".to_string()),]
    );
}

#[test]
fn remove_adjusts_append_new_boundary_for_loaded_entries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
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
fn history_expansion_retains_substring_search_and_matched_word_across_calls() {
    // GNU most-recent-search memory: `!??` reuses the previous `!?` needle,
    // `%` reuses its matched word, and empty-old `s//new/` falls back to the
    // search when no substitution precedes it. Fresh sessions fail closed.
    let mut history = History::new();
    history.push("echo alpha");
    history.push("echo beta");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();

    // Fresh one-shot `!??` fails closed instead of matching any entry.
    assert_eq!(
        expand_history(b"!??", &history, histchars, &policy, |_| false),
        Err(HistoryExpansionError::EventNotFound("!??".to_string())),
    );

    let mut state = HistoryExpansionState::new();
    // Fresh session `!??` also fails closed.
    assert_eq!(
        expand_history_with_state(b"!??", &history, histchars, &policy, &mut state, |_| false),
        Err(HistoryExpansionError::EventNotFound("!??".to_string())),
    );
    assert_eq!(
        expand_history_with_state(
            b"!?alpha?",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        )
        .unwrap(),
        b"echo alpha".to_vec(),
    );
    // Empty search reuses `alpha`, finding `echo alpha` rather than the last entry.
    assert_eq!(
        expand_history_with_state(b"!??", &history, histchars, &policy, &mut state, |_| false)
            .unwrap(),
        b"echo alpha".to_vec(),
    );
    // `%` reuses the matched word from the previous substring search.
    assert_eq!(
        expand_history_with_state(b"!:%", &history, histchars, &policy, &mut state, |_| false)
            .unwrap(),
        b"alpha".to_vec(),
    );
    // Empty-old substitution falls back to the remembered search.
    assert_eq!(
        expand_history_with_state(
            b"!1:s//OMEGA/",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        )
        .unwrap(),
        b"echo OMEGA".to_vec(),
    );
    // A failed search keeps the remembered needle for the next `!??`.
    assert_eq!(
        expand_history_with_state(
            b"!?missing?",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        ),
        Err(HistoryExpansionError::EventNotFound(
            "!?missing?".to_string()
        )),
    );
    assert_eq!(
        expand_history_with_state(b"!??", &history, histchars, &policy, &mut state, |_| false)
            .unwrap(),
        b"echo alpha".to_vec(),
    );
}

#[test]
fn history_expansion_cold_start_percent_is_empty_in_pinned_fixture() {
    // Exact pinned GNU History 8.3 fixture: seed two entries and make !:% the
    // first expansion call in a fresh stateful session.
    let mut history = History::new();
    history.push("echo alpha");
    history.push("echo beta");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    let mut state = HistoryExpansionState::new();

    let result = expand_history_with_status_with_state(
        b"!:%",
        &history,
        histchars,
        &policy,
        &mut state,
        |_| false,
    )
    .unwrap();
    assert_eq!(result.status, HistoryExpansionStatus::Expanded);
    assert_eq!(result.line, b"");
}

#[test]
fn history_expansion_percent_after_first_failed_search_is_empty_in_pinned_fixture() {
    // Exact pinned GNU History 8.3 sequence: a first failed substring search
    // leaves no matched word for the immediately following !:% designator.
    let mut history = History::new();
    history.push("echo alpha");
    history.push("echo beta");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    let mut state = HistoryExpansionState::new();

    assert_eq!(
        expand_history_with_state(
            b"!?missing?",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        ),
        Err(HistoryExpansionError::EventNotFound(
            "!?missing?".to_string()
        )),
    );
    let result = expand_history_with_status_with_state(
        b"!:%",
        &history,
        histchars,
        &policy,
        &mut state,
        |_| false,
    )
    .unwrap();
    assert_eq!(result.status, HistoryExpansionStatus::Expanded);
    assert_eq!(result.line, b"");
}

#[test]
fn history_expansion_reuses_search_after_failure_in_pinned_sequence() {
    // Pinned GNU History 8.3 primary/replica: seed once per sequence, with
    // no expansion outputs added. A fresh success→reuse session is the control.
    for failed_search in [true, false] {
        let mut history = History::new();
        history.push("echo alpha");
        history.push("echo beta");
        let histchars = HistoryChars::parse("!^#");
        let policy = HistoryExpansionPolicy::default();
        let mut state = HistoryExpansionState::new();
        let mut expand = |input: &[u8]| {
            expand_history_with_state(input, &history, histchars, &policy, &mut state, |_| false)
        };
        assert_eq!(expand(b"!?alpha?").unwrap(), b"echo alpha");
        if failed_search {
            // Rust exposes a typed error, not GNU's status/error-output pair.
            assert_eq!(
                expand(b"!?missing?"),
                Err(HistoryExpansionError::EventNotFound(
                    "!?missing?".to_string()
                )),
            );
        }
        assert_eq!(expand(b"!??").unwrap(), b"echo alpha");
    }
}

#[test]
fn history_expansion_search_memory_survives_clear_and_reseed_in_pinned_fixture() {
    // Mirrors the pinned GNU 8.3 primary/fresh-replica fixture exactly: the
    // remembered substring is used against the new entries after clear/reseed.
    let mut history = History::new();
    history.push("echo alpha");
    history.push("echo beta");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    let mut state = HistoryExpansionState::new();

    assert_eq!(
        expand_history_with_state(
            b"!?alpha?",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false
        )
        .unwrap(),
        b"echo alpha".to_vec(),
    );
    assert_eq!(history.len(), 2);
    history.clear();
    assert_eq!(history.len(), 0);
    history.push("echo alpha-new");
    history.push("echo gamma");
    assert_eq!(history.len(), 2);

    assert_eq!(
        expand_history_with_state(b"!??", &history, histchars, &policy, &mut state, |_| false)
            .unwrap(),
        b"echo alpha-new".to_vec(),
    );
}

#[test]
fn history_expansion_percent_reuses_matched_word_after_clear_and_reseed_in_pinned_fixture() {
    // Exact pinned GNU History 8.3 fixture: the matched word remains `alpha`
    // across clearing and reseeding, so !:% does not select from the new list.
    let mut history = History::new();
    history.push("echo alpha");
    history.push("echo beta");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    let mut state = HistoryExpansionState::new();

    let matched = expand_history_with_status_with_state(
        b"!?alpha?",
        &history,
        histchars,
        &policy,
        &mut state,
        |_| false,
    )
    .unwrap();
    assert_eq!(matched.status, HistoryExpansionStatus::Expanded);
    assert_eq!(matched.line, b"echo alpha");
    assert_eq!(history.len(), 2);
    history.clear();
    assert_eq!(history.len(), 0);
    history.push("echo alpha-new");
    history.push("echo gamma");
    assert_eq!(history.len(), 2);

    let percent = expand_history_with_status_with_state(
        b"!:%",
        &history,
        histchars,
        &policy,
        &mut state,
        |_| false,
    )
    .unwrap();
    assert_eq!(percent.status, HistoryExpansionStatus::Expanded);
    assert_eq!(percent.line, b"alpha");
}

#[test]
fn history_expansion_empty_old_substitution_after_first_failed_search_fails_in_pinned_fixture() {
    // The pinned GNU History 8.3 fixture starts with a failed first search,
    // then adds the matching event before trying empty-old substitution.
    let mut history = History::new();
    history.push("echo alpha");
    history.push("echo beta");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    let mut state = HistoryExpansionState::new();

    let failed_search = expand_history_with_status_with_state(
        b"!?gamma?",
        &history,
        histchars,
        &policy,
        &mut state,
        |_| false,
    );
    assert!(matches!(
        failed_search,
        Err(HistoryExpansionError::EventNotFound(message)) if message == "!?gamma?"
    ));
    assert_eq!(history.len(), 2);
    history.push("echo gamma-new");
    assert_eq!(history.len(), 3);
    assert_eq!(history.entries()[2].line_bytes, b"echo gamma-new");

    assert!(matches!(
        expand_history_with_status_with_state(
            b"!-1:s//OMEGA/",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        ),
        Err(HistoryExpansionError::SubstitutionFailed)
    ));
}

#[test]
fn history_expansion_empty_old_substitution_uses_search_after_clear_and_reseed_in_pinned_fixture() {
    // Exact pinned GNU History 8.3 sequence: the empty old substitution uses
    // the preceding `alpha` search after history is cleared and reseeded.
    let mut history = History::new();
    history.push("echo alpha");
    history.push("echo beta");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    let mut state = HistoryExpansionState::new();

    let matched = expand_history_with_status_with_state(
        b"!?alpha?",
        &history,
        histchars,
        &policy,
        &mut state,
        |_| false,
    )
    .unwrap();
    assert_eq!(matched.status, HistoryExpansionStatus::Expanded);
    assert_eq!(matched.line, b"echo alpha");
    assert_eq!(history.len(), 2);
    history.clear();
    assert_eq!(history.len(), 0);
    history.push("echo alpha-new");
    history.push("echo gamma");
    assert_eq!(history.len(), 2);

    let substitution = expand_history_with_status_with_state(
        b"!-2:s//OMEGA/",
        &history,
        histchars,
        &policy,
        &mut state,
        |_| false,
    )
    .unwrap();
    assert_eq!(substitution.status, HistoryExpansionStatus::Expanded);
    assert_eq!(substitution.line, b"echo OMEGA-new");
}

#[test]
fn history_expansion_percent_reuses_matched_word_after_failed_search_in_pinned_fixture() {
    // Exact pinned GNU 8.3 sequence: the `%` expansion immediately follows a
    // failed substring search in the same stateful session.
    let mut history = History::new();
    history.push("echo alpha");
    history.push("echo beta");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    let mut state = HistoryExpansionState::new();

    assert_eq!(
        expand_history_with_state(
            b"!?alpha?",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false
        )
        .unwrap(),
        b"echo alpha".to_vec(),
    );
    assert_eq!(
        expand_history_with_state(
            b"!?missing?",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        ),
        Err(HistoryExpansionError::EventNotFound(
            "!?missing?".to_string()
        )),
    );
    assert_eq!(
        expand_history_with_state(b"!:%", &history, histchars, &policy, &mut state, |_| false)
            .unwrap(),
        b"alpha".to_vec(),
    );
}

#[test]
fn history_expansion_selects_percent_word_by_match_position() {
    // GNU selects `%` from the substring match offset, so a needle spanning
    // word boundaries still yields the word holding the match start. The
    // backwards-search occurrence choice is retained: a repeated needle
    // yields the later word, so forward iteration would be wrong here.
    let mut history = History::new();
    history.push("echo alpha-first alpha-last");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    let mut state = HistoryExpansionState::new();

    assert_eq!(
        expand_history_with_state(
            b"!?alpha-first alpha?:%",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        )
        .unwrap(),
        b"alpha-first".to_vec(),
    );
    // `%` reuses the stored match-position word on the next call.
    assert_eq!(
        expand_history_with_state(b"!:%", &history, histchars, &policy, &mut state, |_| false)
            .unwrap(),
        b"alpha-first".to_vec(),
    );
    assert_eq!(
        expand_history_with_state(
            b"!?echo alpha?:%",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        )
        .unwrap(),
        b"echo".to_vec(),
    );
    // Repeated-needle control: `alpha` occurs in both words and the later
    // word wins, matching GNU backwards search.
    assert_eq!(
        expand_history_with_state(
            b"!?alpha?:%",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        )
        .unwrap(),
        b"alpha-last".to_vec(),
    );
    // One-shot calls without session state behave the same per call.
    assert_eq!(
        expand_history(
            b"!?alpha-first alpha?:%",
            &history,
            histchars,
            &policy,
            |_| false
        )
        .unwrap(),
        b"alpha-first".to_vec(),
    );
}

#[test]
fn history_expansion_scans_event_prefixes_by_delimiters() {
    // GNU scans a `!string` prefix until a delimiter: dots, slashes, and
    // most punctuation belong to the prefix, while a dash terminates it.
    let mut history = History::new();
    history.push("foo wrong");
    history.push("foo.bar correct");
    history.push("./tool local");
    history.push("/usr/bin/tool absolute");
    history.push("foo/bar slash");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    for (typed, expected) in [
        ("!foo.bar", "foo.bar correct"),
        ("!./tool", "./tool local"),
        ("!/usr/bin/tool", "/usr/bin/tool absolute"),
        ("!foo/bar", "foo/bar slash"),
    ] {
        assert_eq!(
            expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
            expected.as_bytes().to_vec(),
            "{typed}"
        );
    }

    // A dash terminates the prefix: `!foo` selects the event while `-`
    // applies the all-but-last-word range and `bar` stays literal.
    let mut dashed = History::new();
    dashed.push("foo wrong");
    assert_eq!(
        expand_history(b"!foo-bar", &dashed, histchars, &policy, |_| false).unwrap(),
        b"foobar".to_vec(),
    );
    // Dash without digits is not a relative event; GNU reports the token.
    assert_eq!(
        expand_history(b"!-bar", &dashed, histchars, &policy, |_| false),
        Err(HistoryExpansionError::EventNotFound("!-bar".to_string())),
    );

    // Shell metacharacters terminate the prefix: the event expands and
    // the metacharacter with the rest stays literal.
    let mut plain = History::new();
    plain.push("foo wrong");
    for (typed, expected) in [
        ("!foo;bar", "foo wrong;bar"),
        ("!foo&bar", "foo wrong&bar"),
        ("!foo|bar", "foo wrong|bar"),
        ("!foo<in", "foo wrong<in"),
        ("!foo>out", "foo wrong>out"),
        ("!foo(bar", "foo wrong(bar"),
        ("!foo)bar", "foo wrong)bar"),
    ] {
        assert_eq!(
            expand_history(typed.as_bytes(), &plain, histchars, &policy, |_| false).unwrap(),
            expected.as_bytes().to_vec(),
            "{typed}"
        );
    }

    // Open-ended ranges select nothing on single-word entries like GNU.
    let mut single = History::new();
    single.push("abcd");
    assert_eq!(
        expand_history(b"!ab-cd", &single, histchars, &policy, |_| false).unwrap(),
        b"cd".to_vec(),
    );
    assert_eq!(
        expand_history(b"!!:0-", &single, histchars, &policy, |_| false).unwrap(),
        b"".to_vec(),
    );
}

#[test]
fn history_expansion_consults_search_delimiters_for_string_prefixes() {
    // Pinned GNU History 8.3 `history_expand_probe` asserts the four
    // `search_delimiters_*` rows in `.github/workflows/ci.yml`. An
    // empty/default set mirrors GNU's NULL; dot terminates only `!string`
    // prefixes, not `!?` needles.
    let mut history = History::new();
    history.push("foo wrong");
    history.push("foo.bar correct");
    history.push("foobar");
    history.push("foo.bar qux");
    let histchars = HistoryChars::parse("!^#");
    let custom = HistoryExpansionPolicy {
        search_delimiters: b".".to_vec(),
        ..HistoryExpansionPolicy::default()
    };
    let empty = HistoryExpansionPolicy {
        search_delimiters: Vec::new(),
        ..HistoryExpansionPolicy::default()
    };
    for (input, policy, expected) in [
        (b"!foo.bar".as_slice(), &empty, b"foo.bar qux".as_slice()),
        (b"!foo.bar", &custom, b"foo.bar qux.bar"),
        (b"!?bar", &empty, b"foo.bar qux"),
        (b"!?bar", &custom, b"foo.bar qux"),
    ] {
        let result =
            expand_history_with_status(input, &history, histchars, policy, |_| false).unwrap();
        assert_eq!(result.line, expected, "input={input:?}");
        assert_eq!(result.status, HistoryExpansionStatus::Expanded);
    }
    // Retain the closed-needle controls beyond the four direct GNU fixtures.
    for policy in [&custom, &empty] {
        assert_eq!(
            expand_history(b"!?bar?", &history, histchars, policy, |_| false).unwrap(),
            b"foo.bar qux".to_vec(),
        );
    }
}

#[test]
fn history_expansion_scans_omitted_question_needle_to_end_of_line() {
    // Without a closing `?`, GNU scans the needle to the end of the line:
    // spaces, colons, and semicolons belong to the needle, so no
    // word-designator or modifier split follows for the event.
    let mut first = History::new();
    for entry in [
        "foobar",
        "foo-bar baz",
        "foo.bar qux",
        "foo/bar qux",
        "foo\"bar qux",
        "foo'bar qux",
        "myprog arg1 arg2",
    ] {
        first.push(entry);
    }
    let mut second = History::new();
    second.push("alpha beta");
    second.push("gamma delta here");
    second.push("/usr/local/bin/tool arg");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    for (history, typed, expected) in [
        (&first, "!?arg1", "myprog arg1 arg2"),
        (&second, "!?delta?:p", "gamma delta here"),
        (&second, "!?delta here", "gamma delta here"),
        (&second, "!?delta? here", "gamma delta here here"),
        (&second, "!?gamma delta", "gamma delta here"),
        (&second, "!?gamma delta? extra", "gamma delta here extra"),
    ] {
        assert_eq!(
            expand_history(typed.as_bytes(), history, histchars, &policy, |_| false).unwrap(),
            expected.as_bytes().to_vec(),
            "{typed}"
        );
    }
    for (history, typed, needle) in [
        (&first, "!?arg1 qux", "arg1 qux"),
        (&first, "!?arg1:qux", "arg1:qux"),
        (&first, "!?arg1;qux", "arg1;qux"),
        (&second, "!?delta:p", "delta:p"),
    ] {
        assert_eq!(
            expand_history(typed.as_bytes(), history, histchars, &policy, |_| false),
            Err(HistoryExpansionError::EventNotFound(format!("!?{needle}?"))),
            "{typed}"
        );
    }
}

#[test]
fn history_expansion_terminates_substring_needle_at_newline() {
    // GNU terminates a `!?` needle at a newline or closing `?`: a later `?`
    // after the newline is literal suffix, not the delimiter.
    let mut history = History::new();
    history.push("echo alpha");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();

    for (typed, next_index, expected) in [
        ("!?alpha\nTAIL", 7, "echo alpha\nTAIL"),
        ("!?alpha\nTAIL?", 7, "echo alpha\nTAIL?"),
        ("!?alpha?\nTAIL", 8, "echo alpha\nTAIL"),
    ] {
        let event = get_history_event(typed.as_bytes(), &history, histchars, &policy)
            .expect("event parse")
            .expect("event found");
        assert_eq!(event.next_index, next_index, "{typed:?}");
        assert_eq!(event.line, b"echo alpha".to_vec(), "{typed:?}");
        assert_eq!(
            expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
            expected.as_bytes().to_vec(),
            "{typed:?}"
        );
    }
}

#[test]
fn history_expansion_retains_substitution_memory_across_calls() {
    // GNU History-library memory (`subst_lhs`/`subst_rhs`): `&` repeats the
    // previous substitution and empty-old reuses it across expansion calls.
    let mut history = History::new();
    history.push("echo alpha beta alpha");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    let mut state = HistoryExpansionState::new();

    // Fresh single-call `&` fails closed without a prior substitution.
    assert_eq!(
        expand_history(b"!!:&", &history, histchars, &policy, |_| false),
        Err(HistoryExpansionError::SubstitutionFailed),
    );

    assert_eq!(
        expand_history_with_state(
            b"!!:s/alpha/OMEGA/",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        )
        .unwrap(),
        b"echo OMEGA beta alpha".to_vec(),
    );
    // `&` repeats the remembered substitution on the same event line.
    assert_eq!(
        expand_history_with_state(b"!!:&", &history, histchars, &policy, &mut state, |_| false)
            .unwrap(),
        b"echo OMEGA beta alpha".to_vec(),
    );
    // Empty-old reuses the remembered old with a new replacement.
    assert_eq!(
        expand_history_with_state(
            b"!!:s//Z/",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        )
        .unwrap(),
        b"echo Z beta alpha".to_vec(),
    );
    // A failed parsed substitution replaces memory (GNU comparison
    // `e1f2e9a262794e4ca618bdda1bc91242`): later `&` and empty-old reuse the
    // failed pair and fail instead of retaining stale state.
    assert_eq!(
        expand_history_with_state(
            b"!!:s/missing/MISSING/",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        ),
        Err(HistoryExpansionError::SubstitutionFailed),
    );
    assert_eq!(
        expand_history_with_state(b"!!:&", &history, histchars, &policy, &mut state, |_| false),
        Err(HistoryExpansionError::SubstitutionFailed),
    );
    assert_eq!(
        expand_history_with_state(
            b"!!:s//Z/",
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        ),
        Err(HistoryExpansionError::SubstitutionFailed),
    );

    // Quick substitution seeds the same session memory for a later `&`.
    let mut quick_state = HistoryExpansionState::new();
    assert_eq!(
        expand_history_with_status_with_state(
            b"^alpha^OMEGA^",
            &history,
            histchars,
            &policy,
            &mut quick_state,
            |_| false,
        )
        .unwrap()
        .line,
        b"echo OMEGA beta alpha".to_vec(),
    );
    assert_eq!(
        expand_history_with_state(
            b"!!:&",
            &history,
            histchars,
            &policy,
            &mut quick_state,
            |_| false
        )
        .unwrap(),
        b"echo OMEGA beta alpha".to_vec(),
    );
}

#[test]
fn history_expansion_failed_substitution_replaces_memory() {
    // GNU comparisons `e1f2e9a262794e4ca618bdda1bc91242` and
    // `167300f533954bbfb7f55dfb77cfd585`: a parsed ordinary (`:s`), global
    // (`:gs`/`:as`), per-word (`:Gs`), or leading quick
    // substitution is remembered before replacement is attempted, so a
    // no-match failure replaces stale state and later `&`/empty-old fail.
    let mut history = History::new();
    history.push("echo alpha beta alpha");
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();

    for failed in [
        b"!!:s/missing/MISSING/".as_slice(),
        b"!!:gs/missing/MISSING/".as_slice(),
        b"!!:as/missing/MISSING/".as_slice(),
        b"!!:Gs/missing/MISSING/".as_slice(),
    ] {
        let mut state = HistoryExpansionState::new();
        assert_eq!(
            expand_history_with_state(
                b"!!:s/alpha/OMEGA/",
                &history,
                histchars,
                &policy,
                &mut state,
                |_| false,
            )
            .unwrap(),
            b"echo OMEGA beta alpha".to_vec(),
            "{}",
            String::from_utf8_lossy(failed),
        );
        assert_eq!(
            expand_history_with_state(failed, &history, histchars, &policy, &mut state, |_| false),
            Err(HistoryExpansionError::SubstitutionFailed),
            "{}",
            String::from_utf8_lossy(failed),
        );
        assert_eq!(
            expand_history_with_state(b"!!:&", &history, histchars, &policy, &mut state, |_| false),
            Err(HistoryExpansionError::SubstitutionFailed),
            "{}",
            String::from_utf8_lossy(failed),
        );
        assert_eq!(
            expand_history_with_state(
                b"!!:s//Z/",
                &history,
                histchars,
                &policy,
                &mut state,
                |_| false
            ),
            Err(HistoryExpansionError::SubstitutionFailed),
            "{}",
            String::from_utf8_lossy(failed),
        );
    }

    // Leading quick substitution participates in the same lifecycle.
    let mut quick_state = HistoryExpansionState::new();
    assert_eq!(
        expand_history_with_state(
            b"!!:s/alpha/OMEGA/",
            &history,
            histchars,
            &policy,
            &mut quick_state,
            |_| false,
        )
        .unwrap(),
        b"echo OMEGA beta alpha".to_vec(),
    );
    assert_eq!(
        expand_history_with_state(
            b"^missing^MISSING^",
            &history,
            histchars,
            &policy,
            &mut quick_state,
            |_| false,
        ),
        Err(HistoryExpansionError::SubstitutionFailed),
    );
    assert_eq!(
        expand_history_with_state(
            b"!!:&",
            &history,
            histchars,
            &policy,
            &mut quick_state,
            |_| false
        ),
        Err(HistoryExpansionError::SubstitutionFailed),
    );
    assert_eq!(
        expand_history_with_state(
            b"!!:s//Z/",
            &history,
            histchars,
            &policy,
            &mut quick_state,
            |_| false
        ),
        Err(HistoryExpansionError::SubstitutionFailed),
    );
}

#[test]
fn history_expansion_preserves_backslashes_before_ordinary_bytes() {
    // GNU libhistory.so.8: with slash and colon delimiters, only
    // `\<delimiter>` escapes the delimiter; only replacement-side `\&`
    // is a literal ampersand. Other backslashes (including doubled ones) are
    // preserved, while bare replacement `&` still expands the old text.
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    let expand = |event: &[u8], expansion: &[u8]| {
        let mut history = History::new();
        history.push(std::str::from_utf8(event).unwrap());
        expand_history(expansion, &history, histchars, &policy, |_| false)
    };

    // Replacement `\z` and `\q` preserve the slash.
    assert_eq!(
        expand(b"echo foo", b"!!:s/foo/\\z/").unwrap(),
        b"echo \\z".to_vec(),
    );
    assert_eq!(
        expand(b"echo foo", b"!!:s/foo/\\q/").unwrap(),
        b"echo \\q".to_vec(),
    );
    // `\\z` preserves both slashes.
    assert_eq!(
        expand(b"echo foo", b"!!:s/foo/\\\\z/").unwrap(),
        b"echo \\\\z".to_vec(),
    );
    // Replacement `\&` is a literal `&`; bare `&` expands the old text.
    assert_eq!(
        expand(b"echo foo", b"!!:s/foo/\\&/").unwrap(),
        b"echo &".to_vec(),
    );
    assert_eq!(
        expand(b"echo foo", b"!!:s/foo/&/").unwrap(),
        b"echo foo".to_vec(),
    );
    assert_eq!(
        expand(b"echo foo", b"!!:s/foo/[&]/").unwrap(),
        b"echo [foo]".to_vec(),
    );
    assert_eq!(
        expand(b"echo foo", b"!!:s/foo/[\\&]/").unwrap(),
        b"echo [&]".to_vec(),
    );
    // Escaped delimiter is literal delimiter data in either field.
    assert_eq!(
        expand(b"echo a/b", b"!!:s/a\\/b/X/").unwrap(),
        b"echo X".to_vec(),
    );
    assert_eq!(
        expand(b"echo foo", b"!!:s/foo/a\\/b/").unwrap(),
        b"echo a/b".to_vec(),
    );
    // Only the active delimiter is special: with `:` delimiters a backslash
    // before `/` is preserved, and with `/` delimiters one before `:` is.
    assert_eq!(
        expand(b"echo foo", b"!!:s:foo:\\/:").unwrap(),
        b"echo \\/".to_vec(),
    );
    assert_eq!(
        expand(b"echo foo", b"!!:s/foo/\\:/").unwrap(),
        b"echo \\:".to_vec(),
    );
    // An escaped active colon stays data, and a backslash can itself be the delimiter.
    assert_eq!(
        expand(b"echo foo", b"!!:s:foo:\\::").unwrap(),
        b"echo :".to_vec(),
    );
    assert_eq!(
        expand(b"echo foo", b"!!:s\\foo\\X\\").unwrap(),
        b"echo X".to_vec(),
    );
    // Search-side ordinary escapes are preserved: `f\oo` matches a literal
    // backslash entry, not `foo`.
    assert_eq!(
        expand(b"echo f\\oo", b"!!:s/f\\oo/BAR/").unwrap(),
        b"echo BAR".to_vec(),
    );
    assert_eq!(
        expand(b"echo foo", b"!!:s/f\\oo/BAR/"),
        Err(HistoryExpansionError::SubstitutionFailed),
    );
    // Search-side `\&` is ordinary and preserved, not a literal `&`.
    assert_eq!(
        expand(b"echo a&b", b"!!:s/\\&/X/"),
        Err(HistoryExpansionError::SubstitutionFailed),
    );
    assert_eq!(
        expand(b"echo a\\&b", b"!!:s/\\&/X/").unwrap(),
        b"echo aXb".to_vec(),
    );
}

#[test]
fn joined_grouping_joins_plain_command_lines() {
    // Plain command lines form one entry in joined mode.
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain");
    fs::write(&plain, "C0\nC1\nC2\nC3\n").unwrap();
    let joined = History::read_file_with_multiline(&plain, HistoryMultiline::Joined).unwrap();
    assert_eq!(
        joined
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>(),
        vec!["C0\nC1\nC2\nC3".to_string()]
    );
}

#[test]
fn history_expansion_answers_match_the_measured_c_library() {
    // Event and word designators, modifiers, substitutions, relative events,
    // and quick substitution were measured against installed GNU History 8.2.
    // Selected outputs are also recorded and asserted against pinned GNU
    // History 8.3 by the direct-library oracle step; that probe covers the
    // exact open-single-quote input below as well.
    let mut history = History::new();
    history.push("echo previous");
    history.push("echo a b");
    history.push("echo a b");
    let policy = HistoryExpansionPolicy::default();
    for (input, expected) in [
        ("!!", "echo a b"),
        ("!$", "b"),
        ("!:0", "echo"),
        ("!!:h", "echo a b"),
        ("!!:t", "echo a b"),
        ("!!:r", "echo a b"),
        ("!!:e", "echo a b"),
        ("!!:q", "'echo a b'"),
        ("!!:p", "echo a b"),
        ("!!:x", "'echo' 'a' 'b'"),
        ("!!:s/b/B/", "echo a B"),
        ("!-2", "echo a b"),
        ("^a^A^ trailing", "echo A b trailing"),
        ("echo ^a^b", "echo ^a^b"),
    ] {
        assert_eq!(
            expand_history(
                input.as_bytes(),
                &history,
                HistoryChars::parse("!^#"),
                &policy,
                |_| false,
            )
            .unwrap(),
            expected.as_bytes(),
            "input={input:?}"
        );
    }
    // The library rejects the modifiers it does not know and reports the
    // event it cannot find; this library rejects them too.
    // Pinned GNU History 8.3 returns this exact diagnostic for the
    // unrecognized `:u` modifier.
    let unknown_modifier = expand_history(
        b"!!:u",
        &history,
        HistoryChars::parse("!^#"),
        &policy,
        |_| false,
    )
    .unwrap_err();
    assert_eq!(
        unknown_modifier,
        HistoryExpansionError::UnrecognizedHistoryModifier("u".to_string())
    );
    assert_eq!(
        unknown_modifier.message(),
        "u: unrecognized history modifier"
    );
    assert_eq!(
        expand_history(
            b"!nonexistent",
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        ),
        Err(HistoryExpansionError::EventNotFound(
            "!nonexistent".to_string()
        ))
    );
    // The pinned GNU History 8.3 artifact distinguishes status 0 (no
    // expansion), status 1 (event expansion), and status 2 (print-only).
    for (input, expected, status) in [
        (
            b"echo ^a^b".as_slice(),
            b"echo ^a^b".as_slice(),
            HistoryExpansionStatus::Unchanged,
        ),
        (
            b"!!".as_slice(),
            b"echo a b".as_slice(),
            HistoryExpansionStatus::Expanded,
        ),
        (
            b"!!:p".as_slice(),
            b"echo a b".as_slice(),
            HistoryExpansionStatus::PrintOnly,
        ),
        (
            b"^a^A^ trailing".as_slice(),
            b"echo A b trailing".as_slice(),
            HistoryExpansionStatus::Expanded,
        ),
    ] {
        let result = expand_history_with_status(
            input,
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap();
        assert_eq!(result.line, expected, "input={input:?}");
        assert_eq!(result.status, status, "input={input:?}");
    }

    // Pinned GNU History 8.3 reports status 1 and bytes `echo 'echo a b`
    // for this direct-library input with the latest event seeded above.
    assert_eq!(
        expand_history(
            b"echo '!!",
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap(),
        b"echo 'echo a b"
    );
    let inhibited_policy = HistoryExpansionPolicy {
        quotes_inhibit_expansion: true,
        ..policy.clone()
    };
    assert_eq!(
        expand_history(
            b"echo '!!",
            &history,
            HistoryChars::parse("!^#"),
            &inhibited_policy,
            |_| false,
        )
        .unwrap(),
        b"echo '!!"
    );
}

#[test]
fn explicit_sushline_joined_range_edges_at_blank_physical_lines() {
    let dir = tempfile::tempdir().unwrap();
    let fixtures = [
        (
            "timestamped",
            "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
            vec!["A1", "B0\nB1"],
        ),
        ("plain", "A0\n\nA1\nB0\nB1\n", vec!["A1\nB0\nB1"]),
    ];

    for (name, contents, reversed_to_eof) in fixtures {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        let lines = |from, to| {
            History::read_file_range_with_options(
                &path,
                from,
                Some(to),
                HistoryReadOptions {
                    multiline: HistoryMultiline::Joined,
                    range_policy: HistoryRangePolicy::Sushline,
                    ..Default::default()
                },
            )
            .unwrap()
            .entries()
            .iter()
            .map(|entry| entry.line().into_owned())
            .collect::<Vec<_>>()
        };

        let blank = vec![""];
        assert_eq!(lines(1, 1), blank, "{name}: equal blank-line bound");
        assert_eq!(lines(1, 2), blank, "{name}: exclusive TO leaves blank only");
        assert_eq!(lines(2, 1), reversed_to_eof, "{name}: TO blank");
        let from_blank = if name == "plain" {
            vec!["\nA1\nB0\nB1"]
        } else {
            reversed_to_eof
        };
        assert_eq!(lines(1, 0), from_blank, "{name}: FROM blank");
    }
}

#[test]
fn full_file_blank_line_modes_preserve_current_grouping_policy() {
    let dir = tempfile::tempdir().unwrap();
    let fixtures = [
        (
            "timestamped",
            "#1700000000\n\nA\n#1700000001\n\n\n#1700000002\nB\n\n",
            vec!["A", "B"],
            vec!["A", "B\n"],
        ),
        (
            "plain",
            "\nA\n\n\nB\n\n\nC\n\n",
            vec!["A", "B", "C"],
            vec!["\nA\n\n\nB\n\n\nC\n"],
        ),
    ];

    for (name, contents, per_line, joined) in fixtures {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        for (mode, expected) in [
            (HistoryMultiline::PerLine, per_line),
            (HistoryMultiline::Joined, joined),
        ] {
            let history = History::read_file_with_multiline(&path, mode).unwrap();
            let lines = history
                .entries()
                .iter()
                .map(|entry| entry.line().into_owned())
                .collect::<Vec<_>>();
            assert_eq!(lines, expected, "{name} {mode:?}");
        }
    }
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
            assert_eq!(state.offset, position);
            assert_eq!(state.length, expected.len());
            assert_eq!(state.max_entries, Some(limit));
            assert!(state.stifled);
            assert!(h.set_pos(0));
            assert!(h.set_state(state.clone()));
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
        assert!(h.set_state(state.clone()));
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
        assert!(h.set_state(state));
        assert_eq!(h.where_history(), offset);
        h.push("delta");
        assert_eq!(h.where_history(), offset);
        assert!(h.set_pos(2));
        assert_eq!(
            h.previous_history().map(|e| e.line().into_owned()),
            Some("delta".to_string())
        );
    }
}

#[test]
fn beyond_end_of_empty_stifled_history_is_safe() {
    let mut h = History::new();
    h.push("alpha");
    assert!(h.set_pos(1));
    h.stifle(0);
    assert!(h.previous_history().is_none());
    assert!(h.next_history().is_none());
    assert!(
        h.history_search_bytes(b"a", HistoryDirection::Previous)
            .is_none()
    );
    assert_eq!(h.where_history(), 1);
    assert_eq!(h.end_bytes(), Some(Vec::new()));
    assert_eq!(h.where_history(), 0);
    assert!(h.set_pos(0));
    assert_eq!(h.where_history(), 0);
}

#[test]
fn file_import_preserves_numeric_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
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
fn full_file_crlf_import_matches_measured_grouping_and_timestamps() {
    let dir = tempfile::tempdir().unwrap();
    type Fixture<'a> = (&'a str, &'a [u8], &'a [&'a [u8]], &'a [&'a [u8]]);
    let fixtures: &[Fixture<'_>] = &[
        (
            "plain",
            b"A0\r\nA1\r\nB0\r\n",
            &[b"A0", b"A1", b"B0"],
            &[b"A0\nA1\nB0"],
        ),
        (
            "timestamped",
            b"#1700000000\r\nA0\r\nA1\r\n#1700000001\r\nB0\r\nB1\r\n",
            &[b"A0", b"A1", b"B0", b"B1"],
            &[b"A0\nA1", b"B0\nB1"],
        ),
    ];
    for &(name, contents, per_line, joined) in fixtures {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        for (mode, expected) in [
            (HistoryMultiline::PerLine, per_line),
            (HistoryMultiline::Joined, joined),
        ] {
            let history = History::read_file_with_multiline(&path, mode).unwrap();
            let entries = history.entries();
            assert_eq!(
                entries
                    .iter()
                    .map(|e| e.line_bytes.as_slice())
                    .collect::<Vec<_>>(),
                expected,
                "{name} {mode:?}"
            );
            if name == "timestamped" {
                let second = if mode == HistoryMultiline::PerLine {
                    2
                } else {
                    1
                };
                assert_eq!(
                    entries[0].timestamp.as_deref(),
                    Some(b"#1700000000" as &[u8])
                );
                assert_eq!(
                    entries[second].timestamp.as_deref(),
                    Some(b"#1700000001" as &[u8])
                );
            }
        }
    }
}

#[test]
fn undo_snapshot_preserves_editor_point() {
    let mut history = History::new();
    history.push("abcd");
    let undo = vec![HistoryUndoEntry {
        start: 1,
        deleted: b"bc".to_vec(),
        inserted: b"BC".to_vec(),
        undo_point: Some(2),
    }];
    assert!(history.set_undo_list(0, undo.clone()));
    assert_eq!(history.undo_list(0), Some(undo.as_slice()));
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
fn pinned_history_tokenize_and_arg_extract_match_measured_c_library() {
    // Differential against the pinned GNU History 8.3 patch level 6 report
    // produced by `.github/scripts/history-tokenize.sh`. The report drives the
    // comparisons: its `case=` inputs are decoded and fed to the Rust APIs,
    // whose byte vectors are compared with the measured `*_tokenize:` and
    // `*_arg.._hex=` payloads. Only the label sets are pinned here, so no GNU
    // output bytes are hardcoded. This checks History word handling, not shell
    // parsing or glob expansion.
    // The report path is CI-supplied, so a local run without the oracle cache
    // skips instead of failing.
    let report_path = match std::env::var_os("SUSHLINE_HISTORY_TOKENIZE_REPORT") {
        Some(path) if !path.is_empty() => std::path::PathBuf::from(path),
        _ => {
            eprintln!(
                "skipping pinned History tokenize differential: \
                 SUSHLINE_HISTORY_TOKENIZE_REPORT is not set"
            );
            return;
        }
    };
    let text = std::fs::read_to_string(&report_path)
        .unwrap_or_else(|error| panic!("read pinned tokenize report: {error}"));

    fn decode_hex(label: &str, hex: &str) -> Vec<u8> {
        assert!(
            hex.len().is_multiple_of(2),
            "{label}: odd-length hex {hex:?}",
        );
        assert!(
            hex.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "{label}: invalid hex {hex:?}",
        );
        (0..hex.len())
            .step_by(2)
            .map(|index| {
                u8::from_str_radix(&hex[index..index + 2], 16)
                    .unwrap_or_else(|_| panic!("{label}: invalid hex {hex:?}"))
            })
            .collect()
    }

    assert!(
        text.lines().any(|line| line
            == "readline_release=8.3 \
                source_sha256=fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"),
        "pinned report must name Readline 8.3 patch level 6 source SHA"
    );
    assert!(
        text.lines().any(|line| line == "readline_patchlevel=6"),
        "pinned report must carry the patch level"
    );
    assert!(
        text.lines()
            .any(|line| line == "header_version=0x0803 runtime_version=0x0803"),
        "pinned report must carry the 8.3 runtime version"
    );
    assert!(
        text.lines()
            .any(|line| line == "pinned_library_paths=validated"),
        "pinned report must validate the pinned library paths"
    );

    // Fixed, unique case labels already covered by the Rust word-selection
    // tests: default whitespace classes, comment-looking words, nested command
    // delimiters, and extended-glob-shaped words.
    const CASE_LABELS: &[&str] = &[
        "ws_formfeed",
        "ws_cr",
        "ws_vt",
        "ws_space",
        "ws_tab",
        "ws_lf",
        "ws_event",
        "comment_basic",
        "comment_lead",
        "comment_embedded",
        "nested_dquote_paren",
        "nested_backtick_dquote",
        "nested_dquote",
        "nested_paren",
        "nested_process",
        "nested_backtick",
        "extglob_at",
        "extglob_bang",
        "extglob_ques",
        "extglob_plus",
        "extglob_star",
        "extglob_nested",
        "extglob_quoted",
        "extglob_escaped",
        "extglob_dollar_paren",
        "extglob_process",
        "extglob_arith",
    ];
    // Cases whose report lines also carry a single-word `history_arg_extract`
    // measurement for the same input.
    const ARG_LABELS: &[&str] = &[
        "ws_event",
        "comment_basic",
        "nested_backtick_dquote",
        "extglob_at",
        "extglob_bang",
        "extglob_ques",
        "extglob_plus",
        "extglob_star",
        "extglob_nested",
        "extglob_quoted",
        "extglob_escaped",
        "extglob_dollar_paren",
        "extglob_process",
        "extglob_arith",
    ];

    {
        let mut seen = std::collections::HashSet::new();
        for label in CASE_LABELS {
            assert!(seen.insert(*label), "duplicate case label {label:?}");
        }
        let mut seen = std::collections::HashSet::new();
        for label in ARG_LABELS {
            assert!(seen.insert(*label), "duplicate arg label {label:?}");
            assert!(
                CASE_LABELS.contains(label),
                "arg label {label:?} must be a known case"
            );
        }
    }

    let mut case_inputs: std::collections::HashMap<String, Vec<u8>> =
        std::collections::HashMap::new();
    let mut tokenize_measured: std::collections::HashMap<String, Vec<Vec<u8>>> =
        std::collections::HashMap::new();
    let mut arg_measured: std::collections::HashMap<String, (usize, usize, Option<Vec<u8>>)> =
        std::collections::HashMap::new();

    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("case=") {
            let (label, hex) = rest
                .split_once(" input_hex=")
                .unwrap_or_else(|| panic!("malformed case line {line:?}"));
            assert!(CASE_LABELS.contains(&label), "unknown case label {label:?}");
            assert!(!case_inputs.contains_key(label), "duplicate case {label:?}");
            case_inputs.insert(label.to_owned(), decode_hex(label, hex));
            continue;
        }
        if let Some((label, payload)) = line.split_once("_tokenize:") {
            assert!(
                CASE_LABELS.contains(&label),
                "unknown tokenize label {label:?}"
            );
            assert!(
                !tokenize_measured.contains_key(label),
                "duplicate tokenize {label:?}"
            );
            let measured = if payload == " (null)" {
                Vec::new()
            } else {
                let count_text = payload
                    .strip_prefix(" count=")
                    .unwrap_or_else(|| panic!("{label}: malformed tokenize {line:?}"));
                let mut parts = count_text.split_whitespace();
                let count: usize = parts
                    .next()
                    .unwrap_or_else(|| panic!("{label}: missing tokenize count"))
                    .parse()
                    .unwrap_or_else(|_| panic!("{label}: invalid tokenize count"));
                let mut tokens = Vec::new();
                for part in parts {
                    let (index_text, hex) = part
                        .split_once('=')
                        .unwrap_or_else(|| panic!("{label}: malformed token {part:?}"));
                    let index: usize = index_text
                        .strip_prefix('[')
                        .and_then(|text| text.strip_suffix(']'))
                        .unwrap_or_else(|| panic!("{label}: malformed token index {part:?}"))
                        .parse()
                        .unwrap_or_else(|_| panic!("{label}: invalid token index {part:?}"));
                    assert_eq!(index, tokens.len(), "{label}: unordered token index");
                    tokens.push(decode_hex(label, hex));
                }
                assert_eq!(tokens.len(), count, "{label}: tokenize count differs");
                tokens
            };
            tokenize_measured.insert(label.to_owned(), measured);
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.ends_with("_hex")
            && key.contains("_arg")
        {
            let without_suffix = key
                .strip_suffix("_hex")
                .unwrap_or_else(|| panic!("unreachable"));
            let (label, indices) = without_suffix
                .rsplit_once("_arg")
                .unwrap_or_else(|| panic!("malformed arg line {line:?}"));
            assert!(CASE_LABELS.contains(&label), "unknown arg label {label:?}");
            assert!(!arg_measured.contains_key(label), "duplicate arg {label:?}");
            assert!(
                indices.len() == 2 && indices.bytes().all(|byte| byte.is_ascii_digit()),
                "{label}: malformed arg indices {line:?}"
            );
            let first = usize::from(indices.as_bytes()[0] - b'0');
            let last = usize::from(indices.as_bytes()[1] - b'0');
            let measured = if value == "(null)" {
                None
            } else {
                Some(decode_hex(label, value))
            };
            arg_measured.insert(label.to_owned(), (first, last, measured));
        }
    }

    assert_eq!(
        case_inputs.len(),
        CASE_LABELS.len(),
        "missing or extra case lines"
    );
    assert_eq!(
        tokenize_measured.len(),
        CASE_LABELS.len(),
        "missing or extra tokenize lines"
    );
    for label in CASE_LABELS {
        assert!(case_inputs.contains_key(*label), "missing case {label:?}");
        assert!(
            tokenize_measured.contains_key(*label),
            "missing tokenize {label:?}"
        );
    }
    assert_eq!(
        arg_measured.len(),
        ARG_LABELS.len(),
        "missing or extra arg lines"
    );
    for label in ARG_LABELS {
        assert!(arg_measured.contains_key(*label), "missing arg {label:?}");
    }

    // The escaped extended-glob input stays byte-identical to the Rust
    // word-selection case: one literal backslash before `@`.
    assert_eq!(
        case_inputs["extglob_escaped"],
        b"echo \\@(a b) z".to_vec(),
        "extglob_escaped input must stay byte-identical to \
         history_extended_glob_word_selection_matches_pinned_history_83"
    );

    let policy = HistoryExpansionPolicy::default();
    for label in CASE_LABELS {
        let input = &case_inputs[*label];
        assert_eq!(
            history_tokenize(input, &policy),
            tokenize_measured[*label],
            "{label}: history_tokenize differs from pinned measurement"
        );
        if let Some((first, last, expected)) = arg_measured.get(*label) {
            assert_eq!(
                history_arg_extract(*first, *last, input, &policy),
                *expected,
                "{label}: history_arg_extract({first}, {last}) differs from pinned measurement"
            );
        }
    }
}

#[test]
fn comment_char_getter_setter_roundtrip() {
    let mut history = History::new();
    assert_eq!(history.comment_char(), b'#');
    history.set_comment_char(b'!');
    assert_eq!(history.comment_char(), b'!');
    history.set_comment_char(0);
    assert_eq!(history.comment_char(), 0);
    history.set_comment_char(b'#');
    assert_eq!(history.comment_char(), b'#');
}

#[test]
fn default_plain_load_uses_stored_bang_marker() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"alpha\nbeta\n").unwrap();
    let mut history = History::new();
    history.set_comment_char(b'!');
    let before = current_unix_seconds_for_marker_tests();
    history.load_file(&path, None).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(history.comment_char(), b'!');
    assert_eq!(history.entries().len(), 2);
    assert_eq!(history.entries()[0].line_bytes, b"alpha");
    assert_eq!(history.entries()[1].line_bytes, b"beta");
    for entry in history.entries() {
        assert_generated_marker_timestamp(entry.timestamp.as_deref(), b'!', before, after);
    }
    // Plain files never flip the multiline flag, even with generated stamps.
    assert_eq!(history.multiline_entries(), 0);
}

#[test]
fn push_stamps_entries_at_creation_and_writes_emit_stored_verbatim() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out");
    let explicit_path = dir.path().join("explicit");
    let mut history = History::new();
    history.set_comment_char(b'!');
    // The write_timestamps flag selects emission only; stamping happens at
    // creation either way (pinned GNU A3/A4).
    history.set_write_timestamps(false);
    let before = current_unix_seconds_for_marker_tests();
    history.push("alpha");
    history.push("beta");
    let after = current_unix_seconds_for_marker_tests();
    for entry in history.entries() {
        assert_generated_marker_timestamp(entry.timestamp.as_deref(), b'!', before, after);
    }
    let stored: Vec<Vec<u8>> = history
        .entries()
        .iter()
        .map(|entry| entry.timestamp.clone().expect("push stamps at creation"))
        .collect();
    let mut expected = Vec::new();
    expected.extend_from_slice(&stored[0]);
    expected.push(b'\n');
    expected.extend_from_slice(b"alpha");
    expected.push(b'\n');
    expected.extend_from_slice(&stored[1]);
    expected.push(b'\n');
    expected.extend_from_slice(b"beta");
    expected.push(b'\n');
    // Timestamped writes emit the stored creation records verbatim; no
    // write-time record is generated for any entry.
    history.write_file_with_timestamps(&path, true).unwrap();
    let bytes = fs::read(&path).unwrap();
    assert_eq!(bytes, expected);
    // A repeat write re-emits byte-identical output, killing a
    // write-time-generation mutant (pinned GNU A2).
    let second = dir.path().join("second");
    history.write_file_with_timestamps(&second, true).unwrap();
    assert_eq!(fs::read(&second).unwrap(), bytes);
    // Timestamped write with wt=0 strips all stamps.
    let stripped = dir.path().join("stripped");
    history
        .write_file_with_timestamps(&stripped, false)
        .unwrap();
    assert_eq!(fs::read(&stripped).unwrap(), b"alpha\nbeta\n");
    // Explicit-options writes likewise emit the stored creation records.
    history
        .write_file_with_timestamps_and_options(
            &explicit_path,
            true,
            history::HistoryWriteOptions::default(),
        )
        .unwrap();
    assert_eq!(fs::read(&explicit_path).unwrap(), bytes);
    // Appends reuse the stored creation records on both paths.
    let append_path = dir.path().join("append");
    fs::write(&append_path, b"").unwrap();
    history
        .append_file_with_timestamps(&append_path, 0, true)
        .unwrap();
    let appended = fs::read(&append_path).unwrap();
    assert_eq!(appended, bytes);
    let explicit_append = dir.path().join("explicit-append");
    fs::write(&explicit_append, b"").unwrap();
    history
        .append_file_with_timestamps_and_options(
            &explicit_append,
            0,
            true,
            HistoryAppendOptions::default(),
        )
        .unwrap();
    assert_eq!(fs::read(&explicit_append).unwrap(), bytes);
}

#[test]
fn push_with_zero_comment_char_stays_unstamped_and_writes_bare() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::new();
    history.set_comment_char(0);
    history.push("abc");
    assert!(history.entries()[0].timestamp.is_none());
    // Even with timestamps requested, an unstamped entry never gains a
    // write-time record (pinned GNU A5).
    let path = dir.path().join("out");
    history.write_file_with_timestamps(&path, true).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"abc\n");
}

#[test]
fn push_with_default_comment_char_stamps_hash_at_creation() {
    let mut history = History::new();
    assert_eq!(history.comment_char(), b'#');
    let before = current_unix_seconds_for_marker_tests();
    history.push("abc");
    let after = current_unix_seconds_for_marker_tests();
    assert_generated_marker_timestamp(
        history.entries()[0].timestamp.as_deref(),
        b'#',
        before,
        after,
    );
    // The flag plays no role at creation: stamping happens with wt on or off.
    history.set_write_timestamps(true);
    let before = current_unix_seconds_for_marker_tests();
    history.push("def");
    let after = current_unix_seconds_for_marker_tests();
    assert_generated_marker_timestamp(
        history.entries()[1].timestamp.as_deref(),
        b'#',
        before,
        after,
    );
}

#[test]
fn push_then_switch_comment_char_preserves_stored_marker() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::new();
    history.set_comment_char(b'!');
    let before = current_unix_seconds_for_marker_tests();
    history.push("abc");
    let after = current_unix_seconds_for_marker_tests();
    assert_generated_marker_timestamp(
        history.entries()[0].timestamp.as_deref(),
        b'!',
        before,
        after,
    );
    let stored = history.entries()[0]
        .timestamp
        .clone()
        .expect("push stamps at creation");
    // A later switch never rewrites the stored creation record: timestamped
    // writes under the new marker (or zero) still emit the original bytes
    // verbatim (pinned GNU A1).
    for next in [b'#', 0, b'!'] {
        history.set_comment_char(next);
        let path = dir.path().join(format!("out-{next}"));
        history.write_file_with_timestamps(&path, true).unwrap();
        let mut expected = Vec::new();
        expected.extend_from_slice(&stored);
        expected.push(b'\n');
        expected.extend_from_slice(b"abc\n");
        assert_eq!(fs::read(&path).unwrap(), expected);
    }
    // Appends preserve the stored record across the same switches.
    for next in [b'#', 0] {
        history.set_comment_char(next);
        let path = dir.path().join(format!("append-{next}"));
        fs::write(&path, b"").unwrap();
        history.append_file_with_timestamps(&path, 0, true).unwrap();
        let mut expected = Vec::new();
        expected.extend_from_slice(&stored);
        expected.push(b'\n');
        expected.extend_from_slice(b"abc\n");
        assert_eq!(fs::read(&path).unwrap(), expected);
    }
}

#[test]
fn delayed_writes_reemit_stored_creation_records() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::new();
    history.set_comment_char(b'!');
    history.push("abc");
    let stored = history.entries()[0]
        .timestamp
        .clone()
        .expect("push stamps at creation");
    let first = dir.path().join("first");
    history.write_file_with_timestamps(&first, true).unwrap();
    // Sleep past a second boundary so a write-time-generation mutant would
    // emit a newer record; the stored creation record must survive verbatim
    // (pinned GNU A2).
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let second = dir.path().join("second");
    history.write_file_with_timestamps(&second, true).unwrap();
    assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());
    let mut expected = Vec::new();
    expected.extend_from_slice(&stored);
    expected.push(b'\n');
    expected.extend_from_slice(b"abc\n");
    assert_eq!(fs::read(&second).unwrap(), expected);
}

#[test]
fn comment_char_zero_disables_generated_but_detects_hash() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain");
    let stamped = dir.path().join("stamped");
    fs::write(&plain, b"alpha\nbeta\n").unwrap();
    fs::write(&stamped, b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n").unwrap();
    let mut history = History::new();
    history.set_comment_char(0);
    history.set_write_timestamps(true);
    history.load_file(&stamped, None).unwrap();
    assert_eq!(history.comment_char(), 0);
    assert_eq!(history.entries().len(), 2);
    assert_eq!(
        history.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    assert_eq!(
        history.entries()[1].timestamp.as_deref(),
        Some(b"#1700000001" as &[u8])
    );
    // Stamped reads still flip the multiline flag under cc=0.
    assert_eq!(history.multiline_entries(), 1);
    let mut plain_history = History::new();
    plain_history.set_comment_char(0);
    plain_history.load_file(&plain, None).unwrap();
    assert_eq!(plain_history.entries().len(), 2);
    assert!(
        plain_history
            .entries()
            .iter()
            .all(|entry| entry.timestamp.is_none())
    );
    assert_eq!(plain_history.multiline_entries(), 0);
    // Timestamped default writes stay stamp-free for generated records,
    // while stored records still emit verbatim.
    let plain_out = dir.path().join("plain-out");
    plain_history
        .write_file_with_timestamps(&plain_out, true)
        .unwrap();
    assert_eq!(fs::read(&plain_out).unwrap(), b"alpha\nbeta\n");
    let stamped_out = dir.path().join("stamped-out");
    history
        .write_file_with_timestamps(&stamped_out, true)
        .unwrap();
    assert_eq!(
        fs::read(&stamped_out).unwrap(),
        b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n"
    );
    let stripped = dir.path().join("stripped");
    history
        .write_file_with_timestamps(&stripped, false)
        .unwrap();
    assert_eq!(fs::read(&stripped).unwrap(), b"cmd-one\ncmd-two\n");
}

#[test]
fn stored_stamps_survive_comment_char_changes() {
    let dir = tempfile::tempdir().unwrap();
    let stamped = dir.path().join("stamped");
    fs::write(&stamped, b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n").unwrap();
    let mut history = History::new();
    history.load_file(&stamped, None).unwrap();
    assert_eq!(
        history.entries()[0].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    let first = dir.path().join("first");
    history.write_file_with_timestamps(&first, true).unwrap();
    history.set_comment_char(b'!');
    let second = dir.path().join("second");
    history.write_file_with_timestamps(&second, true).unwrap();
    assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());
    assert_eq!(
        fs::read(&first).unwrap(),
        b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n"
    );
    // Mismatched generated records also re-emit verbatim after a switch.
    let mut mismatched = History::new();
    mismatched.set_comment_char(b'!');
    mismatched.load_file(&stamped, None).unwrap();
    assert_eq!(mismatched.entries().len(), 4);
    let before_out = dir.path().join("mismatch-first");
    mismatched
        .write_file_with_timestamps(&before_out, true)
        .unwrap();
    mismatched.set_comment_char(b'#');
    let after_out = dir.path().join("mismatch-second");
    mismatched
        .write_file_with_timestamps(&after_out, true)
        .unwrap();
    assert_eq!(
        fs::read(&before_out).unwrap(),
        fs::read(&after_out).unwrap()
    );
    // wt=0 strips the four raw lines.
    let stripped = dir.path().join("mismatch-stripped");
    mismatched
        .write_file_with_timestamps(&stripped, false)
        .unwrap();
    assert_eq!(
        fs::read(&stripped).unwrap(),
        b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n"
    );
}

#[test]
fn explicit_options_reads_ignore_stored_comment_char() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    fs::write(&path, b"plain-first\n#1700000000\nhash-later\n").unwrap();
    let mut history = History::new();
    history.set_comment_char(b'!');
    // Default load with '!' treats '#' lines as content with generated '!'.
    history.load_file(&path, None).unwrap();
    assert_eq!(history.entries().len(), 3);
    assert!(history.entries().iter().all(|entry| {
        entry
            .timestamp
            .as_deref()
            .is_some_and(|stamp| stamp.first() == Some(&b'!'))
    }));
    // Explicit marker selection ignores the stored value.
    let explicit_hash = HistoryReadOptions {
        timestamp_marker: Some(b'#'),
        ..Default::default()
    };
    let before = current_unix_seconds_for_marker_tests();
    let full = History::read_file_with_options(&path, explicit_hash).unwrap();
    let after = current_unix_seconds_for_marker_tests();
    assert_eq!(full.entries().len(), 2);
    assert_eq!(full.entries()[0].line_bytes, b"plain-first");
    assert_generated_marker_timestamp(full.entries()[0].timestamp.as_deref(), b'#', before, after);
    assert_eq!(
        full.entries()[1].timestamp.as_deref(),
        Some(b"#1700000000" as &[u8])
    );
    let implicit = History::read_file_with_options(&path, HistoryReadOptions::default()).unwrap();
    assert_eq!(implicit.entries().len(), 3);
    assert!(
        implicit
            .entries()
            .iter()
            .all(|entry| entry.timestamp.is_none())
    );
}

#[test]
fn comment_char_survives_clear_write_and_flip() {
    let dir = tempfile::tempdir().unwrap();
    let stamped = dir.path().join("stamped");
    let out = dir.path().join("out");
    fs::write(&stamped, b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n").unwrap();
    let mut history = History::new();
    history.set_comment_char(b'!');
    history.load_file(&stamped, None).unwrap();
    assert_eq!(history.comment_char(), b'!');
    history.write_file_with_timestamps(&out, true).unwrap();
    assert_eq!(history.comment_char(), b'!');
    // Bang file flips the flag under '!' without resetting the character.
    let bang = dir.path().join("bang");
    fs::write(&bang, b"!1700000000\nbang-entry\n").unwrap();
    let mut bang_history = History::new();
    bang_history.set_comment_char(b'!');
    bang_history.set_write_timestamps(true);
    bang_history.load_file(&bang, None).unwrap();
    assert_eq!(bang_history.multiline_entries(), 1);
    assert_eq!(bang_history.comment_char(), b'!');
    assert_eq!(
        bang_history.entries()[0].timestamp.as_deref(),
        Some(b"!1700000000" as &[u8])
    );
    bang_history.clear();
    assert_eq!(bang_history.comment_char(), b'!');
    assert_eq!(bang_history.multiline_entries(), 1);
    history.clear();
    assert_eq!(history.comment_char(), b'!');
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
    let perline = HistoryReadOptions {
        multiline: HistoryMultiline::PerLine,
        ..Default::default()
    };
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
