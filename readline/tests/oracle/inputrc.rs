//! Inputrc compatibility cases for variables, bindings, conditionals, includes,
//! raw key bytes, and macro expansion. Bash 5.3 PTY observations are
//! fixture-specific; this module contains the cases and `COMPATIBILITY.md`
//! summarizes the tested surface and evidence limits.

use super::pty::*;
use super::{host, host_readline};
use portable_pty::CommandBuilder;
use std::fs;
use std::io::Write;
use std::path::Path;

/// The raw `readline: <path>: line <n>:` records in an output stream.
///
/// An interactive Readline session may also write its redisplay to stderr, so
/// callers must not treat the entire stream as a diagnostic.
fn inputrc_diagnostic_bytes(output: &[u8], path: &Path) -> Vec<Vec<u8>> {
    let prefix = format!("readline: {}: line ", path.display());
    output
        .split_inclusive(|byte| *byte == b'\n')
        .filter_map(|line| {
            let start = line
                .windows(prefix.len())
                .position(|window| window == prefix.as_bytes())?;
            Some(line[start..].to_vec())
        })
        .collect()
}

/// The `readline: <path>: line <n>: <variable>: <message>` diagnostics in an
/// output stream, as (line, text) pairs.
fn reported_inputrc_diagnostics(output: &str, path: &Path) -> Vec<(u32, String)> {
    let prefix = format!("readline: {}: line ", path.display());
    inputrc_diagnostic_bytes(output.as_bytes(), path)
        .into_iter()
        .filter_map(|record| {
            let record = String::from_utf8_lossy(&record);
            let rest = record.strip_prefix(&prefix)?;
            let (number, rest) = rest.split_once(':')?;
            let number = number.trim().parse::<u32>().ok()?;
            Some((number, rest.trim().trim_end_matches('\r').to_string()))
        })
        .collect()
}

fn assert_raw_inputrc_binding_value(value: &[u8], expected: &str) {
    // These byte placements were measured on Bash 5.3 / Readline 8.3.
    assert_eq!(
        super::host_readline::host_readline_identity()
            .expect("Readline identity")
            .release,
        super::host_readline::MEASURED_RELEASE
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    let keys = b"abc\x01\x06X\r";
    let mut inputrc = b"set editing-mode emacs\n\"\\C-f\": ".to_vec();
    inputrc.extend_from_slice(value);
    inputrc.push(b'\n');
    fs::write(&path, inputrc).expect("write inputrc");
    let bash = run_bash_readline_with_inputrc_path(keys, &path);
    let sushline = run_sushline_harness_with_inputrc_path(keys, &path);
    assert_eq!(
        accepted_line(&bash).as_deref(),
        Some(expected),
        "{value:?}: {bash}"
    );
    assert_eq!(
        accepted_line(&sushline).as_deref(),
        Some(expected),
        "{value:?}: {sushline}"
    );
}

mod bindings;
mod directives;
mod variables;
