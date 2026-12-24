//! Completion compatibility cases for command/filename completion, quoting,
//! insertion, menu/listing, options, and tested locale behavior. Bash 5.3 PTY
//! evidence includes Bash-only observations and Bash/Sushline comparisons;
//! claims are fixture-scoped as summarized in `COMPATIBILITY.md`. This is not
//! GNU API/source proof or broad Bash builtin compatibility. Named shell-word
//! movement, kill, and transpose cases also live in this module.

use super::assert_bash_sushline_line;
#[cfg(unix)]
use super::assert_bash_sushline_line_and_bells;
#[cfg(unix)]
use super::host::require_oracle_host;
#[cfg(unix)]
use super::host_readline;
use super::pty::*;
#[cfg(unix)]
use super::screen::Screen;
use std::fs;

mod display;
mod fallback_layout;
mod filename;
mod listing;
mod tilde;

/// Asserts that the `marker` written after `name` follows the colored span's
/// reset sequence, so it is not part of the colored text.
#[cfg(unix)]
fn assert_colored_marker_outside(output: &str, name: &str, code: &str, marker: char) {
    let colored = format!("\x1b[{code}m{name}\x1b[0m");
    let after = output
        .split_once(&colored)
        .unwrap_or_else(|| panic!("missing {colored:?} in {output:?}"))
        .1;
    assert!(
        after
            .strip_prefix("\x1b[K")
            .unwrap_or(after)
            .starts_with(marker),
        "the {marker:?} marker must follow the reset, outside colored text: {output:?}"
    );
    assert!(
        !output.contains(&format!("\x1b[{code}m{name}{marker}\x1b[0m")),
        "the marker must not be colored: {output:?}"
    );
}

/// Asserts that a symlink's `@` marker follows the colored span's reset.
#[cfg(unix)]
fn assert_symlink_marker_outside(output: &str, name: &str, code: &str) {
    assert_colored_marker_outside(output, name, code, '@');
}

/// Asserts that no SGR span wraps `name` in `output`.
#[cfg(unix)]
fn assert_no_sgr_span(output: &str, name: &str) {
    assert!(output.contains(name), "missing {name:?} in {output:?}");
    let needle = format!("{name}\x1b[0m");
    let mut search = output;
    while let Some(pos) = search.find(&needle) {
        let before = &search[..pos];
        let spanned = before.rfind("\x1b[").is_some_and(|esc| {
            let after = &before[esc + 2..];
            match after.find('m') {
                Some(end) => {
                    after[end + 1..].is_empty()
                        && after[..end].chars().all(|c| c.is_ascii_digit() || c == ';')
                }
                None => false,
            }
        });
        assert!(!spanned, "unexpected SGR span around {name:?}: {output:?}");
        search = &search[pos + 1..];
    }
}

#[cfg(unix)]
/// Return every nonempty screen row between a completion query and its redraw or acceptance.
/// Keeping the whole region catches unrelated visible candidates as well as the
/// fixture's named candidates.
fn visible_completion_listing_rows(
    output: &str,
    query_prefix: &str,
    columns: usize,
) -> Vec<String> {
    visible_completion_listing_rows_until(output, query_prefix, columns, |row| {
        row.starts_with(READY_PROMPT) || row.starts_with("SUSHLINE_ACCEPTED:")
    })
}

#[cfg(unix)]
fn visible_completion_listing_rows_until(
    output: &str,
    query_prefix: &str,
    columns: usize,
    is_listing_end: impl Fn(&str) -> bool,
) -> Vec<String> {
    // Replay at the terminal width with room to retain rows that scroll past.
    let mut screen = Screen::new(24, columns);
    screen.feed(output.as_bytes());
    let rows = screen.rows_text();
    let query_index = rows
        .iter()
        .position(|row| row.starts_with(query_prefix))
        .expect("completion query row in captured screen");
    let listing_end = rows[query_index + 1..]
        .iter()
        .position(|row| is_listing_end(row))
        .map(|offset| query_index + 1 + offset)
        .unwrap_or_else(|| panic!("completion listing end in captured screen: {rows:?}"));
    rows[query_index + 1..listing_end]
        .iter()
        .filter(|row| !row.is_empty())
        .cloned()
        .collect()
}

