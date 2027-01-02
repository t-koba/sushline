use super::{
    History, HistoryDirection, HistorySearchMatch, find_bytes_with_case, rfind_bytes_with_case,
};

#[test]
fn event_base_reports_unrepresentable_next_event_number() {
    let mut history = History::new();
    history.event_base_offset = usize::MAX;
    assert_eq!(history.event_base(), None);
    assert_eq!(history.get_event_entry(usize::MAX), None);
}

#[test]
fn restore_line_and_undo_restores_search_mask_and_modified_flag() {
    use super::HistoryUndoEntry;

    let mut history = History::new();
    history.push("alpha old");
    history.push("alpha new");
    history.set_line_bytes(1, b"edited line".to_vec());
    assert!(
        history
            .search_from_pos_bytes(b"edited", HistoryDirection::Previous, 1, false)
            .is_some()
    );

    history.set_undo_list(
        1,
        vec![HistoryUndoEntry {
            start: 0,
            deleted: Vec::new(),
            inserted: b"edited".to_vec(),
            undo_point: Some(6),
        }],
    );
    assert!(history.entries()[1].modified);
    assert!(!history.restore_line_and_undo(history.len(), Vec::new(), Vec::new(), false));
    assert!(history.restore_line_and_undo(1, b"alpha new".to_vec(), Vec::new(), true));
    assert_eq!(history.entries()[1].line_bytes, b"alpha new");
    assert!(history.entries()[1].undo_list.is_empty());
    assert!(history.entries()[1].modified);
    assert!(
        history
            .search_from_pos_bytes(b"edited", HistoryDirection::Previous, 1, false)
            .is_none()
    );
    assert_eq!(
        history.search_from_pos_bytes(b"alpha new", HistoryDirection::Previous, 1, true),
        Some(super::HistorySearchMatch {
            entry_index: 1,
            byte_offset: 0,
            line_bytes: b"alpha new".to_vec(),
        })
    );

    history.set_line_bytes(0, b"edited old".to_vec());
    assert!(history.entries()[0].modified);
    assert!(history.restore_line_and_undo(0, b"alpha old".to_vec(), Vec::new(), false));
    assert_eq!(history.entries()[0].line_bytes, b"alpha old");
    assert!(!history.entries()[0].modified);
}

