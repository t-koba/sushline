//! Terminal/display compatibility cases for prompt widths, redisplay and cursor
//! outcomes, and terminal-mode sequences. Evidence is limited to the tested
//! Bash 5.3 PTY fixtures and backend; it is not full renderer-byte parity.

use super::pty::*;
use portable_pty::PtySize;

#[cfg(target_os = "linux")]
// At 12 columns the input ends exactly on the margin. Bash forces the
// wrap with space/CR; Sushline positions explicitly, with or without SGR.
fn margin_tail(bash: bool) -> &'static [u8] {
    if bash { b" \r" } else { b"\r\r\n\x1b[K\x1b[1G" }
}

#[cfg(target_os = "linux")]
fn run_sgr_widen_fixture(root: &std::path::Path, bash: bool) -> (Vec<u8>, Vec<u8>, String) {
    use portable_pty::CommandBuilder;

    let inputrc = "set editing-mode emacs\nset horizontal-scroll-mode off\nset enable-bracketed-paste off\nset bell-style audible\n";
    let inputrc_path = root.join("inputrc");
    std::fs::write(&inputrc_path, inputrc).expect("write colored resize inputrc");
    let prompt = "\x01\x1b[32m\x02LONGPROMPT012\n3456789>\x01\x1b[0m\x02";
    let plain_prompt = "3456789>";
    let initial = pty_size(8, 12);
    let widened = PtySize {
        cols: 40,
        ..initial
    };
    let history = root.join(if bash {
        "bash-history"
    } else {
        "sushline-history"
    });
    let mut command = if bash {
        let mut command = CommandBuilder::new("bash");
        command.args([
            "--noprofile",
            "--norc",
            "-i",
            "-c",
            "IFS= read -r -e -p \"$PROBE_PROMPT\" line; printf 'SUSHLINE_ACCEPTED:%s\\n' \"$line\"",
        ]);
        command.env("PROBE_PROMPT", prompt);
        command
    } else {
        let mut command = sushline_harness_command();
        command.env("SUSHLINE_INPUTRC", inputrc);
        command.env("SUSHLINE_PROMPT", prompt);
        command.env("SUSHLINE_HISTORY", "");
        command
    };
    command.env("INPUTRC", inputrc_path.to_str().expect("inputrc path"));
    command.env("HOME", root);
    command.env("HISTFILE", history);
    command.env("LC_ALL", "C");
    command.env_remove("COLUMNS");
    command.env_remove("LINES");
    let (initial, [automatic], output) = run_pty_automatic_resize_frames(
        command,
        plain_prompt,
        b"abcdefghijklmnop",
        initial,
        [(widened, margin_tail(bash))],
    );
    (initial, automatic, output)
}

