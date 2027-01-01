use super::*;

#[test]
fn bash_and_sushline_vi_backward_word_moves() {
    // GNU Readline's vi `b` treats a contiguous punctuation run as its own
    // word class: from inside or just after the run it lands at the run's
    // start, and only the next `b` reaches the preceding word. It reads the
    // NUL at end of line as non-whitespace, so `b` from the end crosses
    // trailing whitespace to the previous word. Bash 5.3 PTY observations for
    // these fixtures, not GNU source proof.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("after_run", "one--two three", 5, "biX", "oneX--two three"),
        ("run_end", "one--two three", 4, "biX", "oneX--two three"),
        ("run_start", "one--two three", 3, "biX", "Xone--two three"),
        ("at_space", "one--two three", 8, "biX", "one--Xtwo three"),
        ("next_word", "one--two three", 9, "biX", "one--Xtwo three"),
        ("one_space", "ab ", 3, "biX", "Xab "),
        ("two_spaces", "ab  ", 4, "biX", "Xab  "),
        (
            "long_line",
            "one--two three ",
            15,
            "biX",
            "one--two Xthree ",
        ),
        (
            "long_line_two_spaces",
            "one--two three  ",
            16,
            "biX",
            "one--two Xthree  ",
        ),
        ("no_trailing_space", "ab", 2, "biX", "Xab"),
        (
            "punctuation_line",
            "one--two three",
            14,
            "biX",
            "one--two Xthree",
        ),
        ("delete_from_end", "ab ", 3, "bdwiX", "X"),
    ];
    let batched = cases
        .iter()
        .map(|(context, text, left, motion, expected)| {
            let keys = format!("{text}\x1b0{}{motion}\r", "l".repeat(*left));
            BatchedEditingCase {
                context,
                keys: keys.into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: None,
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_end_word_moves() {
    // GNU Readline's vi `e` keeps a contiguous punctuation run as its own word
    // class: from inside a run it stops at the run's end, from the end of a run
    // it advances to the next run's end across whitespace, and from whitespace
    // it skips the gap to the end of the following run. Bash 5.3 PTY
    // observations for these fixtures, not GNU source proof.
    let inputrc = "set editing-mode vi";
    let cases = [
        (
            "word_interior",
            "one--two three",
            0,
            "eiX",
            "onXe--two three",
        ),
        ("word_end", "one--two three", 2, "eiX", "one-X-two three"),
        ("run_start", "one--two three", 3, "eiX", "one-X-two three"),
        ("run_end", "one--two three", 4, "eiX", "one--twXo three"),
        (
            "across_space",
            "one--two three",
            7,
            "eiX",
            "one--two threXe",
        ),
        ("change_run", "one--two three", 2, "ceX", "onXtwo three"),
        (
            "change_after_run",
            "one--two three",
            4,
            "ceX",
            "one-X three",
        ),
        (
            "big_end_unchanged",
            "one--two three",
            2,
            "EiX",
            "one--twXo three",
        ),
        ("space", "ab cd", 2, "eiX", "ab cXd"),
        ("space_run", "ab   cd", 2, "eiX", "ab   cXd"),
        ("counted", "ab cd ef", 2, "2eiX", "ab cd eXf"),
        ("delete", "ab cd", 2, "de", "ab"),
        ("change", "one !!!two", 4, "ceX", "one Xtwo"),
        ("punctuation", "one--two three", 8, "eiX", "one--two threXe"),
    ];
    let batched = cases
        .iter()
        .map(|(context, text, left, motion, expected)| {
            let keys = format!("{text}\x1b0{}{motion}\r", "l".repeat(*left));
            BatchedEditingCase {
                context,
                keys: keys.into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: None,
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_delete_moves() {
    // GNU backs the cursor up after a delete reaches the end of the line.
    // The inserted X shows the point: these counts start inside a word or
    // punctuation run and delete across the rest of the line. Text removed by
    // `x` or a counted `x` is stored for `p`/`P`. Bash 5.3 PTY observations.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("dollar", "one two three", 3, "d$iX", "onXe"),
        ("D", "one two three", 3, "DiX", "onXe"),
        ("last_word", "one two three", 8, "dwiX", "one twoX "),
        ("two_words", "one two three", 5, "d2wiX", "one Xt"),
        ("punctuation", "one--two three", 5, "d2wiX", "one-X-"),
        ("punctuation_late", "one--two three", 6, "d2wiX", "one--Xt"),
        ("three_words", "one--two three", 3, "d3wiX", "onXe"),
        ("x", "abc", 2, "xiX", "aXb"),
        ("two_x", "abc", 2, "2xiX", "aXb"),
        ("three_x", "abcd", 3, "3xiX", "abXc"),
        ("x_multibyte", "aéb", 2, "xiX", "aXé"),
        ("put_after", "abc", 2, "xp", "abc"),
        ("put_before", "abc", 2, "xP", "acb"),
        ("counted_from_start", "abc", 0, "2xp", "cab"),
        ("count_overrun", "abc", 2, "3xp", "abc"),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, line, left, motion, expected) in cases {
        let keys = format!("{line}\x1b0{}{motion}\r", "l".repeat(left));
        let is_ascii = keys.is_ascii();
        let case = BatchedEditingCase {
            context,
            keys: keys.into_bytes(),
            expected: expected.as_bytes(),
            expected_bells: None,
        };
        if is_ascii {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases_unpinned_bells(cwd, inputrc, &[], &ascii);
    assert_batched_editing_cases_unpinned_bells(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_vi_change_word_moves() {
    // GNU Readline's vi `cw` changes one word-class run, treating a
    // punctuation run as its own class and preserving whitespace after a word;
    // `dw` crosses that whitespace. Whitespace under the cursor changes one
    // character, and trailing whitespace is handled with GNU's temporary
    // blank. Bash 5.3 PTY observations for these fixtures and counts, not a
    // general vi word-class rule.
    let inputrc = "set editing-mode vi";
    let cases = [
        (
            "change_run_start",
            "one--two three",
            3,
            "cwX",
            "oneXtwo three",
        ),
        (
            "change_run_end",
            "one--two three",
            4,
            "cwX",
            "one-Xtwo three",
        ),
        (
            "change_word_space",
            "one--two three",
            5,
            "cwX",
            "one--X three",
        ),
        (
            "change_word_end",
            "one--two three",
            7,
            "cwX",
            "one--twX three",
        ),
        (
            "change_whitespace",
            "one--two three",
            8,
            "cwX",
            "one--twoXthree",
        ),
        (
            "delete_run_start",
            "one--two three",
            3,
            "dwiX",
            "oneXtwo three",
        ),
        (
            "delete_run_end",
            "one--two three",
            4,
            "dwiX",
            "one-Xtwo three",
        ),
        (
            "delete_word_space",
            "one--two three",
            5,
            "dwiX",
            "one--Xthree",
        ),
        (
            "change_twice_word",
            "one--two three",
            0,
            "c2wX",
            "Xtwo three",
        ),
        (
            "change_twice_run",
            "one--two three",
            2,
            "c2wX",
            "onXtwo three",
        ),
        ("change_twice_space", "one--two three", 5, "c2wX", "one--X"),
        ("delete_twice", "one--two three", 3, "d2wiX", "oneXthree"),
        ("change_bigword", "one--two three", 0, "cWX", "X three"),
        ("delete_bigword", "one--two three", 0, "dWiX", "Xthree"),
        ("interior_run", "one  two", 3, "cwX", "oneX two"),
        ("interior_run_middle", "one  two", 4, "cwX", "one Xtwo"),
        ("leading_run", "  leading", 0, "cwX", "X leading"),
        ("longer_run", "one   two", 3, "cwX", "oneX  two"),
        ("longer_run_middle", "one   two", 4, "cwX", "one X two"),
        ("last_trailing_space", "one ", 2, "cwX", "onX"),
        ("at_end_after_space", "one ", 3, "cwX", "oneX"),
        ("last_of_trailing_run", "one  ", 4, "cwX", "one X"),
        ("first_of_trailing_run", "one  ", 3, "cwX", "oneX"),
        (
            "counted_from_space",
            "one  two three",
            3,
            "c2wX",
            "oneX three",
        ),
        ("counted_from_leading", "  leading two", 0, "c2wX", "X two"),
        ("word_at_end", "one", 2, "cwX", "onX"),
    ];
    let batched = cases
        .iter()
        .map(|(context, text, left, motion, expected)| {
            let keys = format!("{text}\x1b0{}{motion}\r", "l".repeat(*left));
            BatchedEditingCase {
                context,
                keys: keys.into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: None,
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_backward_word_follows_gnu_boundaries() {
    // GNU Readline's `rl_vi_bword` algorithm stops at the boundary
    // between an identifier run and a punctuation run, but backtracks over a
    // short run when the next class boundary belongs to a one-character
    // word. Bash 5.3 PTY observations for these line shapes and counts.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("one_char_word", "a-b", 2, "b", "@a-b"),
        ("one_char_word_long_run", "a--b", 3, "b", "@a--b"),
        ("long_word", "aa-b", 3, "b", "aa@-b"),
        ("long_word_long_run", "aa--b", 4, "b", "aa@--b"),
        ("one_char_two_letter_target", "a-bb", 2, "b", "@a-bb"),
        ("inside_target", "a-bb", 3, "b", "a-@bb"),
        ("long_words", "one--two", 5, "b", "one@--two"),
        ("across_space", "a b", 2, "b", "@a b"),
        ("previous_one_char_word", "a b c", 4, "b", "a @b c"),
        ("count_two", "one--two three", 5, "2b", "@one--two three"),
        ("one_char_eol", "one--b", 6, "b", "one@--b"),
        ("one_char_after_space_eol", "abc d", 5, "b", "@abc d"),
        ("two_char_eol", "one-bb", 6, "b", "one-@bb"),
        ("one_char_only", "b", 1, "b", "@b"),
    ];
    let batched = cases
        .iter()
        .map(|(context, text, left, motion, expected)| {
            let keys = format!("{text}\x1b0{}{motion}i@\r", "l".repeat(*left));
            BatchedEditingCase {
                context,
                keys: keys.into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: None,
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases_unpinned_bells(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

#[test]
fn bash_readline_and_sushline_custom_arrow_key_prefix_bindings() {
    // GNU selects the arrow keymap from the command, not from whether the
    // binding ends in `[` or `O`. Bash 5.3 PTY observations for a single-byte
    // custom prefix and for a bare ESC binding, with bound and unbound tails.
    // The unbound tail row ends with a second accept, because the first one is
    // consumed by the pending arrow sequence: the read still completes and the
    // line shows that the tail inserted nothing.
    let custom = "\"x\": arrow-key-prefix\n";
    let escape = "\"\\e\": arrow-key-prefix\n";
    let ctrl_o = "\"\\C-o\": arrow-key-prefix\n";
    for (desc, inputrc, keys, expected, bells) in [
        ("backward", custom, &b"abcxDX\r"[..], Some("abXc"), 0),
        ("lowercase_tail", custom, &b"abcxDx\r\r"[..], Some("abc"), 1),
        ("forward", custom, &b"abcxCX\r"[..], Some("abcX"), 1),
        ("unbound_tail", custom, &b"abcxHX\r"[..], Some("abcX"), 1),
        (
            "escape_csi",
            escape,
            &b"abc\x1b[D X\r"[..],
            Some("ab Xc"),
            0,
        ),
        (
            "escape_ss3",
            escape,
            &b"abc\x1bOD X\r"[..],
            Some("ab Xc"),
            0,
        ),
        (
            "ctrl_o_csi",
            ctrl_o,
            &b"abc\x0f\x1b[1;5CX\r"[..],
            Some("abc[1;5CX"),
            1,
        ),
        (
            "ctrl_o_backward",
            ctrl_o,
            &b"abc\x0fDX\r"[..],
            Some("abXc"),
            0,
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            expected,
            "Bash {desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "Bash {desc}: {bash}");
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "Sushline {desc}: {sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bell_count(&bash),
            "Sushline {desc}: {sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_vi_undo_entries() {
    // GNU frees the undo list on the first ESC into vi command mode, so `u`
    // leaves text typed before that ESC alone; later edits remain undoable.
    // A change operator's deletion and inserted replacement are one entry,
    // while `r` already had one. Bash 5.3 PTY observations.
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("typed", "abc\x1b0llu\r", "abc", 1),
        ("typed_then_put", "abc\x1b0llu\x1bp\r", "abc", 2),
        ("repeated", "abc\x1b0llu\x1bu\r", "abc", 2),
        ("later_insert", "abc\x1b0iXYZ\x1bu\r", "abc", 0),
        ("after_delete", "abc\x1b0llx\x1bu\r", "abc", 0),
        ("change_word", "abc\x1b0llcwX\x1bu\r", "abc", 0),
        ("change_two_chars", "abc\x1b0llcwXY\x1bu\r", "abc", 0),
        ("counted_change_word", "abc\x1b0ll2cwX\x1bu\r", "abc", 0),
        ("change_line", "abc\x1b0llccX\x1bu\r", "abc", 0),
        ("change_to_end", "abc\x1b0llCx\x1bu\r", "abc", 0),
        ("substitute", "abc\x1b0llsX\x1bu\r", "abc", 0),
        ("replace_char", "abc\x1b0llrx\x1bu\r", "abc", 0),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_line(&sushline),
            Some(expected.to_string()),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(bell_count(&sushline), bells, "{desc}: {sushline}");
    }
}

#[test]
fn bash_and_sushline_vi_uppercase_u_undoes_the_whole_undo_list() {
    // GNU binds U to revert-line, but in vi mode that command undoes every
    // undo entry, rings on an empty list and leaves point at byte zero. The
    // emacs revert-line behavior stays unchanged.
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("after_insert", "abc\x1biX\x1bU\r", "abc", 0),
        ("two_inserts", "abc\x1biX\x1biY\x1bU\r", "abc", 0),
        ("after_delete", "abc\x1b0llx\x1bU\r", "abc", 0),
        ("after_change", "abc\x1b0llcwX\x1bU\r", "abc", 0),
        ("empty_after_undo", "abc\x1b0llcwX\x1bu\x1bU\r", "abc", 1),
        ("empty_on_fresh_line", "abc\x1bU\r", "abc", 1),
        ("point_at_start", "abc\x1b0llx\x1bUiZ\x1b\r", "Zabc", 0),
        ("empty_keeps_point_mid_line", "abc\x1bUiZ\r", "abZc", 1),
        (
            "empty_keeps_point_after_motion",
            "abcdef\x1b0lllUiZ\r",
            "abcZdef",
            1,
        ),
        ("two_empty_keep_point", "abc\x1bUUiZ\r", "abZc", 2),
        ("two_empty_commands", "abc\x1bU\x1bu\r", "abc", 2),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_vi_redo_initial_insert() {
    // GNU saves the text typed before the first ESC as the vi redo change.
    // It is replayed at the current point even when a failed `p`/`P` in
    // between did not establish an explicit change.
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("at_end_once", "abc\x1b.\r", "ababcc", 0),
        ("at_end_twice", "abc\x1b..\r", "abababccc", 0),
        ("at_start", "abc\x1b0.\r", "abcabc", 0),
        ("after_motion", "abc\x1b0ll..\r", "abababccc", 0),
        ("failed_put", "abc\x1b0llp.\r", "abcabc", 1),
        ("failed_put_before", "abc\x1b0llP.\r", "ababcc", 1),
        (
            "explicit_insert_overrides",
            "abc\x1biZ\x1b..\r",
            "abZZZc",
            0,
        ),
        ("last_multibyte", "a\u{e9}\x1b.\r", "a\u{e9}\u{e9}", 0),
        (
            "two_multibyte",
            "\u{65e5}\u{672c}\x1b.\r",
            "\u{65e5}\u{672c}\u{672c}",
            0,
        ),
        ("mixed_width", "h\u{e9}llo\x1b.\r", "h\u{e9}ll\u{e9}lloo", 0),
        (
            "mixed_width_tail",
            "ab\u{e9}cd\x1b.\r",
            "ab\u{e9}c\u{e9}cdd",
            0,
        ),
        ("corrected_initial", "XY\x7fZ\x1b.\r", "XZZ", 0),
        (
            "last_insert_group",
            "12345678901234567890ABC\x1b0.\r",
            "ABC12345678901234567890ABC",
            0,
        ),
        ("backspace_breaks_initial", "abcd\x08\x1b.\r", "abc", 0),
        ("word_kill_breaks_initial", "abc def\x17\x1b.\r", "abc ", 0),
    ] {
        // GNU repeats only the last undo chunk (or nothing after a
        // correction); sushline repeats the complete net insertion.
        let sushline_expected = match desc {
            "last_multibyte" => "aa\u{e9}\u{e9}",
            "two_multibyte" => "\u{65e5}\u{65e5}\u{672c}\u{672c}",
            "mixed_width" => "h\u{e9}llh\u{e9}lloo",
            "mixed_width_tail" => "ab\u{e9}cab\u{e9}cdd",
            "corrected_initial" => "XXZZ",
            "last_insert_group" => "12345678901234567890ABC12345678901234567890ABC",
            "backspace_breaks_initial" => "ababcc",
            "word_kill_breaks_initial" => "abcabc  ",
            _ => expected,
        };
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_divergent_line_and_bells(
            desc,
            expected,
            sushline_expected,
            bells,
            &bash,
            &sushline,
        );
    }
}

#[test]
fn bash_and_sushline_vi_undo_honors_count() {
    // GNU vi-undo repeats up to the typed count and rings once when it runs
    // out of undo entries. A zero or absent count undoes one entry.
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("uncounted", "abc\x1biX\x1biY\x1b0u\r", "abXc", 0),
        ("count_two", "abc\x1biX\x1biY\x1b02u\r", "abc", 0),
        ("count_overrun", "abc\x1biX\x1biY\x1b03u\r", "abc", 1),
        ("then_count_two", "abc\x1biX\x1biY\x1b0u2u\r", "abc", 1),
        ("zero_count", "abc\x1biX\x1biY\x1b00u\r", "abXc", 0),
        ("single_overrun", "abc\x1biX\x1b02u\r", "abc", 1),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_vi_redo_initial_insert_per_read() {
    // GNU refreshes the initial-insert redo change on each read when the
    // persisted redo command was an insertion. A persisted operator such as
    // `x` stays the redo command instead.
    let inputrc = "set editing-mode vi";
    for (desc, keys, first, second, bells) in [
        ("no_prior_change", "abc\x1b\rxyz\x1b.\r", "abc", "xyxyzz", 0),
        (
            "prior_insert",
            "abc\x1biX\x1b\rdef\x1b.\r",
            "abXc",
            "dedeff",
            0,
        ),
        ("prior_operator", "abc\x1b0x\rdef\x1b.\r", "bc", "de", 0),
        (
            "prior_insert_empty_read",
            "abc\x1biX\x1b\r\x1b.\r",
            "abXc",
            "",
            0,
        ),
        (
            "prior_insert_backspace",
            "abc\x1biX\x1b\rdef\x08\x1b.\r",
            "abXc",
            "de",
            0,
        ),
        (
            "prior_insert_word_kill",
            "abc\x1biX\x1b\rdef \x17\x1b.\r",
            "abXc",
            "",
            0,
        ),
        (
            "synthesized_insert_empty_read",
            "abc\x1b\r\x1b.\r",
            "abc",
            "abc",
            0,
        ),
        (
            "synthesized_insert_backspace",
            "abc\x1b\rdef\x08\x1b.\r",
            "abc",
            "de",
            0,
        ),
        (
            "prior_append_empty_read",
            "abc\x1bA X \x1b\r\x1b.\r",
            "abc X ",
            "",
            0,
        ),
    ] {
        let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(
            keys.as_bytes(),
            inputrc,
            &[],
        );
        let sushline =
            run_sushline_harness_two_reads_with_inputrc_and_history(keys.as_bytes(), inputrc, &[]);
        assert_eq!(
            accepted_numbered_line(&bash, 1),
            Some(first.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(
            accepted_numbered_line(&bash, 2),
            Some(second.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_numbered_line(&sushline, 1),
            accepted_numbered_line(&bash, 1),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        // Sushline repeats the complete corrected insertion where GNU
        // repeats only its last undo chunk.
        let sushline_second = match desc {
            "prior_insert_backspace" | "synthesized_insert_backspace" => Some("ddee"),
            _ => None,
        };
        assert_eq!(
            accepted_numbered_line(&sushline, 2),
            Some(sushline_second.unwrap_or(second).to_string()),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(bell_count(&sushline), bells, "{desc}: {sushline}");
    }
}

#[test]
fn bash_and_sushline_vi_delete_rings_on_empty_line() {
    // A `vi-delete` with no character to remove rings once, both when typed
    // directly and when replayed as a persisted `vi-redo` change. Other
    // operators that do nothing on an empty line stay silent. Each case ends
    // with an accept for the second read, so both reads always finish instead
    // of waiting for input that never comes.
    let inputrc = "set editing-mode vi";
    for (desc, keys, first, second, bells) in [
        ("empty_line", "\x1bx\r", "", Some(""), 1),
        ("zero_count", "\x1b00x\r", "", Some(""), 1),
        ("large_count", "\x1b10x\r", "", Some(""), 1),
        ("after_emptying_line", "abc\x1b0xxx.\r", "", Some(""), 1),
        (
            "redo_after_empty_read",
            "abc\x1b0x\r\x1b.\r",
            "bc",
            Some(""),
            1,
        ),
        (
            "counted_redo_after_empty_read",
            "abc\x1b0x\r\x1b2.\r",
            "bc",
            Some(""),
            1,
        ),
        (
            "two_redos_after_empty_read",
            "abc\x1b0x\r\x1b..\r",
            "bc",
            Some(""),
            2,
        ),
        (
            "redo_on_nonempty_read",
            "abc\x1b0x\rdef\x1b.\r",
            "bc",
            Some("de"),
            0,
        ),
        ("redo_of_delete_line", "abc\x1bdd\r\x1b.\r", "", Some(""), 0),
        ("redo_of_delete_to", "abc\x1bD\r\x1b.\r", "ab", Some(""), 0),
        (
            "redo_of_insert",
            "abc\x1biX\x1b\r\x1b.\r",
            "abXc",
            Some(""),
            0,
        ),
        ("no_redo", "\x1b.\r", "", Some(""), 0),
    ] {
        let keys = format!("{keys}\r");
        let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(
            keys.as_bytes(),
            inputrc,
            &[],
        );
        let sushline =
            run_sushline_harness_two_reads_with_inputrc_and_history(keys.as_bytes(), inputrc, &[]);
        let expected_second = Some(second.unwrap_or("").to_string());
        assert_eq!(
            accepted_numbered_line(&bash, 1),
            Some(first.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(
            accepted_numbered_line(&bash, 2),
            expected_second,
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_numbered_line(&sushline, 1),
            accepted_numbered_line(&bash, 1),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            accepted_numbered_line(&sushline, 2),
            accepted_numbered_line(&bash, 2),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bells,
            "{desc}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_vi_forward_char_stays_on_last_character() {
    // In vi command mode, forward-char cannot leave point past the final
    // character. Starting there rings once; a counted motion that only runs
    // out partway is silent. Space and right-arrow share the binding.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("one_short", "abc\x1b0ll\r", "abc", 0),
        ("past_end", "abc\x1b0lll\r", "abc", 1),
        ("twice_past_end", "abc\x1b0llll\r", "abc", 2),
        ("count_reaches_end", "abc\x1b03l\r", "abc", 0),
        ("count_exceeds_end", "abc\x1b05l\r", "abc", 0),
        ("count_then_single", "abc\x1b02ll\r", "abc", 1),
        ("count_from_end", "abc\x1b2l\r", "abc", 1),
        ("multibyte_past_end", "a\u{e9}\x1b0lll\r", "a\u{e9}", 2),
        ("multibyte_then_delete", "a\u{e9}\x1b0llx\r", "a", 1),
        ("space_past_end", "abc\x1b0   \r", "abc", 1),
        ("arrow_past_end", "abc\x1b0\x1b[C\x1b[C\x1b[C\r", "abc", 1),
        ("backward_at_start", "abc\x1b0h\r", "abc", 1),
        ("empty_line", "\x1bl\r", "", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_dollar_keeps_point_on_last_character() {
    // GNU leaves vi command-mode point on the final character after `$`, so
    // the next character operator acts on it. End-of-line operators keep their
    // inclusive behavior; insert-mode append after `$` still starts at end.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("change_case", "abc\x1b$~\r", "abC", 0),
        ("delete", "abc\x1b$x\r", "ab", 0),
        ("change_case_then_delete", "abc\x1b$~x\r", "ab", 0),
        ("counted_change_case", "abc\x1b$2~\r", "abc", 0),
        ("replace", "abc\x1b$rX\r", "abX", 0),
        ("forward_at_end", "abc\x1b$l\r", "abc", 1),
        ("forward_then_delete", "abc\x1b$lx\r", "ab", 1),
        ("multibyte_delete", "a\u{e9}\x1b$x\r", "a", 0),
        ("empty_line_delete", "\x1b$x\r", "", 1),
        ("backward", "abc\x1b$h\r", "abc", 0),
        ("delete_to_end", "abc def\x1b0llD\r", "ab", 0),
        ("change_to_end", "abc def\x1b0llCXY\x1b\r", "abXY", 0),
        ("yank_to_end", "abc def\x1b0llY$p\r", "abc defc def", 0),
        (
            "dollar_motion_delete",
            "abc def\x1b0ll$\x1bx\r",
            "abc de",
            0,
        ),
        (
            "dollar_motion_change",
            "abc def\x1b0llc$XY\x1b\r",
            "abXY",
            0,
        ),
        (
            "dollar_motion_yank",
            "abc def\x1b0lly$p\r",
            "abcc def def",
            0,
        ),
        ("append_after_dollar", "abc\x1b$A X\r", "abc X", 0),
        ("counted_dollar", "abc def\x1b2$\r", "abc def", 0),
        ("single_character", "a\x1b$x\r", "", 0),
        ("empty_line", "\x1b$\r", "", 0),
        ("redo_after_insert", "abc\x1b0iX\x1b$.\r", "XabXc", 0),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, keys, expected, bells) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        };
        if keys.is_ascii() {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[], &ascii);
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_vi_forward_char_operator_reaches_line_end() {
    // A pending operator needs `l` to reach the end-of-line position, while
    // plain `l` alone stays on the final character.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("delete_last", "abc\x1b0lldl\r", "ab", 0),
        ("change_last", "abc\x1b0llclZ\r", "abZ", 0),
        ("yank_last", "abc\x1b0llylp\r", "abcc", 0),
        ("delete_only_character", "a\x1b0dl\r", "", 0),
        ("delete_count_to_end", "abc\x1b0d3l\r", "", 0),
        ("delete_count_past_end", "abc\x1b0d5l\r", "", 0),
        ("counted_from_middle", "abc\x1b0ld2l\r", "a", 0),
        ("multibyte_delete_last", "a\u{e9}\x1b0ldl\r", "a", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_backward_delete_honors_count_and_rings() {
    // GNU X deletes up to count characters before point and rings when the
    // count cannot be satisfied, including at column zero and on empty lines.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("at_column_zero", "abc\x1b0X\r", "abc", 1),
        ("twice_at_column_zero", "abc\x1b0XX\r", "abc", 2),
        ("zero_count", "abc\x1b00X\r", "abc", 1),
        ("count_exceeds_available", "abc\x1b0l3X\r", "bc", 1),
        ("exact_count", "abc\x1b0ll2X\r", "c", 0),
        ("count_one_past_available", "abc\x1b0ll3X\r", "c", 1),
        ("at_end", "abc\x1bX\r", "ac", 0),
        ("empty_line", "\x1bX\r", "", 1),
        ("counted_from_end", "abc def\x1b$5X\r", "af", 0),
        ("multibyte_exact", "a\u{e9}\x1b$2X\r", "\u{e9}", 1),
        ("multibyte_overshoot", "a\u{e9}\u{e9}\x1b$3X\r", "\u{e9}", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_backward_delete_redo_replays_count() {
    // GNU records X (and its count) as the redo command even when it rings.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("no_op_then_redo", "abc\x1b0X.\r", "abc", 2),
        ("after_delete_then_redo", "abc\x1b0xX.\r", "bc", 2),
        ("after_replace_then_redo", "abc\x1b0rZX.\r", "Zbc", 2),
        ("no_op_then_replace_redo", "abc\x1b0XrZ.\r", "Zbc", 1),
        ("counted_redo", "abc def\x1b$2X.\r", "abf", 0),
        ("counted_redo_twice", "abc def\x1b$2X..\r", "f", 0),
        ("undo_then_redo", "abc def\x1b$2Xu.\r", "abc f", 0),
        ("redo_after_motion", "abc def\x1b$2X0.\r", "abc f", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[cfg(unix)]
#[test]
fn bash_and_sushline_c_locale_vi_replace_pins_raw_bytes_and_bells() {
    // C/POSIX bytewise mode consumes one replacement byte; UTF-8 mode consumes
    // the whole character. Assert raw accepted bytes, not lossy strings.
    let inputrc =
        "set editing-mode vi\nset input-meta on\nset output-meta on\nset convert-meta off\n";
    let c_cases = [
        BatchedEditingCase {
            context: "c_replace_one_byte",
            keys: b"abc\x1b0r\xe3\x81\x82\r".to_vec(),
            expected: b"\xe3bc",
            expected_bells: Some(2),
        },
        BatchedEditingCase {
            context: "c_redo_one_byte",
            keys: b"abc\x1b0r\xe3\x81\x82l.\r".to_vec(),
            expected: b"\xe3\xe3c",
            expected_bells: Some(2),
        },
        BatchedEditingCase {
            context: "c_ascii_redo",
            keys: b"abc\x1b0rZl.\r".to_vec(),
            expected: b"ZZc",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "c_destination_byte",
            keys: b"\xe3\x81\x82bc\x1b0rX\r".to_vec(),
            expected: b"X\x81\x82bc",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "c_destination_counted",
            keys: b"\xe3\x81\x82bc\x1b02rXY\r".to_vec(),
            expected: b"XX\x82bc",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "c_destination_dot",
            keys: b"\xe3\x81\x82bc\x1b0rXl.\r".to_vec(),
            expected: b"XX\x82bc",
            expected_bells: Some(0),
        },
    ];
    let utf8_cases = [
        BatchedEditingCase {
            context: "utf8_replace_whole_char",
            keys: b"abc\x1b0r\xe3\x81\x82\r".to_vec(),
            expected: b"\xe3\x81\x82bc",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "utf8_redo_whole_char",
            keys: b"abc\x1b0r\xe3\x81\x82l.\r".to_vec(),
            expected: b"\xe3\x81\x82\xe3\x81\x82c",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "utf8_ascii_redo",
            keys: b"abc\x1b0rZl.\r".to_vec(),
            expected: b"ZZc",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "utf8_destination_whole_char",
            keys: b"\xe3\x81\x82bc\x1b0rX\r".to_vec(),
            expected: b"Xbc",
            expected_bells: Some(0),
        },
    ];
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C")], &c_cases);
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &utf8_cases);
}

#[test]
fn bash_and_sushline_vi_operator_motions_distinguish_arrow_from_l() {
    // GNU cancels a pending operator when a right arrow reaches the final
    // character, while `l` and space extend the operator range to it.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("delete_arrow", "abc\x1b0lld\x1b[C\r", "abc", 1),
        ("change_arrow", "abc\x1b0llc\x1b[CZ\r", "abc", 2),
        ("yank_arrow", "abc\x1b0lly\x1b[Cp\r", "abc", 2),
        ("delete_l", "abc\x1b0lldl\r", "ab", 0),
        ("delete_space", "abc\x1b0lld \r", "ab", 0),
        ("plain_arrow", "abc\x1b0ll\x1b[Cx\r", "ab", 1),
        ("delete_ss3_arrow", "abc\x1b0lld\x1bOC\r", "abc", 1),
        ("delete_arrow_from_start", "abc\x1b0d\x1b[C\r", "abc", 0),
        (
            "delete_arrow_long_line",
            "abcdefghi\x1b0ld\x1b[C\r",
            "abcdefghi",
            0,
        ),
        (
            "delete_arrow_after_blocked_l",
            "abc\x1b0hld\x1b[C\r",
            "abc",
            1,
        ),
        (
            "delete_arrow_count_3",
            "abc def\x1b0d3\x1b[C\r",
            "abc def",
            0,
        ),
        (
            "delete_arrow_count_9",
            "abc def\x1b0d9\x1b[C\r",
            "abc def",
            0,
        ),
        ("change_arrow_mid_line", "abc\x1b0hlc\x1b[CZ\r", "abc", 2),
        ("yank_arrow_mid_line", "abc\x1b0hly\x1b[Cp\r", "abc", 2),
        ("delete_ss3_arrow_from_start", "abc\x1b0d\x1bOC\r", "abc", 0),
        (
            "arrow_moves_point_after_cancel",
            "abc\x1b0ld\x1b[CX\r",
            "ac",
            0,
        ),
        ("operator_space_still_applies", "abc\x1b0hld \r", "ac", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    // `p` after a failed yank sees any register left by an earlier read, so
    // keep that row in a batch whose first read starts with an empty register.
    let split = batched
        .iter()
        .position(|case| case.context == "yank_arrow_mid_line")
        .expect("yank case present");
    let (early, late) = batched.split_at(split);
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[], early);
    assert_batched_editing_cases(cwd, inputrc, &[], late);
}

#[test]
fn bash_and_sushline_vi_operators_cancel_on_non_motion_keys() {
    // GNU applies a pending vi operator only to the vi motion bound to the
    // movement command. Arrow/Home/End keys and unbound keys cancel it
    // silently, while h/l/space/0/$ and word motions still apply it. The
    // Ctrl-H case measures cancellation without moving point, unlike h.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("left_from_zero", "abc\x1b0d\x1b[D\r", "abc", 1),
        ("left_from_one", "abc\x1b0ld\x1b[D\r", "abc", 0),
        ("left_ss3", "abc\x1b0ld\x1bOD\r", "abc", 0),
        ("left_count", "abc\x1b0l2d\x1b[D\r", "abc", 0),
        ("left_multibyte", "a\u{e9}\x1bld\x1b[D\r", "a\u{e9}", 1),
        ("change_left", "abc\x1b0lc\x1b[DZ\r", "abc", 1),
        ("yank_left", "abc\x1b0ly\x1b[Dp\r", "abc", 1),
        ("ctrl_b", "abc\x1b0ld\x02\r", "abc", 0),
        ("ctrl_f", "abc\x1b0ld\x06\r", "abc", 0),
        ("ctrl_a", "abc\x1b0ld\x01\r", "abc", 0),
        ("ctrl_e", "abc\x1b0ld\x05\r", "abc", 0),
        ("unbound_printable", "abc\x1b0ldQ\r", "abc", 0),
        ("unbound_csi", "abc\x1b0ld\x1b[Z\r", "abc", 2),
        ("end_key", "abc def\x1b0ld\x1b[F\r", "abc def", 0),
        ("home_key", "abc def\x1bld\x1b[H\r", "abc def", 1),
        ("h", "abc\x1b0ldh\r", "bc", 0),
        ("backspace", "abc\x1b0ld\x08x\r", "ac", 0),
        ("l", "abc\x1b0lldl\r", "ab", 0),
        ("space", "abc\x1b0lld \r", "ab", 0),
        ("backward_word", "abc def\x1b$db\r", "abc f", 0),
        ("forward_word", "abc def\x1b$dw\r", "abc de", 0),
        ("end_word", "abc def\x1b0de\r", " def", 0),
        ("first_non_blank", "abc\x1bd^\r", "c", 0),
        ("zero", "abc\x1bd0\r", "c", 0),
        ("dollar", "abc\x1b0d$\r", "", 0),
        ("find", "abc def\x1b0dfd\r", "ef", 0),
        ("find_backward", "abc def\x1b$dFd\r", "abc f", 0),
        ("till", "abc def\x1b0dte\r", "ef", 0),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, keys, expected, bells) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        };
        if keys.is_ascii() {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[], &ascii);
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_vi_operators_skip_non_motion_commands() {
    // GNU drops a pending operator and ignores a bound command that is not a
    // vi motion. Movement keys still move point after cancellation.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("delete_char", "abc\x1b0dx\r", "abc", 0),
        ("backward_delete_char", "abc\x1b0dX\r", "abc", 0),
        ("put", "abc\x1b0dp\r", "abc", 0),
        ("undo", "abc\x1b0du\r", "abc", 0),
        ("change_case", "abc\x1b0ld~\r", "abc", 0),
        ("redo", "abc def\x1b0ld.\r", "abc def", 0),
        ("delete_to_end", "abc def\x1b0ldD\r", "abc def", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_char_search_keeps_esc_prefix() {
    // When ESC is the failed search target, GNU still uses it to start a key
    // sequence, so a following CSI/SS3 arrow moves the cursor.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("forward_csi", "abc def\x1b0f\x1b[Cx\r", "ac def", 1),
        ("forward_ss3", "abc def\x1b0f\x1bOCx\r", "ac def", 1),
        ("forward_csi_only", "abc def\x1b0f\x1b[C\r", "abc def", 1),
        ("backward_csi", "abc def\x1b$f\x1b[Dx\r", "abc df", 1),
        ("till_csi", "abc def\x1b0t\x1b[Cx\r", "ac def", 1),
        ("backward_till_csi", "abc def\x1b$T\x1b[Dx\r", "abc df", 1),
        ("esc_x", "abc def\x1b0f\x1bx\r", "bc def", 1),
        ("esc_bracket", "abc def\x1b0f\x1b[x\r", "bc def", 2),
        ("multibyte_target", "a\u{e9}b\x1b0f\u{e9}x\r", "ab", 0),
        ("failed_search_operator", "abc def\x1b0fqdx\r", "abc def", 1),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, keys, expected, bells) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        };
        if keys.is_ascii() {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[], &ascii);
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_vi_replace_esc_keeps_key_prefix() {
    // An ESC used as the replacement character is ignored, but GNU still
    // treats it as the start of the next key sequence.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("csi_arrow", "abc\x1b0r\x1b[Cx\r", "ac", 0),
        ("ss3_arrow", "abc\x1b0r\x1bOCx\r", "ac", 0),
        ("meta_x", "abc\x1b0r\x1bxx\r", "c", 0),
        ("bare_esc", "abc\x1b0r\x1bx\r", "bc", 0),
        ("ordinary_target", "abc\x1b0rZx\r", "bc", 0),
        ("multibyte_target", "a\u{e9}b\x1b0r\u{e9}x\r", "\u{e9}b", 0),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, keys, expected, bells) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        };
        if keys.is_ascii() {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[], &ascii);
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_vi_csi_word_motions_cancel_operator() {
    // A CSI word-motion key cancels a pending operator at the motion itself;
    // the next command is executed normally instead of being dropped.
    let inputrc = "set editing-mode vi";
    let cases = [
        (
            "alt_left_insert",
            "abc def\x1b0ld\x1b[1;3DiZ\x1b\r",
            "Zabc def",
            0,
        ),
        (
            "ctrl_right_insert",
            "abc def\x1b0ld\x1b[1;5CiZ\x1b\r",
            "abcZ def",
            0,
        ),
        ("vi_backward_word", "abc def\x1b0ldbZ\r", "bc def", 1),
        ("vi_forward_word", "abc def\x1b0ldwZ\r", "adef", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_redo_after_cancelled_operator() {
    // GNU replaces the redo change when a pending operator is cancelled: `.`
    // then appends one blank at the end of the line and rings.
    let inputrc = "set editing-mode vi";
    let cases = [
        ("unbound_key", "abc\x1b0xdq.\r", "bc ", 1),
        ("cancelled_by_l", "abc\x1b0xdx.\r", "bc ", 1),
        ("right_arrow", "abc\x1b0xd\x1b[C.\r", "bc ", 1),
        ("csi_word_motion", "abc\x1b0xd\x1b[1;5C.\r", "bc ", 1),
        ("mid_line", "abc def\x1b0llldq.\r", "abc def ", 1),
        ("without_prior_edit", "abc\x1b0dq.\r", "abc ", 1),
        ("after_insert", "abc\x1b0iZ\x1bdq.\r", "Zabc ", 1),
        ("after_undo", "abc\x1b0xdqu.\r", "abc ", 1),
        ("undo_after_redo", "abc\x1b0xdq.u\r", "abc ", 1),
        ("undo_after_repeated_redo", "abc\x1b0xdq.u.\r", "abc  ", 2),
        ("repeated", "abc\x1b0xd\x1b[C..\r", "bc  ", 2),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    // Redo and undo state carries across reads in one Bash shell; every row
    // needs a fresh read so each observes only its own cancellation.
    for case in &batched {
        assert_batched_editing_cases(
            std::path::Path::new("/"),
            inputrc,
            &[("LC_ALL", "C.UTF-8")],
            std::slice::from_ref(case),
        );
    }
}

#[test]
fn bash_and_sushline_vi_redo_after_failed_search() {
    let inputrc = "set editing-mode vi";
    for (desc, keys) in [
        ("undo", "abc\x1b0xfqu\r"),
        ("redo", "abc\x1b0xfq.\r"),
        ("undo_whole_line", "abc\x1b0xfqU\r"),
        ("after_cw", "abc\x1b0cwZ\x1bfqu\r"),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bell_count(&bash),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_vi_replace_ignored_esc_runs() {
    // After an ignored replacement ESC, GNU consumes any redundant bare ESC
    // run and starts a fresh sequence for the following CSI/SS3 key. Retaining
    // the replacement ESC in that run resolves to a destructive vi command.
    let inputrc = "set editing-mode vi";
    for escapes in 1..=5 {
        for (desc, tail, expected, bells) in [
            ("csi_right", "[C", "ac", 0),
            ("csi_left", "[D", "bc", 1),
            ("ss3_right", "OC", "ac", 0),
            ("plain_key", "x", "c", 0),
        ] {
            let keys = format!("abc\x1b0r{}{}x\r", "\x1b".repeat(escapes), tail);
            let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
            let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
            let case = format!("{desc} after {escapes} ESCs");
            assert_bash_sushline_line_and_bells(case.as_ref(), expected, bells, &bash, &sushline);
        }
    }
}

#[test]
fn bash_and_sushline_vi_dot_replay_count() {
    // An explicit count before `.` replaces the saved count and becomes the
    // new saved count for later replays.
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected) in [
        ("replace_then_dot", "abcdefghij\x1b03ry0fe.\r", "yyydyyyhij"),
        (
            "replace_then_counted_dot",
            "abcdefghij\x1b03ry02.\r",
            "yyydefghij",
        ),
        (
            "counted_dot_then_dot",
            "abcdefghij\x1b03ry02.0fe.\r",
            "yyydyyghij",
        ),
        (
            "replace_char_then_counted_dot",
            "abcdefghij\x1b03rx2.\r",
            "xxxxefghij",
        ),
        (
            "multi_digit_change",
            "abcdefghijklmnop\x1b010ry2.\r",
            "yyyyyyyyyyylmnop",
        ),
        ("delete_then_counted_dot", "abcdefghij\x1b02x3.\r", "fghij"),
        ("delete_then_dot", "abcdefghij\x1b02x.\r", "efghij"),
        ("delete_line_then_counted_dot", "abcdefghij\x1b02dd3.\r", ""),
        ("zero_before_dot", "abcdefghij\x1b03ry0.\r", "yyydefghij"),
        ("no_saved_count", "abcdefghij\x1b0x3.\r", "efghij"),
        ("insert_count2", "abc\x1biZ\x1b2.\r", "abZZZc"),
        ("insert_count3", "abc\x1biZ\x1b3.\r", "abZZZZc"),
        ("insert_multi_count2", "abc\x1biYZ\x1b2.\r", "abYYZYZZc"),
        ("insert_saved_count", "abc\x1b2iZ\x1b.\r", "abZZc"),
        ("insert_count_then_plain", "abc\x1biZ\x1b2..\r", "abZZZZc"),
        ("put_plain", "abc\x1b0xp2.\r", "baaac"),
        ("put_counted", "abc\x1b0x3p2.\r", "baaaaac"),
        ("put_before_word", "abcd\x1b02xP3.iX\r", "aababaXbbcd"),
        ("put_before", "abc\x1b0xP2.\r", "aaabc"),
        ("put_count_then_plain_dot", "abc\x1b0xp2..\r", "baaaaac"),
        (
            "put_counted_then_count_then_plain",
            "abc\x1b0x3p2..\r",
            "baaaaaaac",
        ),
        (
            "put_before_count_then_plain_dot",
            "abc\x1b0xP2..\r",
            "aaaaabc",
        ),
        (
            "two_digit_leading_zero",
            "abcdefghijklmnopqrstuvwxyz\x1b023rx.\r",
            "xxxxxxxxxxxxxxxxxxxxxxxxxx",
        ),
        (
            "two_digit_saved",
            "abcdefghijklmnopqrstuvwxyz\x1b012rx.\r",
            "xxxxxxxxxxxxxxxxxxxxxxxxyz",
        ),
        (
            "two_digit_plain",
            "abcdefghijklmnopqrstuvwxyz\x1b010rx.\r",
            "xxxxxxxxxxxxxxxxxxxtuvwxyz",
        ),
        (
            "negative_count",
            "abcdefghij\x1b03ry\x1b-2.\r",
            "yyyyefghij",
        ),
        (
            "counted_dot_then_plain_dot",
            "abcdefghij\x1b03ry02..2.\r",
            "yyyyefghij",
        ),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_line_and_bells(desc, expected, 0, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_vi_cancelled_redo_survives_reads() {
    // A cancelled operator remains the redo change into the next read, where
    // GNU's initial-insert refresh does not replace it.
    let inputrc = "set editing-mode vi";
    for (desc, keys, first, second, bells) in [
        (
            "with_initial_text",
            "abc\x1b0dq\rdef\x1b.\r",
            "abc",
            "def ",
            1,
        ),
        ("empty_read", "abc\x1b0dq\r\x1b.\r", "abc", " ", 1),
        ("after_deletion", "abc\x1b0xdq\rdef\x1b.\r", "bc", "def ", 1),
        (
            "motion_before_redo",
            "abc\x1b0dq\rdef\x1b0.\r",
            "abc",
            "def ",
            1,
        ),
    ] {
        let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(
            keys.as_bytes(),
            inputrc,
            &[],
        );
        let sushline =
            run_sushline_harness_two_reads_with_inputrc_and_history(keys.as_bytes(), inputrc, &[]);
        assert_eq!(
            accepted_numbered_line(&bash, 1),
            Some(first.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(
            accepted_numbered_line(&bash, 2),
            Some(second.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_numbered_line(&sushline, 1),
            accepted_numbered_line(&bash, 1),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            accepted_numbered_line(&sushline, 2),
            accepted_numbered_line(&bash, 2),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bells,
            "{desc}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_exact_prefix_binding_uses_timeout_or_longer_sequence() {
    use portable_pty::CommandBuilder;

    let inputrc = concat!(
        "set keyseq-timeout 100\n",
        "\"\\C-x\": backward-char\n",
        "\"\\C-x\\C-a\": accept-line\n",
    );

    let before = b"ab\x18";
    let after = b"X\r";
    let pause = Duration::from_millis(900);
    let dir = tempfile::tempdir().expect("prefix timeout inputrc root");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write prefix timeout inputrc");
    let mut bash = CommandBuilder::new("bash");
    bash.env("HOME", dir.path());
    bash.env("HISTFILE", dir.path().join("history"));
    bash.env("INPUTRC", &path);
    bash.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#,
            READY_PROMPT
        ),
    ]);
    let bash = run_pty_paused_until(bash, before, pause, after, "SUSHLINE_ACCEPTED:");
    let mut sushline = sushline_harness_command();
    sushline.env("SUSHLINE_INPUTRC", inputrc);
    sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline.env("SUSHLINE_HISTORY", "");
    let sushline = run_pty_paused_until(sushline, before, pause, after, "SUSHLINE_ACCEPTED:");
    assert_eq!(accepted_line(&bash).as_deref(), Some("aXb"), "{bash:?}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("aXb"),
        "{sushline:?}"
    );

    let keys = b"ab\x18\x01";
    let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
    assert_eq!(accepted_line(&bash).as_deref(), Some("ab"), "{bash:?}");
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some("ab"),
        "{sushline:?}"
    );
}

#[test]
fn bash_and_sushline_vi_insert_escape_dispatches_after_keyseq_timeout() {
    let inputrc = concat!(
        "set editing-mode vi\n",
        "set show-mode-in-prompt on\n",
        "set keyseq-timeout 100\n",
    );
    let before = b"a\x1b";
    let after = b"aX\r";
    let pause = Duration::from_millis(900);
    let bash = run_bash_readline_paused_with_bindings(inputrc, before, pause, after);
    let sushline = run_sushline_harness_paused_with_inputrc(inputrc, before, pause, after);

    for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
        assert_eq!(
            accepted_line(output).as_deref(),
            Some("aX"),
            "{editor}: {output:?}"
        );
        assert_eq!(bell_count(output), 0, "{editor}: {output:?}");
    }
}

#[test]
fn bash_and_sushline_vi_replacement_esc_expires_on_keyseq_timeout() {
    // The ignored replacement ESC still introduces the next sequence when it
    // arrives promptly. After keyseq-timeout, GNU has expired that prefix and
    // the following CSI sequence is an unbound command.
    let before = b"abc\x1b0r\x1b";
    let after = b"[Cx\r";
    for (desc, pause, line, bells) in [
        ("prompt", Duration::from_millis(20), "ac", 0),
        ("expired", Duration::from_millis(900), "x", 1),
    ] {
        let bash =
            run_bash_readline_paused_with_bindings("set editing-mode vi", before, pause, after);
        let sushline = run_sushline_harness_paused_with_inputrc(
            "set editing-mode vi\nset keyseq-timeout 100",
            before,
            pause,
            after,
        );
        assert_bash_sushline_line_and_bells(desc, line, bells, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_vi_undo_after_cancelled_redo_survives_reads() {
    // A cancelled redo persists, but GNU still frees the undo list on the
    // next read's first entry to command mode.
    let inputrc = "set editing-mode vi";
    for (desc, keys, second, bells) in [
        ("undo", "abc\x1b0dq\rdef\x1bu\r", "def", 1),
        ("redo_then_undo", "abc\x1b0dq\rdef\x1b.u\r", "def ", 2),
        ("undo_all", "abc\x1b0dq\rdef\x1bU\r", "def", 1),
        ("redo_then_undo_all", "abc\x1b0dq\rdef\x1b.U\r", "def ", 2),
    ] {
        let bash = run_bash_readline_two_reads_with_inputrc_file_and_history(
            keys.as_bytes(),
            inputrc,
            &[],
        );
        let sushline =
            run_sushline_harness_two_reads_with_inputrc_and_history(keys.as_bytes(), inputrc, &[]);
        assert_eq!(
            accepted_numbered_line(&bash, 1),
            Some("abc".to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(
            accepted_numbered_line(&bash, 2),
            Some(second.to_string()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_numbered_line(&sushline, 1),
            accepted_numbered_line(&bash, 1),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            accepted_numbered_line(&sushline, 2),
            accepted_numbered_line(&bash, 2),
            "{desc}: bash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bells,
            "{desc}: bash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_and_sushline_vi_undo_restores_point_and_backs_off_at_end() {
    let inputrc = "set editing-mode vi";
    let cases = [
        ("delete_before_equal_text", "aaaaZ\x1b0xuiX\r", "aXaaaZ"),
        ("delete_at_end_then_insert", "abcdef\x1bxuiX\r", "abcdeXf"),
        ("delete_at_end_then_delete", "abcdef\x1bxux\r", "abcde"),
        (
            "change_then_undo_then_dot",
            "abcdef\x1bcwZ\x1bu.\r",
            "abcdeZ",
        ),
        (
            "change_then_undo_then_insert",
            "abcdef\x1bcwZ\x1buiX\r",
            "abcdeXf",
        ),
        ("insert_at_end_then_insert", "abc\x1bAX\x1buiY\r", "abYc"),
        ("insert_at_end_then_delete", "abc\x1bAX\x1bux\r", "ab"),
        (
            "insert_in_middle_then_insert",
            "abc\x1b0lxX\x1buiY\r",
            "aYc",
        ),
        ("last_character_then_delete", "a\x1bxux\r", ""),
        ("two_undos", "abcdef\x1bxxuux\r", "abcde"),
        ("counted_undo", "abcdef\x1bxx2ux\r", "abcde"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_put_dot_undo_group() {
    let inputrc = "set editing-mode vi";
    let cases = [
        ("put_dot_undo", "abc\x1b0xp.u\r", "bc"),
        ("put_two_dots_undo", "abc\x1b0xp..u\r", "bc"),
        ("put_dot_two_undos", "abc\x1b0xp.uu\r", "abc"),
        ("put_counted_dot_undo", "abc\x1b0xp2.u\r", "bc"),
        ("two_puts_undo", "abc\x1b0xppu\r", "bc"),
        ("put_dot_put_undo", "abc\x1b0xp.pu\r", "bc"),
        ("put_dot_upper_put_undo", "abc\x1b0xp.Pu\r", "baac"),
        ("put_before_equal_text", "aaaaZ\x1b0xPuiX\r", "XaaaZ"),
        ("upper_put_dot_undo", "abc\x1b0xP.u\r", "abc"),
        ("put_dot_delete_undo", "abc\x1b0xp.xu\r", "baac"),
        ("put_then_insert_undo", "abc\x1b0xpiX\x1bu\r", "bac"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_emacs_undo_keeps_end_point() {
    for (desc, keys, expected) in [
        ("undo_rubout_then_insert", "abc\x7f\x1fX\r", "abcX"),
        ("undo_rubout_then_rubout", "abc\x7f\x1f\x7f\r", "ab"),
        ("undo_rubout_left_insert", "abc\x7f\x1f\x1b[DX\r", "abXc"),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), "");
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), "");
        assert_bash_sushline_line_and_bells(desc, expected, 0, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_vi_put_leaves_point_on_last_character() {
    let cases = [
        ("lower_insert", "abc\x1b0xpiX\x1b\r", "bXac"),
        ("lower_delete", "abc\x1b0xpx\r", "bc"),
        ("lower_forward", "abc\x1b0xpl\r", "bac"),
        ("upper_insert", "abc\x1b0xPiX\x1b\r", "Xabc"),
        ("upper_delete", "abc\x1b0xPx\r", "bc"),
        ("counted_insert", "abc\x1b0x2piX\x1b\r", "baXac"),
        ("yanked_insert", "abc\x1byl0p iX\x1b\r", "acXbc"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi",
        &[],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_put_dot_replay_moves_forward() {
    let cases = [
        ("dot_insert", "abc\x1b0xp.iX\x1b\r", "baXac"),
        ("double_dot_insert", "abc\x1b0xp..iX\x1b\r", "baaXac"),
        ("counted_dot_insert", "abc\x1b0x2p.iX\x1b\r", "baaaXac"),
        ("upper_dot_insert", "abc\x1b0xP.iX\x1b\r", "Xaabc"),
        ("put_undo_dot", "abc\x1b0xpu.\r", "bca"),
        ("put_dot_undo_dot", "abc\x1b0xp.u.\r", "bca"),
        ("counted_put_undo_dot", "abc\x1b0x2pu.\r", "bcaa"),
        ("put_undo_double_dot", "abc\x1b0xpu..\r", "bcaa"),
        ("lower_put_after_l", "abc\x1b0xplp\r", "baca"),
        ("put_after_l_undo", "abc\x1b0xplpu\r", "bac"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi",
        &[],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_put_undo_group_uses_one_byte_yanks() {
    let cases = [
        ("yank_two", "abcd\x1b02xp.u\r", "cabd"),
        ("yank_three", "abcdef\x1b03xp.u\r", "dabcef"),
        ("yank_two_two_undos", "abcd\x1b02xp.uu\r", "cd"),
        ("single_byte_control", "abc\x1b0xp.u\r", "bc"),
        ("single_byte_count_control", "abc\x1b0x2pu\r", "bc"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi",
        &[],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_put_undo_group_splits_on_motion() {
    let cases = [
        ("backward", "abc\x1b0xph.u\r", "bac"),
        ("line_start", "abc\x1b0xp0.u\r", "bac"),
        ("line_end", "abc\x1b0xp$.u\r", "bac"),
        ("after_dot", "abc\x1b0xp.0.u\r", "baac"),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi",
        &[],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_put_undo_respects_byte_cap() {
    let cases = [
        ("twenty_puts", "pppppppppppppppppppp", "bc"),
        (
            "twenty_one_puts",
            "ppppppppppppppppppppp",
            "baaaaaaaaaaaaaaaaaaaac",
        ),
        (
            "twenty_two_puts",
            "pppppppppppppppppppppp",
            "baaaaaaaaaaaaaaaaaaaac",
        ),
        ("put_and_nineteen_dots", "p...................", "bc"),
        (
            "put_and_twenty_dots",
            "p....................",
            "baaaaaaaaaaaaaaaaaaaac",
        ),
        (
            "put_and_twenty_one_dots",
            "p.....................",
            "baaaaaaaaaaaaaaaaaaaac",
        ),
        (
            "counted_crosses_cap",
            "ppppppppppppppppppp2p",
            "baaaaaaaaaaaaaaaaaaaac",
        ),
        (
            "counted_then_dot_crosses",
            "pppppppppppppppppp2p.",
            "baaaaaaaaaaaaaaaaaaaac",
        ),
        ("counted_early", "2ppppppppppppppppppp", "bc"),
    ];
    let batched = cases
        .iter()
        .map(|(context, ops, expected)| {
            let keys = format!("abc\x1b0x{ops}u\r");
            BatchedEditingCase {
                context,
                keys: keys.into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi",
        &[],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_insert_undo_keeps_long_run() {
    let cases = [
        (
            "insert_twenty",
            "abc\x1b0iaaaaaaaaaaaaaaaaaaaa\x1bu\r",
            "abc",
            "vi",
        ),
        (
            "insert_twenty_one",
            "abc\x1b0iaaaaaaaaaaaaaaaaaaaaa\x1bu\r",
            "abc",
            "vi",
        ),
        (
            "insert_forty",
            "abc\x1b0iaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\x1bu\r",
            "abc",
            "vi",
        ),
        (
            "insert_multibyte_twenty_two",
            "abc\x1b0iééééééééééé\x1bu\r",
            "abc",
            "vi",
        ),
        (
            "replace_twenty_one",
            "abc\x1b0RXXXXXXXXXXXXXXXXXXXXX\x1bu\r",
            "abc",
            "vi",
        ),
        (
            "insert_dot_twenty_one",
            "abc\x1biX\x1b.....................u\r",
            "abXXXXXXXXXXXXXXXXXXXXXc",
            "vi",
        ),
        (
            "emacs_twenty_one",
            "aaaaaaaaaaaaaaaaaaaaa\x1fX\r",
            "aaaaaaaaaaaaaaaaaaaaX",
            "emacs",
        ),
    ];
    let mut vi_ascii = Vec::new();
    let mut vi_utf8 = Vec::new();
    let mut emacs = Vec::new();
    for (context, keys, expected, mode) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        };
        if mode == "emacs" {
            emacs.push(case);
        } else if keys.is_ascii() {
            vi_ascii.push(case);
        } else {
            vi_utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, "set editing-mode vi", &[], &vi_ascii);
    assert_batched_editing_cases(
        cwd,
        "set editing-mode vi",
        &[("LC_ALL", "C.UTF-8")],
        &vi_utf8,
    );
    assert_batched_editing_cases(cwd, "", &[], &emacs);
}

#[test]
fn bash_and_sushline_first_counted_vi_put_respects_byte_cap() {
    let cases = [
        ("p_twenty", "abc\x1b0x20pu\r", "bc"),
        ("p_twenty_one", "abc\x1b0x21pu\r", "baaaaaaaaaaaaaaaaaaaac"),
        ("p_twenty_five", "abc\x1b0x25pu\r", "baaaaaaaaaaaaaaaaaaaac"),
        ("p_twenty_five_two_undos", "abc\x1b0x25puu\r", "bc"),
        ("P_twenty_five", "abc\x1b0x25Pu\r", "aaaaaaaaaaaaaaaaaaaabc"),
        ("P_twenty_five_two_undos", "abc\x1b0x25Puu\r", "bc"),
        (
            "insert_dot_twenty_five_control",
            "abc\x1b0xiX\x1b25.uu\r",
            "bc",
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi",
        &[],
        &batched,
    );
}

#[test]
fn bash_and_sushline_counted_vi_put_undo_chunks() {
    let cases = [
        ("count_forty", "xab\x1b0lx40pu\r", "xbaaaaaaaaaaaaaaaaaaaa"),
        (
            "count_forty_five",
            "xab\x1b0lx45pu\r",
            "xbaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ),
        (
            "count_forty_five_two_undos",
            "xab\x1b0lx45puu\r",
            "xbaaaaaaaaaaaaaaaaaaaa",
        ),
        ("count_forty_five_three_undos", "xab\x1b0lx45puuu\r", "xb"),
        ("count_sixty_three_undos", "xab\x1b0lx60puuu\r", "xb"),
        (
            "dot_after_count_forty_five",
            "xab\x1b0lx45p.u\r",
            "xbaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ),
        ("multibyte_two_yank", "xéb\x1b0lx10pu\r", "xbééééééééé"),
        (
            "multibyte_two_yank_two_undos",
            "xéb\x1b0lx10puu\r",
            "xbéééééééé",
        ),
        (
            "multibyte_three_yank",
            "x漢b\x1b0lx10pu\r",
            "xb漢漢漢漢漢漢漢漢漢",
        ),
        ("multibyte_uppercase_put", "xéb\x1b0lx10Pu\r", "xéééééééééb"),
        (
            "upper_dot_one_undo",
            "xab\x1b0lx45P.u\r",
            "xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab",
        ),
        (
            "upper_dot_two_undos",
            "xab\x1b0lx45P.uu\r",
            "xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab",
        ),
        (
            "upper_dot_three_undos",
            "xab\x1b0lx45P.uuu\r",
            "xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab",
        ),
        (
            "multibyte_dot_one_undo",
            "xéb\x1b0lx10p.u\r",
            "xbééééééééééééééééééé",
        ),
        (
            "multibyte_dot_two_undos",
            "xéb\x1b0lx10p.uu\r",
            "xbéééééééééééééééééé",
        ),
        (
            "multibyte_dot_three_undos",
            "xéb\x1b0lx10p.uuu\r",
            "xbééééééééééééééééé",
        ),
        (
            "three_byte_dot_one_undo",
            "x漢b\x1b0lx10p.u\r",
            "xb漢漢漢漢漢漢漢漢漢漢漢漢漢漢漢漢漢漢漢",
        ),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, keys, expected) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        };
        if keys.is_ascii() {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, "set editing-mode vi", &[], &ascii);
    assert_batched_editing_cases(cwd, "set editing-mode vi", &[("LC_ALL", "C.UTF-8")], &utf8);
}

#[test]
fn bash_and_sushline_emacs_undo_cap_after_vi_mode_switch() {
    let inputrc = concat!(
        "set editing-mode vi\n",
        "set keymap vi-insert\n",
        "\"\\C-t\": emacs-editing-mode"
    );
    for (desc, inserted) in [("twenty_one", 21), ("twenty_five", 25)] {
        let keys = "abc\x1bA\x14".to_owned() + &"a".repeat(inserted) + "\x1f\r";
        let expected = "abc".to_owned() + &"a".repeat(20);
        let bash = run_bash_readline_with_inputrc_file(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_line_and_bells(desc, expected.as_ref(), 0, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_long_vi_edit_undo_entries() {
    let inputrc = "set editing-mode vi";
    let thirty_a = "a".repeat(30);
    let thirty_six = "abcdefghijklmnopqrstuvwxyz0123456789".to_string();
    for (desc, keys, expected, bells) in [
        (
            "delete_line",
            format!("{thirty_a}\x1bddu\r"),
            thirty_a.clone(),
            0,
        ),
        (
            "change_line",
            format!("{thirty_a}\x1bccbbbbb\x1bu\r"),
            thirty_a.clone(),
            0,
        ),
        (
            "counted_x",
            format!("{thirty_six}\x1b030xu\r"),
            thirty_six.clone(),
            0,
        ),
        (
            "counted_r",
            format!("{thirty_six}\x1b030rxu\r"),
            thirty_six.clone(),
            0,
        ),
        (
            "counted_r_dot_one_undo",
            "abcdefghij\x1b03rx.u\r".to_string(),
            "xxxdefghij".to_string(),
            0,
        ),
        (
            "counted_r_dot_two_undos",
            "abcdefghij\x1b03rx.uu\r".to_string(),
            "abcdefghij".to_string(),
            0,
        ),
        (
            "two_dot_replays_one_undo",
            "abcdefghij\x1b03rx..u\r".to_string(),
            "xxxxxfghij".to_string(),
            0,
        ),
        (
            "multibyte_counted_r",
            "xéééé\x1b03rxu\r".to_string(),
            "xéééé".to_string(),
            0,
        ),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_line_and_bells(desc, expected.as_ref(), bells, &bash, &sushline);
    }
}

#[test]
fn bash_and_sushline_vi_insert_redo_chains_and_counts() {
    let inputrc = "set editing-mode vi";
    let cases = [
        ("append_then_append_dot", "a1\x1ba2\x1b.\r", "a122", 0),
        ("insert_then_append_dot", "i1\x1ba2\x1b.\r", "i122", 0),
        (
            "counted_insert_dot",
            "abc\x1b05ihello\x1b.\r",
            "hellhellooabc",
            0,
        ),
        (
            "counted_insert_explicit_dot",
            "abc\x1b05ihello\x1b3..\r",
            "hellhellohellohellhelloooabc",
            0,
        ),
        (
            "counted_append_dot",
            "abc\x1b05ahello\x1b.\r",
            "ahellohellobc",
            0,
        ),
        (
            "undo_dot_before_equal_bytes",
            "aaa\x1b0ia\x1b.uiX\r",
            "Xaaaa",
            0,
        ),
        ("append_then_append_dot_undo", "a1\x1ba2\x1b.u\r", "a12", 0),
        ("append_then_two_dots", "a1\x1ba2\x1b..\r", "a1222", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
    // GNU drops the pre-correction text from the repeated insertion;
    // sushline repeats the complete corrected insertion.
    for (desc, keys, bash_expected, sushline_expected) in [
        (
            "append_after_rubout",
            "abc\x1bAXY\x7fZ\x1b0.\r",
            "abcXZZ",
            "abcXZXZ",
        ),
        (
            "append_after_word_kill",
            "abc def\x1bAX Y\x17Z\x1b0.\r",
            "abc defX ZZ",
            "abc defX ZX Z",
        ),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_divergent_line_and_bells(
            desc,
            bash_expected,
            sushline_expected,
            0,
            &bash,
            &sushline,
        );
    }
}

#[test]
fn bash_and_sushline_vi_explicit_dot_counts() {
    let inputrc = "set editing-mode vi";
    let cases = [
        (
            "replace_explicit",
            "abcdefghij\x1b03rx3.\r",
            "xxxxxfghij",
            0,
        ),
        (
            "replace_explicit_then_plain",
            "abcdefghij\x1b03rx2..\r",
            "xxxxxfghij",
            0,
        ),
        (
            "replace_plain_then_explicit",
            "abcdefghij\x1b03rx.3.\r",
            "xxxxxxxhij",
            0,
        ),
        ("delete_explicit", "abcdefghij\x1b03x3.\r", "ghij", 0),
        (
            "delete_plain_then_explicit",
            "abcdefghij\x1b03x.2.\r",
            "ij",
            0,
        ),
        ("change_explicit", "abc def ghi\x1b0cwZ\x1b3.\r", "Z", 0),
        (
            "replace_explicit_then_undo",
            "abcdefghij\x1b03rx3.u\r",
            "xxxdefghij",
            0,
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_insert_yank_pop_matches_gnu() {
    let inputrc =
        "set editing-mode vi\nset keymap vi-insert\n\"Q\": vi-yank-pop\n\"W\": yank-pop\n";
    let mut cases = vec![
        ("vi_no_yank", "", "Q", 2, 2),
        ("plain_no_yank", "", "W", 2, 2),
    ];
    for (name, cmd) in [("vi", "Q"), ("plain", "W")] {
        for count in 1..=4 {
            cases.push((
                name,
                "one\x17two\x17three\x17X\x19",
                cmd,
                count,
                if name == "vi" { count } else { 0 },
            ));
        }
    }
    for (name, prefix, cmd, count, bells) in cases {
        let keys = format!("{prefix}{}\r", cmd.repeat(count));
        let bash = run_bash_readline_with_inputrc_file(keys.as_bytes(), inputrc);
        let sush = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_eq!(
            accepted_line(&bash),
            accepted_line(&sush),
            "{name}: bash={bash:?} sushline={sush:?}"
        );
        assert_eq!(
            bell_count(&bash),
            bells,
            "{name}: bash={bash:?} sushline={sush:?}"
        );
        assert_eq!(
            bell_count(&sush),
            bell_count(&bash),
            "{name}: bash={bash:?} sushline={sush:?}"
        );
    }

    // A failed vi-yank-pop invalidates the yank state in GNU, so the next
    // plain yank-pop rings instead of staying silent.
    for (suffix, bells) in [
        ("QW", 2),
        ("QWWW", 4),
        ("WQW", 2),
        ("WWQWW", 3),
        ("QWQW", 4),
    ] {
        let keys = format!("one\x17two\x17three\x17X\x19{suffix}\r");
        let bash = run_bash_readline_with_inputrc_file(keys.as_bytes(), inputrc);
        let sush = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some("Xthree"),
            "{suffix}: bash={bash:?}"
        );
        assert_eq!(
            accepted_line(&sush),
            accepted_line(&bash),
            "{suffix}: bash={bash:?} sushline={sush:?}"
        );
        assert_eq!(bell_count(&bash), bells, "{suffix}: bash={bash:?}");
        assert_eq!(
            bell_count(&sush),
            bell_count(&bash),
            "{suffix}: bash={bash:?} sushline={sush:?}"
        );
    }
}

#[test]
fn bash_and_sushline_vi_command_yank_pop_matches_gnu() {
    let inputrc =
        "set editing-mode vi\nset keymap vi-command\n\"Q\": vi-yank-pop\n\"W\": yank-pop\n";
    let cases = [
        ("no_kill", "Q", "Q", 0),
        ("kills_without_put", "one\x17two\x17three\x17\x1bQ", "", 1),
        (
            "insert_yank_then_command",
            "one\x17two\x17three\x17X\x19\x1bQ",
            "Xthree",
            1,
        ),
        (
            "command_yank",
            "one\x17two\x17three\x17\x1b\x19Q",
            "three",
            1,
        ),
        ("put", "one\x17two\x17three\x17\x1bpQ", "three", 0),
        ("put_before", "one\x17two\x17three\x17\x1bPQ", "three", 0),
        (
            "put_repeated",
            "one\x17two\x17three\x17\x1bpQQQ",
            "three",
            0,
        ),
        (
            "put_then_motion_zero",
            "one\x17two\x17three\x17\x1bp0Q",
            "three",
            1,
        ),
        (
            "put_then_motion_back",
            "one\x17two\x17three\x17\x1bphQ",
            "three",
            1,
        ),
        (
            "put_then_failed_motion",
            "one\x17two\x17three\x17\x1bplQ",
            "three",
            2,
        ),
        ("single_byte_put", "a\x17b\x17c\x17\x1bpQ", "c", 0),
        (
            "single_byte_put_repeated",
            "a\x17b\x17c\x17\x1bpQQQ",
            "c",
            0,
        ),
        (
            "plain_pop_after_put",
            "one\x17two\x17three\x17\x1bpWWW",
            "three",
            3,
        ),
        (
            "plain_pop_then_vi_pop",
            "one\x17two\x17three\x17\x1bpWQ",
            "three",
            2,
        ),
        (
            "numeric_plain_pop",
            "one\x17two\x17three\x17\x1bp2W",
            "three",
            1,
        ),
        (
            "numeric_plain_pop_repeated",
            "one\x17two\x17three\x17\x1bp2WW",
            "three",
            2,
        ),
        (
            "numeric_vi_pop_after_put",
            "one\x17two\x17three\x17\x1bp2Q",
            "three",
            0,
        ),
        (
            "numeric_plain_pop_after_vi_pop",
            "one\x17two\x17three\x17\x1bp2QW",
            "three",
            1,
        ),
    ];
    for (name, keys, line, bells) in cases {
        let keys = format!("{keys}\r");
        let bash = run_bash_readline_with_inputrc_file(keys.as_bytes(), inputrc);
        let sush = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_eq!(
            accepted_line(&bash).as_deref(),
            Some(line),
            "{name}: bash={bash:?}"
        );
        assert_eq!(
            accepted_line(&sush),
            accepted_line(&bash),
            "{name}: bash={bash:?} sushline={sush:?}"
        );
        assert_eq!(bell_count(&bash), bells, "{name}: bash={bash:?}");
        assert_eq!(
            bell_count(&sush),
            bell_count(&bash),
            "{name}: bash={bash:?} sushline={sush:?}"
        );
    }
}

#[test]
fn bash_and_sushline_vi_failed_word_motion_rings() {
    let inputrc = "set editing-mode vi\n";
    let ascii_cases = [
        ("eol_w", "abcdefghij\u{1b}w\r", "abcdefghij", 1),
        ("eol_W", "abcdefghij\u{1b}W\r", "abcdefghij", 1),
        ("empty_w", "\u{1b}w\r", "", 1),
        ("one_word_w", "abc def\u{1b}w\r", "abc def", 1),
        ("one_word_ww", "abc def\u{1b}ww\r", "abc def", 2),
        ("one_word_counted_w", "abc def\u{1b}2w\r", "abc def", 1),
        ("one_word_W", "abc def\u{1b}W\r", "abc def", 1),
        (
            "three_words_w_success",
            "abc def ghi\u{1b}0www\r",
            "abc def ghi",
            0,
        ),
        (
            "three_words_w_overshoot",
            "abc def ghi\u{1b}0wwww\r",
            "abc def ghi",
            1,
        ),
        (
            "three_words_W_overshoot",
            "abc def ghi\u{1b}0WWWW\r",
            "abc def ghi",
            1,
        ),
        ("delete_word", "abc def\u{1b}dw\r", "abc de", 0),
        ("delete_bigword", "abc def\u{1b}dW\r", "abc de", 0),
        ("delete_counted_word", "abc def\u{1b}d2w\r", "abc de", 0),
        ("change_word", "abc def\u{1b}cwXYZ\u{1b}\r", "abc deXYZ", 0),
        ("failed_motion_keeps_point", "abc\u{1b}wiX\r", "abXc", 1),
        ("failed_motion_append_point", "abc\u{1b}WaX\r", "abcX", 1),
        (
            "overshoot_keeps_point",
            "abc def\u{1b}0wwwiX\r",
            "abc deXf",
            1,
        ),
        (
            "counted_overshoot_silent",
            "abc def ghi\u{1b}04w\r",
            "abc def ghi",
            0,
        ),
        ("single_word_count_silent", "abc\u{1b}02w\r", "abc", 0),
    ];
    let multibyte_cases = [
        ("multibyte_w_point", "αβγ\u{1b}0wiX\r", "αβXγ", 0),
        ("multibyte_counted_w_point", "αβγδ\u{1b}02wiX\r", "αβγXδ", 0),
        ("multibyte_ww_point", "αβ γδ\u{1b}0wwiX\r", "αβ γXδ", 0),
    ];
    let ascii = ascii_cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let multibyte = multibyte_cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, inputrc, &[], &ascii);
    assert_batched_editing_cases(cwd, inputrc, &[("LC_ALL", "C.UTF-8")], &multibyte);
}

#[test]
fn bash_and_sushline_vi_failed_backward_word_motion_rings() {
    let inputrc = "set editing-mode vi\n";
    let cases = [
        ("empty_b", "\u{1b}b\r", "", 1),
        ("empty_B", "\u{1b}B\r", "", 1),
        ("column_zero_b", "abc\u{1b}0b\r", "abc", 1),
        ("column_zero_B", "abc\u{1b}0B\r", "abc", 1),
        (
            "column_zero_repeated_b",
            "abc def ghi\u{1b}0bbb\r",
            "abc def ghi",
            3,
        ),
        (
            "column_zero_counted_b",
            "abc def ghi\u{1b}02b\r",
            "abc def ghi",
            1,
        ),
        ("from_middle_b", "abc def ghi\u{1b}0lb\r", "abc def ghi", 0),
        (
            "from_middle_repeated_b",
            "abc def ghi\u{1b}0lbb\r",
            "abc def ghi",
            1,
        ),
        (
            "from_end_count_overshoots",
            "abc def ghi\u{1b}10b\r",
            "abc def ghi",
            0,
        ),
        (
            "delete_at_column_zero",
            "abc def ghi\u{1b}0db\r",
            "abc def ghi",
            1,
        ),
        (
            "delete_bigword_at_column_zero",
            "abc def ghi\u{1b}0dB\r",
            "abc def ghi",
            1,
        ),
        (
            "yank_at_column_zero",
            "abc def ghi\u{1b}0yb\r",
            "abc def ghi",
            1,
        ),
        ("delete_success", "abc def ghi\u{1b}db\r", "abc def i", 0),
        (
            "delete_bigword_success",
            "abc def ghi\u{1b}dB\r",
            "abc def i",
            0,
        ),
        (
            "failed_motion_keeps_point",
            "abc def ghi\u{1b}0biX\r",
            "Xabc def ghi",
            1,
        ),
        (
            "failed_bigword_keeps_point",
            "abc def ghi\u{1b}0BaX\r",
            "aXbc def ghi",
            1,
        ),
        (
            "back_off_then_failed_motion",
            "abc def ghi\u{1b}0hdb\r",
            "abc def ghi",
            2,
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

#[test]
fn bash_and_sushline_vi_zero_width_change_enters_insert() {
    let inputrc = "set editing-mode vi\n";
    let cases = [
        ("c0_then_i", "abc\u{1b}0c0iX\u{1b}\r", "iXabc", 0),
        ("c0", "abc\u{1b}0c0XYZ\u{1b}\r", "XYZabc", 0),
        ("ch", "abc\u{1b}0chXYZ\u{1b}\r", "XYZabc", 1),
        ("c_caret", "abc\u{1b}0c^XYZ\u{1b}\r", "XYZabc", 0),
        ("c0_dot", "abc\u{1b}0c0XYZ\u{1b}.\r", "XYZZabc", 0),
        ("c0_undo", "abc\u{1b}0c0XYZ\u{1b}u\r", "abc", 0),
        ("c0_multibyte_insert", "abc\u{1b}0c0αβ\u{1b}\r", "αβabc", 0),
        ("cw_control", "abc def\u{1b}0cwXYZ\u{1b}\r", "XYZ def", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

#[test]
fn bash_and_sushline_vi_non_ascii_word_motion_bells() {
    let inputrc = "set editing-mode vi\n";
    let cases = [
        ("non_ascii_w", "αβγ\u{1b}w\r", "αβγ", 0),
        ("non_ascii_ww", "αβγ\u{1b}ww\r", "αβγ", 0),
        ("longer_non_ascii_w", "αβγδ\u{1b}w\r", "αβγδ", 0),
        ("mixed_non_ascii_w", "αβ γδ\u{1b}w\r", "αβ γδ", 0),
        ("ascii_then_non_ascii_w", "abc αβ\u{1b}w\r", "abc αβ", 0),
        ("non_ascii_then_ascii_w", "αβ abc\u{1b}w\r", "αβ abc", 1),
        ("non_ascii_b", "αβγ\u{1b}b\r", "αβγ", 0),
        ("non_ascii_column_zero_b", "αβγ\u{1b}0b\r", "αβγ", 1),
        ("non_ascii_column_zero_B", "αβγ\u{1b}0B\r", "αβγ", 1),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

/// Paired GNU 5.3 / Readline 8.3 pins for byte-wise insertion inside UTF-8.
///
/// `forward-byte` and `backward-byte` can leave point between the bytes of a
/// multibyte character. Both editors accept the same raw bytes; a lossy
/// string comparison would hide the difference between those bytes and
/// U+FFFD. The following checkpoint fixture pins the distinguishing
/// pre-acceptance redisplay fragments.
#[test]
fn bash_and_sushline_bytewise_insertion_inside_utf8_keeps_raw_bytes() {
    let inputrc = "\"\\C-xf\": forward-byte\n\"\\C-xb\": backward-byte\n";
    let batched = [
        BatchedEditingCase {
            context: "negative_forward_byte",
            keys: b"abcd\x1b-3\x18fX\r".to_vec(),
            expected: b"aXbcd",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "negative_backward_byte_overshoot",
            keys: b"abcd\x02\x02\x1b-3\x18bX\r".to_vec(),
            expected: b"abcdX",
            expected_bells: Some(1),
        },
        BatchedEditingCase {
            context: "insert_ascii_inside_utf8",
            keys: b"\xc3\xa4b\x01\x18f\x18b\x18fZ\r".to_vec(),
            expected: &[0xc3, 0x5a, 0xa4, 0x62],
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "insert_ascii_backward_inside_utf8",
            keys: b"\xc3\xa4b\x02\x18bZ\r".to_vec(),
            expected: &[0xc3, 0x5a, 0xa4, 0x62],
            expected_bells: Some(0),
        },
    ];
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        inputrc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

/// Paired pre-Enter checkpoint for the same insertion. Ctrl-G after each
/// complete key step makes the captured frame causal: the `Z` paint is present
/// or absent before `accept-line` can affect redisplay.
#[test]
fn bash_and_sushline_bytewise_insertion_paint_differs_before_enter() {
    require_oracle_host();
    let dir = tempfile::tempdir().expect("tempdir");
    let inputrc = "\"\\C-xf\": forward-byte\n\"\\C-xb\": backward-byte\n";
    let inputrc_path = dir.path().join("inputrc");
    fs::write(&inputrc_path, inputrc).expect("write inputrc");
    let script = r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "SUSHLINE_READY>" line; printf 'BASH_ACCEPTED_HEX:'; printf '%s' "$line" | od -An -v -tx1 | tr -d '[:space:]'; printf '\n'"#;
    let size = pty_size(24, 80);
    let steps: Vec<Vec<u8>> = vec![
        b"\xc3\xa4b".to_vec(),
        vec![0x01],
        b"\x18f".to_vec(),
        b"\x18b".to_vec(),
        b"\x18fZ".to_vec(),
    ];

    let mut bash_command = portable_pty::CommandBuilder::new("bash");
    bash_command.env("INPUTRC", inputrc_path.to_string_lossy().as_ref());
    bash_command.env("HOME", dir.path());
    bash_command.env("LC_ALL", "C.UTF-8");
    bash_command.args(["--noprofile", "--norc", "-i", "-c", script]);
    let bash_frames = run_pty_checkpoints_raw(bash_command, READY_PROMPT, &steps, size);

    let mut sush_command = sushline_harness_command();
    sush_command.env("SUSHLINE_INPUTRC", inputrc);
    sush_command.env("SUSHLINE_PROMPT", READY_PROMPT);
    sush_command.env("SUSHLINE_HISTORY", "");
    sush_command.env("LC_ALL", "C.UTF-8");
    let sush_frames = run_pty_checkpoints_raw(sush_command, READY_PROMPT, &steps, size);

    assert_eq!(bash_frames.len(), steps.len());
    assert_eq!(sush_frames.len(), steps.len());
    let bash = bash_frames.last().expect("bash final frame");
    let sush = sush_frames.last().expect("sushline final frame");
    assert!(
        bash.ends_with(b"\x08\x08\xc3\x1b[C"),
        "bash must stop at the partial-byte patch before Enter: {bash:?}"
    );
    assert!(
        !bash.contains(&b'Z'),
        "bash must not paint the inserted Z before Enter: {bash:?}"
    );
    assert!(
        sush.windows(READY_PROMPT.len() + 4)
            .any(|window| window == b"SUSHLINE_READY>\xc3\x5a\xa4\x62"),
        "sushline must repaint the inserted Z before Enter: {sush:?}"
    );
    assert_eq!(
        sush.iter().filter(|byte| **byte == b'Z').count(),
        1,
        "sushline must paint the inserted Z once before Enter: {sush:?}"
    );
    assert!(
        !sush
            .windows(6)
            .any(|window| window == b"\x08\x08\xc3\x1b[C"),
        "sushline must not use GNU's partial-byte patch before Enter: {sush:?}"
    );
}

/// Paired GNU 5.3 / Readline 8.3 pin for undo point after a mode switch.
///
/// Undo must use the active editing mode: a prior visit to vi command mode
/// must not keep the vi end-of-line back-off after `emacs-editing-mode`.
#[test]
fn bash_and_sushline_undo_point_follows_active_mode() {
    let rc = "set editing-mode vi\n\"\\C-o\": emacs-editing-mode\n";
    let cases = [
        ("abc\u{1b}A\u{f}\u{7f}\u{1f}X\r", "abcX", 0),
        ("abc\u{1b}A\u{f}\u{7f}\u{1f}\u{7f}\r", "ab", 0),
        ("abc\u{f}\u{7f}\u{1f}X\r", "abcX", 0),
        ("abc\u{1b}A\u{1f}X\r", "abcX", 1),
    ];
    for (keys, expected, bells) in cases {
        let bash = run_bash_readline_with_inputrc_file(keys.as_bytes(), rc);
        let sush = run_sushline_harness_with_inputrc(keys.as_bytes(), rc);
        assert_eq!(accepted_line(&bash), Some(expected.to_owned()), "{keys:?}");
        assert_eq!(accepted_line(&sush), Some(expected.to_owned()), "{keys:?}");
        assert_eq!(bell_count(&bash), bells, "{keys:?}");
        assert_eq!(bell_count(&sush), bells, "{keys:?}");
    }
}

/// Paired GNU 5.3 / Readline 8.3 pin for repeated zero-width change dot replay.
///
/// GNU leaves redo point after the inserted text, so a second dot edits the
/// next span; the trailing ESC of a recorded zero-width redo must not back it
/// up. The `cw` control keeps the nonzero-width replay point unchanged.
#[test]
fn bash_and_sushline_zero_width_change_repeated_dot_point() {
    let rc = "set editing-mode vi\n";
    let cases = [
        ("c0_repeat", "abc\u{1b}0c0X\u{1b}..\r", "XXabc", 0),
        ("c0_insert", "abc\u{1b}0c0X\u{1b}.iY\u{1b}\r", "XYXabc", 0),
        ("ch_repeat", "abc\u{1b}0chX\u{1b}..\r", "XXabc", 2),
        ("ch_insert", "abc\u{1b}0chX\u{1b}.iY\u{1b}\r", "XYXabc", 2),
        ("caret_repeat", "abc\u{1b}0c^X\u{1b}..\r", "XXabc", 0),
        (
            "caret_insert",
            "abc\u{1b}0c^X\u{1b}.iY\u{1b}\r",
            "XYXabc",
            0,
        ),
        (
            "multibyte_repeat_insert",
            "αβγ\u{1b}0c0X\u{1b}..iY\u{1b}\r",
            "XYXαβγ",
            0,
        ),
        ("cw_control", "abc\u{1b}0cwX\u{1b}..iY\u{1b}\r", "YX", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        rc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}

/// Paired GNU 5.3 / Readline 8.3 pin for counted zero-width vi changes.
///
/// A count before `c0` must not absorb the zero motion as another count
/// digit; the change and its dot replay keep GNU's accepted line and point.
#[test]
fn bash_and_sushline_counted_zero_width_change_matches_gnu() {
    let rc = "set editing-mode vi\n";
    let cases = [
        ("counted_2c0", "abc\u{1b}02c0X\u{1b}\r", "Xabc", 0),
        ("counted_2ch", "abc\u{1b}02chX\u{1b}\r", "Xabc", 1),
        ("counted_2cb", "abc\u{1b}02cbX\u{1b}\r", "Xabc", 1),
        ("counted_3c0_xy", "abc\u{1b}03c0XY\u{1b}\r", "XYabc", 0),
        ("counted_2c0_xyz", "abc\u{1b}02c0XYZ\u{1b}\r", "XYZabc", 0),
        ("counted_2c0_insert", "abc\u{1b}02c0iY\u{1b}\r", "iYabc", 0),
        ("counted_2c0_dot", "abc\u{1b}02c0X\u{1b}.\r", "XXabc", 0),
        (
            "counted_2c0_two_dots",
            "abc\u{1b}02c0X\u{1b}..\r",
            "XXabc",
            0,
        ),
        (
            "counted_2c0_dot_insert",
            "abc\u{1b}02c0X\u{1b}.iY\u{1b}\r",
            "XYXabc",
            0,
        ),
        ("counted_2c0x", "abc\u{1b}2c0X\u{1b}\r", "Xc", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &[], &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for undo after repeated zero-width dots.
///
/// From the second dot onward GNU consumes one no-op undo entry per replay
/// before undoing the recorded edits; point still stays after the inserted
/// text. The `cw` nonzero-width path is deliberately left out of this claim.
#[test]
fn bash_and_sushline_zero_width_change_undo_steps() {
    let rc = "set editing-mode vi\n";
    let lines = [
        ("abc", "0c0", 0),
        ("abc", "0cb", 2),
        ("abc", "0ch", 2),
        ("abc", "0cB", 2),
        ("abc", "0c^", 0),
        ("αβγ", "0c0", 0),
    ];
    let suffixes = [
        ("..u", 2),
        ("..uu", 1),
        ("..uuu", 0),
        ("...uu", 2),
        ("...uuu", 1),
        (".u", 1),
    ];
    let mut rows = Vec::new();
    for (line, motion, bells) in lines {
        for (suffix, remaining_insertions) in suffixes {
            let keys = format!("{line}\x1b{motion}X\x1b{suffix}\r");
            let expected = format!("{}{line}", "X".repeat(remaining_insertions));
            rows.push((format!("{keys:?}"), keys.into_bytes(), expected, bells));
        }
    }
    let batched = rows
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.clone(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        rc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );
}
