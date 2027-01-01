use super::super::*;

#[test]
fn history_files_join_timestamp_delimited_multiline_and_preserve_blanks() {
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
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
        .load_file_with_options(&stamped, None, per_line_opts())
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
        .load_file_with_options(&stamped, None, joined_opts())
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
    let (dir, path) = tmp_history_path();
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
        .load_file_with_options(&path, Some(2), per_line_opts())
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
        .load_file_with_options(&path, None, joined_opts())
        .unwrap();
    assert_eq!(joined.multiline_entries(), 1);
    assert_eq!(joined.entries().len(), 1);
    assert_eq!(joined.entries()[0].line_bytes, b"one\ntwo");
}

#[test]
fn leading_transition_probe_matrix_auditor() {
    // (a) Explicit `!` wt-on Joined read of a late-stamped file stays joined
    // without flipping: the late `!123` record never triggers the transition.
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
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
    let hash_under_bang =
        History::read_file_with_options(&path, timestamped_opts(b'!', true)).unwrap();
    assert_eq!(hash_under_bang.multiline_entries(), 0);
    fs::write(&path, b"!123\nx\ny\n").unwrap();
    let bang_under_bang =
        History::read_file_with_options(&path, timestamped_opts(b'!', true)).unwrap();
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
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();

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
fn history_files_preserve_non_utf8_bytes() {
    let (dir, path) = tmp_history_path();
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

#[test]
fn timestamp_marker_plain_first_records_group() {
    // Table over the marker byte for `custom_timestamp_...` (`!`) and
    // `explicit_hash_...` (`#`): guarded GNU 8.3-p6 plain-first fixtures.
    let cases: &[(&str, u8, &[u8], &[u8])] = &[
        ("bang", b'!', b"!1700000000", b"bang-later"),
        ("hash", b'#', b"#1700000000", b"hash-later"),
    ];
    for (n, marker, stamp, later) in cases.iter().copied() {
        let options = timestamped_opts(marker, false);
        let (dir, path) = tmp_history_path();
        let file = [b"plain-first\n".as_slice(), stamp, b"\n", later, b"\n"].concat();
        fs::write(&path, &file).unwrap();
        let before = current_unix_seconds_for_marker_tests();
        let full = History::read_file_with_options(&path, options).unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(full.multiline_entries(), 0, "{n}");
        assert_eq!(full.entries().len(), 2, "{n}");
        assert_eq!(full.entries()[0].line_bytes, b"plain-first", "{n}");
        let ts = full.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        assert_eq!(full.entries()[1].line_bytes, later, "{n}");
        let ts = full.entries()[1].timestamp.as_deref();
        assert_eq!(ts, Some(stamp), "{n}");
        let before = current_unix_seconds_for_marker_tests();
        let all = History::read_file_range_with_options(&path, 0, None, options).unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(all.entries().len(), 2, "{n}");
        assert_eq!(all.entries()[0].line_bytes, b"plain-first", "{n}");
        let ts = all.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        let ts = all.entries()[1].timestamp.as_deref();
        assert_eq!(ts, Some(stamp), "{n}");
        let before = current_unix_seconds_for_marker_tests();
        let first = History::read_file_range_with_options(&path, 0, Some(1), options).unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(first.entries().len(), 1, "{n}");
        assert_eq!(first.entries()[0].line_bytes, b"plain-first", "{n}");
        let ts = first.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        let second = History::read_file_range_with_options(&path, 1, None, options).unwrap();
        assert_eq!(second.entries().len(), 1, "{n}");
        assert_eq!(second.entries()[0].line_bytes, later, "{n}");
        let ts = second.entries()[0].timestamp.as_deref();
        assert_eq!(ts, Some(stamp), "{n}");
        let before = current_unix_seconds_for_marker_tests();
        let mut capped = History::new();
        capped
            .load_file_with_options(&path, Some(2), options)
            .unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(capped.entries().len(), 2, "{n}");
        assert_eq!(capped.entries()[0].line_bytes, b"plain-first", "{n}");
        let ts = capped.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        let ts = capped.entries()[1].timestamp.as_deref();
        assert_eq!(ts, Some(stamp), "{n}");
        let mut last = History::new();
        last.load_file_with_options(&path, Some(1), options)
            .unwrap();
        assert!(
            last.entries().iter().eq(full.entries().iter().skip(1)),
            "{n}"
        );
        let mut crange = History::new();
        crange
            .load_file_range_with_options(&path, 1, None, Some(1), options)
            .unwrap();
        assert!(
            crange.entries().iter().eq(full.entries().iter().skip(1)),
            "{n}"
        );
        let before = current_unix_seconds_for_marker_tests();
        let mut cfirst = History::new();
        cfirst
            .load_file_range_with_options(&path, 0, Some(1), Some(1), options)
            .unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(cfirst.entries().len(), 1, "{n}");
        assert_eq!(cfirst.entries()[0].line_bytes, b"plain-first", "{n}");
        let ts = cfirst.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        let joined = HistoryReadOptions {
            multiline: HistoryMultiline::Joined,
            ..options
        };
        let before = current_unix_seconds_for_marker_tests();
        let joined_full = History::read_file_with_options(&path, joined).unwrap();
        let after = current_unix_seconds_for_marker_tests();
        assert_eq!(joined_full.entries().len(), 2, "{n}");
        assert_eq!(joined_full.entries()[0].line_bytes, b"plain-first", "{n}");
        let ts = joined_full.entries()[0].timestamp.as_deref();
        assert_generated_marker_timestamp(ts, marker, before, after);
        assert_eq!(joined_full.entries()[1].line_bytes, later, "{n}");
        let ts = joined_full.entries()[1].timestamp.as_deref();
        assert_eq!(ts, Some(stamp), "{n}");
    }
    let (dir, path) = tmp_history_path();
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
}

#[test]
fn file_version_matches_the_pinned_gnu_constant() {
    // Pinned GNU History 8.3-p6 reports `history_file_version == 1` before
    // any read and after plain, timestamped, and range reads, timestamped
    // writes, and clears (see
    // `.github/scripts/readline-history-file-version.py`); the value never
    // derives from file contents. Sushline records the same value per
    // `History` on every successful read or load.
    // Reserved: remaining scenarios share the same value; only these two are asserted.
    let dir = tempfile::tempdir().unwrap();
    let stamped = dir.path().join("stamped");
    fs::write(&stamped, b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n").unwrap();

    assert_eq!(History::new().file_version(), 1);
    let history = History::read_file(&stamped).unwrap();
    assert_eq!(history.file_version(), 1);
}

#[test]
fn history_files_preserve_embedded_nul_bytes() {
    // The pinned GNU History 8.3 direct-library fixtures truncate each tested
    // command at its first NUL, skip a leading-NUL command, and read later
    // lines. The default Rust reader preserves the raw file bytes.
    let (dir, path) = tmp_history_path();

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

    loaded
        .write_file_with_options(&path, write_options(true))
        .unwrap();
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
fn explicit_nul_truncation_matches_pinned_full_file_fixtures() {
    let (dir, path) = tmp_history_path();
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
        preserved
            .write_file_with_options(&path, write_options(true))
            .unwrap();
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
fn nul_at_eof_policies_cover_both_multiline_modes() {
    let (dir, path) = tmp_history_path();
    struct Expected {
        preserved: &'static [&'static [u8]],
        truncated: &'static [&'static [u8]],
    }
    struct Fixture {
        bytes: &'static [u8],
        per_line: Expected,
        joined: Expected,
    }
    let fixtures = [
        Fixture {
            bytes: b"one\nignored\0tail",
            per_line: Expected {
                preserved: &[b"one"],
                truncated: &[b"one"],
            },
            joined: Expected {
                preserved: &[b"one"],
                truncated: &[b"one"],
            },
        },
        Fixture {
            bytes: b"one\nignored\0tail\n",
            per_line: Expected {
                preserved: &[b"one", b"ignored\0tail"],
                truncated: &[b"one", b"ignored"],
            },
            joined: Expected {
                preserved: &[b"one\nignored\0tail"],
                truncated: &[b"one\nignored"],
            },
        },
    ];
    // GNU 8.3's full-file probe covers PerLine; Joined expectations are the
    // explicit product policy. Both modes use the same NUL-at-EOF inputs.
    for (mode, multiline) in [
        ("PerLine", HistoryMultiline::PerLine),
        ("Joined", HistoryMultiline::Joined),
    ] {
        for fixture in &fixtures {
            let expected = match multiline {
                HistoryMultiline::PerLine => &fixture.per_line,
                HistoryMultiline::Joined => &fixture.joined,
            };
            let preserve_options = HistoryReadOptions {
                multiline,
                nul_policy: HistoryNulPolicy::Preserve,
                ..Default::default()
            };
            let truncate_options = HistoryReadOptions {
                multiline,
                nul_policy: HistoryNulPolicy::TruncateAtNul,
                ..Default::default()
            };
            fs::write(&path, fixture.bytes).unwrap();
            let preserved = History::read_file_with_options(&path, preserve_options).unwrap();
            assert_eq!(
                preserved
                    .entries()
                    .iter()
                    .map(|entry| entry.line_bytes.as_slice())
                    .collect::<Vec<_>>(),
                expected.preserved,
                "Preserve with {mode} for {:?}",
                fixture.bytes
            );
            if multiline == HistoryMultiline::PerLine {
                assert_eq!(
                    History::read_file(&path).unwrap().entries(),
                    preserved.entries()
                );
            }
            let truncated = History::read_file_with_options(&path, truncate_options).unwrap();
            assert_eq!(
                truncated
                    .entries()
                    .iter()
                    .map(|entry| entry.line_bytes.as_slice())
                    .collect::<Vec<_>>(),
                expected.truncated,
                "TruncateAtNul with {mode} for {:?}",
                fixture.bytes
            );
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
    let (dir, path) = tmp_history_path();
    fs::write(&path, "#0\nepoch\n#1700000000\nlater\n").unwrap();

    let loaded = History::read_file(&path).unwrap();
    assert_eq!(loaded.entries()[0].timestamp_seconds(), Some(0));
    assert_eq!(loaded.entries()[1].timestamp_seconds(), Some(1_700_000_000));
}

#[test]
fn treats_digits_with_trailing_junk_as_timestamp() {
    // Explicit PerLine: the default read now joins this timestamped fixture
    // same-read (GNU s2).
    let (dir, path) = tmp_history_path();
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
    let (dir, path) = tmp_history_path();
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
    loaded
        .write_file_with_options(&output, write_options(true))
        .unwrap();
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
    let (dir, path) = tmp_history_path();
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
    loaded
        .write_file_with_options(&output, write_options(true))
        .unwrap();
    assert_eq!(fs::read(&output).unwrap(), fixture);

    let reread = History::read_file(&output).unwrap();
    assert_eq!(reread.entries(), loaded.entries());
}

#[test]
fn preserves_timestamped_history_file_records() {
    let (dir, path) = tmp_history_path();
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
    loaded
        .append_file_with_options(&path, 2, append_options(true))
        .unwrap();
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
        .write_file_with_options(&timestamped, write_options(true))
        .unwrap();
    assert_eq!(
        fs::read_to_string(timestamped).unwrap(),
        "#1700000000\necho one\n# not timestamp\n#1700000001\nprintf two\n#1700000002\nprintf three\n"
    );
}

#[test]
fn late_timestamp_line_is_command_text_in_an_untimestamped_file() {
    // The pinned GNU History 8.3 full-file and range probes both read this
    // input's late timestamp-looking line as command text: the first physical
    // line selects the file format.
    let (dir, path) = tmp_history_path();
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
fn history_markers_match_only_ascii() {
    let mut history = History::new();
    history.push("echo old");
    let policy = HistoryExpansionPolicy::default();
    let expand = |markers: &str, input: &[u8]| {
        expand_history(
            input,
            &history,
            HistoryChars::parse(markers),
            &policy,
            |_| false,
        )
    };

    // The event prefix.
    for (markers, input, expected) in [
        ("!^#", "!!", "echo old"),
        ("@^#", "@@", "echo old"),
        ("ġ^#", "!!", "!!"),
        ("ġ^#", "ġġ", "ġġ"),
    ] {
        assert_eq!(
            expand(markers, input.as_bytes()).unwrap(),
            expected.as_bytes(),
            "markers {markers:?}, input {input:?}"
        );
    }
    assert!(get_history_event(b"!!", &history, HistoryChars::parse("ġ^#"), &policy).is_err());

    // The quick-substitution marker.
    for (markers, input, expected) in [
        ("!^#", "^old^new^", "echo new"),
        ("!#", "#old#new#", "echo new"),
        ("!ģ", "#old#new#", "#old#new#"),
        ("!ģ", "ģoldģnewģ", "ģoldģnewģ"),
    ] {
        assert_eq!(
            expand(markers, input.as_bytes()).unwrap(),
            expected.as_bytes(),
            "markers {markers:?}, input {input:?}"
        );
    }

    // The comment marker.
    for (markers, input, expected) in [
        ("!^#", b"# !!".as_slice(), b"# !!".as_slice()),
        ("!^ģ", b"# !!", b"# echo old"),
        // A Latin-1 character must not match the same-valued raw input byte.
        ("!^£", b"\xa3 !!", b"\xa3 echo old"),
        ("!^£", "£ !!".as_bytes(), "£ echo old".as_bytes()),
    ] {
        assert_eq!(
            expand(markers, input).unwrap(),
            expected,
            "markers {markers:?}, input {input:?}"
        );
    }
}

#[test]
fn timestamped_reads_strip_leading_blanks_and_drop_blank_only_gaps() {
    let (dir, path) = tmp_history_path();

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
    let (dir, path) = tmp_history_path();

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
fn explicit_options_reads_ignore_stored_comment_char() {
    let (dir, path) = tmp_history_path();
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
