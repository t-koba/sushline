use super::*;

#[test]
fn bash_and_sushline_byte_oriented_delete_char_removes_one_byte() {
    let byte_rc = concat!(
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n",
    );
    let utf8_rc = concat!(
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented off\n",
    );
    let byte_cwd = tempfile::tempdir().expect("temp byte-oriented cwd");
    let byte_home_path = byte_cwd.path().to_string_lossy().into_owned();
    let byte_env = [("HOME", byte_home_path.as_str()), ("LC_ALL", "C.UTF-8")];
    let byte_cases = [
        BatchedEditingCase {
            context: "byte-oriented delete-char removes one raw byte",
            keys: b"\xc3\xa4b\x01\x04\r".to_vec(),
            expected: b"\xa4b",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "byte-oriented backward delete removes one raw byte",
            keys: b"\xc3\xa4b\x01\x06\x7f\r".to_vec(),
            expected: b"\xa4b",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "byte-oriented counted delete forward",
            keys: b"\xc3\xa4bc\x01\x1b2\x04\r".to_vec(),
            expected: b"bc",
            expected_bells: Some(0),
        },
        BatchedEditingCase {
            context: "byte-oriented counted delete backward",
            keys: b"\xc3\xa4bc\x01\x06\x06\x1b2\x7f\r".to_vec(),
            expected: b"bc",
            expected_bells: Some(0),
        },
    ];
    assert_batched_editing_cases(byte_cwd.path(), byte_rc, &byte_env, &byte_cases);

    let utf8_cwd = tempfile::tempdir().expect("temp UTF-8 cwd");
    let utf8_home_path = utf8_cwd.path().to_string_lossy().into_owned();
    let utf8_env = [("HOME", utf8_home_path.as_str()), ("LC_ALL", "C.UTF-8")];
    let utf8_cases = [BatchedEditingCase {
        context: "UTF-8 delete-char removes the whole character",
        keys: b"\xc3\xa4b\x01\x04\r".to_vec(),
        expected: b"b",
        expected_bells: Some(0),
    }];
    assert_batched_editing_cases(utf8_cwd.path(), utf8_rc, &utf8_env, &utf8_cases);
}

#[test]
fn bash_and_sushline_byte_oriented_transpose_chars_is_bytewise() {
    // With byte-oriented on, GNU swaps the final two raw bytes of `aä`;
    // UTF-8 mode keeps the two characters intact in both editors.
    let keys = b"a\xc3\xa4\x18\x01\r";
    let byte_rc = concat!(
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n",
        "\"\\C-x\\C-a\": transpose-chars\n"
    );
    let utf8_rc = concat!(
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "\"\\C-x\\C-a\": transpose-chars\n"
    );
    let utf8_cwd = tempfile::tempdir().expect("temp UTF-8 cwd");
    let utf8_home_path = utf8_cwd.path().to_string_lossy().into_owned();
    let utf8_env = [("HOME", utf8_home_path.as_str()), ("LC_ALL", "C.UTF-8")];
    let utf8_cases = [BatchedEditingCase {
        context: "UTF-8 transpose-chars",
        keys: keys.to_vec(),
        expected: b"\xc3\xa4\x61",
        expected_bells: Some(0),
    }];
    assert_batched_editing_cases(utf8_cwd.path(), utf8_rc, &utf8_env, &utf8_cases);

    // GNU takes the left unit one raw byte back but keeps character-aware
    // right boundaries, so a point at the start of a multibyte character
    // still swaps the whole following character.
    let byte_cwd = tempfile::tempdir().expect("temp byte-oriented cwd");
    let byte_home_path = byte_cwd.path().to_string_lossy().into_owned();
    let byte_env = [("HOME", byte_home_path.as_str()), ("LC_ALL", "C.UTF-8")];
    let mut byte_cases = vec![BatchedEditingCase {
        context: "byte-oriented transpose-chars",
        keys: keys.to_vec(),
        expected: b"\x61\xa4\xc3",
        expected_bells: Some(0),
    }];
    for (context, keys, expected) in [
        (
            "point at ASCII and multibyte boundary",
            b"a\xc3\xa4b\x01\x06\x18\x01\r".as_slice(),
            b"\xc3\xa4ab".as_slice(),
        ),
        (
            "counted from ASCII and multibyte boundary",
            b"a\xc3\xa4bc\x01\x06\x1b2\x18\x01\r".as_slice(),
            b"\xc3\xa4\x62ac".as_slice(),
        ),
        (
            "point inside multibyte character",
            b"a\xc3\xa4b\x01\x06\x06\x18\x01\r".as_slice(),
            b"a\xa4\xc3b".as_slice(),
        ),
        (
            "point after multibyte character",
            b"a\xc3\xa4b\x01\x06\x06\x06\x18\x01\r".as_slice(),
            b"a\xc3\x62\xa4".as_slice(),
        ),
    ] {
        byte_cases.push(BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected,
            expected_bells: Some(0),
        });
    }
    // Zero-width combining marks do not satisfy GNU's forward count, while
    // a point inside such a scalar ends at its next byte boundary.
    for (line, expected) in [
        ("e\u{301}b", b"\xcc\x81\x62\x65".as_slice()),
        ("a\u{301}b", b"\xcc\x81\x62\x61".as_slice()),
        ("\u{301}ab", b"\x81\xcc\x61\x62".as_slice()),
        ("e\u{301}\u{302}b", b"\xcc\x81\xcc\x82\x62\x65".as_slice()),
    ] {
        byte_cases.push(BatchedEditingCase {
            context: "combining-mark boundary",
            keys: format!("{line}\x01\x06\x18\x01\r").into_bytes(),
            expected,
            expected_bells: Some(0),
        });
    }
    // Control scalars satisfy GNU's forward count despite zero render width.
    // The byte is quoted-inserted so the terminal does not act on it.
    for (context, keys, expected) in [
        (
            "tab",
            b"e\x16\x09b\x01\x06\x18\x01\r".as_slice(),
            b"\x09eb".as_slice(),
        ),
        (
            "backspace",
            b"e\x16\x08b\x01\x06\x18\x01\r".as_slice(),
            b"\x08eb".as_slice(),
        ),
        (
            "delete",
            b"e\x16\x7fb\x01\x06\x18\x01\r".as_slice(),
            b"\x7feb".as_slice(),
        ),
        (
            "NEL",
            b"e\x16\xc2\x85b\x01\x06\x18\x01\r".as_slice(),
            b"\xc2\x85eb".as_slice(),
        ),
    ] {
        byte_cases.push(BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected,
            expected_bells: Some(0),
        });
    }
    assert_batched_editing_cases(byte_cwd.path(), byte_rc, &byte_env, &byte_cases);
}