#[cfg(unix)]
fn visible_completion_listing_tokens(
    output: &str,
    query_prefix: &str,
    columns: usize,
) -> Vec<Vec<String>> {
    visible_completion_listing_rows(output, query_prefix, columns)
        .into_iter()
        .map(|row| row.split_whitespace().map(str::to_owned).collect())
        .collect()
}

#[cfg(unix)]
fn assert_batched_empty_prefix_quotes(
    root: &std::path::Path,
    inputrc_path: &std::path::Path,
    env: &[(&str, &str)],
    quote_prefix: &[u8],
    fixtures: &[(&str, &[&str], &[u8], usize)],
) {
    for &(fixture, names, expected, expected_bells) in fixtures {
        let cwd = root.join(fixture);
        fs::create_dir(&cwd).expect("create fixture cwd");
        for name in names.iter().copied() {
            fs::write(cwd.join(name), b"").expect("write fixture file");
        }
        for skip_completed_text in ["off", "on"] {
            let inputrc = format!(
                "\"\\C-o\": complete\n\"\\C-p\": complete-filename\nset skip-completed-text {skip_completed_text}\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off"
            );
            let complete_context =
                format!("{fixture}, complete, skip-completed-text={skip_completed_text}");
            let filename_context =
                format!("{fixture}, complete-filename, skip-completed-text={skip_completed_text}");
            let mut complete_keys = quote_prefix.to_vec();
            complete_keys.extend_from_slice(b"\x0fX\r");
            let mut filename_keys = quote_prefix.to_vec();
            filename_keys.extend_from_slice(b"\x10X\r");
            let cases = [
                BatchedReadCase {
                    context: &complete_context,
                    bash_keys: &complete_keys,
                    sushline_keys: &complete_keys,
                    expected,
                    expected_bells: Some(expected_bells),
                },
                BatchedReadCase {
                    context: &filename_context,
                    bash_keys: &filename_keys,
                    sushline_keys: &filename_keys,
                    expected,
                    expected_bells: Some(expected_bells),
                },
            ];
            assert_batched_read_cases(
                &cwd,
                inputrc_path,
                &inputrc,
                env,
                "",
                BatchedBashCapture::Accepted,
                &cases,
            );
        }
    }
}

#[cfg(unix)]
struct BatchedCase {
    context: String,
    bash_keys: Vec<u8>,
    sushline_keys: Vec<u8>,
    expected: Vec<u8>,
}

// Reuse PTY sessions for cases sharing inputrc, environment, and Bash setup;
// typed paths may isolate candidate directories. Each edit keeps its exact-byte expectation.
#[cfg(unix)]
fn assert_batched_completion_cases(
    cwd: &std::path::Path,
    inputrc: &str,
    env: &[(&str, &str)],
    bash_setup: &str,
    cases: &[BatchedCase],
    expected_bells: Option<usize>,
) {
    let shared_cases = cases
        .iter()
        .map(|case| BatchedReadCase {
            context: &case.context,
            bash_keys: &case.bash_keys,
            sushline_keys: &case.sushline_keys,
            expected: &case.expected,
            expected_bells,
        })
        .collect::<Vec<_>>();
    assert_batched_read_cases(
        cwd,
        &cwd.join("inputrc"),
        inputrc,
        env,
        bash_setup,
        BatchedBashCapture::BeforeAccept,
        &shared_cases,
    );
}

#[cfg(unix)]
struct SuffixRow {
    name: &'static str,
    fixtures: [&'static str; 2],
    typed: Vec<u8>,
    left: usize,
    marker: u8,
    expected_off: &'static [u8],
    expected_on: &'static [u8],
    ignore_case: Option<&'static str>,
}

// Batch rows only when their candidate files and Readline settings agree.
// Each group keeps a separate cwd so completion candidates cannot cross-talk.
#[cfg(unix)]
fn assert_escaped_quoted_suffix_rows(rows: &[SuffixRow]) {
    let mut groups: Vec<(Option<&'static str>, [&'static str; 2], Vec<&SuffixRow>)> = Vec::new();
    for row in rows {
        if let Some((_, _, grouped_rows)) = groups.iter_mut().find(|(ignore_case, fixtures, _)| {
            *ignore_case == row.ignore_case && *fixtures == row.fixtures
        }) {
            grouped_rows.push(row);
        } else {
            groups.push((row.ignore_case, row.fixtures, vec![row]));
        }
    }