#[test]
fn search_matches_reference_after_mutations() {
    fn check(history: &History) {
        let mut needles: Vec<&[u8]> = vec![
            b"",
            b"a",
            b"z",
            b"abc",
            b"ABC",
            b"aba",
            b"replaced",
            b"absent",
            b"\x00\xff",
            b"\xff",
            b"\xff\x80",
            b"\x80\x00",
        ];
        // Every substring must match in both directions, including raw bytes.
        for entry in history.entries() {
            for start in 0..entry.line_bytes.len() {
                for end in start + 1..=entry.line_bytes.len() {
                    needles.push(&entry.line_bytes[start..end]);
                }
            }
        }
        for direction in [HistoryDirection::Previous, HistoryDirection::Next] {
            for needle in needles.iter().copied() {
                for pos in 0..=history.len() {
                    for (anchored, ignore_case) in [(false, false), (true, false), (false, true)] {
                        let matches_entry = |entry: &super::HistoryEntry, backward: bool| {
                            if needle.is_empty() {
                                return None;
                            }
                            let byte_offset = if anchored {
                                let prefix = entry.line_bytes.get(..needle.len())?;
                                let equal = if ignore_case {
                                    prefix.eq_ignore_ascii_case(needle)
                                } else {
                                    prefix == needle
                                };
                                equal.then_some(0)?
                            } else {
                                let mut matches = entry
                                    .line_bytes
                                    .windows(needle.len())
                                    .enumerate()
                                    .filter(|(_, bytes)| {
                                        if ignore_case {
                                            bytes.eq_ignore_ascii_case(needle)
                                        } else {
                                            *bytes == needle
                                        }
                                    })
                                    .map(|(index, _)| index);
                                if backward {
                                    matches.next_back()?
                                } else {
                                    matches.next()?
                                }
                            };
                            Some(byte_offset)
                        };
                        let candidates = history.entries().iter().enumerate();
                        let expected = match direction {
                            HistoryDirection::Previous => candidates
                                .rev()
                                .filter(|(index, _)| *index <= pos)
                                .find_map(|(entry_index, entry)| {
                                    Some(HistorySearchMatch {
                                        entry_index,
                                        byte_offset: matches_entry(entry, true)?,
                                        line_bytes: entry.line_bytes.clone(),
                                    })
                                }),
                            HistoryDirection::Next => candidates
                                .filter(|(index, _)| *index >= pos)
                                .find_map(|(entry_index, entry)| {
                                    Some(HistorySearchMatch {
                                        entry_index,
                                        byte_offset: matches_entry(entry, false)?,
                                        line_bytes: entry.line_bytes.clone(),
                                    })
                                }),
                        };
                        assert_eq!(
                            history.search_from_pos_bytes_with_case(
                                needle,
                                direction,
                                pos,
                                anchored,
                                ignore_case,
                            ),
                            expected,
                            "needle={needle:?}, direction={direction:?}, pos={pos}, anchored={anchored}, ignore_case={ignore_case}",
                        );
                    }
                }
            }
        }
    }

    let mut history = History::new();
    for line in [
        b"old abc".as_slice(),
        b"ababa",
        b"\x00\xffa\x00\xff",
        b"ABC",
        b"",
    ] {
        history.push_bytes(line.to_vec());
        check(&history);
    }
    // A suppressed append must not insert a mask of its own.
    history.push_entry(Vec::new(), None, true);
    check(&history);
    history.enforce_max_len(Some(4));
    check(&history);
    history.stifle(4);
    history.push("new abc abc");
    check(&history);
    assert!(history.replace(0, "replaced aba aba").is_some());
    check(&history);
    assert!(history.set_line_bytes(1, b"\xff\x80\x00\xff\x80".to_vec()));
    check(&history);
    assert!(history.set_line_bytes(1, b"\xff\x80\x00\xff\x80".to_vec()));
    assert!(history.remove(2).is_some());
    check(&history);
    assert!(history.remove(history.len()).is_none());
    assert!(history.replace(history.len(), "invalid").is_none());
    assert!(!history.set_line_bytes(history.len(), vec![0]));
    check(&history);
    history.clear();
    check(&history);
    history.push_bytes(b"\x80\x00abcabc".to_vec());
    history.push("ABC");
    check(&history);
    history.stifle(0);
    history.push("discarded");
    check(&history);
}

#[test]
fn prefix_search_preserves_matches_after_entry_mutations() {
    let mut history = History::new();
    for line in ["current-prefix", "other", "PREFIX-one", "last"] {
        history.push(line);
    }

    assert!(history.set_pos(0));
    assert_eq!(
        history.search_prefix_forward_bytes(b""),
        Some(b"other".to_vec())
    );
    assert!(history.set_pos(0));
    assert_eq!(
        history.search_prefix_forward_bytes_with_case(b"prefix", true),
        Some(b"PREFIX-one".to_vec())
    );
    assert!(history.set_pos(3));
    assert_eq!(
        history.search_prefix_backward_bytes(b"", b"draft".to_vec()),
        Some(b"PREFIX-one".to_vec())
    );
    assert!(history.set_pos(3));
    assert_eq!(
        history.search_prefix_backward_bytes_with_case(b"prefix", b"draft".to_vec(), true),
        Some(b"PREFIX-one".to_vec())
    );

    assert!(history.set_line_bytes(2, b"changed".to_vec()));
    assert!(history.set_pos(0));
    assert_eq!(history.search_prefix_forward_bytes(b"prefix"), None);
    assert!(history.set_pos(3));
    assert_eq!(
        history.search_prefix_backward_bytes_with_case(b"prefix", b"draft".to_vec(), true),
        None
    );
    assert!(history.set_line_bytes(2, b"pReFiX-updated".to_vec()));
    assert!(history.set_pos(0));
    assert_eq!(
        history.search_prefix_forward_bytes_with_case(b"prefix", true),
        Some(b"pReFiX-updated".to_vec())
    );
    assert!(history.set_pos(3));
    assert_eq!(
        history.search_prefix_backward_bytes_with_case(b"prefix", b"draft".to_vec(), true),
        Some(b"pReFiX-updated".to_vec())
    );
    assert!(history.remove(1).is_some());
    assert!(history.set_pos(0));
    assert_eq!(
        history.search_prefix_forward_bytes_with_case(b"prefix", true),
        Some(b"pReFiX-updated".to_vec())
    );
    assert!(history.set_pos(2));
    assert_eq!(
        history.search_prefix_backward_bytes_with_case(b"prefix", b"draft".to_vec(), true),
        Some(b"pReFiX-updated".to_vec())
    );
}

