//! Horizontal-scroll compatibility cases compare screen/cursor outcomes across
//! tested widths, input batches, and locales. The replay helper is a partial
//! screen model; this module records fixture outcomes and the guide summarizes
//! the compatibility scope and evidence limits.

use super::pty::*;
use portable_pty::{CommandBuilder, PtySize};
use unicode_width::UnicodeWidthChar;

// Cell-width screen replay for tested ASCII and Unicode cases, not a full
// terminal emulator. It ignores SGR and attaches zero-width marks to the last
// occupied cell. Compare cells/cursor, not redisplay bytes: Bash updates incrementally.
fn screen(output: &str, columns: usize) -> (String, usize) {
    let mut rows = vec![vec![String::from(" "); columns]];
    let (mut row, mut col) = (0_usize, 0_usize);
    let mut chars = output.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            assert_eq!(chars.next(), Some('['), "unsupported escape: {output:?}");
            let mut params = String::new();
            let op = loop {
                let ch = chars.next().expect("complete CSI");
                if ('@'..='~').contains(&ch) {
                    break ch;
                }
                params.push(ch);
            };
            let n = params.parse::<usize>().unwrap_or(1).max(1);
            match op {
                'G' => col = n - 1,
                'A' => row = row.saturating_sub(n),
                'B' => row += n,
                'C' => col += n,
                'D' => col = col.saturating_sub(n),
                'K' | 'J' => {
                    for cell in &mut rows[row][col.min(columns)..] {
                        *cell = String::from(" ");
                    }
                    if op == 'J' {
                        rows.truncate(row + 1);
                    }
                }
                '@' => {
                    for _ in 0..n {
                        rows[row].insert(col, String::from(" "));
                        rows[row].pop();
                    }
                }
                'P' => {
                    for _ in 0..n {
                        rows[row].remove(col);
                        rows[row].push(String::from(" "));
                    }
                }
                'h' | 'l' | 'm' => {}
                _ => panic!("unsupported CSI {params}{op:?}: {output:?}"),
            }
        } else {
            match ch {
                '\r' => col = 0,
                '\n' => row += 1,
                '\x08' => col = col.saturating_sub(1),
                '\x07' => {}
                ch if !ch.is_control() => {
                    let width = UnicodeWidthChar::width(ch).unwrap_or(0);
                    if width == 0 {
                        let mut base = col.min(columns).saturating_sub(1);
                        while base > 0 && rows[row][base].is_empty() {
                            base -= 1;
                        }
                        if !rows[row][base].is_empty() {
                            rows[row][base].push(ch);
                        }
                        continue;
                    }
                    if col + width > columns {
                        row += 1;
                        col = 0;
                    }
                    if rows.len() <= row {
                        rows.resize_with(row + 1, || vec![String::from(" "); columns]);
                    }
                    rows[row][col] = ch.to_string();
                    for continuation in 1..width {
                        rows[row][col + continuation].clear();
                    }
                    col += width;
                }
                _ => panic!("nonprinting screen character {ch:?}: {output:?}"),
            }
        }
        if rows.len() <= row {
            rows.resize_with(row + 1, || vec![String::from(" "); columns]);
        }
    }
    (rows[row].concat().trim_end().to_string(), col)
}

fn checkpoints(bash: bool, columns: u16, prompt: &str, steps: &[Vec<u8>]) -> Vec<(String, usize)> {
    checkpoints_with_locale(bash, columns, prompt, steps, "C")
}

fn checkpoints_with_locale(
    bash: bool,
    columns: u16,
    prompt: &str,
    steps: &[Vec<u8>],
    locale: &str,
) -> Vec<(String, usize)> {
    checkpoints_with_locale_and_horizontal_scroll(bash, columns, prompt, steps, locale, true)
}

fn checkpoints_with_locale_and_horizontal_scroll(
    bash: bool,
    columns: u16,
    prompt: &str,
    steps: &[Vec<u8>],
    locale: &str,
    enabled: bool,
) -> Vec<(String, usize)> {
    checkpoint_outputs_with_locale_and_horizontal_scroll(
        bash, columns, prompt, steps, locale, enabled,
    )
    .iter()
    .map(|out| screen(out, columns as usize))
    .collect()
}

fn horizontal_scroll_command(
    bash: bool,
    prompt: &str,
    dir: &std::path::Path,
    locale: &str,
    horizontal_scroll_mode: bool,
) -> CommandBuilder {
    let mode = if horizontal_scroll_mode { "on" } else { "off" };
    let inputrc = format!(
        "set horizontal-scroll-mode {mode}\nset enable-bracketed-paste off\nset bell-style audible\n"
    );
    let mut command = if bash {
        let path = dir.join("inputrc");
        std::fs::write(&path, inputrc).unwrap();
        let mut command = CommandBuilder::new("bash");
        command.env("INPUTRC", path.to_str().unwrap());
        command.args([
            "--noprofile",
            "--norc",
            "-i",
            "-c",
            &format!(
                "IFS= read -r -e -p {} line; printf 'SUSHLINE_ACCEPTED:%s\\n' \"$line\"",
                shell_single_quote(prompt)
            ),
        ]);
        command
    } else {
        let mut command = sushline_harness_command();
        command.env("SUSHLINE_INPUTRC", inputrc);
        command.env("SUSHLINE_PROMPT", prompt);
        command.env("SUSHLINE_HISTORY", "");
        command
    };
    command.env("LC_ALL", locale);
    command
}

fn checkpoint_outputs_with_locale(
    bash: bool,
    columns: u16,
    prompt: &str,
    steps: &[Vec<u8>],
    locale: &str,
) -> Vec<String> {
    checkpoint_outputs_with_locale_and_horizontal_scroll(bash, columns, prompt, steps, locale, true)
}

