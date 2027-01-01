use super::*;

/// At line end, a UTF-8 vi word motion must not stop between a base
/// character and its combining mark: the edit point stays before the whole
/// grapheme. Byte-oriented motion keeps its raw-byte endpoint.
#[test]
fn bash_and_sushline_vi_word_motion_final_combining_grapheme() {
    let charwise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n"
    );
    let bytewise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C.UTF-8")];
    let charwise_cases = [
        BatchedEditingCase {
            context: "w_insert",
            keys: "abe\u{301}\x1b0wiX\x1b\r".as_bytes().to_vec(),
            expected: "abXe\u{301}".as_bytes(),
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "bigword_insert",
            keys: "abe\u{301}\x1b0WiX\x1b\r".as_bytes().to_vec(),
            expected: "abXe\u{301}".as_bytes(),
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "w_delete_final_char",
            keys: "abe\u{301}\x1b0wx\x1b\r".as_bytes().to_vec(),
            expected: b"ab",
            expected_bells: Some(0),
        },
    ];
    let bytewise_cases = [BatchedEditingCase {
        context: "bytewise_w_insert",
        keys: "abe\u{301}\x1b0wiX\x1b\r".as_bytes().to_vec(),
        expected: "abeX\u{301}".as_bytes(),
        expected_bells: Some(0),
    }];

    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, charwise_rc, &env, &charwise_cases);
    assert_batched_editing_cases(cwd, bytewise_rc, &env, &bytewise_cases);
}

/// Paired GNU 5.3 / Readline 8.3 pin for the vi replace register: `r` makes
/// the displaced unit pasteable, a counted replace keeps only the last
/// displaced unit, and a register already filled by `x` is replaced before
/// a following `p` puts its new content.
#[test]
fn bash_and_sushline_vi_replace_updates_paste_register() {
    let charwise_rc = "set editing-mode vi";
    let charwise_cases = [
        ("put_before", "abc\x1b0raP\r", "aabc", 0),
        ("put_after", "abc\x1b0rap\r", "aabc", 0),
        ("counted_put_before", "abcd\x1b02raP\r", "abacd", 0),
        ("counted_put_after", "abcd\x1b02rap\r", "aabcd", 0),
        ("multibyte_put_before", "a\u{e9}b\x1b0rXP\r", "aX\u{e9}b", 0),
        (
            "multibyte_counted_put_before",
            "a\u{e9}b\u{e9}\x1b02rXP\r",
            "X\u{e9}Xb\u{e9}",
            0,
        ),
    ];
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for (context, keys, expected, bells) in charwise_cases {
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
    assert_batched_editing_cases(cwd, charwise_rc, &[], &ascii);
    assert_batched_editing_cases(cwd, charwise_rc, &[("LC_ALL", "C.UTF-8")], &utf8);

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let cases = [
        ("ascii_put_before", &b"abc\x1b0raP\r"[..], &b"aabc"[..], 0),
        (
            "counted_put_before",
            &b"abcd\x1b02raP\r"[..],
            &b"abacd"[..],
            0,
        ),
        (
            "counted_put_after",
            &b"abcd\x1b02rap\r"[..],
            &b"aabcd"[..],
            0,
        ),
        (
            "raw_continuation_put_before",
            b"a\xc3\xa9b\x1b0f\xa9rAp\r",
            b"\x61\xc3\x41\xa9\x62",
            0,
        ),
        (
            "x_seeds_register_then_replace_put",
            b"abcde\x1b0x02rQp\r",
            b"QQcde",
            0,
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected,
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for vi word motions and operators over
/// combining-mark and joined graphemes away from the line-end snap case.
#[test]
fn bash_and_sushline_vi_word_motion_combining_mark_graphemes() {
    let rc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("w_after_accent", "e\u{301} f\x1b0wiX\r", "e\u{301} Xf", 0),
        (
            "w_count_after_accent",
            "abe\u{301} z\x1b0w2iX\r",
            "abe\u{301} Xz",
            0,
        ),
        ("change_accent", "abe\u{301}\x1b0cwZ\r", "Z", 0),
        (
            "yank_accent",
            "abe\u{301} z\x1b0ywp\r",
            "aabe\u{301} be\u{301} z",
            0,
        ),
        ("delete_final_accent", "e\u{301}\x1b0dw\r", "", 0),
        (
            "w_after_hangul_jamo",
            "e\u{1160} f\x1b0wiX\r",
            "e\u{1160} Xf",
            0,
        ),
        ("w_after_zwj", "a\u{200d}b f\x1b0wiX\r", "a\u{200d}b Xf", 0),
        ("w_end_zwj", "a\u{200d}b\x1b0wiX\r", "a\u{200d}Xb", 0),
        ("x_end_zwj", "a\u{200d}b\x1b0wx\r", "a\u{200d}", 0),
        ("w_leading_zwj", "\u{200d}ab\x1b0wiX\r", "\u{200d}aXb", 0),
        (
            "w_end_double_zwj",
            "a\u{200d}\u{200d}b\x1b0wiX\r",
            "a\u{200d}\u{200d}Xb",
            0,
        ),
        ("w_end_trailing_zwj", "a\u{200d}\x1b0wiX\r", "Xa\u{200d}", 0),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), rc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), rc);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

/// Paired GNU 5.3 / Readline 8.3 pin for vi words that start with a grapheme
/// mark or joiner. The leading cluster is one vi word; `w` moves past it and
/// `cw` changes it, without stalling or panicking at byte 0.
#[test]
fn bash_and_sushline_vi_words_starting_with_grapheme_marks() {
    let rc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("mark_w", "\u{301}abc\x1b0wiX\r", "\u{301}aXbc", 0),
        ("mark_cw", "\u{301}abc\x1b0cwZ\r", "Zbc", 0),
        ("zwj_w", "\u{200d}abc\x1b0wiX\r", "\u{200d}aXbc", 0),
        ("zwj_cw", "\u{200d}abc\x1b0cwZ\r", "Zbc", 0),
        ("jamo_w", "\u{1160}abc\x1b0wiX\r", "\u{1160}aXbc", 0),
        ("jamo_cw", "\u{1160}abc\x1b0cwZ\r", "Zbc", 0),
        ("mark_counted_w", "\u{301}abc\x1b02wiX\r", "\u{301}abXc", 0),
        ("mark_2cw_a_b_c", "\u{301}a b c\x1b02cwZ\r", "Z c", 0),
        ("mark_3cw_a_b_c_d", "\u{301}a b c d\x1b03cwZ\r", "Z d", 0),
        ("mark_4cw", "\u{301}a b c d e\x1b04cwZ\r", "Z e", 0),
        ("mark_2cw_a_bc", "\u{301}a bc\x1b02cwZ\r", "Z", 0),
        ("zwj_2cw", "\u{200d}a b c\x1b02cwZ\r", "Z c", 0),
        ("jamo_2cw", "\u{1160}a b c\x1b02cwZ\r", "Z c", 0),
        ("mark_2cw_abc_def", "\u{301}abc def\x1b02cwZ\r", "Z def", 0),
        ("mark_only_cw", "\u{301}\x1b0cwZ\r", "Z", 0),
        ("zwj_only_cw", "\u{200d}\x1b0cwZ\r", "Z", 0),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), rc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), rc);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

