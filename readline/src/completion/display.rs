use crate::completion::{CompletionCandidate, CompletionDisplayContext, CompletionResponse};
use crate::hooks::Hooks;
use crate::width::{measured_rows_for_output, visible_width};
use history::HistoryBackend;
use std::collections::HashSet;
use std::sync::Arc;

// Pure completion layout helpers.

pub(crate) fn longest_common_bytes_prefix<'a>(
    mut items: impl Iterator<Item = &'a [u8]>,
) -> Option<&'a [u8]> {
    let mut prefix = items.next()?;
    for bytes in items {
        let shared = prefix.iter().zip(bytes).take_while(|(a, b)| a == b).count();
        if shared == 0 {
            return None;
        }
        prefix = &prefix[..shared];
    }
    (!prefix.is_empty()).then_some(prefix)
}

pub(crate) fn common_prefix_bytes(candidates: &[CompletionCandidate]) -> Option<&[u8]> {
    longest_common_bytes_prefix(
        candidates
            .iter()
            .map(|candidate| candidate.replacement_bytes()),
    )
}

pub(crate) fn response_common_prefix_bytes(response: &CompletionResponse) -> Option<&[u8]> {
    if let Some(prefix) = response.common_prefix.as_deref()
        && !response.candidates.is_empty()
        && response
            .candidates
            .iter()
            .all(|candidate| candidate.replacement_bytes().starts_with(prefix))
    {
        return Some(prefix);
    }

    common_prefix_bytes(&response.candidates)
}

fn completion_sort_key(candidate: &CompletionCandidate) -> &[u8] {
    candidate
        .display
        .as_deref()
        .map(str::as_bytes)
        .unwrap_or_else(|| candidate.replacement_bytes())
}

pub(crate) fn order_completion_response(response: &mut CompletionResponse) {
    let rows = &mut response.candidates;
    if rows.len() < 2 {
        return;
    }
    let options = &response.options;
    // Filename displays may include markers; sort the matched paths.
    let by_replacement =
        !options.nosort && (options.filenames || rows.iter().all(|row| row.display.is_none()));
    if !options.nosort {
        let key: fn(&CompletionCandidate) -> &[u8] = if by_replacement {
            CompletionCandidate::replacement_bytes
        } else {
            completion_sort_key
        };
        // Mixing byte and locale comparisons within one sort can break
        // transitivity. Choose one order for the whole response.
        let collate = !rows.iter().any(|row| key(row).contains(&0));
        let mut left = Vec::new();
        let mut right = Vec::new();
        rows.sort_by(|a, b| {
            let (a, b) = (key(a), key(b));
            if !collate {
                return a.cmp(b);
            }
            for (buf, bytes) in [(&mut left, a), (&mut right, b)] {
                buf.clear();
                buf.extend_from_slice(bytes);
                buf.push(0);
            }
            // SAFETY: both buffers are NUL-terminated and live through the call.
            let result = unsafe { libc::strcoll(left.as_ptr().cast(), right.as_ptr().cast()) };
            result.cmp(&0).then_with(|| a.cmp(b))
        });
    }
    if options.preserve_duplicates {
        return;
    }
    if by_replacement {
        rows.dedup_by(|a, b| a.replacement_bytes() == b.replacement_bytes());
    } else {
        // Display order can separate equal replacements. Borrow the keys
        // before compacting so the first row wins without copying paths.
        let mut seen = HashSet::new();
        let keep: Vec<_> = rows
            .iter()
            .map(|row| seen.insert(row.replacement_bytes()))
            .collect();
        if seen.len() != rows.len() {
            let mut keep = keep.into_iter();
            rows.retain(|_| keep.next().unwrap());
        }
    }
}

