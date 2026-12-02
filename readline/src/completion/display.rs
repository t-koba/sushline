use crate::completion::{CompletionCandidate, CompletionDisplayContext, CompletionResponse};
use crate::hooks::Hooks;
use crate::width::{rendered_rows_for_output, visible_width};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::ffi::CString;

// Pure completion layout helpers.

pub(crate) fn longest_common_bytes_prefix<'a>(
    mut items: impl Iterator<Item = &'a [u8]>,
) -> Option<Vec<u8>> {
    let mut prefix = items.next()?.to_vec();
    for bytes in items {
        while !bytes.starts_with(&prefix) {
            prefix.pop()?;
        }
    }
    (!prefix.is_empty()).then_some(prefix)
}

pub(crate) fn common_prefix_bytes(candidates: &[CompletionCandidate]) -> Option<Vec<u8>> {
    longest_common_bytes_prefix(
        candidates
            .iter()
            .map(|candidate| candidate.replacement_bytes()),
    )
}

pub(crate) fn abbreviate_completion_prefix(items: &mut [String], prefix: &str) {
    if prefix.is_empty() {
        return;
    }
    let marker = "...";
    let visible = prefix.chars().count();
    for item in items {
        let (split, _) = split_ansi_visible_prefix(item, visible);
        if strip_sgr_sequences(&item[..split]) == prefix {
            *item = format!("{marker}{}", &item[split..]);
        }
    }
}

fn completion_sort_key(candidate: &CompletionCandidate) -> &[u8] {
    candidate
        .display
        .as_deref()
        .map(str::as_bytes)
        .unwrap_or_else(|| candidate.replacement_bytes())
}

pub(crate) fn sort_completion_response(response: &mut CompletionResponse) {
    if !response.options.nosort {
        // Filename display strings may include marker suffixes; sort the matched paths.
        let filename_completion = response.options.filenames;
        response.candidates.sort_by(|a, b| {
            let a = if filename_completion {
                a.replacement_bytes()
            } else {
                completion_sort_key(a)
            };
            let b = if filename_completion {
                b.replacement_bytes()
            } else {
                completion_sort_key(b)
            };
            compare_with_current_locale(a, b)
        });
    }
}

pub(crate) fn dedup_completion_response(response: &mut CompletionResponse) {
    let mut seen = HashSet::new();
    response
        .candidates
        .retain(|candidate| seen.insert(candidate.replacement_bytes().to_vec()));
}

fn compare_with_current_locale(a: &[u8], b: &[u8]) -> Ordering {
    let ordering = match (CString::new(a), CString::new(b)) {
        (Ok(a), Ok(b)) => {
            let result = unsafe { libc::strcoll(a.as_ptr(), b.as_ptr()) };
            result.cmp(&0)
        }
        _ => return a.cmp(b),
    };
    ordering.then_with(|| a.cmp(b))
}

pub(crate) fn merge_completion_options(
    target: &mut crate::completion::CompletionOptions,
    source: crate::completion::CompletionOptions,
) {
    target.nospace |= source.nospace;
    target.noquote |= source.noquote;
    target.nosort |= source.nosort;
    target.filenames |= source.filenames;
    target.fullquote |= source.fullquote;
    target.plusdirs |= source.plusdirs;
    target.default |= source.default;
    target.bashdefault |= source.bashdefault;
    target.dirnames |= source.dirnames;
    target.suppress_append |= source.suppress_append;
    target.append_character = target.append_character.or(source.append_character);
    target.replacement_prefix = target
        .replacement_prefix
        .take()
        .or(source.replacement_prefix);
    target.replacement_suffix = target
        .replacement_suffix
        .take()
        .or(source.replacement_suffix);
    target.filter_prefix = target.filter_prefix.take().or(source.filter_prefix);
    target.filter_suffix = target.filter_suffix.take().or(source.filter_suffix);
    target.action = target.action.or(source.action);
}