/// Paired Bash 5.3 / Readline 8.3 pin for UTF-8 vi replace over a base with a
/// combining mark. The write, cursor advance and undo record must cover the
/// whole grapheme; hex acceptance markers reject invalid or lossy bytes.
#[test]
fn bash_and_sushline_vi_replace_combining_grapheme_exact_bytes() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("printable", "e\u{301}xy\x1b0RXY\r", "XYy", 0),
        (
            "grouped_backspace",
            "e\u{301}xy\x1b0RXY\x01\x7f\x7f\r",
            "e\u{301}xy",
            0,
        ),
        ("single", "e\u{301}xy\x1b0RX\r", "Xxy", 0),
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
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for `~` over grapheme clusters.
///
/// A cased scalar maps its whole GNU character, dropping trailing marks or a
/// joiner. A final uncased character rings.
#[test]
fn bash_and_sushline_vi_change_case_over_graphemes() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let pinned_glibc = host_glibc_is_236();
    let cases = [
        ("accent", "e\u{301}xy\x1b0~\r", "Exy", 0),
        ("accent_at_end", "e\u{301}\x1b0~\r", "E", 0),
        ("accent_twice", "e\u{301}\x1b02~\r", "e", 0),
        ("zwj", "a\u{200d}by\x1b0~\r", "Aby", 0),
        ("two_marks", "a\u{301}\u{301}b\x1b0~\r", "Ab", 0),
        ("accent_then_insert", "e\u{301}xy\x1b0~iX\r", "EXxy", 0),
        ("jamo_leading", "\u{1160}axy\x1b0~\r", "\u{1160}axy", 0),
        ("mark_leading", "\u{301}a\x1b0~\r", "\u{301}a", 0),
        ("jamo_final", "\u{1160}\x1b0~\r", "\u{1160}", 1),
        ("multichar_mapping", "ßx\x1b0~iX\r", "ßXx", 0),
        ("dotted_capital_i", "İx\x1b0~iX\r", "iXx", 0),
        ("identity_lower_mark", "ª\u{301}x\x1b0~iX\r", "ªXx", 0),
        ("lambda_final", "\u{19b}\x1b0~\r", "\u{19b}", 0),
        ("lambda_mark", "\u{19b}x\x1b0~iX\r", "\u{19b}Xx", 0),
        ("gamma_final", "\u{264}\x1b0~\r", "\u{264}", 0),
        ("gamma_mark", "\u{264}x\x1b0~iX\r", "\u{264}Xx", 0),
        ("kra_final", "\u{138}\x1b0~\r", "\u{138}", 0),
        ("kra_mark", "\u{138}\u{301}x\x1b0~iX\r", "\u{138}Xx", 0),
        ("curly_z_final", "\u{255}\x1b0~\r", "\u{255}", 0),
        ("curly_z_mark", "\u{255}\u{301}x\x1b0~iX\r", "\u{255}Xx", 0),
        ("glibc_uncased_final", "\u{10fc}\x1b0~\r", "\u{10fc}", 1),
        (
            "glibc_uncased_mark",
            "\u{10fc}\u{301}x\x1b0~iX\r",
            "\u{10fc}\u{301}Xx",
            0,
        ),
        ("modifier_capital_final", "\u{a7f2}\x1b0~\r", "\u{a7f2}", 1),
        (
            "modifier_capital_mark",
            "\u{a7f2}\u{301}x\x1b0~iX\r",
            "\u{a7f2}\u{301}Xx",
            0,
        ),
        ("multichar_lower_mark", "ß\u{301}x\x1b0~iX\r", "ßXx", 0),
        ("ligature_mark", "ﬀ\u{301}x\x1b0~iX\r", "ﬀXx", 0),
        ("dotted_capital_i_mark", "İ\u{301}x\x1b0~iX\r", "iXx", 0),
        ("greek_ypogegrammeni", "ᾀx\x1b0~iX\r", "ᾈXx", 0),
        ("greek_ypogegrammeni_mark", "ᾀ\u{301}x\x1b0~iX\r", "ᾈXx", 0),
        ("esc_leading_mark", "\u{301}a\x1biX\r", "\u{301}Xa", 0),
        ("esc_leading_jamo", "\u{1160}a\x1biX\r", "\u{1160}Xa", 0),
        ("change_leading_mark", "\u{301}a\x1b~iX\r", "\u{301}XA", 0),
        ("change_leading_jamo", "\u{1160}a\x1b~iX\r", "\u{1160}XA", 0),
        (
            "two_marks_final_insert",
            "\u{301}\u{301}a\x1b0~iZ\r",
            "\u{301}\u{301}Za",
            0,
        ),
        (
            "two_marks_only_insert",
            "\u{301}\u{301}\x1b0~iZ\r",
            "Z\u{301}\u{301}",
            1,
        ),
        (
            "two_marks_only_repeat",
            "\u{301}\u{301}\x1b0~0~\r",
            "\u{301}\u{301}",
            2,
        ),
        (
            "two_marks_final_delete",
            "\u{301}\u{301}a\x1b0~x\r",
            "\u{301}\u{301}",
            0,
        ),
        (
            "two_zwj_final_insert",
            "\u{200d}\u{200d}a\x1b0~iZ\r",
            "\u{200d}\u{200d}Za",
            0,
        ),
        (
            "skip_short_leading_jamo",
            "\u{1160}a\x1b0~iX\r",
            "\u{1160}Xa",
            0,
        ),
    ];
    let mut unpinned = Vec::new();
    let mut pinned = Vec::new();
    for (context, keys, expected, bells) in cases {
        let case = BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        };
        if matches!(
            context,
            "glibc_uncased_final"
                | "glibc_uncased_mark"
                | "modifier_capital_final"
                | "modifier_capital_mark"
        ) {
            pinned.push(case);
        } else {
            unpinned.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, rc, &env, &unpinned);
    if pinned_glibc {
        assert_batched_editing_cases(cwd, rc, &env, &pinned);
    } else {
        for case in pinned {
            assert_sushline_bytewise_editing_bytes(
                case.context,
                &case.keys,
                case.expected,
                case.expected_bells.expect("pinned bell count"),
                rc,
                &env,
            );
        }
    }
}

