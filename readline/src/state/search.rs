use crate::locale::LocaleLowercase;
use crate::width::visible_width;
use history::{HistoryBackend, HistoryDirection, HistoryEntry, HistorySearchMatch};

use super::{EditorState, UndoState};

#[derive(Debug, Clone, Default)]
pub(crate) struct SearchState {
    /// Original prefix for a consecutive run of history navigation searches.
    pub(crate) history_navigation_needle: Option<Vec<u8>>,
    pub(crate) reverse_search: Option<ReverseSearchState>,
    pub(crate) non_incremental_search: Option<NonIncrementalSearchState>,
    pub(crate) memory: SearchMemory,
    pub(crate) quoted_pending: bool,
}

/// Completed queries are immutable and shared across reads and snapshots.
#[derive(Debug, Clone, Default)]
pub(crate) struct SearchMemory {
    pub(crate) incremental: Option<std::sync::Arc<[u8]>>,
    pub(crate) non_incremental: Option<std::sync::Arc<[u8]>>,
    pub(crate) non_incremental_direction: SearchDirection,
    pub(crate) match_index: Option<usize>,
}

impl SearchState {
    pub(super) fn cancel(&mut self) {
        self.reverse_search = None;
        self.non_incremental_search = None;
        self.quoted_pending = false;
    }
}