    let root = tempfile::tempdir().expect("temp completion root");
    let home = root.path().join("home");
    fs::create_dir(&home).expect("create fixture HOME");
    let home_path = home.to_string_lossy().into_owned();
    let env = [("HOME", home_path.as_str())];

    for (group_index, (ignore_case, fixtures, grouped_rows)) in groups.into_iter().enumerate() {
        let cwd = root.path().join(format!("group{group_index:02}"));
        fs::create_dir(&cwd).expect("create fixture cwd");
        for fixture in fixtures {
            fs::write(cwd.join(fixture), b"").expect("write fixture file");
        }

        for command in ["complete", "complete-filename"] {
            for skip_completed_text in ["off", "on"] {
                let cases = grouped_rows
                    .iter()
                    .map(|row| {
                        let expected = if skip_completed_text == "off" {
                            row.expected_off
                        } else {
                            row.expected_on
                        };
                        let mut bash_keys = row.typed.clone();
                        let mut sushline_keys = bash_keys.clone();
                        for _ in 0..row.left {
                            bash_keys.push(0x02);
                            sushline_keys.push(0x02);
                        }
                        bash_keys.extend_from_slice(&[0x0f, row.marker]);
                        bash_keys.extend_from_slice(b"\x07\r");
                        sushline_keys.extend_from_slice(&[0x0f, row.marker]);
                        sushline_keys.push(b'\r');
                        BatchedCase {
                            context: format!(
                                "{} {command}, skip-completed-text={skip_completed_text}",
                                row.name
                            ),
                            bash_keys,
                            sushline_keys,
                            expected: expected.to_vec(),
                        }
                    })
                    .collect::<Vec<_>>();
                let ignore_case_setting = ignore_case
                    .map(|value| format!("set completion-ignore-case {value}\n"))
                    .unwrap_or_default();
                let inputrc = format!(
                    "\"\\C-o\": {command}\n{ignore_case_setting}set skip-completed-text {skip_completed_text}\nset show-all-if-ambiguous off\nset completion-query-items 999\nset page-completions off"
                );
                // The original row oracle checks line bytes, not bell behavior.
                assert_batched_completion_cases(&cwd, &inputrc, &env, "", &cases, None);
            }
        }
    }
}

#[cfg(unix)]
fn run_raw_filename_completion_pair(
    keys: &[u8],
    inputrc: &str,
    env: &[(&str, &str)],
    cwd: &std::path::Path,
    report_sushline_accepted_hex: bool,
) -> (Vec<u8>, Vec<u8>) {
    use portable_pty::CommandBuilder;

    let inputrc_path = cwd.join("inputrc");
    fs::write(&inputrc_path, inputrc).expect("write inputrc");
    // Editor::new reloads INPUTRC before the harness applies SUSHLINE_INPUTRC.
    // Isolate that initial load so host configuration cannot override locale defaults.
    let sushline_initial_inputrc_path = cwd.join("sushline-empty-inputrc");
    fs::write(&sushline_initial_inputrc_path, b"").expect("write isolated inputrc");
    let mut bash_command = CommandBuilder::new("bash");
    bash_command.env("INPUTRC", inputrc_path.to_string_lossy().as_ref());
    for (name, value) in env {
        bash_command.env(name, value);
    }
    bash_command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "SUSHLINE_READY>" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#,
    ]);

    let mut sushline_command = sushline_harness_command();
    sushline_command.env(
        "INPUTRC",
        sushline_initial_inputrc_path.to_string_lossy().as_ref(),
    );
    sushline_command.env("SUSHLINE_INPUTRC", inputrc);
    sushline_command.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline_command.env("SUSHLINE_HISTORY", "");
    if report_sushline_accepted_hex {
        sushline_command.env("SUSHLINE_ACCEPTED_HEX", "1");
    }
    for (name, value) in env {
        sushline_command.env(name, value);
    }

    let size = pty_size(24, 80);
    let bash = run_pty_in_dir_with_size_raw(bash_command, keys, cwd, size);
    let sushline = if report_sushline_accepted_hex {
        run_pty_in_dir_with_size_raw_until(
            sushline_command,
            keys,
            cwd,
            size,
            "SUSHLINE_ACCEPTED_HEX:",
        )
    } else {
        run_pty_in_dir_with_size_raw(sushline_command, keys, cwd, size)
    };
    (bash, sushline)
}