/// Paired GNU 5.3 / Readline 8.3 pin for command-mode `r` and `x` over
/// grapheme clusters where GNU and Unicode agree.
#[test]
fn bash_and_sushline_vi_character_operators_over_graphemes() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("r_accent", "e\u{301}xy\x1b0rZ\r", "Zxy", 0),
        ("r_zwj", "a\u{200d}by\x1b0rZ\r", "Zby", 0),
        ("r_multi_mark", "a\u{301}\u{301}b\x1b0rZ\r", "Zb", 0),
        ("r_counted", "e\u{301}xy\x1b02rZ\r", "ZZy", 0),
        ("r_at_end", "e\u{301}\x1b0rZ\r", "Z", 0),
        ("r_zwj_at_end", "a\u{200d}\x1b0rZ\r", "Z", 0),
        ("x_accent", "e\u{301}xy\x1b0x\r", "xy", 0),
        ("x_zwj", "a\u{200d}by\x1b0x\r", "by", 0),
        ("x_multi_mark", "a\u{301}\u{301}b\x1b0x\r", "b", 0),
        ("x_at_end", "e\u{301}\x1b0x\r", "", 0),
        ("x_zwj_at_end", "a\u{200d}\x1b0x\r", "", 0),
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
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// GNU includes a whitespace grapheme with trailing marks or a joiner in the
/// changed range of `cw`, while a plain space stays in place. The exact-byte
/// rows cover both the word-start and final-cluster forms.
#[test]
fn bash_and_sushline_vi_cw_whitespace_graphemes() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("whitespace_mark", "e \u{301}abc\x1b0cwZ\r", "Zabc", 0),
        ("whitespace_mark_single", "e \u{301}a\x1b0cwZ\r", "Za", 0),
        (
            "whitespace_two_spaces_mark",
            "e  \u{301}abc\x1b0cwZ\r",
            "Zabc",
            0,
        ),
        (
            "whitespace_mark_longer",
            "abc \u{301}def\x1b0cwZ\r",
            "Zdef",
            0,
        ),
        ("whitespace_joiner", "e \u{200d}abc\x1b0cwZ\r", "Zabc", 0),
        ("whitespace_mark_final", "e \u{301}\x1b0cwZ\r", "Z", 0),
        ("plain_space_control", "e abc\x1b0cwZ\r", "Z abc", 0),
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
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// GNU groups trailing marks and a base-following joiner with the word when
/// vi `e` scans, and rings when a following space motion is blocked at the
/// final character. Exact bytes pin both the point and the bell.
#[test]
fn bash_and_sushline_vi_end_word_grapheme_boundaries() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("mark_insert", "e\u{301}xy\x1b0eiX\r", "e\u{301}xXy", 0),
        (
            "mark_space_rings",
            "e\u{301}xy\x1b0e iX\r",
            "e\u{301}xXy",
            1,
        ),
        (
            "joiner_insert",
            "a\u{200d}bcd\x1b0eiX\r",
            "a\u{200d}bcXd",
            0,
        ),
        (
            "joiner_space_rings",
            "a\u{200d}bcd\x1b0e iX\r",
            "a\u{200d}bcXd",
            1,
        ),
        (
            "mark_before_space",
            "e\u{301} x y\x1b0eiX\r",
            "e\u{301} Xx y",
            0,
        ),
        (
            "two_marks_insert",
            "e\u{301}\u{301}xy\x1b0eiX\r",
            "e\u{301}\u{301}xXy",
            0,
        ),
        ("jamo_control", "\u{1160}ab\x1b0eiX\r", "\u{1160}aXb", 0),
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
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Vi end motions and backward word must treat trailing marks and joiners as
/// part of their word. A second `e`/`E` at the final character stays there,
/// and `b` from `$` returns to the first grapheme of the word.
#[test]
fn bash_and_sushline_vi_grapheme_word_motion_repeats() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("counted_e_mark", "e\u{301}xy\x1b2EiX\r", "e\u{301}xXy", 0),
        ("counted_E_mark", "e\u{301}xy\x1b0WEiX\r", "e\u{301}xXy", 0),
        (
            "counted_E_joiner",
            "a\u{200d}bcd\x1b2EiX\r",
            "a\u{200d}bcXd",
            0,
        ),
        ("counted_E_jamo", "\u{1160}ab\x1b2EiX\r", "\u{1160}aXb", 0),
        (
            "counted_E_before_space",
            "e\u{301} x y\x1b2EiX\r",
            "e\u{301} x Xy",
            0,
        ),
        (
            "counted_E_punctuation",
            "e\u{301}--x\x1b2EiX\r",
            "e\u{301}--Xx",
            0,
        ),
        ("backward_mark", "e\u{301}xy\x1b$biX\r", "Xe\u{301}xy", 0),
        (
            "backward_joiner",
            "a\u{200d}bcd\x1b$biX\r",
            "Xa\u{200d}bcd",
            0,
        ),
        (
            "backward_two_marks",
            "e\u{301}x\u{301}y\x1b$biX\r",
            "Xe\u{301}x\u{301}y",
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
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// An inclusive vi operator following a multibyte character search covers the
/// whole target character, including a combining mark that shares a grapheme
/// with its base. Exact bytes prevent accepting a truncated UTF-8 tail.
#[test]
fn bash_and_sushline_vi_char_search_operator_matches_whole_multibyte() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("delete_precomposed", "a\u{e9}b\x1b0df\u{e9}\r", "b", 0),
        ("change_precomposed", "a\u{e9}b\x1b0cf\u{e9}Z\r", "Zb", 0),
        (
            "yank_precomposed",
            "a\u{e9}b\x1b0yf\u{e9}p\r",
            "aa\u{e9}\u{e9}b",
            0,
        ),
        ("delete_combining", "e\u{301}x-y\x1b0df\u{301}\r", "x-y", 0),
        (
            "change_combining",
            "e\u{301}x-y\x1b0cf\u{301}Z\r",
            "Zx-y",
            0,
        ),
        (
            "delete_mid_combining",
            "e\u{301}x e\u{301}y\x1b0df\u{301}\r",
            "x e\u{301}y",
            0,
        ),
        (
            "counted_delete_precomposed",
            "x\u{e9}a\u{e9}b\x1b02df\u{e9}\r",
            "b",
            0,
        ),
        (
            "delete_second_combining",
            "a\u{301}b\u{301}c\x1b0df\u{301}\r",
            "b\u{301}c",
            0,
        ),
        (
            "backward_delete_precomposed",
            "a\u{e9}b\x1b$F\u{e9}x\r",
            "ab",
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
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Vi `e` invoked on the final character must leave point on that character,
/// not one position past it, including when the final grapheme carries marks
/// or a joiner. A following space motion still rings at the line edge.
#[test]
fn bash_and_sushline_vi_end_word_final_character_point() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("ascii", "abc\x1b0$eiX\r", "abXc", 0),
        ("final_mark", "ab\u{301}\x1b0$eiX\r", "aXb\u{301}", 0),
        ("final_joiner", "ab\u{200d}\x1b0$eiX\r", "aXb\u{200d}", 0),
        ("final_punctuation", "one--\x1b0$eiX\r", "one-X-", 0),
        ("ascii_space_rings", "abc\x1b0$e iX\r", "abXc", 1),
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
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// GNU's vi word commands classify only ASCII letters, digits and underscore
/// as word characters in these UTF-8 lines; precomposed non-ASCII letters
/// start a punctuation run. Exact bytes pin motions, operators and a yank/put.
#[test]
fn bash_and_sushline_vi_words_use_ascii_word_char_class() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("accented_motion", "a\u{e9}bc\x1b0wiX\r", "aX\u{e9}bc", 0),
        ("accented_delete", "a\u{e9}bc\x1b0dw\r", "\u{e9}bc", 0),
        ("accented_change", "a\u{e9}bc\x1b0cwZ\r", "Z\u{e9}bc", 0),
        ("accented_yank_put", "a\u{e9}bc\x1b0ywp\r", "aa\u{e9}bc", 0),
        ("leading_accented", "\u{e9}abc\x1b0wiX\r", "\u{e9}Xabc", 0),
        ("latin_capital", "a\u{c4}bc\x1b0wiX\r", "aX\u{c4}bc", 0),
        ("greek", "a\u{3b1}bc\x1b0wiX\r", "aX\u{3b1}bc", 0),
        ("cjk", "a\u{4e16}bc\x1b0wiX\r", "aX\u{4e16}bc", 0),
        ("underscore_control", "a_bc\x1b0wiX\r", "a_bXc", 0),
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
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// GNU vi end-word stops on the base that follows a leading mark, Jamo or
/// joiner run, including when that cluster ends the line. Exact bytes pin
/// both the point and the pending operator range.
#[test]
fn bash_and_sushline_vi_end_word_leading_grapheme_clusters() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("jamo", "\u{1160}a\x1b0EiX\r", "\u{1160}Xa", 0),
        ("mark", "\u{301}a\x1b0EiX\r", "\u{301}Xa", 0),
        ("joiner", "\u{200d}a\x1b0EiX\r", "\u{200d}Xa", 0),
        ("jamo_count", "\u{1160}a\x1b02EiX\r", "\u{1160}Xa", 0),
        ("mark_count", "\u{301}a\x1b02EiX\r", "\u{301}Xa", 0),
        ("joiner_count", "\u{200d}a\x1b02EiX\r", "\u{200d}Xa", 0),
        (
            "double_mark",
            "\u{301}\u{301}a\x1b0EiX\r",
            "\u{301}\u{301}Xa",
            0,
        ),
        ("mark_only", "\u{301}\x1b0EiX\r", "X\u{301}", 0),
        ("change", "\u{301}a\x1b0cEZ\r", "Z", 0),
        ("mark_space_e", "\u{301} \x1b0eiX\r", "\u{301}X ", 0),
        ("mark_space_E", "\u{301} \x1b0EiX\r", "\u{301}X ", 0),
        ("jamo_space_e", "\u{1160} \x1b0eiX\r", "\u{1160}X ", 0),
        ("joiner_space_E", "\u{200d} \x1b0EiX\r", "\u{200d}X ", 0),
        (
            "trailing_mark_e",
            "\u{301}a\u{301}\x1b0eiX\r",
            "\u{301}Xa\u{301}",
            0,
        ),
        (
            "trailing_mark_E",
            "\u{301}a\u{301}\x1b0EiX\r",
            "\u{301}Xa\u{301}",
            0,
        ),
        (
            "trailing_joiner_E",
            "\u{301}a\u{200d}\x1b0EiX\r",
            "\u{301}Xa\u{200d}",
            0,
        ),
        (
            "jamo_trailing_mark_E",
            "\u{1160}a\u{301}\x1b0EiX\r",
            "\u{1160}Xa\u{301}",
            0,
        ),
        (
            "double_trailing_mark_E",
            "\u{301}a\u{301}\u{301}\x1b0EiX\r",
            "\u{301}Xa\u{301}\u{301}",
            0,
        ),
        ("trailing_mark_change", "\u{301}a\u{301}\x1b0cEZ\r", "Z", 0),
        ("trailing_mark_delete", "\u{301}a\u{301}\x1b0dE\r", "", 0),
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
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// A remembered multibyte search target must only widen an operator whose
/// motion is that search (including its repeat), not a later ordinary motion.
#[test]
fn bash_and_sushline_vi_char_search_scopes_operator_adjustment() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        (
            "delete_after_search",
            "a\u{e9}bc d\x1b0f\u{e9}de\r",
            "a d",
            0,
        ),
        ("to_end_after_search", "a\u{e9}bc d\x1b0f\u{e9}d$\r", "a", 0),
        (
            "plain_end_after_search",
            "a\u{e9}bc d\x1b0f\u{e9}e\r",
            "a\u{e9}bc d",
            0,
        ),
        ("ascii_control", "abc d\x1b0fbde\r", "a d", 0),
        ("till_search", "\u{e9}a\u{e9}a\x1b0dt\u{e9}\r", "\u{e9}a", 0),
        ("repeat_delete", "a\u{e9}\u{e9}bc\x1b0f\u{e9}d;\r", "abc", 0),
        (
            "repeat_yank_put",
            "a\u{e9}\u{e9}bc\x1b0f\u{e9}y;p\r",
            "a\u{e9}\u{e9}\u{e9}\u{e9}bc",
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
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Emacs word commands keep GNU's Unicode word class in C.UTF-8, even though
/// vi word commands use the ASCII class. Exact bytes pin both directions,
/// kill and case conversion.
#[test]
fn bash_and_sushline_emacs_words_keep_unicode_classes() {
    let rc = "set output-meta on\nset convert-meta off\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("forward", "a\u{e9}b\x01\x1bfX\r", "a\u{e9}bX"),
        ("backward", "xx\u{e9}yy\x1bbX\r", "Xxx\u{e9}yy"),
        ("kill", "a\u{e9}b cd\x01\x1bd\r", " cd"),
        ("upcase", "a\u{e9}b cd\x01\x1bu\r", "A\u{c9}B cd"),
        ("downcase", "A\u{c9}B cd\x01\x1bl\r", "a\u{e9}b cd"),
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
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// In `LC_ALL=C` GNU's emacs word commands classify raw non-ASCII bytes as
/// punctuation, so a word stops at the first byte of a multibyte character.
/// The three cases mirror the C.UTF-8 control fixture above with exact bytes.
#[test]
fn bash_and_sushline_emacs_words_use_ascii_word_classes_in_c_locale() {
    let rc = "set output-meta on\nset convert-meta off\n";
    let env = [("LC_ALL", "C")];
    let cases = [
        (
            "forward",
            "a\u{e9}bc d\u{e9}fg\x01\x1bfX\r",
            "aX\u{e9}bc d\u{e9}fg",
        ),
        (
            "kill",
            "a\u{e9}bc d\u{e9}fg\x01\x1bd\r",
            "\u{e9}bc d\u{e9}fg",
        ),
        ("upcase", "a\u{e9}bc\x01\x1bu\r", "A\u{e9}bc"),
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
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Unlike GNU, character steps neither absorb the base after a leading mark
/// nor split a rendered cluster at an inclusive operator endpoint.
#[test]
fn sushline_vi_character_operations_follow_rendered_graphemes() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    for (desc, keys, expected, bells) in [
        ("delete_leading_mark", "\u{301}ab\x1b0x\r", "ab", 0),
        ("replace_leading_joiner", "\u{200d}ab\x1b0rZ\r", "Zab", 0),
        ("skip_leading_mark", "\u{301}ab\x1b0~iX\r", "\u{301}Xab", 0),
        ("final_jamo", "ab\u{1160}\x1b0$eiX\r", "abX\u{1160}", 0),
        ("yank_put", "\u{200d}a\x1b0yEp\r", "\u{200d}\u{200d}aa", 0),
        ("delete_mark_tail", "ab\u{301}\x1b0de\r", "", 0),
        ("delete_joiner_tail", "ab\u{200d}\x1b0de\r", "", 0),
        ("search_mark_tail", "ab\u{301}cd\x1b0dfb\r", "cd", 0),
    ] {
        assert_sushline_bytewise_editing_bytes(
            desc,
            keys.as_bytes(),
            expected.as_bytes(),
            bells,
            rc,
            &env,
        );
    }
}

#[test]
fn bash_and_sushline_bytewise_end_word_all_operators() {
    let rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e9 = b"\xc3\xa9";
    let a_e9_b = [b"a".as_slice(), e9, b"b"].concat();
    let e9_ab = [e9.as_slice(), b"ab"].concat();
    let cases = [
        (
            "plain_e_insert",
            a_e9_b.as_slice(),
            b"\x1b0eiX\r".as_slice(),
            [b"a\xc3".as_slice(), b"X", b"\xa9b"].concat(),
        ),
        (
            "plain_e_delete",
            a_e9_b.as_slice(),
            b"\x1b0de\r".as_slice(),
            b"b".to_vec(),
        ),
        (
            "plain_e_yank",
            a_e9_b.as_slice(),
            b"\x1b0yeP\r".as_slice(),
            [b"a".as_slice(), e9, b"a", e9, b"b"].concat(),
        ),
        (
            "leading_e_insert",
            e9_ab.as_slice(),
            b"\x1b0eiX\r".as_slice(),
            [b"\xc3".as_slice(), b"X", b"\xa9ab"].concat(),
        ),
        (
            "leading_e_delete",
            e9_ab.as_slice(),
            b"\x1b0de\r".as_slice(),
            b"ab".to_vec(),
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, line, keys_tail, expected)| {
            let mut keys = line.to_vec();
            keys.extend_from_slice(keys_tail);
            BatchedEditingCase {
                context,
                keys,
                expected: expected.as_slice(),
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

#[test]
fn bash_and_sushline_vi_yank_line_keeps_point_for_put() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let e9 = b"\xc3\xa9";
    let line = [b"a".as_slice(), e9, b"b"].concat();
    let oversized = b"abc".repeat(21);
    let multibyte_expected = [b"a".as_slice(), e9, b"ba", e9, b"b"].concat();
    let cases = [
        (
            "put_after_yank",
            b"abc".as_slice(),
            b"\x1byyp\r".as_slice(),
            b"abcabc".as_slice(),
        ),
        (
            "counted_put_after_yank",
            b"abc".as_slice(),
            b"\x1byy3p\r".as_slice(),
            b"abcabcabcabc".as_slice(),
        ),
        (
            "oversized_put_after_yank",
            b"abc".as_slice(),
            b"\x1byy20p\r".as_slice(),
            oversized.as_slice(),
        ),
        (
            "explicit_beginning_put",
            b"abcdef".as_slice(),
            b"\x1b0yy3p\r".as_slice(),
            b"aabcdefabcdefabcdefbcdef".as_slice(),
        ),
        (
            "multibyte_put_after_yank",
            line.as_slice(),
            b"\x1byyp\r".as_slice(),
            multibyte_expected.as_slice(),
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, initial, tail, expected)| {
            let mut keys = initial.to_vec();
            keys.extend_from_slice(tail);
            BatchedEditingCase {
                context,
                keys,
                expected,
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

#[test]
fn bash_and_sushline_vi_inclusive_operator_consumes_multibyte_endpoint() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let e9 = "\u{e9}".as_bytes();
    let shi = "\u{4e16}".as_bytes();
    let mark = "\u{301}".as_bytes();
    let mut dash_e9 = b"--".to_vec();
    dash_e9.extend_from_slice(e9);
    let mut dash_shi = b"--".to_vec();
    dash_shi.extend_from_slice(shi);
    let mut marked = b"ab".to_vec();
    marked.extend_from_slice(mark);
    let mut leading = mark.to_vec();
    leading.extend_from_slice(b"a");
    leading.extend_from_slice(mark);
    let yank_expected = [b"---".as_slice(), e9, b"-", e9].concat();
    let cases = [
        (
            "delete_e9",
            dash_e9.as_slice(),
            b"\x1b0de\r".as_slice(),
            b"".as_slice(),
        ),
        (
            "change_e9",
            dash_e9.as_slice(),
            b"\x1b0ceZ\r".as_slice(),
            b"Z".as_slice(),
        ),
        (
            "yank_e9",
            dash_e9.as_slice(),
            b"\x1b0yep\r".as_slice(),
            yank_expected.as_slice(),
        ),
        (
            "delete_shi",
            dash_shi.as_slice(),
            b"\x1b0de\r".as_slice(),
            b"".as_slice(),
        ),
        (
            "leading_cluster_dE",
            leading.as_slice(),
            b"\x1b0dE\r".as_slice(),
            b"".as_slice(),
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, initial, tail, expected)| {
            let mut keys = initial.to_vec();
            keys.extend_from_slice(tail);
            BatchedEditingCase {
                context,
                keys,
                expected,
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, rc, &env, &batched);

    // GNU leaves the combining mark behind, splitting the rendered grapheme.
    let mut keys = marked.clone();
    keys.extend_from_slice(b"\x1b0de\r");
    assert_sushline_bytewise_editing_bytes("whole_grapheme_endpoint", &keys, b"", 0, rc, &env);

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let byte_env = [("LC_ALL", "C.UTF-8")];
    let mut keys = dash_e9.clone();
    keys.extend_from_slice(b"\x1b0de\r");
    let byte_batched = [BatchedEditingCase {
        context: "bytewise_e9_endpoint",
        keys,
        expected: b"",
        expected_bells: Some(0),
    }];
    assert_batched_editing_cases(cwd, byte_rc, &byte_env, &byte_batched);
}

#[test]
fn bash_and_sushline_vi_identical_replace_keeps_undo_point() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        (
            "same_byte_replace_undo",
            b"xxbc\x1b0rxu\r".as_slice(),
            b"xxbc".as_slice(),
        ),
        (
            "same_byte_replace_undo_point",
            b"xxbc\x1b0rxuiX\r".as_slice(),
            b"xXxbc".as_slice(),
        ),
        (
            "dot_replace_undo",
            b"abcdef\x1b0rx.u\r".as_slice(),
            b"xbcdef".as_slice(),
        ),
        (
            "dot_replace_two_undos",
            b"abcdef\x1b0rx.uu\r".as_slice(),
            b"abcdef".as_slice(),
        ),
        (
            "dot_replace_two_undos_point",
            b"abcdef\x1b0rx.uuiX\r".as_slice(),
            b"aXbcdef".as_slice(),
        ),
        (
            "dot_replace_undo_then_dot",
            b"abcdef\x1b0rx..u.\r".as_slice(),
            b"xxcdef".as_slice(),
        ),
    ];
    let cwd = std::path::Path::new("/");
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected,
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(cwd, rc, &env, &batched);

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let byte_env = [("LC_ALL", "C")];
    let byte_cases = [
        (
            "byte_same_replace_undo",
            b"xxbc\x1b0rxu\r".as_slice(),
            b"xxbc".as_slice(),
        ),
        (
            "byte_dot_replace_undo",
            b"abcdef\x1b0rx.u\r".as_slice(),
            b"xbcdef".as_slice(),
        ),
    ];
    let byte_batched = byte_cases
        .into_iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected,
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(cwd, byte_rc, &byte_env, &byte_batched);
}

#[test]
fn bash_readline_and_sushline_vi_search_keeps_escape_in_query() {
    let rc = "set editing-mode vi\n";
    let history = ["a\u{1b}b"];
    let keys = b"\x1b/a\x1bb\r\r";
    let bash = run_bash_readline_with_inputrc_file_and_history(keys, rc, &history);
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, rc, &history);

    assert_bash_sushline_line_and_bells(
        stringify!(bash_readline_and_sushline_vi_search_keeps_escape_in_query),
        "a\u{1b}b",
        0,
        &bash,
        &sushline,
    );
}

#[test]
fn bash_readline_and_sushline_vi_search_abort_bells() {
    let rc = "set editing-mode vi\n";
    let history = ["abc", "a\u{e9}", "zero"];
    for keys in [
        b"\x1b/a\x1b\r\r".as_slice(),
        b"\x1b/a\x07\r\r".as_slice(),
        b"\x1b/\x07\xc3\xa9\r\r".as_slice(),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, rc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, rc, &history);

        assert_eq!(
            accepted_line(&bash),
            Some(String::new()),
            "keys={keys:?}\n{bash}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bell_count(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bytewise_counted_vi_replace_undo_restores_first_character_point() {
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        (b"xxxx\x1b03rxuiX\r".as_slice(), b"xXxxx".as_slice()),
        (b"xxxx\x1b02rxuiX\r".as_slice(), b"xXxxx".as_slice()),
        (b"xxxx\x1b04rxuiX\r".as_slice(), b"xXxxx".as_slice()),
        (b"yxxx\x1b0l3rxuiX\r".as_slice(), b"yxXxx".as_slice()),
        (b"abcde\x1b03rXuiX\r".as_slice(), b"aXbcde".as_slice()),
        ("ééé\x1b02réuiX\r".as_bytes(), "éXéé".as_bytes()),
    ];
    let contexts = (0..cases.len())
        .map(|index| format!("counted vi replace undo point {index}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases.iter())
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context: context.as_str(),
            keys: (*keys).to_vec(),
            expected,
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        "set editing-mode vi\n",
        &env,
        &batched,
    );
}

#[test]
fn vi_search_query_control_bytes_are_printable_not_raw_escapes() {
    let rc = "set editing-mode vi\n";
    for (history, keys, query, raw) in [
        (
            vec!["abc"],
            b"\x1b/a\x1b[2J\r\r".as_slice(),
            "/a^[[2J",
            "a\u{1b}[2J",
        ),
        (
            vec!["a\u{1b}b"],
            b"\x1b/a\x1bb\r\r".as_slice(),
            "/a^[b",
            "a\u{1b}b",
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, rc, &history);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, rc, &history);

        assert!(bash.contains(query), "keys={keys:?}\nbash={bash}");
        assert!(
            sushline.contains(query),
            "keys={keys:?}\nsushline={sushline}"
        );
        let transcript = sushline
            .split("SUSHLINE_ACCEPTED:")
            .next()
            .unwrap_or(&sushline);
        assert!(
            !transcript.contains(raw),
            "raw query escape in sushline: keys={keys:?}\n{sushline}"
        );
        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
        assert_eq!(
            bell_count(&sushline),
            bell_count(&bash),
            "keys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn vi_search_query_caret_width_advances_the_sushline_cursor() {
    let rc = "set editing-mode vi\n";
    let history = ["a\u{1b}b"];
    let keys = b"\x1b/a\x1bb\r\r";
    let sushline = run_sushline_harness_with_inputrc_and_history(keys, rc, &history);

    assert!(
        sushline.contains("/a^[b\u{1b}[K\u{1b}[6G"),
        "caret notation must count as two cells: {sushline}"
    );
}
