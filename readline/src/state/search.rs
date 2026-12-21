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
    pub(crate) last_incremental_search: Option<Vec<u8>>,
    pub(crate) last_incremental_search_direction: Option<SearchDirection>,
    pub(crate) last_non_incremental_search: Option<Vec<u8>>,
    pub(crate) last_non_incremental_search_direction: Option<SearchDirection>,
    pub(crate) last_non_incremental_search_match_index: Option<usize>,
    pub(crate) quoted_pending: bool,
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
    pub(crate) origin: SearchOrigin,
    pub(crate) selection: SearchSelection,
    pub(crate) scan: SearchScan,
    pub(crate) feedback: SearchFeedback,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SearchOrigin {
    pub(crate) line: Vec<u8>,
    pub(crate) point: usize,
    pub(crate) history_pos: usize,
    pub(crate) history_entry_index: Option<usize>,
    pub(crate) undo: UndoState,
    /// The search began on a recalled entry whose edit was committed to
    /// history; its first match still uses the displayed line and search point.
    pub(crate) edited_entry_at_start: bool,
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
    pub(crate) original_line: Vec<u8>,
    pub(crate) original_history_pos: usize,
    pub(crate) original_history_entry_index: Option<usize>,
    pub(crate) original_undo: UndoState,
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
            .map(|(line, offset)| (None, line, Some(offset)))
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
            search.origin.point,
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
        && search.origin.edited_entry_at_start
        && !repeat
        && from_end
        && !search.query.is_empty()
        && search.origin.history_pos < history.len();
    if edited_start
        && let Some(offset) = line_match_offset(
            &search.origin.line,
            &search.query,
            search.origin.point,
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
    let found: Option<SearchMatch> = match current {
        Some(current) => Some(current),
        None => match (search.direction, repeat, search.selection.history_index()) {
            (SearchDirection::Backward, _, _)
                if on_draft || (repeat && search.selection.is_draft()) =>
            {
                // No earlier in-line occurrence remains; a bounded `None`
                // steps from the newest history entry without leaving the
                // history range.
                search_history_backward(history, &search.query, None, ignore_case, locale_lowercase)
                    .map(history_match)
            }
            (SearchDirection::Backward, true, Some(idx)) => search_history_backward(
                history,
                &search.query,
                Some(idx),
                ignore_case,
                locale_lowercase,
            )
            .map(history_match),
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
            (SearchDirection::Forward, true, Some(idx)) => search_history_forward(
                history,
                &search.query,
                Some(idx),
                ignore_case,
                locale_lowercase,
            )
            .map(history_match)
            .or_else(saved_draft),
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
                    && search_bytes_offset(
                        stale,
                        &search.query,
                        ignore_case,
                        locale_lowercase,
                        false,
                    ) == Some(0)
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
                    // offsets, so the bound may drop to zero. `None`, not
                    // `Some(0)`, is the full-range case in the search helper.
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
                        (search.origin.history_pos < history_len)
                            .then_some(search.origin.history_pos)
                    })
                    .filter(|idx| *idx < history_len);
                search_history_backward_with_start(
                    history,
                    &search.query,
                    Some(end),
                    ignore_case,
                    locale_lowercase,
                    start_exempt,
                )
                .map(history_match)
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
                    let point = search.origin.point.min(search.origin.line.len());
                    if search.origin.line.get(point..).is_some_and(|line| {
                        search_bytes_offset(
                            line,
                            &search.query,
                            ignore_case,
                            locale_lowercase,
                            false,
                        )
                        .is_none()
                    }) {
                        first = start.saturating_add(1);
                    }
                }
                // GNU skips a short line only when moving to another entry:
                // the starting/cursor entry stays reachable in both the
                // point-skipped and fallback scans.
                let scan = |from: usize| {
                    search_history_forward_from_with_start(
                        history,
                        &search.query,
                        from,
                        ignore_case,
                        locale_lowercase,
                        Some(start),
                    )
                    .map(history_match)
                };
                let found = scan(first).or_else(saved_draft);
                if found.is_none() && first != start {
                    scan(start)
                } else {
                    found
                }
            }
        },
    };
    if let Some((idx, line, in_line)) = found {
        let offset = in_line.unwrap_or_else(|| {
            search_bytes_offset(
                &line,
                &search.query,
                ignore_case,
                locale_lowercase,
                from_end,
            )
            .unwrap_or(0)
        });
        // A repeat that stays inside a draft keeps a virtual location rather
        // than assigning an out-of-range history index.
        search.selection.set_match(idx, line, offset);
        search.scan.failed_line = None;
        // Leaving the starting entry ends the edited-entry rule: later query
        // edits and failed extensions use the ordinary match rules.
        search.origin.edited_entry_at_start = false;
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

/// A matched line: its history index (None for the draft), the line, and the
/// in-line offset when the match was found inside it rather than by scanning.
type SearchMatch = (Option<usize>, Vec<u8>, Option<usize>);

/// Wrap a history entry match as a selected line with no in-line offset yet.
fn history_match((index, line): (usize, Vec<u8>)) -> SearchMatch {
    (Some(index), line, None)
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
) -> Option<SearchMatch> {
    if on_draft && search.scan.failed_line.is_some() {
        return None;
    }
    let offset = if repeat && had_match {
        repeated_match_offset(search, ignore_case, locale_lowercase)?
    } else if matches!(search.direction, SearchDirection::Backward) && on_draft {
        unsaved_initial_match_offset(
            search.selection.displayed_line.as_deref()?,
            &search.query,
            search.selection.last_offset?,
            ignore_case,
            locale_lowercase,
        )?
    } else {
        return None;
    };
    Some((
        search.selection.history_index(),
        search.selection.displayed_line.clone()?,
        Some(offset),
    ))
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
        .into_iter()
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

/// Drop a byte index to a UTF-8 character boundary, so a prefix never ends
/// inside the last matched character.
fn char_boundary_before(line: &[u8], index: usize) -> usize {
    let Ok(text) = std::str::from_utf8(line) else {
        return index.min(line.len());
    };
    let mut boundary = index.min(line.len());
    while boundary > 0 && !text.is_char_boundary(boundary) {
        boundary -= 1;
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

/// Find the first entry in `entries` whose line matches `needle`, returning
/// its index and line. An empty query matches nothing, and the entry the
/// search starts on is exempt from the reachability skip.
fn find_history_match<'a>(
    mut entries: impl Iterator<Item = (usize, &'a HistoryEntry)>,
    needle: &[u8],
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
    start_index: Option<usize>,
) -> Option<(usize, Vec<u8>)> {
    if needle.is_empty() {
        return None;
    }
    entries
        .find(|(index, entry)| {
            let line = &entry.line_bytes;
            (Some(*index) == start_index
                || incremental_history_line_reachable(line, needle, ignore_case, locale_lowercase))
                && search_bytes_offset(line, needle, ignore_case, locale_lowercase, false).is_some()
        })
        .map(|(index, entry)| (index, entry.line_bytes.clone()))
}

pub(crate) fn search_history_backward(
    history: &impl HistoryBackend,
    needle: &[u8],
    before: Option<usize>,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<(usize, Vec<u8>)> {
    search_history_backward_with_start(history, needle, before, ignore_case, locale_lowercase, None)
}

pub(crate) fn search_history_backward_with_start(
    history: &impl HistoryBackend,
    needle: &[u8],
    before: Option<usize>,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
    start_index: Option<usize>,
) -> Option<(usize, Vec<u8>)> {
    let end = before.unwrap_or(history.len()).min(history.len());
    find_history_match(
        indexed_entries(history, 0..end).rev(),
        needle,
        ignore_case,
        locale_lowercase,
        start_index,
    )
}

pub(crate) fn search_history_forward(
    history: &impl HistoryBackend,
    needle: &[u8],
    after: Option<usize>,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<(usize, Vec<u8>)> {
    let start = after
        .map(|idx| idx.saturating_add(1))
        .unwrap_or(0)
        .min(history.len());
    search_history_forward_from(history, needle, start, ignore_case, locale_lowercase)
}

pub(crate) fn search_history_forward_from(
    history: &impl HistoryBackend,
    needle: &[u8],
    start: usize,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<(usize, Vec<u8>)> {
    search_history_forward_from_with_start(
        history,
        needle,
        start,
        ignore_case,
        locale_lowercase,
        None,
    )
}

pub(crate) fn search_history_forward_from_with_start(
    history: &impl HistoryBackend,
    needle: &[u8],
    start: usize,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
    start_index: Option<usize>,
) -> Option<(usize, Vec<u8>)> {
    let start = start.min(history.len());
    find_history_match(
        indexed_entries(history, start..history.len()),
        needle,
        ignore_case,
        locale_lowercase,
        start_index,
    )
}

/// Match starts in `haystack`, last occurrence first. Each step searches a
/// shorter prefix through the shared case/locale-aware matcher; the prefix
/// ends on the character boundary at or before the current match's last byte,
/// which keeps overlapping occurrences without cutting a multibyte character.
pub(crate) fn match_offsets_from_end(
    haystack: &[u8],
    needle: &[u8],
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Vec<usize> {
    let mut offsets = Vec::new();
    if needle.is_empty() {
        return offsets;
    }
    let mut end = haystack.len();
    while let Some(found) = search_bytes_offset(
        &haystack[..end],
        needle,
        ignore_case,
        locale_lowercase,
        true,
    ) {
        offsets.push(found);
        let next = char_boundary_before(
            haystack,
            found.saturating_add(needle.len().saturating_sub(1)),
        );
        if next >= end {
            break;
        }
        end = next;
    }
    offsets
}

/// Zero for the last occurrence, one for the one before it, and so on.
pub(crate) fn match_rank_from_end(
    haystack: &[u8],
    needle: &[u8],
    offset: usize,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<usize> {
    match_offsets_from_end(haystack, needle, ignore_case, locale_lowercase)
        .iter()
        .position(|&candidate| candidate == offset)
}

pub(crate) fn match_offset_at_rank_from_end(
    haystack: &[u8],
    needle: &[u8],
    rank: usize,
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<usize> {
    match_offsets_from_end(haystack, needle, ignore_case, locale_lowercase)
        .into_iter()
        .nth(rank)
}

pub(crate) fn search_bytes_offset(
    haystack: &[u8],
    needle: &[u8],
    ignore_case: bool,
    locale_lowercase: Option<&LocaleLowercase>,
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
    if let Some(locale_lowercase) = locale_lowercase
        && ignore_case
        && let (Ok(haystack_text), Ok(needle_text)) =
            (std::str::from_utf8(haystack), std::str::from_utf8(needle))
    {
        let mut offsets = locale_match_offsets(haystack_text, needle_text, locale_lowercase);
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
    if !ignore_case || locale_lowercase.is_none() {
        return history.history_search_bytes_with_case(needle, direction, ignore_case);
    }
    if needle.is_empty() || history.is_empty() {
        return None;
    }
    let position = history.where_history().min(history.len());
    let found = match direction {
        HistoryDirection::Previous => {
            let end = position.min(history.len().saturating_sub(1));
            indexed_entries(history, 0..=end)
                .rev()
                .find_map(|(index, entry)| {
                    search_bytes_offset(&entry.line_bytes, needle, true, locale_lowercase, true)
                        .map(|offset| (index, offset, entry.line_bytes.clone()))
                })
        }
        HistoryDirection::Next => {
            indexed_entries(history, position..history.len()).find_map(|(index, entry)| {
                search_bytes_offset(&entry.line_bytes, needle, true, locale_lowercase, false)
                    .map(|byte_offset| (index, byte_offset, entry.line_bytes.clone()))
            })
        }
    }?;
    history.set_pos(found.0);
    Some(HistorySearchMatch {
        entry_index: found.0,
        byte_offset: found.1,
        line_bytes: found.2,
    })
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
    // Preserve the public API's saved-current-edit side effect, but do not
    // trust its ASCII match: the locale matcher is authoritative per entry.
    history.search_prefix_backward_bytes_with_case(prefix, current, true);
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

pub(crate) fn history_substring_forward_with_locale(
    history: &mut impl HistoryBackend,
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
    // Keep current-edit bookkeeping while rejecting ASCII-only matches below.
    history.search_containing_forward_from_cursor_bytes_with_case(needle, current, true);
    if start >= history.len() {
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

pub(crate) fn history_substring_backward_with_locale(
    history: &mut impl HistoryBackend,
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
    // Keep current-edit bookkeeping while rejecting ASCII-only matches below.
    history.search_containing_backward_from_cursor_bytes_with_case(needle, current, true);
    select_backward_match(history, start, matches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use history::History;

    fn utf8_locale() -> Option<LocaleLowercase> {
        LocaleLowercase::new("C.UTF-8")
    }

    fn repeated_state(line: &str, query: &str, offset: usize) -> ReverseSearchState {
        ReverseSearchState {
            query: query.as_bytes().to_vec(),
            direction: SearchDirection::Backward,
            selection: SearchSelection {
                location: Some(SearchLocation::History(0)),
                displayed_line: Some(line.as_bytes().to_vec()),
                last_offset: Some(offset),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn initial_forward_state(line: &str, query: &str, point: usize) -> ReverseSearchState {
        ReverseSearchState {
            query: query.as_bytes().to_vec(),
            direction: SearchDirection::Forward,
            origin: SearchOrigin {
                line: line.as_bytes().to_vec(),
                point,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn initial_backward_search_matches_unsaved_line_before_history() {
        let mut history = History::new();
        history.push("abcabc");
        history.push("mid");
        history.push("xabc");
        let mut unsaved = ReverseSearchState {
            query: b"abc".to_vec(),
            origin: SearchOrigin {
                line: b"abcabc".to_vec(),
                history_pos: history.entries().len(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(update_reverse_search_match(
            &mut unsaved,
            &history,
            false,
            false,
            None
        ));
        assert_eq!(unsaved.selection.history_index(), None);
        assert_eq!(
            unsaved.selection.displayed_line.as_deref(),
            Some(&b"abcabc"[..])
        );
        assert!(unsaved.selection.is_draft());
        assert!(update_reverse_search_match(
            &mut unsaved,
            &history,
            true,
            false,
            None
        ));
        assert_eq!(unsaved.selection.history_index(), Some(2));
        assert_eq!(
            unsaved.selection.displayed_line.as_deref(),
            Some(&b"xabc"[..])
        );
        assert!(!unsaved.selection.is_draft());

        // An entry-owned line keeps the recalled history ordering.
        let mut recalled = ReverseSearchState {
            origin: SearchOrigin {
                history_entry_index: Some(2),
                ..unsaved.origin.clone()
            },
            ..unsaved
        };
        recalled.selection.location = None;
        recalled.selection.displayed_line = None;
        recalled.selection.last_offset = None;
        assert!(update_reverse_search_match(
            &mut recalled,
            &history,
            false,
            false,
            None
        ));
        assert_eq!(recalled.selection.history_index(), Some(2));
    }

    #[test]
    fn initial_forward_search_skips_the_point_entry_without_a_later_occurrence() {
        let mut history = History::new();
        history.push("abcabc");
        history.push("mid");
        history.push("xxxabc");
        for (point, expected_index, expected_line) in [
            (3, Some(0), "abcabc"),
            (4, Some(2), "xxxabc"),
            (6, Some(2), "xxxabc"),
        ] {
            let mut search = initial_forward_state("abcabc", "abc", point);
            assert!(
                update_reverse_search_match(&mut search, &history, false, false, None),
                "point {point}"
            );
            assert_eq!(
                search.selection.history_index(),
                expected_index,
                "point {point}"
            );
            assert_eq!(
                search.selection.displayed_line.as_deref(),
                Some(expected_line.as_bytes()),
                "point {point}"
            );
        }

        // With no newer match the cursor entry is still searched from its
        // start, as GNU does when the point has no occurrence ahead of it.
        let mut shorter = History::new();
        shorter.push("abcabc");
        shorter.push("mid");
        let mut search = initial_forward_state("abcabc", "abc", 6);
        assert!(update_reverse_search_match(
            &mut search,
            &shorter,
            false,
            false,
            None
        ));
        assert_eq!(search.selection.history_index(), Some(0));
        assert_eq!(
            search.selection.displayed_line.as_deref(),
            Some("abcabc".as_bytes())
        );
    }

    #[test]
    fn forward_search_exempts_only_the_cursor_entry_from_the_short_line_skip() {
        let Some(locale) = utf8_locale() else {
            return;
        };
        let mut history = History::new();
        history.push("abc");
        history.push("k");
        // The Kelvin sign folds to k under the locale, but "k" is shorter
        // than its first character, so GNU skips that moved-to entry. The
        // exemption belongs to the cursor entry, not to the scan start.
        let mut search = initial_forward_state("abc", "\u{212a}", 0);
        assert!(!update_reverse_search_match(
            &mut search,
            &history,
            false,
            true,
            Some(&locale)
        ));
        assert_eq!(search.selection.history_index(), None);
    }

    #[test]
    fn repeated_match_offset_finds_overlaps_without_rescanning_prefixes() {
        let line = format!("{}Q", "x".repeat(8_000));
        let state = repeated_state(&line, "Q", 8_000);
        assert_eq!(repeated_match_offset(&state, false, None), None);

        for (line, query, offset, expected) in [
            ("aaaa", "aa", 2, Some(1)),
            ("aaaa", "aa", 1, Some(0)),
            ("aXaXa", "aXa", 2, Some(0)),
        ] {
            let state = repeated_state(line, query, offset);
            assert_eq!(repeated_match_offset(&state, false, None), expected);
        }

        if !cfg!(target_os = "windows") {
            let locale = utf8_locale().expect("C.UTF-8 locale");
            for (line, query, offset, expected) in
                [("iii", "İİ", 1, Some(0)), ("iiii", "İİ", 2, Some(1))]
            {
                let state = repeated_state(line, query, offset);
                assert_eq!(repeated_match_offset(&state, true, Some(&locale)), expected);
            }
        }
    }

    // Synthetic valid-UTF-8 matchers deliberately distinguish I from i.
    // These exercise locale rejection independently of installed locales; they
    // are not evidence about a Turkish runtime or oracle.
    fn identity_prefix(line: &[u8]) -> bool {
        std::str::from_utf8(line).unwrap().starts_with('i')
    }

    fn identity_substring(line: &[u8]) -> bool {
        std::str::from_utf8(line).unwrap().contains('i')
    }

    #[test]
    fn locale_prefix_rejection_restores_cursor_and_preserves_current_edit() {
        for start in [1, 2] {
            let mut history = History::new();
            history.push("I older");
            history.push("I newer");
            history.set_pos(start);
            assert_eq!(
                history_prefix_backward_matching(
                    &mut history,
                    b"i",
                    b"saved edit".to_vec(),
                    identity_prefix,
                ),
                None
            );
            assert_eq!(history.where_history(), start);
            if start == 2 {
                // The failed backward search must still save the current edit.
                // A failed forward prefix search preserves the current line
                // (Bash 5.3 PTY: forward past the newest match stays instead
                // of returning to the saved edit).
                history.set_pos(0);
                assert_eq!(
                    history_prefix_forward_matching(&mut history, identity_prefix),
                    None
                );
                assert_eq!(history.where_history(), 0);
                history.set_pos(2);
                assert_eq!(
                    history_prefix_forward_matching(&mut history, identity_prefix),
                    None
                );
            }
        }
    }

    #[test]
    fn locale_substring_rejection_restores_cursor_and_preserves_current_edit() {
        for start in [1, 2] {
            let mut history = History::new();
            history.push("x I older");
            history.push("x I newer");
            history.set_pos(start);
            assert_eq!(
                history_substring_backward_matching(
                    &mut history,
                    b"i",
                    b"saved edit".to_vec(),
                    identity_substring,
                ),
                None
            );
            assert_eq!(history.where_history(), start);
            if start == 2 {
                history.set_pos(0);
                assert_eq!(history.end_bytes(), Some(b"saved edit".to_vec()));
            }
        }

        let mut history = History::new();
        history.push("x I older");
        history.push("x I newer");
        history.reset_cursor();
        assert_eq!(
            history_substring_forward_matching(
                &mut history,
                b"i",
                b"saved edit".to_vec(),
                identity_substring,
            ),
            None
        );
        assert_eq!(history.where_history(), 2);
        history.set_pos(0);
        assert_eq!(
            history_substring_forward_matching(
                &mut history,
                b"i",
                b"ignored edit".to_vec(),
                identity_substring,
            ),
            None
        );
        assert_eq!(history.where_history(), 0);
        assert_eq!(history.end_bytes(), Some(b"saved edit".to_vec()));
    }

    #[test]
    fn locale_matcher_skips_ascii_only_matches_in_both_directions() {
        let mut history = History::new();
        history.push("i older");
        history.push("I center");
        history.push("i newer");
        history.reset_cursor();
        assert_eq!(
            history_prefix_backward_matching(&mut history, b"i", Vec::new(), identity_prefix),
            Some(b"i newer".to_vec())
        );
        assert_eq!(history.where_history(), 2);
        assert_eq!(
            history_substring_backward_matching(&mut history, b"i", Vec::new(), identity_substring),
            Some(b"i older".to_vec())
        );
        assert_eq!(history.where_history(), 0);
        assert_eq!(
            history_prefix_forward_matching(&mut history, identity_prefix),
            Some(b"i newer".to_vec())
        );
        assert_eq!(history.where_history(), 2);
        history.set_pos(0);
        assert_eq!(
            history_substring_forward_matching(&mut history, b"i", Vec::new(), identity_substring),
            Some(b"i newer".to_vec())
        );
        assert_eq!(history.where_history(), 2);
    }

    #[test]
    fn locale_wrappers_keep_per_input_ascii_fallback() {
        let locale = utf8_locale();
        for locale in [None, locale.as_ref()] {
            for (line, query) in [
                (b"I\xff".as_slice(), b"i".as_slice()),
                (b"I\xff".as_slice(), b"i\xff".as_slice()),
                (b"I".as_slice(), b"i".as_slice()),
            ] {
                let mut history = History::new();
                history.push_bytes(line.to_vec());
                history.push("unrelated");
                history.push_bytes(line.to_vec());
                history.reset_cursor();
                assert_eq!(
                    history_prefix_backward_with_locale(
                        &mut history,
                        query,
                        Vec::new(),
                        true,
                        locale,
                    ),
                    Some(line.to_vec())
                );
                assert_eq!(history.where_history(), 2);
                assert_eq!(
                    history_substring_backward_with_locale(
                        &mut history,
                        query,
                        Vec::new(),
                        true,
                        locale,
                    ),
                    Some(line.to_vec())
                );
                assert_eq!(history.where_history(), 0);
                assert_eq!(
                    history_prefix_forward_with_locale(&mut history, query, true, locale),
                    Some(line.to_vec())
                );
                assert_eq!(history.where_history(), 2);
                history.set_pos(0);
                assert_eq!(
                    history_substring_forward_with_locale(
                        &mut history,
                        query,
                        Vec::new(),
                        true,
                        locale,
                    ),
                    Some(line.to_vec())
                );
                assert_eq!(history.where_history(), 2);
            }
        }
    }

    #[test]
    fn locale_matching_follows_the_measured_one_to_one_matrix() {
        let Some(locale) = utf8_locale() else {
            return;
        };
        // `Ä`/`ä` is the stable cross-platform pair; Windows NLS mappings
        // beyond it are not assumed to equal POSIX.
        assert_eq!(
            search_bytes_offset("Ä".as_bytes(), "ä".as_bytes(), true, Some(&locale), false),
            Some(0),
            "Ä/ä"
        );
        if cfg!(target_os = "windows") {
            return;
        }
        for (uppercase, lowercase) in [("Σ", "σ"), ("K", "k"), ("İ", "i"), ("ẞ", "ß")] {
            assert_eq!(
                search_bytes_offset(
                    uppercase.as_bytes(),
                    lowercase.as_bytes(),
                    true,
                    Some(&locale),
                    false,
                ),
                Some(0),
                "{uppercase}/{lowercase}"
            );
        }
        assert_eq!(
            search_bytes_offset("Σ".as_bytes(), "ς".as_bytes(), true, Some(&locale), false),
            None
        );
        assert_eq!(
            search_bytes_offset("ß".as_bytes(), b"ss", true, Some(&locale), false),
            None
        );
        assert_eq!(
            search_bytes_offset("ss".as_bytes(), "ß".as_bytes(), true, Some(&locale), false),
            None
        );
    }

    #[test]
    fn locale_search_returns_original_byte_offset_and_history_path_uses_it() {
        #[cfg(target_os = "windows")]
        let locale = utf8_locale().expect("Windows invariant UTF-8 locale");
        #[cfg(not(target_os = "windows"))]
        let Some(locale) = utf8_locale() else {
            return;
        };
        let line = "x ÄLPHA";
        assert_eq!(
            search_bytes_offset(
                line.as_bytes(),
                "älp".as_bytes(),
                true,
                Some(&locale),
                false
            ),
            Some(2)
        );

        let mut history = History::new();
        history.push(line);
        history.set_pos(1);
        let found = history_search_with_locale(
            &mut history,
            "älp".as_bytes(),
            HistoryDirection::Previous,
            true,
            Some(&locale),
        )
        .unwrap();
        assert_eq!(found.entry_index, 0);
        assert_eq!(found.byte_offset, 2);

        let mut prefix = History::new();
        prefix.push("ÄLPHA");
        prefix.reset_cursor();
        assert_eq!(
            history_prefix_backward_with_locale(
                &mut prefix,
                "älp".as_bytes(),
                Vec::new(),
                true,
                Some(&locale),
            ),
            Some("ÄLPHA".as_bytes().to_vec())
        );

        let mut forward = History::new();
        forward.push("ÄLPHA old");
        forward.push("ÄLPHA new");
        forward.set_pos(0);
        assert_eq!(
            history_prefix_forward_with_locale(&mut forward, "älp".as_bytes(), true, Some(&locale),),
            Some("ÄLPHA new".as_bytes().to_vec())
        );
        forward.set_pos(0);
        assert_eq!(
            history_substring_forward_with_locale(
                &mut forward,
                "älp".as_bytes(),
                Vec::new(),
                true,
                Some(&locale),
            ),
            Some("ÄLPHA new".as_bytes().to_vec())
        );
        forward.set_pos(2);
        assert_eq!(
            history_substring_backward_with_locale(
                &mut forward,
                "älp".as_bytes(),
                Vec::new(),
                true,
                Some(&locale),
            ),
            Some("ÄLPHA new".as_bytes().to_vec())
        );
    }

    #[test]
    fn missing_or_non_utf8_locale_and_invalid_input_fall_back_to_ascii_bytes() {
        assert_eq!(
            search_bytes_offset(b"ALPHA", b"alpha", true, None, false),
            Some(0)
        );
        assert_eq!(
            search_bytes_offset("Ä".as_bytes(), "ä".as_bytes(), true, None, false),
            None
        );
        if let Some(c_locale) = LocaleLowercase::new("C") {
            assert_eq!(
                search_bytes_offset("Ä".as_bytes(), "ä".as_bytes(), true, Some(&c_locale), false),
                None
            );
            assert_eq!(
                search_bytes_offset(b"ALPHA", b"alpha", true, Some(&c_locale), false),
                Some(0)
            );
        }
        if let Some(locale) = utf8_locale() {
            assert_eq!(
                search_bytes_offset(b"\xff ALPHA", b"\xff alpha", true, Some(&locale), false),
                Some(0)
            );
            let invalid_haystack = [0xff, b' ', 0xc3, 0x84];
            let invalid_needle = [0xff, b' ', 0xc3, 0xa4];
            assert_eq!(
                search_bytes_offset(
                    &invalid_haystack,
                    &invalid_needle,
                    true,
                    Some(&locale),
                    false
                ),
                None
            );
        }
    }

    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "windows"
    )))]
    #[test]
    fn fallback_unicode_default_matches_a_umlaut() {
        let locale = LocaleLowercase::unicode_default().expect("unicode default is available");
        assert_eq!(
            search_bytes_offset(
                "\u{00C4}".as_bytes(),
                "\u{00E4}".as_bytes(),
                true,
                Some(&locale),
                false
            ),
            Some(0)
        );
        assert_eq!(
            search_bytes_offset(
                "\u{00E4}".as_bytes(),
                "\u{00C4}".as_bytes(),
                true,
                Some(&locale),
                false
            ),
            Some(0)
        );
    }

    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "windows"
    )))]
    #[test]
    fn fallback_unicode_default_preserves_width_changing_pairs() {
        let locale = LocaleLowercase::unicode_default().expect("unicode default is available");
        // Kelvin sign (U+212A) must not match 'k': widths differ (3 vs 1).
        assert_eq!(
            search_bytes_offset("\u{212A}".as_bytes(), b"k", true, Some(&locale), false),
            None
        );
        assert_eq!(
            search_bytes_offset(b"k", "\u{212A}".as_bytes(), true, Some(&locale), false),
            None
        );
        // Capital sharp S (U+1E9E) must not match 'ß' (U+00DF): widths differ (3 vs 2).
        assert_eq!(
            search_bytes_offset(
                "\u{1E9E}".as_bytes(),
                "\u{00DF}".as_bytes(),
                true,
                Some(&locale),
                false
            ),
            None
        );
        assert_eq!(
            search_bytes_offset(
                "\u{00DF}".as_bytes(),
                "\u{1E9E}".as_bytes(),
                true,
                Some(&locale),
                false
            ),
            None
        );
    }

    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "windows"
    )))]
    #[test]
    fn fallback_unicode_default_preserves_expanding_dotted_capital_i() {
        let locale = LocaleLowercase::unicode_default().expect("unicode default is available");
        // \u{0130} expands on lowercase, so it must not match 'i'.
        assert_eq!(
            search_bytes_offset("\u{0130}".as_bytes(), b"i", true, Some(&locale), false),
            None
        );
        assert_eq!(
            search_bytes_offset(b"i", "\u{0130}".as_bytes(), true, Some(&locale), false),
            None
        );
    }

    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "windows"
    )))]
    #[test]
    fn fallback_unicode_default_keeps_invalid_bytes_on_byte_fallback() {
        let locale = LocaleLowercase::unicode_default().expect("unicode default is available");
        assert_eq!(
            search_bytes_offset(b"\xff ALPHA", b"\xff alpha", true, Some(&locale), false),
            Some(0)
        );
        let invalid_haystack = [0xff, b' ', 0xc3, 0x84];
        let invalid_needle = [0xff, b' ', 0xc3, 0xa4];
        assert_eq!(
            search_bytes_offset(
                &invalid_haystack,
                &invalid_needle,
                true,
                Some(&locale),
                false
            ),
            None
        );
    }

    #[test]
    fn match_offsets_from_end_keeps_overlapping_and_multibyte_occurrences() {
        let no_locale = None;
        assert_eq!(
            match_offsets_from_end(b"aaaa", b"aa", false, no_locale),
            vec![2, 1, 0]
        );
        assert_eq!(
            match_offsets_from_end("äää".as_bytes(), "ä".as_bytes(), false, no_locale),
            vec![4, 2, 0]
        );
        assert_eq!(
            match_offsets_from_end("äxäxäxZ".as_bytes(), "ä".as_bytes(), false, no_locale),
            vec![6, 3, 0]
        );
    }
}
