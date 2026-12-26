use super::*;

#[test]
fn history_expansion_absolute_numbers_follow_stifled_append_base() {
    // Capped append and later reductions preserve absolute event numbers,
    // rather than renumbering the surviving suffix from its resident ordinal.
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
    assert_eq!(stifled_after_add.event_base(), Some(2));
    assert!(expand(&stifled_after_add, b"!1").is_err());
    assert_eq!(expand(&stifled_after_add, b"!2").unwrap(), b"echo bravo");
    assert_eq!(expand(&stifled_after_add, b"!3").unwrap(), b"echo charlie");
    assert!(expand(&stifled_after_add, b"!4").is_err());
    stifled_after_add.push("echo delta");
    assert_eq!(stifled_after_add.event_base(), Some(3));
    assert!(expand(&stifled_after_add, b"!1").is_err());
    assert!(expand(&stifled_after_add, b"!2").is_err());
    assert_eq!(expand(&stifled_after_add, b"!3").unwrap(), b"echo charlie");
    assert_eq!(expand(&stifled_after_add, b"!4").unwrap(), b"echo delta");
    assert!(expand(&stifled_after_add, b"!5").is_err());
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

    // Clear begins a new event-number sequence even with a cap still active.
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
fn retention_trims_preserve_survivor_event_numbers_and_reject_evicted_numbers() {
    let policy = HistoryExpansionPolicy::default();
    let expand = |history: &History, line: &[u8]| {
        expand_history(line, history, HistoryChars::parse("!^#"), &policy, |_| {
            false
        })
    };
    let add_five = |history: &mut History| {
        for line in ["A", "B", "C", "D", "E"] {
            history.push(line);
        }
    };

    let mut after_add = History::new();
    add_five(&mut after_add);
    assert_eq!(expand(&after_add, b"!3").unwrap(), b"C");
    after_add.stifle(3);
    assert_eq!(after_add.event_base(), Some(3));
    assert!(expand(&after_add, b"!1").is_err());
    assert!(expand(&after_add, b"!2").is_err());
    assert_eq!(expand(&after_add, b"!3").unwrap(), b"C");
    assert_eq!(expand(&after_add, b"!4").unwrap(), b"D");
    assert_eq!(expand(&after_add, b"!5").unwrap(), b"E");
    assert!(expand(&after_add, b"!6").is_err());

    after_add.stifle(2);
    assert_eq!(after_add.event_base(), Some(4));
    assert!(expand(&after_add, b"!3").is_err());
    assert_eq!(expand(&after_add, b"!4").unwrap(), b"D");
    assert_eq!(expand(&after_add, b"!5").unwrap(), b"E");
    assert!(expand(&after_add, b"!6").is_err());

    let mut reduced_after_capped_appends = History::new();
    reduced_after_capped_appends.stifle(3);
    add_five(&mut reduced_after_capped_appends);
    assert_eq!(reduced_after_capped_appends.event_base(), Some(3));
    assert_eq!(expand(&reduced_after_capped_appends, b"!3").unwrap(), b"C");
    reduced_after_capped_appends.stifle(2);
    assert_eq!(reduced_after_capped_appends.event_base(), Some(4));
    assert!(expand(&reduced_after_capped_appends, b"!3").is_err());
    assert_eq!(expand(&reduced_after_capped_appends, b"!4").unwrap(), b"D");
    assert_eq!(expand(&reduced_after_capped_appends, b"!5").unwrap(), b"E");
}

#[test]
fn zero_cap_discards_pushes_and_file_imports_without_advancing_event_base() {
    let policy = HistoryExpansionPolicy::default();
    let expand = |history: &History, line: &[u8]| {
        expand_history(line, history, HistoryChars::parse("!^#"), &policy, |_| {
            false
        })
    };

    let mut capped_before_add = History::new();
    capped_before_add.stifle(0);
    for line in ["A", "B", "C", "D", "E"] {
        capped_before_add.push(line);
    }
    assert!(capped_before_add.is_empty());
    assert_eq!(capped_before_add.event_base(), Some(1));
    assert_eq!(capped_before_add.unstifle(), Some(0));
    capped_before_add.push("after");
    assert_eq!(expand(&capped_before_add, b"!1").unwrap(), b"after");

    let mut capped_after_add = History::new();
    for line in ["A", "B", "C", "D", "E"] {
        capped_after_add.push(line);
    }
    capped_after_add.stifle(0);
    assert!(capped_after_add.is_empty());
    assert_eq!(capped_after_add.event_base(), Some(6));
    assert!(expand(&capped_after_add, b"!5").is_err());
    capped_after_add.push("discarded");
    assert_eq!(capped_after_add.event_base(), Some(6));
    assert_eq!(capped_after_add.unstifle(), Some(0));
    capped_after_add.push("after");
    assert!(expand(&capped_after_add, b"!5").is_err());
    assert_eq!(expand(&capped_after_add, b"!6").unwrap(), b"after");

    let (dir, path) = tmp_history_path();
    fs::write(&path, b"A\nB\nC\nD\nE\n").unwrap();
    let mut capped_load = History::new();
    capped_load.stifle(0);
    capped_load.load_file(&path, None).unwrap();
    assert!(capped_load.is_empty());
    assert_eq!(capped_load.event_base(), Some(1));

    let mut per_load_zero = History::new();
    per_load_zero.push("old-a");
    per_load_zero.push("old-b");
    per_load_zero.load_file(&path, Some(0)).unwrap();
    assert!(per_load_zero.is_empty());
    assert_eq!(per_load_zero.event_base(), Some(3));
    per_load_zero.push("after");
    assert!(expand(&per_load_zero, b"!1").is_err());
    assert!(expand(&per_load_zero, b"!2").is_err());
    assert_eq!(expand(&per_load_zero, b"!3").unwrap(), b"after");
    drop(dir);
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
    for (event, expected_root, expected_extension) in [
        ("a.b/c", "a", ".b/c"),
        ("foo", "foo", "foo"),
        ("foo/", "foo/", "foo/"),
        ("/", "/", "/"),
        ("echo foo", "echo foo", "echo foo"),
    ] {
        assert_history_expansion_cases(
            event,
            &[
                ("!!:r", expected_root.as_bytes()),
                ("!!:e", expected_extension.as_bytes()),
            ],
        );
    }
}

#[test]
fn history_head_and_tail_modifiers_use_byte_string_slash_rules() {
    for (event, expected_head, expected_tail) in [
        ("foo", "foo", "foo"),
        ("/foo", "", "foo"),
        ("foo/", "foo", ""),
        ("/", "", ""),
        ("a//", "a/", ""),
        ("a//b", "a/", "b"),
    ] {
        assert_history_expansion_cases(
            event,
            &[
                ("!!:h", expected_head.as_bytes()),
                ("!!:t", expected_tail.as_bytes()),
            ],
        );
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
fn history_expansion_caret_ranges() {
    // Short form: `!^`.
    assert_caret_range_cases(
        "cmd a b c d",
        &[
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
        &[("!^-0", "^-0")],
    );
    assert_caret_range_cases(
        "gamma delta",
        &[("!^-", ""), ("!^-$", "delta"), ("!^-1", "delta")],
        &[("!^-2", "^-2")],
    );

    // Colon form: `!!:^`.
    assert_caret_range_cases(
        "cmd a b c d",
        &[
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
        &[("!!:^-5", "^-5")],
    );
    assert_caret_range_cases(
        "gamma delta",
        &[("!!:^-", ""), ("!!:^-1", "delta"), ("!!:^-$", "delta")],
        &[("!!:^-2", "^-2")],
    );

    let empty = History::new();
    let histchars = HistoryChars::parse("!^#");
    let policy = HistoryExpansionPolicy::default();
    assert_eq!(
        expand_history(b"!^-1", &empty, histchars, &policy, |_| false),
        Err(HistoryExpansionError::EventNotFound("!^".to_string()))
    );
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
fn word_designator_selects_gnu_words_and_stops_at_the_designator_end() {
    // The designator forms GNU Bash 5.3 accepts, with the words it selects
    // from the entry `echo zero one two three`.
    assert_history_expansion_cases(
        "echo zero one two three",
        &[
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
        ],
    );

    // GNU Bash 5.3 reads the designator and stops where the designator
    // ends, so the text that follows is literal: `!!:1/2` is the first word
    // with `/2` appended, and `!!:1h` keeps the letter with it.
    assert_history_expansion_cases(
        "echo zero one two three",
        &[
            ("!!:1/2", b"zero/2".as_slice()),
            ("!!:1.txt", b"zero.txt".as_slice()),
            ("!!:1,2", b"zero,2".as_slice()),
            ("!!:1]", b"zero]".as_slice()),
            ("!!:1=", b"zero=".as_slice()),
            ("!!:1/2/3", b"zero/2/3".as_slice()),
            ("!!:1h", b"zeroh".as_slice()),
            ("!!:1&", b"zero&".as_slice()),
        ],
    );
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
fn history_tokenize_matches_gnu_word_rules() {
    let policy = HistoryExpansionPolicy::default();
    for (line, expected) in [
        // GNU History's default whitespace classes.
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
        // A comment-looking word is a word, not a comment.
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
        // Parameter, arithmetic, command and process substitutions split at
        // spaces unless a matching delimiter keeps them together.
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
        // Nested command delimiters scan quotes and backticks.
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
            b"echo `echo a b` z".as_slice(),
            vec![b"echo".as_slice(), b"`echo a b`", b"z"],
        ),
        // Here-string redirections stay one word.
        (
            b"echo 3<<<value".as_slice(),
            vec![b"echo".as_slice(), b"3<<<", b"value"],
        ),
        (
            b"echo <<<value".as_slice(),
            vec![b"echo".as_slice(), b"<<<", b"value"],
        ),
        // GNU libhistory experiment 2d4373f5f4eb4578b36f89fbcbcd9cc1 keeps
        // an ampersand following the operator outside the `<<<` redirection word.
        (
            b"echo 3<<<&1".as_slice(),
            vec![b"echo".as_slice(), b"3<<<", b"&", b"1"],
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
}

#[test]
fn history_tokenize_agrees_with_arg_extract_and_expansion() {
    let policy = HistoryExpansionPolicy::default();
    let histchars = HistoryChars::parse("!^#");
    for (event, typed, expected) in [
        (
            b"echo a\x0cb other".as_slice(),
            "!!:1",
            b"a\x0cb".as_slice(),
        ),
        (b"echo #comment trailing", "!!:1", b"#comment"),
        (b"echo ${v:-a b} z", "!!:1", b"${v:-a"),
        (
            br#"echo $(echo `printf ")"` a) z"#,
            "!!:1",
            br#"$(echo `printf ")"` a) z"#,
        ),
        (b"echo 3<<<value tail", "!!:1", b"3<<<"),
        (b"echo 3<<<value tail", "!!:2", b"value"),
        (b"echo 3<<<value tail", "!!:$", b"tail"),
    ] {
        let mut history = History::new();
        history.push(std::str::from_utf8(event).unwrap());
        assert_eq!(
            expand_history(typed.as_bytes(), &history, histchars, &policy, |_| false).unwrap(),
            expected.to_vec(),
            "event {event:?}, typed {typed:?}"
        );
    }
    for (event, first, last, expected) in [
        (
            b"echo a\x0cb other".as_slice(),
            1,
            1,
            Some(b"a\x0cb".to_vec()),
        ),
        (
            b"echo #comment trailing",
            1,
            2,
            Some(b"#comment trailing".to_vec()),
        ),
        (b"echo ${v:-a b} z", 1, 2, Some(b"${v:-a b}".to_vec())),
        (
            br#"echo $(echo `printf ")"` a) z"#,
            1,
            1,
            Some(br#"$(echo `printf ")"` a) z"#.to_vec()),
        ),
        (b"echo 3<<<value tail", 1, 2, Some(b"3<<< value".to_vec())),
    ] {
        assert_eq!(
            history_arg_extract(first, last, event, &policy),
            expected,
            "event {event:?}"
        );
    }
}

#[test]
fn history_arg_extract_keeps_numeric_indices_distinct_from_last() {
    let policy = HistoryExpansionPolicy::default();
    let line = b"echo alpha beta";
    assert_eq!(
        history_arg_extract(1, 2, line, &policy),
        Some(b"alpha beta".to_vec())
    );
    assert_eq!(history_arg_extract(1, 3, line, &policy), None);
    assert_eq!(history_arg_extract(2, 1, line, &policy), Some(Vec::new()));
    for (end, expected) in [
        (1, Some(Vec::new())),
        (2, Some(b"beta".to_vec())),
        (3, None),
    ] {
        assert_eq!(
            history_arg_extract(HistoryWordIndex::Last, end, line, &policy),
            expected
        );
    }
    assert_eq!(
        history_arg_extract(
            HistoryWordIndex::Last,
            HistoryWordIndex::Last,
            line,
            &policy
        ),
        Some(b"beta".to_vec())
    );
    assert_eq!(
        history_arg_extract(1, HistoryWordIndex::Last, line, &policy),
        Some(b"alpha beta".to_vec())
    );

    let mut history = History::new();
    history.push("echo alpha beta");
    assert!(
        expand_history(
            b"!!:36",
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .is_err()
    );
    assert_eq!(
        expand_history(
            b"!!:$",
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap(),
        b"beta"
    );

    let long_line = format!(
        "echo {}",
        (1..=40)
            .map(|index| format!("a{index}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    assert_eq!(
        history_arg_extract(36, 36, long_line.as_bytes(), &policy),
        Some(b"a36".to_vec())
    );
    assert_eq!(
        history_arg_extract(
            HistoryWordIndex::Last,
            HistoryWordIndex::Last,
            long_line.as_bytes(),
            &policy
        ),
        Some(b"a40".to_vec())
    );
    history.clear();
    history.push(&long_line);
    assert_eq!(
        expand_history(
            b"!!:36",
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap(),
        b"a36"
    );
    assert_eq!(
        expand_history(
            b"!!:$",
            &history,
            HistoryChars::parse("!^#"),
            &policy,
            |_| false,
        )
        .unwrap(),
        b"a40"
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
    assert_eq!(history_arg_extract(4, 2, line, &policy), Some(Vec::new()));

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
fn history_expansion_percent_without_a_match_is_empty() {
    // Cold start: !:% is the first expansion call in a fresh stateful session.
    {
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
    // After a first failed substring search, no matched word is left for !:%.
    {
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
}

#[test]
fn history_expansion_reuses_search_state_after_clear_and_reseed_in_pinned_fixture() {
    // Each pinned GNU 8.3 case remembers the `alpha` substring search, clears
    // history, reseeds it, then exercises a different retained-state outcome.
    for (case, query, expected) in [
        ("event search", "!??", "echo alpha-new"),
        ("matched-word percent", "!:%", "alpha"),
        ("empty-old substitution", "!-2:s//OMEGA/", "echo OMEGA-new"),
    ] {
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
        assert_eq!(matched.status, HistoryExpansionStatus::Expanded, "{case}");
        assert_eq!(matched.line, b"echo alpha", "{case}");
        assert_eq!(history.len(), 2, "{case}");
        history.clear();
        assert_eq!(history.len(), 0, "{case}");
        history.push("echo alpha-new");
        history.push("echo gamma");
        assert_eq!(history.len(), 2, "{case}");

        let result = expand_history_with_status_with_state(
            query.as_bytes(),
            &history,
            histchars,
            &policy,
            &mut state,
            |_| false,
        )
        .unwrap();
        assert_eq!(result.status, HistoryExpansionStatus::Expanded, "{case}");
        assert_eq!(result.line, expected.as_bytes(), "{case}");
    }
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
fn history_expansion_percent_uses_the_matched_word() {
    // The `%` expansion immediately follows a failed substring search in the same session.
    {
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
    // GNU selects `%` from the substring match offset, and a repeated needle yields the later word.
    {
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
fn history_expansion_substitution_memory_across_calls() {
    // & repeats the previous substitution and empty-old reuses it across calls.
    {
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
    // A parsed ordinary, global, per-word or quick substitution is remembered before replacement, so a no-match failure replaces stale state.
    {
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
                expand_history_with_state(failed, &history, histchars, &policy, &mut state, |_| {
                    false
                }),
                Err(HistoryExpansionError::SubstitutionFailed),
                "{}",
                String::from_utf8_lossy(failed),
            );
            assert_eq!(
                expand_history_with_state(
                    b"!!:&",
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
fn pinned_history_tokenize_and_arg_extract_match_measured_c_library() {
    // Differential against the pinned GNU History 8.3 patch level 6 report
    // produced by `.github/scripts/history-tokenize.sh`. The report drives the
    // comparisons: its `case=` inputs are decoded and fed to the Rust APIs,
    // whose byte vectors are compared with the measured `*_tokenize:` and
    // `*_arg<first>_<last>_hex=` payloads. Only the label sets are pinned
    // here, so no GNU output bytes are hardcoded. This checks History word handling, not shell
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
        "arg_end_oob",
        "arg_reversed",
        "arg_last_word",
        "arg_to_last",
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
    // Cases whose report lines also carry an indexed `history_arg_extract`
    // measurement for the same input.
    const ARG_LABELS: &[&str] = &[
        "ws_event",
        "arg_end_oob",
        "arg_reversed",
        "arg_last_word",
        "arg_to_last",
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
            let (first_text, last_text) = indices
                .split_once('_')
                .unwrap_or_else(|| panic!("{label}: malformed arg indices {line:?}"));
            assert!(
                !first_text.is_empty()
                    && !last_text.is_empty()
                    && first_text.bytes().all(|byte| byte.is_ascii_digit())
                    && last_text.bytes().all(|byte| byte.is_ascii_digit()),
                "{label}: malformed arg indices {line:?}"
            );
            let first = first_text
                .parse()
                .unwrap_or_else(|_| panic!("{label}: invalid first arg index {line:?}"));
            let last = last_text
                .parse()
                .unwrap_or_else(|_| panic!("{label}: invalid last arg index {line:?}"));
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

    // GNU's C range API overloads 36 (`$`) as the last-word sentinel. Map
    // that measured sentinel to the explicit Rust selector; numeric index 36
    // is tested independently above because the C API cannot express it.
    let rust_selector = |index| {
        if index == b'$' as usize {
            HistoryWordIndex::Last
        } else {
            HistoryWordIndex::Index(index)
        }
    };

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
                history_arg_extract(rust_selector(*first), rust_selector(*last), input, &policy,),
                *expected,
                "{label}: history_arg_extract({first}, {last}) differs from pinned measurement"
            );
        }
    }
}
