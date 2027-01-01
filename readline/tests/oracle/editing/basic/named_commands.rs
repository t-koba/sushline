use super::*;

#[test]
fn bash_readline_and_sushline_accept_same_execute_named_command() {
    let inputrc = r#""\C-o": execute-named-command"#;
    let keys = b"abc\x0fbeginning-of-line\rX\r";
    let bash = run_bash_readline_with_bindings(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_eq!(
        accepted_line(&bash),
        Some("Xabc".to_string()),
        "Bash: {bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabc".to_string()),
        "Sushline: {sushline}"
    );
}

#[test]
fn bash_readline_and_sushline_complete_named_command_names() {
    if !host_carries_measured_release() {
        eprintln!(
            "Named command completion was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let cases = [
        b"abc\x1bxbegin\tline\rX\r".as_slice(),
        b"abc\x1bxbegin line\rX\r".as_slice(),
    ];
    let contexts = cases
        .iter()
        .map(|keys| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, keys)| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.to_vec(),
            expected: b"Xabc",
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_list_named_command_candidates() {
    for (label, keys, accepted, prefix, expected_rows) in [
        (
            "Ambiguous named-command listing",
            b"abc\x1bxbeginning-of-\tline\rX\r".as_slice(),
            "Xabc",
            "beginning-of-",
            &["beginning-of-history  beginning-of-line"][..],
        ),
        (
            "Named-command end-of listing",
            b"abc\x1bxend-of-\tline\rX\r".as_slice(),
            "abcX",
            "end-of-",
            &["end-of-history  end-of-line"][..],
        ),
    ] {
        assert_named_command_listing_case(label, keys, accepted, prefix, expected_rows);
    }
}

#[test]
fn bash_readline_and_sushline_complete_export_named_command_prefix() {
    if !host_carries_measured_release() {
        eprintln!("Export named-command completion was measured on Readline 8.3");
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    let keys = b"\x0fexport-\t";
    let row = "SUSHLINE_READY>!export-completions";
    for (editor, output) in named_query_outputs(keys, inputrc, &[], row) {
        assert_screen_row(editor, &output, row);
        assert_eq!(bell_count(&output), 0, "{editor} keys={keys:?}: {output:?}");
        assert!(
            !output.contains("--More--"),
            "{editor} unexpectedly paged export- completion: {output:?}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_list_named_command_prefix_candidates() {
    if !host_carries_measured_release() {
        eprintln!("Named-command prefix listing was measured on Readline 8.3");
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    for (keys, prefix, expected) in [
        (
            b"\x0fforward-\tx".as_slice(),
            "forward-",
            &[
                "forward-backward-delete-char  forward-search-history",
                "forward-byte                  forward-word",
                "forward-char",
            ][..],
        ),
        (
            b"\x0fhistory-search-\tx".as_slice(),
            "history-search-",
            &["history-search-backward  history-search-forward"][..],
        ),
    ] {
        let stop_row = format!("{READY_PROMPT}!{prefix}x");
        for (editor, output) in named_query_outputs(keys, inputrc, &[], &stop_row) {
            assert_screen_row(editor, &output, &stop_row);
            assert_named_command_listing_rows(editor, &output, keys, prefix, expected);
        }
    }
}

#[test]
fn bash_readline_and_sushline_list_empty_named_command_candidates_without_confirmation() {
    if !host_carries_measured_release() {
        eprintln!("Empty named-command listing was measured on Readline 8.3");
        return;
    }
    let keys = b"abc\x1bx\t\rX\r";
    let inputrc = "set page-completions off\n";
    for (name, output) in [
        ("Bash", run_bash_readline_with_inputrc_file(keys, inputrc)),
        ("Sushline", run_sushline_harness_with_inputrc(keys, inputrc)),
    ] {
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("abcX"),
            "{name} keys={keys:?}: {output:?}"
        );
        assert_eq!(bell_count(&output), 0, "{name} keys={keys:?}: {output:?}");
        assert!(
            !output.contains("Display all"),
            "{name} asked to confirm the candidate list: {output:?}"
        );
        for candidate in ["beginning-of-history", "beginning-of-line"] {
            assert!(
                output.contains(candidate),
                "{name} did not list {candidate}: {output:?}"
            );
        }
    }
}

/// GNU's completion pager treats `n` and `q` alike: both stop listing and
/// leave the caller ready for the next input. Sushline used to advance pages
/// on `n`, which kept the pager alive until the PTY deadline.
#[test]
fn bash_readline_and_sushline_stop_completion_pager_on_n_or_q() {
    if !host_carries_measured_release() {
        eprintln!("Completion pager quit keys were measured on Readline 8.3");
        return;
    }
    for answer in [b"n".as_slice(), b"q".as_slice()] {
        let mut after_answer = answer.to_vec();
        after_answer.extend_from_slice(b"\rX\r");
        let steps = [
            ("SUSHLINE_READY>", b"\x1bx\t".as_slice()),
            ("--More--", after_answer.as_slice()),
        ];
        for (name, output) in [
            ("Bash", run_bash_readline_steps_with_inputrc(&steps, "")),
            (
                "Sushline",
                run_sushline_harness_steps_with_inputrc(&steps, ""),
            ),
        ] {
            let context = format!("{name} answer={answer:?}: {output:?}");
            assert_eq!(accepted_line(&output).as_deref(), Some("X"), "{context}");
            assert_eq!(output.matches("--More--").count(), 1, "{context}");
            assert_eq!(bell_count(&output), 0, "{context}");
        }
    }
}

/// A command-name completion with no match rings once per TAB/SPACE on both
/// editors; the later unknown-name submission rings once more. Accepted lines
/// are identical; only the paired bell counts distinguish the behavior.
#[test]
fn bash_readline_and_sushline_ring_on_failed_named_command_completion() {
    if !host_carries_measured_release() {
        eprintln!("Failed named-completion bells were measured on Readline 8.3");
        return;
    }
    let cases = [
        (b"abc\x1bxzzz\t\rX\r".as_slice(), 2),
        (b"abc\x1bxzzz\t\t\t\rX\r".as_slice(), 4),
        (b"abc\x1bxzzz \t\rX\r".as_slice(), 3),
    ];
    let contexts = cases
        .iter()
        .map(|(keys, _)| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, bells))| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.to_vec(),
            expected: b"abcX",
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), "", &[], &batched);
}

#[test]
fn bash_readline_and_sushline_redispatch_named_invoking_keys() {
    assert_named_invoking_key_cases(
        "",
        &[
            (b"\x1bxdigit-argument\rX\r", "xX"),
            (b"\x1bxdigit-argument\r\r", "x"),
            (b"\x1bxdigit-argument\r3X\r", "x3X"),
            (b"\x1bxdigit-argument\r-X\r", "x-X"),
            (b"\x1b0\x1bxdigit-argument\rX\r", "X"),
            (b"\x1b2\x1bxdigit-argument\rX\r", "xxX"),
            (b"\x1b3\x1bxdigit-argument\rY\r", "xxxY"),
            (b"\x1bxself-insert\rY\r", "xY"),
            (b"\x1bxself-insert\r\r", "x"),
            (b"\x1bxself-insert\r3Y\r", "x3Y"),
            (b"\x1bxself-insert\r-Y\r", "x-Y"),
            (b"\x1b2\x1bxself-insert\rY\r", "xxY"),
            (b"\x1b-\x1bxself-insert\rY\r", "Y"),
            (b"\x1b0\x1bxself-insert\rY\r", "Y"),
            (b"\x1b3\x1bxself-insert\rYZ\r", "xxxYZ"),
        ],
    );
    let digit_inputrc = r#""5": execute-named-command
"0": execute-named-command"#;
    assert_named_invoking_key_cases(
        digit_inputrc,
        &[
            (b"5digit-argument\rX\r", "XXXXX"),
            (b"0digit-argument\rX\r", ""),
            (b"5digit-argument\r3X\r", &"X".repeat(53)),
        ],
    );
}

/// An empty execute-named-command name is a silent no-op on Readline 8.3:
/// the original line is accepted with no bell, while an unknown non-empty name
/// rings exactly once. Both editors are compared on accepted line and bells.
#[test]
fn bash_readline_and_sushline_empty_named_command_name_is_silent() {
    if !host_carries_measured_release() {
        eprintln!(
            "Named command empty name was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let cases = [
        (b"abc\x1bx\r\r".as_slice(), "abc", 0),
        (b"abc\x1bxno-such-cmd-xyz\r\r".as_slice(), "abc", 1),
        (b"\x1bx\rX\r".as_slice(), "X", 0),
    ];
    let contexts = cases
        .iter()
        .map(|(keys, _, _)| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected, bells))| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(bells),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), "", &[], &batched);
}

