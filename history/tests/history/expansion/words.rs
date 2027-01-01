use super::super::*;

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
