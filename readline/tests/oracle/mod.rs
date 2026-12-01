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
