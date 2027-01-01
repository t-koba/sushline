use super::super::*;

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