#[cfg(unix)]
fn raw_line_after_marker<'a>(output: &'a [u8], marker: &[u8]) -> Option<&'a [u8]> {
    let start = output
        .windows(marker.len())
        .position(|window| window == marker)?
        + marker.len();
    let rest = &output[start..];
    let end = rest
        .iter()
        .position(|byte| matches!(byte, b'\r' | b'\n'))
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

#[cfg(unix)]
fn bash_line_buffer_bytes(output: &[u8]) -> Vec<u8> {
    let hex =
        raw_line_after_marker(output, b"BASH_READLINE_HEX:").expect("Bash line-buffer marker");
    let (pairs, remainder) = hex.as_chunks::<2>();
    assert!(remainder.is_empty(), "odd Bash line-buffer hex marker");
    pairs
        .iter()
        .map(|pair| {
            (hex_digit(pair[0]).expect("Bash hex digit") << 4)
                | hex_digit(pair[1]).expect("Bash hex digit")
        })
        .collect()
}

#[cfg(unix)]
fn raw_accepted_line(output: &[u8]) -> Option<&[u8]> {
    raw_line_after_marker(output, b"SUSHLINE_ACCEPTED:")
}

#[cfg(unix)]
fn raw_accepted_hex_marker(output: &[u8]) -> Option<&[u8]> {
    raw_line_after_marker(output, b"SUSHLINE_ACCEPTED_HEX:")
}

#[cfg(unix)]
fn raw_accepted_hex(output: &[u8]) -> Option<Vec<u8>> {
    let hex = raw_accepted_hex_marker(output)?;
    if hex.len() % 2 != 0 {
        return None;
    }
    hex.chunks(2)
        .map(|pair| Some((hex_digit(pair[0])? << 4) | hex_digit(pair[1])?))
        .collect()
}

#[cfg(unix)]
fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[cfg(unix)]
fn before_accepted_marker(output: &[u8]) -> Option<&[u8]> {
    let marker = b"SUSHLINE_ACCEPTED:";
    let end = output
        .windows(marker.len())
        .position(|window| window == marker)?;
    Some(&output[..end])
}

#[cfg(unix)]
fn raw_bell_count(output: &[u8]) -> usize {
    output.iter().filter(|byte| **byte == b'\x07').count()
}

#[cfg(unix)]
fn root_home_is_available() -> bool {
    let Ok(passwd) = fs::read_to_string("/etc/passwd") else {
        return false;
    };
    passwd
        .lines()
        .find_map(|line| {
            let mut fields = line.split(':');
            if fields.next() != Some("root") {
                return None;
            }
            fields
                .nth(4)
                .map(|home| std::path::Path::new(home).is_dir())
        })
        .unwrap_or(false)
}

#[cfg(unix)]
fn current_account_home() -> Option<(String, std::path::PathBuf)> {
    use std::os::unix::ffi::OsStringExt;

    let uid = unsafe { libc::geteuid() };
    let passwd = fs::read("/etc/passwd").ok()?;
    passwd.split(|byte| *byte == b'\n').find_map(|line| {
        let fields = line.split(|byte| *byte == b':').collect::<Vec<_>>();
        if fields.len() < 6
            || std::str::from_utf8(fields[2])
                .ok()?
                .parse::<libc::uid_t>()
                .ok()?
                != uid
        {
            return None;
        }
        let name = std::str::from_utf8(fields[0]).ok()?.to_string();
        let home = std::path::PathBuf::from(std::ffi::OsString::from_vec(fields[5].to_vec()));
        home.is_dir().then_some((name, home))
    })
}

#[cfg(unix)]
fn relative_path_between(
    from: &std::path::Path,
    to: &std::path::Path,
) -> Option<std::path::PathBuf> {
    let from = fs::canonicalize(from).ok()?;
    let to = fs::canonicalize(to).ok()?;
    let from_components = from.components().collect::<Vec<_>>();
    let to_components = to.components().collect::<Vec<_>>();
    let common = from_components
        .iter()
        .zip(&to_components)
        .take_while(|(from, to)| from == to)
        .count();
    let mut relative = std::path::PathBuf::new();
    for _ in common..from_components.len() {
        relative.push("..");
    }
    for component in &to_components[common..] {
        relative.push(component.as_os_str());
    }
    Some(relative)
}
