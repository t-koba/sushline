use super::*;

/// Paired GNU 5.3 / Readline 8.3 pin for the Emacs word class.
///
/// GNU treats letters, decimal digits and letter-numbers as word characters,
/// but leaves underscores and other numeric symbols outside a word. The
/// accented-letter row is the control showing the Unicode word class still
/// applies.
#[test]
fn bash_and_sushline_emacs_word_class_excludes_underscores_and_number_symbols() {
    let rc = concat!(
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n"
    );
    let utf8 = [("LC_ALL", "C.UTF-8")];
    let utf8_cases: [(&str, &[u8]); 6] = [
        ("a\u{e9}b", b"a\xc3\xa9bX"),
        ("a\u{e9}b_cd", b"a\xc3\xa9bX_cd"),
        ("a_b", b"aX_b"),
        ("a\u{b2}b", b"aX\xc2\xb2b"),
        ("a\u{bc}b", b"aX\xc2\xbcb"),
        ("a\u{660}b", b"a\xd9\xa0bX"),
    ];
    let mut utf8_batched = utf8_cases
        .iter()
        .map(|(line, expected)| {
            let keys = format!("{line}\x01\x1bfX\r");
            BatchedEditingCase {
                context: line,
                keys: keys.into_bytes(),
                expected,
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    // The same word class must govern edits, not just motion: from line
    // start M-d deletes `aé b` and stops at the underscore.
    let keys = "a\u{e9}b_cd\x01\x1bdX\r";
    utf8_batched.push(BatchedEditingCase {
        context: "M-d at the accented word boundary",
        keys: keys.as_bytes().to_vec(),
        expected: b"X_cd",
        expected_bells: Some(0),
    });
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, rc, &utf8, &utf8_batched);

    let c_locale = [("LC_ALL", "C")];
    let c_cases = [("a_b", b"aX_b".as_slice()), ("a1b", b"a1bX")];
    let c_batched = c_cases
        .iter()
        .map(|(line, expected)| {
            let keys = format!("{line}\x01\x1bfX\r");
            BatchedEditingCase {
                context: line,
                keys: keys.into_bytes(),
                expected,
                expected_bells: Some(0),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(cwd, rc, &c_locale, &c_batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented uppercase `E`.
///
/// With `byte-oriented on`, `E` consumes raw non-whitespace bytes, so a final
/// multibyte scalar can be removed or traversed bytewise, unlike the UTF-8
/// grapheme path.
#[test]
fn bash_and_sushline_byte_oriented_end_bigword_is_bytewise() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C.UTF-8")];
    let cases: [(&str, &[u8], usize); 5] = [
        ("0dE", b"", 0),
        ("0cEZ", b"Z", 0),
        ("0yEP", b"a\xc3\xa9a\xc3\xa9", 0),
        ("0EiX", b"a\xc3X\xa9", 0),
        ("02EiX", b"a\xc3X\xa9", 0),
    ];
    let batched = cases
        .iter()
        .map(|(motion, expected, bells)| {
            let keys = format!("a\u{e9}\x1b{motion}\r");
            BatchedEditingCase {
                context: motion,
                keys: keys.into_bytes(),
                expected,
                expected_bells: Some(*bells),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented uppercase `B`.
///
/// In byte mode `B` treats raw non-whitespace bytes as one bigword, including
/// continuation bytes, and lands at the start of the line. The prefix cases
/// set the point on the last byte, a continuation byte and a lead byte; the
/// `0` prefix starts at the beginning so `B` fails with a bell.
#[test]
fn bash_and_sushline_byte_oriented_backward_bigword_is_bytewise() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C.UTF-8")];
    let expected: &[u8] = b"Xa\xc3\xa9a\xc3\xa9";
    let cases = [
        ("", "BiX", 0),
        ("h", "BiX", 0),
        ("hh", "BiX", 0),
        ("", "2BiX", 0),
        ("0", "BiX", 1),
    ];
    let contexts = cases
        .iter()
        .map(|(prefix, motion, _)| format!("{prefix}+{motion}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases.iter())
        .map(|(context, (prefix, motion, bells))| {
            let keys = format!("a\u{e9}a\u{e9}\x1b{prefix}{motion}\r");
            BatchedEditingCase {
                context: context.as_str(),
                keys: keys.into_bytes(),
                expected,
                expected_bells: Some(*bells),
            }
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented vi word-motion points.
///
/// Leaving insert mode steps one raw byte, so a typed multibyte character
/// leaves point on its last byte. The fixture covers the resulting insert
/// points, failed-word bells and repeated/counted word forms.
#[test]
fn bash_and_sushline_byte_oriented_vi_word_motion_points() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C")];
    let cases: [(&str, &str, &[u8], usize); 22] = [
        ("aé", "i", b"a\xc3X\xa9", 0),
        ("aé", "wi", b"a\xc3X\xa9", 1),
        ("aé", "Wi", b"a\xc3X\xa9", 1),
        ("aé", "0wi", b"aX\xc3\xa9", 0),
        ("aé", "0Wi", b"a\xc3X\xa9", 0),
        ("aé", "0wwi", b"a\xc3X\xa9", 0),
        ("aé", "02wi", b"a\xc3X\xa9", 0),
        ("aé", "0WWi", b"a\xc3X\xa9", 1),
        ("aé b", "wi", b"a\xc3\xa9 Xb", 1),
        ("aé b", "0wi", b"aX\xc3\xa9 b", 0),
        ("aé b", "0wwi", b"a\xc3\xa9 Xb", 0),
        ("aé b", "0Wi", b"a\xc3\xa9 Xb", 0),
        ("aé b", "02wi", b"a\xc3\xa9 Xb", 0),
        ("éa", "0wi", b"\xc3\xa9Xa", 0),
        ("éa", "wi", b"\xc3\xa9Xa", 1),
        ("éa b", "0wi", b"\xc3\xa9Xa b", 0),
        ("éa b", "0wwi", b"\xc3\xa9a Xb", 0),
        ("abc", "i", b"abXc", 0),
        ("abc", "wi", b"abXc", 1),
        ("abc", "0wwi", b"abXc", 1),
        ("abc def", "0wwi", b"abc deXf", 0),
        ("a! b", "0wi", b"aX! b", 0),
    ];
    let keys = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line}\x1b{motion}X\r"))
        .collect::<Vec<_>>();
    let contexts = keys
        .iter()
        .map(|keys| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(keys)
        .zip(cases.iter())
        .map(
            |((context, keys), (_, _, expected, bells))| BatchedEditingCase {
                context: context.as_str(),
                keys: keys.into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented backward word points.
///
/// In `LC_ALL=C` with `byte-oriented on`, `b`/`B` step one raw byte before
/// scanning and snap to a byte-sequence lead. High bytes are punctuation for
/// `b` and non-whitespace for `B`. Pending delete ranges and pure-ASCII
/// counted bells are measured elsewhere; this fixture pins insert points and
/// bells for the backward motions themselves.
#[test]
fn bash_and_sushline_byte_oriented_backward_word_points() {
    let rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let cases: [(&str, &str, &[u8], usize); 31] = [
        ("aé b", "b", b"Xa\xc3\xa9 b", 0),
        ("aé b", "B", b"Xa\xc3\xa9 b", 0),
        ("aé b", "bb", b"Xa\xc3\xa9 b", 1),
        ("aé b", "2b", b"Xa\xc3\xa9 b", 0),
        ("aé b", "$b", b"Xa\xc3\xa9 b", 0),
        ("aé b", "0b", b"Xa\xc3\xa9 b", 1),
        ("aé b", "3b", b"Xa\xc3\xa9 b", 0),
        ("aé b", "02b", b"Xa\xc3\xa9 b", 1),
        ("aé b", "0B", b"Xa\xc3\xa9 b", 1),
        ("éa b", "b", b"\xc3\xa9Xa b", 0),
        ("éa b", "B", b"X\xc3\xa9a b", 0),
        ("éa b", "bb", b"X\xc3\xa9a b", 0),
        ("éa b", "2b", b"X\xc3\xa9a b", 0),
        ("éa b", "$b", b"\xc3\xa9Xa b", 0),
        ("éa b", "0b", b"X\xc3\xa9a b", 1),
        ("éa b", "3b", b"X\xc3\xa9a b", 0),
        ("éa b", "02b", b"X\xc3\xa9a b", 1),
        ("ab é", "b", b"ab X\xc3\xa9", 0),
        ("ab é", "B", b"ab X\xc3\xa9", 0),
        ("ab é", "bb", b"Xab \xc3\xa9", 0),
        ("ab é", "$b", b"ab X\xc3\xa9", 0),
        ("ab é", "0b", b"Xab \xc3\xa9", 1),
        ("ab é", "3b", b"Xab \xc3\xa9", 0),
        ("ab é", "0B", b"Xab \xc3\xa9", 1),
        ("é", "b", b"X\xc3\xa9", 0),
        ("é", "B", b"X\xc3\xa9", 0),
        ("é a", "$b", b"X\xc3\xa9 a", 0),
        ("é a", "$B", b"X\xc3\xa9 a", 0),
        ("abc def", "$b", b"abc Xdef", 0),
        ("abc def", "$bb", b"Xabc def", 0),
        ("a! b", "$b", b"Xa! b", 0),
    ];
    let contexts = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let batched = cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}iX\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented backward operator ranges.
///
/// The backward motion point and the delete/yank range agree for these forms;
/// a following insert or put exposes the point left by the operator. Yanking
/// with `y` and putting with `p` has a separate point difference on both
/// byte-oriented and UTF-8 lines, so it is not part of this fixture.
#[test]
fn bash_and_sushline_byte_oriented_backward_operator_ranges() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C")];
    let cases: [(&str, &str, &[u8], usize); 16] = [
        ("abc def", "$db", b"abc f", 0),
        ("abc def", "$dBiX", b"abc Xf", 0),
        ("abc def", "$dbiX", b"abc Xf", 0),
        ("abc def", "$dbp", b"abc fde", 0),
        ("aé b", "db", b"b", 0),
        ("aé b", "dBiX", b"Xb", 0),
        ("aé b", "dbiX", b"Xb", 0),
        ("aé b", "dbp", b"ba\xc3\xa9 ", 0),
        ("éa b", "db", b"\xc3\xa9b", 0),
        ("éa b", "dBiX", b"Xb", 0),
        ("éa b", "dbiX", b"\xc3\xa9Xb", 0),
        ("éa b", "dbp", b"\xc3\xa9ba ", 0),
        ("ab é", "db", b"ab \xa9", 0),
        ("ab é", "dBiX", b"ab X\xa9", 0),
        ("ab é", "dbiX", b"ab X\xa9", 0),
        ("ab é", "dbp", b"ab \xa9\xc3", 0),
    ];
    let keys = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line}\x1b{motion}\r"))
        .collect::<Vec<_>>();
    let contexts = keys
        .iter()
        .map(|keys| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(keys)
        .zip(cases.iter())
        .map(
            |((context, keys), (_, _, expected, bells))| BatchedEditingCase {
                context: context.as_str(),
                keys: keys.into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented vi `x` and `X`.
///
/// In `LC_ALL=C` with `byte-oriented on`, each delete removes one raw byte
/// and leaves point on that byte. A delete at end of line backs off one raw
/// byte; `X` rings only when it removed nothing, while charwise mode rings
/// when a count cannot be satisfied. Following `p` has a separate yank-point
/// difference and is not part of this fixture.
#[test]
fn bash_and_sushline_byte_oriented_vi_delete_char() {
    let cases: [(&str, &str, &[u8], usize); 30] = [
        ("éa", "X", b"\xc3Za", 0),
        ("éa", "x", b"\xc3Z\xa9", 0),
        ("éa", "0X", b"Z\xc3\xa9a", 1),
        ("éa", "0x", b"Z\xa9a", 0),
        ("aé", "X", b"aZ\xa9", 0),
        ("aé", "x", b"aZ\xc3", 0),
        ("aé", "0X", b"Za\xc3\xa9", 1),
        ("aé", "0x", b"Z\xc3\xa9", 0),
        ("é", "X", b"Z\xa9", 0),
        ("é", "x", b"Z\xc3", 0),
        ("é", "0X", b"Z\xc3\xa9", 1),
        ("é", "0x", b"Z\xa9", 0),
        ("aé b", "0X", b"Za\xc3\xa9 b", 1),
        ("aé b", "0x", b"Z\xc3\xa9 b", 0),
        ("aé b", "0XX", b"Za\xc3\xa9 b", 2),
        ("aé b", "0xx", b"Z\xa9 b", 0),
        ("abc", "X", b"aZc", 0),
        ("abc", "x", b"aZb", 0),
        ("abc", "0X", b"Zabc", 1),
        ("abc", "0x", b"Zbc", 0),
        ("日本", "X", b"\xe6\x97\xa5\xe6Z\xac", 0),
        ("日本", "x", b"\xe6\x97\xa5\xe6Z\x9c", 0),
        ("日本", "0X", b"Z\xe6\x97\xa5\xe6\x9c\xac", 1),
        ("日本", "0x", b"Z\x97\xa5\xe6\x9c\xac", 0),
        ("abc", "3X", b"Zc", 0),
        ("a", "2X", b"Za", 1),
        ("", "X", b"Z", 1),
        ("abc", "3x", b"aZb", 0),
        ("éa b", "4X", b"Zb", 0),
        ("éa b", "4x", b"\xc3\xa9aZ ", 0),
    ];
    let contexts = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let batched = cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}iZ\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        BYTE_ORIENTED_VI_INPUTRC,
        &[("LC_ALL", "C")],
        &batched,
    );
}

/// Paired GNU 5.3 / Readline 8.3 pin for repeated byte-oriented `b` bells.
///
/// In `LC_ALL=C` with `byte-oriented on`, a failed first step rings, but later
/// counted or repeated steps that run out of line stay silent. The fixture
/// pins those bells with the insert point left by the successful steps, and
/// includes punctuation-run and single-character-word controls.
#[test]
fn bash_and_sushline_byte_oriented_repeated_backward_bells() {
    let cases: [(&str, &str, &[u8], usize); 13] = [
        ("abc def ghi", "$b", b"abc def Xghi", 0),
        ("abc def ghi", "$bb", b"abc Xdef ghi", 0),
        ("abc def ghi", "$bbb", b"Xabc def ghi", 0),
        ("abc def ghi", "4b", b"Xabc def ghi", 0),
        ("a! b c", "$b", b"a! Xb c", 0),
        ("a! b c", "$bbb", b"Xa! b c", 1),
        ("abc def", "$bbb", b"Xabc def", 1),
        ("a b", "$bb", b"Xa b", 1),
        ("a b", "$bbb", b"Xa b", 2),
        ("one", "$b", b"Xone", 0),
        ("one", "$bb", b"Xone", 1),
        ("one", "2b", b"Xone", 0),
        ("a! b", "$bb", b"Xa! b", 1),
    ];
    let contexts = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let batched = cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}iX\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        BYTE_ORIENTED_VI_INPUTRC,
        &[("LC_ALL", "C")],
        &batched,
    );
}

/// Paired GNU 5.3 / Readline 8.3 pin for the point left by vi yank.
///
/// GNU keeps point where the operator was armed: a forward yank leaves it
/// at the yank start, while a backward yank leaves it at the original
/// cursor. A following insert or put exposes that point. Delete and change
/// ranges are not affected by this point rule.
#[test]
fn bash_and_sushline_vi_backward_yank_point() {
    let rc = "set editing-mode vi\n";
    let cases = [
        ("abc def", "$ybiX", "abc deXf", 0),
        ("abc def", "$yBiX", "abc deXf", 0),
        ("abc def", "$ywiX", "abc deXf", 0),
        ("abc def", "$ybP", "abc dedef", 0),
        ("abc def", "$ybp", "abc defde", 0),
        ("abc def ghi", "$ybiX", "abc def ghXi", 0),
        ("abc def ghi", "$ybbiX", "abc def Xghi", 0),
        ("abc def ghi", "$2ybiX", "abc def ghXi", 0),
        ("abc def ghi", "$yBwiX", "abc def ghXi", 1),
        ("abc def ghi", "0ywiX", "Xabc def ghi", 0),
        ("abc def ghi", "0ywbp", "aabc bc def ghi", 1),
        ("abc def ghi", "$ybp", "abc def ghigh", 0),
        ("abc def ghi", "$ybP", "abc def ghghi", 0),
        ("a! b c", "$ybiX", "a! b Xc", 0),
        ("a! b c", "$ybbiX", "a! Xb c", 0),
        ("a! b c", "$ybp", "a! b cb ", 0),
        ("one", "$ybiX", "onXe", 0),
        ("one", "0ybiX", "Xone", 1),
        ("aé b", "ybiX", "aé Xb", 0),
        ("aé b", "ywiX", "aé Xb", 0),
        ("aé b", "ybp", "aé baé ", 0),
        ("aé b", "ybP", "aé aé b", 0),
        ("aé b c", "$ybiX", "aé b Xc", 0),
        ("aé b c", "$ybp", "aé b cb ", 0),
    ];
    let keys = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line}\x1b{motion}\r"))
        .collect::<Vec<_>>();
    let contexts = keys
        .iter()
        .map(|keys| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let mut ascii = Vec::new();
    let mut utf8 = Vec::new();
    for ((context, keys), (_, _, expected, bells)) in contexts.iter().zip(keys).zip(cases.iter()) {
        let is_ascii = keys.is_ascii();
        let case = BatchedEditingCase {
            context: context.as_str(),
            keys: keys.into_bytes(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        };
        if is_ascii {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, rc, &[], &ascii);
    assert_batched_editing_cases(cwd, rc, &[("LC_ALL", "C.UTF-8")], &utf8);

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let byte_cases: [(&str, &str, &[u8], usize); 7] = [
        ("aé b", "ybiX", b"a\xc3\xa9 Xb", 0),
        ("aé b", "ybp", b"a\xc3\xa9 ba\xc3\xa9 ", 0),
        ("éa b", "ybiX", b"\xc3\xa9a Xb", 0),
        ("éa b", "ybp", b"\xc3\xa9a ba ", 0),
        ("ab é", "ybiX", b"ab \xc3X\xa9", 0),
        ("ab é", "ybp", b"ab \xc3\xa9\xc3", 0),
        ("abc def", "$ybp", b"abc defde", 0),
    ];
    let contexts = byte_cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let batched = byte_cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for vi put after `x` and `X`.
///
/// Both deletes fill the unnamed register: `X` kills the character before
/// point and `x` the character at point, so a following `p` restores it
/// before the inserted marker. In byte-oriented mode the put leaves point
/// on the last raw byte, even when that byte is a UTF-8 continuation byte.
#[test]
fn bash_and_sushline_vi_put_after_delete() {
    let rc = "set editing-mode vi\n";
    let cases = [
        ("abc", "xp", "abZc", 0),
        ("abc", "Xp", "acZb", 0),
        ("abc", "xP", "aZcb", 0),
        ("abc", "XP", "aZbc", 0),
        ("abc", "xxp", "aZb", 0),
        ("abc", "XXp", "cZa", 0),
        ("abc", "0xp", "bZac", 0),
        ("abc", "0Xp", "aZbc", 2),
        ("abc", "2xp", "abZc", 0),
        ("abc", "2Xp", "caZb", 0),
        ("abc def", "xp", "abc deZf", 0),
        ("abc def", "Xp", "abc dfZe", 0),
        ("éa", "xp", "éZa", 0),
        ("éa", "Xp", "aZé", 0),
        ("aé", "xp", "aZé", 0),
        ("aé", "Xp", "éZa", 0),
        ("é", "xp", "Zé", 0),
        ("é", "Xp", "éZ", 2),
        ("日本", "xp", "日Z本", 0),
        ("日本", "Xp", "本Z日", 0),
    ];
    let keys = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line}\x1b{motion}iZ\r"))
        .collect::<Vec<_>>();
    let contexts = keys
        .iter()
        .map(|keys| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let mut ascii = Vec::new();
    let mut ascii_split = None;
    let mut utf8 = Vec::new();
    let mut utf8_split = None;
    for ((context, keys), (line, motion, expected, bells)) in
        contexts.iter().zip(keys).zip(cases.iter())
    {
        let is_ascii = keys.is_ascii();
        if is_ascii && *line == "abc" && *motion == "0Xp" {
            ascii_split = Some(ascii.len());
        }
        if !is_ascii && *line == "é" && *motion == "Xp" {
            utf8_split = Some(utf8.len());
        }
        let case = BatchedEditingCase {
            context: context.as_str(),
            keys: keys.into_bytes(),
            expected: expected.as_bytes(),
            expected_bells: Some(*bells),
        };
        if is_ascii {
            ascii.push(case);
        } else {
            utf8.push(case);
        }
    }
    // `X` at column zero leaves the put register empty only in a fresh read.
    let ascii_split = ascii_split.expect("ascii X case present");
    let (ascii_early, ascii_late) = ascii.split_at(ascii_split);
    let utf8_split = utf8_split.expect("utf8 X case present");
    let (utf8_early, utf8_late) = utf8.split_at(utf8_split);
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, rc, &[], ascii_early);
    assert_batched_editing_cases(cwd, rc, &[], ascii_late);
    assert_batched_editing_cases(cwd, rc, &[("LC_ALL", "C.UTF-8")], utf8_early);
    assert_batched_editing_cases(cwd, rc, &[("LC_ALL", "C.UTF-8")], utf8_late);

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let byte_cases: [(&str, &str, &[u8], usize); 13] = [
        ("abc", "xp", b"abZc", 0),
        ("abc", "Xp", b"acZb", 0),
        ("abc", "xP", b"aZcb", 0),
        ("abc", "XP", b"aZbc", 0),
        ("abc", "2Xp", b"caZb", 0),
        ("éa", "xp", b"\xc3\xa9Za", 0),
        ("éa", "Xp", b"\xc3aZ\xa9", 0),
        ("aé", "xp", b"a\xc3Z\xa9", 0),
        ("aé", "Xp", b"a\xa9Z\xc3", 0),
        ("é", "xp", b"\xc3Z\xa9", 0),
        ("é", "Xp", b"\xa9Z\xc3", 0),
        ("日本", "xp", b"\xe6\x97\xa5\xe6\x9cZ\xac", 0),
        ("日本", "Xp", b"\xe6\x97\xa5\xe6\xacZ\x9c", 0),
    ];
    let contexts = byte_cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let batched = byte_cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}iZ\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for vi change case.
///
/// GNU rings once per application on an uncased character and leaves it
/// unchanged. A cased character with only a multi-character mapping, such as
/// `ß`, is also left alone but stays silent. Byte-oriented mode sees raw
/// bytes: only ASCII letters toggle, a high byte is never replaced, and a
/// successful toggle moves point one byte when the line continues.
#[test]
fn bash_and_sushline_vi_change_case() {
    let rc = "set editing-mode vi\n";
    let cases = [
        ("", "~", "Z", 0),
        ("a", "~", "ZA", 0),
        ("1", "~", "Z1", 1),
        ("!", "~", "Z!", 1),
        (" ", "~", "Z ", 1),
        ("abc", "~", "abZC", 0),
        ("abc", "2~", "abZc", 0),
        ("abc", "3~", "abZC", 0),
        ("abc", "4~", "abZc", 0),
        ("abc", "0~", "AZbc", 0),
        ("abc", "0l2~", "aBZC", 0),
        ("abc", "~x", "aZb", 0),
        ("abc", "02~u", "AbZc", 0),
        ("abc", "2~u", "abZC", 0),
        ("a-b", "03~uu", "aZ-b", 0),
        ("aéllo", "03~", "AÉLZlo", 0),
        ("abc", "0~.", "ABZc", 0),
        ("abc", "01~", "AZbc", 0),
        ("a1b", "0~", "AZ1b", 0),
        ("a1b", "2~", "a1Zb", 0),
        ("é", "~", "ZÉ", 0),
        ("é", "2~", "Zé", 0),
        ("é", "~~", "Zé", 0),
        ("é", "u~", "ZÉ", 1),
        ("aé", "~", "aZÉ", 0),
        ("aé", "0~", "AZé", 0),
        ("aé", "2~", "aZé", 0),
        ("ß", "~", "Zß", 0),
        ("ﬁ", "~", "Zﬁ", 0),
        ("Ä", "~", "Zä", 0),
        ("日本", "~", "日Z本", 1),
        ("日本", "3~", "日Z本", 3),
        ("ǅ", "~", "Zǆ", 0),
        ("ῼ", "~", "Zῳ", 0),
        ("α", "~", "ZΑ", 0),
        ("я", "~", "ZЯ", 0),
        ("א", "~", "Zא", 1),
        ("😀", "~", "Z😀", 1),
        ("ñ", "~", "ZÑ", 0),
    ];
    let contexts = cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let batched = cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}iZ\r").into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        rc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let byte_cases: [(&str, &str, &[u8], usize); 33] = [
        ("", "~", b"Z", 0),
        ("a", "~", b"ZA", 0),
        ("1", "~", b"Z1", 1),
        ("!", "~", b"Z!", 1),
        (" ", "~", b"Z ", 1),
        ("abc", "~", b"abZC", 0),
        ("abc", "2~", b"abZc", 0),
        ("abc", "3~", b"abZC", 0),
        ("abc", "4~", b"abZc", 0),
        ("abc", "0~", b"AZbc", 0),
        ("abc", "0~.", b"ABZc", 0),
        ("abc", "01~", b"AZbc", 0),
        ("a1b", "0~", b"AZ1b", 0),
        ("a1b", "2~", b"a1Zb", 0),
        ("é", "~", b"\xc3Z\xa9", 1),
        ("é", "2~", b"\xc3Z\xa9", 2),
        ("é", "~~", b"\xc3Z\xa9", 2),
        ("é", "u~", b"\xc3Z\xa9", 2),
        ("aé", "~", b"a\xc3Z\xa9", 1),
        ("aé", "0~", b"AZ\xc3\xa9", 0),
        ("aé", "2~", b"a\xc3Z\xa9", 2),
        ("ß", "~", b"\xc3Z\x9f", 1),
        ("ﬁ", "~", b"\xef\xacZ\x81", 1),
        ("Ä", "~", b"\xc3Z\x84", 1),
        ("日本", "~", b"\xe6\x97\xa5\xe6\x9cZ\xac", 1),
        ("日本", "3~", b"\xe6\x97\xa5\xe6\x9cZ\xac", 3),
        ("ǅ", "~", b"\xc7Z\x85", 1),
        ("ῼ", "~", b"\xe1\xbfZ\xbc", 1),
        ("α", "~", b"\xceZ\xb1", 1),
        ("я", "~", b"\xd1Z\x8f", 1),
        ("א", "~", b"\xd7Z\x90", 1),
        ("😀", "~", b"\xf0\x9f\x98Z\x80", 1),
        ("ñ", "~", b"\xc3Z\xb1", 1),
    ];
    let byte_contexts = byte_cases
        .iter()
        .map(|(line, motion, _, _)| format!("{line:?}/{motion}"))
        .collect::<Vec<_>>();
    let byte_batched = byte_cases
        .iter()
        .zip(&byte_contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context: context.as_str(),
                keys: format!("{line}\x1b{motion}iZ\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &byte_batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for counted vi substitute bells.
///
/// In byte-oriented mode GNU rings once when a count exceeds the characters
/// that can be deleted, even though some were removed; UTF-8 mode stays
/// silent for the same forms. An empty line rings once in both modes.
#[test]
fn bash_and_sushline_byte_oriented_vi_subst_count_bell() {
    let rc = "set editing-mode vi\n";
    let cases = [
        ("abc", "sZZ\x1b", "abZZZ", 0),
        ("abc", "2sZZ\x1b", "abZZZ", 0),
        ("abc", "3sZZ\x1b", "abZZZ", 0),
        ("abc", "4sZZ\x1b", "abZZZ", 0),
        ("abc", "0sZZ\x1b", "ZZZbc", 0),
        ("abc def", "0sZZ\x1b", "ZZZbc def", 0),
        ("abc def", "sZZ\x1b", "abc deZZZ", 0),
        ("abc def", "2sZZ\x1b", "abc deZZZ", 0),
        ("abc def", "3sZZ\x1b", "abc deZZZ", 0),
        ("abc def", "7sZZ\x1b", "abc deZZZ", 0),
        ("abc def", "0lsZZ\x1b", "aZZZc def", 0),
        ("abc def", "0l2sZZ\x1b", "aZZZ def", 0),
        ("", "sZZ\x1b", "ZZZ", 1),
        ("", "2sZZ\x1b", "ZZZ", 1),
        ("", "0sZZ\x1b", "ZZZ", 1),
        ("é", "sZZ\x1b", "ZZZ", 0),
        ("é", "2sZZ\x1b", "ZZZ", 0),
        ("é", "3sZZ\x1b", "ZZZ", 0),
        ("aé", "sZZ\x1b", "aZZZ", 0),
        ("aé", "2sZZ\x1b", "aZZZ", 0),
        ("aé", "3sZZ\x1b", "aZZZ", 0),
        ("日本", "sZZ\x1b", "日ZZZ", 0),
        ("日本", "2sZZ\x1b", "日ZZZ", 0),
        ("日本", "3sZZ\x1b", "日ZZZ", 0),
    ];
    let contexts = cases
        .iter()
        .enumerate()
        .map(|(index, _)| format!("char_row_{}", index + 1))
        .collect::<Vec<_>>();
    let batched = cases
        .iter()
        .zip(&contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context,
                keys: format!("{line}\x1b{motion}iZ\r").into_bytes(),
                expected: expected.as_bytes(),
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        rc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );

    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let byte_cases: [(&str, &str, &[u8], usize); 24] = [
        ("abc", "sZZ\x1b", b"abZZZ", 0),
        ("abc", "2sZZ\x1b", b"abZZZ", 1),
        ("abc", "3sZZ\x1b", b"abZZZ", 1),
        ("abc", "4sZZ\x1b", b"abZZZ", 1),
        ("abc", "0sZZ\x1b", b"ZZZbc", 0),
        ("abc def", "0sZZ\x1b", b"ZZZbc def", 0),
        ("abc def", "sZZ\x1b", b"abc deZZZ", 0),
        ("abc def", "2sZZ\x1b", b"abc deZZZ", 1),
        ("abc def", "3sZZ\x1b", b"abc deZZZ", 1),
        ("abc def", "7sZZ\x1b", b"abc deZZZ", 1),
        ("abc def", "0lsZZ\x1b", b"aZZZc def", 0),
        ("abc def", "0l2sZZ\x1b", b"aZZZ def", 0),
        ("", "sZZ\x1b", b"ZZZ", 1),
        ("", "2sZZ\x1b", b"ZZZ", 1),
        ("", "0sZZ\x1b", b"ZZZ", 1),
        ("é", "sZZ\x1b", b"\xc3ZZZ", 0),
        ("é", "2sZZ\x1b", b"\xc3ZZZ", 1),
        ("é", "3sZZ\x1b", b"\xc3ZZZ", 1),
        ("aé", "sZZ\x1b", b"a\xc3ZZZ", 0),
        ("aé", "2sZZ\x1b", b"a\xc3ZZZ", 1),
        ("aé", "3sZZ\x1b", b"a\xc3ZZZ", 1),
        ("日本", "sZZ\x1b", b"\xe6\x97\xa5\xe6\x9cZZZ", 0),
        ("日本", "2sZZ\x1b", b"\xe6\x97\xa5\xe6\x9cZZZ", 1),
        ("日本", "3sZZ\x1b", b"\xe6\x97\xa5\xe6\x9cZZZ", 1),
    ];
    let byte_contexts = byte_cases
        .iter()
        .enumerate()
        .map(|(index, _)| format!("byte_row_{}", index + 1))
        .collect::<Vec<_>>();
    let mut byte_batched = byte_cases
        .iter()
        .zip(&byte_contexts)
        .map(
            |((line, motion, expected, bells), context)| BatchedEditingCase {
                context,
                keys: format!("{line}\x1b{motion}iZ\r").into_bytes(),
                expected,
                expected_bells: Some(*bells),
            },
        )
        .collect::<Vec<_>>();

    // An unmet bytewise count rings, but the deleted bytes must still be
    // available to `p`; an empty ring would ring on the paste as well.
    let paste_cases = [
        ("unmet_paste", "abcde\x1b010sX\x1bp\r", "Xabcde", 1),
        (
            "unmet_paste_twice",
            "abcde\x1b010sX\x1bpp\r",
            "Xabcdeabcde",
            1,
        ),
        ("met_paste_control", "abcde\x1b05sX\x1bp\r", "Xabcde", 0),
    ];
    for (context, keys, expected, bells) in paste_cases {
        byte_batched.push(BatchedEditingCase {
            context,
            keys: keys.as_bytes().to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        });
    }
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &byte_batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for the default vi `v` boundary.
///
/// GNU invokes the external editor on a temporary file holding the current
/// line; hookless Sushline only rings. The deterministic editor logs the
/// bytes it was handed and replaces them with `:`, so the fixture checks the
/// application boundary without adding a launcher to the library.
#[cfg(unix)]
#[test]
fn bash_and_sushline_vi_default_v_application_boundary() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("editor.sh");
    let log = dir.path().join("seen");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\ncat \"$1\" > \"{}\"\nprintf ':' > \"$1\"\n",
            log.display()
        ),
    )
    .expect("write editor");
    let mut perms = fs::metadata(&script)
        .expect("editor metadata")
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).expect("editor chmod");
    let editor = script.to_string_lossy().to_string();
    let env = [("VISUAL", editor.as_str()), ("EDITOR", editor.as_str())];
    let keys = b"abc\x1b0v\r";
    let inputrc = "set editing-mode vi\n";

    let bash = run_bash_readline_with_inputrc_file_and_env(keys, inputrc, &env);
    assert_eq!(accepted_line(&bash), Some(String::new()), "{bash}");
    assert_eq!(bell_count(&bash), 0, "{bash}");
    assert_eq!(
        fs::read_to_string(&log).expect("editor log"),
        "abc\n",
        "GNU should hand the current line to the editor"
    );

    let sushline = run_sushline_harness_with_inputrc_and_env(keys, inputrc, &env);
    assert_eq!(
        accepted_line(&sushline),
        Some("abc".to_owned()),
        "{sushline}"
    );
    assert_eq!(bell_count(&sushline), 1, "{sushline}");
}

/// Paired GNU 5.3 / Readline 8.3 pin for vi `f`/`F`/`t`/`T` counts, repeated
/// searches, and the direction alternation of `;` and `,`.
#[test]
fn bash_and_sushline_vi_char_search_counts_and_repeats() {
    let inputrc = "set editing-mode vi";
    for (desc, keys, expected, bells) in [
        ("f", "abcabcabc\x1b0fcx\r", "ababcabc", 0),
        ("f_two", "abcabcabc\x1b02fcx\r", "abcababc", 0),
        ("f_three", "abcabcabc\x1b03fcx\r", "abcabcab", 0),
        ("f_short_count", "abcabcabc\x1b04fax\r", "abcabcbc", 1),
        ("F", "abcabcabc\x1b$Fcx\r", "abcababc", 0),
        ("F_two", "abcabcabc\x1b$2Fcx\r", "ababcabc", 0),
        ("F_short_count", "abcabcabc\x1b$3Fcx\r", "ababcabc", 1),
        ("t", "abcabcabc\x1b0tcx\r", "acabcabc", 0),
        ("t_two", "abcabcabc\x1b02tcx\r", "abcacabc", 0),
        ("t_three", "abcabcabc\x1b03tcx\r", "abcabcac", 0),
        ("t_short_count", "abcabcabc\x1b04tcx\r", "abcabcac", 1),
        ("T", "abcabcabc\x1b$Tcx\r", "abcabcbc", 0),
        ("T_two", "abcabcabc\x1b$2Tcx\r", "abcbcabc", 0),
        ("T_short_count", "abcabcabc\x1b$3Tcx\r", "abcbcabc", 1),
        ("f_semi", "abcabc\x1b0fa;x\r", "abcbc", 1),
        ("f_comma", "abcabc\x1b0fc,x\r", "ababc", 1),
        ("f_two_semis", "abcabcabc\x1b0fa2;x\r", "abcabcbc", 1),
        ("f_two_commas", "abcabcabc\x1b0fc2,x\r", "ababcabc", 1),
        ("t_semi", "abcabc\x1b0tax;x\r", "abbc", 1),
        ("t_semi_again", "abcabcabc\x1b0ta;x\r", "ababcabc", 0),
        ("t_semi_comma", "abcabc\x1b0tc;,iX\r", "aXbcabc", 1),
        ("t_two_semis", "abcabcabcabc\x1b0ta2;x\r", "abcababcabc", 0),
        ("t_two_semis_short", "abcabcabc\x1b0ta2;x\r", "abcababc", 0),
        (
            "t_three_semis",
            "abcabcabcabc\x1b0ta3;x\r",
            "abcabcababc",
            0,
        ),
        (
            "t_four_semis",
            "abcabcabcabcabc\x1b0ta4;x\r",
            "abcabcabcababc",
            0,
        ),
        (
            "t_counted_search_semi",
            "abcabcabc\x1b02ta;x\r",
            "abcababc",
            0,
        ),
        ("t_two_commas", "abcabcabcabc\x1b$ta2,x\r", "abcabcacabc", 1),
        ("T_two_semis", "abcabcabcabc\x1b$Ta2;x\r", "abcabcacabc", 0),
        (
            "f_two_semis_long",
            "abcabcabcabc\x1b0fa2;x\r",
            "abcabcabcbc",
            0,
        ),
        ("t_comma", "abcabc\x1b0tc,x\r", "acabc", 1),
        ("T_semi", "abcabc\x1b$Tax;x\r", "abca", 0),
        ("T_comma", "abcabc\x1b$Tcx,x\r", "abcc", 0),
        ("semi_no_search", "abc\x1b0;x\r", "bc", 0),
        ("comma_no_search", "abc\x1b0,x\r", "bc", 0),
        ("failed_f_then_semi", "abcabc\x1b0fq;x\r", "bcabc", 2),
        ("failed_f_then_comma", "abcqab\x1b$fq,x\r", "abcab", 1),
        ("failed_f_then_two_commas", "abcqab\x1b$fq,,x\r", "abcab", 2),
        ("failed_t_then_comma", "abcqab\x1b$tq,x\r", "abcqb", 1),
        ("counted_f_dot_replay", "abcabc\x1b02fax\x1b.\r", "abcc", 1),
        ("plain_f_dot_replay", "abcabc\x1b0fax\x1b.\r", "abcc", 0),
        ("delete_with_f", "abcabc\x1b0dfax\r", "c", 0),
        ("change_with_t", "abcabc\x1b0dtax\r", "bc", 0),
        ("yank_with_f_then_put", "abcabc\x1b0yfap\r", "aabcabcabc", 0),
    ] {
        let bash = run_bash_readline_with_bindings(keys.as_bytes(), inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys.as_bytes(), inputrc);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

/// Paired GNU 5.3 / Readline 8.3 pin for character search over multibyte
/// characters and over byte-oriented lines with one-byte targets.
#[test]
fn bash_and_sushline_vi_char_search_multibyte_and_byte_modes() {
    let utf8_rc = "set editing-mode vi";
    let batched = [
        (
            "f_multibyte",
            "a\u{e9}b\u{e9}c\x1b0f\u{e9}x\r",
            "ab\u{e9}c",
            0,
        ),
        (
            "t_multibyte",
            "a\u{e9}b\u{e9}c\x1b0t\u{e9}x\r",
            "\u{e9}b\u{e9}c",
            0,
        ),
        (
            "f_count_multibyte",
            "a\u{e9}b\u{e9}c\u{e9}d\x1b02f\u{e9}x\r",
            "a\u{e9}bc\u{e9}d",
            0,
        ),
        (
            "t_first_multibyte",
            "\u{e9}a\u{e9}a\x1b0taiZ\r",
            "Z\u{e9}a\u{e9}a",
            0,
        ),
        (
            "t_first_x_multibyte",
            "\u{e9}a\u{e9}a\x1b0tax\r",
            "a\u{e9}a",
            0,
        ),
        (
            "t_semi_multibyte",
            "\u{e9}a\u{e9}a\x1b0ta;iZ\r",
            "Z\u{e9}a\u{e9}a",
            0,
        ),
        (
            "t_two_multibyte",
            "\u{e9}a\u{e9}a\x1b02ta iZ\r",
            "\u{e9}a\u{e9}Za",
            0,
        ),
        (
            "t_two_semis_multibyte",
            "\u{e9}a\u{e9}a\u{e9}a\x1b0ta2;iZ\r",
            "\u{e9}aZ\u{e9}a\u{e9}a",
            0,
        ),
        (
            "T_target_multibyte",
            "a\u{e9}a\u{e9}\x1b$T\u{e9} iZ\r",
            "a\u{e9}aZ\u{e9}",
            0,
        ),
        (
            "T_target_insert_multibyte",
            "a\u{e9}a\u{e9}\x1b$T\u{e9}iZ\r",
            "a\u{e9}Za\u{e9}",
            0,
        ),
        (
            "T_target_delete_multibyte",
            "a\u{e9}a\u{e9}\x1b$T\u{e9}x\r",
            "a\u{e9}\u{e9}",
            0,
        ),
        (
            "change_with_t_multibyte",
            "\u{e9}a\u{e9}a\x1b0dt\u{e9}\r",
            "\u{e9}a",
            0,
        ),
    ]
    .into_iter()
    .map(|(context, keys, expected, bells)| BatchedEditingCase {
        context,
        keys: keys.as_bytes().to_vec(),
        expected: expected.as_bytes(),
        expected_bells: Some(bells),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(
        std::path::Path::new("/"),
        utf8_rc,
        &[("LC_ALL", "C.UTF-8")],
        &batched,
    );

    // In byte-oriented mode a multibyte search target contributes only its
    // first raw byte; the remaining bytes are redispatched as input.
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let batched = [
        (
            "byte_f_ascii",
            "a\u{e9}bc\u{e9}d\x1b0fcx\r",
            &b"a\xc3\xa9b\xc3\xa9d"[..],
            0,
        ),
        (
            "byte_F_ascii",
            "a\u{e9}bc\u{e9}d\x1b$Fcx\r",
            &b"a\xc3\xa9b\xc3\xa9d"[..],
            0,
        ),
    ]
    .into_iter()
    .map(|(context, keys, expected, bells)| BatchedEditingCase {
        context,
        keys: keys.as_bytes().to_vec(),
        expected,
        expected_bells: Some(bells),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented multibyte search keys.
///
/// Readline consumes only the first raw byte of a multibyte search target;
/// the remaining bytes reach vi command mode as unbound keys and ring.
#[test]
fn bash_and_sushline_vi_char_search_byte_oriented_multibyte_keys() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let kanji = "日".as_bytes();
    let cases = [
        (
            "f_e_accent",
            [b"abc\x1b0f".as_slice(), e, b"X\r"].concat(),
            &b"abc"[..],
            3,
        ),
        (
            "f_kanji",
            [b"abc\x1b0f".as_slice(), kanji, b"X\r"].concat(),
            &b"abc"[..],
            4,
        ),
        (
            "F_e_accent",
            [b"abc\x1b$".as_slice(), e, b"\x1b0F", e, b"x\r"].concat(),
            &b"bc"[..],
            4,
        ),
        (
            "t_e_accent",
            [b"abc\x1b0t".as_slice(), e, b"x\r"].concat(),
            &b"bc"[..],
            2,
        ),
        (
            "T_e_accent",
            [b"abc\x1b$T".as_slice(), e, b"x\r"].concat(),
            &b"ab"[..],
            2,
        ),
        // A raw byte target finds that byte inside an otherwise valid scalar.
        (
            "f_first_raw_byte",
            [b"a".as_slice(), e, b"b\x1b0f", &[0xc3], b"x\r"].concat(),
            &b"a\xa9b"[..],
            0,
        ),
        (
            "f_second_raw_byte",
            [b"a".as_slice(), e, b"b\x1b0f", &[0xa9], b"x\r"].concat(),
            &b"a\xc3b"[..],
            0,
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys,
            expected,
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented multibyte input in
/// command-key paths other than character search. Numeric arguments, an
/// unbound quote prefix, quoted insert, incremental search, named commands
/// and macro prefixes already consume multibyte input byte by byte.
#[test]
fn bash_and_sushline_byte_oriented_command_key_boundary() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let kanji = "日".as_bytes();
    let cases: Vec<(&str, Vec<u8>, &[u8], usize)> = vec![
        (
            "count_then_e",
            [b"abc\x1b03".as_slice(), e, b"x\r"].concat(),
            &b"bc"[..],
            2,
        ),
        (
            "count_then_kanji",
            [b"abc\x1b03".as_slice(), kanji, b"x\r"].concat(),
            &b"bc"[..],
            3,
        ),
        (
            "plain_e_then_x",
            [b"abc\x1b0".as_slice(), e, b"x\r"].concat(),
            &b"bc"[..],
            2,
        ),
        (
            "unbound_quote_then_e",
            [b"abc\x1b\"".as_slice(), e, b"x\r"].concat(),
            &b"ab"[..],
            3,
        ),
        (
            "quoted_insert_e",
            [b"ab\x16".as_slice(), e, b"cd\r"].concat(),
            &b"ab\xc3\xa9cd"[..],
            0,
        ),
        (
            "quoted_insert_kanji",
            [b"ab\x16".as_slice(), kanji, b"cd\r"].concat(),
            &b"ab\xe6\x97\xa5cd"[..],
            0,
        ),
        (
            "isearch_e",
            [b"abc\x12".as_slice(), e, b"\r"].concat(),
            &b"abc\xc3\xa9"[..],
            0,
        ),
        (
            "named_command_e",
            [b"abc\x1bX".as_slice(), e, b"\r"].concat(),
            &b"ac"[..],
            2,
        ),
        (
            "minus_e",
            [b"abc\x1b0-".as_slice(), e, b"x\r"].concat(),
            &b"bc"[..],
            2,
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys,
            expected,
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);

    let macro_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n",
        "\"\\C-x\\303\": \"ZZ\"\n",
        "\"\\303\\251\": \"YY\"\n",
        "\"\\C-xe\": \"QQ\"\n"
    );
    let batched = [
        (
            "macro_prefix_first_byte",
            [b"ab\x1b0\x18".as_slice(), e, b"x\r"].concat(),
            &b"b"[..],
            3,
        ),
        (
            "macro_full_e",
            [b"ab\x1b0".as_slice(), e, b"x\r"].concat(),
            &b"b"[..],
            2,
        ),
        ("macro_ctrl_x_e", b"ab\x1b0\x18ex\r".to_vec(), &b"a"[..], 1),
    ]
    .into_iter()
    .map(|(context, keys, expected, bells)| BatchedEditingCase {
        context,
        keys,
        expected,
        expected_bells: Some(bells),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), macro_rc, &env, &batched);
}

/// Paired GNU 5.3 / Readline 8.3 pin for byte-oriented edits after a search
/// lands on an interior byte of a multibyte scalar.
///
/// `x`, `r`, dot replay and undo already matched; `s` had to delete one raw
/// byte per count rather than the whole scalar at that point.
#[test]
fn bash_and_sushline_byte_oriented_search_edit_undo() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let c3 = [0xc3u8];
    let a9 = [0xa9u8];
    let batched = [
        (
            "x_dot",
            [b"a".as_slice(), e, b"b\x1b0f", &c3, b"x.\r"].concat(),
            &b"ab"[..],
            0,
        ),
        (
            "x_undo",
            [b"a".as_slice(), e, b"b\x1b0f", &c3, b"xu\r"].concat(),
            &b"a\xc3\xa9b"[..],
            0,
        ),
        (
            "x_dot_undo",
            [b"a".as_slice(), e, b"b\x1b0f", &c3, b"x.u\r"].concat(),
            &b"a\xa9b"[..],
            0,
        ),
        (
            "s_change",
            [b"a".as_slice(), e, b"b\x1b0f", &c3, b"sZ\x1b\r"].concat(),
            &b"aZ\xa9b"[..],
            0,
        ),
        (
            "s_dot",
            [b"a".as_slice(), e, b"b\x1b0f", &c3, b"sZ\x1b.\r"].concat(),
            &b"aZ\xa9b"[..],
            0,
        ),
        (
            "r_replace",
            [b"a".as_slice(), e, b"b\x1b0f", &a9, b"rA\r"].concat(),
            &b"a\xc3Ab"[..],
            0,
        ),
        (
            "s_lead_register_put",
            [b"a".as_slice(), e, b"b\x1b0f\xc3sZ\x1bp\r"].concat(),
            &b"a\x5a\xc3\xa9b"[..],
            0,
        ),
        (
            "s_lead_register_put_before",
            [b"a".as_slice(), e, b"b\x1b0f\xc3sZ\x1bP\r"].concat(),
            &b"a\xc3\x5a\xa9b"[..],
            0,
        ),
        (
            "s_continuation_register_put",
            [b"a".as_slice(), e, b"b\x1b0f\xa9sZ\x1bp\r"].concat(),
            &b"a\xc3\x5a\xa9b"[..],
            0,
        ),
        (
            "s_ascii_register_put",
            b"abc\x1b0fbsZ\x1bp\r".to_vec(),
            &b"a\x5abc"[..],
            0,
        ),
        (
            "t_x",
            [b"a".as_slice(), e, b"b\x1b0t", &c3, b"x\r"].concat(),
            &b"\xc3\xa9b"[..],
            0,
        ),
        (
            "count2_x",
            [b"ab".as_slice(), e, b"b\x1b02f", &c3, b"x\r"].concat(),
            &b"ab\xa9b"[..],
            1,
        ),
        (
            "x_undo_redo",
            [b"a".as_slice(), e, b"b\x1b0f", &c3, b"xu\x12\r"].concat(),
            &b"a\xc3\xa9b"[..],
            0,
        ),
    ]
    .into_iter()
    .map(|(context, keys, expected, bells)| BatchedEditingCase {
        context,
        keys,
        expected,
        expected_bells: Some(bells),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Bytewise operators after a raw-byte search agree for character, word and
/// to-end deletions, yanks and puts. The change-word and change-case paths
/// are measured separately because their endpoints are not the same here.
#[test]
fn bash_and_sushline_byte_oriented_operators_after_raw_byte_search() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let c3 = [0xc3u8];
    let prefix = || [b"a".as_slice(), e, b"b \x1b0f", &c3].concat();
    let continuation_prefix = || [b"a".as_slice(), e, b"b \x1b0f\xa9"].concat();
    let batched = [
        (
            "count_delete_to_end_at_lead",
            [prefix().as_slice(), b"2D\r"].concat(),
            &b"a"[..],
        ),
        (
            "count_change_to_end_at_lead",
            [prefix().as_slice(), b"2CZ\x1b\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "count_yank_put_at_lead",
            [prefix().as_slice(), b"2Y$p\r"].concat(),
            &b"a\xc3\xa9b \xc3\xa9b "[..],
        ),
        (
            "count_substitute_to_end_at_lead",
            [prefix().as_slice(), b"2SZ\x1b\r"].concat(),
            &b"Z"[..],
        ),
        (
            "count_delete_to_end_at_continuation",
            [continuation_prefix().as_slice(), b"2D\r"].concat(),
            &b"a\xc3"[..],
        ),
        (
            "count_change_to_end_at_continuation",
            [continuation_prefix().as_slice(), b"2CZ\x1b\r"].concat(),
            &b"a\xc3Z"[..],
        ),
        (
            "count_yank_put_at_continuation",
            [continuation_prefix().as_slice(), b"2Y$p\r"].concat(),
            &b"a\xc3\xa9b \xa9b "[..],
        ),
        (
            "count_substitute_to_end_at_continuation",
            [continuation_prefix().as_slice(), b"2SZ\x1b\r"].concat(),
            &b"Z"[..],
        ),
        (
            "change",
            [prefix().as_slice(), b"cZ\x1b\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
        (
            "change_count",
            [prefix().as_slice(), b"2cZ\x1b\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
        (
            "change_word_count",
            [prefix().as_slice(), b"c2wZ\x1b\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "delete",
            [prefix().as_slice(), b"dl\r"].concat(),
            &b"a\xa9b "[..],
        ),
        (
            "delete_count",
            [prefix().as_slice(), b"2dl\r"].concat(),
            &b"ab "[..],
        ),
        (
            "delete_word",
            [prefix().as_slice(), b"dw\r"].concat(),
            &b"ab "[..],
        ),
        (
            "delete_end",
            [prefix().as_slice(), b"d$\r"].concat(),
            &b"a"[..],
        ),
        (
            "yank_put",
            [prefix().as_slice(), b"ylp\r"].concat(),
            &b"a\xc3\xc3\xa9b "[..],
        ),
        (
            "yank_word_put",
            [prefix().as_slice(), b"ywp\r"].concat(),
            &b"a\xc3\xc3\xa9\xa9b "[..],
        ),
        (
            "change_to_end",
            [prefix().as_slice(), b"CZ\x1b\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "delete_to_end",
            [prefix().as_slice(), b"D\r"].concat(),
            &b"a"[..],
        ),
    ]
    .into_iter()
    .map(|(context, keys, expected)| BatchedEditingCase {
        context,
        keys,
        expected,
        expected_bells: Some(0),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Byte-oriented `~` skips an uncased byte when another byte follows, even
/// inside a multibyte scalar; only an uncased final byte rings. The marker
/// distinguishes a silent skip from a bell with point left in place.
#[test]
fn bash_and_sushline_byte_oriented_change_case_skips_uncased_bytes() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let cases = [
        ("colon", b"a:b\x1b0f:~iZ\r".to_vec(), &b"a:Zb"[..], 0),
        ("colon_count", b"a:b\x1b0f:2~iZ\r".to_vec(), &b"a:ZB"[..], 0),
        (
            "colon_count_from_end",
            b"a:b\x1b2~iZ\r".to_vec(),
            &b"a:Zb"[..],
            0,
        ),
        ("cased", b"aZb\x1b0fZ~iQ\r".to_vec(), &b"azQb"[..], 0),
        (
            "lead",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xc3u8], b"~iZ\r"].concat(),
            &b"a\xc3Z\xa9:b"[..],
            0,
        ),
        (
            "continuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xa9u8], b"~iZ\r"].concat(),
            &b"a\xc3\xa9Z:b"[..],
            0,
        ),
        (
            "final_byte",
            [e, b"\x1b~iZ\r"].concat(),
            &b"\xc3Z\xa9"[..],
            1,
        ),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.clone(),
            expected,
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Byte-oriented `cw` and `ce` classify raw bytes: high bytes are
/// punctuation, so a scalar next to an ASCII word is changed separately and
/// a point inside it changes only the rest of that byte run. Counted `c2w`
/// keeps the same bytewise class boundaries.
#[test]
fn bash_and_sushline_byte_oriented_change_word_endpoints() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let batched = [
        (
            "scalar_next_to_word",
            [b"a".as_slice(), e, b"b \x1b0f", &[0xc3u8], b"cwZ\x1b\r"].concat(),
            &b"aZb "[..],
        ),
        (
            "one_space",
            [b"a".as_slice(), e, b" b \x1b0f", &[0xc3u8], b"cwZ\x1b\r"].concat(),
            &b"aZ b "[..],
        ),
        (
            "two_spaces",
            [b"a".as_slice(), e, b"  b \x1b0f", &[0xc3u8], b"cwZ\x1b\r"].concat(),
            &b"aZ  b "[..],
        ),
        (
            "scalar_next_to_punctuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xc3u8], b"cwZ\x1b\r"].concat(),
            &b"aZb"[..],
        ),
        (
            "continuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xa9u8], b"cwZ\x1b\r"].concat(),
            &b"a\xc3Zb"[..],
        ),
        (
            "before_scalar",
            [b"a".as_slice(), e, b"b \x1b0cwZ\x1b\r"].concat(),
            &b"Z\xc3\xa9b "[..],
        ),
        (
            "count_next_to_word",
            [b"a".as_slice(), e, b"b \x1b0f", &[0xc3u8], b"c2wZ\x1b\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "count_next_to_punctuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xc3u8], b"c2wZ\x1b\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "count_next_to_longer_word",
            [b"a".as_slice(), e, b"bc d\x1b0f", &[0xc3u8], b"c2wZ\x1b\r"].concat(),
            &b"aZ d"[..],
        ),
        (
            "count_from_continuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xa9u8], b"c2wZ\x1b\r"].concat(),
            &b"a\xc3Z"[..],
        ),
        (
            "ascii_punctuation",
            b"a:b c\x1b0f:cwZ\x1b\r".to_vec(),
            &b"aZb c"[..],
        ),
        (
            "ascii_word",
            b"abc def\x1b0cwZ\x1b\r".to_vec(),
            &b"Z def"[..],
        ),
        (
            "change_end_next_to_word",
            [b"a".as_slice(), e, b"b \x1b0f", &[0xc3u8], b"ceZ\x1b\r"].concat(),
            &b"aZb "[..],
        ),
        (
            "change_end_next_to_punctuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xc3u8], b"ceZ\x1b\r"].concat(),
            &b"aZb"[..],
        ),
        (
            "change_end_from_continuation",
            [b"a".as_slice(), e, b":b\x1b0f", &[0xa9u8], b"ceZ\x1b\r"].concat(),
            &b"a\xc3Zb"[..],
        ),
    ]
    .into_iter()
    .map(|(context, keys, expected)| BatchedEditingCase {
        context,
        keys,
        expected,
        expected_bells: Some(0),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Undo, redo and dot replay keep the raw-byte ranges changed by bytewise
/// change-word commands, including a point on an interior byte of a scalar.
#[test]
fn bash_and_sushline_byte_oriented_change_word_undo_redo() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let c3 = [0xc3u8];
    let a9 = [0xa9u8];
    let search = |tail: &[u8], key: &[u8]| [b"a".as_slice(), e, tail, b"\x1b0f", key].concat();
    let cases = [
        (
            "cw_undo",
            [search(b"b ", &c3).as_slice(), b"cwZ\x1bu\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
        (
            "cw_dot",
            [search(b"b ", &c3).as_slice(), b"cwZ\x1b.\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "cw_redo",
            [search(b"b ", &c3).as_slice(), b"cwZ\x1bu\x12\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
        (
            "c2w_undo",
            [search(b"b ", &c3).as_slice(), b"c2wZ\x1bu\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
        (
            "c2w_dot",
            [search(b"b ", &c3).as_slice(), b"c2wZ\x1b.\r"].concat(),
            &b"aZ"[..],
        ),
        (
            "ce_undo",
            [search(b"b ", &c3).as_slice(), b"ceZ\x1bu\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
        (
            "ce_dot",
            [search(b"b ", &c3).as_slice(), b"ceZ\x1b.\r"].concat(),
            &b"aZ "[..],
        ),
        (
            "continuation_undo",
            [search(b":b", &a9).as_slice(), b"cwZ\x1bu\r"].concat(),
            &b"a\xc3\xa9:b"[..],
        ),
        (
            "continuation_dot",
            [search(b":b", &a9).as_slice(), b"cwZ\x1b.\r"].concat(),
            &b"a\xc3Z"[..],
        ),
        (
            "before_scalar_undo",
            [b"a".as_slice(), e, b"b \x1b0cwZ\x1bu\r"].concat(),
            &b"a\xc3\xa9b "[..],
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys,
            expected,
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// Vi character-search motions used with operators keep raw-byte ranges in
/// byte-oriented mode. A count that cannot be met reaches the last match,
/// rings once and still lets the pending operator act on that point.
#[test]
fn bash_and_sushline_byte_oriented_operator_char_search() {
    let byte_rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let c3 = [0xc3u8];
    let a9 = [0xa9u8];
    let one = || [b"a".as_slice(), e, b"bc:d"].concat();
    let two = || [b"a".as_slice(), e, b"bc:d:e"].concat();
    let batched = [
        (
            "cf_lead",
            [one().as_slice(), b"\x1b0f", &c3, b"cf:Z\x1b\r"].concat(),
            &b"aZd"[..],
            0,
        ),
        (
            "df_lead",
            [one().as_slice(), b"\x1b0f", &c3, b"df:\r"].concat(),
            &b"ad"[..],
            0,
        ),
        (
            "yf_lead_put",
            [one().as_slice(), b"\x1b0f", &c3, b"yf:p\r"].concat(),
            &b"a\xc3\xc3\xa9bc:\xa9bc:d"[..],
            0,
        ),
        (
            "ct_lead",
            [one().as_slice(), b"\x1b0f", &c3, b"ct:Z\x1b\r"].concat(),
            &b"aZ:d"[..],
            0,
        ),
        (
            "dt_lead",
            [one().as_slice(), b"\x1b0f", &c3, b"dt:\r"].concat(),
            &b"a:d"[..],
            0,
        ),
        (
            "yt_lead_put",
            [one().as_slice(), b"\x1b0f", &c3, b"yt:p\r"].concat(),
            &b"a\xc3\xc3\xa9bc\xa9bc:d"[..],
            0,
        ),
        (
            "cf_cont",
            [one().as_slice(), b"\x1b0f", &a9, b"cf:Z\x1b\r"].concat(),
            &b"a\xc3Zd"[..],
            0,
        ),
        (
            "df_cont",
            [one().as_slice(), b"\x1b0f", &a9, b"df:\r"].concat(),
            &b"a\xc3d"[..],
            0,
        ),
        (
            "ct_cont",
            [one().as_slice(), b"\x1b0f", &a9, b"ct:Z\x1b\r"].concat(),
            &b"a\xc3Z:d"[..],
            0,
        ),
        (
            "cf_ascii",
            [one().as_slice(), b"\x1b0cf:Z\x1b\r"].concat(),
            &b"Zd"[..],
            0,
        ),
        (
            "df_ascii",
            [one().as_slice(), b"\x1b0df:\r"].concat(),
            &b"d"[..],
            0,
        ),
        (
            "df_raw_byte",
            [one().as_slice(), b"\x1b0df", &a9, b"\r"].concat(),
            &b"bc:d"[..],
            0,
        ),
        (
            "backward_search",
            [one().as_slice(), b"\x1b$f", &c3, b"dFa\r"].concat(),
            &b"d"[..],
            1,
        ),
        (
            "two_c2f",
            [two().as_slice(), b"\x1b0f", &c3, b"c2f:Z\x1b\r"].concat(),
            &b"aZe"[..],
            0,
        ),
        (
            "two_d2f",
            [two().as_slice(), b"\x1b0f", &c3, b"d2f:\r"].concat(),
            &b"ae"[..],
            0,
        ),
        (
            "one_c2f",
            [one().as_slice(), b"\x1b0f", &c3, b"c2f:Z\x1b\r"].concat(),
            &b"aZd"[..],
            1,
        ),
        (
            "one_d2f",
            [one().as_slice(), b"\x1b0f", &c3, b"d2f:\r"].concat(),
            &b"ad"[..],
            1,
        ),
        (
            "one_y2f_put",
            [one().as_slice(), b"\x1b0f", &c3, b"y2f:p\r"].concat(),
            &b"a\xc3\xc3\xa9bc:\xa9bc:d"[..],
            1,
        ),
        (
            "one_d2t",
            [one().as_slice(), b"\x1b0f", &c3, b"d2t:\r"].concat(),
            &b"a:d"[..],
            1,
        ),
        (
            "one_f2_plain",
            [one().as_slice(), b"\x1b0f", &c3, b"2f:x\r"].concat(),
            &b"a\xc3\xa9bcd"[..],
            1,
        ),
    ]
    .into_iter()
    .map(|(context, keys, expected, bells)| BatchedEditingCase {
        context,
        keys,
        expected,
        expected_bells: Some(bells),
    })
    .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), byte_rc, &env, &batched);
}

/// GNU rings once for a failed vi character search and again when a pending
/// operator loses its motion. A short count that reaches the last match only
/// rings once and still applies the operator. These cases hold in both
/// character and byte-oriented modes.
#[test]
fn bash_and_sushline_vi_failed_operator_search_rings_twice() {
    let plain = "set editing-mode vi\n";
    let byte = concat!("set editing-mode vi\n", "set byte-oriented on\n");
    let env = [("LC_ALL", "C")];
    for (mode, rc) in [("plain", plain), ("byte", byte)] {
        for (desc, keys, expected, bells) in [
            ("plain_search", b"abc\x1b0f:\r".to_vec(), Some("abc"), 1),
            ("delete", b"abc\x1b0df:\r".to_vec(), Some("abc"), 2),
            ("change", b"abc\x1b0cf:Z\r".to_vec(), Some("abc"), 3),
            ("till_delete", b"abc\x1b0dt:\r".to_vec(), Some("abc"), 2),
            ("till_yank", b"abc\x1b0yt:p\r".to_vec(), Some("abc"), 3),
            ("short_count", b"abc\x1b0d2fb\r".to_vec(), Some("c"), 1),
            ("repeat_delete", b"abc\x1b0fbd;\r".to_vec(), Some("abc"), 2),
            ("repeat_comma", b"abc\x1b0fbd,\r".to_vec(), Some("abc"), 2),
            (
                "delete_esc_target",
                b"abc def\x1b0df\x1b\r".to_vec(),
                Some("abc def"),
                2,
            ),
            (
                "delete_control_target",
                b"abc def\x1b0df\x01\r".to_vec(),
                Some("abc def"),
                2,
            ),
            (
                "change_esc_target",
                b"abc def\x1b0cf\x1b\r".to_vec(),
                Some("abc def"),
                2,
            ),
            (
                "yank_control_target",
                b"abc def\x1b0yf\x01\r".to_vec(),
                Some("abc def"),
                2,
            ),
            (
                "no_operator_esc_target",
                b"abc def\x1b0f\x1b\r".to_vec(),
                Some("abc def"),
                1,
            ),
            (
                "no_operator_control_target",
                b"abc def\x1b0f\x01\r".to_vec(),
                Some("abc def"),
                1,
            ),
        ] {
            let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, &env);
            let sush = run_sushline_harness_with_inputrc_and_env(&keys, rc, &env);
            assert_eq!(
                accepted_line(&bash),
                expected.map(str::to_owned),
                "{mode} {desc}: {bash}"
            );
            assert_eq!(bell_count(&bash), bells, "{mode} {desc}: {bash}");
            assert_eq!(
                accepted_line(&sush),
                accepted_line(&bash),
                "{mode} {desc}: bash={bash}\nsushline={sush}"
            );
            assert_eq!(
                bell_count(&sush),
                bell_count(&bash),
                "{mode} {desc}: bash={bash}\nsushline={sush}"
            );
        }
    }

    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let mut keys = b"\xc3\xa9a\x1b0f".to_vec();
    keys.push(0xc3);
    keys.extend(b"df:p\r");
    let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, &env);
    let sush = run_sushline_harness_with_inputrc_and_env(&keys, rc, &env);
    assert_eq!(accepted_line(&bash), Some("\u{e9}a".to_owned()), "{bash}");
    assert_eq!(bell_count(&bash), 4, "{bash}");
    assert_eq!(
        accepted_line(&sush),
        accepted_line(&bash),
        "bash={bash}\nsushline={sush}"
    );
    assert_eq!(
        bell_count(&sush),
        bell_count(&bash),
        "bash={bash}\nsushline={sush}"
    );
}

/// Byte-oriented deletes leave point on the deleted raw byte, so a following
/// `p` inserts there and `i` inserts before it. These cases match GNU.
#[test]
fn bash_and_sushline_byte_oriented_put_after_delete_points() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let a9 = [0xa9u8];
    let cases: [(&str, Vec<u8>, &[u8], usize); 6] = [
        ("x_lead_put", [e, b"a\x1b0xp\r"].concat(), b"\xa9\xc3a", 0),
        (
            "x_lead_put_insert",
            [e, b"a\x1b0xpiZ\r"].concat(),
            b"\xa9Z\xc3a",
            0,
        ),
        (
            "x_cont_put",
            [e, b"a\x1b0f", &a9, b"xp\r"].concat(),
            b"\xc3a\xa9",
            0,
        ),
        ("X_lead_put", [e, b"a\x1b0Xp\r"].concat(), b"\xc3\xa9a", 2),
        ("s_lead_put", [e, b"a\x1b0spZ\r"].concat(), b"pZ\xa9a", 0),
        ("x_lead_dot", [e, b"a\x1b0x.\r"].concat(), b"a", 0),
    ];
    let batched = cases
        .iter()
        .map(|(context, keys, expected, bells)| BatchedEditingCase {
            context,
            keys: keys.clone(),
            expected,
            expected_bells: Some(*bells),
        })
        .collect::<Vec<_>>();
    // `X` at column zero leaves the put register empty only in a fresh read.
    let split = batched
        .iter()
        .position(|case| case.context == "X_lead_put")
        .expect("X_lead_put case present");
    let (early, late) = batched.split_at(split);
    let cwd = std::path::Path::new("/");
    assert_batched_editing_cases(cwd, rc, &env, early);
    assert_batched_editing_cases(cwd, rc, &env, late);
}

/// A `b`/`h`/arrow motion that cannot move rings once and leaves the line
/// unchanged; empty-line `$` and `x` are silent. A motion that does reach a
/// byte applies the operator normally, even at the last character.
#[test]
fn bash_and_sushline_vi_blocked_operator_motions() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C")];
    for (desc, keys, expected, bells) in [
        (
            "backward_word_at_start",
            b"abc\x1b0db\r".to_vec(),
            Some("abc"),
            1,
        ),
        (
            "backward_char_at_start",
            b"abc\x1b0dh\r".to_vec(),
            Some("abc"),
            1,
        ),
        (
            "forward_char_at_end",
            b"abc\x1bdl\r".to_vec(),
            Some("ab"),
            0,
        ),
        ("end_at_end", b"abc\x1bd$\r".to_vec(), Some("ab"), 0),
        (
            "beginning_at_start",
            b"abc\x1b0d0\r".to_vec(),
            Some("abc"),
            0,
        ),
        (
            "backward_word_after_move",
            b"abc\x1b0hdb\r".to_vec(),
            Some("abc"),
            2,
        ),
        (
            "left_arrow_at_start",
            b"abc\x1b0d\x1b[D\r".to_vec(),
            Some("abc"),
            1,
        ),
        (
            "right_arrow_at_end",
            b"abc\x1bd\x1b[C\r".to_vec(),
            Some("abc"),
            1,
        ),
        ("empty_backward_word", b"\x1bdb\r".to_vec(), Some(""), 1),
        ("empty_backward_char", b"\x1bdh\r".to_vec(), Some(""), 1),
        ("empty_end", b"\x1bd$\r".to_vec(), Some(""), 0),
        ("empty_delete_char", b"\x1bdx\r".to_vec(), Some(""), 0),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, &env);
        let sush = run_sushline_harness_with_inputrc_and_env(&keys, rc, &env);
        assert_eq!(
            accepted_line(&bash),
            expected.map(str::to_owned),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_line(&sush),
            accepted_line(&bash),
            "{desc}: bash={bash}\nsushline={sush}"
        );
        assert_eq!(
            bell_count(&sush),
            bell_count(&bash),
            "{desc}: bash={bash}\nsushline={sush}"
        );
    }
}

/// Vi replace mode (`R`) overwrites one raw byte per printable key when byte
/// motion is in effect, so replacing the lead or continuation byte of a
/// multibyte scalar leaves the other byte intact. Control and single-byte
/// quoted keys are inserted, while a quoted multibyte key inserts its lead
/// byte and overwrites raw bytes with its continuation bytes, as in GNU.
#[test]
fn bash_and_sushline_byte_oriented_vi_overwrite_mode() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let a = "\u{3042}".as_bytes();
    let c3 = [0xc3u8];
    let a9 = [0xa9u8];
    let mut contexts = Vec::new();
    let mut rows = Vec::new();
    for (label, start, cases) in [
        (
            "lead",
            &c3[..],
            vec![
                ("printable", b"RZ\x1b\r".to_vec(), &b"Z\xa9bc:d"[..], 1),
                ("two_printable", b"RZY\x1b\r".to_vec(), &b"ZYbc:d"[..], 1),
                ("counted", b"3RZ\x1b\r".to_vec(), &b"Z\xa9bc:d"[..], 1),
                (
                    "control",
                    b"R\x01\x1b\r".to_vec(),
                    &b"\x01\xc3\xa9bc:d"[..],
                    1,
                ),
                (
                    "multibyte_replacement",
                    [b"R".as_slice(), e, b"\x1b\r"].concat(),
                    &b"\xc3\xa9bc:d"[..],
                    1,
                ),
                (
                    "quoted_control",
                    b"R\x16\x01\x1b\r".to_vec(),
                    &b"\x01\xc3\xa9bc:d"[..],
                    1,
                ),
                (
                    "quoted_printable",
                    b"R\x16Z\x1b\r".to_vec(),
                    &b"Z\xc3\xa9bc:d"[..],
                    1,
                ),
                (
                    "quoted_multibyte",
                    [b"R\x16".as_slice(), e, b"\x1b\r"].concat(),
                    &b"\xc3\xa9\xa9bc:d"[..],
                    1,
                ),
                (
                    "quoted_three_byte",
                    [b"R\x16".as_slice(), a, b"\x1b\r"].concat(),
                    &b"\xe3\x81\x82bc:d"[..],
                    1,
                ),
            ],
        ),
        (
            "cont",
            &a9[..],
            vec![
                ("printable", b"RZ\x1b\r".to_vec(), &b"\xc3Zbc:d"[..], 0),
                ("two_printable", b"RZY\x1b\r".to_vec(), &b"\xc3ZYc:d"[..], 0),
                ("counted", b"3RZ\x1b\r".to_vec(), &b"\xc3Zbc:d"[..], 0),
                (
                    "control",
                    b"R\x01\x1b\r".to_vec(),
                    &b"\xc3\x01\xa9bc:d"[..],
                    0,
                ),
                (
                    "multibyte_replacement",
                    [b"R".as_slice(), e, b"\x1b\r"].concat(),
                    &b"\xc3\xc3\xa9c:d"[..],
                    0,
                ),
                (
                    "quoted_control",
                    b"R\x16\x01\x1b\r".to_vec(),
                    &b"\xc3\x01\xa9bc:d"[..],
                    0,
                ),
                (
                    "quoted_printable",
                    b"R\x16Z\x1b\r".to_vec(),
                    &b"\xc3Z\xa9bc:d"[..],
                    0,
                ),
                (
                    "quoted_multibyte",
                    [b"R\x16".as_slice(), e, b"\x1b\r"].concat(),
                    &b"\xc3\xc3\xa9bc:d"[..],
                    0,
                ),
                (
                    "quoted_three_byte",
                    [b"R\x16".as_slice(), a, b"\x1b\r"].concat(),
                    &b"\xc3\xe3\x81\x82c:d"[..],
                    0,
                ),
            ],
        ),
    ] {
        for (desc, tail, expected, bells) in cases {
            let mut keys = [e, b"bc:d\x1b0f".as_slice()].concat();
            keys.extend_from_slice(start);
            keys.extend(tail);
            contexts.push(format!("{label} {desc}"));
            rows.push((keys, expected, bells));
        }
    }
    let batched = contexts
        .iter()
        .zip(rows)
        .map(|(context, (keys, expected, bells))| BatchedEditingCase {
            context,
            keys,
            expected,
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}

/// Dot after an operator whose motion spanned no text repeats that motion,
/// not the change from before it. A ringing motion (`b`, `h`) rings again and
/// a silent one (`0`) stays silent; the line is unchanged either way. An
/// operator cancelled by an unbound key keeps GNU's blank-appending redo.
#[test]
fn bash_and_sushline_vi_redo_after_blocked_motion() {
    let rc = "set editing-mode vi\n";
    let env = [("LC_ALL", "C")];
    for (desc, keys, expected, bells) in [
        ("backward_word", b"abc\x1b0db.\r".to_vec(), "abc", 2),
        ("backward_char", b"abc\x1b0dh.\r".to_vec(), "abc", 2),
        ("beginning_of_line", b"abc\x1b0d0.\r".to_vec(), "abc", 0),
        (
            "repeated_backward_word",
            b"abc\x1b0db..\r".to_vec(),
            "abc",
            3,
        ),
        (
            "repeated_backward_char",
            b"abc\x1b0dh..\r".to_vec(),
            "abc",
            3,
        ),
        ("empty_backward_word", b"\x1bdb.\r".to_vec(), "", 2),
        ("empty_backward_char", b"\x1bdh.\r".to_vec(), "", 2),
        ("cancelled_operator", b"abc\x1b0dq.\r".to_vec(), "abc ", 1),
        ("following_motion", b"abc\x1b0dbl\r".to_vec(), "abc", 1),
        ("following_delete", b"abc\x1b0dbx\r".to_vec(), "bc", 1),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, &env);
        let sush = run_sushline_harness_with_inputrc_and_env(&keys, rc, &env);
        assert_eq!(
            accepted_line(&bash),
            Some(expected.to_owned()),
            "{desc}: {bash}"
        );
        assert_eq!(bell_count(&bash), bells, "{desc}: {bash}");
        assert_eq!(
            accepted_line(&sush),
            accepted_line(&bash),
            "{desc}: bash={bash}\nsushline={sush}"
        );
        assert_eq!(
            bell_count(&sush),
            bell_count(&bash),
            "{desc}: bash={bash}\nsushline={sush}"
        );
    }
}

/// In bytewise vi replace mode a raw high replacement key overwrites the
/// single raw byte at point, just like an ASCII key. The accepted bytes keep
/// the byte that was not overwritten, whether that is the continuation byte
/// after replacing the lead or the lead byte after replacing the continuation.
#[test]
fn bash_and_sushline_byte_oriented_vi_raw_replacement_keys() {
    let rc = BYTE_ORIENTED_VI_INPUTRC;
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    let mut contexts = Vec::new();
    let mut rows = Vec::new();
    for (label, start, cases) in [
        (
            "lead",
            0xc3u8,
            vec![
                ("lead_byte", 0xc3u8, b"\xc3\xa9bc:d" as &[u8], 1),
                ("continuation_byte", 0xa9u8, b"\xa9\xa9bc:d" as &[u8], 1),
                ("other_lead", 0xe3u8, b"\xe3\xa9bc:d", 1),
                ("invalid_byte", 0xffu8, b"\xff\xa9bc:d", 1),
                ("ascii", b'Z', b"Z\xa9bc:d", 1),
            ],
        ),
        (
            "continuation",
            0xa9u8,
            vec![
                ("lead_byte", 0xc3u8, b"\xc3\xc3bc:d", 0),
                ("continuation_byte", 0xa9u8, b"\xc3\xa9bc:d", 0),
                ("other_lead", 0xe3u8, b"\xc3\xe3bc:d", 0),
                ("invalid_byte", 0xffu8, b"\xc3\xffbc:d", 0),
                ("ascii", b'Z', b"\xc3Zbc:d", 0),
            ],
        ),
    ] {
        for (desc, key, expected, bells) in cases {
            let mut keys = [e, b"bc:d\x1b0f".as_slice()].concat();
            keys.extend([start, b'R', key, 0x1b, b'\r']);
            contexts.push(format!("{label} {desc}"));
            rows.push((keys, expected, bells));
        }
    }
    let batched = contexts
        .iter()
        .zip(rows)
        .map(|(context, (keys, expected, bells))| BatchedEditingCase {
            context,
            keys,
            expected,
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), rc, &env, &batched);
}