#[test]
fn word_case_uses_one_to_one_unicode_mapping() {
    let inputrc = "set editing-mode emacs\nset input-meta on\nset convert-meta off\n\"\\C-a\": beginning-of-line\n\"\\C-xu\": upcase-word\n\"\\C-xd\": downcase-word\n\"\\C-xc\": capitalize-word\n\"\\C-m\": accept-line\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let cases = [
        ("ascii upcase", &b"stra\x01\x18u\r"[..], &b"STRA"[..]),
        (
            "sharp s upcase",
            &b"stra\xc3\x9fe\x01\x18u\r"[..],
            &b"STRA\xc3\x9fE"[..],
        ),
        (
            "leading sharp s upcase",
            &b"\xc3\x9fa\x01\x18u\r"[..],
            &b"\xc3\x9fA"[..],
        ),
        (
            "dotted I downcase",
            &b"\xc4\xb0STANBUL\x01\x18d\r"[..],
            &b"istanbul"[..],
        ),
        (
            "trailing dotted I downcase",
            &b"a\xc4\xb0\x01\x18d\r"[..],
            &b"ai"[..],
        ),
        (
            "leading sharp s capitalize",
            &b"\xc3\x9fa\x01\x18c\r"[..],
            &b"\xc3\x9fa"[..],
        ),
        (
            "trailing dotted I capitalize",
            &b"a\xc4\xb0\x01\x18c\r"[..],
            &b"Ai"[..],
        ),
        (
            "lambda upcase",
            &b"\xc6\x9b\x01\x18u\r"[..],
            &b"\xc6\x9b"[..],
        ),
        (
            "gamma capitalize",
            &b"\xc7\xa4\x01\x18c\r"[..],
            &b"\xc7\xa4"[..],
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context,
            keys: keys.to_vec(),
            expected,
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &env, &batched);
}

