//! Editing compatibility cases for key dispatch, movement/insertion, signals,
//! paste, numeric arguments, and keyboard macros. Bash 5.3 PTY comparisons are
//! fixture-specific; `COMPATIBILITY.md` summarizes the baseline and evidence
//! limits. Named shell-word movement, kill, and transpose cases live in
//! `completion.rs`.

use super::host::require_oracle_host;
use super::host_readline;
use super::pty::*;
use super::screen::Screen;
use super::{assert_bash_sushline_divergent_line_and_bells, assert_bash_sushline_line_and_bells};
use std::fs;
use std::time::Duration;

mod basic;
mod query;
mod vi;

const BYTE_ORIENTED_VI_INPUTRC: &str = concat!(
    "set editing-mode vi\n",
    "set input-meta on\n",
    "set output-meta on\n",
    "set convert-meta off\n",
    "set byte-oriented on\n"
);

fn assert_screen_row(editor: &str, output: &str, expected: &str) {
    let mut screen = Screen::new(24, 80);
    screen.feed(output.as_bytes());
    assert!(
        screen.rows_text().iter().any(|row| row == expected),
        "{editor} must render {expected:?}: {output:?}"
    );
}

/// Count the raw U+200B bytes in the final incremental-search query: the last
/// search prompt prefix and the editor's query terminator bound the slice.
fn final_search_query_markers<'a>(output: &'a [u8], terminator: &[u8]) -> &'a [u8] {
    let prefix = b"reverse-i-search)`";
    let start = output
        .windows(prefix.len())
        .rposition(|window| window == prefix)
        .expect("search prompt prefix")
        + prefix.len();
    let end = output[start..]
        .windows(terminator.len())
        .position(|window| window == terminator)
        .expect("search query terminator")
        + start;
    &output[start..end]
}