#[cfg(target_os = "linux")]
fn assert_sgr_widen_cells(
    initial: &[u8],
    automatic: &[u8],
    editor: &str,
    tail_foreground: super::screen::Foreground,
    output: &str,
    tail_row: usize,
) {
    use super::screen::{Foreground, Screen};

    let mut screen = Screen::new(8, 12);
    screen.feed(initial);
    screen.resize(40);
    screen.feed(automatic);
    let row = &screen.rows_text()[tail_row];
    assert!(
        row.starts_with("3456789>abcdefghijklmnop"),
        "{editor}: {row:?}; {output:?}"
    );
    for column in 0..8 {
        assert_eq!(
            screen.foreground_at(tail_row, column),
            tail_foreground,
            "{editor}: prompt cell at column {column}; {output:?}"
        );
    }
    for column in 8..24 {
        assert_eq!(
            screen.foreground_at(tail_row, column),
            Foreground::Default,
            "{editor}: default input cell at column {column}; {output:?}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_emit_newline_for_empty_prompt_empty_line() {
    use super::host::require_oracle_host;
    use super::host_readline::{MEASURED_RELEASE, host_carries};

    require_oracle_host();
    assert!(
        host_carries(MEASURED_RELEASE),
        "empty-prompt fixture requires GNU Readline 8.3"
    );
    let size = pty_size(24, 80);
    use portable_pty::CommandBuilder;

    let root = tempfile::tempdir().expect("empty-prompt PTY root");
    let inputrc = root.path().join("inputrc");
    std::fs::write(&inputrc, "").expect("write empty inputrc");
    let mut bash = CommandBuilder::new("bash");
    bash.env("INPUTRC", inputrc.to_string_lossy().as_ref());
    let bash_tty_script = format!(
        r#"{BASH_TTY_SETUP}; printf '%s' 'SUSHLINE_READY>'; IFS= read -r -e -p '' line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
    );
    bash.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        bash_tty_script.as_str(),
    ]);
    let bash =
        run_pty_with_size_until_output(bash, b"\r", size, b"\x1b[?2004h", "SUSHLINE_ACCEPTED:");

    let mut sushline = sushline_harness_command();
    sushline.env("SUSHLINE_INPUTRC", "");
    sushline.env("SUSHLINE_PROMPT", "");
    sushline.env("SUSHLINE_HISTORY", "");
    sushline.env("SUSHLINE_PRELUDE", "SUSHLINE_READY>");
    sushline.env(
        "SUSHLINE_INITIAL_COLUMN",
        "SUSHLINE_READY>".len().to_string(),
    );
    let sushline =
        run_pty_with_size_until_output(sushline, b"\r", size, b"\x1b[?2004h", "SUSHLINE_ACCEPTED:");

    for (editor, output) in [("Bash", &bash), ("Sushline", &sushline)] {
        assert_eq!(
            accepted_line_after_marker(output, "SUSHLINE_ACCEPTED:").as_deref(),
            Some(""),
            "{editor}: {output:?}"
        );
        let marker = b"SUSHLINE_ACCEPTED:";
        let marker_start = output
            .as_bytes()
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("post-read accepted-line marker");
        let ready = b"\x1b[?2004h";
        let ready_end = output
            .as_bytes()
            .windows(ready.len())
            .position(|window| window == ready)
            .expect("Readline terminal-mode ready sequence")
            + ready.len();
        assert!(
            output.as_bytes()[ready_end..marker_start].contains(&b'\n'),
            "{editor} must write a newline after entering the read and before the post-read marker: {output:?}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn sushline_redraws_invisible_prompt_after_wrapped_history_recall() {
    use super::screen::Screen;

    let prompt = "SUSHLINE_READY>\x01\x1b[01;32m\x02green\x01\x1b[00m\x02 $ ";
    let long_entry = "0123456789".repeat(10);
    let history = format!("short\n{long_entry}");
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", "");
    command.env("SUSHLINE_PROMPT", prompt);
    command.env("SUSHLINE_HISTORY", history);
    command.env("LC_ALL", "C");
    let size = pty_size(12, 40);

    // The first Up recalls a line that wraps across several rows; the second
    // replaces it with a short line under a prompt with invisible SGR bytes.
    let output = run_pty_with_size(command, b"\x1b[A\x1b[A\r", size);
    assert!(output.contains("SUSHLINE_ACCEPTED:short"), "{output:?}");

    let mut screen = Screen::new(12, 40);
    screen.feed(output.as_bytes());
    let rows = screen.rows_text();
    assert!(
        rows.iter().any(|row| row == "SUSHLINE_READY>green $ short"),
        "the marked prompt and recalled line must remain intact: {rows:?}; {output:?}"
    );
}

#[test]
fn bash_readline_and_sushline_accept_same_edit_under_narrow_terminal() {
    let keys = b"abcdef ghijkl\x01X\r";
    let bash = run_bash_readline_with_size(keys, "", &[], pty_size(4, 12));
    let sushline = run_sushline_harness_with_size(keys, "", &[], pty_size(4, 12));

    assert_eq!(
        accepted_line(&bash),
        Some("Xabcdef ghijkl".to_string()),
        "{bash}"
    );
    assert_eq!(
        accepted_line(&sushline),
        Some("Xabcdef ghijkl".to_string()),
        "{sushline}"
    );
}

// The required oracle CI job supplies the pinned Bash 5.3 / Readline 8.3
// ELF host. These fixtures cover ASCII resize plus selected C.UTF-8 cases,
// not general Unicode-width behavior or resize-byte parity.
#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_partial_input_after_live_pty_resize() {
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    assert_live_resize_redisplay(
        wide,
        &[narrow],
        b"abcdefghijklmnop",
        &[],
        &["P>abcdefghij", "klmnop"],
        (1, 6),
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_wrapped_partial_input_with_interior_cursor_after_live_pty_shrink() {
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    let mut position_keys = vec![0x01]; // C-a: beginning of line
    position_keys.extend([0x06; 13]); // C-f: move point after byte 13
    position_keys.push(0x0c); // C-l: redraw to synchronize before resize
    assert_live_resize_redisplay(
        wide,
        &[narrow],
        b"abcdefghijklmnop",
        &position_keys,
        &["P>abcdefghij", "klmnop"],
        (1, 3),
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_wrap_boundary_cursor_after_live_pty_shrink() {
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    let mut position_keys = vec![0x01]; // C-a: beginning of line
    position_keys.extend([0x06; 10]); // Point after byte 10: last column at 12 cols
    position_keys.push(0x0c); // C-l: redraw to synchronize before resize
    assert_live_resize_redisplay(
        wide,
        &[narrow],
        b"abcdefghijklmnop",
        &position_keys,
        &["P>abcdefghij", "klmnop"],
        (1, 0),
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_utf8_wrap_boundary_cursor_after_live_pty_shrink() {
    assert!(
        c_utf8_locale_available(),
        "C.UTF-8 locale required for the live-resize fixture"
    );
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    let mut position_keys = vec![0x01]; // C-a: beginning of line
    position_keys.extend([0x06; 10]); // Move after nine ASCII chars and one UTF-8 char
    position_keys.push(0x0c); // C-l: redraw to synchronize before resize
    assert_live_resize_redisplay_with_locale(
        "C.UTF-8",
        wide,
        &[narrow],
        b"abcdefghi\xc3\xa9jklmno",
        &position_keys,
        &["P>abcdefghié", "jklmno"],
        (1, 0),
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_utf8_wrap_boundary_cursor_after_live_pty_growth() {
    assert!(
        c_utf8_locale_available(),
        "C.UTF-8 locale required for the live-resize fixture"
    );
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    let mut position_keys = vec![0x01]; // C-a: beginning of line
    position_keys.extend([0x06; 10]); // Move after nine ASCII chars and one UTF-8 char
    position_keys.push(0x0c); // C-l: redraw to synchronize before resize
    assert_live_resize_redisplay_with_locale(
        "C.UTF-8",
        narrow,
        &[wide],
        b"abcdefghi\xc3\xa9jklmno",
        &position_keys,
        &["P>abcdefghiéjklmno"],
        (0, 12),
    );
}

/// Raw Bash 5.3 PTY cursor motion under C.UTF-8 advances one column for each
/// halfwidth katakana voicing mark. GNU's redraw after two `forward-char`
/// moves from line start emits a carriage return plus four cursor-forwards
/// for both voiced and unvoiced forms; this fixture reads those bytes rather
/// than deriving the width from `oracle/screen.rs` or Sushline's table.
#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_advance_one_cell_for_halfwidth_katakana_marks() {
    use super::host::require_oracle_host;
    use super::host_readline::{MEASURED_RELEASE, host_carries};
    use portable_pty::CommandBuilder;

    require_oracle_host();
    assert!(host_carries(MEASURED_RELEASE));
    assert!(
        c_utf8_locale_available(),
        "C.UTF-8 locale required for the katakana mark fixture"
    );
    let root = tempfile::tempdir().expect("katakana PTY root");
    let inputrc = "set editing-mode emacs\nset horizontal-scroll-mode off\nset enable-bracketed-paste off\nset bell-style audible\n";
    let path = root.path().join("inputrc");
    std::fs::write(&path, inputrc).expect("write katakana inputrc");
    let wide = pty_size(4, 80);
    let narrow = PtySize { cols: 12, ..wide };

    for text in ["ﾊﾟXYZ", "ｸﾞXYZ", "ﾊｸXYZ"] {
        for bash in [true, false] {
            let mut command = if bash {
                let mut command = CommandBuilder::new("bash");
                command.args([
                    "--noprofile",
                    "--norc",
                    "-i",
                    "-c",
                    "IFS= read -r -e -p 'P>' line; printf 'SUSHLINE_ACCEPTED:%s\\n' \"$line\"",
                ]);
                command
            } else {
                let mut command = sushline_harness_command();
                command.env("SUSHLINE_INPUTRC", inputrc);
                command.env("SUSHLINE_PROMPT", "P>");
                command.env("SUSHLINE_HISTORY", "");
                command
            };
            command.env("INPUTRC", path.to_str().expect("inputrc path"));
            command.env("HOME", root.path());
            command.env("HISTFILE", root.path().join("history"));
            command.env("LC_ALL", "C.UTF-8");
            command.env_remove("COLUMNS");
            command.env_remove("LINES");
            let (_, output) = run_pty_resize_checkpoint(
                command,
                "P>",
                text.as_bytes(),
                wide,
                &[narrow],
                b"\x01\x06\x06\x0c",
            );
            if bash {
                assert!(
                    output.contains("\r\u{1b}[C\u{1b}[C\u{1b}[C\u{1b}[C"),
                    "{text}: {output:?}"
                );
            } else {
                assert!(output.contains("\u{1b}[5G"), "{text}: {output:?}");
            }
            assert_eq!(
                accepted_line(&output),
                Some(text.to_string()),
                "{text}: {output:?}"
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_ambiguous_width_dot_after_live_pty_growth() {
    assert!(
        c_utf8_locale_available(),
        "C.UTF-8 locale required for the live-resize fixture"
    );
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    let mut position_keys = vec![0x01]; // C-a: beginning of line
    position_keys.extend([0x06; 10]); // C-f: move after nine ASCII chars and U+00B7
    position_keys.push(0x0c); // C-l: redraw to synchronize before resize
    assert_live_resize_redisplay_with_locale(
        "C.UTF-8",
        narrow,
        &[wide],
        b"abcdefghi\xc2\xb7jklmno",
        &position_keys,
        &["P>abcdefghi·jklmno"],
        (0, 12),
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_cjk_wrap_boundary_cursor_after_live_pty_growth() {
    assert!(
        c_utf8_locale_available(),
        "C.UTF-8 locale required for the live-resize fixture"
    );
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    let mut position_keys = vec![0x01]; // C-a: beginning of line
    position_keys.extend([0x06; 10]); // Move after nine ASCII chars and one wide CJK char
    position_keys.push(0x0c); // C-l: redraw to synchronize before resize
    assert_live_resize_redisplay_with_locale(
        "C.UTF-8",
        narrow,
        &[wide],
        b"abcdefghi\xe4\xb8\xadjklmno",
        &position_keys,
        &["P>abcdefghi中jklmno"],
        (0, 13),
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_decomposed_accent_after_live_pty_growth() {
    assert!(
        c_utf8_locale_available(),
        "C.UTF-8 locale required for the live-resize fixture"
    );
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    let mut position_keys = vec![0x05]; // C-e: end of line
    position_keys.extend([0x02; 6]); // C-b over six ASCII suffix characters
    position_keys.push(0x0c); // C-l: redraw to synchronize before resize
    assert_live_resize_redisplay_with_locale(
        "C.UTF-8",
        narrow,
        &[wide],
        b"abcdefghie\xcc\x81jklmno",
        &position_keys,
        &["P>abcdefghie\u{301}jklmno"],
        (0, 12),
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_partial_input_after_live_pty_growth() {
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    assert_live_resize_redisplay(
        narrow,
        &[wide],
        b"abcdefghij",
        &[],
        &["P>abcdefghij"],
        (0, 12),
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_wrapped_partial_input_after_live_pty_growth() {
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    assert_live_resize_redisplay(
        narrow,
        &[wide],
        b"abcdefghijklmnop",
        &[],
        &["P>abcdefghijklmnop"],
        (0, 18),
    );
}

#[cfg(target_os = "linux")]
#[test]
fn sushline_automatically_reflows_wrapped_prompt_with_multiple_invisible_runs() {
    use super::screen::Screen;
    use portable_pty::PtySize;

    let narrow = pty_size(8, 12);
    let wide = PtySize { cols: 40, ..narrow };
    // Two hidden runs bracket the ANSI color; no Ctrl-L follows SIGWINCH.
    let prompt = "\x01\x1b[31m\x02colored-prompt> \x01\x1b[0m\x02";
    let partial = b"abcdefghi";
    let inputrc = "set editing-mode emacs\nset horizontal-scroll-mode off\nset enable-bracketed-paste off\nset bell-style audible\n";
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", prompt);
    command.env("SUSHLINE_HISTORY", "");
    command.env("LC_ALL", "C");

    let (initial, [automatic], output) = run_pty_automatic_resize_frames(
        command,
        "colored-prompt> ",
        partial,
        narrow,
        [(wide, b"\x1b[K\x1b[2G")],
    );
    let mut screen = Screen::new(usize::from(narrow.rows), usize::from(narrow.cols));
    screen.feed(&initial);
    screen.resize(usize::from(wide.cols));
    screen.feed(&automatic);
    let rows = screen.rows_text();
    assert_eq!(rows[0], "colored-prompt> abcdefghi", "{output:?}");
    assert!(
        rows[1..].iter().all(String::is_empty),
        "stale wrapped prompt rows remain after widening: {rows:?}; {output:?}"
    );
    assert_eq!(screen.cursor(), (0, 25), "{output:?}");
    assert_eq!(
        accepted_line(&output).as_deref(),
        Some("abcdefghi"),
        "{output:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_wrapped_partial_input_with_interior_cursor_after_live_pty_growth() {
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    let mut position_keys = vec![0x01]; // C-a: beginning of line
    position_keys.extend([0x06; 13]); // C-f: move point after byte 13
    position_keys.push(0x0c); // C-l: redraw to synchronize before resize
    assert_live_resize_redisplay(
        narrow,
        &[wide],
        b"abcdefghijklmnop",
        &position_keys,
        &["P>abcdefghijklmnop"],
        (0, 15),
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_wrap_boundary_cursor_after_live_pty_growth() {
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    let mut position_keys = vec![0x01]; // C-a: beginning of line
    position_keys.extend([0x06; 10]); // Point after byte 10: last column at 12 cols
    position_keys.push(0x0c); // C-l: redraw to synchronize before resize
    assert_live_resize_redisplay(
        narrow,
        &[wide],
        b"abcdefghijklmnop",
        &position_keys,
        &["P>abcdefghijklmnop"],
        (0, 12),
    );
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_redisplay_wrap_boundary_cursor_after_live_pty_shrink_then_growth() {
    let initial = pty_size(8, 80);
    let narrow = PtySize {
        cols: 12,
        ..initial
    };
    let grown = PtySize {
        cols: 24,
        ..initial
    };
    let mut position_keys = vec![0x01]; // C-a: beginning of line
    position_keys.extend([0x06; 10]); // C-f: move point after byte 10
    position_keys.push(0x0c); // C-l: redraw to synchronize before resize
    assert_live_resize_redisplay(
        initial,
        &[narrow, grown],
        b"abcdefghijklmnop",
        &position_keys,
        &["P>abcdefghijklmnop"],
        (0, 12),
    );
}

#[cfg(target_os = "linux")]
fn assert_live_resize_redisplay(
    initial: PtySize,
    resizes: &[PtySize],
    partial: &[u8],
    before_resize_keys: &[u8],
    expected_rows: &[&str],
    expected_cursor: (usize, usize),
) {
    assert_live_resize_redisplay_with_locale(
        "C",
        initial,
        resizes,
        partial,
        before_resize_keys,
        expected_rows,
        expected_cursor,
    );
}

#[cfg(target_os = "linux")]
fn assert_live_resize_redisplay_with_locale(
    locale: &str,
    initial: PtySize,
    resizes: &[PtySize],
    partial: &[u8],
    before_resize_keys: &[u8],
    expected_rows: &[&str],
    expected_cursor: (usize, usize),
) {
    use super::host::require_oracle_host;
    use super::host_readline::{MEASURED_RELEASE, host_carries};
    use super::screen::Screen;
    use portable_pty::CommandBuilder;

    require_oracle_host();
    assert!(
        host_carries(MEASURED_RELEASE),
        "resize fixture requires Readline 8.3"
    );
    let root = tempfile::tempdir().expect("resize PTY root");
    let inputrc = "set editing-mode emacs\nset horizontal-scroll-mode off\nset enable-bracketed-paste off\nset bell-style audible\n";
    let path = root.path().join("inputrc");
    std::fs::write(&path, inputrc).expect("write resize inputrc");
    let mut outcomes = Vec::new();
    for bash in [true, false] {
        let mut command = if bash {
            let mut command = CommandBuilder::new("bash");
            command.args([
                "--noprofile",
                "--norc",
                "-i",
                "-c",
                "IFS= read -r -e -p 'P>' line; printf 'SUSHLINE_ACCEPTED:%s\\n' \"$line\"",
            ]);
            command
        } else {
            let mut command = sushline_harness_command();
            command.env("SUSHLINE_INPUTRC", inputrc);
            command.env("SUSHLINE_PROMPT", "P>");
            command.env("SUSHLINE_HISTORY", "");
            command
        };
        command.env("INPUTRC", path.to_str().expect("inputrc path"));
        command.env("HOME", root.path());
        command.env("HISTFILE", root.path().join("history"));
        command.env("LC_ALL", locale);
        command.env_remove("COLUMNS");
        command.env_remove("LINES");
        let (frame, output) =
            run_pty_resize_checkpoint(command, "P>", partial, initial, resizes, before_resize_keys);
        let resized = resizes.last().expect("at least one PTY resize");
        let mut screen = Screen::new(usize::from(resized.rows), usize::from(resized.cols));
        screen.feed(&frame);
        let rows = screen.rows_text();
        assert!(rows.len() >= expected_rows.len(), "bash={bash}: {rows:?}");
        assert_eq!(
            &rows[..expected_rows.len()],
            expected_rows,
            "bash={bash}: {output:?}"
        );
        assert!(
            rows[expected_rows.len()..].iter().all(String::is_empty),
            "bash={bash}: {rows:?}"
        );
        assert_eq!(screen.cursor(), expected_cursor, "bash={bash}: {output:?}");
        let accepted = accepted_line(&output);
        assert_eq!(
            accepted.as_deref(),
            Some(std::str::from_utf8(partial).expect("UTF-8 resize input")),
            "bash={bash}: {output:?}"
        );
        outcomes.push((rows, screen.cursor(), accepted));
    }
    assert_eq!(outcomes[0], outcomes[1]);
}

#[cfg(target_os = "linux")]
#[test]
fn sushline_c_locale_wrapped_marked_prompt_keeps_long_line_after_cursor_crossings() {
    use super::screen::Screen;

    let line = format!("{}xyz", "a".repeat(117));
    let prompt = "\x01\x1b[32m\x02P> \x01\x1b[0m\x02";
    let mut after_line = vec![0x07]; // Barrier after the long line renders.
    after_line.push(0x01); // C-a
    after_line.extend([0x06; 72]); // Approach the wrap.
    after_line.extend([0x06; 8]); // Cross it.
    after_line.extend([0x02; 8]); // Cross back.
    after_line.extend([0x07, b'\r']); // Capture, then accept.

    let mut command = sushline_harness_command();
    command.env("SUSHLINE_PROMPT", prompt);
    command.env(
        "SUSHLINE_INPUTRC",
        "set horizontal-scroll-mode off\nset bell-style audible\n",
    );
    command.env("SUSHLINE_HISTORY", "");
    command.env("LC_ALL", "C");
    let output = run_sushline_steps_with_size_until(
        command,
        &[("P> ", line.as_bytes()), ("xyz", &after_line)],
        pty_size(8, 80),
        "SUSHLINE_ACCEPTED:",
    );
    assert_eq!(
        accepted_line(&output).as_deref(),
        Some(line.as_str()),
        "{output:?}"
    );

    let bytes = output.as_bytes();
    let first_bell = bytes
        .iter()
        .position(|byte| *byte == 0x07)
        .expect("first BEL");
    let second_bell = first_bell
        + 1
        + bytes[first_bell + 1..]
            .iter()
            .position(|byte| *byte == 0x07)
            .expect("cursor-crossing BEL");
    let mut screen = Screen::new(8, 80);
    screen.feed(&bytes[..=second_bell]);
    let rows = screen.rows_text();
    let visible = rows
        .iter()
        .filter(|row| !row.is_empty())
        .cloned()
        .collect::<String>();
    assert_eq!(visible, format!("P> {line}"), "{rows:?}; {output:?}");
    assert_eq!(screen.cursor(), (0, 75), "{rows:?}; {output:?}");
}

#[cfg(unix)]
#[test]
fn unwrapped_ansi_prompt_redisplay_counts_unmarked_escapes() {
    use portable_pty::CommandBuilder;
    use std::fs;

    // Bash 5.3 PTY observation: at 10 columns, the same color prompt produces
    // different redisplay when its escapes are not marked as nonprinting.
    let root = tempfile::tempdir().expect("prompt PTY root");
    // Keep host inputrc and shell history settings out of this prompt oracle.
    let inputrc_path = root.path().join("empty-inputrc");
    fs::write(&inputrc_path, b"").expect("write empty inputrc");
    let inputrc = inputrc_path.to_string_lossy().into_owned();
    let home = root.path().to_string_lossy().into_owned();
    let history = root.path().join("history").to_string_lossy().into_owned();
    let size = pty_size(24, 10);
    // The shell emits a control-byte sentinel; C-a/C-e force redraw across the
    // narrow wrap before Enter accepts the command.
    let keys = b"printf '\\x1fBASHDONE\\n'\x01\x05\r";

    let run_bash = |prompt: &str| {
        let mut command = CommandBuilder::new("bash");
        command.env("PS1", prompt);
        command.env("INPUTRC", &inputrc);
        command.env("HISTFILE", &history);
        command.env("HOME", &home);
        command.env("LC_ALL", "C");
        command.env("PROMPT_COMMAND", "");
        command.args(["--noprofile", "--norc", "-i"]);
        run_pty_steps_with_size_until(command, &[("P>", keys)], size, "\u{1f}BASHDONE")
    };
    let bash_bare = run_bash(r"\e[31mP>\e[0m");
    let bash_marked = run_bash(r"\[\e[31m\]P>\[\e[0m\]");
    let visible_prompt = "\x1b[31mP>\x1b[0m";
    assert!(bash_bare.contains(visible_prompt), "{bash_bare:?}");
    assert!(bash_marked.contains(visible_prompt), "{bash_marked:?}");
    assert!(bash_bare.contains("\u{1f}BASHDONE"), "{bash_bare:?}");
    assert!(bash_marked.contains("\u{1f}BASHDONE"), "{bash_marked:?}");
    let bash_bare_redraw = bash_bare.split("\u{1f}BASHDONE").next().unwrap();
    let bash_marked_redraw = bash_marked.split("\u{1f}BASHDONE").next().unwrap();
    assert_ne!(bash_bare_redraw, bash_marked_redraw);
    // The final C-e redraw re-emits the last wrapped row. The 23-byte
    // command ends at logical column 4 with the bare 11-column prompt,
    // versus column 5 with the explicitly hidden, 2-column prompt.
    // This is Bash 5.3 PTY runtime evidence, not a source/API assertion.
    assert!(bash_bare_redraw.contains("\rE\\n'\r\n"), "{bash_bare:?}");
    assert!(
        bash_marked_redraw.contains("\rNE\\n'\r\n"),
        "{bash_marked:?}"
    );

    let run_sushline = |prompt: &str| {
        let mut command = sushline_harness_command();
        command.env("SUSHLINE_PROMPT", prompt);
        command.env("SUSHLINE_INPUTRC", "");
        command.env("INPUTRC", &inputrc);
        command.env("SUSHLINE_HISTORY", "");
        command.env("HOME", &home);
        command.env("LC_ALL", "C");
        run_pty_steps_with_size_until(command, &[("P>", keys)], size, "SUSHLINE_ACCEPTED:")
    };
    let sushline_bare = run_sushline("\x1b[31mP>\x1b[0m");
    let sushline_marked = run_sushline("\x01\x1b[31m\x02P>\x01\x1b[0m\x02");
    assert!(
        sushline_bare.contains("SUSHLINE_ACCEPTED:"),
        "{sushline_bare:?}"
    );
    assert!(
        sushline_marked.contains("SUSHLINE_ACCEPTED:"),
        "{sushline_marked:?}"
    );
    let expected = Some("printf '\\x1fBASHDONE\\n'".to_string());
    assert_eq!(accepted_line(&sushline_bare), expected);
    assert_eq!(accepted_line(&sushline_marked), expected);
    assert!(sushline_bare.contains(visible_prompt), "{sushline_bare:?}");
    assert!(
        sushline_marked.contains(visible_prompt),
        "{sushline_marked:?}"
    );
    let sushline_bare_redraw = sushline_bare.split("SUSHLINE_ACCEPTED:").next().unwrap();
    let sushline_marked_redraw = sushline_marked.split("SUSHLINE_ACCEPTED:").next().unwrap();
    assert_ne!(sushline_bare_redraw, sushline_marked_redraw);
    // Sushline repaints rather than using Bash's incremental bytes. Check
    // the corresponding C-a and C-e logical columns (CSI G is one-based),
    // not equality of the two implementations' complete output streams.
    for (redraw, start, end) in [(sushline_bare_redraw, 2, 5), (sushline_marked_redraw, 3, 6)] {
        assert!(
            redraw.contains(&format!("\x1b[K\x1b[2A\x1b[{start}G")),
            "{redraw:?}"
        );
        let before_accept = redraw.split("\x1b[?2004l").next().unwrap();
        assert!(
            before_accept.ends_with(&format!("\x1b[{end}G\r\r\n")),
            "{redraw:?}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_accept_same_screen_line_motion() {
    let size = pty_size(4, 20);
    let env = [("LC_ALL", "C.UTF-8")];
    for (command, keys, expected) in [
        (
            "previous-screen-line",
            "abcdefghij klmnopqrst uvwxyz\x0fX\r",
            "abcdefghXij klmnopqrst uvwxyz",
        ),
        // A double-width scalar still counts once; the argument is ignored.
        (
            "next-screen-line",
            "中abcdefghijklmnopqrstuvwxy\x01\x1b3\x0fX\r",
            "中abcdefghijklmnopqrsXtuvwxy",
        ),
    ] {
        let inputrc = format!(r#""\C-o": {command}"#);
        let bash = run_bash_readline_with_size_and_env(keys.as_bytes(), &inputrc, &[], size, &env);
        let sushline =
            run_sushline_harness_with_size_and_env(keys.as_bytes(), &inputrc, &[], size, &env);
        for output in [&bash, &sushline] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(expected),
                "{command}: {output}"
            );
        }
    }
}

#[test]
fn bash_and_sushline_expand_embedded_tab_to_tab_stops() {
    // GNU `DISPLAY_TABS` (patch 0 Bash 5.3 PTY oracle): a literal TAB via
    // quoted-insert expands to spaces up to the next multiple-of-8 stop
    // instead of rendering as `^I`. `SUSHLINE_READY>` is 15 columns, so
    // `a<TAB>b` renders 8 spaces and a lone TAB renders one space.
    let bash = run_bash_readline(b"a\x16\tb\r");
    let sushline = run_sushline_harness(b"a\x16\tb\r");
    assert_eq!(accepted_line(&bash), Some("a\tb".to_string()), "{bash}");
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
    assert!(
        bash.contains("a        b"),
        "bash must expand a<TAB>b to 8 spaces, got {bash:?}"
    );
    assert!(
        sushline.contains("a        b"),
        "sushline must expand a<TAB>b to 8 spaces, got {sushline:?}"
    );
    assert!(
        !sushline.contains("^I"),
        "sushline must not render ^I, got {sushline:?}"
    );

    let bash = run_bash_readline(b"\x16\ta\r");
    let sushline = run_sushline_harness(b"\x16\ta\r");
    assert_eq!(
        accepted_line(&sushline),
        accepted_line(&bash),
        "bash={bash}\nsushline={sushline}"
    );
    assert!(
        bash.contains("> a"),
        "bash must expand a lone TAB to one space, got {bash:?}"
    );
    assert!(
        sushline.contains("> a"),
        "sushline must expand a lone TAB to one space, got {sushline:?}"
    );
    assert!(
        !sushline.contains("^I"),
        "sushline must not render ^I, got {sushline:?}"
    );
}

#[cfg(unix)]
#[test]
fn the_prompt_is_drawn_as_given_and_the_shell_spelling_is_opt_in() {
    use portable_pty::CommandBuilder;
    use std::fs;

    // GNU Readline draws the prompt it is given: a shell expands its own
    // prompt escapes before the editor sees them, and the editor reads only
    // the invisible markers the shell hands it. Bash 5.3 PTY observations:
    // the host draws the escape the shell expanded, and it draws an escape
    // the shell left alone as the two characters it was given.
    let root = tempfile::tempdir().expect("prompt PTY root");
    let inputrc_path = root.path().join("empty-inputrc");
    fs::write(&inputrc_path, b"").expect("write empty inputrc");
    let inputrc = inputrc_path.to_string_lossy().into_owned();
    let home = root.path().to_string_lossy().into_owned();
    let history = root.path().join("history");
    let size = pty_size(24, 40);
    let keys = b"printf '\\x1fPROMPTDONE\\n'\r";

    let run_bash = |prompt: &str| {
        let mut command = CommandBuilder::new("bash");
        command.env("PS1", prompt);
        command.env("INPUTRC", &inputrc);
        command.env("HISTFILE", &history);
        command.env("HOME", &home);
        command.env("LC_ALL", "C");
        command.env("PROMPT_COMMAND", "");
        command.args(["--noprofile", "--norc", "-i"]);
        run_pty_steps_with_size_until(command, &[("B> ", keys)], size, "\u{1f}PROMPTDONE")
    };

    let run_sushline = |prompt: &str, shell_spelling: bool| {
        let mut command = sushline_harness_command();
        command.env("SUSHLINE_PROMPT", prompt);
        command.env("SUSHLINE_INPUTRC", "");
        command.env("INPUTRC", &inputrc);
        command.env("SUSHLINE_HISTORY", "");
        command.env("HOME", &home);
        command.env("LC_ALL", "C");
        if shell_spelling {
            command.env("SUSHLINE_PROMPT_SHELL_ESCAPES", "1");
        }
        run_pty_steps_with_size_until(command, &[("B> ", keys)], size, "SUSHLINE_ACCEPTED:")
    };

    // An escape the shell leaves alone reaches the editor as it was written,
    // and the editor draws the prompt it is given.
    let bash_unknown = run_bash(r"A\qB> ");
    assert!(bash_unknown.contains(r"A\qB> "), "{bash_unknown:?}");
    let sushline_unknown = run_sushline(r"A\qB> ", false);
    assert!(sushline_unknown.contains(r"A\qB> "), "{sushline_unknown:?}");

    // An escape the shell expands reaches the editor already expanded, and
    // the editor draws the prompt it is given.
    let bash_escape = run_bash(r"A\e[31mB> ");
    assert!(bash_escape.contains("\x1b[31mB> "), "{bash_escape:?}");
    let sushline_escape = run_sushline(r"A\e[31mB> ", false);
    assert!(
        sushline_escape.contains(r"A\e[31mB> "),
        "{sushline_escape:?}"
    );

    // The shell's spelling is read when the caller asks for it, and then the
    // prompt is drawn as the host draws it.
    let sushline_shell = run_sushline(r"A\e[31mB> ", true);
    assert!(sushline_shell.contains("\x1b[31mB> "), "{sushline_shell:?}");

    // The shell's spelling decodes what the shell decodes: an octal
    // escape with three digits is the byte the shell produces, and an
    // escape the shell leaves alone stays as it was written.
    let bash_octal = run_bash(r"A\101B> ");
    assert!(bash_octal.contains("AAB> "), "{bash_octal:?}");
    let sushline_octal = run_sushline(r"A\101B> ", true);
    assert!(sushline_octal.contains("AAB> "), "{sushline_octal:?}");
    let bash_literal = run_bash(r"A\qB> ");
    assert!(bash_literal.contains(r"A\qB> "), "{bash_literal:?}");
    let sushline_literal = run_sushline(r"A\qB> ", true);
    assert!(sushline_literal.contains(r"A\qB> "), "{sushline_literal:?}");

    // Controlled Bash 5.3 PTY comparisons for the second-pass quoting
    // spellings and backslash runs before `e`. These prompts contain no
    // active parameter/command expansion: escaped `$` and backtick stay
    // literal in Bash as well as in Sushline's opt-in spelling mode.
    for (raw, expected) in [
        (r"A\\B> ", r"A\B> "),
        (r#"A\"B> "#, "A\"B> "),
        (r"A\$B> ", "A$B> "),
        (r"A\`B> ", "A`B> "),
        (r"A\\eB> ", r"A\eB> "),
        (r"A\\\eB> ", "A\\\x1bB> "),
        (r"A\\\\eB> ", r"A\eB> "),
    ] {
        let bash = run_bash(raw);
        assert!(
            bash.contains(expected),
            "raw={raw:?}, expected={expected:?}: {bash:?}"
        );
        assert!(bash.contains("\u{1f}PROMPTDONE"), "raw={raw:?}: {bash:?}");

        let sushline = run_sushline(raw, true);
        assert!(
            sushline.contains(expected),
            "raw={raw:?}, expected={expected:?}: {sushline:?}"
        );
        assert!(
            sushline.contains("SUSHLINE_ACCEPTED:"),
            "raw={raw:?}: {sushline:?}"
        );
        assert_eq!(
            accepted_line(&sushline),
            Some("printf '\\x1fPROMPTDONE\\n'".to_string()),
            "raw={raw:?}: {sushline:?}"
        );
    }
}

#[test]
fn bash_and_sushline_mark_only_modified_history_lines() {
    let inputrc = "set mark-modified-lines on\n\"\\C-t\": revert-line\n";
    for (label, keys, accepted, marked, bells) in [
        ("unmodified history", &b"\x10\r"[..], "abcdef", false, 0),
        ("edited history", &b"\x10X\r"[..], "abcdefX", true, 0),
        ("reverted history", &b"\x10X\x14\r"[..], "abcdef", false, 0),
        ("erased history", &b"\x10X\x7f\r"[..], "abcdef", true, 0),
        ("undone history", &b"\x10X\x1f\r"[..], "abcdef", false, 0),
        (
            "partially undone history",
            &b"\x10X\x7fX\x1f\r"[..],
            "abcdef",
            true,
            0,
        ),
        (
            "fully undone history",
            &b"\x10X\x7fX\x1f\x1f\x1f\r"[..],
            "abcdef",
            false,
            0,
        ),
        (
            "undo erased history",
            &b"\x10X\x7f\x1f\r"[..],
            "abcdefX",
            true,
            0,
        ),
        (
            "undo all erased history",
            &b"\x10X\x7f\x1f\x1f\r"[..],
            "abcdef",
            false,
            0,
        ),
        (
            "yanked history",
            &b"Z\x15\x10\x19\r"[..],
            "abcdefZ",
            true,
            0,
        ),
        ("no-op revert", &b"\x10\x14\r"[..], "abcdef", false, 1),
        (
            "no-op backward delete",
            &b"\x10\x01\x7f\r"[..],
            "abcdef",
            false,
            1,
        ),
        ("no-op kill line", &b"\x10\x0b\r"[..], "abcdef", false, 0),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &["abcdef"]);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &["abcdef"]);
        let prefix = if marked {
            "*SUSHLINE_READY>"
        } else {
            "SUSHLINE_READY>"
        };
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(accepted),
                "{label} {editor}: {output}"
            );
            assert_eq!(bell_count(output), bells, "{label} {editor}: {output}");
            let mut screen = super::screen::Screen::new(24, 80);
            screen.feed(output.as_bytes());
            let rows = screen.rows_text();
            assert_eq!(
                rows.first().map(String::as_str),
                Some(format!("{prefix}{accepted}").as_str()),
                "{label} {editor}: {rows:?}"
            );
        }
        let mut bash_screen = super::screen::Screen::new(24, 80);
        let mut sushline_screen = super::screen::Screen::new(24, 80);
        bash_screen.feed(bash.as_bytes());
        sushline_screen.feed(sushline.as_bytes());
        assert_eq!(
            bash_screen.rows_text(),
            sushline_screen.rows_text(),
            "{label}"
        );
    }
}

#[test]
fn bash_and_sushline_do_not_mark_fresh_lines() {
    let inputrc = "set mark-modified-lines on\n\"\\C-t\": revert-line\n";
    for (label, keys, accepted) in [
        ("fresh typed", &b"abc\r"[..], "abc"),
        ("fresh reverted", &b"abc\x01X\x14\r"[..], ""),
    ] {
        let bash = run_bash_readline_with_inputrc_file_and_history(keys, inputrc, &[]);
        let sushline = run_sushline_harness_with_inputrc_and_history(keys, inputrc, &[]);
        for (editor, output) in [("bash", &bash), ("sushline", &sushline)] {
            assert_eq!(
                accepted_line(output).as_deref(),
                Some(accepted),
                "{label} {editor}: {output}"
            );
            assert_eq!(bell_count(output), 0, "{label} {editor}: {output}");
            let mut screen = super::screen::Screen::new(24, 80);
            screen.feed(output.as_bytes());
            let rows = screen.rows_text();
            assert_eq!(
                rows.first().map(String::as_str),
                Some(format!("SUSHLINE_READY>{accepted}").as_str()),
                "{label} {editor}: {rows:?}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_wrap_before_the_last_column_without_xenl() {
    let size = pty_size(8, 20);
    let keys = b"xxxxx\x7f\r";
    let bash = run_bash_readline_with_term_and_size(keys, "", Some("ansi"), size);
    let sushline = run_sushline_harness_with_term_and_size(keys, "", Some("ansi"), size);

    for output in [&bash, &sushline] {
        assert_eq!(accepted_line(output), Some("xxxx".to_string()), "{output}");
    }
    // GNU writes an explicit CRLF/CR at the logical margin and puts the next
    // cell on the second row. Sushline emits the same wrap sequence and then
    // places point on that row's second column, instead of consuming the
    // terminal's immediate-wrap column as a normal cell.
    assert!(bash.contains("SUSHLINE_READY>xxxx\r\n\rx"), "{bash}");
    assert!(sushline.contains("\r\n\r"), "{sushline}");
    assert!(sushline.contains("\u{1b}[2G"), "{sushline}");
}

#[test]
fn bash_readline_and_sushline_keep_deferred_wrap_with_xenl() {
    let size = pty_size(8, 20);
    let keys = b"xxxxx\x7f\r";
    let bash = run_bash_readline_with_term_and_size(keys, "", Some("xterm-256color"), size);
    let sushline = run_sushline_harness_with_term_and_size(keys, "", Some("xterm-256color"), size);

    for output in [&bash, &sushline] {
        assert_eq!(accepted_line(output), Some("xxxx".to_string()), "{output}");
        // With `xenl`, GNU fills the whole physical row before wrapping and
        // Sushline keeps placing point at its last column.
        assert!(output.contains("SUSHLINE_READY>xxxxx"), "{output}");
    }
    assert!(sushline.contains("\u{1b}[20G"), "{sushline}");
}

#[test]
fn sushline_uses_explicit_wrap_with_short_terminfo_boolean_section() {
    let size = pty_size(8, 20);
    let keys = b"xxxxx\x7f\r";
    let output = run_sushline_harness_with_term_and_size(keys, "", Some("dumb"), size);

    assert_eq!(accepted_line(&output), Some("xxxx".to_string()), "{output}");
    // `dumb` declares fewer booleans than the `xenl` index; its wrap bits
    // must come from the boolean section, not following string-table bytes.
    assert!(output.contains("\r\n\r"), "{output}");
    assert!(output.contains("\u{1b}[2G"), "{output}");
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_match_wrapped_wide_prompt_cursor_at_nonzero_origin() {
    use super::host::require_oracle_host;
    use super::host_readline::{MEASURED_RELEASE, host_carries};
    use super::screen::Screen;
    use portable_pty::CommandBuilder;

    require_oracle_host();
    assert!(
        c_utf8_locale_available(),
        "C.UTF-8 locale required for the wrapped-prompt fixture"
    );
    if !host_carries(MEASURED_RELEASE) {
        eprintln!("the wrapped-prompt fixture requires GNU Readline 8.3");
        return;
    }

    let root = tempfile::tempdir().expect("wrapped-prompt origin root");
    let inputrc = "set editing-mode emacs\nset horizontal-scroll-mode off\nset enable-bracketed-paste off\nset bell-style audible\n";
    let inputrc_path = root.path().join("inputrc");
    std::fs::write(&inputrc_path, inputrc).expect("write wrapped-prompt inputrc");
    let size = pty_size(8, 8);

    let mut bash = CommandBuilder::new("bash");
    let bash_tty_script = format!(
        "{BASH_TTY_SETUP}; printf '%s' '1234567'; IFS= read -r -e -p \"$PROBE_PROMPT\" line; printf 'SUSHLINE_ACCEPTED:%s\\n' \"$line\""
    );
    bash.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        bash_tty_script.as_str(),
    ]);
    bash.env("PROBE_PROMPT", "界");
    bash.env("INPUTRC", inputrc_path.to_string_lossy().as_ref());
    bash.env("HOME", root.path());
    bash.env("HISTFILE", root.path().join("history"));
    bash.env("LC_ALL", "C.UTF-8");
    bash.env_remove("BASH_ENV");
    bash.env_remove("PROMPT_COMMAND");
    bash.env_remove("COLUMNS");
    bash.env_remove("LINES");

    let mut sushline = sushline_harness_command();
    sushline.env("SUSHLINE_INPUTRC", inputrc);
    sushline.env_remove("SUSHLINE_INPUTRC_FILE");
    sushline.env_remove("SUSHLINE_BIND_LINES");
    sushline.env_remove("SUSHLINE_NUMBERED_PROMPTS");
    sushline.env_remove("SUSHLINE_PROMPT_SHELL_ESCAPES");
    sushline.env_remove("SUSHLINE_READS");
    sushline.env("SUSHLINE_PROMPT", "界");
    sushline.env("SUSHLINE_PRELUDE", "1234567");
    sushline.env("SUSHLINE_INITIAL_COLUMN", "7");
    sushline.env("SUSHLINE_HISTORY", "");
    sushline.env("LC_ALL", "C.UTF-8");
    sushline.env_remove("COLUMNS");
    sushline.env_remove("LINES");

    for (editor, command) in [("Bash", bash), ("Sushline", sushline)] {
        let (output, before_enter) =
            run_pty_steps_with_final_checkpoint(command, &[("界", b"\r")], root.path(), size);
        let transcript = String::from_utf8_lossy(&output);
        assert_eq!(
            accepted_line(&transcript).as_deref(),
            Some(""),
            "{editor}: {transcript:?}"
        );

        let mut screen = Screen::new(8, 8);
        screen.feed(&output[..before_enter]);
        let rows = screen.rows_text();
        assert_eq!(
            &rows[..2],
            &["1234567", "界"],
            "{editor} must wrap the wide prompt from the seven-cell origin: {transcript:?}"
        );
        assert_eq!(
            screen.cursor(),
            (1, 2),
            "{editor} cursor after the wrapped prompt: {transcript:?}"
        );
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
struct WrappedPromptResizeOutcome {
    rows: Vec<String>,
    cursor: (usize, usize),
}

#[cfg(target_os = "linux")]
fn wrapped_prompt_resize_outcomes(resizes: &[PtySize]) -> Option<Vec<WrappedPromptResizeOutcome>> {
    use super::host::require_oracle_host;
    use super::host_readline::{MEASURED_RELEASE, host_carries};
    use super::screen::Screen;
    use portable_pty::CommandBuilder;

    require_oracle_host();
    if !host_carries(MEASURED_RELEASE) {
        eprintln!("the wrapped-prompt resize fixture requires GNU Readline 8.3");
        return None;
    }
    let root = tempfile::tempdir().expect("wrapped-prompt resize root");
    let inputrc = "set editing-mode emacs\nset horizontal-scroll-mode off\nset enable-bracketed-paste off\nset bell-style audible\n";
    let inputrc_path = root.path().join("inputrc");
    std::fs::write(&inputrc_path, inputrc).expect("write wrapped-prompt inputrc");
    let prompt = "LONGPROMPT012\n3456789>";
    let initial = pty_size(8, 12);
    let final_size = *resizes.last().expect("at least one resize");
    let mut outcomes = Vec::new();

    for bash in [true, false] {
        let mut command = if bash {
            let mut command = CommandBuilder::new("bash");
            command.args([
                "--noprofile",
                "--norc",
                "-i",
                "-c",
                "IFS= read -r -e -p \"$PROBE_PROMPT\" line; printf 'SUSHLINE_ACCEPTED:%s\\n' \"$line\"",
            ]);
            command.env("PROBE_PROMPT", prompt);
            command.env_remove("BASH_ENV");
            command.env_remove("PROMPT_COMMAND");
            command
        } else {
            let mut command = sushline_harness_command();
            command.env("SUSHLINE_INPUTRC", inputrc);
            command.env("SUSHLINE_PROMPT", prompt);
            command.env("SUSHLINE_HISTORY", "");
            command.env("SUSHLINE_PRELUDE", "");
            command.env_remove("SUSHLINE_INPUTRC_FILE");
            command.env_remove("SUSHLINE_BIND_LINES");
            command.env_remove("SUSHLINE_NUMBERED_PROMPTS");
            command.env_remove("SUSHLINE_PROMPT_SHELL_ESCAPES");
            command.env_remove("SUSHLINE_READS");
            command.env_remove("SUSHLINE_INITIAL_COLUMN");
            command.env_remove("SUSHLINE_ACCEPTED_HEX");
            command
        };
        command.env(
            "INPUTRC",
            inputrc_path.to_str().expect("wrapped-prompt inputrc path"),
        );
        command.env("HOME", root.path());
        command.env("HISTFILE", root.path().join("history"));
        command.env("LC_ALL", "C");
        command.env_remove("COLUMNS");
        command.env_remove("LINES");

        let (frame, output) = run_pty_resize_checkpoint(
            command,
            "3456789>",
            b"abcdefghijklmnop",
            initial,
            resizes,
            b"",
        );
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("abcdefghijklmnop"),
            "bash={bash}: {output:?}"
        );
        let mut screen = Screen::new(usize::from(final_size.rows), usize::from(final_size.cols));
        screen.feed(&frame);
        outcomes.push(WrappedPromptResizeOutcome {
            rows: screen.rows_text(),
            cursor: screen.cursor(),
        });
    }

    assert_eq!(outcomes[0], outcomes[1]);
    Some(outcomes)
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_wrapped_prompt_settles_after_explicit_redraw_following_widening() {
    use portable_pty::PtySize;

    let initial = pty_size(8, 12);
    let widened = PtySize {
        cols: 40,
        ..initial
    };
    let Some(outcomes) = wrapped_prompt_resize_outcomes(&[widened]) else {
        return;
    };
    for (bash, outcome) in [(true, &outcomes[0]), (false, &outcomes[1])] {
        // The checkpoint helper follows the automatic resize redisplay with
        // Ctrl-L. This pins agreement after a full redraw only.
        assert_eq!(
            &outcome.rows[..2],
            &["LONGPROMPT012", "3456789>abcdefghijklmnop"],
            "bash={bash}: {:?}",
            outcome.rows
        );
        assert_eq!(outcome.cursor, (1, 24), "bash={bash}: {:?}", outcome.rows);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_match_wrapped_prompt_after_successive_resizes() {
    use portable_pty::PtySize;

    let initial = pty_size(8, 12);
    let widened = PtySize {
        cols: 40,
        ..initial
    };
    let Some(outcomes) = wrapped_prompt_resize_outcomes(&[widened, initial]) else {
        return;
    };
    for (bash, outcome) in [(true, &outcomes[0]), (false, &outcomes[1])] {
        assert!(
            outcome
                .rows
                .iter()
                .any(|row| row.starts_with("LONGPROMPT01")),
            "bash={bash}: {:?}",
            outcome.rows
        );
        assert!(
            outcome.rows.iter().any(|row| row.starts_with("3456789>")),
            "bash={bash}: {:?}",
            outcome.rows
        );
    }
}

#[test]
fn sushline_multibyte_colored_prompt_redraw_preserves_nonzero_start_column() {
    if !c_utf8_locale_available() {
        return;
    }

    let line = format!("echo \"{}\"", "x".repeat(90));
    let keys = [line.as_bytes(), b"\x01\x05\x0c\r"].concat();
    let mut command = sushline_harness_command();
    command.env("LC_ALL", "C.UTF-8");
    command.env("SUSHLINE_PROMPT", r"⨯ \[\e[32m\]green\[\e[0m\] $ ");
    command.env("SUSHLINE_PROMPT_SHELL_ESCAPES", "1");
    // Model command output that leaves the cursor at column 3 without a newline.
    command.env("SUSHLINE_PRELUDE", "abc");
    command.env("SUSHLINE_INITIAL_COLUMN", "3");
    command.env("SUSHLINE_HISTORY", "");

    let output = run_sushline_steps_with_size_until(
        command,
        &[("$ ", keys.as_slice())],
        pty_size(24, 80),
        "SUSHLINE_ACCEPTED:",
    );
    assert_eq!(
        accepted_line(&output).as_deref(),
        Some(line.as_str()),
        "{output}"
    );

    let mut screen = super::screen::Screen::new(24, 80);
    screen.feed(output.as_bytes());
    let rows = screen.rows_text();
    assert!(
        rows.iter().any(|row| row.starts_with("   ⨯ green $ echo")),
        "redraw must keep the multibyte colored prompt after the initial column: {rows:?}\n{output}"
    );
}

/// The local Sushline regression for the reported multiline SGR prompt: the
/// automatic-widening full redraw sets green for the tail and resets before
/// the typed buffer.
#[cfg(target_os = "linux")]
#[test]
fn sushline_signal_widen_restores_multiline_prompt_foreground() {
    let root = tempfile::tempdir().expect("colored resize fixture root");
    let (initial, automatic, output) = run_sgr_widen_fixture(root.path(), false);

    assert_sgr_widen_cells(
        &initial,
        &automatic,
        "Sushline",
        super::screen::Foreground::Ansi(32),
        &output,
        1,
    );
    assert_eq!(
        accepted_line(&output).as_deref(),
        Some("abcdefghijklmnop"),
        "{output:?}"
    );
}

/// Pinned GNU side of the automatic 12→40 SIGWINCH multiline SGR prompt case.
/// GNU leaves the eight prompt-tail cells at default foreground; Sushline's
/// green-tail behavior is asserted once by
/// `sushline_signal_widen_restores_multiline_prompt_foreground`. The expected
/// foreground is pinned to Readline 8.3-p6 source SHA-256
/// `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`.
#[cfg(target_os = "linux")]
#[test]
fn bash_signal_widen_keeps_multiline_prompt_tail_at_default_foreground() {
    use super::host::require_oracle_host;
    use super::host_readline::{MEASURED_RELEASE, host_carries};
    use super::screen::Foreground;

    require_oracle_host();
    if !host_carries(MEASURED_RELEASE) {
        eprintln!("the colored resize fixture requires GNU Readline 8.3");
        return;
    }

    let root = tempfile::tempdir().expect("paired colored resize fixture root");
    let (initial, automatic, output) = run_sgr_widen_fixture(root.path(), true);
    assert_sgr_widen_cells(
        &initial,
        &automatic,
        "Bash",
        Foreground::Default,
        &output,
        2,
    );
    assert_eq!(
        accepted_line(&output).as_deref(),
        Some("abcdefghijklmnop"),
        "{output:?}"
    );
}

/// Automatic 12→40 SIGWINCH for the fixed wrapped prompt: GNU Readline 8.3-p6
/// keeps its prior wrapped-prompt rows (`LONGPROMPT01`/`2`) and only rewrites
/// the input rows, while Sushline redraws the complete prompt, pinned to the
/// p6 source SHA-256
/// `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`.
/// This paired case covers only that fixed prompt and input width change; it
/// is not general automatic-resize or Unicode-width parity.
#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_automatic_widening_pins_p6_prompt_rendering() {
    use super::host::require_oracle_host;
    use super::host_readline::{MEASURED_RELEASE, host_carries};
    use super::screen::Screen;
    use portable_pty::{CommandBuilder, PtySize};

    require_oracle_host();
    if !host_carries(MEASURED_RELEASE) {
        eprintln!("the wrapped-prompt fixture requires GNU Readline 8.3");
        return;
    }

    let root = tempfile::tempdir().expect("automatic wrapped-prompt resize root");
    let inputrc = "set editing-mode emacs\nset horizontal-scroll-mode off\nset enable-bracketed-paste off\nset bell-style audible\n";
    let path = root.path().join("inputrc");
    std::fs::write(&path, inputrc).expect("write resize inputrc");
    let prompt = "LONGPROMPT012\n3456789>";
    let initial = pty_size(8, 12);
    let widened = PtySize {
        cols: 40,
        ..initial
    };
    for bash in [true, false] {
        let mut command = if bash {
            let mut command = CommandBuilder::new("bash");
            command.args([
                "--noprofile",
                "--norc",
                "-i",
                "-c",
                "IFS= read -r -e -p \"$PROBE_PROMPT\" line; printf 'SUSHLINE_ACCEPTED:%s\\n' \"$line\"",
            ]);
            command.env("PROBE_PROMPT", prompt);
            command
        } else {
            let mut command = sushline_harness_command();
            command.env("SUSHLINE_INPUTRC", inputrc);
            command.env("SUSHLINE_PROMPT", prompt);
            command.env("SUSHLINE_HISTORY", "");
            command
        };
        command.env("INPUTRC", path.to_str().expect("inputrc path"));
        command.env("HOME", root.path());
        command.env("HISTFILE", root.path().join("history"));
        command.env("LC_ALL", "C");
        command.env_remove("COLUMNS");
        command.env_remove("LINES");
        let (initial_frame, [automatic_frame], output) = run_pty_automatic_resize_frames(
            command,
            "3456789>",
            b"abcdefghijklmnop",
            initial,
            [(widened, margin_tail(bash))],
        );
        let mut screen = Screen::new(8, 12);
        screen.feed(&initial_frame);
        screen.resize(40);
        screen.feed(&automatic_frame);
        let rows = screen.rows_text();
        // GNU erases and rewrites only the input rows, leaving the prior
        // wrapped prompt rows on the screen, while Sushline reflows the whole
        // prompt for this fixed 12→40 case.
        let (expected_rows, expected_cursor) = if bash {
            (
                &["LONGPROMPT01", "2", "3456789>abcdefghijklmnop"][..],
                (2, 24),
            )
        } else {
            (&["LONGPROMPT012", "3456789>abcdefghijklmnop"][..], (1, 24))
        };
        assert_eq!(
            &rows[..expected_rows.len()],
            expected_rows,
            "bash={bash}: {output:?}"
        );
        assert!(
            rows[expected_rows.len()..].iter().all(String::is_empty),
            "bash={bash}: {rows:?}"
        );
        assert_eq!(screen.cursor(), expected_cursor, "bash={bash}: {output:?}");
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("abcdefghijklmnop"),
            "bash={bash}: {output:?}"
        );
    }
}

/// Paired automatic 12→40→80 SIGWINCH frames without intervening edits,
/// pinned to the p6 source SHA-256
/// `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`.
/// GNU Readline 8.3-p6 keeps its prior wrapped-prompt rows in both frames,
/// while Sushline redraws the complete prompt in both frames. This paired
/// sequence covers only that fixed prompt and input at those widths; it is not
/// general automatic-resize or Unicode-width parity, and redraw bytes are not
/// compared.
#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_paired_automatic_widenings_pin_p6_prompt_rendering() {
    use super::host::require_oracle_host;
    use super::host_readline::{MEASURED_RELEASE, host_carries};
    use super::screen::Screen;
    use portable_pty::{CommandBuilder, PtySize};

    require_oracle_host();
    if !host_carries(MEASURED_RELEASE) {
        eprintln!("the wrapped-prompt fixture requires GNU Readline 8.3");
        return;
    }

    let root = tempfile::tempdir().expect("paired automatic wrapped-prompt resize root");
    let inputrc = "set editing-mode emacs\nset horizontal-scroll-mode off\nset enable-bracketed-paste off\nset bell-style audible\n";
    let path = root.path().join("inputrc");
    std::fs::write(&path, inputrc).expect("write resize inputrc");
    let prompt = "LONGPROMPT012\n3456789>";
    let initial = pty_size(8, 12);
    let first = PtySize {
        cols: 40,
        ..initial
    };
    let second = PtySize {
        cols: 80,
        ..initial
    };
    for bash in [true, false] {
        let mut command = if bash {
            let mut command = CommandBuilder::new("bash");
            command.args([
                "--noprofile",
                "--norc",
                "-i",
                "-c",
                "IFS= read -r -e -p \"$PROBE_PROMPT\" line; printf 'SUSHLINE_ACCEPTED:%s\\n' \"$line\"",
            ]);
            command.env("PROBE_PROMPT", prompt);
            command
        } else {
            let mut command = sushline_harness_command();
            command.env("SUSHLINE_INPUTRC", inputrc);
            command.env("SUSHLINE_PROMPT", prompt);
            command.env("SUSHLINE_HISTORY", "");
            command
        };
        command.env("INPUTRC", path.to_str().expect("inputrc path"));
        command.env("HOME", root.path());
        command.env("HISTFILE", root.path().join("history"));
        command.env("LC_ALL", "C");
        command.env_remove("COLUMNS");
        command.env_remove("LINES");
        let (initial_frame, [first_frame, second_frame], output) = run_pty_automatic_resize_frames(
            command,
            "3456789>",
            b"abcdefghijklmnop",
            initial,
            [
                (first, margin_tail(bash)),
                (second, if bash { b"" } else { b"\x1b[K\x1b[25G" }),
            ],
        );
        let mut screen = Screen::new(8, 12);
        screen.feed(&initial_frame);
        screen.resize(40);
        screen.feed(&first_frame);
        let first_rows = screen.rows_text();
        let first_cursor = screen.cursor();
        let (expected_first_rows, expected_first_cursor) = if bash {
            (
                &["LONGPROMPT01", "2", "3456789>abcdefghijklmnop"][..],
                (2, 24),
            )
        } else {
            (&["LONGPROMPT012", "3456789>abcdefghijklmnop"][..], (1, 24))
        };
        assert_eq!(
            &first_rows[..expected_first_rows.len()],
            expected_first_rows,
            "bash={bash} first frame: {output:?}"
        );
        assert!(
            first_rows[expected_first_rows.len()..]
                .iter()
                .all(String::is_empty),
            "bash={bash} first frame: {first_rows:?}"
        );
        assert_eq!(
            first_cursor, expected_first_cursor,
            "bash={bash} first cursor: {output:?}"
        );
        screen.resize(80);
        screen.feed(&second_frame);
        let second_rows = screen.rows_text();
        let second_cursor = screen.cursor();
        let (expected_second_rows, expected_second_cursor) = if bash {
            (
                &["LONGPROMPT01", "2", "3456789>abcdefghijklmnop"][..],
                (2, 24),
            )
        } else {
            (&["LONGPROMPT012", "3456789>abcdefghijklmnop"][..], (1, 24))
        };
        assert_eq!(
            &second_rows[..expected_second_rows.len()],
            expected_second_rows,
            "bash={bash} second frame: {output:?}"
        );
        assert!(
            second_rows[expected_second_rows.len()..]
                .iter()
                .all(String::is_empty),
            "bash={bash} second frame: {second_rows:?}"
        );
        assert_eq!(
            second_cursor, expected_second_cursor,
            "bash={bash} second cursor: {output:?}"
        );
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some("abcdefghijklmnop"),
            "bash={bash}: {output:?}"
        );
    }
}

#[test]
fn screen_tab_clamps_to_the_right_margin_without_an_in_range_stop() {
    use super::screen::Screen;

    let mut screen = Screen::new(2, 16);
    screen.feed(b"123456789012345\t> x");

    let rows = screen.rows_text();
    assert_eq!(rows[0], "123456789012345>");
    assert_eq!(rows[1], " x");
    assert_eq!(screen.cursor(), (1, 2));
}

fn prefix_through_unique_byte(bytes: &[u8], marker: u8) -> Option<&[u8]> {
    let mut positions = bytes
        .iter()
        .enumerate()
        .filter_map(|(index, byte)| (*byte == marker).then_some(index));
    let marker = positions.next()?;
    if positions.next().is_some() {
        return None;
    }
    Some(&bytes[..=marker])
}

#[test]
fn pre_enter_checkpoint_keeps_carriage_return_before_marker() {
    use super::screen::Screen;

    // The CR may arrive in a different PTY read from the cursor move.
    let mut output = b"\x1b[2G".to_vec();
    output.extend_from_slice(b"\r\x07\r\n");
    let frame = prefix_through_unique_byte(&output, b'\x07').expect("unique bell checkpoint");

    let mut screen = Screen::new(2, 24);
    screen.feed(frame);
    assert_eq!(screen.cursor(), (0, 0));
}

#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_keep_cursor_after_literal_tab_prompt_at_wrap() {
    use super::host::require_oracle_host;
    use super::host_readline::{MEASURED_RELEASE, host_carries};
    use super::screen::Screen;
    use portable_pty::CommandBuilder;

    require_oracle_host();
    assert!(host_carries(MEASURED_RELEASE));
    let root = tempfile::tempdir().expect("TAB prompt PTY root");
    let inputrc = root.path().join("inputrc");
    let inputrc_text = "set horizontal-scroll-mode off\nset enable-bracketed-paste off\n";
    std::fs::write(&inputrc, inputrc_text).expect("write TAB prompt inputrc");
    let size = pty_size(8, 24);
    let prompt = "123456789012345\t1234567> ";
    let mut reference = None;

    for bash in [true, false] {
        let mut command = if bash {
            let mut command = CommandBuilder::new("bash");
            let bash_tty_script = format!(
                "{BASH_TTY_SETUP}; IFS= read -r -e -p \"$PROMPT\" line; printf 'SUSHLINE_ACCEPTED:%s\\n' \"$line\""
            );
            command.args([
                "--noprofile",
                "--norc",
                "-i",
                "-c",
                bash_tty_script.as_str(),
            ]);
            command
        } else {
            let mut command = sushline_harness_command();
            command.env("SUSHLINE_INPUTRC", inputrc_text);
            command.env("SUSHLINE_PROMPT", prompt);
            command.env("SUSHLINE_HISTORY", "");
            command
        };
        command.env("PROMPT", prompt);
        command.env("INPUTRC", &inputrc);
        command.env("HOME", root.path());
        command.env("HISTFILE", root.path().join("history"));
        command.env("TERM", "xterm");
        command.env("LC_ALL", "C");
        command.env_remove("COLUMNS");
        command.env_remove("LINES");

        // Ctrl-H at point zero rings without changing the line. Its BEL
        // acknowledges Ctrl-A's edit frame before Enter adds its own CRLF.
        let (output, before_enter) = run_pty_steps_with_final_checkpoint(
            command,
            &[("> ", b"x"), ("x", b"\x01\x08"), ("\x07", b"\r")],
            root.path(),
            size,
        );
        let output_text = String::from_utf8_lossy(&output);
        assert_eq!(
            accepted_line(output_text.as_ref()),
            Some("x".to_string()),
            "Bash={bash}: {output_text:?}"
        );
        let pre_enter = prefix_through_unique_byte(&output[..before_enter], b'\x07')
            .expect("unique bell checkpoint");
        let mut screen = Screen::new(8, 24);
        screen.feed(pre_enter);
        let rows = screen.rows_text();
        let input_row = rows
            .iter()
            .rposition(|row| row.starts_with(" x"))
            .expect("rendered TAB prompt's wrapped input row");
        assert!(input_row > 0, "Bash={bash}: {rows:?}");
        assert_eq!(
            rows[input_row - 1],
            "123456789012345 1234567>",
            "Bash={bash}: {rows:?}"
        );
        assert_eq!(screen.cursor(), (input_row, 1), "Bash={bash}: {rows:?}");
        let observation = (
            rows[input_row - 1].clone(),
            rows[input_row].clone(),
            screen.cursor(),
        );
        if let Some(expected) = reference.as_ref() {
            assert_eq!(&observation, expected, "Bash={bash}: {rows:?}");
        } else {
            reference = Some(observation);
        }
    }
}

/// Measure editor geometry after external SIGSTOP/SIGCONT against no-signal
/// controls for pinned GNU Bash and Sushline.
///
/// SIGWINCH is ignored and verified while each read is active. The paired
/// controls distinguish a stop/continue effect from each editor's ordinary
/// resize/redraw handling; they also avoid presuming that exact compatibility
/// requires retaining stale geometry. The terminal wraps printed text at its
/// physical width, so cursor movement—not visible line wrapping—makes editor
/// geometry observable.
#[cfg(target_os = "linux")]
#[test]
fn bash_and_sushline_measure_geometry_after_external_sigstop_sigcont() {
    use super::host::require_oracle_host;
    use super::host_readline::{MEASURED_RELEASE, host_carries};
    use super::screen::Screen;
    use portable_pty::{CommandBuilder, PtySize};

    require_oracle_host();
    assert!(
        host_carries(MEASURED_RELEASE),
        "SIGCONT fixture requires Readline 8.3"
    );
    let wide = pty_size(8, 80);
    let narrow = PtySize { cols: 12, ..wide };
    let partial = b"abcdefghijklmnop";
    let mut position_keys = vec![0x01];
    position_keys.extend([0x06; 13]);
    position_keys.push(0x0c);
    let inputrc = "set editing-mode emacs\nset horizontal-scroll-mode off\nset enable-bracketed-paste off\nset bell-style audible\n";
    let root = tempfile::tempdir().expect("SIGCONT PTY root");
    let path = root.path().join("inputrc");
    std::fs::write(&path, inputrc).expect("write SIGCONT inputrc");

    let bash = || {
        let mut command = CommandBuilder::new("bash");
        command.env("INPUTRC", path.to_str().expect("inputrc path"));
        command.env("HOME", root.path());
        command.env("HISTFILE", root.path().join("history"));
        command.env("LC_ALL", "C");
        command.env_remove("COLUMNS");
        command.env_remove("LINES");
        let bash_tty_script = format!(
            "trap '' WINCH; {BASH_TTY_SETUP}; IFS= read -r -e -p 'P>' line; printf 'SUSHLINE_ACCEPTED:%s\n' \"$line\""
        );
        command.args([
            "--noprofile",
            "--norc",
            "-i",
            "-c",
            bash_tty_script.as_str(),
        ]);
        command
    };
    let sushline = || {
        let mut command = sushline_harness_command_ignoring_winch();
        command.env("SUSHLINE_INPUTRC", inputrc);
        command.env("SUSHLINE_PROMPT", "P>");
        command.env("SUSHLINE_HISTORY", "");
        command.env("HOME", root.path());
        command.env("HISTFILE", root.path().join("history-sush"));
        command.env("LC_ALL", "C");
        command.env_remove("COLUMNS");
        command.env_remove("LINES");
        command
    };

    let (bash_frame, bash_output) =
        run_pty_resume_resize_checkpoint(bash(), "P>", partial, wide, narrow, &position_keys, true);
    let (bash_control_frame, bash_control_output) = run_pty_resume_resize_checkpoint(
        bash(),
        "P>",
        partial,
        wide,
        narrow,
        &position_keys,
        false,
    );
    let (sush_frame, sush_output) = run_pty_resume_resize_checkpoint(
        sushline(),
        "P>",
        partial,
        wide,
        narrow,
        &position_keys,
        true,
    );
    let (sush_control_frame, sush_control_output) = run_pty_resume_resize_checkpoint(
        sushline(),
        "P>",
        partial,
        wide,
        narrow,
        &position_keys,
        false,
    );

    for (editor, output) in [
        ("Bash after SIGCONT", &bash_output),
        ("Bash control", &bash_control_output),
        ("Sushline after SIGCONT", &sush_output),
        ("Sushline control", &sush_control_output),
    ] {
        assert_eq!(
            accepted_line(output).as_deref(),
            Some("abcdefghijklmnop"),
            "{editor}: {output:?}"
        );
    }

    let cursor = |frame: &[u8]| {
        let mut screen = Screen::new(usize::from(narrow.rows), usize::from(narrow.cols));
        screen.feed(frame);
        screen.cursor()
    };
    let bash_cursor = cursor(&bash_frame);
    let control_cursor = cursor(&bash_control_frame);
    let sushline_cursor = cursor(&sush_frame);
    let sushline_control_cursor = cursor(&sush_control_frame);
    assert_eq!(
        control_cursor,
        (1, 2),
        "without SIGCONT, ignored SIGWINCH must leave GNU Readline geometry stale: {bash_control_output:?}"
    );
    assert_eq!(
        bash_cursor, control_cursor,
        "external SIGSTOP/SIGCONT must match the pinned Bash no-signal control for this setup: {bash_output:?}"
    );
    assert_eq!(
        sushline_control_cursor,
        (0, 2),
        "Sushline redraw should use current PTY geometry even with SIGWINCH ignored: {sush_control_output:?}"
    );
    assert_eq!(
        sushline_cursor, sushline_control_cursor,
        "external SIGSTOP/SIGCONT should not change Sushline's ordinary redraw geometry: {sush_output:?}"
    );
}