#[test]
fn greek_ypogegrammeni_upcase_matches_gnu() {
    let inputrc = "set editing-mode vi\nset input-meta on\nset convert-meta off\n\"\\C-a\": beginning-of-line\n\"\\C-xu\": upcase-word\n\"\\C-m\": accept-line\n";
    let env = [("LC_ALL", "C.UTF-8")];
    let mut pairs = Vec::new();
    for (start, end) in [(0x1F80, 0x1F87), (0x1F90, 0x1F97), (0x1FA0, 0x1FA7)] {
        for scalar in start..=end {
            pairs.push((scalar, scalar + 8));
        }
    }
    pairs.extend([(0x1FB3, 0x1FBC), (0x1FC3, 0x1FCC), (0x1FF3, 0x1FFC)]);
    let mut rows = Vec::new();
    for (input, expected) in pairs {
        let input = char::from_u32(input).unwrap();
        let expected = char::from_u32(expected).unwrap();
        let mut keys = input.to_string().into_bytes();
        keys.extend_from_slice(&[0x01, 0x18, b'u', b'\r']);
        rows.push((
            format!("greek ypogegrammeni upcase U+{:04X}", input as u32),
            keys,
            expected.to_string().into_bytes(),
        ));
    }
    let batched = rows
        .iter()
        .map(|(context, keys, expected)| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.clone(),
            expected: expected.as_slice(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &env, &batched);
}

#[test]
fn bash_and_sushline_vi_match_scan_and_failure_bells() {
    let rc = "set editing-mode vi\nset bell-style audible\nset enable-bracketed-paste off\n";
    let byte_rc = "set editing-mode vi\nset bell-style audible\nset enable-bracketed-paste off\nset byte-oriented on\n";
    for (keys, expected, bells) in [
        (&b"(abc\x1b0%iX\r"[..], "X(abc", 1),
        (&b"a(bc)\x1b0%iX\r"[..], "a(bcX)", 0),
        (&b"a(b\x1b0%iX\r"[..], "aX(b", 1),
        (&b"abc)\x1b0%iX\r"[..], "Xabc)", 1),
        (&b"(abc)\x1b0%iX\r"[..], "(abcX)", 0),
        (&b"a{b}c\x1b0%iX\r"[..], "a{bX}c", 0),
        (&b"a[b\x1b0%iX\r"[..], "aX[b", 1),
        (&b"abc\x1b0%iX\r"[..], "Xabc", 2),
        (&b"\x1b0%iX\r"[..], "X", 2),
        (&b"a\x1b0%iX\r"[..], "Xa", 2),
        (&b"abc)\x1b$%iX\r"[..], "abcX)", 1),
        (&b"a(b\x1b$%iX\r"[..], "a(Xb", 2),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(keys, rc, &[("LC_ALL", "C.UTF-8")]);
        let sush = run_sushline_harness_with_inputrc_and_env(keys, rc, &[("LC_ALL", "C.UTF-8")]);
        for (name, output) in [("bash", &bash), ("sushline", &sush)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{name} keys={keys:?}"
            );
            assert_eq!(bell_count(output), bells, "{name} keys={keys:?}");
        }
    }
    for (desc, config, env, bells) in [
        ("C locale", rc, &[("LC_ALL", "C")][..], 1),
        ("byte-oriented", byte_rc, &[("LC_ALL", "C.UTF-8")][..], 1),
    ] {
        for (keys, expected) in [(&b"abc\x1b0%iX\r"[..], "Xabc"), (&b"\x1b0%iX\r"[..], "X")] {
            let bash = run_bash_readline_with_inputrc_file_and_env(keys, config, env);
            let sush = run_sushline_harness_with_inputrc_and_env(keys, config, env);
            for (name, output) in [("bash", &bash), ("sushline", &sush)] {
                assert_eq!(
                    accepted_line(output).as_deref(),
                    Some(expected),
                    "{desc} {name} keys={keys:?}"
                );
                assert_eq!(bell_count(output), bells, "{desc} {name} keys={keys:?}");
            }
        }
    }
}

#[test]
fn bash_and_sushline_vi_first_print_trims_ascii_whitespace_only() {
    let rc = "set editing-mode vi\nset input-meta on\nset convert-meta off\n";
    let byte_rc = format!("{rc}set byte-oriented on\n");
    for (desc, config, env, keys, expected) in [
        (
            "nonbreaking space",
            rc,
            &[("LC_ALL", "C.UTF-8")][..],
            &b" \xc2\xa0ab\x1b^iX\r"[..],
            " X\u{a0}ab",
        ),
        (
            "ASCII space control",
            rc,
            &[("LC_ALL", "C.UTF-8")][..],
            &b"  ab\x1b^iX\r"[..],
            "  Xab",
        ),
        (
            "em space",
            rc,
            &[("LC_ALL", "C.UTF-8")][..],
            &b"\xe2\x80\x83ab\x1b^iX\r"[..],
            "X\u{2003}ab",
        ),
        (
            "C locale",
            rc,
            &[("LC_ALL", "C")][..],
            &b" \xc2\xa0ab\x1b^iX\r"[..],
            " X\u{a0}ab",
        ),
        (
            "byte-oriented",
            byte_rc.as_str(),
            &[("LC_ALL", "C.UTF-8")][..],
            &b" \xc2\xa0ab\x1b^iX\r"[..],
            " X\u{a0}ab",
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(keys, config, env);
        let sush = run_sushline_harness_with_inputrc_and_env(keys, config, env);
        for (name, output) in [("bash", &bash), ("sushline", &sush)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{desc} {name} keys={keys:?}"
            );
            assert_eq!(bell_count(output), 0, "{desc} {name} keys={keys:?}");
        }
    }
}
