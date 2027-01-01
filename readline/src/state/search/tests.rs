use super::*;
use history::History;

fn utf8_locale() -> Option<LocaleLowercase> {
    LocaleLowercase::new("C.UTF-8")
}

fn repeated_state(line: &str, query: &str, offset: usize) -> ReverseSearchState {
    ReverseSearchState {
        query: query.as_bytes().to_vec(),
        direction: SearchDirection::Backward,
        selection: SearchSelection {
            location: Some(SearchLocation::History(0)),
            displayed_line: Some(line.as_bytes().to_vec()),
            last_offset: Some(offset),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn initial_forward_state(line: &str, query: &str, point: usize) -> ReverseSearchState {
    ReverseSearchState {
        query: query.as_bytes().to_vec(),
        direction: SearchDirection::Forward,
        origin: SearchSnapshot {
            line: line.as_bytes().to_vec(),
            ..Default::default()
        },
        origin_point: point,
        ..Default::default()
    }
}

#[test]
fn initial_backward_search_matches_unsaved_line_before_history() {
    let mut history = History::new();
    history.push("abcabc");
    history.push("mid");
    history.push("xabc");
    let mut unsaved = ReverseSearchState {
        query: b"abc".to_vec(),
        origin: SearchSnapshot {
            line: b"abcabc".to_vec(),
            history_pos: history.entries().len(),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(update_reverse_search_match(
        &mut unsaved,
        &history,
        false,
        false,
        None
    ));
    assert_eq!(unsaved.selection.history_index(), None);
    assert_eq!(
        unsaved.selection.displayed_line.as_deref(),
        Some(&b"abcabc"[..])
    );
    assert!(unsaved.selection.is_draft());
    assert!(update_reverse_search_match(
        &mut unsaved,
        &history,
        true,
        false,
        None
    ));
    assert_eq!(unsaved.selection.history_index(), Some(2));
    assert_eq!(
        unsaved.selection.displayed_line.as_deref(),
        Some(&b"xabc"[..])
    );
    assert!(!unsaved.selection.is_draft());

    // An entry-owned line keeps the recalled history ordering.
    let mut recalled = ReverseSearchState {
        origin: SearchSnapshot {
            history_entry_index: Some(2),
            ..unsaved.origin.clone()
        },
        ..unsaved
    };
    recalled.selection.location = None;
    recalled.selection.displayed_line = None;
    recalled.selection.last_offset = None;
    assert!(update_reverse_search_match(
        &mut recalled,
        &history,
        false,
        false,
        None
    ));
    assert_eq!(recalled.selection.history_index(), Some(2));
}

#[test]
fn initial_forward_search_skips_the_point_entry_without_a_later_occurrence() {
    let mut history = History::new();
    history.push("abcabc");
    history.push("mid");
    history.push("xxxabc");
    for (point, expected_index, expected_line) in [
        (3, Some(0), "abcabc"),
        (4, Some(2), "xxxabc"),
        (6, Some(2), "xxxabc"),
    ] {
        let mut search = initial_forward_state("abcabc", "abc", point);
        assert!(
            update_reverse_search_match(&mut search, &history, false, false, None),
            "point {point}"
        );
        assert_eq!(
            search.selection.history_index(),
            expected_index,
            "point {point}"
        );
        assert_eq!(
            search.selection.displayed_line.as_deref(),
            Some(expected_line.as_bytes()),
            "point {point}"
        );
    }

    // With no newer match the cursor entry is still searched from its
    // start, as GNU does when the point has no occurrence ahead of it.
    let mut shorter = History::new();
    shorter.push("abcabc");
    shorter.push("mid");
    let mut search = initial_forward_state("abcabc", "abc", 6);
    assert!(update_reverse_search_match(
        &mut search,
        &shorter,
        false,
        false,
        None
    ));
    assert_eq!(search.selection.history_index(), Some(0));
    assert_eq!(
        search.selection.displayed_line.as_deref(),
        Some("abcabc".as_bytes())
    );
}

#[test]
fn forward_search_exempts_only_the_cursor_entry_from_the_short_line_skip() {
    let Some(locale) = utf8_locale() else {
        return;
    };
    let mut history = History::new();
    history.push("abc");
    history.push("k");
    // The Kelvin sign folds to k under the locale, but "k" is shorter
    // than its first character, so GNU skips that moved-to entry. The
    // exemption belongs to the cursor entry, not to the scan start.
    let mut search = initial_forward_state("abc", "\u{212a}", 0);
    assert!(!update_reverse_search_match(
        &mut search,
        &history,
        false,
        true,
        Some(&locale)
    ));
    assert_eq!(search.selection.history_index(), None);
}

#[test]
fn repeated_match_offset_finds_overlaps_without_rescanning_prefixes() {
    let line = format!("{}Q", "x".repeat(8_000));
    let state = repeated_state(&line, "Q", 8_000);
    assert_eq!(repeated_match_offset(&state, false, None), None);

    for (line, query, offset, expected) in [
        ("aaaa", "aa", 2, Some(1)),
        ("aaaa", "aa", 1, Some(0)),
        ("aXaXa", "aXa", 2, Some(0)),
    ] {
        let state = repeated_state(line, query, offset);
        assert_eq!(repeated_match_offset(&state, false, None), expected);
    }

    if !cfg!(target_os = "windows") {
        let locale = utf8_locale().expect("C.UTF-8 locale");
        for (line, query, offset, expected) in
            [("iii", "İİ", 1, Some(0)), ("iiii", "İİ", 2, Some(1))]
        {
            let state = repeated_state(line, query, offset);
            assert_eq!(repeated_match_offset(&state, true, Some(&locale)), expected);
        }
    }
}

// Synthetic valid-UTF-8 matchers deliberately distinguish I from i.
// These exercise locale rejection independently of installed locales; they
// are not evidence about a Turkish runtime or oracle.
fn identity_prefix(line: &[u8]) -> bool {
    std::str::from_utf8(line).unwrap().starts_with('i')
}

fn identity_substring(line: &[u8]) -> bool {
    std::str::from_utf8(line).unwrap().contains('i')
}

#[test]
fn locale_prefix_rejection_restores_cursor_and_preserves_current_edit() {
    for start in [1, 2] {
        let mut history = History::new();
        history.push("I older");
        history.push("I newer");
        history.set_pos(start);
        assert_eq!(
            history_prefix_backward_matching(
                &mut history,
                b"i",
                b"saved edit".to_vec(),
                identity_prefix,
            ),
            None
        );
        assert_eq!(history.where_history(), start);
        if start == 2 {
            // The failed backward search must still save the current edit.
            // A failed forward prefix search preserves the current line
            // (Bash 5.3 PTY: forward past the newest match stays instead
            // of returning to the saved edit).
            history.set_pos(0);
            assert_eq!(
                history_prefix_forward_matching(&mut history, identity_prefix),
                None
            );
            assert_eq!(history.where_history(), 0);
            history.set_pos(2);
            assert_eq!(
                history_prefix_forward_matching(&mut history, identity_prefix),
                None
            );
        }
    }
}

#[test]
fn locale_substring_rejection_restores_cursor_and_preserves_current_edit() {
    for start in [1, 2] {
        let mut history = History::new();
        history.push("x I older");
        history.push("x I newer");
        history.set_pos(start);
        assert_eq!(
            history_substring_backward_matching(
                &mut history,
                b"i",
                b"saved edit".to_vec(),
                identity_substring,
            ),
            None
        );
        assert_eq!(history.where_history(), start);
        if start == 2 {
            history.set_pos(0);
            assert_eq!(history.end_bytes(), Some(b"saved edit".to_vec()));
        }
    }

    let mut history = History::new();
    history.push("x I older");
    history.push("x I newer");
    history.reset_cursor();
    assert_eq!(
        history_substring_forward_matching(
            &mut history,
            b"i",
            b"saved edit".to_vec(),
            identity_substring,
        ),
        None
    );
    assert_eq!(history.where_history(), 2);
    history.set_pos(0);
    assert_eq!(
        history_substring_forward_matching(
            &mut history,
            b"i",
            b"ignored edit".to_vec(),
            identity_substring,
        ),
        None
    );
    assert_eq!(history.where_history(), 0);
    assert_eq!(history.end_bytes(), Some(b"saved edit".to_vec()));
}

#[test]
fn locale_matcher_skips_ascii_only_matches_in_both_directions() {
    let mut history = History::new();
    history.push("i older");
    history.push("I center");
    history.push("i newer");
    history.reset_cursor();
    assert_eq!(
        history_prefix_backward_matching(&mut history, b"i", Vec::new(), identity_prefix),
        Some(b"i newer".to_vec())
    );
    assert_eq!(history.where_history(), 2);
    assert_eq!(
        history_substring_backward_matching(&mut history, b"i", Vec::new(), identity_substring),
        Some(b"i older".to_vec())
    );
    assert_eq!(history.where_history(), 0);
    assert_eq!(
        history_prefix_forward_matching(&mut history, identity_prefix),
        Some(b"i newer".to_vec())
    );
    assert_eq!(history.where_history(), 2);
    history.set_pos(0);
    assert_eq!(
        history_substring_forward_matching(&mut history, b"i", Vec::new(), identity_substring),
        Some(b"i newer".to_vec())
    );
    assert_eq!(history.where_history(), 2);
}

#[test]
fn locale_wrappers_keep_per_input_ascii_fallback() {
    let locale = utf8_locale();
    for locale in [None, locale.as_ref()] {
        for (line, query) in [
            (b"I\xff".as_slice(), b"i".as_slice()),
            (b"I\xff".as_slice(), b"i\xff".as_slice()),
            (b"I".as_slice(), b"i".as_slice()),
        ] {
            let mut history = History::new();
            history.push_bytes(line.to_vec());
            history.push("unrelated");
            history.push_bytes(line.to_vec());
            history.reset_cursor();
            assert_eq!(
                history_prefix_backward_with_locale(&mut history, query, Vec::new(), true, locale,),
                Some(line.to_vec())
            );
            assert_eq!(history.where_history(), 2);
            assert_eq!(
                history_substring_backward_with_locale(
                    &mut history,
                    query,
                    Vec::new(),
                    true,
                    locale,
                ),
                Some(line.to_vec())
            );
            assert_eq!(history.where_history(), 0);
            assert_eq!(
                history_prefix_forward_with_locale(&mut history, query, true, locale),
                Some(line.to_vec())
            );
            assert_eq!(history.where_history(), 2);
            history.set_pos(0);
            assert_eq!(
                history_substring_forward_with_locale(
                    &mut history,
                    query,
                    Vec::new(),
                    true,
                    locale,
                ),
                Some(line.to_vec())
            );
            assert_eq!(history.where_history(), 2);
        }
    }
}

#[test]
fn locale_matching_follows_the_measured_one_to_one_matrix() {
    let Some(locale) = utf8_locale() else {
        return;
    };
    // `Ä`/`ä` is the stable cross-platform pair; Windows NLS mappings
    // beyond it are not assumed to equal POSIX.
    assert_eq!(
        search_bytes_offset("Ä".as_bytes(), "ä".as_bytes(), true, Some(&locale), false),
        Some(0),
        "Ä/ä"
    );
    if cfg!(target_os = "windows") {
        return;
    }
    for (uppercase, lowercase) in [("Σ", "σ"), ("K", "k"), ("İ", "i"), ("ẞ", "ß")] {
        assert_eq!(
            search_bytes_offset(
                uppercase.as_bytes(),
                lowercase.as_bytes(),
                true,
                Some(&locale),
                false,
            ),
            Some(0),
            "{uppercase}/{lowercase}"
        );
    }
    assert_eq!(
        search_bytes_offset("Σ".as_bytes(), "ς".as_bytes(), true, Some(&locale), false),
        None
    );
    assert_eq!(
        search_bytes_offset("ß".as_bytes(), b"ss", true, Some(&locale), false),
        None
    );
    assert_eq!(
        search_bytes_offset("ss".as_bytes(), "ß".as_bytes(), true, Some(&locale), false),
        None
    );
}

#[test]
fn locale_search_returns_original_byte_offset_and_history_path_uses_it() {
    #[cfg(target_os = "windows")]
    let locale = utf8_locale().expect("Windows invariant UTF-8 locale");
    #[cfg(not(target_os = "windows"))]
    let Some(locale) = utf8_locale() else {
        return;
    };
    let line = "x ÄLPHA";
    assert_eq!(
        search_bytes_offset(
            line.as_bytes(),
            "älp".as_bytes(),
            true,
            Some(&locale),
            false
        ),
        Some(2)
    );

    let mut history = History::new();
    history.push(line);
    history.set_pos(1);
    let found = history_search_with_locale(
        &mut history,
        "älp".as_bytes(),
        HistoryDirection::Previous,
        true,
        Some(&locale),
    )
    .unwrap();
    assert_eq!(found.entry_index, 0);
    assert_eq!(found.byte_offset, 2);

    let mut prefix = History::new();
    prefix.push("ÄLPHA");
    prefix.reset_cursor();
    assert_eq!(
        history_prefix_backward_with_locale(
            &mut prefix,
            "älp".as_bytes(),
            Vec::new(),
            true,
            Some(&locale),
        ),
        Some("ÄLPHA".as_bytes().to_vec())
    );

    let mut forward = History::new();
    forward.push("ÄLPHA old");
    forward.push("ÄLPHA new");
    forward.set_pos(0);
    assert_eq!(
        history_prefix_forward_with_locale(&mut forward, "älp".as_bytes(), true, Some(&locale),),
        Some("ÄLPHA new".as_bytes().to_vec())
    );
    forward.set_pos(0);
    assert_eq!(
        history_substring_forward_with_locale(
            &mut forward,
            "älp".as_bytes(),
            Vec::new(),
            true,
            Some(&locale),
        ),
        Some("ÄLPHA new".as_bytes().to_vec())
    );
    forward.set_pos(2);
    assert_eq!(
        history_substring_backward_with_locale(
            &mut forward,
            "älp".as_bytes(),
            Vec::new(),
            true,
            Some(&locale),
        ),
        Some("ÄLPHA new".as_bytes().to_vec())
    );
}

#[test]
fn missing_or_non_utf8_locale_and_invalid_input_fall_back_to_ascii_bytes() {
    assert_eq!(
        search_bytes_offset(b"ALPHA", b"alpha", true, None, false),
        Some(0)
    );
    assert_eq!(
        search_bytes_offset("Ä".as_bytes(), "ä".as_bytes(), true, None, false),
        None
    );
    if let Some(c_locale) = LocaleLowercase::new("C") {
        assert_eq!(
            search_bytes_offset("Ä".as_bytes(), "ä".as_bytes(), true, Some(&c_locale), false),
            None
        );
        assert_eq!(
            search_bytes_offset(b"ALPHA", b"alpha", true, Some(&c_locale), false),
            Some(0)
        );
    }
    if let Some(locale) = utf8_locale() {
        assert_eq!(
            search_bytes_offset(b"\xff ALPHA", b"\xff alpha", true, Some(&locale), false),
            Some(0)
        );
        let invalid_haystack = [0xff, b' ', 0xc3, 0x84];
        let invalid_needle = [0xff, b' ', 0xc3, 0xa4];
        assert_eq!(
            search_bytes_offset(
                &invalid_haystack,
                &invalid_needle,
                true,
                Some(&locale),
                false
            ),
            None
        );
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "windows"
)))]
#[test]
fn fallback_unicode_default_matches_a_umlaut() {
    let locale = LocaleLowercase::unicode_default().expect("unicode default is available");
    assert_eq!(
        search_bytes_offset(
            "\u{00C4}".as_bytes(),
            "\u{00E4}".as_bytes(),
            true,
            Some(&locale),
            false
        ),
        Some(0)
    );
    assert_eq!(
        search_bytes_offset(
            "\u{00E4}".as_bytes(),
            "\u{00C4}".as_bytes(),
            true,
            Some(&locale),
            false
        ),
        Some(0)
    );
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "windows"
)))]
#[test]
fn fallback_unicode_default_preserves_width_changing_pairs() {
    let locale = LocaleLowercase::unicode_default().expect("unicode default is available");
    // Kelvin sign (U+212A) must not match 'k': widths differ (3 vs 1).
    assert_eq!(
        search_bytes_offset("\u{212A}".as_bytes(), b"k", true, Some(&locale), false),
        None
    );
    assert_eq!(
        search_bytes_offset(b"k", "\u{212A}".as_bytes(), true, Some(&locale), false),
        None
    );
    // Capital sharp S (U+1E9E) must not match 'ß' (U+00DF): widths differ (3 vs 2).
    assert_eq!(
        search_bytes_offset(
            "\u{1E9E}".as_bytes(),
            "\u{00DF}".as_bytes(),
            true,
            Some(&locale),
            false
        ),
        None
    );
    assert_eq!(
        search_bytes_offset(
            "\u{00DF}".as_bytes(),
            "\u{1E9E}".as_bytes(),
            true,
            Some(&locale),
            false
        ),
        None
    );
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "windows"
)))]
#[test]
fn fallback_unicode_default_preserves_expanding_dotted_capital_i() {
    let locale = LocaleLowercase::unicode_default().expect("unicode default is available");
    // \u{0130} expands on lowercase, so it must not match 'i'.
    assert_eq!(
        search_bytes_offset("\u{0130}".as_bytes(), b"i", true, Some(&locale), false),
        None
    );
    assert_eq!(
        search_bytes_offset(b"i", "\u{0130}".as_bytes(), true, Some(&locale), false),
        None
    );
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "windows"
)))]
#[test]
fn fallback_unicode_default_keeps_invalid_bytes_on_byte_fallback() {
    let locale = LocaleLowercase::unicode_default().expect("unicode default is available");
    assert_eq!(
        search_bytes_offset(b"\xff ALPHA", b"\xff alpha", true, Some(&locale), false),
        Some(0)
    );
    let invalid_haystack = [0xff, b' ', 0xc3, 0x84];
    let invalid_needle = [0xff, b' ', 0xc3, 0xa4];
    assert_eq!(
        search_bytes_offset(
            &invalid_haystack,
            &invalid_needle,
            true,
            Some(&locale),
            false
        ),
        None
    );
}

#[test]
fn match_offsets_from_end_keeps_overlapping_and_multibyte_occurrences() {
    let no_locale = None;
    assert_eq!(
        match_offsets_from_end(b"aaaa", b"aa", false, no_locale).collect::<Vec<_>>(),
        vec![2, 1, 0]
    );
    assert_eq!(
        match_offsets_from_end("äää".as_bytes(), "ä".as_bytes(), false, no_locale)
            .collect::<Vec<_>>(),
        vec![4, 2, 0]
    );
    assert_eq!(
        match_offsets_from_end("äxäxäxZ".as_bytes(), "ä".as_bytes(), false, no_locale)
            .collect::<Vec<_>>(),
        vec![6, 3, 0]
    );
}