pub(crate) fn merge_completion_options(
    target: &mut crate::completion::CompletionOptions,
    source: crate::completion::CompletionOptions,
) {
    target.nospace |= source.nospace;
    target.noquote |= source.noquote;
    target.nosort |= source.nosort;
    target.preserve_duplicates |= source.preserve_duplicates;
    target.filenames |= source.filenames;
    target.fullquote |= source.fullquote;
    target.plusdirs |= source.plusdirs;
    target.default |= source.default;
    target.bashdefault |= source.bashdefault;
    target.dirnames |= source.dirnames;
    target.suppress_append |= source.suppress_append;
    target.suppress_quote |= source.suppress_quote;
    target.mark_symlinked_directories = target
        .mark_symlinked_directories
        .or(source.mark_symlinked_directories);
    target.mark_directories = target.mark_directories.or(source.mark_directories);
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

pub(super) fn apply_extended_completion_options(response: &mut CompletionResponse) {
    let prefix = response.options.filter_prefix.as_deref().unwrap_or(b"");
    let suffix = response.options.filter_suffix.as_deref().unwrap_or(b"");
    // Owned filename metadata moves with each retained row; dropped rows
    // take their metadata with them.
    if !prefix.is_empty() || !suffix.is_empty() {
        response.candidates.retain(|candidate| {
            let bytes = candidate.replacement_bytes();
            bytes.starts_with(prefix) && bytes.ends_with(suffix)
        });
    }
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
    if prefix_bytes.is_empty() && suffix_bytes.is_empty() {
        return;
    }
    for candidate in &mut response.candidates {
        let mut replacement_bytes = Vec::with_capacity(
            prefix_bytes.len() + candidate.replacement_bytes().len() + suffix_bytes.len(),
        );
        replacement_bytes.extend_from_slice(prefix_bytes);
        replacement_bytes.extend_from_slice(candidate.replacement_bytes());
        replacement_bytes.extend_from_slice(suffix_bytes);
        candidate.set_replacement(replacement_bytes);
    }
}

fn completion_columns(item_count: usize, display_width: usize, item_width: usize) -> usize {
    (display_width.saturating_sub(1) / item_width.max(1))
        .max(1)
        .min(item_count.max(1))
}

#[derive(Debug, Clone)]
pub(crate) struct CompletionDisplayItems {
    items: Vec<String>,
    widths: Vec<usize>,
    longest_match_width: usize,
}

impl CompletionDisplayItems {
    fn new(items: Vec<String>) -> Self {
        let widths: Vec<_> = items.iter().map(|item| visible_width(item)).collect();
        let longest_match_width = widths.iter().copied().max().unwrap_or(0);
        Self {
            items,
            widths,
            longest_match_width,
        }
    }
}

// Freeze column order and stride when the listing starts. A resize may
// change the next page height, but must not skip or repeat candidates.
#[derive(Debug, Clone)]
pub(crate) struct CompletionPage {
    listing: CompletionDisplayItems,
    columns: usize,
    rows: usize,
    horizontal: bool,
    visible: std::ops::Range<usize>,
}

impl CompletionPage {
    fn new(listing: CompletionDisplayItems, width: usize, horizontal: bool) -> Self {
        let count = listing.items.len();
        let columns = completion_columns(count, width, listing.longest_match_width + 2);
        Self {
            listing,
            columns,
            rows: count.div_ceil(columns),
            horizontal,
            visible: 0..0,
        }
    }

    fn indices(&self, row: usize) -> impl Iterator<Item = usize> + use<> {
        let (start, stride) = if self.horizontal {
            (row * self.columns, 1)
        } else {
            (row, self.rows)
        };
        (start..self.listing.items.len())
            .step_by(stride)
            .take(self.columns)
    }

    fn advance(&mut self, height: usize) {
        for row in self.visible.clone() {
            for index in self.indices(row) {
                self.listing.items[index] = String::new();
            }
        }
        let start = self.visible.end;
        self.visible = start..start.saturating_add(height).min(self.rows);
    }

    fn append_row(&self, row: usize, bytes: &mut Vec<u8>) {
        let mut padding = 0;
        for index in self.indices(row) {
            // Only separate actual columns. Whitespace in the final
            // label belongs to the candidate, not to the layout.
            bytes.extend(std::iter::repeat_n(b' ', padding));
            crate::buffer::append_rendered_bytes(bytes, &self.listing.items[index]);
            padding = self.listing.longest_match_width + 2 - self.listing.widths[index];
        }
    }
}

fn color_completion_prefix(item: &str, visible: usize, color: &str) -> String {
    let (split, history) = split_ansi_visible_prefix(item, visible);
    let prefix = strip_sgr_sequences(&item[..split]);
    format!(
        "\x1b[{color}m{prefix}\x1b[0m{}{}",
        history.unwrap_or_default(),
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

fn ls_color_named_code_in(name: &str, colors: &str) -> Option<String> {
    colors.split(':').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        (key == name).then(|| ls_color_value_decode(value).into_owned())
    })
}

// Editor-backed completion display and paging.

use crate::completion::filename::{
    FilenameListingContext, FilenameMetadata, FilenameStatCache, LsColorSpec,
    cached_filename_listing_marks_directory, filename_display_name,
    filename_listing_marks_directory, filename_ls_color_code_from_spec,
    filename_visible_stats_marker_with_cache, ls_color_value_decode,
};
use crate::editor::{Editor, ReadlineError};
use crate::state::EditorState;
use crate::terminal::TerminalIo;
use crate::variables::BoolVariable;

const MORE_PROMPT: &str = "--More--";

#[derive(Debug, Clone)]
pub(crate) enum PendingListing {
    Items(CompletionDisplayItems),
    // Filename decorations are refreshed after confirmation. A menu cycle
    // may still need the same candidates for the next selection.
    Filenames {
        response: Arc<CompletionResponse>,
        word: Vec<u8>,
    },
}

impl PendingListing {
    fn prompt(&self) -> String {
        let count = match self {
            Self::Items(listing) => listing.items.len(),
            Self::Filenames { response, .. } => response.candidates.len(),
        };
        format!("Display all {count} possibilities? (y or n)")
    }
}

#[derive(Debug, Clone)]
pub(crate) enum CompletionDisplay {
    Confirm(PendingListing),
    More(CompletionPage),
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(crate) fn current_frame_cursor_row(&self, state: &EditorState) -> u16 {
        let cursor_row = state.display.rendered_cursor_row;
        if cursor_row == 0 {
            return 0;
        }
        let columns = self.tracked_terminal_columns(state);
        match &state.completion.display {
            Some(CompletionDisplay::Confirm(listing)) => {
                let prompt = listing.prompt();
                let (_, pending_wrap) = measured_rows_for_output(&prompt, columns);
                cursor_row.saturating_sub(u16::from(pending_wrap))
            }
            Some(CompletionDisplay::More(_)) => {
                let (rows, pending_wrap) = measured_rows_for_output(MORE_PROMPT, columns);
                cursor_row.saturating_add(rows.saturating_sub(u16::from(pending_wrap)))
            }
            None => cursor_row,
        }
    }

    /// Returns true if hook edits invalidated the completion operation.
    pub(super) fn display_completions_for_word(
        &mut self,
        state: &mut EditorState,
        response: Arc<CompletionResponse>,
        word: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<bool, ReadlineError> {
        self.display_completions_for_word_impl(state, response, word, hooks, true)
    }

    /// Lists candidates without asking whether to display a large set.
    /// Named-command listing uses this; ordinary completion can still ask.
    pub(crate) fn display_completions_for_word_without_query(
        &mut self,
        state: &mut EditorState,
        response: CompletionResponse,
        word: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<bool, ReadlineError> {
        self.display_completions_for_word_impl(state, response.into(), word, hooks, false)
    }

    fn display_completions_for_word_impl(
        &mut self,
        state: &mut EditorState,
        response: Arc<CompletionResponse>,
        word: &[u8],
        hooks: &mut impl Hooks,
        confirm_many: bool,
    ) -> Result<bool, ReadlineError> {
        if response.candidates.is_empty() {
            self.ding()?;
            return Ok(false);
        }
        let (items, items_edited) = self.completion_display_items(state, &response, word, hooks)?;
        if items_edited {
            return Ok(true);
        }
        let items = CompletionDisplayItems::new(items);
        let terminal_width = self.completion_display_width(state);
        let context = CompletionDisplayContext {
            candidates: &response.candidates,
            longest_match_width: items.longest_match_width,
            terminal_width,
        };
        let (text, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks.display_completion_matches(context, editor)
        })?;
        if let Some(text) = text {
            self.move_below_rendered_line(state)?;
            self.terminal.write(&text)?;
            self.end_display_output(state)?;
            return Ok(edited);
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
            // Listing hooks above are synchronous and may provide output or
            // edit the draft without further input. Only the confirmation
            // continuation itself is unavailable once the read deadline has
            // fired.
            if state.input.read_deadline_hook {
                return Ok(edited);
            }
            self.move_below_rendered_line(state)?;
            let listing = if response.options.filenames {
                PendingListing::Filenames {
                    response,
                    word: word.to_vec(),
                }
            } else {
                PendingListing::Items(items)
            };
            state.completion.display = Some(CompletionDisplay::Confirm(listing));
            self.show_completion_display(state)?;
        } else {
            self.show_completion_items(state, items, terminal_width, true)?;
        }
        Ok(edited)
    }

    /// Process one response byte without starting a nested terminal read.
    pub(crate) fn handle_completion_byte(
        &mut self,
        state: &mut EditorState,
        byte: u8,
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        let display = state
            .completion
            .display
            .take()
            .expect("completion is awaiting input");
        match byte {
            0x03 => return self.handle_input_interrupt(state),
            0x07 => {
                self.ding()?;
                return match display {
                    CompletionDisplay::Confirm(_) => {
                        self.write_tracked_newline(state).map_err(Into::into)
                    }
                    CompletionDisplay::More(_) => {
                        self.dismiss_completion_prompt(state).map_err(Into::into)
                    }
                };
            }
            _ => {}
        }
        match display {
            CompletionDisplay::Confirm(listing) => match byte {
                b'n' | b'N' => self.write_tracked_newline(state).map_err(Into::into),
                b'y' | b'Y' | b' ' => {
                    let items = match listing {
                        PendingListing::Items(items) => items,
                        PendingListing::Filenames { response, word } => {
                            let (items, edited) =
                                self.completion_display_items(state, &response, &word, hooks)?;
                            if edited {
                                return Ok(());
                            }
                            CompletionDisplayItems::new(items)
                        }
                    };
                    self.write_tracked_newline(state)?;
                    self.show_completion_items(
                        state,
                        items,
                        self.completion_display_width(state),
                        false,
                    )
                }
                _ => {
                    self.ding_for_completion_confirmation()?;
                    state.completion.display = Some(CompletionDisplay::Confirm(listing));
                    Ok(())
                }
            },
            CompletionDisplay::More(page) => {
                let rows = match byte {
                    b'q' | b'Q' | b'n' | b'N' => {
                        return self.dismiss_completion_prompt(state).map_err(Into::into);
                    }
                    b'\r' | b'\n' => 1,
                    b' ' | b'y' | b'Y' => self.completion_page_rows(state),
                    _ => {
                        self.ding()?;
                        state.completion.display = Some(CompletionDisplay::More(page));
                        return Ok(());
                    }
                };
                self.clear_more_prompt(state)?;
                self.show_completion_page(state, page, rows, false)
            }
        }
    }

    /// Dismiss the pending display without dispatching a response byte.
    pub(crate) fn dismiss_pending_completion(
        &mut self,
        state: &mut EditorState,
    ) -> std::io::Result<()> {
        match state.completion.display.take() {
            Some(CompletionDisplay::Confirm(_)) => self.write_tracked_newline(state),
            Some(CompletionDisplay::More(_)) => self.dismiss_completion_prompt(state),
            None => Ok(()),
        }
    }

    fn clear_more_prompt(&mut self, state: &EditorState) -> std::io::Result<()> {
        let columns = self.tracked_terminal_columns(state);
        let (rows, pending_wrap) = measured_rows_for_output(MORE_PROMPT, columns);
        // At the right margin, the last wrap has not moved the cursor down yet.
        let rows = rows.saturating_sub(u16::from(pending_wrap));
        if rows > 0 {
            self.terminal.move_up(rows)?;
        }
        self.terminal.move_to_column(0)?;
        self.terminal.clear_to_screen_end()
    }

    fn dismiss_completion_prompt(&mut self, state: &mut EditorState) -> std::io::Result<()> {
        self.clear_more_prompt(state)?;
        self.end_display_output(state)
    }

    fn show_completion_items(
        &mut self,
        state: &mut EditorState,
        items: CompletionDisplayItems,
        width: usize,
        move_below: bool,
    ) -> Result<(), ReadlineError> {
        let page = CompletionPage::new(
            items,
            width,
            self.variable_is_on("print-completions-horizontally"),
        );
        let rows = if self.flag(BoolVariable::PageCompletions) {
            self.completion_page_rows(state)
        } else {
            page.rows
        };
        self.show_completion_page(state, page, rows, move_below)
    }

    fn completion_page_rows(&self, state: &EditorState) -> usize {
        self.terminal_screen_rows(state).saturating_sub(1).max(1)
    }

    fn show_completion_page(
        &mut self,
        state: &mut EditorState,
        mut page: CompletionPage,
        rows: usize,
        move_below: bool,
    ) -> Result<(), ReadlineError> {
        page.advance(rows);
        let more = page.visible.end < page.rows;
        // At the read deadline there is no session to answer a pager.
        if more && state.input.read_deadline_hook {
            return Ok(());
        }
        if move_below {
            self.move_below_rendered_line(state)?;
        }
        if more {
            state.completion.display = Some(CompletionDisplay::More(page));
            self.show_completion_display(state)?;
        } else {
            self.write_completion_rows(state, &page)?;
            // The final candidate ended with a newline; redraw from there.
            Self::reset_display_frame(state);
        }
        Ok(())
    }

    fn write_completion_rows(
        &mut self,
        state: &mut EditorState,
        page: &CompletionPage,
    ) -> std::io::Result<()> {
        let mut bytes = Vec::new();
        for row in page.visible.clone() {
            bytes.clear();
            page.append_row(row, &mut bytes);
            // Measure the newline with its row: CR cancels any deferred wrap.
            bytes.extend_from_slice(b"\r\n");
            self.write_tracked_bytes(state, &bytes)?;
        }
        Ok(())
    }

    pub(crate) fn show_completion_display(
        &mut self,
        state: &mut EditorState,
    ) -> std::io::Result<()> {
        let Some(display) = state.completion.display.take() else {
            return Ok(());
        };
        let result = match &display {
            CompletionDisplay::Confirm(listing) => self.write_tracked(state, &listing.prompt()),
            // Track the prompt's origin so the pager can replace it in place.
            CompletionDisplay::More(page) => self
                .write_completion_rows(state, page)
                .and_then(|()| self.terminal.write(MORE_PROMPT)),
        };
        state.completion.display = Some(display);
        result?;
        self.terminal.flush()
    }

    fn completion_display_items(
        &mut self,
        state: &mut crate::state::EditorState,
        response: &CompletionResponse,
        word: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<(Vec<String>, bool), crate::editor::ReadlineError> {
        let ls_colors = std::env::var("LS_COLORS").unwrap_or_default();
        self.completion_display_items_with_ls_colors(state, response, word, hooks, &ls_colors)
    }

    fn completion_display_items_with_ls_colors(
        &mut self,
        state: &mut crate::state::EditorState,
        response: &CompletionResponse,
        word: &[u8],
        hooks: &mut impl Hooks,
        ls_colors: &str,
    ) -> Result<(Vec<String>, bool), crate::editor::ReadlineError> {
        let filename_options = response.options.filenames.then(|| self.filename_options());
        let color_enabled = response.options.filenames && self.variable_is_on("colored-stats");
        let colors = if color_enabled {
            LsColorSpec::parse(ls_colors)
        } else {
            None
        };
        let visible_stats_flag = self.variable_is_on("visible-stats");
        let mut items = Vec::with_capacity(response.candidates.len());
        for candidate in response.candidates.iter() {
            let mut item = candidate
                .display
                .as_deref()
                .map(|display| {
                    if candidate.display_is_rendered() {
                        // Built-in filename rows already carry rendered
                        // listing text: escaping again would double the raw-byte
                        // markers, breaking both the color span match below
                        // and the emitted terminal bytes. Application display
                        // text is never rendered, so it is always escaped,
                        // even inside filename responses.
                        display.to_owned()
                    } else {
                        crate::buffer::escape_raw_marker(display)
                    }
                })
                .unwrap_or_else(|| {
                    if response.options.filenames {
                        filename_display_name(candidate.replacement_bytes())
                    } else {
                        self.render_completion_bytes(candidate.replacement_bytes())
                    }
                });
            let label_end = item.len();
            let metadata = candidate.filename_metadata();
            let mark_directories_override = response.options.mark_directories;
            let mut stat_cache = FilenameStatCache::default();
            let directory_marked = if let Some(options) = filename_options.as_ref() {
                if item.contains("\x1b[")
                    || (!options.mark_directories && mark_directories_override != Some(true))
                {
                    false
                } else if item.ends_with('/')
                    && !metadata.is_some_and(|metadata| metadata.is_basename_rewritten())
                {
                    metadata.is_some_and(|metadata| {
                        cached_filename_listing_marks_directory(
                            metadata,
                            options,
                            mark_directories_override,
                        )
                    })
                } else {
                    let (marked, edited) =
                        self.completion_hook(state, hooks, |hooks, editor| {
                            filename_listing_marks_directory(
                                word,
                                candidate.replacement_bytes(),
                                options,
                                metadata,
                                hooks,
                                editor,
                                FilenameListingContext {
                                    mark_directories_override,
                                    stat_cache: visible_stats_flag.then_some(&mut stat_cache),
                                },
                            )
                        })?;
                    if edited {
                        return Ok((Vec::new(), true));
                    }
                    marked
                }
            } else {
                false
            };
            let visible_marker = if visible_stats_flag && response.options.filenames {
                let (marker, edited) = self.completion_hook(state, hooks, |hooks, editor| {
                    filename_visible_stats_marker_with_cache(
                        word,
                        candidate.replacement_bytes(),
                        metadata,
                        hooks,
                        editor,
                        Some(&mut stat_cache),
                    )
                })?;
                if edited {
                    return Ok((Vec::new(), true));
                }
                marker
            } else {
                None
            };
            // GNU lists a filesystem symlink with only its `@` marker once
            // visible-stats applies (host-PTY probe17 matrix, every LS_COLORS
            // variant): the symlink marker supersedes the mark-directories
            // display slash, whether the completer or the listing added it.
            // Portable annotations keep their composed `/@` (unit-pinned),
            // as does an application label slash without a directory mark.
            let slash_superseded = visible_marker == Some('@')
                && !matches!(metadata, Some(FilenameMetadata::Annotated(_)));
            if slash_superseded
                && item.ends_with('/')
                && (directory_marked
                    || (candidate.display_is_rendered()
                        && !metadata.is_some_and(|metadata| metadata.is_basename_rewritten())))
            {
                item.pop();
            } else if directory_marked && !item.ends_with('/') && !slash_superseded {
                item.push('/');
            }
            let visible_marker_present =
                visible_marker.is_some_and(|marker| item.ends_with(marker));
            if color_enabled && !item.contains("\x1b[") {
                let color = colors.as_ref().and_then(|colors| {
                    filename_ls_color_code_from_spec(
                        word,
                        candidate.replacement_bytes(),
                        metadata,
                        colors,
                    )
                });
                let color_end = if matches!(metadata, Some(FilenameMetadata::Annotated(_)))
                    && candidate.display_text().is_some()
                {
                    let has_label_suffix = visible_marker.is_some_and(|marker| {
                        item.get(..label_end)
                            .is_some_and(|label| label.ends_with(marker))
                    }) || (directory_marked
                        && item
                            .get(..label_end)
                            .is_some_and(|label| label.ends_with('/')));
                    Some(label_end - usize::from(has_label_suffix))
                } else {
                    let name = filename_display_name(candidate.replacement_bytes());
                    item.starts_with(&name).then_some(name.len())
                };
                if let Some(end) = color_end {
                    match color {
                        Some(color) => {
                            item = format!("\x1b[{color}m{}\x1b[0m{}", &item[..end], &item[end..]);
                        }
                        None if !matches!(metadata, Some(FilenameMetadata::Annotated(_))) => {
                            item = format!("{}\x1b[0m{}", &item[..end], &item[end..]);
                        }
                        None => {}
                    }
                }
            }
            if let Some(marker) = visible_marker
                && !visible_marker_present
            {
                item.push(marker);
            }
            items.push(item);
        }
        let prefix_limit = self
            .variables
            .get("completion-prefix-display-length")
            .and_then(|value| value.parse::<isize>().ok())
            .filter(|value| *value > 0)
            .map(|value| value as usize)
            .unwrap_or(0);
        // A positive abbreviation limit takes precedence over coloring,
        // even when the shared prefix is too short to abbreviate.
        if (prefix_limit > 0 || self.variable_is_on("colored-completion-prefix"))
            && let Some(bytes) = response_common_prefix_bytes(response)
        {
            // Items live in one text domain: filename items are basenames
            // (`filename_display_name`), while other items are rendered. Prefixes
            // and replacements compared against them must use that same domain,
            // or they never match and over-count what they share.
            let item_text = |bytes: &[u8]| {
                if response.options.filenames {
                    filename_display_name(bytes)
                } else {
                    self.render_completion_bytes(bytes)
                }
            };
            let prefix = item_text(bytes);
            let visible = prefix.chars().count();
            if prefix_limit > 0 {
                if visible > prefix_limit {
                    for item in &mut items {
                        let (split, _) = split_ansi_visible_prefix(item, visible);
                        if strip_sgr_sequences(&item[..split]) == prefix {
                            item.replace_range(..split, "...");
                        }
                    }
                }
            } else if visible > 0 {
                let color = ls_color_named_code_in("readline-colored-completion-prefix", ls_colors)
                    .unwrap_or_else(|| "01;35".to_string());
                for (item, candidate) in items.iter_mut().zip(&response.candidates) {
                    if item_text(candidate.replacement_bytes()).starts_with(&prefix) {
                        *item = color_completion_prefix(item, visible, &color);
                    }
                }
            }
        }
        Ok((items, false))
    }

    fn render_completion_bytes(&self, bytes: &[u8]) -> String {
        crate::buffer::LineBuffer::from_bytes(bytes.to_vec())
            .render_text(None, self.render_options(), 0)
            .0
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    struct SilentTerminal;

    #[cfg(unix)]
    impl crate::terminal::TerminalIo for SilentTerminal {
        fn enter_raw_mode(&mut self) -> std::io::Result<()> {
            Ok(())
        }
        fn restore_mode(&mut self) -> std::io::Result<()> {
            Ok(())
        }
        fn read_event(
            &mut self,
            _timeout: Option<std::time::Duration>,
        ) -> std::io::Result<crate::terminal::TerminalEvent> {
            Ok(crate::terminal::TerminalEvent::Timeout)
        }
        fn write(&mut self, _text: &str) -> std::io::Result<()> {
            Ok(())
        }
        fn write_bytes(&mut self, _bytes: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
        fn size(&self) -> std::io::Result<crate::terminal::TerminalSize> {
            Ok(crate::terminal::TerminalSize {
                columns: 80,
                rows: 24,
            })
        }
        fn move_to_column(&mut self, _column: u16) -> std::io::Result<()> {
            Ok(())
        }
        fn clear_after_cursor(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    use super::{
        completion_columns, merge_completion_options, order_completion_response,
        response_common_prefix_bytes,
    };
    use crate::completion::{CompletionCandidate, CompletionOptions, CompletionResponse};

    fn response(prefix: Option<&[u8]>) -> CompletionResponse {
        CompletionResponse {
            candidates: vec![
                CompletionCandidate::plain(b"alpha".to_vec()),
                CompletionCandidate::plain(b"alphabet".to_vec()),
            ],
            common_prefix: prefix.map(<[u8]>::to_vec),
            ..CompletionResponse::default()
        }
    }

    #[test]
    fn common_prefix_override_is_validated_as_raw_bytes() {
        assert_eq!(
            response_common_prefix_bytes(&response(None)),
            Some(b"alpha".as_slice())
        );
        assert_eq!(
            response_common_prefix_bytes(&response(Some(b"al"))),
            Some(b"al".as_slice())
        );
        assert_eq!(
            response_common_prefix_bytes(&response(Some(b""))),
            Some(b"".as_slice())
        );
        assert_eq!(
            response_common_prefix_bytes(&response(Some(b"\xff"))),
            Some(b"alpha".as_slice())
        );

        let mut raw = response(Some(b"a\xff"));
        raw.candidates[0].set_replacement(b"a\xff-one".to_vec());
        raw.candidates[1].set_replacement(b"a\xff-two".to_vec());
        assert_eq!(
            response_common_prefix_bytes(&raw),
            Some(b"a\xff".as_slice())
        );
    }

    #[test]
    fn fallback_merge_preserves_completion_flags_and_duplicate_retention() {
        let mut options = CompletionOptions::default();
        merge_completion_options(
            &mut options,
            CompletionOptions {
                preserve_duplicates: true,
                suppress_quote: true,
                mark_symlinked_directories: Some(false),
                mark_directories: Some(false),
                ..CompletionOptions::default()
            },
        );
        assert!(options.preserve_duplicates);
        assert!(options.suppress_quote);
        assert_eq!(options.mark_symlinked_directories, Some(false));
        assert_eq!(options.mark_directories, Some(false));
        merge_completion_options(
            &mut options,
            CompletionOptions {
                mark_symlinked_directories: Some(true),
                mark_directories: Some(true),
                ..CompletionOptions::default()
            },
        );
        assert_eq!(options.mark_symlinked_directories, Some(false));
        assert_eq!(options.mark_directories, Some(false));

        let mut response = CompletionResponse {
            candidates: vec![
                CompletionCandidate::plain(b"same".to_vec()),
                CompletionCandidate::plain(b"same".to_vec()),
            ],
            options,
            ..CompletionResponse::default()
        };
        order_completion_response(&mut response);
        assert_eq!(response.candidates.len(), 2);
    }

    #[test]
    fn completion_columns_never_exceed_item_count() {
        assert_eq!(completion_columns(3, usize::MAX, 8), 3);
        assert_eq!(completion_columns(3, 20, 8), 2);
        assert_eq!(completion_columns(0, usize::MAX, 8), 1);
    }

    #[cfg(unix)]
    fn drive_filename_listing(
        candidates: Vec<CompletionCandidate>,
        word: &[u8],
        ls_colors: &str,
    ) -> Vec<String> {
        use crate::completion::{CompletionOptions, CompletionResponse};
        use crate::config::Config;
        use crate::editor::Editor;
        use crate::prompt::Prompt;
        use crate::state::EditorState;
        use history::History;

        let mut line = Editor::new(Config::default(), SilentTerminal, History::new());
        line.load_inputrc_str("set colored-stats on").unwrap();
        let response = CompletionResponse {
            candidates,
            options: CompletionOptions {
                filenames: true,
                ..CompletionOptions::default()
            },
            ..CompletionResponse::default()
        };
        let mut state = EditorState::new(Prompt::new(""), None);
        let result = line.completion_display_items_with_ls_colors(
            &mut state,
            &response,
            word,
            &mut (),
            ls_colors,
        );
        let (items, edited) = result.unwrap();
        assert!(!edited);
        items
    }

    #[cfg(unix)]
    #[test]
    fn filename_listing_escapes_application_display_text() {
        use crate::buffer::{bytes_lossless, rendered_string_to_bytes};

        // Two literal raw-byte markers: without escaping, listing would emit
        // one marker; a marker plus a private-use placeholder byte: without
        // escaping, listing would emit raw 0xe9.
        let doubled = "x\u{200b}\u{200b}y".to_string();
        let marked = format!("a\u{200b}{}b", bytes_lossless(&[0xe9]));
        let candidates = vec![
            CompletionCandidate::new(b"app-one".to_vec(), Some(doubled.clone())),
            CompletionCandidate::new(b"app-two".to_vec(), Some(marked.clone())),
        ];
        assert!(
            candidates.iter().all(|c| !c.display_is_rendered()),
            "application display text is never rendered"
        );
        // Colored-stats stays on so the filename color span logic runs over
        // application text without crashing or claiming a match.
        let items = drive_filename_listing(candidates, b"app", "fi=34");
        assert_eq!(items.len(), 2);
        let emitted: Vec<Vec<u8>> = items
            .iter()
            .map(|item| rendered_string_to_bytes(item).into_owned())
            .collect();
        for expected in [doubled.into_bytes(), marked.into_bytes()] {
            assert!(
                emitted.contains(&expected),
                "application display text must survive listing literally: {emitted:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn filename_listing_escapes_hook_replaced_builtin_display() {
        use crate::buffer::rendered_string_to_bytes;
        use crate::completion::filename::{FilenameOptions, complete_filenames_bytes};
        use crate::config::Config;
        use crate::editor::Editor;
        use history::History;
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(OsString::from_vec(b"match-a".to_vec())),
            b"",
        )
        .unwrap();
        let word = format!("{}/match-", dir.path().display());
        let line = Editor::new(Config::default(), SilentTerminal, History::new());
        let response = complete_filenames_bytes(
            word.as_bytes(),
            &FilenameOptions::from_variables(&line.variables),
            &mut (),
        );
        assert_eq!(response.candidates.len(), 1);
        assert!(
            response.candidates.iter().all(|c| c.display_is_rendered()),
            "built-in filename rows carry rendered display text"
        );
        // A hook replacing the display supplies ordinary application text
        // again, so listing must escape it back to the literal markers.
        let marker_text = "q\u{200b}\u{200b}q".to_string();
        let mut candidates = response.candidates.clone();
        candidates[0].set_display(Some(marker_text.clone()));
        assert!(!candidates[0].display_is_rendered());
        let items = drive_filename_listing(candidates, word.as_bytes(), "fi=34");
        assert_eq!(items.len(), 1);
        assert_eq!(
            rendered_string_to_bytes(&items[0]),
            marker_text.into_bytes(),
            "hook-replaced display must survive listing literally: {:?}",
            items[0]
        );
    }

    #[cfg(unix)]
    #[test]
    fn filename_listing_fallback_renders_raw_bytes_colored_after_display_cleared() {
        use crate::buffer::rendered_string_to_bytes;
        use crate::completion::filename::{FilenameOptions, complete_filenames_bytes};
        use crate::config::Config;
        use crate::editor::Editor;
        use history::History;
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(OsString::from_vec(b"match-\xff".to_vec())),
            b"",
        )
        .unwrap();
        let word = format!("{}/match-", dir.path().display());
        let line = Editor::new(Config::default(), SilentTerminal, History::new());
        let response = complete_filenames_bytes(
            word.as_bytes(),
            &FilenameOptions::from_variables(&line.variables),
            &mut (),
        );
        assert_eq!(response.candidates.len(), 1);
        // Clearing the display returns to the no-display fallback, which
        // renders the raw byte inside the filename color span.
        let mut candidates = response.candidates.clone();
        candidates[0].set_display(None);
        let items = drive_filename_listing(candidates, word.as_bytes(), "fi=34");
        assert_eq!(items.len(), 1);
        assert_eq!(
            rendered_string_to_bytes(&items[0]),
            [
                b"\x1b[34mmatch-".as_slice(),
                b"\xff".as_slice(),
                b"\x1b[0m".as_slice()
            ]
            .concat(),
            "cleared display must fall back to raw colored bytes: {:?}",
            items[0]
        );
    }

    #[cfg(unix)]
    #[test]
    fn colored_filename_listing_emits_raw_bytes_with_color_span() {
        use crate::buffer::rendered_string_to_bytes;
        use crate::completion::filename::{FilenameOptions, complete_filenames_bytes};
        use crate::config::Config;
        use crate::editor::Editor;
        use crate::prompt::Prompt;
        use crate::state::EditorState;
        use history::History;
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let dir = tempfile::tempdir().unwrap();
        for name in [
            b"match-\xff".as_slice(),
            b"match-\xc3".as_slice(),
            "match-é".as_bytes(),
        ] {
            std::fs::write(dir.path().join(OsString::from_vec(name.to_vec())), b"").unwrap();
        }
        let word = format!("{}/match-", dir.path().display());
        let mut line = Editor::new(Config::default(), SilentTerminal, History::new());
        line.load_inputrc_str("set colored-stats on").unwrap();
        let response = complete_filenames_bytes(
            word.as_bytes(),
            &FilenameOptions::from_variables(&line.variables),
            &mut (),
        );
        assert_eq!(response.candidates.len(), 3);
        let mut state = EditorState::new(Prompt::new(""), None);
        let (items, edited) = line
            .completion_display_items_with_ls_colors(
                &mut state,
                &response,
                word.as_bytes(),
                &mut (),
                "fi=34",
            )
            .unwrap();
        assert!(!edited);
        let emitted: Vec<Vec<u8>> = items
            .iter()
            .map(|item| rendered_string_to_bytes(item).into_owned())
            .collect();
        let span =
            |name: &[u8]| [b"\x1b[34mmatch-".as_slice(), name, b"\x1b[0m".as_slice()].concat();
        for name in [b"\xff".as_slice(), b"\xc3".as_slice(), "é".as_bytes()] {
            assert!(
                emitted.contains(&span(name)),
                "colored raw listing bytes missing for {name:?}: {emitted:?}"
            );
        }
        let (items, edited) = line
            .completion_display_items_with_ls_colors(
                &mut state,
                &response,
                word.as_bytes(),
                &mut (),
                "fi=34:*",
            )
            .unwrap();
        assert!(!edited);
        let emitted: Vec<Vec<u8>> = items
            .iter()
            .map(|item| rendered_string_to_bytes(item).into_owned())
            .collect();
        let reset_span = |name: &[u8]| [b"match-".as_slice(), name, b"\x1b[0m".as_slice()].concat();
        for name in [b"\xff".as_slice(), b"\xc3".as_slice(), "é".as_bytes()] {
            assert!(
                emitted.contains(&reset_span(name)),
                "malformed LS_COLORS must suppress styling but retain reset for {name:?}: {emitted:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn filename_listing_shows_filesystem_symlink_to_directory_with_only_at() {
        use crate::buffer::rendered_string_to_bytes;
        use crate::completion::CompletionResponse;
        use crate::completion::filename::{FilenameOptions, complete_filenames_bytes};
        use crate::completion::{CompletionCandidate, CompletionFileKind, CompletionOptions};
        use crate::config::Config;
        use crate::editor::Editor;
        use crate::prompt::Prompt;
        use crate::state::EditorState;
        use history::History;

        // Host-PTY probe17 matrix: GNU lists a filesystem symlink to a
        // directory as `name@` once visible-stats applies, in every LS_COLORS
        // variant; the mark-directories slash stays while `@` is off.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("match-dir")).unwrap();
        std::fs::create_dir(dir.path().join("realdir")).unwrap();
        std::os::unix::fs::symlink("realdir", dir.path().join("match-link")).unwrap();
        let word = format!("{}/match-", dir.path().display());

        let completed = Editor::new(Config::default(), SilentTerminal, History::new());
        let response = complete_filenames_bytes(
            word.as_bytes(),
            &FilenameOptions::from_variables(&completed.variables),
            &mut (),
        );
        assert_eq!(response.candidates.len(), 2);

        let list = |inputrc: &str, ls_colors: &str, response: &CompletionResponse| {
            let mut line = Editor::new(Config::default(), SilentTerminal, History::new());
            line.load_inputrc_str(inputrc).unwrap();
            let mut state = EditorState::new(Prompt::new(""), None);
            let result = line.completion_display_items_with_ls_colors(
                &mut state,
                response,
                word.as_bytes(),
                &mut (),
                ls_colors,
            );
            let (items, edited) = result.unwrap();
            assert!(!edited);
            let mut emitted: Vec<Vec<u8>> = items
                .iter()
                .map(|item| rendered_string_to_bytes(item).into_owned())
                .collect();
            emitted.sort();
            emitted
        };

        assert_eq!(
            list(
                "set colored-stats on\nset visible-stats on",
                "ln=target:di=34",
                &response
            ),
            [
                b"\x1b[34mmatch-dir\x1b[0m/".as_slice(),
                b"\x1b[34mmatch-link\x1b[0m@".as_slice(),
            ],
            "symlink to directory keeps only `@`, outside the color span",
        );
        assert_eq!(
            list(
                "set colored-stats off\nset visible-stats on",
                "ln=target:di=34",
                &response
            ),
            [b"match-dir/".as_slice(), b"match-link@".as_slice()],
            "uncolored visible-stats listing keeps only `@` for the symlink",
        );
        assert_eq!(
            list("set colored-stats on", "ln=target", &response),
            [
                b"\x1b[01;34mmatch-dir\x1b[0m/".as_slice(),
                b"\x1b[01;34mmatch-link\x1b[0m/".as_slice(),
            ],
            "without visible-stats the display slash stays on the symlink",
        );

        // Portable annotations keep their composed `/@` (unit-pinned): the
        // `@`-only rule covers filesystem symlinks, never annotated kinds.
        let annotated = CompletionResponse {
            candidates: vec![
                CompletionCandidate::with_file_kind(
                    b"vlink".to_vec(),
                    None,
                    CompletionFileKind::Symlink { to_directory: true },
                ),
                CompletionCandidate::with_file_kind(
                    b"vtarget".to_vec(),
                    None,
                    CompletionFileKind::SymlinkWithTarget {
                        target: crate::completion::SymlinkTargetKind::Directory,
                    },
                ),
            ],
            options: CompletionOptions {
                filenames: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            list(
                "set colored-stats on\nset visible-stats on",
                "ln=target:di=34",
                &annotated
            ),
            [
                b"\x1b[34mvtarget\x1b[0m/@".as_slice(),
                b"vlink/@".as_slice(),
            ],
            "annotated directory symlinks keep `/@`",
        );
    }
}
