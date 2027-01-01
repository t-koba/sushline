use super::super::*;

#[test]
fn range_bounds_count_blank_lines_in_both_modes() {
    let dir = tempfile::tempdir().unwrap();
    for (name, contents, per_line, joined) in [
        (
            "timestamped",
            "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
            vec!["A0", "A1"],
            vec!["A0\n\nA1"],
        ),
        (
            "plain",
            "A0\n\nA1\nB0\nB1\n",
            vec!["A0", "A1"],
            vec!["A0\n\nA1"],
        ),
        (
            "joined",
            "C0\nC1\nC2\nC3\n",
            vec!["C0", "C1", "C2"],
            vec!["C0\nC1\nC2"],
        ),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        let lines = |multiline| {
            History::read_file_range_with_multiline(&path, 0, Some(3), multiline)
                .unwrap()
                .entries()
                .iter()
                .map(|entry| entry.line().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(lines(HistoryMultiline::PerLine), per_line, "{name}");
        assert_eq!(lines(HistoryMultiline::Joined), joined, "{name}");
    }

    // A range holding only a blank physical line has no per-line entry.
    let path = dir.path().join("timestamped");
    let blank_only =
        History::read_file_range_with_multiline(&path, 1, Some(1), HistoryMultiline::PerLine)
            .unwrap();
    assert!(blank_only.entries().is_empty());
}

#[test]
fn plain_joined_loads_selected_physical_lines_and_handles_empty_ranges() {
    let (dir, path) = tmp_history_path();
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
fn timestamp_marker_option_applies_to_full_range_and_capped_loads() {
    let (dir, path) = tmp_history_path();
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
fn nul_policies_apply_to_range_capped_and_joined_reads() {
    let (dir, path) = tmp_history_path();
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
                assert!(
                    capped
                        .entries()
                        .iter()
                        .eq(full.entries().iter().skip(full.len().saturating_sub(cap)))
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
                assert!(
                    loaded
                        .entries()
                        .iter()
                        .eq(range.entries().iter().skip(start))
                );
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
fn reads_history_file_ranges_and_controls_timestamp_writes() {
    let (dir, path) = tmp_history_path();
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
        .write_file_with_options(&no_timestamps, write_options(false))
        .unwrap();
    assert_eq!(fs::read_to_string(no_timestamps).unwrap(), "two\nthree\n");
}

#[test]
fn finite_ranges_preserve_carriers_and_grouping_at_crlf_boundaries() {
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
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
                assert!(
                    loaded
                        .entries()
                        .iter()
                        .eq(read.entries().iter().skip(start)),
                    "{label}"
                );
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
    // Joined grouping applies to Sushline's equal-position selection too.
    let joined_equal = History::read_file_range_with_options(
        &path,
        3,
        Some(3),
        HistoryReadOptions {
            multiline: Joined,
            range_policy: Sushline,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        joined_equal
            .entries()
            .iter()
            .map(|e| e.line())
            .collect::<Vec<_>>(),
        vec!["B1"]
    );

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
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
    fs::write(&path, "#1700000000\nA0\n\n\nA1\n").unwrap();
    let joined =
        History::read_file_range_with_multiline(&path, 1, Some(3), HistoryMultiline::Joined)
            .unwrap();
    assert!(joined.entries().is_empty());
}

#[test]
fn explicit_sushline_range_edges_at_blank_physical_lines() {
    let dir = tempfile::tempdir().unwrap();
    let lines = |path: &std::path::Path, from, to, multiline| {
        History::read_file_range_with_options(
            path,
            from,
            Some(to),
            HistoryReadOptions {
                multiline,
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

    // Per-line selection at blank physical lines.
    for (name, contents, after_blank, from_blank_to_eof) in [
        (
            "timestamped",
            "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
            "A1",
            vec!["A1", "B0", "B1"],
        ),
        ("plain", "C0\n\nC1\nC2\n", "C1", vec!["C1", "C2"]),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        assert!(
            lines(&path, 1, 1, HistoryMultiline::PerLine).is_empty(),
            "{name}: equal blank-line bound"
        );
        assert_eq!(
            lines(&path, 1, 3, HistoryMultiline::PerLine),
            vec![after_blank],
            "{name}: forward from blank"
        );
        assert_eq!(
            lines(&path, 1, 0, HistoryMultiline::PerLine),
            from_blank_to_eof,
            "{name}: reversed bounds from blank"
        );
        assert_eq!(
            lines(&path, 2, 1, HistoryMultiline::PerLine),
            from_blank_to_eof,
            "{name}: reversed bounds ending at blank"
        );
        assert_eq!(
            lines(&path, 2, 2, HistoryMultiline::PerLine),
            vec![after_blank],
            "{name}: equal nonblank bound"
        );
    }

    // Joined grouping at the same edges.
    for (name, contents, reversed_to_eof) in [
        (
            "timestamped",
            "#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n",
            vec!["A1", "B0\nB1"],
        ),
        ("plain", "A0\n\nA1\nB0\nB1\n", vec!["A1\nB0\nB1"]),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, contents).unwrap();
        let blank = vec![""];
        assert_eq!(
            lines(&path, 1, 1, HistoryMultiline::Joined),
            blank,
            "{name}: equal blank-line bound"
        );
        assert_eq!(
            lines(&path, 1, 2, HistoryMultiline::Joined),
            blank,
            "{name}: exclusive TO leaves blank only"
        );
        assert_eq!(
            lines(&path, 2, 1, HistoryMultiline::Joined),
            reversed_to_eof,
            "{name}: TO blank"
        );
        let from_blank = if name == "plain" {
            vec!["\nA1\nB0\nB1"]
        } else {
            reversed_to_eof
        };
        assert_eq!(
            lines(&path, 1, 0, HistoryMultiline::Joined),
            from_blank,
            "{name}: FROM blank"
        );
    }
}

#[test]
fn range_bounds_count_physical_command_lines() {
    // FROM/TO bounds count physical command lines, including blanks; timestamp
    // records are metadata and do not count. The fixture has three nonempty
    // commands and one blank line across two timestamped blocks.
    let (dir, path) = tmp_history_path();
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