#[test]
fn cursor_substring_search_preserves_matches_after_entry_mutations() {
    let mut history = History::new();
    for line in ["first", "other foo", "FOO-target", "last"] {
        history.push(line);
    }
    let forward = |history: &mut History, pos, needle: &[u8], ignore_case| {
        assert!(history.set_pos(pos));
        history.search_containing_forward_from_cursor_bytes_with_case(
            needle,
            b"draft".to_vec(),
            ignore_case,
        )
    };
    let backward = |history: &mut History, pos, needle: &[u8], ignore_case| {
        assert!(history.set_pos(pos));
        history.search_containing_backward_from_cursor_bytes_with_case(
            needle,
            b"draft".to_vec(),
            ignore_case,
        )
    };

    assert_eq!(
        forward(&mut history, 0, b"", false),
        Some(b"other foo".to_vec())
    );
    assert_eq!(
        backward(&mut history, 3, b"", false),
        Some(b"FOO-target".to_vec())
    );
    assert_eq!(
        forward(&mut history, 0, b"f", false),
        Some(b"other foo".to_vec())
    );
    assert_eq!(
        forward(&mut history, 0, b"foo", false),
        Some(b"other foo".to_vec())
    );
    assert_eq!(
        forward(&mut history, 1, b"FOO", true),
        Some(b"FOO-target".to_vec())
    );
    assert_eq!(
        backward(&mut history, 3, b"foo", true),
        Some(b"FOO-target".to_vec())
    );
    assert_eq!(
        backward(&mut history, 3, b"foo", false),
        Some(b"other foo".to_vec())
    );
    assert_eq!(
        backward(&mut history, 2, b"foo", true),
        Some(b"other foo".to_vec())
    );

    assert!(history.set_line_bytes(2, b"changed".to_vec()));
    assert_eq!(
        forward(&mut history, 0, b"foo", true),
        Some(b"other foo".to_vec())
    );
    assert!(history.set_line_bytes(1, b"changed".to_vec()));
    assert_eq!(forward(&mut history, 0, b"foo", false), None);
    assert!(history.set_line_bytes(2, b"mixed FOO target".to_vec()));
    assert_eq!(
        forward(&mut history, 0, b"foo", true),
        Some(b"mixed FOO target".to_vec())
    );
    assert!(history.remove(1).is_some());
    assert_eq!(
        backward(&mut history, 2, b"foo", true),
        Some(b"mixed FOO target".to_vec())
    );
}

#[test]
fn byte_substring_matching_preserves_boundaries_and_case() {
    for ignore_case in [false, true] {
        assert_eq!(rfind_bytes_with_case(b"", b"", ignore_case), Some(0));
        assert_eq!(rfind_bytes_with_case(b"abc", b"", ignore_case), Some(0));
        assert_eq!(rfind_bytes_with_case(b"", b"a", ignore_case), None);
        assert_eq!(rfind_bytes_with_case(b"ab", b"abc", ignore_case), None);
        assert_eq!(
            rfind_bytes_with_case(b"\xffabcabc", b"abc", ignore_case),
            Some(4)
        );
        assert_eq!(
            rfind_bytes_with_case(b"ababa", b"aba", ignore_case),
            Some(2)
        );
        assert_eq!(
            rfind_bytes_with_case(b"\x00\xffa\x00\xff", b"\x00\xff", ignore_case),
            Some(3)
        );
        assert_eq!(
            rfind_bytes_with_case("Ä".as_bytes(), "ä".as_bytes(), ignore_case),
            None
        );
        assert_eq!(find_bytes_with_case(b"", b"", ignore_case), Some(0));
        assert_eq!(find_bytes_with_case(b"abc", b"", ignore_case), Some(0));
        assert_eq!(find_bytes_with_case(b"", b"a", ignore_case), None);
        assert_eq!(find_bytes_with_case(b"ab", b"abc", ignore_case), None);
        assert_eq!(
            find_bytes_with_case(b"\xffabcabc", b"abc", ignore_case),
            Some(1)
        );
        assert_eq!(
            find_bytes_with_case(b"a\x00\xff", b"\x00\xff", ignore_case),
            Some(1)
        );
        assert_eq!(
            find_bytes_with_case("Ä".as_bytes(), "ä".as_bytes(), ignore_case),
            None
        );
    }
    assert_eq!(rfind_bytes_with_case(b"aA", b"a", true), Some(1));
    assert_eq!(rfind_bytes_with_case(b"aA", b"A", true), Some(1));
    assert_eq!(
        rfind_bytes_with_case(b"\xff\x80\xff", b"\xff", true),
        Some(2)
    );
    assert_eq!(rfind_bytes_with_case(b"aA", b"a", false), Some(0));
    assert_eq!(rfind_bytes_with_case(b"xABC", b"abc", false), None);
    assert_eq!(rfind_bytes_with_case(b"xABCabc", b"ABC", false), Some(1));
    assert_eq!(rfind_bytes_with_case(b"xABCabc", b"ABC", true), Some(4));
    assert_eq!(rfind_bytes_with_case(b"aBaBa", b"AbA", true), Some(2));
    assert_eq!(rfind_bytes_with_case(b"abXa!", b"ab", true), Some(0));
    let mut dense_candidates = vec![b'a'; 128];
    dense_candidates.extend_from_slice(b"ab#ba#ac#cz#zz");
    assert_eq!(
        rfind_bytes_with_case(&dense_candidates, b"abaczz", true),
        None
    );
    let mut earlier_match = b"abaczz".to_vec();
    earlier_match.extend_from_slice(&dense_candidates);
    assert_eq!(
        rfind_bytes_with_case(&earlier_match, b"abaczz", true),
        Some(0)
    );
    assert_eq!(find_bytes_with_case(b"xABC", b"abc", false), None);
    assert_eq!(find_bytes_with_case(b"xABC", b"abc", true), Some(1));
    assert_eq!(find_bytes_with_case(b"aBaBA", b"AbA", true), Some(0));
}

