use super::super::*;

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
