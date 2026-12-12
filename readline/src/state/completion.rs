use crate::completion::CompletionResponse;
use crate::completion::display::CompletionDisplay;
use crate::completion::quoting::CompletionEdit;

use super::LastYankArgState;

#[derive(Debug, Clone, Default)]
pub(crate) struct CompletionState {
    pub(crate) display: Option<CompletionDisplay>,
    pub(crate) last_completion: Option<CompletionResponse>,
    // Only unchanged complete commands can turn the next complete into a retry.
    pub(crate) last_attempt: Option<CompletionAttemptState>,
    pub(crate) menu_completion: Option<MenuCompletionState>,
    pub(crate) last_yank_arg: Option<LastYankArgState>,
}

#[derive(Debug, Clone)]
pub(crate) struct CompletionAttemptState {
    pub(crate) line: Vec<u8>,
    pub(crate) point: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct MenuCompletionState {
    pub(crate) index: usize,
    pub(crate) edit: CompletionEdit,
    pub(crate) end: usize,
    pub(crate) original: Vec<u8>,
    pub(crate) ansi_c_quote_closer_available: bool,
    pub(crate) response: CompletionResponse,
}