pub(crate) fn apply_extended_completion_options(response: &mut CompletionResponse) {
    if let Some(prefix) = &response.options.filter_prefix {
        response
            .candidates
            .retain(|candidate| candidate.replacement_bytes().starts_with(prefix));
    }
    if let Some(suffix) = &response.options.filter_suffix {
        response
            .candidates
            .retain(|candidate| candidate.replacement_bytes().ends_with(suffix));
    }
    if response.options.replacement_prefix.is_some()
        || response.options.replacement_suffix.is_some()
    {
        let prefix_bytes = response
            .options
            .replacement_prefix
            .as_deref()
            .unwrap_or(b"");
        let suffix_bytes = response
            .options
            .replacement_suffix
            .as_deref()
            .unwrap_or(b"");
        for candidate in &mut response.candidates {
            let mut replacement_bytes = Vec::with_capacity(
                prefix_bytes.len() + candidate.replacement_bytes().len() + suffix_bytes.len(),
            );
            replacement_bytes.extend_from_slice(prefix_bytes);
            replacement_bytes.extend_from_slice(candidate.replacement_bytes());
            replacement_bytes.extend_from_slice(suffix_bytes);
            candidate.replacement = replacement_bytes;
        }
    }
}

fn completion_columns(item_count: usize, display_width: usize, item_width: usize) -> usize {
    (display_width.saturating_sub(1) / item_width.max(1))
        .max(1)
        .min(item_count.max(1))
}

pub(crate) struct CompletionDisplayItems<'a> {
    items: &'a [String],
    widths: Vec<usize>,
    longest_match_width: usize,
}

impl<'a> CompletionDisplayItems<'a> {
    pub(crate) fn new(items: &'a [String]) -> Self {
        let widths: Vec<_> = items.iter().map(|item| visible_width(item)).collect();
        let longest_match_width = widths.iter().copied().max().unwrap_or(0);
        Self {
            items,
            widths,
            longest_match_width,
        }
    }

    pub(crate) fn format(
        &self,
        display_width: usize,
        horizontally: bool,
        keep_trailing_padding: bool,
    ) -> Vec<String> {
        let items = self.items;
        if items.is_empty() {
            return Vec::new();
        }
        let item_width = self.longest_match_width + 2;
        let columns = completion_columns(items.len(), display_width, item_width);
        let rows = items.len().div_ceil(columns);
        let mut lines = Vec::with_capacity(rows);
        for row in 0..rows {
            let mut line = String::new();
            for col in 0..columns {
                let idx = if horizontally {
                    row * columns + col
                } else {
                    col * rows + row
                };
                let Some(item) = items.get(idx) else {
                    continue;
                };
                line.push_str(item);
                let padding = item_width.saturating_sub(self.widths[idx]);
                if col + 1 < columns || keep_trailing_padding {
                    line.extend(std::iter::repeat_n(' ', padding));
                }
            }
            if keep_trailing_padding {
                lines.push(line);
            } else {
                let end = line.trim_end().len();
                line.truncate(end);
                lines.push(line);
            }
        }
        lines
    }
}

pub(crate) fn color_completion_prefix(item: &str, replacement: &str, prefix: &str) -> String {
    if prefix.is_empty() || !replacement.starts_with(prefix) {
        return item.to_string();
    }
    let color = ls_color_named_code("readline-colored-completion-prefix")
        .unwrap_or_else(|| "01;35".to_string());
    let (split, suffix_sgr_history) = split_ansi_visible_prefix(item, prefix.chars().count());
    let highlighted_prefix = strip_sgr_sequences(&item[..split]);
    let suffix_sgr_history = suffix_sgr_history.unwrap_or_default();
    format!(
        "\x1b[{color}m{highlighted_prefix}\x1b[0m{suffix_sgr_history}{}",
        &item[split..]
    )
}

// Return a UTF-8 boundary after `visible_chars` while ignoring CSI sequences,
// along with the SGR history through that boundary. Filename stats color the
// whole item before prefix highlighting; replaying that history after the
// highlight reset preserves cumulative attributes and selective resets.
fn split_ansi_visible_prefix(item: &str, visible_chars: usize) -> (usize, Option<String>) {
    let bytes = item.as_bytes();
    let mut offset = 0;
    let mut chars = 0;
    let mut sgr_history = String::new();
    while offset < bytes.len() && chars < visible_chars {
        if bytes[offset..].starts_with(b"\x1b[")
            && let Some(end) = csi_sequence_end(bytes, offset)
        {
            if bytes[end - 1] == b'm' {
                sgr_history.push_str(&item[offset..end]);
            }
            offset = end;
            continue;
        }
        let character = item[offset..].chars().next().expect("valid UTF-8 boundary");
        offset += character.len_utf8();
        chars += 1;
    }
    (offset, (!sgr_history.is_empty()).then_some(sgr_history))
}