/// Prompt-only named-command fixtures stop at a requested screen row, without
/// sending Enter that would replace the listing evidence.
fn named_query_outputs(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
    row: &str,
) -> [(&'static str, String); 2] {
    named_query_outputs_with_env(keys, inputrc, history, row, &[])
}

fn named_query_outputs_with_env(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
    row: &str,
    env: &[(&str, &str)],
) -> [(&'static str, String); 2] {
    let size = pty_size(24, 80);
    [
        (
            "Bash",
            run_bash_readline_inputrc_until_screen_row(keys, inputrc, history, size, row, env),
        ),
        (
            "Sushline",
            run_sushline_harness_until_screen_row(keys, inputrc, history, size, row, env),
        ),
    ]
}

/// Run the sushline half of a bytewise case; both wrappers use this single owner
/// for the harness invocation and its PTY settings.
fn run_sushline_bytewise_editing(
    keys: &[u8],
    inputrc: &str,
    env: &[(&str, &str)],
    dir: &std::path::Path,
    size: portable_pty::PtySize,
) -> Vec<u8> {
    let mut sush_command = sushline_harness_command();
    sush_command.env("SUSHLINE_INPUTRC", inputrc);
    sush_command.env("SUSHLINE_PROMPT", READY_PROMPT);
    sush_command.env("SUSHLINE_HISTORY", "");
    sush_command.env("SUSHLINE_ACCEPTED_HEX", "1");
    sush_command.env("HOME", dir);
    for (name, value) in env {
        sush_command.env(name, value);
    }
    run_pty_in_dir_with_size_raw_until(sush_command, keys, dir, size, "SUSHLINE_ACCEPTED_HEX:")
}

/// Compare one editor's exact acceptance hex and bell count with the pin.
fn assert_editor_bytewise_bytes(
    output: &[u8],
    marker: &str,
    editor: &str,
    expected_hex: &str,
    bells: usize,
    desc: &str,
    keys: &[u8],
) {
    let output = String::from_utf8_lossy(output);
    assert_eq!(
        accepted_line_after_marker(&output, marker).as_deref(),
        Some(expected_hex),
        "{desc}: {editor}, keys={keys:?}"
    );
    assert_eq!(
        bell_count(&output),
        bells,
        "{desc}: {editor}, keys={keys:?}"
    );
}

/// Assert only sushline's bytes and bells for a case whose GNU expectation is
/// tied to the measured glibc 2.36 baseline. This keeps CI coverage of the
/// pinned behavior on hosts with a newer libc, where GNU parity is measured
/// separately on the baseline.
fn assert_sushline_bytewise_editing_bytes(
    desc: &str,
    keys: &[u8],
    expected: &[u8],
    bells: usize,
    inputrc: &str,
    env: &[(&str, &str)],
) {
    require_oracle_host();
    let dir = tempfile::tempdir().expect("tempdir");
    let size = pty_size(24, 80);
    let sush = run_sushline_bytewise_editing(keys, inputrc, env, dir.path(), size);
    let expected_hex = expected
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_editor_bytewise_bytes(
        &sush,
        "SUSHLINE_ACCEPTED_HEX:",
        "sushline",
        &expected_hex,
        bells,
        desc,
        keys,
    );
}

/// Assert every rendered row between the named-command query and its redraw.
fn assert_named_command_listing_rows(
    editor: &str,
    output: &str,
    keys: &[u8],
    prefix: &str,
    expected: &[&str],
) {
    assert_eq!(bell_count(output), 0, "{editor} keys={keys:?}: {output:?}");
    assert!(
        !output.contains("--More--"),
        "{editor} paged the {prefix} candidate list: {output:?}"
    );
    let query_row = format!("{READY_PROMPT}!{prefix}");
    let mut screen = Screen::new(24, 80);
    screen.feed(output.as_bytes());
    let rows = screen.rows_text();
    let query_index = rows
        .iter()
        .position(|row| row.starts_with(&query_row))
        .expect("query row in captured listing snapshot");
    let listing_end = rows[query_index + 1..]
        .iter()
        .position(|row| row.starts_with(READY_PROMPT))
        .map(|offset| query_index + 1 + offset)
        .expect("post-list prompt redraw");
    let candidate_rows: Vec<_> = rows[query_index + 1..listing_end]
        .iter()
        .filter(|row| !row.is_empty())
        .map(String::as_str)
        .collect();
    assert_eq!(
        candidate_rows, expected,
        "{editor} exact listing region for {prefix}: {rows:?}, output={output:?}"
    );
}

fn assert_named_command_listing_case(
    label: &str,
    keys: &[u8],
    accepted: &str,
    prefix: &str,
    expected_rows: &[&str],
) {
    if !host_carries_measured_release() {
        eprintln!("{label} was measured on Readline 8.3");
        return;
    }

    for (name, output) in [
        ("Bash", run_bash_readline_with_inputrc_file(keys, "")),
        ("Sushline", run_sushline_harness_with_inputrc(keys, "")),
    ] {
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some(accepted),
            "{label} {name} keys={keys:?}: {output:?}"
        );
        assert_named_command_listing_rows(name, &output, keys, prefix, expected_rows);
    }
}

/// Run one no-inputrc editing case on both editors and require each accepted
/// line to equal `expected`. `case` names the grouped row so a table failure
/// still identifies which original case diverged.
fn assert_plain_accept_case(case: &str, keys: &[u8], expected: &str) {
    let bash = run_bash_readline(keys);
    let sushline = run_sushline_harness(keys);
    assert_eq!(
        accepted_line(&bash),
        Some(expected.to_string()),
        "{case}: {bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        Some(expected.to_string()),
        "{case}: {sushline}"
    );
}

/// Run one bindings/inputrc editing case on both editors and require Sushline
/// to mirror Bash. `case` names the grouped row.
fn assert_bindings_mirror_case(case: &str, keys: &[u8], inputrc: &str) {
    let bash = run_bash_readline_with_bindings(keys, inputrc);
    let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "{case}: bash={bash}\nsushline={sushline}"
    );
}

