use super::*;

/// Backspace inside vi replace mode restores the byte that was overwritten
/// and steps back, instead of inserting a space. At the start of the replace
/// region it rings and leaves the line alone. The same rule holds for raw
/// bytes of a multibyte character in bytewise mode and for whole characters
/// in UTF-8 mode.
#[test]
fn bash_and_sushline_vi_overstrike_backspace_restores_overwritten_bytes() {
    let bytewise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let charwise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n"
    );
    let c = [("LC_ALL", "C")];
    let utf8 = [("LC_ALL", "C.UTF-8")];
    let e = "\u{e9}".as_bytes();
    for (desc, keys, expected, bells, rc, env) in [
        (
            "ascii_start",
            b"abcdef\x1b0fZRXY\x7f\x1b\r".to_vec(),
            "Xbcdef",
            1,
            bytewise_rc,
            &c[..],
        ),
        (
            "ascii_middle",
            b"abcdef\x1b0fcRXY\x7f\x1b\r".to_vec(),
            "abXdef",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "ascii_twice",
            b"abcdef\x1b0fcRXY\x7f\x7f\x1b\r".to_vec(),
            "abcdef",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "ascii_at_start_of_replace",
            b"abcdef\x1b0fcR\x7f\x1b\r".to_vec(),
            "abcdef",
            1,
            bytewise_rc,
            &c[..],
        ),
        (
            "ascii_ctrl_h",
            b"abcdef\x1b0fcRXY\x08Z\x1b\r".to_vec(),
            "abXZef",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "multibyte_lead",
            [e, b"bc:d\x1b0f".as_slice(), &[0xc3], b"RXY\x7f\x1b\r"].concat(),
            "X\u{fffd}bc:d",
            1,
            bytewise_rc,
            &c[..],
        ),
        (
            "multibyte_lead_twice",
            [e, b"bc:d\x1b0f".as_slice(), &[0xc3], b"RXY\x7f\x7f\x1b\r"].concat(),
            "\u{e9}bc:d",
            1,
            bytewise_rc,
            &c[..],
        ),
        (
            "multibyte_continuation",
            [e, b"bc:d\x1b0f".as_slice(), &[0xa9], b"RXY\x7fZ\x1b\r"].concat(),
            "\u{fffd}XZc:d",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "charwise_middle",
            b"abcdef\x1b0fcRXY\x7f\x1b\r".to_vec(),
            "abXdef",
            0,
            charwise_rc,
            &utf8[..],
        ),
        (
            "charwise_at_start_of_replace",
            b"abcdef\x1b0fcR\x7f\x1b\r".to_vec(),
            "abcdef",
            1,
            charwise_rc,
            &utf8[..],
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, env);
        let sushline = run_sushline_harness_with_inputrc_and_env(&keys, rc, env);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

/// An overwrite that writes the same raw byte leaves the bytes unchanged, but
/// GNU still records an undo entry: the following `u` is silent. Marking the
/// pending insert run as a no-op preserves one entry without splitting a later
/// real change into two.
#[test]
fn bash_and_sushline_byte_overwrite_identical_byte_undo() {
    let rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let env = [("LC_ALL", "C")];
    let e = "\u{e9}".as_bytes();
    for (desc, target, tail, bells) in [
        ("lead", 0xc3u8, b"R\xc3\x1bu".as_slice(), 1),
        ("continuation", 0xa9u8, b"R\xa9\x1bu".as_slice(), 0),
        (
            "lead_paste",
            0xc3u8,
            b"R\x1b[200~\xc3\x1b[201~\x1bu".as_slice(),
            1,
        ),
        (
            "continuation_paste",
            0xa9u8,
            b"R\x1b[200~\xa9\x1b[201~\x1bu".as_slice(),
            0,
        ),
        ("different_byte", 0xc3u8, b"R\xe3\x1bu".as_slice(), 1),
        (
            "two_identical_bytes",
            0xc3u8,
            b"R\xc3\xc3\x1bu".as_slice(),
            1,
        ),
    ] {
        let mut keys = [e, b"bc:d\x1b0f".as_slice()].concat();
        keys.extend_from_slice(&[target]);
        keys.extend_from_slice(tail);
        keys.extend_from_slice(b"\r");
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(&keys, rc, &env);
        assert_bash_sushline_line_and_bells(desc, "\u{e9}bc:d", bells, &bash, &sushline);
    }

    let utf8 = [("LC_ALL", "C.UTF-8")];
    for (desc, tail, bells) in [
        ("identical_multibyte", b"R\xc3\xa9\x1bu".as_slice(), 0),
        ("different_multibyte", b"R\xc3\xa8\x1bu".as_slice(), 0),
        ("no_replacement", b"\x1bu".as_slice(), 1),
    ] {
        let mut keys = [e, b"bc:d\x1b0".as_slice()].concat();
        keys.extend_from_slice(tail);
        keys.extend_from_slice(b"\r");
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, &utf8);
        let sushline = run_sushline_harness_with_inputrc_and_env(&keys, rc, &utf8);
        assert_bash_sushline_line_and_bells(desc, "\u{e9}bc:d", bells, &bash, &sushline);
    }
}