fn strip_sgr_sequences(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut offset = 0;
    while offset < bytes.len() {
        if bytes[offset..].starts_with(b"\x1b[")
            && let Some(end) = csi_sequence_end(bytes, offset)
            && bytes[end - 1] == b'm'
        {
            offset = end;
            continue;
        }
        let character = text[offset..].chars().next().expect("valid UTF-8 boundary");
        output.push(character);
        offset += character.len_utf8();
    }
    output
}

fn csi_sequence_end(bytes: &[u8], start: usize) -> Option<usize> {
    let final_byte =
        (start + 2..bytes.len()).find(|index| (0x40..=0x7e).contains(&bytes[*index]))?;
    Some(final_byte + 1)
}

fn ls_color_named_code(name: &str) -> Option<String> {
    let colors = std::env::var("LS_COLORS").ok()?;
    colors.split(':').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        (key == name).then(|| value.to_string())
    })
}

// Editor-backed completion display and paging.

use crate::completion::builtin::visible_stats_marker_bytes;
use crate::completion::filename::{
    FilenameOptions, filename_directory_completion, filename_display_name, filename_ls_color_code,
};
use crate::editor::{Editor, ReadlineError};
#[cfg(test)]
use crate::prompt::Prompt;
use crate::state::EditorState;
use crate::terminal::{TerminalEvent, TerminalIo};
use crate::variables::BoolVariable;