fn assert_character_motion_bytes(keys: &[u8], scalar_hex: &str) {
    // Bash 5.3 PTY runtime evidence only, not GNU source/API evidence or
    // physical glyph width: two steps and Y insert e4 b8 59 ad 78 in byte
    // mode, versus Y中x (backward) / 中xY (forward) in UTF-8 scalar mode.
    // Hex markers avoid losing the invalid UTF-8 created by bytewise insertion.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    let bash_script = format!(
        r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'BASH_ACCEPTED_HEX:%s\n' "$(printf '%s' "$line" | od -An -v -tx1 | tr -d ' \n')""#
    );
    for locale in ["C", "C.UTF-8"] {
        if locale == "C.UTF-8" && !c_utf8_locale_available() {
            eprintln!("skipping C.UTF-8 character-motion cases: locale unavailable");
            continue;
        }
        for byte_oriented in ["off", "on"] {
            let inputrc = format!(
                "set input-meta on\nset output-meta on\nset convert-meta off\nset meta-flag off\nset byte-oriented {byte_oriented}\n"
            );
            fs::write(&path, &inputrc).expect("write inputrc");
            let mut bash_command = portable_pty::CommandBuilder::new("bash");
            bash_command.env("INPUTRC", path.to_string_lossy().as_ref());
            bash_command.env("LC_ALL", locale);
            bash_command.args(["--noprofile", "--norc", "-i", "-c", &bash_script]);
            let bash = run_pty_until(bash_command, keys, "BASH_ACCEPTED_HEX:");

            let mut sushline_command = sushline_harness_command();
            sushline_command.env("SUSHLINE_INPUTRC", &inputrc);
            sushline_command.env("SUSHLINE_PROMPT", READY_PROMPT);
            sushline_command.env("SUSHLINE_HISTORY", "");
            sushline_command.env("SUSHLINE_ACCEPTED_HEX", "1");
            sushline_command.env("LC_ALL", locale);
            let sushline = run_pty_until(sushline_command, keys, "SUSHLINE_ACCEPTED_HEX:");

            let expected = if locale == "C.UTF-8" && byte_oriented == "off" {
                scalar_hex
            } else {
                "e4b859ad78"
            };
            // Both markers must exist and independently match the expected
            // ASCII hex; equality of two absent or lossy lines cannot pass.
            for (output, marker) in [
                (&bash, "BASH_ACCEPTED_HEX:"),
                (&sushline, "SUSHLINE_ACCEPTED_HEX:"),
            ] {
                assert_eq!(
                    accepted_line_after_marker(output, marker).as_deref(),
                    Some(expected),
                    "LC_ALL={locale}, byte-oriented={byte_oriented}, keys={keys:?}; {output}"
                );
            }
        }
    }
}

fn assert_named_invoking_key_cases(inputrc: &str, cases: &[(&[u8], &str)]) {
    if !host_carries_measured_release() {
        eprintln!(
            "Named invoking-key forwarding was measured on Readline 8.3; this case reports nothing on other releases"
        );
        return;
    }
    for &(keys, expected) in cases {
        let bash = run_bash_readline_with_inputrc_file(keys, inputrc);
        let sushline = run_sushline_harness_with_inputrc(keys, inputrc);
        for (name, output) in [("Bash", &bash), ("Sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{name} keys={keys:?}: {output:?}"
            );
            assert_eq!(bell_count(output), 0, "{name} keys={keys:?}: {output:?}");
        }
    }
}

/// The row the terminal shows with the pending numeric argument drawn.
///
/// The host draws the indicator over the prompt and redraws the prompt once
/// the argument is consumed, so the screen is looked at while the indicator
/// is there. The indicator takes the place of the prompt, so it starts the
/// row, and the row that starts with it is the one a case compares, because
/// a program may print its own output after the editor finished.
fn pending_argument_row(editor: &str, output: &str, indicator: &str) -> String {
    let screen = Screen::new(24, 80);
    let rows = screen
        .last_rows_starting_with(output.as_bytes(), indicator)
        .unwrap_or_else(|| {
            panic!("{editor} must draw {indicator} in place of the prompt: {output:?}")
        });
    rows.iter()
        .find(|row| row.contains(indicator))
        .cloned()
        .unwrap_or_else(|| {
            panic!("{editor} must draw {indicator} in place of the prompt: {rows:?}")
        })
}

/// Whether the host carries the measured Readline release.
///
/// GNU Readline 8.3 draws `(arg: N) ` where the prompt would be while a
/// numeric argument is pending, and the prompt is not on the screen while
/// the indicator is (Bash 5.3 PTY observation on the host's Readline 8.3).
/// The 8.2 release leaves the prompt on the screen, so the comparison holds
/// on the release the evidence was measured on and reports nothing on a host
/// that carries another one.
fn host_carries_measured_release() -> bool {
    super::host_readline::host_carries(super::host_readline::MEASURED_RELEASE)
}