/// A named self-insert inserts the byte that opened the prompt literally,
/// even when that byte is bound to another command. Pinned on Readline 8.3
/// with Ctrl-O bound to execute-named-command: 0x0f is the invoking byte.
#[test]
fn bash_readline_and_sushline_insert_bound_named_self_insert_key_literally() {
    if !host_carries_measured_release() {
        eprintln!(
            "Bound named self-insert was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let inputrc = r#""\C-o": execute-named-command"#;
    let cases = [
        (b"\x0fself-insert\rY\r".as_slice(), "\u{f}Y"),
        (b"\x0fself-insert\r\r".as_slice(), "\u{f}"),
    ];
    let contexts = cases
        .iter()
        .map(|(keys, _)| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(0),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), inputrc, &[], &batched);
}

/// Dismissing the execute-named-command prompt without submitting a command
/// drops a pending count. Pinned on Readline 8.3 with Ctrl-G as the cancel key:
/// Ctrl-G is used as the abort key here; Escape stays in the query as raw
/// text. Both editors ring once and drop the pending count; the accepted line
/// and bell count are compared.
#[test]
fn bash_readline_and_sushline_drop_count_when_named_command_is_cancelled() {
    if !host_carries_measured_release() {
        eprintln!(
            "Named command cancel was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    let cases = [
        (b"\x1b3\x1bx\x07X\r".as_slice(), "X"),
        (b"\x1b2\x1bx\x07Y\r".as_slice(), "Y"),
    ];
    let contexts = cases
        .iter()
        .map(|(keys, _)| format!("{keys:?}"))
        .collect::<Vec<_>>();
    let batched = contexts
        .iter()
        .zip(cases)
        .map(|(context, (keys, expected))| BatchedEditingCase {
            context: context.as_str(),
            keys: keys.to_vec(),
            expected: expected.as_bytes(),
            expected_bells: Some(1),
        })
        .collect::<Vec<_>>();
    assert_batched_editing_cases(std::path::Path::new("/"), "", &[], &batched);
}

#[test]
fn sushline_prefix_meta_inputrc_extension_preserves_literal_fallback() {
    require_oracle_host();
    let inputrc = "set convert-meta off\nset force-meta-prefix off\n\"\\C-o\": prefix-meta\n\"\\M-a\": beginning-of-line";
    let keys = b"abc\x0faX\r";
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);

    assert_eq!(
        accepted_line(&sushline),
        Some("abcaX".to_string()),
        "{sushline}"
    );

    let overlapping_inputrc = "set convert-meta off\nset force-meta-prefix off\n\"\\C-o\": prefix-meta\n\"\\ea\\C-b\": beginning-of-line";
    let overlapping_keys = b"abc\x0facX\r";
    let sushline = run_sushline_harness_with_inputrc(overlapping_keys, overlapping_inputrc);
    assert_eq!(
        accepted_line(&sushline),
        Some("abcacX".to_string()),
        "synthetic prefix fallback should preserve its literal bytes: {sushline}"
    );

    let physical_meta_keys = b"abc\x0fa\x1bbX\r";
    let sushline = run_sushline_harness_with_inputrc(physical_meta_keys, overlapping_inputrc);
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabca".to_string()),
        "physical Meta input after the synthetic fallback should dispatch normally: {sushline}"
    );
}