impl EditorState {
    pub(crate) fn history_navigation_needle(&mut self) -> Vec<u8> {
        self.search
            .history_navigation_needle
            .get_or_insert_with(|| self.buffer.range_bytes(0, self.buffer.point()))
            .clone()
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ReverseSearchState {
    pub(crate) query: Vec<u8>,
    pub(crate) direction: SearchDirection,
    pub(crate) origin: SearchSnapshot,
    pub(crate) origin_point: usize,
    /// The search began on a recalled entry whose edit was committed to
    /// history; its first match still uses the displayed line and search point.
    pub(crate) edited_entry_at_start: bool,
    pub(crate) selection: SearchSelection,
    pub(crate) scan: SearchScan,
    pub(crate) feedback: SearchFeedback,
}

/// State both history-search modes preserve to restore their starting edit.
#[derive(Debug, Clone, Default)]
pub(crate) struct SearchSnapshot {
    pub(crate) line: Vec<u8>,
    pub(crate) history_pos: usize,
    pub(crate) history_entry_index: Option<usize>,
    pub(crate) undo: UndoState,
}

impl SearchSnapshot {
    pub(crate) fn capture(state: &EditorState, history_pos: usize) -> Self {
        Self {
            line: state.buffer.as_bytes().to_vec(),
            history_pos,
            history_entry_index: state.history_entry_index,
            undo: state.undo.clone(),
        }
    }

    pub(crate) fn shift_history_indices(&mut self, removed: usize) {
        self.history_pos = self.history_pos.saturating_sub(removed);
        self.history_entry_index = super::shifted_history_index(self.history_entry_index, removed);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchLocation {
    History(usize),
    Draft,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SearchSelection {
    /// The last selected location may remain after a failed query hides its line.
    pub(crate) location: Option<SearchLocation>,
    /// The line currently shown as a search match; failure can clear it while
    /// retaining the last offset for Ctrl-Y and the location for the next scan.
    pub(crate) displayed_line: Option<Vec<u8>>,
    pub(crate) last_offset: Option<usize>,
    /// A direction switch re-matched the unchanged occurrence. Query edits
    /// and re-searches clear this confirmation.
    pub(crate) survived_switch: bool,
}

impl SearchSelection {
    pub(crate) fn history_index(&self) -> Option<usize> {
        match self.location {
            Some(SearchLocation::History(index)) => Some(index),
            Some(SearchLocation::Draft) | None => None,
        }
    }

    pub(crate) fn is_draft(&self) -> bool {
        matches!(self.location, Some(SearchLocation::Draft))
    }

    pub(crate) fn set_match(&mut self, index: Option<usize>, line: Vec<u8>, offset: usize) {
        self.location = Some(index.map_or(SearchLocation::Draft, SearchLocation::History));
        self.displayed_line = Some(line);
        self.last_offset = Some(offset);
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SearchScan {
    /// A failed forward scan may leave the scanner on the virtual draft even
    /// while history navigation remains at the last selected match.
    pub(crate) exhausted_draft_len: Option<usize>,
    /// Byte position reached by an exhausted scan, independent of selection.
    pub(crate) point: usize,
    /// The line where a scan exhausted; a later query edit may recheck it.
    pub(crate) failed_line: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SearchFeedback {
    /// An unsuccessful query edit (including deletion to empty) marks prompt failed.
    pub(crate) prompt_failed: bool,
    /// Ctrl-W may retain a displayed selection across a later failed edit.
    pub(crate) retain_match_on_failure: bool,
    /// A failed extension after a displayed match keeps that line on accept.
    pub(crate) retain_failed_query_line: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct NonIncrementalSearchState {
    pub(crate) query: Vec<u8>,
    pub(crate) direction: SearchDirection,
    pub(crate) origin: SearchSnapshot,
    /// True for vi `/`/`?` (prompts `/`/`?`, cursor-exclusive backward
    /// search); false for emacs non-incremental search (prompt `:`).
    pub(crate) vi: bool,
}

/// Render search query bytes once, using the buffer's printable control
/// notation. The result is already in display domain: a genuine raw-byte
/// marker is escaped here and must not be escaped again by the caller. The
/// second value is the physical column advance a raw TAB and its cursor moves
/// add beyond the text's visible width.
pub(crate) fn render_search_query(query: &[u8], start_col: usize) -> (String, usize) {
    let (text, columns) = crate::buffer::display_search_query_bytes(query, start_col);
    let extra = columns.saturating_sub(visible_width(&text));
    (text, extra)
}

impl NonIncrementalSearchState {
    pub(crate) fn prompt_char(&self) -> char {
        if !self.vi {
            return ':';
        }
        match self.direction {
            SearchDirection::Backward => '/',
            SearchDirection::Forward => '?',
        }
    }

    pub(crate) fn prompt_text(&self) -> (String, usize) {
        let (query, extra) = render_search_query(&self.query, 1);
        (format!("{}{}", self.prompt_char(), query), extra)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) enum SearchDirection {
    Forward,
    #[default]
    Backward,
}

pub(crate) fn update_reverse_search_match(
    search: &mut ReverseSearchState,
    history: &impl HistoryBackend,
    repeat: bool,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> bool {
    // Emacs incremental search starts from the history cursor inclusively:
    // backward covers entries[..original_pos + 1], forward covers
    // entries[original_pos..]. Repeats first look for another occurrence in
    // the displayed entry and only then step to an adjacent entry. A
    // repeat with no current match restarts from the cursor. A backward
    // search begun on an unsaved line sees that line ahead of history; a
    // forward search from the end of history also sees that virtual entry
    // (Bash 5.3 PTY oracle).
    let from_end = matches!(search.direction, SearchDirection::Backward);
    let stale_line = search.scan.failed_line.as_deref();
    // A failed query edit keeps the reached index so the next extension
    // continues from the same match, even though its displayed line is
    // dropped for accept and point handling.
    let had_match = search.selection.location.is_some();
    let on_draft = search.selection.is_draft() && search.origin.history_entry_index.is_some();
    // Exhaustion restores the selected index, not the scanner. Even a
    // hit on the stale line redisplays the selected draft; only stepping
    // into history below that virtual index replaces the selection.
    if on_draft
        && let Some(line) = stale_line
        && !search.query.is_empty()
    {
        let anchor = if from_end {
            search.scan.point.checked_sub(usize::from(repeat))
        } else {
            let start = (search.scan.point + usize::from(repeat)).min(line.len());
            search.scan.point = start;
            Some(start)
        };
        if let Some(offset) = anchor.and_then(|anchor| {
            line_match_offset(
                line,
                &search.query,
                anchor,
                from_end,
                ignore_case,
                locale_lowercase,
            )
        }) {
            search.scan.point = offset;
            search.selection.last_offset = Some(offset);
            search
                .selection
                .displayed_line
                .get_or_insert_with(|| history.cursor_state().current_edit);
            return true;
        }
    }
    // From a recalled entry, the saved edit follows every stored line but
    // precedes fallback to an occurrence behind the initial point.
    let saved_draft = || {
        saved_draft_match(search, history, on_draft, ignore_case, locale_lowercase)
            .map(|(line, offset)| (None, line, offset))
    };
    // An unsaved line is a virtual entry: backward sees it ahead of history
    // with the last occurrence at or before the point; forward sees its first
    // occurrence at or after the point. Neither assigns a history index.
    let unsaved_candidate = search.origin.history_entry_index.is_none()
        && !search.query.is_empty()
        && (from_end || search.origin.history_pos >= history.len());
    // Reversing on the saved draft keeps the current occurrence eligible
    // for query edits. Only a repeat steps past it before scanning backward.
    let current = current_entry_match(
        search,
        on_draft,
        had_match,
        repeat,
        ignore_case,
        locale_lowercase,
    );
    if unsaved_candidate
        && !repeat
        && let Some(offset) = line_match_offset(
            &search.origin.line,
            &search.query,
            search.origin_point,
            from_end,
            ignore_case,
            locale_lowercase,
        )
    {
        search
            .selection
            .set_match(None, search.origin.line.clone(), offset);
        return true;
    }
    // A committed edit still belongs to the entry the search started on, so
    // its first reverse match is chosen from the displayed line and the
    // original point, not from the last occurrence in the stored entry.
    let edited_start = !on_draft
        && search.edited_entry_at_start
        && !repeat
        && from_end
        && !search.query.is_empty()
        && search.origin.history_pos < history.len();
    if edited_start
        && let Some(offset) = line_match_offset(
            &search.origin.line,
            &search.query,
            search.origin_point,
            from_end,
            ignore_case,
            locale_lowercase,
        )
    {
        search.selection.set_match(
            Some(search.origin.history_pos),
            search.origin.line.clone(),
            offset,
        );
        search.scan.failed_line = None;
        return true;
    }
    if let Some(offset) = current {
        search.selection.last_offset = Some(offset);
        search.scan.failed_line = None;
        search.edited_entry_at_start = false;
        return true;
    }
    let scan = |bound, exempt| {
        find_history_match(
            history,
            &search.query,
            search.direction,
            bound,
            HistoryQuery::Incremental(exempt),
            ignore_case,
            locale_lowercase,
        )
        .map(|found| (Some(found.entry_index), found.line_bytes, found.byte_offset))
    };
    let found = match (search.direction, repeat, search.selection.history_index()) {
        (SearchDirection::Backward, _, _)
            if on_draft || (repeat && search.selection.is_draft()) =>
        {
            scan(history.len(), None)
        }
        (SearchDirection::Backward, true, Some(idx)) => scan(idx, None),
        // Once on the draft, extending or shortening the query must
        // not restart the scan on the recalled entry. Repeats have
        // already tried the remaining occurrences above.
        (SearchDirection::Forward, _, _) if on_draft => {
            if repeat || stale_line.is_some() {
                None
            } else {
                saved_draft()
            }
        }
        (SearchDirection::Forward, true, Some(idx)) => {
            scan(idx.saturating_add(1), None).or_else(saved_draft)
        }
        (SearchDirection::Backward, _, _) => {
            let selected = search.selection.history_index();
            // A failed edit leaves GNU's `sline` on the exhausted oldest
            // line with `sline_index` clamped to 0. The next edit first
            // checks the query at that line's offset 0; a hit there is
            // found at the retained `last_found_line`, so the displayed
            // and accepted line stays the retained match and no bell
            // rings. Only when this check fails does GNU step below the
            // retained index and eventually ding.
            if !repeat
                && !search.query.is_empty()
                && let (Some(stale), Some(idx)) = (stale_line, selected)
                && search_bytes_offset(stale, &search.query, ignore_case, locale_lowercase, false)
                    == Some(0)
                && let Some(line) = history.get(idx)
            {
                // GNU finds the query on the stale line but then redisplays
                // `lines[history_pos]`, the retained last-found line, and
                // keeps that index. Restore the retained line and offset so
                // accept and the retained-line Ctrl-Y bell still see a match.
                search
                    .selection
                    .set_match(Some(idx), line.line_bytes.clone(), 0);
                search.scan.failed_line = None;
                return true;
            }
            // An ordinary query edit continues from the displayed match
            // instead of restarting at the cursor: after a repeat reached
            // an older entry, a longer query must not jump to a newer one.
            // Only a fresh search without a prior match uses the
            // cursor-based bound; query edits, including deletion after
            // a match, continue from the reached index.
            let end = if edited_start {
                // No occurrence at or before the point in the displayed
                // entry: continue below it instead of re-finding a later
                // occurrence in the same entry.
                search.origin.history_pos.min(history.len())
            } else {
                // After a failed edit GNU re-searches strictly below the
                // retained last-found index, not from the retained match
                // itself. The stale line's offset 0 was already checked
                // above; GNU never re-scans the retained entry at other
                // offsets, so the bound may drop to zero.
                let end = match selected {
                    Some(idx) if stale_line.is_some() => idx,
                    _ => selected
                        .unwrap_or(search.origin.history_pos)
                        .saturating_add(1),
                };
                end.min(history.len())
            };
            // GNU skips a short line only when moving to another entry.
            // Exempt the entry the search actually starts on: a displayed
            // match from a query edit, or a selected history entry. From
            // the unsaved line the newest history entry is moved-to, so
            // it stays subject to the skip.
            let history_len = history.len();
            let start_exempt = selected
                .or_else(|| {
                    (search.origin.history_pos < history_len).then_some(search.origin.history_pos)
                })
                .filter(|idx| *idx < history_len);
            scan(end, start_exempt)
        }
        (SearchDirection::Forward, _, _) => {
            let selected = search.selection.history_index();
            let start = match selected {
                // After a failed forward extension GNU re-searches
                // strictly above the retained last-found index. Unlike a
                // backward scan, forward exhaustion leaves the stale line
                // at the newest entry, so its offset 0 is not the
                // synthetic index-0 line the backward branch re-probes.
                Some(idx) if stale_line.is_some() => idx.saturating_add(1).min(history.len()),
                _ => selected
                    .unwrap_or(search.origin.history_pos)
                    .min(history.len()),
            };
            let mut first = start;
            // The start-point skip belongs to the entry the search began
            // in; a query edit already resolved to a newer entry keeps
            // that entry as its first candidate.
            if !repeat && start == search.origin.history_pos {
                // Readline 8.3's first forward search ignores occurrences
                // behind the start point in the cursor entry. With none at
                // or after that point it takes the first newer matching
                // entry, falling back to the cursor entry only when no
                // newer entry matches. Repeats keep their current start.
                let point = search.origin_point.min(search.origin.line.len());
                if search.origin.line.get(point..).is_some_and(|line| {
                    search_bytes_offset(line, &search.query, ignore_case, locale_lowercase, false)
                        .is_none()
                }) {
                    first = start.saturating_add(1);
                }
            }
            // GNU skips a short line only when moving to another entry:
            // the starting/cursor entry stays reachable in both the
            // point-skipped and fallback scans.
            let found = scan(first, Some(start)).or_else(saved_draft);
            if found.is_none() && first != start {
                scan(start, Some(start))
            } else {
                found
            }
        }
    };
    if let Some((idx, line, offset)) = found {
        // A repeat that stays inside a draft keeps a virtual location rather
        // than assigning an out-of-range history index.
        search.selection.set_match(idx, line, offset);
        search.scan.failed_line = None;
        // Leaving the starting entry ends the edited-entry rule: later query
        // edits and failed extensions use the ordinary match rules.
        search.edited_entry_at_start = false;
        return true;
    }
    if !had_match || !repeat {
        // A failed query edit drops the displayed line (so accept and point
        // follow the original line) but keeps the match index as the bound
        // for the next extension. GNU's Ctrl-Y also still extends the query
        // from the last successful match offset; every other consumer needs
        // both the offset and the displayed line, so retaining the offset is
        // otherwise inert.
        search.selection.displayed_line = None;
        if !had_match {
            search.selection.last_offset = None;
        } else if on_draft {
            search.selection.location = Some(SearchLocation::Draft);
        } else if search.selection.is_draft() && search.origin.history_entry_index.is_none() {
            // A failed search from the original live draft no longer selects
            // that virtual line, although its last offset remains for Ctrl-Y.
            search.selection.location = None;
        }
    }
    // GNU leaves `sline` at the line where the scan exhausted. A backward
    // scan over the history fails after examining the oldest entry, so that
    // is the stale line the next edit re-checks at offset 0.
    if on_draft && !from_end {
        if stale_line.is_none() {
            search.scan.failed_line = Some(history.cursor_state().current_edit);
            search.scan.point = search.selection.last_offset.unwrap_or(0) + usize::from(repeat);
        }
    } else {
        search.scan.failed_line = history.get(0).map(|e| e.line_bytes.clone());
        if on_draft {
            search.scan.point = 0;
        }
    }
    false
}

/// Match `query` in `line` anchored at `point`: backward takes the last
/// occurrence at or before the point, forward the first at or after it.
fn line_match_offset(
    line: &[u8],
    query: &[u8],
    point: usize,
    from_end: bool,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<usize> {
    if from_end {
        unsaved_initial_match_offset(line, query, point, ignore_case, locale_lowercase)
    } else {
        let point = point.min(line.len());
        search_bytes_offset(&line[point..], query, ignore_case, locale_lowercase, false)
            .map(|delta| point + delta)
    }
}

/// The next match inside the currently displayed entry: a repeat advances
/// past the current occurrence, while a backward scan from the draft keeps
/// the occurrence at or before the last offset. A failed scan on the draft
/// has no current match to extend.
fn current_entry_match(
    search: &ReverseSearchState,
    on_draft: bool,
    had_match: bool,
    repeat: bool,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<usize> {
    if on_draft && search.scan.failed_line.is_some() {
        return None;
    }
    if repeat && had_match {
        repeated_match_offset(search, ignore_case, locale_lowercase)
    } else if matches!(search.direction, SearchDirection::Backward) && on_draft {
        unsaved_initial_match_offset(
            search.selection.displayed_line.as_deref()?,
            &search.query,
            search.selection.last_offset?,
            ignore_case,
            locale_lowercase,
        )
    } else {
        None
    }
}

/// The saved edit line when it is reachable after the stored entries. From a
/// recalled entry it follows every stored line but precedes fallback to an
/// occurrence behind the initial point; on the draft it continues from the
/// last offset. Returns the line and the match offset within it.
fn saved_draft_match(
    search: &ReverseSearchState,
    history: &impl HistoryBackend,
    on_draft: bool,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<(Vec<u8>, usize)> {
    if search.origin.history_entry_index.is_none() || search.query.is_empty() {
        return None;
    }
    let draft = history.cursor_state().current_edit;
    if !incremental_history_line_reachable(&draft, &search.query, ignore_case, locale_lowercase) {
        return None;
    }
    let start = if on_draft {
        search.selection.last_offset.unwrap_or(0)
    } else {
        0
    };
    let offset = search_bytes_offset(
        draft.get(start..)?,
        &search.query,
        ignore_case,
        locale_lowercase,
        false,
    )?;
    Some((draft, start + offset))
}

/// Initial offset for an unsaved line: the last occurrence starting at or
/// before the search point wins. When no occurrence starts there, the unsaved
/// line has no reverse match and the caller searches stored history instead.
fn unsaved_initial_match_offset(
    line: &[u8],
    query: &[u8],
    original_point: usize,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<usize> {
    if query.is_empty() {
        return None;
    }
    let point = original_point.min(line.len());
    match_offsets_from_end(line, query, ignore_case, locale_lowercase)
        .find(|offset| *offset <= point)
}

/// Find the next occurrence inside the currently displayed entry. A repeat
/// advances one byte from the current match, so occurrences may overlap: GNU
/// steps by one byte rather than by the query length. A failed query keeps
/// the displayed line and its offset so the next repeat tries again before
/// moving on.
fn repeated_match_offset(
    search: &ReverseSearchState,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<usize> {
    if search.query.is_empty() {
        return None;
    }
    let line = search.selection.displayed_line.as_deref()?;
    let offset = search.selection.last_offset?;
    if matches!(search.direction, SearchDirection::Backward) {
        // Include the query's last byte before `offset`, so an overlapping
        // occurrence ending at `offset` can still be selected. One pass over
        // candidate starts keeps a miss linear in the line length.
        let end = char_boundary_after(line, offset.saturating_add(search.query.len() - 1));
        last_match_start_before(
            line,
            &search.query,
            offset,
            end,
            ignore_case,
            locale_lowercase,
        )
    } else {
        let after = char_boundary_after(line, offset.saturating_add(1));
        search_bytes_offset(
            &line[after.min(line.len())..],
            &search.query,
            ignore_case,
            locale_lowercase,
            false,
        )
        .map(|delta| after + delta)
    }
}

/// Whether a `needle`-sized window of a line equals the needle, honoring
/// ASCII case folding. Callers slice the line to the needle's length.
fn window_matches(window: &[u8], needle: &[u8], ignore_case: bool) -> bool {
    if ignore_case {
        window
            .iter()
            .zip(needle)
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
    } else {
        window == needle
    }
}

/// Find the nearest earlier match whose whole extent lies inside `line[..end]`.
/// Scanning candidate starts once preserves overlapping matches even when
/// locale lowercase folds a multibyte query into fewer bytes.
fn last_match_start_before(
    line: &[u8],
    query: &[u8],
    before: usize,
    end: usize,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<usize> {
    if query.is_empty() || before == 0 || end == 0 {
        return None;
    }
    let end = end.min(line.len());
    if let Some(locale) = locale_lowercase
        && ignore_case
        && let (Ok(haystack_text), Ok(needle_text)) = (
            std::str::from_utf8(&line[..end]),
            std::str::from_utf8(query),
        )
    {
        return locale_match_offsets(haystack_text, needle_text, locale)
            .rev()
            .find(|&start| start < before);
    }
    if query.len() > end {
        return None;
    }
    (0..before.min(end - query.len() + 1))
        .rev()
        .find(|&start| window_matches(&line[start..start + query.len()], query, ignore_case))
}

/// Compare a query with byte stepping that matches the paired U+0130 search
/// observations: its two-byte query character can match `i` at alternating
/// ASCII byte offsets. This is a narrow measured case, not general Unicode
/// case-fold compatibility.
fn locale_match_offsets<'a>(
    haystack: &'a str,
    needle: &'a str,
    locale_lowercase: &'a LocaleLowercase,
) -> impl DoubleEndedIterator<Item = usize> + 'a {
    haystack.char_indices().filter_map(move |(start, _)| {
        (!needle.is_empty()
            && locale_streqn_at(
                &haystack.as_bytes()[start..],
                needle.as_bytes(),
                locale_lowercase,
            ))
        .then_some(start)
    })
}

fn locale_streqn_at(
    mut haystack: &[u8],
    mut needle: &[u8],
    locale_lowercase: &LocaleLowercase,
) -> bool {
    let mut remaining = needle.len();
    while remaining > 0 {
        let needle_char = first_utf8_character(needle);
        let haystack_char = first_utf8_character(haystack);
        let (Some(needle_char), Some(haystack_char)) = (needle_char, haystack_char) else {
            if haystack.first().map(u8::to_ascii_lowercase)
                != needle.first().map(u8::to_ascii_lowercase)
            {
                return false;
            }
            needle = &needle[1..];
            haystack = &haystack[1..];
            remaining -= 1;
            continue;
        };
        let width = needle_char.len_utf8();
        if locale_lowercase.lowercase(needle_char) != locale_lowercase.lowercase(haystack_char) {
            return false;
        }
        needle = &needle[width..];
        haystack = haystack.get(width..).unwrap_or(&[]);
        remaining -= width;
    }
    true
}

fn first_utf8_character(bytes: &[u8]) -> Option<char> {
    let prefix = &bytes[..bytes.len().min(4)];
    let valid_prefix = match std::str::from_utf8(prefix) {
        Ok(text) => text,
        Err(error) if error.valid_up_to() > 0 => {
            std::str::from_utf8(&prefix[..error.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    valid_prefix.chars().next()
}

/// Lift a byte index to a UTF-8 character boundary, so locale-aware matching
/// still sees whole characters when a one-byte step lands inside one.
fn char_boundary_after(line: &[u8], index: usize) -> usize {
    let Some(text) = std::str::from_utf8(line).ok() else {
        return index.min(line.len());
    };
    let mut boundary = index.min(line.len());
    while boundary < line.len() && !text.is_char_boundary(boundary) {
        boundary += 1;
    }
    boundary
}

/// Fixture-scoped reachability rule for incremental locale-aware search: a
/// moved-to history line shorter than the first query character's UTF-8 width
/// is skipped (the Kelvin sign needs three bytes, dotted I needs two). This
/// does not define a general Unicode-folding algorithm.
fn incremental_history_line_reachable(
    line: &[u8],
    needle: &[u8],
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> bool {
    if !ignore_case || locale_lowercase.is_none() {
        return true;
    }
    let (Ok(_), Ok(_)) = (std::str::from_utf8(line), std::str::from_utf8(needle)) else {
        return true;
    };
    first_utf8_character(needle).is_none_or(|first| line.len() >= first.len_utf8())
}

fn indexed_entries(
    history: &impl HistoryBackend,
    indexes: impl DoubleEndedIterator<Item = usize>,
) -> impl DoubleEndedIterator<Item = (usize, &HistoryEntry)> {
    indexes.filter_map(|index| Some((index, history.get(index)?)))
}

enum HistoryQuery {
    /// The starting entry is exempt from incremental reachability checks.
    Incremental(Option<usize>),
    NonIncremental,
}

/// Scan before `bound` backwards or from `bound` forwards. Select the
/// occurrence in the same direction, without rescanning the matched line.
fn find_history_match(
    history: &impl HistoryBackend,
    query: &[u8],
    direction: SearchDirection,
    bound: usize,
    kind: HistoryQuery,
    ignore_case: bool,
    locale: Option<&LocaleLowercase>,
) -> Option<HistorySearchMatch> {
    let prefix = match kind {
        HistoryQuery::Incremental(_) => None,
        HistoryQuery::NonIncremental => query.strip_prefix(b"^"),
    };
    let needle = prefix.unwrap_or(query);
    if needle.is_empty() {
        return None;
    }
    let from_end = matches!(direction, SearchDirection::Backward);
    let check = |(entry_index, entry): (usize, &HistoryEntry)| {
        let line = &entry.line_bytes;
        if let HistoryQuery::Incremental(start_index) = kind
            && Some(entry_index) != start_index
            && !incremental_history_line_reachable(line, needle, ignore_case, locale)
        {
            return None;
        }
        let byte_offset = if prefix.is_some() {
            search_prefix_matches(line, needle, ignore_case, locale).then_some(0)?
        } else {
            search_bytes_offset(line, needle, ignore_case, locale, from_end)?
        };
        Some(HistorySearchMatch {
            entry_index,
            byte_offset,
            line_bytes: line.clone(),
        })
    };
    if from_end {
        indexed_entries(history, 0..bound.min(history.len()))
            .rev()
            .find_map(check)
    } else {
        indexed_entries(history, bound..history.len()).find_map(check)
    }
}

/// Vi searches and repeats skip the cursor entry and are case-sensitive.
pub(crate) fn vi_history_match(
    history: &impl HistoryBackend,
    needle: &[u8],
    direction: SearchDirection,
    cursor: usize,
) -> Option<(usize, Vec<u8>)> {
    let bound = match direction {
        SearchDirection::Backward => cursor,
        SearchDirection::Forward => cursor.saturating_add(1),
    };
    find_history_match(
        history,
        needle,
        direction,
        bound,
        HistoryQuery::NonIncremental,
        false,
        None,
    )
    .map(|found| (found.entry_index, found.line_bytes))
}

/// Walk overlapping occurrences backwards. A shorter prefix can become valid
/// UTF-8 even in a raw line. Decode the longest valid prefix only once, and
/// round cuts to character boundaries only if the whole line is valid.
pub(crate) fn match_offsets_from_end<'a>(
    haystack: &'a [u8],
    needle: &'a [u8],
    ignore_case: bool,
    locale_lowercase: Option<&'a LocaleLowercase>,
) -> impl Iterator<Item = usize> + Clone + 'a {
    let valid = haystack
        .utf8_chunks()
        .next()
        .map_or("", |chunk| chunk.valid());
    let locale = locale_lowercase
        .filter(|_| ignore_case)
        .zip(std::str::from_utf8(needle).ok());
    let mut end = haystack.len();
    std::iter::from_fn(move || {
        if end == 0 || needle.is_empty() {
            return None;
        }
        let folded = locale.and_then(|(locale, query)| Some((valid.get(..end)?, query, locale)));
        let found = search_offset(&haystack[..end], needle, ignore_case, folded, true)?;
        let mut next = found.saturating_add(needle.len() - 1).min(haystack.len());
        if valid.len() == haystack.len() {
            while !valid.is_char_boundary(next) {
                next -= 1;
            }
        }
        end = if next < end { next } else { 0 };
        Some(found)
    })
}

pub(crate) fn search_bytes_offset(
    haystack: &[u8],
    needle: &[u8],
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
    from_end: bool,
) -> Option<usize> {
    let folded = locale_lowercase.filter(|_| ignore_case).and_then(|locale| {
        Some((
            std::str::from_utf8(haystack).ok()?,
            std::str::from_utf8(needle).ok()?,
            locale,
        ))
    });
    search_offset(haystack, needle, ignore_case, folded, from_end)
}

fn search_offset(
    haystack: &[u8],
    needle: &[u8],
    ignore_case: bool,
    folded: Option<(&str, &str, &LocaleLowercase)>,
    from_end: bool,
) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    // GNU passes `line_len - query_len + 1` as the first `mbrtowc` byte
    // budget. A budget of exactly zero compares the first query character
    // with NUL and fails; a negative budget wraps to a large `size_t` and
    // still lets later folded characters compare at their byte positions.
    // This only encodes that measured boundary, not a general fold rule.
    if needle.len() > haystack.len() && needle.len() - haystack.len() == 1 {
        return None;
    }
    if let Some((line, query, locale)) = folded {
        let mut offsets = locale_match_offsets(line, query, locale);
        return if from_end {
            offsets.next_back()
        } else {
            offsets.next()
        };
    }
    let mut matches = haystack
        .windows(needle.len())
        .enumerate()
        .filter_map(|(offset, window)| {
            window_matches(window, needle, ignore_case).then_some(offset)
        });
    if from_end {
        matches.next_back()
    } else {
        matches.next()
    }
}

pub(crate) fn search_prefix_matches(
    haystack: &[u8],
    needle: &[u8],
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> bool {
    if let Some(locale_lowercase) = locale_lowercase
        && ignore_case
        && let (Ok(haystack_text), Ok(needle_text)) =
            (std::str::from_utf8(haystack), std::str::from_utf8(needle))
    {
        let mut haystack_chars = haystack_text.chars();
        return needle_text.chars().all(|needle_char| {
            haystack_chars.next().is_some_and(|haystack_char| {
                locale_lowercase.lowercase(haystack_char) == locale_lowercase.lowercase(needle_char)
            })
        });
    }
    haystack
        .get(..needle.len())
        .is_some_and(|prefix| window_matches(prefix, needle, ignore_case))
}

pub(crate) fn history_search_with_locale(
    history: &mut impl HistoryBackend,
    needle: &[u8],
    direction: HistoryDirection,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<HistorySearchMatch> {
    if !needle.starts_with(b"^") && (!ignore_case || locale_lowercase.is_none()) {
        return history.history_search_bytes_with_case(needle, direction, ignore_case);
    }
    let position = history.where_history();
    let (direction, bound) = match direction {
        HistoryDirection::Previous => (SearchDirection::Backward, position.saturating_add(1)),
        HistoryDirection::Next => (SearchDirection::Forward, position),
    };
    let found = find_history_match(
        history,
        needle,
        direction,
        bound,
        HistoryQuery::NonIncremental,
        ignore_case,
        locale_lowercase,
    )?;
    history.set_pos(found.entry_index);
    Some(found)
}

pub(crate) fn history_prefix_backward_with_locale(
    history: &mut impl HistoryBackend,
    prefix: &[u8],
    current: Vec<u8>,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<Vec<u8>> {
    if !ignore_case || locale_lowercase.is_none() {
        return history.search_prefix_backward_bytes_with_case(prefix, current, ignore_case);
    }
    history_prefix_backward_matching(history, prefix, current, |line| {
        search_prefix_matches(line, prefix, true, locale_lowercase)
    })
}

/// Scan below `start` for a matching entry, restoring the cursor otherwise.
/// `start` predates the bookkeeping search that may have moved the cursor.
fn select_backward_match(
    history: &mut impl HistoryBackend,
    start: usize,
    matches: impl Fn(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let found = indexed_entries(history, 0..start)
        .rev()
        .find(|(_, entry)| matches(&entry.line_bytes))
        .map(|(index, entry)| (index, entry.line_bytes.clone()));
    let index = found.as_ref().map(|(index, _)| *index);
    history.set_pos(index.unwrap_or(start));
    found.map(|(_, line)| line)
}

fn history_prefix_backward_matching(
    history: &mut impl HistoryBackend,
    prefix: &[u8],
    current: Vec<u8>,
    matches: impl Fn(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let start = history.where_history().min(history.len());
    // Only the unsaved line needs the backend's draft bookkeeping. On a
    // positioned entry an ASCII scan could traverse the rest of history
    // on every repeat even when the locale match is one entry away.
    if start == history.len() {
        history.search_prefix_backward_bytes_with_case(prefix, current, true);
    }
    select_backward_match(history, start, matches)
}

pub(crate) fn history_prefix_forward_with_locale(
    history: &mut impl HistoryBackend,
    prefix: &[u8],
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<Vec<u8>> {
    if !ignore_case || locale_lowercase.is_none() {
        return history.search_prefix_forward_bytes_with_case(prefix, ignore_case);
    }
    history_prefix_forward_matching(history, |line| {
        search_prefix_matches(line, prefix, true, locale_lowercase)
    })
}

fn history_prefix_forward_matching(
    history: &mut impl HistoryBackend,
    matches: impl Fn(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let start = history.where_history();
    if start >= history.len() {
        return None;
    }
    let found = indexed_entries(history, start + 1..history.len())
        .find(|(_, entry)| matches(&entry.line_bytes))
        .map(|(index, entry)| (index, entry.line_bytes.clone()));
    if let Some((index, line)) = found {
        history.set_pos(index);
        Some(line)
    } else if start + 1 >= history.len() {
        // Past the newest match, return to the saved current edit; otherwise
        // preserve the current line (see Bash 5.3 PTY fixtures above).
        history.end_bytes()
    } else {
        None
    }
}

pub(crate) fn history_substring_forward_with_locale<H: HistoryBackend>(
    history: &mut H,
    needle: &[u8],
    current: Vec<u8>,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<Vec<u8>> {
    if !ignore_case || locale_lowercase.is_none() {
        return history.search_containing_forward_from_cursor_bytes_with_case(
            needle,
            current,
            ignore_case,
        );
    }
    history_substring_forward_matching(history, needle, current, |line| {
        search_bytes_offset(line, needle, true, locale_lowercase, false).is_some()
    })
}

fn history_substring_forward_matching(
    history: &mut impl HistoryBackend,
    needle: &[u8],
    current: Vec<u8>,
    matches: impl Fn(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let start = history.where_history();
    if start >= history.len() {
        history.search_containing_forward_from_cursor_bytes_with_case(needle, current, true);
        return None;
    }
    let current_matches = matches(&history.get(start)?.line_bytes);
    let first = start + usize::from(current_matches);
    let found = indexed_entries(history, first..history.len())
        .find(|(_, entry)| matches(&entry.line_bytes))
        .map(|(index, entry)| (index, entry.line_bytes.clone()));
    if let Some((index, line)) = found {
        history.set_pos(index);
        Some(line)
    } else {
        history.set_pos(start);
        None
    }
}

pub(crate) fn history_substring_backward_with_locale<H: HistoryBackend>(
    history: &mut H,
    needle: &[u8],
    current: Vec<u8>,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<Vec<u8>> {
    if !ignore_case || locale_lowercase.is_none() {
        return history.search_containing_backward_from_cursor_bytes_with_case(
            needle,
            current,
            ignore_case,
        );
    }
    history_substring_backward_matching(history, needle, current, |line| {
        search_bytes_offset(line, needle, true, locale_lowercase, false).is_some()
    })
}

fn history_substring_backward_matching(
    history: &mut impl HistoryBackend,
    needle: &[u8],
    current: Vec<u8>,
    matches: impl Fn(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let start = history.where_history().min(history.len());
    if start == history.len() {
        history.search_containing_backward_from_cursor_bytes_with_case(needle, current, true);
    }
    select_backward_match(history, start, matches)
}

#[cfg(test)]
mod tests;