#[test]
fn enforce_max_len_preserving_position_without_trim_keeps_navigation_and_edit() {
    let mut history = History::new();
    for entry in ["one", "two", "three", "four"] {
        history.push(entry);
    }
    history.reset_cursor();
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
        Some(b"four".to_vec())
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"three".to_vec())
    );

    history.enforce_max_len_preserving_position(Some(5));
    assert_eq!(history.current_index(), Some(2));
    assert_eq!(history.current_history().unwrap().line(), "three");

    history.enforce_max_len_preserving_position(None);
    assert_eq!(history.current_index(), Some(2));
    assert_eq!(history.current_history().unwrap().line(), "three");
    assert_eq!(history.end_bytes(), Some(b"draft".to_vec()));
}

#[test]
fn enforce_max_len_preserving_position_trim_resets_navigation() {
    let mut history = History::new();
    for entry in ["one", "two", "three", "four"] {
        history.push(entry);
    }
    history.reset_cursor();
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, b"draft".to_vec()),
        Some(b"four".to_vec())
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"three".to_vec())
    );

    history.enforce_max_len_preserving_position(Some(2));
    assert_eq!(
        history
            .entries()
            .iter()
            .map(|entry| entry.line())
            .collect::<Vec<_>>(),
        ["three", "four"]
    );
    assert_eq!(history.where_history(), history.len());
    assert_eq!(history.current_index(), None);
    assert_eq!(history.current_history(), None);

    // Down once restores the saved edit; thereafter navigation is ordinary.
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Next, b"three".to_vec()),
        Some(b"draft".to_vec())
    );
    assert_eq!(history.current_index(), None);
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Next, Vec::new()),
        None
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"four".to_vec())
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"three".to_vec())
    );
}

#[test]
fn trimmed_edit_restore_survives_backward_then_forward() {
    let mut history = History::new();
    for entry in ["one", "two", "three", "four"] {
        history.push(entry);
    }
    history.reset_cursor();
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"four".to_vec())
    );
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, Vec::new()),
        Some(b"three".to_vec())
    );

    history.enforce_max_len_preserving_position(Some(2));
    assert_eq!(history.current_index(), None);

    // Back up from the unpositioned end: the buffer still shows `three`,
    // but the newest survivor is recalled without saving that buffer.
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Previous, b"three".to_vec()),
        Some(b"four".to_vec())
    );
    assert_eq!(history.current_index(), Some(1));

    // The first forward step back to the end restores the edit from
    // before the trim, not the intervening history line.
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Next, Vec::new()),
        Some(Vec::new())
    );
    assert_eq!(history.current_index(), None);
    assert_eq!(
        history.navigate_bytes(HistoryDirection::Next, Vec::new()),
        None
    );
}