/// Compare one pending-argument rendering case between Bash and Sushline.
fn assert_pending_argument_case(
    keys: &[u8],
    inputrc: Option<&str>,
    indicator: &str,
    expected_row: &str,
    expected_row_message: &str,
) {
    if !host_carries_measured_release() {
        eprintln!(
            "the pending argument rendering was measured on Readline 8.3, and the host carries another release, so this case reports nothing"
        );
        return;
    }
    let (bash, sushline) = match inputrc {
        Some(inputrc) => (
            run_bash_readline_with_inputrc_file(keys, inputrc),
            run_sushline_harness_with_inputrc(keys, inputrc),
        ),
        None => (run_bash_readline(keys), run_sushline_harness(keys)),
    };
    let bash_row = pending_argument_row("Bash", &bash, indicator);
    let sushline_row = pending_argument_row("Sushline", &sushline, indicator);
    assert_eq!(
        bash_row, sushline_row,
        "the drawn indicator must match the host"
    );
    assert_eq!(bash_row, expected_row, "{expected_row_message}");
}

fn run_bracketed_paste_checkpoints(paste: &[u8], include_hex: bool) -> (Vec<String>, Vec<String>) {
    use portable_pty::CommandBuilder;
    use std::fs;

    let dir = tempfile::tempdir().expect("tempdir");
    let inputrc = "set enable-bracketed-paste on\nset bell-style audible\n";
    let inputrc_path = dir.path().join("inputrc");
    fs::write(&inputrc_path, inputrc).expect("write inputrc");
    let mut bash = CommandBuilder::new("bash");
    bash.env("LC_ALL", "C");
    bash.env("TERM", "xterm-256color");
    bash.env("INPUTRC", inputrc_path.to_string_lossy().as_ref());
    let accepted_output = if include_hex {
        r#"printf 'SUSHLINE_ACCEPTED:%s\nSUSHLINE_ACCEPTED_HEX:' "$line"; printf '%s' "$line" | od -An -tx1 | tr -d ' \n'; printf '\nSUSHLINE_DONE\n'"#
    } else {
        r#"printf 'SUSHLINE_ACCEPTED:%s\nSUSHLINE_DONE\n' "$line""#
    };
    let script = format!(
        r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; {accepted_output}"#
    );
    bash.args(["--noprofile", "--norc", "-i", "-c", &script]);
    let mut sushline = CommandBuilder::new("sh");
    isolate_startup_inputrc(&mut sushline);
    sushline.env("LC_ALL", "C");
    sushline.env("TERM", "xterm-256color");
    sushline.env("SUSHLINE_INPUTRC", inputrc);
    sushline.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline.env("SUSHLINE_HISTORY", "");
    if include_hex {
        sushline.env("SUSHLINE_ACCEPTED_HEX", "");
    }
    sushline.env("SUSHLINE_BIN", env!("CARGO_BIN_EXE_sushline-harness"));
    sushline.args(["-c", "\"$SUSHLINE_BIN\"; printf 'SUSHLINE_DONE\\n'"]);
    let size = pty_size(24, 80);
    // An unfinished paste consumes Ctrl-G literally, so it cannot be probed
    // with an abort barrier. Only checkpoint after the complete terminator.
    // Partial-buffer and split-marker invariants are checked synchronously in
    // editor/tests/lifecycle.rs, not inferred from PTY silence or write chunks.
    let mut keys = paste.to_vec();
    keys.push(7);
    let frames = |command| {
        let out = super::pty::run_pty_steps_with_size_until(
            command,
            &[(READY_PROMPT, &keys), ("\x07", b"\r")],
            size,
            "SUSHLINE_DONE",
        );
        let (before, _) = out.split_once('\x07').expect("paste abort barrier");
        assert!(
            out.contains("SUSHLINE_DONE"),
            "incomplete acceptance: {out:?}"
        );
        vec![before.to_owned(), out]
    };
    (frames(bash), frames(sushline))
}

struct BatchedEditingCase<'a> {
    context: &'a str,
    keys: Vec<u8>,
    expected: &'a [u8],
    expected_bells: Option<usize>,
}

