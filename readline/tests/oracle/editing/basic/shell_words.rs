//! Shell-word motion, kill, and transpose compatibility cases.

use super::*;

#[test]
fn bash_readline_and_sushline_accept_same_named_command_word_motion() {
    let keys = b"one two/three\x18\x01X\r";
    let inputrc = r#""\C-x\C-a": shell-backward-word"#;
    let bash = run_bash_readline_with_bindings(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_bash_sushline_line("shell-backward-word", "one Xtwo/three", &bash, &sushline);
}

#[test]
fn bash_readline_and_sushline_accept_same_command_word_motion_over_metacharacters() {
    let inputrc = r#""\C-o": shell-forward-word"#;
    let inputrc_dir = tempfile::tempdir().expect("inputrc directory");
    let cwd = std::env::current_dir().expect("current directory");
    let cases = [
        (
            "forward over a metacharacter",
            b"echo foo|bar\x01\x0fX\r".as_slice(),
            "echoX foo|bar",
        ),
        (
            "forward twice across a process substitution",
            b"cat <(echo hi)|wc\x01\x0f\x0fX\r".as_slice(),
            "cat <(echoX hi)|wc",
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected)| BatchedReadCase {
            context,
            bash_keys: keys,
            sushline_keys: keys,
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_read_cases(
        &cwd,
        &inputrc_dir.path().join("inputrc"),
        inputrc,
        &[],
        "",
        BatchedBashCapture::Accepted,
        &batched,
    );
}

#[test]
fn bash_readline_and_sushline_accept_same_shell_kill_word() {
    for (inputrc, keys) in [
        (
            r#""\C-o": shell-kill-word"#,
            b"foo|bar\x01\x0fX\r".as_slice(),
        ),
        (
            "\"\\C-p\": shell-forward-word\n\"\\C-o\": shell-kill-word",
            b"cat <(echo hi)|wc\x01\x10\x0fX\r".as_slice(),
        ),
        (
            "\"\\C-p\": shell-forward-word\n\"\\C-o\": shell-backward-kill-word",
            b"cat <(echo hi)|wc\x01\x10\x10\x0fX\r".as_slice(),
        ),
    ] {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

        assert_eq!(
            accepted_line(&sushline),
            accepted_line(&bash),
            "inputrc={inputrc:?}\nkeys={keys:?}\nbash={bash}\nsushline={sushline}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_shell_transpose_words() {
    let inputrc = r#""\C-o": shell-transpose-words"#;
    let inputrc_dir = tempfile::tempdir().expect("inputrc directory");
    let cwd = std::env::current_dir().expect("current directory");
    let cases = [
        (
            "quoted middle word",
            b"one \"two words\" three\x0f\r".as_slice(),
            "one three \"two words\"",
        ),
        (
            "word after a process substitution",
            b"cat <(echo hi) tail\x0f\r".as_slice(),
            "cat <(echo tail) hi",
        ),
    ];
    let batched = cases
        .into_iter()
        .map(|(context, keys, expected)| BatchedReadCase {
            context,
            bash_keys: keys,
            sushline_keys: keys,
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    assert_batched_read_cases(
        &cwd,
        &inputrc_dir.path().join("inputrc"),
        inputrc,
        &[],
        "",
        BatchedBashCapture::Accepted,
        &batched,
    );
}

#[test]
fn bash_readline_and_sushline_shell_transpose_words_numeric_arguments() {
    // X exposes accepted-line cursor placement; display and bell behavior are
    // not asserted for these numeric fallback-path cases.
    let inputrc = r#""\C-o": shell-transpose-words"#;
    type Case = (&'static str, Option<usize>, &'static [u8], &'static str);
    let cases: &[Case] = &[
        ("interior_plain", Some(3), b"", "two oneX three four"),
        (
            "interior_positive_2",
            Some(3),
            b"\x1b2",
            "three two oneX four",
        ),
        (
            "interior_negative_1",
            Some(3),
            b"\x1b-1",
            "oneX two three four",
        ),
        ("interior_zero", Some(3), b"\x1b0", "oneX two three four"),
        ("eol_plain", None, b"", "one two four threeX"),
        ("eol_positive_2", None, b"\x1b2", "one four three twoX"),
        ("eol_negative_1", None, b"\x1b-1", "one two three fourX"),
        ("eol_zero", None, b"\x1b0", "one two three fourX"),
    ];
    let rows = cases
        .iter()
        .map(|(name, position, argument, expected)| {
            let mut keys = b"one two three four".to_vec();
            if let Some(forward_chars) = position {
                keys.push(0x01);
                keys.extend(std::iter::repeat_n(0x06, *forward_chars));
            }
            keys.extend_from_slice(argument);
            keys.extend_from_slice(b"\x0fX\r");
            (*name, keys, *expected)
        })
        .collect::<Vec<_>>();
    let batched = rows
        .iter()
        .map(|(context, keys, expected)| BatchedReadCase {
            context,
            bash_keys: keys,
            sushline_keys: keys,
            expected: expected.as_bytes(),
            expected_bells: None,
        })
        .collect::<Vec<_>>();
    let inputrc_dir = tempfile::tempdir().expect("inputrc directory");
    let cwd = std::env::current_dir().expect("current directory");
    assert_batched_read_cases(
        &cwd,
        &inputrc_dir.path().join("inputrc"),
        inputrc,
        &[],
        "",
        BatchedBashCapture::Accepted,
        &batched,
    );
}
