use super::{HistoryBackend, HistoryEntry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Characters that control history expansion parsing.
///
/// Matching is byte-oriented: only ASCII characters act as markers; non-ASCII
/// values are inert.
pub struct HistoryChars {
    /// Expansion.
    pub expansion: char,
    /// Quick substitution.
    pub quick_substitution: char,
    /// Comment.
    pub comment: Option<char>,
}

impl HistoryChars {
    /// Read expansion, quick-substitution and optional comment characters.
    ///
    /// Missing expansion and substitution characters default to `!` and `^`.
    /// Non-ASCII characters are retained but do not match input bytes.
    pub fn parse(value: &str) -> Self {
        let mut chars = value.chars();
        Self {
            expansion: chars.next().unwrap_or('!'),
            quick_substitution: chars.next().unwrap_or('^'),
            comment: chars.next(),
        }
    }
}

fn ascii_marker(marker: char) -> Option<u8> {
    if marker.is_ascii() {
        Some(marker as u8)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// HistoryExpansionPolicy.
pub struct HistoryExpansionPolicy {
    /// Word delimiters used by history word selection.
    ///
    /// Space, tab, and LF separate words without producing fields. Other
    /// word delimiters come from this set. A configured
    /// non-operator delimiter that starts a field groups all contiguous bytes
    /// from this set, including whitespace, operators, and redirections when
    /// they are present in the set. Operators and redirections encountered at
    /// field entry are still parsed as their own fields.
    pub word_delimiters: Vec<u8>,
    /// Additional event prefix terminators.
    ///
    /// Mirrors the GNU History `history_search_delimiter_chars` set: these
    /// bytes additionally terminate `!string` prefix scans (and the dash-led
    /// fallback token scan). Empty by default like GNU's NULL default, so the
    /// builtin terminators alone apply. Never consulted for `!?` needles,
    /// which scan to a newline or closing `?`. Not settable via inputrc: GNU
    /// rejects `history-search-delimiter-chars` as an unknown variable.
    pub search_delimiters: Vec<u8>,
    /// No expand chars.
    pub no_expand_chars: Vec<u8>,
    /// Quotes inhibit expansion.
    ///
    /// False by default for the measured direct GNU History behavior, which
    /// expands the pinned `echo '!!` input inside an open single quote. When
    /// enabled, single quotes inhibit event expansion; double quotes still
    /// expand. No inputrc variable exists.
    pub quotes_inhibit_expansion: bool,
    /// Quote state.
    pub quote_state: Option<u8>,
    /// Quick substitution.
    pub quick_substitution: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// HistoryEvent.
pub struct HistoryEvent {
    /// Line.
    pub line: Vec<u8>,
    /// Next index.
    pub next_index: usize,
    /// Matched word.
    pub matched_word: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Outcome of a successful History expansion.
pub enum HistoryExpansionStatus {
    /// No event or quick substitution was expanded (GNU status 0).
    Unchanged,
    /// At least one event or quick substitution was expanded (GNU status 1).
    Expanded,
    /// A print-only modifier requested output without replacing the input (GNU status 2).
    PrintOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Result of expanding one line of history.
pub struct HistoryExpansion {
    /// Expanded line bytes.
    pub line: Vec<u8>,
    /// Outcome of the expansion.
    pub status: HistoryExpansionStatus,
}

impl HistoryExpansion {
    /// Return an unchanged line.
    pub fn unchanged(line: &[u8]) -> Self {
        Self {
            line: line.to_vec(),
            status: HistoryExpansionStatus::Unchanged,
        }
    }

    /// Return a line that was expanded from history.
    pub fn expanded(line: Vec<u8>) -> Self {
        Self {
            line,
            status: HistoryExpansionStatus::Expanded,
        }
    }

    /// Return a print-only expansion.
    pub fn print_only(line: Vec<u8>) -> Self {
        Self {
            line,
            status: HistoryExpansionStatus::PrintOnly,
        }
    }
}

type HistorySubstitution = (Vec<u8>, Vec<u8>);

// `:q` and `:x` select a final mode; the last one applies after the chain.
#[derive(Clone, Copy)]
enum HistoryQuoteMode {
    Whole,
    EachWord,
}

// The `s` modifier's replacement scope: one occurrence, every occurrence,
// or one occurrence in each command word.
#[derive(Clone, Copy)]
enum HistorySubstitutionMode {
    First,
    All,
    EachWord,
}

#[derive(Default)]
struct HistoryModifierStatus {
    print_only: bool,
    quote_mode: Option<HistoryQuoteMode>,
    // GNU keeps two independent per-event substitution flags: `g`/`a` is
    // consumed by one global substitution, while `G` stays set for every
    // later substitution in the same event. When both are set, the global
    // one wins for that substitution and only it is cleared.
    global_substitution: bool,
    each_word_substitution: bool,
}

impl HistoryModifierStatus {
    fn reset_substitutions(&mut self) {
        self.global_substitution = false;
        self.each_word_substitution = false;
    }

    /// Apply the colon modifier chain at `next` to `event`, then the final
    /// quote mode, advancing `next` past everything consumed.
    fn finish_event(
        &mut self,
        mut event: Vec<u8>,
        next: &mut usize,
        line: &[u8],
        state: &mut HistoryExpansionState,
        policy: &HistoryExpansionPolicy,
    ) -> Result<Vec<u8>, HistoryExpansionError> {
        while line.get(*next) == Some(&b':') {
            *next += 1;
            let (modified, next_after_modifier) = apply_history_modifier(
                &event,
                line,
                *next,
                &mut state.last_substitution,
                state.last_search.as_deref(),
                policy,
                self,
            )?;
            event = modified;
            *next = next_after_modifier;
        }
        Ok(apply_history_quote_mode(event, self.quote_mode.take()))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
/// HistoryExpansionState.
///
/// Rust-owned per-session memory for history expansion, mirroring the GNU
/// History library file-static substitution memory (`subst_lhs`/`subst_rhs`
/// in `histexpand.c`) plus the most-recent substring search and its matched
/// word. A single state owns the remembered `&` and empty-old (`s//new/`)
/// substitution, the `!??` reuse needle, the `s//new/` empty-old search
/// fallback, and the `%` matched word across successive expansion calls;
/// embedders and `Editor` keep one state per expansion session and pass it to
/// the `*_with_state` APIs. Fresh `HistoryExpansionState::new()` means no
/// previous substitution or search, so `&` without a prior substitution and `!??`
/// without a prior search both fail closed. Like GNU, a parsed ordinary
/// (`:s`), global (`:gs`/`:as`), per-word (`:Gs`), or leading quick
/// substitution replaces the remembered pair before replacement is
/// attempted, so later `&` and empty-old reuse use that pair after a no-match
/// failure instead of retaining stale state.
pub struct HistoryExpansionState {
    last_substitution: Option<HistorySubstitution>,
    last_search: Option<Vec<u8>>,
    last_matched_word: Option<Vec<u8>>,
    // The short-form events (`!$`, `!*`, `!^`, `!%`) select their word in
    // the parser. This event-local marker tells the expansion loop not to
    // apply a second colonless designator to that same event.
    word_specifier_consumed: bool,
}

impl HistoryExpansionState {
    /// New.
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// HistoryExpansionError.
pub enum HistoryExpansionError {
    /// EventNotFound.
    EventNotFound(String),
    /// BadWordSpecifier.
    BadWordSpecifier(String),
    /// UnrecognizedHistoryModifier.
    UnrecognizedHistoryModifier(String),
    /// SubstitutionFailed.
    SubstitutionFailed,
}

impl HistoryExpansionError {
    /// Message.
    pub fn message(&self) -> String {
        match self {
            Self::EventNotFound(token) => format!("{token}: event not found"),
            Self::BadWordSpecifier(spec) => format!("{spec}: bad word specifier"),
            Self::UnrecognizedHistoryModifier(modifier) => {
                format!("{modifier}: unrecognized history modifier")
            }
            Self::SubstitutionFailed => "substitution failed".to_string(),
        }
    }
}

/// Expand history.
///
/// Single-call expansion with no remembered substitution or search: `&` and
/// empty-old reuse fail unless a substitution precedes them in the same
/// `line`, and `!??` fails without a prior search in the same `line`. Use
/// `expand_history_with_state` with a shared `HistoryExpansionState` to retain
/// substitution and search memory across calls.
pub fn expand_history(
    line: &[u8],
    history: &dyn HistoryBackend,
    histchars: HistoryChars,
    policy: &HistoryExpansionPolicy,
    inhibit: impl Fn(usize) -> bool,
) -> Result<Vec<u8>, HistoryExpansionError> {
    let mut state = HistoryExpansionState::new();
    expand_history_with_state(line, history, histchars, policy, &mut state, inhibit)
}

/// Expand history with session state.
pub fn expand_history_with_state(
    line: &[u8],
    history: &dyn HistoryBackend,
    histchars: HistoryChars,
    policy: &HistoryExpansionPolicy,
    state: &mut HistoryExpansionState,
    inhibit: impl Fn(usize) -> bool,
) -> Result<Vec<u8>, HistoryExpansionError> {
    expand_history_with_status_with_state(line, history, histchars, policy, state, inhibit)
        .map(|expanded| expanded.line)
}

/// Expand history with status.
///
/// Single-call expansion with no remembered substitution or search; see
/// [`expand_history_with_status_with_state`] for the session-state variant.
pub fn expand_history_with_status(
    line: &[u8],
    history: &dyn HistoryBackend,
    histchars: HistoryChars,
    policy: &HistoryExpansionPolicy,
    inhibit: impl Fn(usize) -> bool,
) -> Result<HistoryExpansion, HistoryExpansionError> {
    let mut state = HistoryExpansionState::new();
    expand_history_with_status_with_state(line, history, histchars, policy, &mut state, inhibit)
}

/// Expand history with status and session state.
pub fn expand_history_with_status_with_state(
    line: &[u8],
    history: &dyn HistoryBackend,
    histchars: HistoryChars,
    policy: &HistoryExpansionPolicy,
    state: &mut HistoryExpansionState,
    inhibit: impl Fn(usize) -> bool,
) -> Result<HistoryExpansion, HistoryExpansionError> {
    let expansion = ascii_marker(histchars.expansion);
    let quick = ascii_marker(histchars.quick_substitution);
    let comment = histchars.comment.and_then(ascii_marker);
    let mut out = Vec::with_capacity(line.len());
    let mut idx = 0;
    let mut quote = policy.quote_state;
    let mut at_word_start = true;
    let mut did_expand = false;
    let mut modifier_status = HistoryModifierStatus::default();
    // GNU Readline 8.3: a leading quick-substitution marker is not history
    // expansion while the embedder reports single-quote state.
    // GNU treats `^old^new^` as `!!:s^old^new^`, so any suffix after the
    // closing marker flows through the same modifier and expansion handling
    // as a regular event instead of being dropped.
    if policy.quick_substitution
        && policy.quote_state != Some(b'\'')
        && let Some(quick) = quick
        && line.first() == Some(&quick)
        && let Some((old, new, next_after_fields)) = parse_quick_substitution(line, quick)
        && let Some(last) = newest_entry(history)
    {
        // GNU records the parsed pair before attempting replacement, so a
        // no-match failure replaces stale memory for later `&`/empty-old.
        state.last_substitution = Some((old.clone(), new.clone()));
        let substituted = replace_once_checked(&last.line_bytes, &old, &new)
            .ok_or(HistoryExpansionError::SubstitutionFailed)?;
        did_expand = true;
        let mut next = next_after_fields;
        let event = modifier_status.finish_event(substituted, &mut next, line, state, policy)?;
        at_word_start = event
            .last()
            .is_none_or(|byte| byte.is_ascii_whitespace() || policy.word_delimiters.contains(byte));
        out.extend_from_slice(&event);
        idx = next;
    }
    while idx < line.len() {
        let byte = line[idx];
        if let Some(active) = quote {
            // Backslash escapes a double quote, but is literal inside single
            // quotes; preserve the active quote until its real delimiter.
            if byte == active && (active != b'"' || !is_escaped_history_expansion(line, idx)) {
                quote = None;
            }
        } else if (byte == b'\'' || byte == b'"') && !is_escaped_history_expansion(line, idx) {
            quote = Some(byte);
        }
        if comment == Some(byte) && at_word_start {
            out.extend_from_slice(&line[idx..]);
            break;
        }
        if Some(byte) != expansion
            || inhibit(idx)
            || is_escaped_history_expansion(line, idx)
            || line
                .get(idx + 1)
                .is_some_and(|next| policy.no_expand_chars.contains(next))
            || (policy.quotes_inhibit_expansion && quote == Some(b'\''))
        {
            out.push(byte);
            at_word_start = byte.is_ascii_whitespace() || policy.word_delimiters.contains(&byte);
            idx += 1;
            continue;
        }
        // GNU `!#` expands to the current output prefix and passes its
        // suffix through the same word-designator/modifier handling as
        // other events; without a suffix it re-emits the prefix unchanged.
        let (mut event, mut next, matched_word) = if line.get(idx + 1) == Some(&b'#') {
            state.word_specifier_consumed = false;
            (out.clone(), idx + 2, None)
        } else {
            let Some(parsed_event) =
                parse_history_event(line, idx + 1, history, histchars, policy, state, quote)?
            else {
                out.push(byte);
                idx += 1;
                continue;
            };
            (
                parsed_event.line,
                parsed_event.next_index,
                parsed_event.matched_word,
            )
        };
        let word_specifier_consumed = state.word_specifier_consumed;
        did_expand = true;
        modifier_status.quote_mode = None;
        modifier_status.reset_substitutions();
        // An empty colon designator leaves the colon for the modifier chain.
        let (start, end) = if line.get(next) == Some(&b':') {
            (next + 1, word_designator_end(line, next + 1))
        } else if !word_specifier_consumed {
            let end = match line.get(next) {
                Some(b'^' | b'$' | b'*' | b'%') => next + 1,
                Some(b'-') => read_number_end(line, next),
                _ => next,
            };
            (next, end)
        } else {
            (next, next)
        };
        if start < end {
            let spec = &line[start..end];
            event = if spec == b"%" {
                matched_word
                    .or_else(|| state.last_matched_word.clone())
                    .unwrap_or_default()
            } else {
                select_history_words(&event, spec, policy)?
            };
            next = end;
        }
        let event = modifier_status.finish_event(event, &mut next, line, state, policy)?;
        at_word_start = event
            .last()
            .is_none_or(|byte| byte.is_ascii_whitespace() || policy.word_delimiters.contains(byte));
        out.extend_from_slice(&event);
        idx = next;
    }
    let status = if modifier_status.print_only {
        HistoryExpansionStatus::PrintOnly
    } else if did_expand {
        HistoryExpansionStatus::Expanded
    } else {
        HistoryExpansionStatus::Unchanged
    };
    Ok(HistoryExpansion { line: out, status })
}

/// Parse leading quick-substitution fields with escape handling.
///
/// Scans the fields after a leading `quick` marker. A backslash followed by
/// `quick` emits the marker as field data; the replacement field also follows
/// ordinary substitution semantics, so unescaped `&` inserts the old field
/// and `\&` emits a literal ampersand. Returns the decoded `old`/`new` fields
/// and the index just past the scanned fields (including a closing marker when
/// present). Returns `None` when the old-field terminator is missing, leaving
/// the line to normal expansion handling.
fn parse_quick_substitution(line: &[u8], quick: u8) -> Option<(Vec<u8>, Vec<u8>, usize)> {
    debug_assert_eq!(line.first(), Some(&quick));
    let mut old = Vec::new();
    let mut idx = 1;
    let old_delimiter = loop {
        match line.get(idx).copied() {
            None => break None,
            Some(b'\\') if line.get(idx + 1) == Some(&quick) => {
                old.push(quick);
                idx += 2;
            }
            Some(byte) if byte == quick => break Some(idx),
            Some(byte) => {
                old.push(byte);
                idx += 1;
            }
        }
    }?;
    idx = old_delimiter + 1;
    let (new, next_idx) = read_history_substitution_part(line, idx, quick, Some(&old));
    Some((old, new, next_idx))
}

fn is_escaped_history_expansion(line: &[u8], idx: usize) -> bool {
    let mut backslashes = 0;
    let mut cursor = idx;
    while cursor > 0 && line[cursor - 1] == b'\\' {
        backslashes += 1;
        cursor -= 1;
    }
    backslashes % 2 == 1
}

/// Get history event.
pub fn get_history_event(
    line: &[u8],
    history: &dyn HistoryBackend,
    histchars: HistoryChars,
    policy: &HistoryExpansionPolicy,
) -> Result<Option<HistoryEvent>, HistoryExpansionError> {
    let start = usize::from(
        line.first()
            .is_some_and(|byte| Some(*byte) == ascii_marker(histchars.expansion)),
    );
    let mut scratch = HistoryExpansionState::new();
    parse_history_event(
        line,
        start,
        history,
        histchars,
        policy,
        &mut scratch,
        policy.quote_state,
    )
}

fn newest_entry(history: &dyn HistoryBackend) -> Option<&HistoryEntry> {
    history.get(history.len().checked_sub(1)?)
}

/// The newest entry whose line satisfies `matches`.
fn find_newest_entry(
    history: &dyn HistoryBackend,
    matches: impl Fn(&HistoryEntry) -> bool,
) -> Option<&HistoryEntry> {
    (0..history.len())
        .rev()
        .filter_map(|index| history.get(index))
        .find(|entry| matches(entry))
}

/// Advance `idx` while `stop` is false.
fn scan_until(input: &[u8], mut idx: usize, stop: impl Fn(u8) -> bool) -> usize {
    while input.get(idx).is_some_and(|byte| !stop(*byte)) {
        idx += 1;
    }
    idx
}

/// The event-not-found error for `designator`, as it follows the `!`.
fn event_not_found(designator: impl std::fmt::Display) -> HistoryExpansionError {
    HistoryExpansionError::EventNotFound(format!("!{designator}"))
}

/// An expanded event with no matched word, ending at `next_index`.
fn expanded_event(line: Vec<u8>, next_index: usize) -> HistoryEvent {
    HistoryEvent {
        line,
        next_index,
        matched_word: None,
    }
}

fn parse_history_event(
    line: &[u8],
    mut idx: usize,
    history: &dyn HistoryBackend,
    histchars: HistoryChars,
    policy: &HistoryExpansionPolicy,
    state: &mut HistoryExpansionState,
    active_quote: Option<u8>,
) -> Result<Option<HistoryEvent>, HistoryExpansionError> {
    state.word_specifier_consumed = false;
    let expansion = ascii_marker(histchars.expansion);
    let Some(first) = line.get(idx).copied() else {
        return Ok(None);
    };
    match first {
        // `!!` and `!:` both name the newest event; `!!` consumes its marker
        // while `!:` leaves the colon to the word designator or modifier.
        byte if Some(byte) == expansion || byte == b':' => {
            if Some(byte) == expansion {
                idx += 1;
            }
            let entry = newest_entry(history).ok_or_else(|| event_not_found('!'))?;
            Ok(Some(expanded_event(entry.line_bytes.clone(), idx)))
        }
        b'%' => {
            state.word_specifier_consumed = true;
            if history.is_empty() {
                return Err(event_not_found('%'));
            }
            let matched_word = state.last_matched_word.clone().unwrap_or_default();
            Ok(Some(HistoryEvent {
                line: matched_word.clone(),
                next_index: idx + 1,
                matched_word: Some(matched_word),
            }))
        }
        kind @ (b'*' | b'$' | b'^') => {
            state.word_specifier_consumed = true;
            let (selected, next) = newest_event_words(kind, line, idx, history, policy)?;
            Ok(Some(expanded_event(selected, next)))
        }
        b'-' | b'0'..=b'9' => {
            let start = idx;
            idx = read_number_end(line, idx);
            if line.get(start) == Some(&b'-') && idx == start + 1 {
                // Dash without digits is not a relative event: GNU reports
                // the dash-led token, so scan it the same way as a prefix.
                idx = scan_until(line, idx, |byte| is_history_event_terminator(byte, policy));
            }
            let spec_text = String::from_utf8_lossy(&line[start..idx]);
            let entry = spec_text.parse::<isize>().ok().and_then(|event| {
                if event < 0 {
                    history
                        .len()
                        .checked_sub(event.unsigned_abs())
                        .and_then(|index| history.get(index))
                } else {
                    history.get_event_entry(event as usize)
                }
            });
            let event = entry
                .map(|entry| entry.line_bytes.clone())
                .ok_or_else(|| event_not_found(spec_text.as_ref()))?;
            Ok(Some(expanded_event(event, idx)))
        }
        b'?' => {
            idx += 1;
            let start = idx;
            // A needle runs to a closing `?` or newline, or to the end of the
            // input: spaces, colons, and semicolons belong to it, so no
            // word-designator or modifier split follows. A newline ends it
            // like `?`, but only `?` is consumed.
            idx = scan_until(line, idx, |byte| matches!(byte, b'?' | b'\n'));
            let mut needle = line[start..idx].to_vec();
            if line.get(idx) == Some(&b'?') {
                idx += 1;
            }
            if needle.is_empty() {
                needle = state.last_search.clone().unwrap_or_default();
            }
            // Fail closed when no prior search seeds an empty needle; an
            // empty needle must not match-any like a fresh `find` would.
            if needle.is_empty() {
                return Err(event_not_found("??"));
            }
            let entry = find_newest_entry(history, |entry| {
                find_bytes_local(&entry.line_bytes, &needle).is_some()
            })
            .ok_or_else(|| event_not_found(format!("?{}?", String::from_utf8_lossy(&needle))))?;
            let matched_word = word_containing_last_match(&entry.line_bytes, &needle, policy);
            state.last_search = Some(needle);
            state.last_matched_word = matched_word.clone();
            Ok(Some(HistoryEvent {
                line: entry.line_bytes.clone(),
                next_index: idx,
                matched_word,
            }))
        }
        _ => {
            // GNU scans the prefix until a delimiter rather than accepting
            // identifier characters: dots, slashes, and most punctuation
            // belong to the prefix, while a dash terminates it (unless it
            // starts a numeric relative event, handled above) for the word
            // designator path below.
            let start = idx;
            idx = scan_until(line, idx, |byte| {
                Some(byte) == active_quote || is_history_event_terminator(byte, policy)
            });
            if start == idx {
                return Ok(None);
            }
            let prefix = &line[start..idx];
            let entry = find_newest_entry(history, |entry| entry.line_bytes.starts_with(prefix))
                .ok_or_else(|| event_not_found(String::from_utf8_lossy(prefix)))?;
            Ok(Some(expanded_event(entry.line_bytes.clone(), idx)))
        }
    }
}

/// Select words of the newest event for a word-specifier designator.
///
/// `kind` is the designator byte: `*` selects every argument, `$` the last
/// word, and `^` a range read from `line` at `start`. Returns the selected
/// text and the index just past the designator.
fn newest_event_words(
    kind: u8,
    line: &[u8],
    start: usize,
    history: &dyn HistoryBackend,
    policy: &HistoryExpansionPolicy,
) -> Result<(Vec<u8>, usize), HistoryExpansionError> {
    let entry = newest_entry(history).ok_or_else(|| event_not_found(kind as char))?;
    match kind {
        b'*' => {
            let arguments = word_slices(&entry.line_bytes, policy)
                .skip(1)
                .collect::<Vec<_>>()
                .join(&b' ');
            Ok((arguments, start + 1))
        }
        b'$' => {
            let last_arg = word_slices(&entry.line_bytes, policy)
                .last()
                .ok_or_else(|| event_not_found('$'))?
                .to_vec();
            Ok((last_arg, start + 1))
        }
        _ => {
            let mut end = start + 1;
            // `^*`, `^-`, `^-N`, `^-$` and `^-^` are complete ranges; bytes
            // after a completed range are literal suffixes.
            if line.get(end) == Some(&b'*') {
                end += 1;
            } else if line.get(end) == Some(&b'-') {
                end = read_word_range_end(line, end + 1);
            }
            let selected = select_history_words(&entry.line_bytes, &line[start..end], policy)?;
            Ok((selected, end))
        }
    }
}

/// Bytes ending a `!string` event prefix.
///
/// GNU scans until whitespace, a colon, an event designator introducer
/// (`^$*%-`, with `-` terminating unless numeric), a shell metacharacter
/// (`;`, `&`, `|`, `<`, `>`, `(`, `)`), a configured search delimiter, or a
/// newline. Dots, slashes, quotes, and most other punctuation scan into the
/// prefix, except the currently active quote, which terminates it.
fn is_history_event_terminator(byte: u8, policy: &HistoryExpansionPolicy) -> bool {
    byte.is_ascii_whitespace()
        || policy.search_delimiters.contains(&byte)
        || matches!(
            byte,
            b':' | b'^'
                | b'$'
                | b'*'
                | b'%'
                | b'-'
                | b';'
                | b'&'
                | b'|'
                | b'<'
                | b'>'
                | b'('
                | b')'
        )
}

/// Read the word designator that follows a `:` in a history event.
///
/// GNU's colon form selects a word of the event: an index (`1`), a range
/// over indexes (`1-2`, `1-$`, `1-`), a range that starts at the beginning
/// of the event (`-2`), the words from an index to the end (`1*`), or one of
/// the named positions (`^`, `$`, `*`). The designator ends at the first
/// byte that is not part of it.
fn word_designator_end(input: &[u8], idx: usize) -> usize {
    let mut end = idx;
    let mut range = false;
    match input.get(idx).copied() {
        // `$` and `*` stand alone; `^` starts a range when followed by `-`,
        // just as in the short-form `!^-` event.
        Some(b'^') if input.get(idx + 1) == Some(&b'-') => {
            end = read_word_range_end(input, idx + 2);
            range = true;
        }
        Some(b'^' | b'$' | b'*' | b'%') => return idx + 1,
        // A range that starts at the beginning of the event.
        Some(b'-') => {
            end = read_word_range_end(input, idx + 1);
            range = true;
        }
        // An index, which may be the start of a range.
        Some(b'0'..=b'9') => {
            while input.get(end).is_some_and(u8::is_ascii_digit) {
                end += 1;
            }
            if input.get(end) == Some(&b'-') {
                end = read_word_range_end(input, end + 1);
                range = true;
            }
        }
        _ => return idx,
    }
    if !range && input.get(end) == Some(&b'*') {
        // The `x*` form: the words from x to the end.
        end += 1;
    }
    end
}

/// Read the end of a word range: an index, the last word, the first word,
/// or nothing, which leaves the range open.
fn read_word_range_end(input: &[u8], idx: usize) -> usize {
    match input.get(idx).copied() {
        Some(b'$' | b'^') => idx + 1,
        _ => {
            let mut end = idx;
            while input.get(end).is_some_and(u8::is_ascii_digit) {
                end += 1;
            }
            end
        }
    }
}

fn select_history_words(
    line: &[u8],
    spec: &[u8],
    policy: &HistoryExpansionPolicy,
) -> Result<Vec<u8>, HistoryExpansionError> {
    let bad_spec =
        || HistoryExpansionError::BadWordSpecifier(String::from_utf8_lossy(spec).into_owned());
    let selector = |token: &[u8]| match token {
        b"^" => Ok(HistoryWordIndex::Index(1)),
        b"$" => Ok(HistoryWordIndex::Last),
        b"" => Ok(HistoryWordIndex::Index(0)),
        _ => String::from_utf8_lossy(token)
            .parse()
            .map(HistoryWordIndex::Index)
            .map_err(|_| bad_spec()),
    };
    if !spec.contains(&b'-') && !spec.ends_with(b"*") {
        let index = selector(spec)?;
        return history_arg_extract(index, index, line, policy).ok_or_else(bad_spec);
    }
    let words: Vec<_> = word_slices(line, policy).collect();
    let last = words.len().checked_sub(1).ok_or_else(bad_spec)?;
    let resolve = |token: &[u8]| selector(token)?.resolve(words.len()).ok_or_else(bad_spec);
    if spec == b"*" {
        return Ok(words[1..].join(&b' '));
    }
    if let Some(start) = spec.strip_suffix(b"*") {
        return Ok(words[resolve(start)?..].join(&b' '));
    }
    let dash = spec
        .iter()
        .position(|&byte| byte == b'-')
        .ok_or_else(bad_spec)?;
    let start = resolve(&spec[..dash])?;
    // Open-ended `x-` omits the last word, even for a single-word event.
    if dash + 1 == spec.len() {
        return Ok(words[start..last].join(&b' '));
    }
    let end = resolve(&spec[dash + 1..])?;
    if start > end {
        return Err(bad_spec());
    }
    Ok(words[start..=end].join(&b' '))
}

/// Read an optional `-` and the ASCII digits that follow, returning the end
/// index.
fn read_number_end(input: &[u8], mut idx: usize) -> usize {
    if input.get(idx) == Some(&b'-') {
        idx += 1;
    }
    while input.get(idx).is_some_and(u8::is_ascii_digit) {
        idx += 1;
    }
    idx
}

fn apply_history_modifier(
    line: &[u8],
    input: &[u8],
    mut idx: usize,
    last_substitution: &mut Option<HistorySubstitution>,
    last_event_search: Option<&[u8]>,
    policy: &HistoryExpansionPolicy,
    status: &mut HistoryModifierStatus,
) -> Result<(Vec<u8>, usize), HistoryExpansionError> {
    // GNU accepts a `g`, `G` or `a` prefix before every modifier that acts
    // on the selected text, including `s` and `&`. The prefix records a
    // substitution mode; it has no other visible effect on non-substitution
    // modifiers. Only `u` and unknown modifiers stay invalid.
    if let (Some(prefix @ (b'g' | b'G' | b'a')), Some(next)) =
        (input.get(idx).copied(), input.get(idx + 1).copied())
        && matches!(
            next,
            b'h' | b't' | b'r' | b'e' | b'x' | b'q' | b'p' | b's' | b'&'
        )
    {
        if prefix == b'G' {
            status.each_word_substitution = true;
        } else {
            status.global_substitution = true;
        }
        idx += 1;
    }
    Ok(match input.get(idx).copied() {
        Some(b'h') => (history_head(line), idx + 1),
        Some(b't') => (history_tail(line), idx + 1),
        Some(b'r') => (history_root(line), idx + 1),
        Some(b'e') => (history_extension(line), idx + 1),
        Some(b'q') => {
            status.quote_mode = Some(HistoryQuoteMode::Whole);
            (line.to_vec(), idx + 1)
        }
        Some(b'x') => {
            status.quote_mode = Some(HistoryQuoteMode::EachWord);
            (line.to_vec(), idx + 1)
        }
        Some(b'p') => {
            status.print_only = true;
            (line.to_vec(), idx + 1)
        }
        Some(b's') => {
            let mode = if status.global_substitution {
                HistorySubstitutionMode::All
            } else if status.each_word_substitution {
                HistorySubstitutionMode::EachWord
            } else {
                HistorySubstitutionMode::First
            };
            status.global_substitution = false;
            apply_substitution_modifier(
                line,
                input,
                idx + 1,
                mode,
                last_substitution,
                last_event_search,
                policy,
            )?
        }
        Some(b'&') => {
            let global = status.global_substitution;
            status.global_substitution = false;
            if let Some((old, new)) = last_substitution.as_ref() {
                let replaced = if global {
                    replace_all_checked(line, old, new)
                } else if status.each_word_substitution {
                    replace_each_word_once_checked(line, old, new, policy)
                } else {
                    replace_once_checked(line, old, new)
                }
                .ok_or(HistoryExpansionError::SubstitutionFailed)?;
                (replaced, idx + 1)
            } else {
                return Err(HistoryExpansionError::SubstitutionFailed);
            }
        }
        Some(ch) => {
            return Err(HistoryExpansionError::UnrecognizedHistoryModifier(
                String::from_utf8_lossy(&[ch]).into_owned(),
            ));
        }
        None => (line.to_vec(), idx),
    })
}

fn apply_substitution_modifier(
    line: &[u8],
    input: &[u8],
    mut idx: usize,
    mode: HistorySubstitutionMode,
    last_substitution: &mut Option<HistorySubstitution>,
    last_event_search: Option<&[u8]>,
    policy: &HistoryExpansionPolicy,
) -> Result<(Vec<u8>, usize), HistoryExpansionError> {
    let delimiter = input.get(idx).copied().unwrap_or(b'/');
    if input.get(idx).is_some() {
        idx += 1;
    }
    let (mut old, next_idx) = read_history_substitution_part(input, idx, delimiter, None);
    idx = next_idx;
    if old.is_empty()
        && let Some((previous_old, _)) = last_substitution.as_ref()
    {
        old = previous_old.clone();
    }
    if old.is_empty()
        && let Some(search) = last_event_search
    {
        old = search.to_vec();
    }
    let (new, next_idx) = read_history_substitution_part(input, idx, delimiter, Some(&old));
    idx = next_idx;
    // GNU records the parsed pair before attempting replacement, so a
    // no-match failure replaces stale memory for later `&`/empty-old.
    *last_substitution = Some((old.clone(), new.clone()));
    let replaced = match mode {
        HistorySubstitutionMode::First => replace_once_checked(line, &old, &new),
        HistorySubstitutionMode::All => replace_all_checked(line, &old, &new),
        HistorySubstitutionMode::EachWord => {
            replace_each_word_once_checked(line, &old, &new, policy)
        }
    }
    .ok_or(HistoryExpansionError::SubstitutionFailed)?;
    Ok((replaced, idx))
}

fn read_history_substitution_part(
    input: &[u8],
    mut idx: usize,
    delimiter: u8,
    amp_replacement: Option<&[u8]>,
) -> (Vec<u8>, usize) {
    let mut part = Vec::new();
    while let Some(byte) = input.get(idx).copied() {
        if byte == delimiter {
            idx += 1;
            break;
        }
        if byte == b'\\' {
            match input.get(idx + 1).copied() {
                None => {
                    part.push(b'\\');
                    idx += 1;
                }
                Some(next) if next == delimiter => {
                    part.push(delimiter);
                    idx += 2;
                }
                Some(b'&') if amp_replacement.is_some() => {
                    part.push(b'&');
                    idx += 2;
                }
                Some(_) => {
                    part.push(b'\\');
                    idx += 1;
                }
            }
            continue;
        }
        if byte == b'&'
            && let Some(replacement) = amp_replacement
        {
            part.extend_from_slice(replacement);
        } else {
            part.push(byte);
        }
        idx += 1;
    }
    (part, idx)
}

/// Split a history line into words, retaining quotes, escapes and operators.
/// Use [`history_arg_extract`] to copy only the selected arguments.
pub fn command_words(line: &[u8], policy: &HistoryExpansionPolicy) -> Vec<Vec<u8>> {
    word_slices(line, policy).map(<[u8]>::to_vec).collect()
}

/// Tokenize a history line with the same rules as [`command_words`].
pub fn history_tokenize(line: &[u8], policy: &HistoryExpansionPolicy) -> Vec<Vec<u8>> {
    command_words(line, policy)
}

/// A numeric word position or an explicit selector for the final word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryWordIndex {
    /// A zero-based numeric word index. Every integer, including 36, is numeric.
    Index(usize),
    /// The final word, selected separately from numeric indices.
    Last,
}

impl From<usize> for HistoryWordIndex {
    fn from(index: usize) -> Self {
        Self::Index(index)
    }
}

impl HistoryWordIndex {
    fn resolve(self, len: usize) -> Option<usize> {
        match self {
            Self::Index(index) => (index < len).then_some(index),
            Self::Last => len.checked_sub(1),
        }
    }
}

/// Extract an inclusive zero-based word range from a history line.
///
/// The first word has index zero. Use [`HistoryWordIndex::Last`] to select the
/// final word; unlike GNU History's C API, numeric index 36 is not overloaded
/// as a sentinel. A reversed resolved range returns an empty vector; an
/// out-of-range endpoint returns `None`.
pub fn history_arg_extract(
    first: impl Into<HistoryWordIndex>,
    last: impl Into<HistoryWordIndex>,
    line: &[u8],
    policy: &HistoryExpansionPolicy,
) -> Option<Vec<u8>> {
    let (first, last) = (first.into(), last.into());
    let mut words = word_slices(line, policy);
    if first == last {
        return match first {
            HistoryWordIndex::Index(index) => words.nth(index),
            HistoryWordIndex::Last => words.last(),
        }
        .map(<[u8]>::to_vec);
    }
    let words: Vec<_> = words.collect();
    let first = first.resolve(words.len())?;
    let last = last.resolve(words.len())?;
    if first > last {
        return Some(Vec::new());
    }
    Some(words[first..=last].join(&b' '))
}

fn word_slices<'a>(
    line: &'a [u8],
    policy: &HistoryExpansionPolicy,
) -> impl Iterator<Item = &'a [u8]> {
    command_word_spans(line, policy).map(|(start, end)| &line[start..end])
}

fn command_word_spans(
    line: &[u8],
    policy: &HistoryExpansionPolicy,
) -> impl Iterator<Item = (usize, usize)> {
    let mut idx = 0;
    std::iter::from_fn(move || {
        // CR, form feed and vertical tab remain word bytes.
        while matches!(line.get(idx), Some(b' ' | b'\t' | b'\n')) {
            idx += 1;
        }
        if idx == line.len() {
            return None;
        }
        let start = idx;
        idx = command_word_end(line, policy, start);
        Some((start, idx))
    })
}

fn command_word_end(line: &[u8], policy: &HistoryExpansionPolicy, start: usize) -> usize {
    let mut quote = None;
    let mut escape = false;
    let mut idx = start;
    while let Some(byte) = line.get(idx).copied() {
        if escape {
            escape = false;
            idx += 1;
            continue;
        }
        if byte == b'\\' && quote != Some(b'\'') {
            escape = true;
            idx += 1;
            continue;
        }
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
            idx += 1;
            continue;
        }
        if byte == b'$' && matches!(line.get(idx + 1), Some(b'\'' | b'"')) {
            quote = line.get(idx + 1).copied();
            idx += 2;
            continue;
        }
        if matches!(byte, b'@' | b'!' | b'?' | b'+' | b'*') && line.get(idx + 1) == Some(&b'(') {
            // GNU History 8.3 keeps the five extended-glob-shaped prefixes
            // and their balanced parenthesized word together during tokenization.
            idx = paired_group_end(line, idx + 2, b'(', b')');
            continue;
        }
        if byte == b'$' && line.get(idx + 1) == Some(&b'(') {
            idx = command_substitution_end(line, idx);
            continue;
        }
        if matches!(byte, b'<' | b'>') && line.get(idx + 1) == Some(&b'(') {
            idx = paired_group_end(line, idx + 2, b'(', b')');
            continue;
        }
        if byte == b'`' {
            idx = backtick_group_end(line, idx);
            continue;
        }
        if matches!(byte, b'\'' | b'"') {
            quote = Some(byte);
            idx += 1;
            continue;
        }
        if matches!(byte, b' ' | b'\t' | b'\n') {
            return idx;
        }
        if policy.word_delimiters.contains(&byte) {
            if line[start..idx].iter().all(u8::is_ascii_digit)
                && let Some(len) = history_redirection_word_len(line, start)
            {
                return start + len;
            }
            if idx != start {
                return idx;
            }
            let operator_len = shell_operator_len(line, idx);
            if operator_len > 0 {
                return idx + operator_len;
            }
            // A configured non-operator delimiter starts a field containing
            // every contiguous configured delimiter byte. Operators,
            // redirections, and whitespace join this run when configured;
            // field-entry operator/redirection handling above remains special.
            let mut end = idx + 1;
            while line
                .get(end)
                .is_some_and(|next| policy.word_delimiters.contains(next))
            {
                end += 1;
            }
            return end;
        }
        idx += 1;
    }
    line.len()
}

fn history_redirection_word_len(line: &[u8], idx: usize) -> Option<usize> {
    let mut cursor = idx;
    while line.get(cursor).is_some_and(u8::is_ascii_digit) {
        cursor += 1;
    }
    let operator_start = cursor;
    let first = line.get(cursor).copied()?;
    if !matches!(first, b'<' | b'>') {
        return None;
    }
    cursor += 1;
    let mut here_string = false;
    if line.get(cursor) == Some(&first) {
        cursor += 1;
        // Here-strings use three `<` bytes; keep the full operator together
        // with either a bare word or an IO-number prefix.
        if first == b'<' && line.get(cursor) == Some(&b'<') {
            cursor += 1;
            here_string = true;
        }
    }
    if !here_string && line.get(cursor) == Some(&b'&') {
        cursor += 1;
        while line.get(cursor).is_some_and(u8::is_ascii_digit) {
            cursor += 1;
        }
    }
    (cursor > operator_start + 1 || operator_start > idx).then_some(cursor - idx)
}

fn shell_operator_len(line: &[u8], idx: usize) -> usize {
    const OPERATORS: &[&[u8]] = &[
        b"<<<", b"<<-", b"&&", b"||", b";;", b"<<", b">>", b"<&", b">&", b">|", b"&>",
    ];
    for operator in OPERATORS {
        if line[idx..].starts_with(operator) {
            return operator.len();
        }
    }
    matches!(
        line.get(idx),
        Some(b'|' | b'&' | b';' | b'<' | b'>' | b'(' | b')')
    ) as usize
}

fn command_substitution_end(line: &[u8], idx: usize) -> usize {
    // GNU History scans `$()` as a nested delimiter: quotes do not shield
    // parentheses until the group closes, but backslash still quotes one byte.
    let mut depth = 1usize;
    let mut escape = false;
    let mut cursor = idx + 2;
    while let Some(byte) = line.get(cursor).copied() {
        if escape {
            escape = false;
            cursor += 1;
            continue;
        }
        if byte == b'\\' {
            escape = true;
            cursor += 1;
            continue;
        }
        if byte == b'(' {
            depth += 1;
        } else if byte == b')' {
            depth -= 1;
            if depth == 0 {
                return cursor + 1;
            }
        }
        cursor += 1;
    }
    line.len()
}

fn paired_group_end(line: &[u8], mut cursor: usize, open: u8, close: u8) -> usize {
    let mut depth = 1usize;
    let mut quote = None;
    let mut escape = false;
    while let Some(byte) = line.get(cursor).copied() {
        if escape {
            escape = false;
            cursor += 1;
            continue;
        }
        if byte == b'\\' && quote != Some(b'\'') {
            escape = true;
            cursor += 1;
            continue;
        }
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
            cursor += 1;
            continue;
        }
        if matches!(byte, b'\'' | b'"') {
            quote = Some(byte);
            cursor += 1;
            continue;
        }
        if byte == open {
            depth += 1;
        } else if byte == close {
            depth -= 1;
            if depth == 0 {
                return cursor + 1;
            }
        }
        cursor += 1;
    }
    line.len()
}

fn backtick_group_end(line: &[u8], idx: usize) -> usize {
    let mut escape = false;
    let mut cursor = idx + 1;
    while let Some(byte) = line.get(cursor).copied() {
        if escape {
            escape = false;
            cursor += 1;
            continue;
        }
        if byte == b'\\' {
            escape = true;
            cursor += 1;
            continue;
        }
        cursor += 1;
        if byte == b'`' {
            break;
        }
    }
    cursor
}

fn quote_history_fields_preserving_separators(line: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len());
    let mut field_start = 0;
    for (idx, byte) in line.iter().copied().enumerate() {
        if matches!(byte, b' ' | b'\t' | b'\n') {
            out.extend_from_slice(&quote_history_word(&line[field_start..idx]));
            out.push(byte);
            field_start = idx + 1;
        }
    }
    out.extend_from_slice(&quote_history_word(&line[field_start..]));
    out
}

fn replace_once_checked(line: &[u8], old: &[u8], new: &[u8]) -> Option<Vec<u8>> {
    if old.is_empty() {
        return None;
    }
    let pos = find_bytes_local(line, old)?;
    let mut out = Vec::with_capacity(line.len() - old.len() + new.len());
    out.extend_from_slice(&line[..pos]);
    out.extend_from_slice(new);
    out.extend_from_slice(&line[pos + old.len()..]);
    Some(out)
}

fn find_bytes_local(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Word containing the last occurrence of `needle` in `line`.
///
/// GNU passes the history-search match offset to word selection, so a needle
/// spanning word boundaries still yields the word holding the match start.
/// The backwards-search occurrence choice is retained: the last occurrence
/// in the line wins, keeping single-word results like before. An offset
/// outside any word span (whitespace-start matches and similar unmeasured
/// cases) yields no word rather than extrapolating GNU behavior.
fn word_containing_last_match(
    line: &[u8],
    needle: &[u8],
    policy: &HistoryExpansionPolicy,
) -> Option<Vec<u8>> {
    if needle.is_empty() {
        return None;
    }
    let start = line
        .windows(needle.len())
        .rposition(|window| window == needle)?;
    command_word_spans(line, policy)
        .find(|(span_start, span_end)| *span_start <= start && start < *span_end)
        .map(|(span_start, span_end)| line[span_start..span_end].to_vec())
}

fn replace_all_checked(line: &[u8], old: &[u8], new: &[u8]) -> Option<Vec<u8>> {
    if old.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut rest = line;
    let mut replaced = false;
    while let Some(pos) = find_bytes_local(rest, old) {
        replaced = true;
        out.extend_from_slice(&rest[..pos]);
        out.extend_from_slice(new);
        rest = &rest[pos + old.len()..];
    }
    if !replaced {
        return None;
    }
    out.extend_from_slice(rest);
    Some(out)
}

fn replace_each_word_once_checked(
    line: &[u8],
    old: &[u8],
    new: &[u8],
    policy: &HistoryExpansionPolicy,
) -> Option<Vec<u8>> {
    if old.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut cursor = 0;
    for (start, end) in command_word_spans(line, policy) {
        if let Some(pos) = find_bytes_local(&line[start..end], old) {
            let offset = start + pos;
            out.extend_from_slice(&line[cursor..offset]);
            out.extend_from_slice(new);
            cursor = offset + old.len();
        }
    }
    if cursor == 0 {
        return None;
    }
    out.extend_from_slice(&line[cursor..]);
    Some(out)
}

fn history_head(value: &[u8]) -> Vec<u8> {
    value
        .iter()
        .rposition(|byte| *byte == b'/')
        .map(|idx| value[..idx].to_vec())
        .unwrap_or_else(|| value.to_vec())
}

fn history_tail(value: &[u8]) -> Vec<u8> {
    value
        .iter()
        .rposition(|byte| *byte == b'/')
        .map(|idx| value[idx + 1..].to_vec())
        .unwrap_or_else(|| value.to_vec())
}

fn history_root(value: &[u8]) -> Vec<u8> {
    value
        .iter()
        .rposition(|byte| *byte == b'.')
        .map(|idx| value[..idx].to_vec())
        .unwrap_or_else(|| value.to_vec())
}

fn history_extension(value: &[u8]) -> Vec<u8> {
    value
        .iter()
        .rposition(|byte| *byte == b'.')
        .map(|idx| value[idx..].to_vec())
        .unwrap_or_else(|| value.to_vec())
}

fn apply_history_quote_mode(line: Vec<u8>, mode: Option<HistoryQuoteMode>) -> Vec<u8> {
    match mode {
        Some(HistoryQuoteMode::Whole) => quote_history_word(&line),
        Some(HistoryQuoteMode::EachWord) => quote_history_fields_preserving_separators(&line),
        None => line,
    }
}

fn quote_history_word(value: &[u8]) -> Vec<u8> {
    if value.is_empty() {
        return b"''".to_vec();
    }
    let mut out = Vec::from(&b"'"[..]);
    for byte in value {
        if *byte == b'\'' {
            out.extend_from_slice(b"'\\''");
        } else {
            out.push(*byte);
        }
    }
    out.push(b'\'');
    out
}

impl Default for HistoryExpansionPolicy {
    fn default() -> Self {
        Self {
            word_delimiters: b" \t\n;&()|<>".to_vec(),
            search_delimiters: Vec::new(),
            no_expand_chars: b" \t\n\r=".to_vec(),
            quotes_inhibit_expansion: false,
            quote_state: None,
            quick_substitution: true,
        }
    }
}