/// Backspace in vi replace mode undoes the last typed unit, not an offset into
/// the line as it stood when `R` began. Appended bytes are deleted silently,
/// and a replacement that changes byte length is removed in full before the
/// original bytes are restored; another backspace then rings. In bytewise mode
/// each raw byte of a multibyte key is its own replace step.
#[test]
fn bash_and_sushline_vi_overstrike_backspace_tracks_typed_units() {
    let bytewise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n",
        "set byte-oriented on\n"
    );
    let charwise_rc = concat!(
        "set editing-mode vi\n",
        "set input-meta on\n",
        "set output-meta on\n",
        "set convert-meta off\n"
    );
    let c = [("LC_ALL", "C")];
    let utf8 = [("LC_ALL", "C.UTF-8")];
    let euro = "\u{20ac}".as_bytes();
    for (desc, keys, expected, bells, rc, env) in [
        (
            "appended",
            b"abc\x1bRX Y\x7f\x1b\r".to_vec(),
            "abX ",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "appended_twice",
            b"abc\x1bRXY\x7f\x7f\x1b\r".to_vec(),
            "abc",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "ctrl_h",
            b"abc\x1bRXY\x08\x1b\r".to_vec(),
            "abX",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "wide_char",
            [b"abc\x1b0fbR".as_slice(), euro, b"\x7f\x1b\r"].concat(),
            "abc",
            0,
            charwise_rc,
            &utf8[..],
        ),
        (
            "wide_char_twice",
            [b"abc\x1b0fbR".as_slice(), euro, b"\x7f\x7f\x1b\r"].concat(),
            "abc",
            1,
            charwise_rc,
            &utf8[..],
        ),
        (
            "wide_char_then_insert",
            [b"abc\x1b0fbR".as_slice(), euro, b"\x7fX\x1b\r"].concat(),
            "aXc",
            0,
            charwise_rc,
            &utf8[..],
        ),
        (
            "bytewise_wide_char",
            [b"abc\x1b0fbR".as_slice(), euro, b"\x7f\x1b\r"].concat(),
            "a\u{fffd}",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "bytewise_wide_char_twice",
            [b"abc\x1b0fbR".as_slice(), euro, b"\x7f\x7f\x1b\r"].concat(),
            "a\u{fffd}c",
            0,
            bytewise_rc,
            &c[..],
        ),
        (
            "combining_mark",
            "e\u{301}x\x1b0RX\x7f\x1b\r".as_bytes().to_vec(),
            "e\u{301}x",
            0,
            charwise_rc,
            &utf8[..],
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(&keys, rc, env);
        let sushline = run_sushline_harness_with_inputrc_and_env(&keys, rc, env);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

/// CSI and SS3 arrows do not move the point inside vi replace mode. GNU
/// dispatches the ESC immediately as vi-movement-mode, so the following `[`
/// or `O` is an unbound command-mode key and the final letter runs as a vi
/// command (`D`, `C`, `A` or `B`). The replace-mode ESC also steps back onto
/// the last replaced character before command mode begins.
#[test]
fn bash_and_sushline_vi_replace_mode_arrow_sequences_end_replace_mode() {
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
    for (desc, keys, expected, bells, rc) in [
        (
            "csi_left",
            b"abc\x1bRXY\x1b[DZ\x1b\r".as_slice(),
            "abX",
            2,
            charwise_rc,
        ),
        (
            "csi_right",
            b"abc\x1bRXY\x1b[CZ\x1b\r".as_slice(),
            "abXZ",
            1,
            charwise_rc,
        ),
        (
            "csi_up",
            b"abc\x1bRXY\x1b[AZ\x1b\r".as_slice(),
            "abXYZ",
            1,
            charwise_rc,
        ),
        (
            "csi_down",
            b"abc\x1bRXY\x1b[BZ\x1b\r".as_slice(),
            "abXY",
            2,
            charwise_rc,
        ),
        (
            "ss3_left",
            b"abc\x1bRXY\x1bODZ\x1b\r".as_slice(),
            "abX",
            2,
            charwise_rc,
        ),
        (
            "after_one_replacement",
            b"abc\x1bRX\x1b[DZ\x1b\r".as_slice(),
            "ab",
            2,
            charwise_rc,
        ),
        (
            "immediately_after_r",
            b"abc\x1bR\x1b[DZ\x1b\r".as_slice(),
            "a",
            2,
            charwise_rc,
        ),
        (
            "two_csi_lefts",
            b"abc\x1bRXY\x1b[D\x1b[DZ\x1b\r".as_slice(),
            "abX",
            2,
            charwise_rc,
        ),
        (
            "bytewise_csi_left",
            b"abc\x1bRXY\x1b[DZ\x1b\r".as_slice(),
            "abX",
            2,
            bytewise_rc,
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_env(keys, rc, &env);
        let sushline = run_sushline_harness_with_inputrc_and_env(keys, rc, &env);
        assert_bash_sushline_line_and_bells(desc, expected, bells, &bash, &sushline);
    }
}

/// Control bytes and quoted single bytes typed in vi replace mode insert
/// without displacing the text at point. Backspace rings at the replace origin
/// while no printable step exists; after printable steps GNU removes the
/// trailing inserted bytes and restores overwritten bytes with its undo
/// grouping.
#[test]
fn bash_and_sushline_vi_replace_inserts_control_and_quoted_bytes() {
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
    let euro = "\u{20ac}".as_bytes();
    let cases = [
        (
            "control",
            b"abc\x1b0R\x01\x1b\r".to_vec(),
            "\u{1}abc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "control_backspace",
            b"abc\x1b0R\x01\x7f\x1b\r".to_vec(),
            "\u{1}abc".as_bytes(),
            1,
            charwise_rc,
        ),
        (
            "two_controls_backspace",
            b"abc\x1b0R\x01\x01\x7f\x1b\r".to_vec(),
            "\u{1}\u{1}abc".as_bytes(),
            1,
            charwise_rc,
        ),
        (
            "quoted",
            b"abc\x1b0R\x16X\x1b\r".to_vec(),
            "Xabc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "quoted_backspace",
            b"abc\x1b0R\x16X\x7f\x1b\r".to_vec(),
            "Xabc".as_bytes(),
            1,
            charwise_rc,
        ),
        (
            "quoted_then_printable_backspace",
            b"abc\x1b0R\x16XX\x7f\x1b\r".to_vec(),
            "Xabc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "control_then_printable_backspace",
            b"abc\x1b0R\x01X\x7f\x1b\r".to_vec(),
            "\u{1}abc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "combining_quoted_backspace",
            "e\u{301}x\x1b0R\x16X\x7f\x1b\r".as_bytes().to_vec(),
            "Xe\u{301}x".as_bytes(),
            1,
            charwise_rc,
        ),
        (
            "bytewise_control_backspace",
            b"abc\x1b0R\x01\x7f\x1b\r".to_vec(),
            "\u{1}abc".as_bytes(),
            1,
            bytewise_rc,
        ),
        (
            "bytewise_quoted_backspace",
            b"abc\x1b0R\x16X\x7f\x1b\r".to_vec(),
            "Xabc".as_bytes(),
            1,
            bytewise_rc,
        ),
        (
            "bytewise_quoted_high",
            [b"abc\x1b0R\x16\xc3\x7f\x1b\r".as_slice()].concat(),
            b"\xc3abc".as_slice(),
            1,
            bytewise_rc,
        ),
        (
            "bytewise_quoted_multibyte",
            [b"abc\x1b0R\x16".as_slice(), euro, b"\x7f\x1b\r"].concat(),
            b"\xe2\x82bc".as_slice(),
            0,
            bytewise_rc,
        ),
        (
            "one_printable_control_backspace",
            b"abc\x1b0RX\x01\x7f\x1b\r".to_vec(),
            "abc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "two_printable_control_backspace",
            b"abc\x1b0RXY\x01\x7f\x1b\r".to_vec(),
            "XYc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "two_printable_control_backspace_twice",
            b"abc\x1b0RXY\x01\x7f\x7f\x1b\r".to_vec(),
            "abc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "three_printable_control_backspace",
            b"abc\x1b0RXYZ\x01\x7f\x7f\x7f\x1b\r".to_vec(),
            "abc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "four_printable_control_backspace_once",
            b"abcdef\x1b0RWXYZ\x01\x7f\x1b\r".to_vec(),
            "WXYZef".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "four_printable_control_backspace_twice",
            b"abcdef\x1b0RWXYZ\x01\x7f\x7f\x1b\r".to_vec(),
            "WXYdef".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "four_printable_control_backspace_thrice",
            b"abcdef\x1b0RWXYZ\x01\x7f\x7f\x7f\x1b\r".to_vec(),
            "WXcdef".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "four_printable_control_backspace_four",
            b"abcdef\x1b0RWXYZ\x01\x7f\x7f\x7f\x7f\x1b\r".to_vec(),
            "abcdef".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "one_printable_quoted_backspace",
            b"abc\x1b0RX\x16Z\x7f\x1b\r".to_vec(),
            "abc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "two_printable_quoted_backspace",
            b"abc\x1b0RXY\x16Z\x7f\x1b\r".to_vec(),
            "XYc".as_bytes(),
            0,
            charwise_rc,
        ),
        (
            "bytewise_two_printable_control_backspace",
            b"abc\x1b0RXY\x01\x7f\x1b\r".to_vec(),
            "XYc".as_bytes(),
            0,
            bytewise_rc,
        ),
        (
            "bytewise_two_printable_quoted_backspace",
            b"abc\x1b0RXY\x16Z\x7f\x1b\r".to_vec(),
            "XYc".as_bytes(),
            0,
            bytewise_rc,
        ),
    ];
    for inputrc in [charwise_rc, bytewise_rc] {
        let batch = cases
            .iter()
            .filter(|case| case.4 == inputrc)
            .map(|(context, keys, expected, bells, _)| BatchedEditingCase {
                context,
                keys: keys.clone(),
                expected,
                expected_bells: Some(*bells),
            })
            .collect::<Vec<_>>();
        let cwd = std::env::current_dir().expect("current directory");
        assert_batched_editing_cases(&cwd, inputrc, &env, &batch);
    }
}