fn checkpoint_outputs_with_locale_and_horizontal_scroll(
    bash: bool,
    columns: u16,
    prompt: &str,
    steps: &[Vec<u8>],
    locale: &str,
    horizontal_scroll_mode: bool,
) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let command =
        horizontal_scroll_command(bash, prompt, dir.path(), locale, horizontal_scroll_mode);
    let wait_prompt = prompt.replace(['\x01', '\x02'], "");
    // A prompt with several lines is awaited on its last line, the one the
    // editor draws on.
    let wait_prompt = wait_prompt
        .rsplit('\n')
        .next()
        .unwrap_or(wait_prompt.as_str())
        .to_owned();
    run_pty_checkpoints(
        command,
        &wait_prompt,
        steps,
        PtySize {
            rows: 24,
            cols: columns,
            pixel_width: 0,
            pixel_height: 0,
        },
    )
}

/// The checkpoint frames as raw bytes, so a caller can observe output that
/// is not valid UTF-8.
fn checkpoint_outputs_raw_with_locale(
    bash: bool,
    columns: u16,
    prompt: &str,
    steps: &[Vec<u8>],
    locale: &str,
) -> Vec<Vec<u8>> {
    let dir = tempfile::tempdir().unwrap();
    let command = horizontal_scroll_command(bash, prompt, dir.path(), locale, true);
    let wait_prompt = prompt.replace(['\x01', '\x02'], "");
    run_pty_checkpoints_raw(
        command,
        &wait_prompt,
        steps,
        PtySize {
            rows: 24,
            cols: columns,
            pixel_width: 0,
            pixel_height: 0,
        },
    )
}

#[test]
fn bash_readline_and_sushline_horizontal_scroll_prompt_and_ascii_point_movement() {
    let mut steps = vec![vec![b'a']; 90];
    steps.push(vec![1]); // beginning-of-line restores the prompt
    for bash in [true, false] {
        let frames = checkpoints(bash, 80, READY_PROMPT, &steps);
        // Both bytewise trajectories start scrolling at logical width 78.
        assert_eq!(
            frames[89],
            (format!("<{}", "a".repeat(52)), 53),
            "bash={bash}"
        );
        assert_eq!(
            frames[90],
            (format!("{READY_PROMPT}{}>", "a".repeat(63)), 15),
            "bash={bash}"
        );
    }
    let mut steps = vec![vec![b'a'; 30], vec![1]];
    steps.extend(vec![vec![6]; 12]); // forward-char across the right edge
    steps.push(vec![1]);
    for bash in [true, false] {
        let frames = checkpoints(bash, 12, "P>", &steps);
        assert_eq!(
            frames[1],
            (format!("P>{}>", "a".repeat(8)), 2),
            "bash={bash}"
        );
        assert_eq!(
            frames[9],
            (format!("<{}>", "a".repeat(9)), 6),
            "bash={bash}"
        );
        assert_eq!(
            frames[13],
            (format!("<{}>", "a".repeat(9)), 6),
            "bash={bash}"
        );
        assert_eq!(frames[14], frames[1], "bash={bash}");
    }
}

#[test]
fn bash_readline_and_sushline_horizontal_scroll_retains_margin_between_batches() {
    let text = "0123456789".repeat(10);
    for chunk in [1, 10, 100] {
        let mut steps: Vec<Vec<u8>> = text.as_bytes().chunks(chunk).map(<[u8]>::to_vec).collect();
        let end = steps.len() - 1;
        steps.push(vec![1]);
        steps.push(vec![5]);
        for bash in [true, false] {
            let frames = checkpoints(bash, 80, "P>", &steps);
            // Both editors read the available input as one batch, so the
            // window is the batch's: the last 51 bytes of the line for a
            // batch that arrives at once, and the bytewise window for a
            // batch that arrives one byte at a time.
            let (start, col) = match chunk {
                1 => (25, 76),
                10 => (29, 72),
                _ => (49, 52),
            };
            assert_eq!(
                frames[end],
                (format!("<{}", &text[start..]), col),
                "bash={bash}, chunk={chunk}"
            );
            assert_eq!(
                frames[end + 1],
                (format!("P>{}>", &text[..76]), 2),
                "bash={bash}, chunk={chunk}"
            );
            assert_eq!(
                frames[end + 2],
                (format!("<{}", &text[49..]), 52),
                "bash={bash}, chunk={chunk}"
            );
        }
    }
}

#[test]
fn bash_readline_and_sushline_horizontal_scroll_counts_hidden_ansi_prompt() {
    let prompt = "\x01\x1b[31m\x02P>\x01\x1b[0m\x02";
    let steps = vec![vec![b'a'; 90]];
    for bash in [true, false] {
        let plain = checkpoints(bash, 80, "P>", &steps);
        let ansi = checkpoints(bash, 80, prompt, &steps);
        assert_eq!(ansi, plain, "bash={bash}");
    }
}

#[test]
fn bash_readline_and_sushline_horizontal_scroll_exposes_unwrapped_ansi_prompt_width() {
    let prompt = "\x1b[31mP>\x1b[0m";
    // Bytewise typing proves logical-width alignment: unmarked CSI bytes
    // count as prompt columns, so both implementations clip to the same
    // window. The single-batch trajectory scrolls like GNU's batch on both
    // sides, because both editors read the available input as one batch.
    let bytewise: Vec<Vec<u8>> = vec![vec![b'a']; 90];
    for bash in [true, false] {
        let frames = checkpoints(bash, 80, prompt, &bytewise);
        assert_eq!(
            frames.last(),
            Some(&(format!("<{}", "a".repeat(74)), 75)),
            "bash={bash} bytewise"
        );
    }
    let batch = vec![vec![b'a'; 90]];
    for bash in [true, false] {
        let frames = checkpoints(bash, 80, prompt, &batch);
        assert_eq!(
            frames.last(),
            Some(&(format!("<{}", "a".repeat(51)), 52)),
            "bash={bash} batch"
        );
    }
}

