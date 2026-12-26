//! Bash 5.3 PTY oracle groups organized by compatibility risk area. Each child
//! module documents its case scope; `COMPATIBILITY.md` summarizes the baseline
//! and evidence limits. The shared PTY harness is infrastructure, not an
//! independent compatibility claim.

mod completion;
mod diagnostics;
mod display;
mod editing;
mod history;
mod horizontal_scroll;
pub(super) mod host;
mod host_readline;
mod inputrc;
pub(super) mod pty;
pub(super) mod screen;

/// Assert Bash's expected accepted line and that Sushline reproduces it.
pub(super) fn assert_bash_sushline_line(desc: &str, expected: &str, bash: &str, sushline: &str) {
    assert_eq!(
        pty::accepted_line(bash),
        Some(expected.to_owned()),
        "{desc}: {bash}"
    );
    assert_eq!(
        pty::accepted_line(sushline),
        pty::accepted_line(bash),
        "{desc}: bash={bash}\nsushline={sushline}"
    );
}

/// Assert pinned accepted lines that deliberately differ: Bash keeps the
/// GNU result and Sushline keeps its documented robust result.
pub(super) fn assert_bash_sushline_divergent_line_and_bells(
    desc: &str,
    bash_expected: &str,
    sushline_expected: &str,
    bells: usize,
    bash: &str,
    sushline: &str,
) {
    assert_eq!(
        pty::accepted_line(bash),
        Some(bash_expected.to_owned()),
        "{desc}: {bash}"
    );
    assert_eq!(
        pty::accepted_line(sushline),
        Some(sushline_expected.to_owned()),
        "{desc}: bash={bash}\nsushline={sushline}"
    );
    assert_eq!(pty::bell_count(bash), bells, "{desc}: {bash}");
    assert_eq!(
        pty::bell_count(sushline),
        bells,
        "{desc}: bash={bash}\nsushline={sushline}"
    );
}

/// Assert the pinned Bash and Sushline accepted lines and bell counts.
pub(super) fn assert_bash_sushline_line_and_bells(
    desc: &str,
    expected: &str,
    bells: usize,
    bash: &str,
    sushline: &str,
) {
    assert_bash_sushline_line(desc, expected, bash, sushline);
    assert_eq!(pty::bell_count(bash), bells, "{desc}: {bash}");
    assert_eq!(
        pty::bell_count(sushline),
        bells,
        "{desc}: bash={bash}\nsushline={sushline}"
    );
}
