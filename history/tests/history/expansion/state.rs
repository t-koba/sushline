use super::super::*;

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
