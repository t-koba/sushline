use super::*;

#[test]
fn bash_readline_and_sushline_unix_discard_empty_line_rings() {
    // C-u with nothing to kill rings once in the tested Bash 5.3 PTY
    // fixtures; killing a line stays silent. Runtime observation, not GNU
    // source proof.
    let cases = [
        ("empty", b"\x15\r".as_slice(), "", 1),
        ("kills_line", b"abc\x15\r".as_slice(), "", 0),
        ("point_at_start", b"abc\x01\x15\r".as_slice(), "abc", 1),
        ("twice_empty", b"\x15\x15\r".as_slice(), "", 2),
        ("neg_point0", b"abc\x01\x1b-\x15\r".as_slice(), "abc", 1),
        ("count_ignored", b"abc\x1b2\x15\r".as_slice(), "", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_noop_deletions_ring_like_bash() {
    // Backward delete, transpose, and word rubout with nothing to act on
    // ring once in the tested Bash 5.3 PTY fixtures; successful edits stay
    // silent. Runtime observation, not GNU source proof.
    let cases = [
        ("bdel_empty", b"\x7f\r".as_slice(), "", 1),
        ("bdel_point0", b"ab\x01\x7f\r".as_slice(), "ab", 1),
        ("bdel_deletes", b"ab\x7f\r".as_slice(), "a", 0),
        ("transpose_empty", b"\x14\r".as_slice(), "", 1),
        ("transpose_point0", b"ab\x01\x14\r".as_slice(), "ab", 1),
        ("transpose_swaps", b"ab\x14\r".as_slice(), "ba", 0),
        ("transpose_zero_empty", b"\x1b0\x14\r".as_slice(), "", 0),
        ("transpose_zero_ab", b"ab\x1b0\x14\r".as_slice(), "ab", 0),
        ("wrubout_empty", b"\x17\r".as_slice(), "", 1),
        ("wrubout_point0", b"ab\x01\x17\r".as_slice(), "ab", 1),
        ("wrubout_rubs", b"ab\x17\r".as_slice(), "", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_forward_delete_noop_rings_like_bash() {
    // Forward delete with nothing under the cursor rings once in the tested
    // Bash 5.3 PTY fixtures, including an explicit zero count; deleting a
    // character stays silent. Runtime observation, not GNU source proof.
    let cases = [
        ("eol", b"abc\x04\r".as_slice(), "abc", 1),
        ("zero_empty", b"\x1b0\x04\r".as_slice(), "", 1),
        ("deletes", b"abc\x01\x04\r".as_slice(), "bc", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_numeric_delete_char_kills_for_yank() {
    // Bash 5.3 PTY comparisons for counted forward/backward deletion and plain deletion.
    for (desc, keys, expected) in [
        (
            "positive_count",
            b"abcd\x01\x1b2\x04\x19\r".as_slice(),
            "abcd",
        ),
        ("negative_count", b"abcd\x1b-\x04\x19\r".as_slice(), "abcd"),
        (
            "adjacent_forward_counts",
            b"abcd\x01\x1b1\x04\x1b1\x04\x19\r".as_slice(),
            "abcd",
        ),
        (
            "adjacent_backward_counts",
            b"abcd\x1b-\x04\x1b-\x04\x19\r".as_slice(),
            "abcd",
        ),
        ("uncounted", b"abcd\x01\x04\x19\r".as_slice(), "bcd"),
    ] {
        let bash = run_bash_readline(keys);
        let sushline = run_sushline_harness(keys);
        let expected = Some(expected.to_string());
        assert_eq!(accepted_line(&bash), expected.clone(), "{desc}: {bash}");
        assert_eq!(accepted_line(&sushline), expected, "{desc}: {sushline}");
    }
}

#[test]
fn bash_readline_and_sushline_noop_transpose_words_rings_like_bash() {
    // transpose-words with nothing to swap rings once in the tested Bash 5.3
    // PTY fixtures; an explicit zero count and a successful swap stay
    // silent. Runtime observation, not GNU source proof.
    let cases = [
        ("empty", b"\x1bt\r".as_slice(), "", 1),
        ("single_word", b"ab\x1bt\r".as_slice(), "ab", 1),
        ("point_at_start", b"ab cd\x01\x1bt\r".as_slice(), "ab cd", 1),
        ("swaps", b"ab cd\x1bt\r".as_slice(), "cd ab", 0),
        ("zero_empty", b"\x1b0\x1bt\r".as_slice(), "", 0),
        (
            "zero_words",
            b"ab cd\x01\x1b0\x1bt\r".as_slice(),
            "ab cd",
            0,
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_empty_undo_rings_like_bash() {
    // Undo with nothing to undo rings once in the tested Bash 5.3 PTY
    // fixtures, in emacs and vi command mode; a successful undo stays
    // silent. Runtime observation, not GNU source proof.
    for (desc, inputrc, keys, expected, bells) in [
        (
            "emacs_empty",
            "".to_string(),
            b"\x1f\r".as_slice(),
            "".to_string(),
            1,
        ),
        (
            "emacs_undoes",
            "".to_string(),
            b"abc\x1f\r".as_slice(),
            "".to_string(),
            0,
        ),
        (
            "emacs_exhausted",
            "".to_string(),
            b"abc\x1f\x1f\r".as_slice(),
            "".to_string(),
            1,
        ),
        (
            // Leading ESC forces vi command mode deterministically: a bare
            // `u` first key is subject to initial-mode flake in this harness.
            "vi_empty",
            "set editing-mode vi".to_string(),
            b"\x1bu\r".as_slice(),
            "".to_string(),
            1,
        ),
    ] {
        let inputrc: &str = &inputrc;
        let history: &[&str] = &[];
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, history);
        assert_bash_sushline_line_and_bells(desc, expected.as_ref(), bells, &bash, &sushline);
    }
}

#[test]
fn bash_readline_and_sushline_empty_yank_rings_like_bash() {
    // yank and yank-pop with nothing to yank ring once in the tested Bash
    // 5.3 PTY fixtures. Runtime observation, not GNU source proof.
    let cases = [
        ("yank_empty", b"\x19\r".as_slice()),
        ("yankpop_empty", b"\x1by\r".as_slice()),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: b"",
            expected_bells: Some(1),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_character_search_bells_like_bash() {
    // character-search with no match rings once in the tested Bash 5.3 PTY
    // fixtures; a successful search stays silent. Runtime observation, not
    // GNU source proof.
    let cases = [
        ("fwd_no_match", b"abc\x1dx\r".as_slice(), 1),
        ("fwd_match", b"abc\x01\x1dc\r".as_slice(), 0),
        ("bwd_no_match", b"abc\x01\x1b\x1dz\r".as_slice(), 1),
        ("bwd_match", b"abc\x1b\x1da\r".as_slice(), 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: b"abc",
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_abort_rings_like_bash() {
    // abort rings and preserves the line in the tested Bash 5.3 PTY
    // fixtures. Runtime observation, not GNU source proof.
    let cases = [
        ("empty", b"\x07\r".as_slice(), ""),
        ("with_text", b"abc\x07\r".as_slice(), "abc"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(1),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_kill_line_variants_ring_like_bash() {
    // kill-line and kill-whole-line stay silent with nothing to kill, while
    // backward-kill-line and revert-line with nothing to act on ring once;
    // successful kills and reverts stay silent, in the tested Bash 5.3 PTY
    // fixtures. Runtime observation, not GNU source proof.
    let kwh = "\"\\C-o\": kill-whole-line";
    let cases = [
        ("kill_line_empty", "", b"\x0b\r".as_slice(), "", 0),
        ("kwhole_empty", kwh, b"\x0f\r".as_slice(), "", 0),
        ("kwhole_nonempty", kwh, b"abc\x0f\r".as_slice(), "", 0),
        ("bkill_empty", "", b"\x18\x7f\r".as_slice(), "", 1),
        ("bkill_bol", "", b"abc\x01\x18\x7f\r".as_slice(), "abc", 1),
        ("kill_line_bol", "", b"abc\x01\x0b\r".as_slice(), "", 0),
        ("revert_empty", "", b"\x1br\r".as_slice(), "", 1),
        ("revert_restores", "", b"abc\x1br\r".as_slice(), "", 0),
    ];
    for inputrc in ["", kwh] {
        let batched = cases
            .iter()
            .filter(|case| case.1 == inputrc)
            .map(|(context, _, keys, expected, bells)| BatchedEditingCase {
                context,
                keys: keys.to_vec(),
                expected: expected.as_bytes(),
                expected_bells: Some(*bells),
            })
            .collect::<Vec<_>>();
        let cwd = std::env::current_dir().expect("current directory");
        assert_batched_editing_cases(&cwd, inputrc, &[], &batched);
    }
}

#[test]
fn bash_readline_and_sushline_region_without_mark_uses_line_start_like_bash() {
    // With no mark set, region commands use line start as the mark in the
    // tested Bash 5.3 PTY fixtures; a degenerate empty region stays a silent
    // no-op. Runtime observation, not GNU source proof.
    let kill = "\"\\C-o\": kill-region";
    let copy = "\"\\C-o\": copy-region-as-kill";
    for (desc, inputrc, keys, expected, bells) in [
        ("kill_end", kill, b"abc\x0f\r".as_slice(), "", 0),
        ("kill_mid", kill, b"abc\x01\x06\x0f\r".as_slice(), "bc", 0),
        ("kill_point0", kill, b"abc\x01\x0f\r".as_slice(), "abc", 0),
        (
            "copy_then_yank",
            copy,
            b"abc\x0f\x01\x19\r".as_slice(),
            "abcabc",
            0,
        ),
    ] {
        let inputrc: &str = inputrc;
        let history: &[&str] = &[];
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, history);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

#[test]
fn bash_readline_and_sushline_set_mark_region_matches() {
    let inputrc = "\"\\C-o\": set-mark\n\"\\C-w\": kill-region";
    let keys = b"abc\x01\x0f\x06\x17\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_bash_sushline_line_and_bells(
        stringify!(bash_readline_and_sushline_set_mark_region_matches),
        "bc",
        0,
        &bash,
        &sushline,
    );
}

#[test]
fn bash_readline_and_sushline_numeric_mark_prefix_parity() {
    // Pin only these numeric prefixes before exchange-point-and-mark and
    // set-mark. Runtime observation, not a general numeric rule.
    let mut contexts = Vec::new();
    let mut cases = Vec::new();
    for (desc, keys, expected) in [
        (
            "exchange_uncounted",
            b"abcdef\x01\x06\x06\x00\x05\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "exchange_m1",
            b"abcdef\x01\x06\x06\x00\x05\x1b1\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "exchange_m2",
            b"abcdef\x01\x06\x06\x00\x05\x1b2\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "exchange_m0",
            b"abcdef\x01\x06\x06\x00\x05\x1b0\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "exchange_negative_m1",
            b"abcdef\x01\x06\x06\x00\x05\x1b-\x31\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "set_mark_uncounted",
            b"abcdef\x01\x06\x06\x00\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "set_mark_m2",
            b"abcdef\x01\x06\x06\x1b2\x00\x18\x18X\r".as_slice(),
            "abXcdef",
        ),
        (
            "set_mark_m0",
            b"abcdef\x01\x06\x06\x1b0\x00\x18\x18X\r".as_slice(),
            "Xabcdef",
        ),
        (
            "set_mark_negative_m1",
            b"abcdef\x01\x06\x06\x1b-\x31\x00\x18\x18X\r".as_slice(),
            "Xabcdef",
        ),
    ] {
        contexts.push(desc);
        cases.push((keys.to_vec(), expected));
    }
    let batched = contexts
        .iter()
        .copied()
        .zip(cases)
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context,
            keys,
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_named_set_mark_counted_out_of_range_is_noop() {
    // Mark byte 2 and point byte 1 survive a counted set-mark whose argument
    // is outside the buffer, so kill-region removes only "b"; the in-range
    // counts move the mark. Runtime observation with GNU Readline 8.3, not a
    // general numeric rule.
    let inputrc = "\"\\C-o\": set-mark\n\"\\C-w\": kill-region\nset bind-tty-special-chars off\n";
    let prefix = b"abcdef\x01\x06\x06\x0f\x02";
    let mut cases = Vec::new();
    for (desc, arg, expected) in [
        ("negative", b"\x1b-\x31".as_slice(), "acdef"),
        ("past_end", b"\x1b7".as_slice(), "acdef"),
        ("far_past_end", b"\x1b99".as_slice(), "acdef"),
        ("in_range_3", b"\x1b3".as_slice(), "adef"),
        ("in_range_0", b"\x1b0".as_slice(), "bcdef"),
        ("in_range_6", b"\x1b6".as_slice(), "a"),
    ] {
        let mut keys = prefix.to_vec();
        keys.extend_from_slice(arg);
        keys.extend_from_slice(b"\x0f\x17\r");
        cases.push((desc, keys, expected));
    }
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.clone(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, inputrc, &[], &batched);
}

#[test]
fn bash_readline_and_sushline_mark_bells_match_like_bash() {
    // exchange-point-and-mark with no mark set stays silent while
    // vi-goto-mark with no mark rings once in the tested Bash 5.3 PTY
    // fixtures. Runtime observation, not GNU source proof.
    let keys = b"\x18\x18\r";
    let bash = run_bash_readline(keys);
    let sushline = run_sushline_harness(keys);
    assert_bash_sushline_line_and_bells(
        stringify!(bash_readline_and_sushline_mark_bells_match_like_bash),
        "",
        0,
        &bash,
        &sushline,
    );

    let inputrc = "set editing-mode vi";
    let keys = b"\x1b`a\r";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
    assert_bash_sushline_line_and_bells(
        stringify!(bash_readline_and_sushline_mark_bells_match_like_bash),
        "",
        1,
        &bash,
        &sushline,
    );
}

#[test]
fn bash_readline_and_sushline_backward_kill_word_matches_like_bash() {
    // backward-kill-word stays silent with nothing behind point and kills
    // the previous word otherwise in the tested Bash 5.3 PTY fixtures.
    // Runtime observation, not GNU source proof.
    let cases = [
        ("empty", b"\x1b\x7f\r".as_slice(), "", 0),
        ("point0", b"ab cd\x01\x1b\x7f\r".as_slice(), "ab cd", 0),
        (
            "kills_word",
            b"ab cd\x01\x06\x06\x06\x1b\x7f\r".as_slice(),
            "cd",
            0,
        ),
        ("kill_word_eol", b"abc\x1bd\r".as_slice(), "abc", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_vi_put_empty_rings_like_bash() {
    // vi put with an empty kill ring rings once in the tested Bash 5.3 PTY
    // fixtures; command mode is entered explicitly for determinism.
    // Runtime observation, not GNU source proof.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("put", b"\x1bp\r".as_slice()),
        ("put_before", b"\x1bP\r".as_slice()),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected: b"",
            expected_bells: Some(1),
        })
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_editing_cases(&cwd, inputrc, &[], &batched);
}