/// Reuse one Bash and Sushline PTY per shared inputrc while retaining exact
/// accepted bytes and optional per-read bell counts.
fn assert_batched_editing_cases(
    cwd: &std::path::Path,
    inputrc: &str,
    env: &[(&str, &str)],
    cases: &[BatchedEditingCase<'_>],
) {
    assert_batched_editing_cases_seeded(cwd, inputrc, env, &[], cases);
}

fn assert_batched_byte_cases_with_bells<'a>(
    inputrc: &str,
    cases: &[(&'a str, &'a [u8], &'a str, usize)],
) {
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
    assert_batched_editing_cases(&cwd, inputrc, &[], &batched);
}

/// Like `assert_batched_editing_cases`, with history seeded once before the
/// reads.
fn assert_batched_editing_cases_seeded(
    cwd: &std::path::Path,
    inputrc: &str,
    env: &[(&str, &str)],
    history: &[&str],
    cases: &[BatchedEditingCase<'_>],
) {
    require_oracle_host();
    let inputrc_dir = tempfile::tempdir().expect("temp inputrc directory");
    let inputrc_path = inputrc_dir.path().join("inputrc");
    let shared_cases = cases
        .iter()
        .map(|case| BatchedReadCase {
            context: case.context,
            bash_keys: &case.keys,
            sushline_keys: &case.keys,
            expected: case.expected,
            expected_bells: case.expected_bells,
        })
        .collect::<Vec<_>>();
    assert_batched_read_cases_seeded(
        cwd,
        &inputrc_path,
        inputrc,
        env,
        BatchedBashCapture::Accepted,
        history,
        &shared_cases,
    );
}

/// Like `assert_batched_editing_cases`, for loops that do not pin bell counts.
fn assert_batched_editing_cases_unpinned_bells(
    cwd: &std::path::Path,
    inputrc: &str,
    env: &[(&str, &str)],
    cases: &[BatchedEditingCase<'_>],
) {
    assert!(
        cases.iter().all(|case| case.expected_bells.is_none()),
        "unpinned batched editing oracle carries bell expectations"
    );
    assert_batched_editing_cases(cwd, inputrc, env, cases);
}

/// The U+10FC and U+A7F2 fixtures below describe the pinned glibc 2.36
/// C.UTF-8 baseline; later glibc versions classify those newer letters as
/// cased. On the baseline the cases assert GNU and sushline parity; elsewhere
/// they still assert sushline's pinned bytes and bells.
fn host_glibc_is_236() -> bool {
    let Ok(output) = std::process::Command::new("getconf")
        .arg("GNU_LIBC_VERSION")
        .output()
    else {
        return false;
    };
    output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .last()
            == Some("2.36")
}

/// The settled failed-search frame, measured at 24 columns by 80 with
/// standard tab stops. `pre_enter_end` is the transcript length when the
/// test driver wrote Enter, so no rendering bytes can move across that input
/// boundary. Replaying that slice once yields the frame a user sees before
/// Enter. A final left or home move is part of that frame, including a legal
/// column-zero cursor; an earlier prompt frame is not a fallback.
fn settled_failed_search_frame(output: &str, pre_enter_end: usize) -> (String, usize, usize) {
    assert!(pre_enter_end <= output.len() && output.is_char_boundary(pre_enter_end));
    let mut screen = super::screen::Screen::new(24, 80);
    screen.feed(&output.as_bytes()[..pre_enter_end]);
    let (row, column) = screen.cursor();
    let rows = screen.rows_text();
    assert!(
        row == 0 && rows[0].starts_with("(failed reverse-i-search)") && rows[0].contains('\''),
        "a settled failed-search frame: {rows:?}, cursor at ({row}, {column})"
    );
    let quote = rows[0].rfind('\'').expect("search terminator quote");
    (rows[0].clone(), quote, column)
}

fn assert_isearch_termination_case(
    case: &str,
    history: &[&str],
    keys: &[u8],
    expected_line: &str,
    expected_bells: usize,
) {
    require_oracle_host();
    if !host_carries_measured_release() {
        eprintln!("{case} was measured on Readline 8.3");
        return;
    }
    for (editor, output) in [
        (
            "Bash",
            run_bash_readline_with_bindings_and_history(keys, "", history),
        ),
        (
            "Sushline",
            run_sushline_harness_with_inputrc_and_history(keys, "", history),
        ),
    ] {
        let context = format!("{case}: {editor} keys={keys:?}: {output:?}");
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some(expected_line),
            "{context}"
        );
        assert_eq!(bell_count(&output), expected_bells, "{context}");
    }
}
