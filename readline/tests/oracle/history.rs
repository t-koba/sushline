//! Bash 5.3 runtime comparisons for editor history navigation, search,
//! expansion, and persistence. PTY cases and `history -p` output are distinct
//! evidence types from Rust History API tests; `COMPATIBILITY.md` scopes them.

use super::host::require_oracle_host;
use super::pty::*;
use history::expansion::{
    HistoryChars, HistoryExpansionPolicy, HistoryExpansionStatus, expand_history,
    expand_history_with_status,
};
use readline::History;
use std::fs;
use std::process::Command;

struct BatchedHistoryCase {
    context: String,
    bash_keys: Vec<u8>,
    sushline_keys: Vec<u8>,
    expected: Vec<u8>,
    expected_bells: Option<usize>,
}

impl BatchedHistoryCase {
    fn shared(
        context: impl Into<String>,
        keys: &[u8],
        expected: &str,
        expected_bells: Option<usize>,
    ) -> Self {
        Self {
            context: context.into(),
            bash_keys: keys.to_vec(),
            sushline_keys: keys.to_vec(),
            expected: expected.as_bytes().to_vec(),
            expected_bells,
        }
    }
}

/// Reuse one Bash and Sushline PTY per shared inputrc, environment, and seeded
/// history while retaining exact accepted bytes and optional per-read bells.
fn assert_batched_history_cases(
    cwd: &std::path::Path,
    inputrc: &str,
    env: &[(&str, &str)],
    entries: &[&str],
    cases: &[BatchedHistoryCase],
) {
    let shared_cases = cases
        .iter()
        .map(|case| BatchedReadCase {
            context: &case.context,
            bash_keys: &case.bash_keys,
            sushline_keys: &case.sushline_keys,
            expected: &case.expected,
            expected_bells: case.expected_bells,
        })
        .collect::<Vec<_>>();
    assert_batched_read_cases_seeded(
        cwd,
        &cwd.join("inputrc"),
        inputrc,
        env,
        BatchedBashCapture::Accepted,
        entries,
        &shared_cases,
    );
}

#[path = "history/expansion.rs"]
mod expansion;
#[path = "history/navigation.rs"]
mod navigation;
#[path = "history/search_state.rs"]
mod search_state;