#[test]
fn bash_and_sushline_horizontal_scroll_matches_a_wide_character_tail() {
    if !c_utf8_locale_available() {
        return;
    }
    // The window is measured in bytes on both sides, so the wide glyph is
    // clipped as a whole. Both editors read the available input as one
    // batch, so the batched path shows the last 51 bytes on both sides.
    let text = format!("{}中{}", "a".repeat(24), "b".repeat(64));
    let steps = vec![text.into_bytes()];
    for bash in [true, false] {
        let frames = checkpoints_with_locale(bash, 80, "P>", &steps, "C.UTF-8");
        assert_eq!(
            frames.last(),
            Some(&(format!("<{}", "b".repeat(51)), 52)),
            "bash={bash}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_horizontal_scroll_keeps_clipped_combining_marks_with_base() {
    if !c_utf8_locale_available() {
        return;
    }
    let marked = format!("{}e\u{301}{}", "a".repeat(24), "b".repeat(65));
    let plain = format!("{}e{}", "a".repeat(24), "b".repeat(65));
    let marked_steps = vec![marked.into_bytes()];
    let plain_steps = vec![plain.into_bytes()];

    for bash in [true, false] {
        let marked_output =
            checkpoint_outputs_with_locale(bash, 80, "P>", &marked_steps, "C.UTF-8");
        let plain_output = checkpoint_outputs_with_locale(bash, 80, "P>", &plain_steps, "C.UTF-8");
        let marked_screen = screen(marked_output.last().unwrap(), 80);
        let plain_screen = screen(plain_output.last().unwrap(), 80);

        assert_eq!(marked_screen, plain_screen, "bash={bash}");
        assert!(!marked_screen.0.contains('e'), "bash={bash}");
        assert!(!marked_screen.0.contains('\u{301}'), "bash={bash}");
    }
}

#[test]
fn bash_and_sushline_horizontal_scroll_matches_for_visible_combining_mark() {
    if !c_utf8_locale_available() {
        return;
    }
    let marked = format!("{}{}e\u{301}", "a".repeat(24), "b".repeat(64));
    let plain = format!("{}{}e", "a".repeat(24), "b".repeat(64));
    let marked_steps = vec![marked.into_bytes()];
    let plain_steps = vec![plain.into_bytes()];

    for bash in [true, false] {
        let marked_screen = checkpoints_with_locale(bash, 80, "P>", &marked_steps, "C.UTF-8")
            .pop()
            .unwrap();
        let plain_screen = checkpoints_with_locale(bash, 80, "P>", &plain_steps, "C.UTF-8")
            .pop()
            .unwrap();

        assert!(marked_screen.0.ends_with("e\u{301}"), "bash={bash}");
        assert!(plain_screen.0.ends_with('e'), "bash={bash}");
        let marked_b = marked_screen.0.matches('b').count();
        let plain_b = plain_screen.0.matches('b').count();
        assert_eq!(marked_screen.1, 50);
        assert_eq!(plain_screen.1, 52);
        assert_eq!(plain_b, marked_b + 2);
    }
}

#[test]
fn bash_and_sushline_horizontal_scroll_matches_ambiguous_width() {
    if !c_utf8_locale_available() {
        return;
    }
    let ambiguous = format!("{}{}·", "a".repeat(24), "b".repeat(64));
    let plain = format!("{}{}x", "a".repeat(24), "b".repeat(64));
    let ambiguous_steps = vec![ambiguous.into_bytes()];
    let plain_steps = vec![plain.into_bytes()];

    for bash in [true, false] {
        let ambiguous_screen = checkpoints_with_locale(bash, 80, "P>", &ambiguous_steps, "C.UTF-8")
            .pop()
            .unwrap();
        let plain_screen = checkpoints_with_locale(bash, 80, "P>", &plain_steps, "C.UTF-8")
            .pop()
            .unwrap();
        assert!(ambiguous_screen.0.ends_with('·'), "bash={bash}");
        assert!(plain_screen.0.ends_with('x'), "bash={bash}");
        let ambiguous_b = ambiguous_screen.0.matches('b').count();
        let plain_b = plain_screen.0.matches('b').count();

        assert_eq!(ambiguous_screen.1, 51);
        assert_eq!(plain_screen.1, 52);
        assert_eq!(plain_b, ambiguous_b + 1);
    }
}

#[test]
fn bash_and_sushline_match_combining_and_ambiguous_width_cursor_steps() {
    if !c_utf8_locale_available() {
        return;
    }
    for fixture in ["e\u{301}", "·"] {
        let mut steps = vec![fixture.as_bytes().to_vec(), vec![0x01]]; // C-a
        steps.extend(std::iter::repeat_n(vec![0x06], fixture.chars().count())); // C-f per scalar
        let bash =
            checkpoints_with_locale_and_horizontal_scroll(true, 80, "P>", &steps, "C.UTF-8", false);
        let sushline = checkpoints_with_locale_and_horizontal_scroll(
            false, 80, "P>", &steps, "C.UTF-8", false,
        );
        let expected = std::iter::once((format!("P>{fixture}"), 3))
            .chain(std::iter::once((format!("P>{fixture}"), 2)))
            .chain(std::iter::repeat_n(
                (format!("P>{fixture}"), 3),
                fixture.chars().count(),
            ))
            .collect::<Vec<_>>();
        assert_eq!(
            bash, expected,
            "GNU Bash 5.3 / Readline 8.3, fixture={fixture:?}"
        );
        assert_eq!(sushline, expected, "Sushline, fixture={fixture:?}");

        // The accepted bytes pin the insertion point after C-f even where
        // the combining scalar leaves the visible column unchanged.
        let mut keys = fixture.as_bytes().to_vec();
        keys.extend_from_slice(&[0x01, 0x06]); // C-a, C-f
        keys.extend_from_slice(b"X\r");
        let bash_accept =
            run_bash_readline_with_bindings_and_env(&keys, "", &[("LC_ALL", "C.UTF-8")]);
        let sushline_accept =
            run_sushline_harness_with_inputrc_and_env(&keys, "", &[("LC_ALL", "C.UTF-8")]);
        let expected = format!("{fixture}X");
        assert_eq!(
            accepted_line(&bash_accept).as_deref(),
            Some(expected.as_str())
        );
        assert_eq!(
            accepted_line(&sushline_accept).as_deref(),
            Some(expected.as_str())
        );
    }
}

#[test]
fn bash_and_sushline_match_airplane_variation_selector_cursor_steps() {
    if !c_utf8_locale_available() {
        return;
    }
    let glyph = "\u{2708}\u{fe0f}";
    let steps = vec![
        glyph.as_bytes().to_vec(),
        vec![0x01], // C-a: move to the line start
        vec![0x06], // C-f: after U+2708
        vec![0x06], // C-f: after U+FE0F
    ];
    let bash = checkpoints_with_locale(true, 80, "P>", &steps, "C.UTF-8");
    let sushline = checkpoints_with_locale(false, 80, "P>", &steps, "C.UTF-8");
    let expected = vec![
        (format!("P>{glyph}"), 3),
        (format!("P>{glyph}"), 2),
        (format!("P>{glyph}"), 3),
        (format!("P>{glyph}"), 3),
    ];
    assert_eq!(bash, expected, "GNU Bash 5.3 / Readline 8.3");
    assert_eq!(sushline, expected, "Sushline");

    // Inserting X after one C-f proves the motion crossed U+FE0F, whose zero
    // cell width leaves the screen cursor unchanged.
    let mut keys = glyph.as_bytes().to_vec();
    keys.extend_from_slice(&[0x01, 0x06]); // C-a, C-f
    keys.extend_from_slice(b"X\r");
    let bash_accept = run_bash_readline_with_bindings_and_env(&keys, "", &[("LC_ALL", "C.UTF-8")]);
    let sushline_accept =
        run_sushline_harness_with_inputrc_and_env(&keys, "", &[("LC_ALL", "C.UTF-8")]);
    let expected = format!("{glyph}X");
    assert_eq!(
        accepted_line(&bash_accept).as_deref(),
        Some(expected.as_str())
    );
    assert_eq!(
        accepted_line(&sushline_accept).as_deref(),
        Some(expected.as_str())
    );
}

#[test]
fn bash_readline_and_sushline_horizontal_scroll_reset_after_deletion() {
    let text = "0123456789".repeat(10);
    let mut steps: Vec<_> = text.bytes().map(|byte| vec![byte]).collect();
    steps.push(vec![5]); // Ctrl-E, then eighty Backspaces
    steps.extend(vec![vec![0x7f]; 26]); // lengths 99 through 74, bytewise
    steps.push(vec![0x7f; 54]); // length 20
    for bash in [true, false] {
        let frames = checkpoints(bash, 80, "P>", &steps);
        // With the two-cell prompt, lengths 75/76/77 have logical widths
        // 77/78/79. Activation is at 78, restoration only at 76.
        assert_eq!(
            frames[74],
            (format!("P>{}", &text[..75]), 77),
            "bash={bash}"
        );
        assert_eq!(
            frames[75],
            (format!("<{}", &text[25..76]), 52),
            "bash={bash}"
        );
        assert_eq!(
            frames[76],
            (format!("<{}", &text[25..77]), 53),
            "bash={bash}"
        );
        for len in [77, 76, 75] {
            assert_eq!(
                frames[100 + (100 - len)],
                (format!("<{}", &text[25..len]), len + 2 - 26),
                "bash={bash}, len={len}"
            );
        }
        assert_eq!(
            frames[126],
            (format!("P>{}", &text[..74]), 76),
            "bash={bash}"
        );
        assert_eq!(
            frames.last(),
            Some(&(format!("P>{}", &text[..20]), 22)),
            "bash={bash}"
        );
    }
}

#[test]
fn bash_readline_and_sushline_horizontal_scroll_keeps_long_line_history_below_edge() {
    let text = "0123456789".repeat(10);
    for bytewise in [true, false] {
        let mut steps = if bytewise {
            let mut steps: Vec<_> = text.bytes().map(|byte| vec![byte]).collect();
            steps.push(vec![5]);
            steps
        } else {
            // Ctrl-A/Ctrl-E normalizes the PTY batch/bytewise input difference
            // to margin 50; bytewise typing without Ctrl-A has margin 26.
            vec![text.as_bytes().to_vec(), vec![1], vec![5]]
        };
        let end = steps.len() - 1;
        let margin = if bytewise { 26 } else { 50 };
        // These are buffer points; the prompt adds two logical cells.
        steps.extend(vec![vec![2]; 50]);
        for bash in [true, false] {
            let frames = checkpoints(bash, 80, "P>", &steps);
            for point in [77, 76, 75] {
                assert_eq!(
                    frames[end + (100 - point)],
                    (format!("<{}", &text[margin - 1..]), point + 2 - margin),
                    "bash={bash}, bytewise={bytewise}, point={point}"
                );
            }
            for point in [margin + 24, 50] {
                assert_eq!(
                    frames[end + (100 - point)],
                    (format!("P>{}>", &text[..76]), point + 2),
                    "bash={bash}, bytewise={bytewise}, point={point}"
                );
            }
        }
    }
}

#[test]
fn bash_and_sushline_checkpoint_barriers_follow_complete_key_redisplay() {
    // Includes batched insertion, cursor-only movement and a no-op Ctrl-E.
    // No step itself bells, so only abort can acknowledge it.
    let steps = [b"a".to_vec(), b"bc".to_vec(), vec![2], vec![5], vec![5]];
    for bash in [true, false] {
        let outputs = checkpoint_outputs_with_locale(bash, 80, "P>", &steps, "C");
        let frames: Vec<_> = outputs.iter().map(|out| screen(out, 80)).collect();
        assert_eq!(
            frames,
            [
                ("P>a", 3),
                ("P>abc", 5),
                ("P>abc", 4),
                ("P>abc", 5),
                ("P>abc", 5)
            ]
            .map(|(text, col)| (text.to_owned(), col)),
            "bash={bash}"
        );
        assert!(outputs.iter().all(|out| !out.contains('\x07')));
    }
}

#[test]
fn bash_horizontal_scroll_window_holds_the_last_line_bytes() {
    if !c_utf8_locale_available() {
        return;
    }
    // GNU Readline measures the horizontal-scroll window in bytes: at 80
    // columns the visible text is the last 51 bytes of the line, and the
    // cursor sits one column past the window's column width. A multibyte
    // tail therefore shows fewer columns than the byte count, and the
    // window starts later in the line than a column-based window would.
    let base = "0123456789".repeat(10);
    let cases: [(&str, usize, usize); 5] = [
        ("e", 50, 52),
        ("e\u{301}", 52, 50),
        ("\u{e9}", 51, 51),
        ("\u{b7}", 51, 51),
        ("\u{4e2d}", 52, 51),
    ];
    for (tail, start, cursor) in cases {
        let text = format!("{base}{tail}");
        let frames = checkpoints_with_locale(true, 80, "P>", &[text.into_bytes()], "C.UTF-8");
        let (screen, col) = frames.last().cloned().expect("checkpoint");
        assert_eq!(
            screen,
            format!("<{}{}", &base[start..], tail),
            "tail={tail:?}"
        );
        assert_eq!(col, cursor, "tail={tail:?}");
    }
}

#[test]
fn bash_and_sushline_horizontal_scroll_bytewise_window_counts_bytes() {
    if !c_utf8_locale_available() {
        return;
    }
    // GNU counts the scroll offset in bytes in every path, and so does
    // Sushline. The bytewise path scrolls to keep the cursor at the window's
    // right edge, so an ASCII tail fills the screen, while a multibyte tail
    // leaves about 50 columns visible and can leave the cursor inside the
    // window.
    let base = "0123456789".repeat(10);
    let window = |start: usize, tail: &str| format!("<{}{tail}", &base[start..]);
    let cases: [(&str, String, usize); 4] = [
        ("e", window(25, "e"), 77),
        ("e\u{301}", window(51, "e\u{301}"), 51),
        ("\u{e9}", window(51, "\u{e9}"), 51),
        ("\u{b7}", window(51, "\u{b7}"), 51),
    ];
    for (tail, expected_screen, expected_column) in cases {
        let text = format!("{base}{tail}");
        let steps: Vec<Vec<u8>> = text.as_bytes().iter().map(|byte| vec![*byte]).collect();
        for bash in [true, false] {
            let frames = checkpoints_with_locale(bash, 80, "P>", &steps, "C.UTF-8");
            let (screen, column) = frames.last().cloned().expect("checkpoint");
            assert_eq!(screen, expected_screen, "tail={tail:?} bash={bash}");
            assert_eq!(column, expected_column, "tail={tail:?} bash={bash}");
        }
    }
}

#[test]
fn bash_and_sushline_horizontal_scroll_split_wide_edge_and_restore() {
    if !c_utf8_locale_available() {
        return;
    }
    // Pinned GNU 8.3 writes b8 ad, omitting 中's e4 lead byte. Check raw
    // bytes as well as the partial screen model's adjacent replacement cells;
    // lossy decoding here is only for replay, never for terminal output.
    let text = format!("{}中{}", "0".repeat(50), "1".repeat(49));
    let steps = vec![text.into_bytes(), vec![1]]; // insertion, Ctrl-A
    for bash in [true, false] {
        let frames = checkpoint_outputs_raw_with_locale(bash, 80, "P>", &steps, "C.UTF-8");
        assert!(
            frames[0].windows(3).any(|bytes| bytes == b"<\xb8\xad"),
            "bash={bash} insertion={:?}",
            frames[0]
        );
        assert!(std::str::from_utf8(&frames[0]).is_err());
        assert_eq!(
            screen(&String::from_utf8_lossy(&frames[0]), 80),
            (format!("<\u{fffd}\u{fffd}{}", "1".repeat(49)), 52),
            "bash={bash}"
        );
        // Frames are cumulative; abort can redraw the split suffix again
        // before Ctrl-A. Validate the final restored prompt, not that history.
        let restored_start = frames[1]
            .windows(2)
            .rposition(|bytes| bytes == b"P>")
            .expect("restored prompt");
        let restored = std::str::from_utf8(&frames[1][restored_start..])
            .expect("complete UTF-8 in the restored render");
        assert!(restored.contains('中'), "bash={bash}: {restored:?}");
        // The restored wide-edge row has the same 23 trailing digits in
        // both editors; keep this separate from the partial-byte insertion.
        assert_eq!(
            screen(&String::from_utf8_lossy(&frames[1]), 80),
            (format!("P>{}中{}>", "0".repeat(50), "1".repeat(23)), 2),
            "bash={bash} restoration"
        );
    }
    // C-locale input/meta handling retains its baseline cells and cursor.
    let c_frames = checkpoint_outputs_raw_with_locale(false, 80, "P>", &steps, "C");
    assert_eq!(
        screen(
            std::str::from_utf8(&c_frames[0]).expect("C-locale frame"),
            80
        ),
        (format!("<--{}", "1".repeat(49)), 52)
    );
}

#[test]
fn bash_horizontal_scroll_starts_the_window_on_the_byte_edge() {
    if !c_utf8_locale_available() {
        return;
    }
    // GNU measures the line's width in bytes, the prompt included, so a
    // multibyte prompt or tail reaches the edge before its cell width does:
    // 76 text bytes behind the two-byte prompt "P>" scroll the window, and
    // 74 text bytes behind the four-byte prompt "é> " do. The window then
    // holds the last 51 bytes, and the cursor sits one column past the
    // window's column width. Sushline measures the same edge in bytes, so
    // both editors scroll on the same byte and land on the same column.
    let cases: [(&str, usize, &str, usize); 2] =
        [("P>", 74, "\u{e9}", 51), ("\u{e9}> ", 74, "", 52)];
    for (prompt, ascii, tail, column) in cases {
        let text = format!("{}{}", "a".repeat(ascii), tail);
        let steps: Vec<Vec<u8>> = text.as_bytes().iter().map(|byte| vec![*byte]).collect();
        for bash in [true, false] {
            let frames = checkpoints_with_locale(bash, 80, prompt, &steps, "C.UTF-8");
            let (screen, cursor) = frames.last().cloned().expect("checkpoint");
            assert!(
                screen.starts_with('<'),
                "prompt={prompt:?} tail={tail:?} bash={bash} screen={screen:?}"
            );
            assert_eq!(
                cursor, column,
                "prompt={prompt:?} tail={tail:?} bash={bash}"
            );
        }
    }
}

fn bytewise_wide_tail_frames(text: &str) -> ((String, usize), (String, usize)) {
    let steps: Vec<Vec<u8>> = text.as_bytes().iter().map(|byte| vec![*byte]).collect();
    let bash = checkpoints_with_locale(true, 80, "P>", &steps, "C.UTF-8");
    let sushline = checkpoints_with_locale(false, 80, "P>", &steps, "C.UTF-8");
    (
        bash.last().expect("GNU frame").clone(),
        sushline.last().expect("Sushline frame").clone(),
    )
}

#[test]
fn bash_and_sushline_horizontal_scroll_matches_geometry_for_bytewise_wide_tail() {
    if !c_utf8_locale_available() {
        return;
    }
    // The final byte completes a three-byte wide character after the
    // bytewise path has scrolled. Both editors then show 46 digits at column
    // 49. GNU's replay row retains two replacement cells; Sushline keeps the
    // valid glyph intact, so this fixture compares geometry separately.
    let base = "0123456789".repeat(10);
    let text = format!("{base}\u{4e2d}");
    let ((bash_screen, bash_column), (sushline_screen, sushline_column)) =
        bytewise_wide_tail_frames(&text);
    let visible_digits = |screen: &str| screen.chars().filter(char::is_ascii_digit).count();
    assert_eq!((visible_digits(&bash_screen), bash_column), (46, 49), "GNU");
    assert_eq!(
        (visible_digits(&sushline_screen), sushline_column),
        (46, 49),
        "Sushline"
    );
    assert!(
        bash_screen.ends_with("中\u{fffd}\u{fffd}"),
        "GNU row: {bash_screen:?}"
    );
    assert!(
        sushline_screen.ends_with("中"),
        "Sushline row: {sushline_screen:?}"
    );
}

#[test]
fn bash_and_sushline_horizontal_scroll_matches_geometry_for_bytewise_wide_tail_u754c() {
    if !c_utf8_locale_available() {
        return;
    }
    let text = format!("{}界", "0123456789".repeat(10));
    let ((bash_screen, bash_column), (sushline_screen, sushline_column)) =
        bytewise_wide_tail_frames(&text);
    let visible_digits = |screen: &str| screen.chars().filter(char::is_ascii_digit).count();
    assert_eq!(
        (visible_digits(&bash_screen), bash_column),
        (46, 49),
        "GNU geometry"
    );
    assert_eq!(
        (visible_digits(&sushline_screen), sushline_column),
        (46, 49),
        "Sushline geometry"
    );
    assert!(
        sushline_screen.ends_with('界'),
        "Sushline row: {sushline_screen:?}"
    );

    // Keep acceptance separate from the bytewise redisplay checkpoints: the
    // accepted text must retain the full UTF-8 input in each editor.
    let mut keys = text.as_bytes().to_vec();
    keys.push(b'\r');
    let accepted_steps = [("P>", keys.as_slice())];
    for bash in [true, false] {
        let dir = tempfile::tempdir().expect("tempdir");
        let command = horizontal_scroll_command(bash, "P>", dir.path(), "C.UTF-8", true);
        let output = run_pty_steps_until(command, &accepted_steps, "SUSHLINE_ACCEPTED:");
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some(text.as_str()),
            "bash={bash}"
        );
    }
}

#[test]
fn bash_and_sushline_horizontal_scroll_records_four_byte_tail_deviation() {
    if !c_utf8_locale_available() {
        return;
    }
    let base = "0123456789".repeat(10);
    let text = format!("{base}🙂");
    let steps: Vec<Vec<u8>> = text.as_bytes().iter().map(|byte| vec![*byte]).collect();
    let bash = checkpoints_with_locale(true, 80, "P>", &steps, "C.UTF-8");
    let sushline = checkpoints_with_locale(false, 80, "P>", &steps, "C.UTF-8");
    let (bash_screen, bash_column) = bash.last().expect("GNU frame");
    let (sushline_screen, sushline_column) = sushline.last().expect("Sushline frame");
    let digit_count = |screen: &str| screen.chars().filter(char::is_ascii_digit).count();

    // GNU leaves two later digits and replacement cells after the completed
    // four-byte glyph; Sushline preserves the valid glyph without that replay.
    // Keep this separate from the three-byte 中 geometry correction.
    assert_eq!((digit_count(bash_screen), *bash_column), (42, 43), "GNU");
    assert!(
        bash_screen.contains("🙂4\u{fffd}6"),
        "GNU row: {bash_screen:?}"
    );
    assert_eq!(
        (digit_count(sushline_screen), *sushline_column),
        (49, 52),
        "Sushline"
    );
    assert!(
        sushline_screen.ends_with('🙂'),
        "Sushline row: {sushline_screen:?}"
    );
}

#[test]
fn bash_and_sushline_edit_through_scrolled_four_byte_glyph() {
    if !c_utf8_locale_available() {
        return;
    }
    // Bytewise typing scrolls the window before 🙂 completes. Both editors
    // step over its two cells, insert around it, and accept the same bytes.
    // Only relative caret movement is compared here: the absolute cursor
    // columns and window starts stay editor-specific (43 versus 52 in this
    // tail fixture).
    let base = "0123456789".repeat(10);
    let text = format!("{base}🙂");
    let mut steps: Vec<Vec<u8>> = text.as_bytes().iter().map(|byte| vec![*byte]).collect();
    let tail = steps.len() - 1;
    steps.extend([vec![2], vec![b'X'], vec![6], vec![b'Y']]); // Ctrl-B, X, Ctrl-F, Y
    let expected = format!("{base}X🙂Y");

    for bash in [true, false] {
        let frames = checkpoints_with_locale(bash, 80, "P>", &steps, "C.UTF-8");
        let keys = ["Ctrl-B", "X", "Ctrl-F", "Y"];
        let deltas = [-2, 1, 2, 1];
        for (index, (key, delta)) in keys.iter().zip(deltas).enumerate() {
            let step = tail + 1 + index;
            let (screen, column) = &frames[step];
            let previous = frames[step - 1].1 as isize;
            assert_eq!(
                *column as isize - previous,
                delta,
                "bash={bash}, {key}, previous column={previous}, screen={screen:?}"
            );
        }
        // GNU's replay keeps stale cells after the edit; Sushline ends at the
        // glyph. Only the contiguous inserted suffix is common to both.
        let (screen, _) = &frames[tail + 4];
        assert!(screen.contains("X🙂Y"), "bash={bash}, screen={screen:?}");

        // A fresh redraw removes GNU's stale replay cells. Check the clean
        // window segment as raw bytes, not through the partial screen model.
        let mut redraw_steps = steps.clone();
        redraw_steps.push(vec![12]); // Ctrl-L
        let raw = checkpoint_outputs_raw_with_locale(bash, 80, "P>", &redraw_steps, "C.UTF-8");
        let frame = String::from_utf8_lossy(raw.last().expect("Ctrl-L frame"));
        let clean = frame.rsplit('<').next().expect("scroll window marker");
        assert!(
            clean.contains("X🙂Y"),
            "bash={bash}, Ctrl-L segment={clean:?}"
        );
        assert!(
            !clean.contains('\u{fffd}'),
            "bash={bash}, replacement cell in Ctrl-L segment={clean:?}"
        );

        // Enter after the same edits accepts the exact UTF-8 buffer in both
        // editors, independently of the inspected redisplay frames.
        let mut keys = text.as_bytes().to_vec();
        keys.extend([2, b'X', 6, b'Y', 12, b'\r']);
        let accepted_steps = [("P>", keys.as_slice())];
        let dir = tempfile::tempdir().expect("tempdir");
        let command = horizontal_scroll_command(bash, "P>", dir.path(), "C.UTF-8", true);
        let output = run_pty_steps_until(command, &accepted_steps, "SUSHLINE_ACCEPTED:");
        assert_eq!(
            accepted_line(&output).as_deref(),
            Some(expected.as_str()),
            "bash={bash}"
        );
    }
}

#[test]
fn bash_and_sushline_horizontal_scroll_starts_the_window_on_the_byte_edge_with_a_multiline_prompt()
{
    if !c_utf8_locale_available() {
        return;
    }
    // GNU measures the edge on the last prompt line, so a prompt with a
    // first line scrolls on the same byte as the single-line prompt: the
    // window opens at the 76th text byte in both cases. A prompt whose last
    // line is empty measures the same edge, one byte later.
    for (prompt, edge) in [("one\nP>", 76usize), ("P>\n", 78)] {
        for (bytes, column) in [(edge - 1, 77), (edge, 52)] {
            let text = "a".repeat(bytes);
            let steps: Vec<Vec<u8>> = text.as_bytes().iter().map(|byte| vec![*byte]).collect();
            for bash in [true, false] {
                let frames = checkpoints_with_locale(bash, 80, prompt, &steps, "C.UTF-8");
                let (screen, cursor) = frames.last().cloned().expect("checkpoint");
                assert_eq!(
                    cursor, column,
                    "prompt={prompt:?} bytes={bytes} bash={bash} screen={screen:?}"
                );
                if prompt == "one\nP>" && bytes == edge {
                    // The prompt's last line carries text, so under a UTF-8
                    // locale GNU leaves its second cell on the row while
                    // Sushline repaints the window.
                    if bash {
                        assert_eq!(screen, format!("<>{}", "a".repeat(50)));
                    } else {
                        assert_eq!(screen, format!("<{}", "a".repeat(51)));
                    }
                    // Under the C locale the rows agree.
                    let frames = checkpoints_with_locale(bash, 80, prompt, &steps, "C");
                    let (screen, _) = frames.last().expect("frame");
                    assert_eq!(screen, &format!("<{}", "a".repeat(51)), "C locale");
                }
            }
        }
    }
}

#[test]
fn sushline_unicode_width_probe_baseline_fixtures() {
    if !c_utf8_locale_available() {
        return;
    }
    // Sushline baseline for exactly these fixtures, pending direct pinned GNU reports.
    let fixtures = ["e\u{301}", "·", "界", "✈\u{fe0f}"];
    let size = PtySize {
        rows: 24,
        cols: 80,
        pixel_width: 0,
        pixel_height: 0,
    };
    let prompt = "P>";
    for fixture in fixtures {
        let bytes = fixture.as_bytes();
        let scalar_count = fixture.chars().count();
        // Match the probe's input, Ctrl-A, then one Ctrl-F per Unicode scalar.
        let mut movement = vec![1]; // Ctrl-A
        movement.extend(std::iter::repeat_n(6, scalar_count));
        let steps = vec![bytes.to_vec(), movement];
        let mut command = sushline_harness_command();
        command.env(
            "SUSHLINE_INPUTRC",
            "set horizontal-scroll-mode off\nset enable-bracketed-paste off\nset bell-style audible\n",
        );
        command.env("SUSHLINE_PROMPT", prompt);
        command.env("SUSHLINE_HISTORY", "");
        command.env("LC_ALL", "C.UTF-8");
        let frames = run_pty_checkpoints_raw(command, prompt, &steps, size);
        assert_eq!(frames.len(), steps.len(), "fixture={fixture:?}");
        assert!(
            frames.iter().all(|frame| !frame.is_empty()),
            "fixture={fixture:?}"
        );
        assert!(
            frames[0].windows(bytes.len()).any(|window| window == bytes),
            "fixture={fixture:?}, frame={:?}",
            frames[0]
        );
        let mut keys = bytes.to_vec();
        keys.push(1); // Ctrl-A
        keys.extend(std::iter::repeat_n(6, scalar_count)); // Ctrl-F once per scalar
        keys.push(b'\r');
        let mut command = sushline_harness_command();
        command.env(
            "SUSHLINE_INPUTRC",
            "set horizontal-scroll-mode off\nset enable-bracketed-paste off\nset bell-style audible\n",
        );
        command.env("SUSHLINE_PROMPT", prompt);
        command.env("SUSHLINE_HISTORY", "");
        command.env("LC_ALL", "C.UTF-8");
        let output =
            run_pty_steps_with_size_until(command, &[(prompt, &keys)], size, "SUSHLINE_ACCEPTED:");
        let accepted = accepted_line(&output);
        let tail_start = output.len().saturating_sub(1024);
        assert_eq!(
            accepted.as_deref(),
            Some(fixture),
            "fixture={fixture:?}, PTY output tail (last {} bytes): {:?}",
            output.len() - tail_start,
            &output.as_bytes()[tail_start..]
        );
    }
}

/// Fixture-bounded oracle for the reported single-byte colored-prompt wrap case.
///
/// LC_ALL=C, 80 columns, a 90-byte ASCII line, and an ANSI green prompt with
/// Readline's invisible markers. Move the cursor from end to start, across the
/// wrapped-row boundary, back to start, then accept the unchanged line. Assert
/// Sushline's expected geometry and compare its captured screen, cursor, and
/// prompt color against Bash at every checkpoint. CI pins Readline 8.3 patch 6
/// to source SHA-256
/// `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`.
#[test]
fn bash_and_sushline_horizontal_scroll_green_prompt_wrap_motion_accepts() {
    use super::host::require_oracle_host;
    use super::host_readline::{MEASURED_RELEASE, host_carries};
    use super::screen::{Foreground, Screen};
    use std::path::Path;

    require_oracle_host();
    if !host_carries(MEASURED_RELEASE) {
        eprintln!("the green-prompt wrap-motion fixture requires GNU Readline 8.3");
        return;
    }
    let prompt = "\x01\x1b[32m\x02STATIC PROMPT> \x01\x1b[0m\x02";
    let visible = "STATIC PROMPT> ";
    let command_text = "a".repeat(90);
    let size = PtySize {
        rows: 24,
        cols: 80,
        pixel_width: 0,
        pixel_height: 0,
    };
    let expected_row0 = format!("STATIC PROMPT> {}", "a".repeat(65));
    let expected_row1 = "a".repeat(25);
    let expected_cursors = [(1, 25), (0, 15), (0, 75), (1, 5), (0, 15)];
    let checkpoint_steps = [
        command_text.as_bytes().to_vec(),
        vec![0x01],
        vec![0x06; 60],
        vec![0x06; 10],
        vec![0x02; 70],
    ];

    let mut bash_checkpoints = Vec::new();
    let mut sushline_checkpoints = Vec::new();
    for bash in [true, false] {
        let dir = tempfile::tempdir().expect("tempdir");
        let command = horizontal_scroll_command(bash, prompt, dir.path(), "C", false);
        let frames = run_pty_checkpoints_raw(command, visible, &checkpoint_steps, size);
        assert_eq!(frames.len(), checkpoint_steps.len(), "bash={bash}");
        for (index, frame) in frames.iter().enumerate() {
            let mut screen = Screen::new(24, 80);
            screen.feed(frame);
            let rows = screen.rows_text();
            let cursor = screen.cursor();
            let prompt_color: Vec<_> = (0..visible.len())
                .map(|col| screen.foreground_at(0, col))
                .collect();
            let observation = (rows.clone(), cursor, prompt_color.clone());
            if bash {
                eprintln!(
                    "GNU wrap fixture step={index}: rows={:?}, cursor={cursor:?}, color={prompt_color:?}",
                    &rows[..2]
                );
                bash_checkpoints.push(observation);
                continue;
            }
            assert_eq!(rows[0], expected_row0, "step={index}");
            assert_eq!(rows[1], expected_row1, "step={index}");
            assert!(
                rows[2..].iter().all(String::is_empty),
                "step={index}: {rows:?}"
            );
            assert_eq!(cursor, expected_cursors[index], "step={index}: {rows:?}");
            assert!(
                prompt_color
                    .iter()
                    .all(|&color| color == Foreground::Ansi(32))
            );
            sushline_checkpoints.push(observation);
        }
    }
    assert_eq!(
        bash_checkpoints, sushline_checkpoints,
        "GNU and Sushline must match on this fixture's captured wrap frames"
    );

    let mut accepted_keys: Vec<u8> = checkpoint_steps.iter().flatten().copied().collect();
    accepted_keys.push(0x02); // C-b at point zero rings the bell.
    let mut accepted_frames = Vec::new();
    for bash in [true, false] {
        let dir = tempfile::tempdir().expect("tempdir");
        let command = horizontal_scroll_command(bash, prompt, dir.path(), "C", false);
        let steps: &[(&str, &[u8])] = &[(visible, &accepted_keys), ("\x07", b"\r")];
        let (output, before_enter) =
            run_pty_steps_with_final_checkpoint(command, steps, Path::new("/"), size);
        let text = String::from_utf8_lossy(&output);
        assert_eq!(
            accepted_line(&text).as_deref(),
            Some(command_text.as_str()),
            "bash={bash}"
        );
        let mut screen = Screen::new(24, 80);
        screen.feed(&output[..before_enter]);
        let rows = screen.rows_text();
        let cursor = screen.cursor();
        let prompt_color: Vec<_> = (0..visible.len())
            .map(|col| screen.foreground_at(0, col))
            .collect();
        let observation = (rows.clone(), cursor, prompt_color.clone());
        if bash {
            eprintln!(
                "GNU wrap fixture before Enter: rows={:?}, cursor={cursor:?}, color={prompt_color:?}",
                &rows[..2]
            );
        } else {
            assert_eq!(rows[0], expected_row0);
            assert_eq!(rows[1], expected_row1);
            assert!(rows[2..].iter().all(String::is_empty), "{rows:?}");
            assert_eq!(cursor, (0, 15));
            assert!(
                prompt_color
                    .iter()
                    .all(|&color| color == Foreground::Ansi(32))
            );
        }
        accepted_frames.push(observation);
    }
    assert_eq!(
        accepted_frames[0], accepted_frames[1],
        "GNU and Sushline must match on this fixture before Enter"
    );
}