impl<T> Editor<T>
where
    T: TerminalIo,
{
    #[cfg(test)]
    pub(crate) fn display_completions(
        &mut self,
        response: &CompletionResponse,
    ) -> Result<(), ReadlineError> {
        let mut state = EditorState::new(Prompt::new(""), None);
        self.display_completions_for_word(&mut state, response, b"", &mut ())
    }

    pub(crate) fn display_completions_for_word(
        &mut self,
        state: &mut EditorState,
        response: &CompletionResponse,
        word: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        self.display_completions_for_word_impl(state, response, word, hooks, true)
    }

    /// Lists candidates without asking whether to display a large set.
    /// Named-command listing uses this; ordinary completion can still ask.
    pub(crate) fn display_completions_for_word_without_query(
        &mut self,
        state: &mut EditorState,
        response: &CompletionResponse,
        word: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        self.display_completions_for_word_impl(state, response, word, hooks, false)
    }

    fn display_completions_for_word_impl(
        &mut self,
        state: &mut EditorState,
        response: &CompletionResponse,
        word: &[u8],
        hooks: &mut impl Hooks,
        confirm_many: bool,
    ) -> Result<(), ReadlineError> {
        if response.candidates.is_empty() {
            self.ding()?;
            return Ok(());
        }

        let mut items = self.completion_display_items(response, word);
        let mut display_items = CompletionDisplayItems::new(&items);
        let mut terminal_width = self.completion_display_width();
        if let Some(text) = hooks.display_completion_matches(CompletionDisplayContext {
            candidates: &response.candidates,
            longest_match_width: display_items.longest_match_width,
            terminal_width,
        }) {
            self.move_below_rendered_line(state)?;
            self.write_tracked(state, &text)?;
            self.write_tracked_newline(state)?;
            return Ok(());
        }

        let query_items = self
            .variables
            .get("completion-query-items")
            .and_then(|value| value.parse::<isize>().ok())
            .unwrap_or(100);
        if confirm_many
            && query_items > 0
            && response.candidates.len() > 1
            && response.candidates.len() >= query_items as usize
        {
            self.move_below_rendered_line(state)?;
            self.write_tracked(
                state,
                &format!(
                    "Display all {} possibilities? (y or n)",
                    response.candidates.len()
                ),
            )?;
            self.terminal.flush()?;
            // A resize changes the display, not the answer to this prompt.
            loop {
                match self.read_completion_response(hooks)? {
                    TerminalEvent::Resize(_) => continue,
                    TerminalEvent::Bytes(bytes) if bytes.as_slice() == [0x03] => {
                        self.handle_input_interrupt(state)?;
                        return Ok(());
                    }
                    TerminalEvent::Bytes(bytes) if bytes.as_slice() == [0x07] => {
                        self.ding()?;
                        self.write_tracked_newline(state)?;
                        return Ok(());
                    }
                    TerminalEvent::Bytes(bytes) if matches!(bytes.as_slice(), b"n" | b"N") => {
                        self.write_tracked_newline(state)?;
                        return Ok(());
                    }
                    TerminalEvent::Bytes(bytes)
                        if matches!(bytes.as_slice(), b"y" | b"Y" | b" ") =>
                    {
                        break;
                    }
                    TerminalEvent::Bytes(_) => {
                        self.ding_for_completion_confirmation()?;
                    }
                    TerminalEvent::Timeout | TerminalEvent::Wakeup => {
                        unreachable!("indefinite completion waits absorb wakeups")
                    }
                    TerminalEvent::Signal(signal) => {
                        if self.handle_terminal_signal(state, signal)?.is_some() {
                            state.input.interrupted = true;
                        }
                        return Ok(());
                    }
                }
            }

            // The terminal width and filename decorations may have changed
            // while waiting for the answer.
            if response.options.filenames {
                items = self.completion_display_items(response, word);
                display_items = CompletionDisplayItems::new(&items);
            }
            terminal_width = self.completion_display_width();
            self.write_tracked_newline(state)?;
        } else {
            self.move_below_rendered_line(state)?;
        }
        let lines = display_items.format(
            terminal_width,
            self.variable_is_on("print-completions-horizontally"),
            false,
        );
        let mut page_rows = self.terminal_screen_rows().saturating_sub(1).max(1);
        let mut idx = 0;
        let mut page_remaining = page_rows;
        while idx < lines.len() {
            if self.flag(BoolVariable::PageCompletions) && idx > 0 && page_remaining == 0 {
                let more_prompt = "--More--";
                self.terminal.write(more_prompt)?;
                self.terminal.flush()?;
                // Unrecognized keys ring without consuming a page; keep
                // waiting at the same prompt, as the pinned host does.
                loop {
                    match self.read_completion_response(hooks)? {
                        TerminalEvent::Bytes(bytes) if bytes.as_slice() == [0x07] => {
                            self.ding()?;
                            self.write_tracked_newline(state)?;
                            return Ok(());
                        }
                        TerminalEvent::Bytes(bytes) if bytes.as_slice() == [0x03] => {
                            self.handle_input_interrupt(state)?;
                            return Ok(());
                        }
                        TerminalEvent::Bytes(bytes)
                            if matches!(bytes.as_slice(), b"q" | b"Q" | b"n" | b"N") =>
                        {
                            self.write_tracked_newline(state)?;
                            return Ok(());
                        }
                        TerminalEvent::Bytes(bytes)
                            if matches!(bytes.as_slice(), b"\r" | b"\n") =>
                        {
                            page_remaining = 1;
                            break;
                        }
                        TerminalEvent::Bytes(bytes)
                            if matches!(bytes.as_slice(), b" " | b"y" | b"Y") =>
                        {
                            page_rows = self.terminal_screen_rows().saturating_sub(1).max(1);
                            page_remaining = page_rows;
                            break;
                        }
                        TerminalEvent::Resize(size) => {
                            state.display.last_terminal_size = Some(size);
                            continue;
                        }
                        TerminalEvent::Bytes(_) => {
                            self.ding()?;
                        }
                        TerminalEvent::Timeout | TerminalEvent::Wakeup => {
                            unreachable!("indefinite completion waits absorb wakeups")
                        }
                        TerminalEvent::Signal(signal) => {
                            if self.handle_terminal_signal(state, signal)?.is_some() {
                                state.input.interrupted = true;
                            }
                            return Ok(());
                        }
                    }
                }
                let columns = self.tracked_terminal_columns(state);
                let more_rows = rendered_rows_for_output(more_prompt, columns);
                if more_rows > 0 {
                    self.terminal.move_up(more_rows)?;
                }
                self.terminal.move_to_column(0)?;
                self.terminal.clear_to_screen_end()?;
            }
            let line_bytes = crate::buffer::rendered_string_to_bytes(&lines[idx]);
            self.write_tracked_bytes(state, &line_bytes)?;
            self.write_tracked_newline(state)?;
            idx += 1;
            page_remaining = page_remaining.saturating_sub(1);
        }
        Ok(())
    }

    fn completion_display_items(&self, response: &CompletionResponse, word: &[u8]) -> Vec<String> {
        let mut items = response
            .candidates
            .iter()
            .map(|candidate| {
                let mut item = candidate
                    .display
                    .as_deref()
                    .map(crate::buffer::escape_raw_marker)
                    .unwrap_or_else(|| {
                        if response.options.filenames {
                            filename_display_name(candidate.replacement_bytes())
                        } else {
                            self.render_completion_bytes(candidate.replacement_bytes())
                        }
                    });
                if response.options.filenames
                    && !item.contains("\x1b[")
                    && let Some(directory) = filename_directory_completion(
                        word,
                        candidate.replacement_bytes(),
                        &FilenameOptions::from_variables(&self.variables),
                    )
                    && directory.display_slash
                    && !item.ends_with('/')
                {
                    item.push('/');
                }
                if response.options.filenames
                    && self.variable_is_on("colored-stats")
                    && !item.contains("\x1b[")
                    && let Some(color) = filename_ls_color_code(word, candidate.replacement_bytes())
                {
                    let name = filename_display_name(candidate.replacement_bytes());
                    if item.starts_with(&name) {
                        item = format!(
                            "\x1b[{color}m{}\x1b[0m{}",
                            &item[..name.len()],
                            &item[name.len()..]
                        );
                    }
                }
                if self.variable_is_on("visible-stats")
                    && response.options.filenames
                    && let Some(marker) = visible_stats_marker_bytes(candidate.replacement_bytes())
                    && !item.ends_with(marker)
                {
                    item.push(marker);
                }
                item
            })
            .collect::<Vec<_>>();
        let common_bytes = common_prefix_bytes(&response.candidates);
        let common_prefix = common_bytes
            .as_deref()
            .map(|bytes| self.render_completion_bytes(bytes));
        let prefix_limit = self
            .variables
            .get("completion-prefix-display-length")
            .and_then(|value| value.parse::<isize>().ok())
            .filter(|value| *value > 0)
            .map(|value| value as usize)
            .unwrap_or(0);
        if prefix_limit > 0 {
            if response.options.filenames {
                // Filename items are basenames (`filename_display_name`), so
                // the prefix must be in the same domain: the full-path common
                // prefix never matches basename items once a directory is
                // shared, and its length over-counts the directory part.
                if let Some(prefix) = common_bytes.as_deref().map(filename_display_name)
                    && prefix.chars().count() > prefix_limit
                {
                    abbreviate_completion_prefix(&mut items, &prefix);
                }
            } else if let Some(prefix) = common_prefix.as_deref()
                && prefix.chars().count() > prefix_limit
            {
                abbreviate_completion_prefix(&mut items, prefix);
            }
        }
        // Readline 8.3 makes these two display options mutually exclusive:
        // any positive prefix-display-length takes precedence over coloring.
        if prefix_limit == 0 && self.variable_is_on("colored-completion-prefix") {
            if response.options.filenames {
                // Filename items are basenames (`filename_display_name`), so
                // both prefix and replacement must be basenames too: full-path
                // strings would over-count the shared directory when slicing
                // the item.
                if let Some(prefix) = common_bytes.as_deref().map(filename_display_name) {
                    let prefix = prefix.as_str();
                    for (item, candidate) in items.iter_mut().zip(response.candidates.iter()) {
                        let replacement = filename_display_name(candidate.replacement_bytes());
                        *item = color_completion_prefix(item, &replacement, prefix);
                    }
                }
            } else if let Some(prefix) = common_prefix.as_deref() {
                // Non-filename items are rendered, so compare against the
                // rendered replacement: the lossy string never matches a
                // rendered prefix once non-UTF8 bytes expand.
                let rendered = response
                    .candidates
                    .iter()
                    .map(|candidate| self.render_completion_bytes(candidate.replacement_bytes()))
                    .collect::<Vec<_>>();
                for (item, replacement) in items.iter_mut().zip(rendered.iter()) {
                    *item = color_completion_prefix(item, replacement, prefix);
                }
            }
        }
        if self.variable_is_on("visible-stats") && !response.options.filenames {
            for item in &mut items {
                if !item.contains("\x1b[") {
                    item.push(' ');
                }
            }
        }
        items
    }

    fn render_completion_bytes(&self, bytes: &[u8]) -> String {
        crate::buffer::LineBuffer::from_bytes(bytes.to_vec())
            .render_text(None, self.render_options(), 0)
            .0
    }
}

#[cfg(test)]
mod tests {
    use super::completion_columns;

    #[test]
    fn completion_columns_never_exceed_item_count() {
        assert_eq!(completion_columns(3, usize::MAX, 8), 3);
        assert_eq!(completion_columns(3, 20, 8), 2);
        assert_eq!(completion_columns(0, usize::MAX, 8), 1);
    }
}
