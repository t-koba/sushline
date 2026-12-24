use std::ops::Range;

pub(crate) mod builtin;
pub(crate) mod display;
pub(crate) mod engine;
pub(crate) mod export;
pub(crate) mod filename;
mod insert;
mod menu;
pub(crate) mod quoting;

/// Result of requesting one entry from a menu-completion generator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuCompletionEntryResult {
    /// Use the ordinary completion providers and built-in fallback.
    UseDefault,
    /// Return this candidate for the current generator state.
    Entry(Vec<u8>),
    /// Return this candidate and request measured GNU filename treatment for
    /// the whole generated response, mirroring `rl_filename_completion_desired`
    /// set inside `rl_menu_completion_entry_function`. Any `FilenameEntry` at
    /// state zero or a later state sets `CompletionOptions::filenames` (with
    /// `noquote`) for the response: the prune hook still observes a filename
    /// response and existing-directory candidates still take a trailing slash
    /// on menu insertion, but the inserted bytes are never filename quoted.
    /// The candidate bytes themselves are unchanged.
    FilenameEntry(Vec<u8>),
    /// End the generated candidate list.
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// CompletionType.
pub enum CompletionType {
    /// Complete.
    Complete,
    /// Command.
    Command,
    /// Filename.
    Filename,
    /// Hostname.
    Hostname,
    /// Username.
    Username,
    /// Variable.
    Variable,
    /// List possible matches, or request them for a retry of `complete`.
    /// See [`CompletionContext::completion_type`].
    PossibleCompletions,
    /// PossibleCommandCompletions.
    PossibleCommandCompletions,
    /// PossibleFilenameCompletions.
    PossibleFilenameCompletions,
    /// PossibleHostnameCompletions.
    PossibleHostnameCompletions,
    /// PossibleUsernameCompletions.
    PossibleUsernameCompletions,
    /// PossibleVariableCompletions.
    PossibleVariableCompletions,
    /// MenuComplete.
    MenuComplete,
    /// MenuCompleteBackward.
    MenuCompleteBackward,
    /// InsertCompletions.
    InsertCompletions,
    /// GlobCompleteWord.
    GlobCompleteWord,
    /// GlobExpandWord.
    GlobExpandWord,
    /// GlobListExpansions.
    GlobListExpansions,
    /// DynamicHistory.
    DynamicHistory,
    /// ViComplete.
    ViComplete,
}

/// Identifies which completion word a dequoting callback is asked to decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionWordScope {
    /// The complete shell word passed to application completion providers.
    Application,
    /// The selected filename range used by built-in filesystem lookup.
    Filename,
}

/// Application-supplied quote information for one raw completion line.
///
/// Ranges are sorted, nonempty, non-overlapping half-open byte offsets into
/// the raw line. An empty list is valid and marks no positions quoted by this
/// state. Invalid ranges make the entire state fall back to Sushline's built-in
/// quote parser. The quote metadata describes the application's
/// completion word at the supplied point; Sushline does not parse that syntax.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionQuoteState {
    /// Raw line byte ranges whose bytes are quoted by application syntax.
    pub quoted_ranges: Vec<Range<usize>>,
    /// Application-selected quote character for the completion word, if any.
    pub quote_character: Option<char>,
    /// Whether application syntax found a quote opener in the completion word.
    pub found_quote: bool,
}

impl CompletionQuoteState {
    /// Create application-supplied quote ranges and metadata.
    pub fn new(
        quoted_ranges: Vec<Range<usize>>,
        quote_character: Option<char>,
        found_quote: bool,
    ) -> Self {
        Self {
            quoted_ranges,
            quote_character,
            found_quote,
        }
    }

    pub(crate) fn is_valid_for_line(&self, line_len: usize) -> bool {
        let mut previous_end = 0;
        for (index, range) in self.quoted_ranges.iter().enumerate() {
            if range.start >= range.end
                || range.end > line_len
                || (index > 0 && range.start < previous_end)
            {
                return false;
            }
            previous_end = range.end;
        }
        true
    }

    pub(crate) fn is_quoted_at(&self, byte_index: usize) -> bool {
        let index = self
            .quoted_ranges
            .partition_point(|range| range.end <= byte_index);
        self.quoted_ranges
            .get(index)
            .is_some_and(|range| range.contains(&byte_index))
    }
}

/// Snapshot of GNU Readline's completion globals at an application hook.
///
/// The values remain integers because GNU Readline uses byte-valued command
/// codes for `rl_completion_type` and an integer key code for
/// `rl_completion_invoking_key`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadlineCompletionMetadata {
    /// GNU Readline's current `rl_completion_type` value.
    pub completion_type: i32,
    /// GNU Readline's most recently recorded completion invoking key.
    ///
    /// This is zero before any completion command records a key. Sushline
    /// retains it across line reads; when a command records a key sequence,
    /// the final byte is used as the integer key code.
    pub invoking_key: i32,
}

impl ReadlineCompletionMetadata {
    pub(crate) fn update(&mut self, completion_type: i32, key: Option<&[u8]>) {
        self.completion_type = completion_type;
        if let Some(key) = key {
            self.invoking_key = key.last().map_or(0, |byte| i32::from(*byte));
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// CompletionContext.
pub struct CompletionContext {
    /// Line.
    pub line: Vec<u8>,
    /// Point.
    pub point: usize,
    /// Start of the completion word in `line`, as a byte offset, including any
    /// boundary byte retained by [`crate::Hooks::completion_special_prefixes`].
    pub word_start: usize,
    /// End of the completion word in `line`, as an exclusive byte offset.
    pub word_end: usize,
    /// Completion word bytes. Ordinary completion dequotes the selected word
    /// using shell rules, with any retained boundary byte prepended unchanged.
    /// Application providers and candidate filtering may see a replacement from
    /// [`crate::Hooks::dequote_completion_word`] or the subsequent
    /// [`crate::Hooks::rewrite_completion_word`] instead.
    pub word: Vec<u8>,
    /// Completion quote character from the editor parser, or from a valid
    /// [`crate::CompletionQuoteState`] supplied by the embedder. The built-in
    /// parser uses an apostrophe marker for ANSI-C `$'` completion.
    pub quote_character: Option<char>,
    /// Whether the editor parser or a valid [`crate::CompletionQuoteState`]
    /// found a quote opener in the completion word, even if later closed. This
    /// does not by itself mean the point is currently inside a quoted region.
    pub found_quote: bool,
    /// Application-supplied quoted byte ranges in the raw line. Empty when no
    /// valid [`CompletionQuoteState`] was supplied for this completion path.
    pub quoted_ranges: Vec<Range<usize>>,
    /// Triggering key sequence, e.g. `b"\t"` or `b"\x1b?"` with default bindings.
    pub key: Vec<u8>,
    /// Provider mode, not necessarily the action taken on the matches.
    /// Repeating `complete` after an unchanged line (including no matches)
    /// requests [`CompletionType::PossibleCompletions`] but can still insert a
    /// unique match. Explicit `possible-completions` lists it instead, unless
    /// a picker selects it.
    pub completion_type: CompletionType,
    /// GNU Readline operation metadata, independent of provider mode and the
    /// triggering key sequence above.
    pub readline: ReadlineCompletionMetadata,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// CompletionRequest.
pub struct CompletionRequest {
    /// Context.
    pub context: CompletionContext,
}

/// Portable classification for an application-provided filename candidate.
///
/// Use with [`CompletionCandidate::with_file_kind`] to supply a kind without
/// supplying a host path or filesystem metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionFileKind {
    /// Directory.
    Directory,
    /// Symbolic link without a target class for `LS_COLORS`'s `ln=target`.
    Symlink {
        /// Whether directory insertion and listing rules apply to this link.
        to_directory: bool,
    },
    /// Symbolic link with an explicit target class for `LS_COLORS`'s `ln=target`.
    SymlinkWithTarget {
        /// Target class; a directory target also enables symlink directory rules.
        target: SymlinkTargetKind,
    },
    /// Non-executable regular file.
    RegularFile,
    /// Executable regular file.
    Executable,
    /// Named pipe.
    Fifo,
    /// Socket.
    Socket,
    /// Character device.
    CharacterDevice,
    /// Block device.
    BlockDevice,
    /// Other kind without a type marker or color class.
    Other,
}

/// Portable target classes for [`CompletionFileKind::SymlinkWithTarget`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymlinkTargetKind {
    /// Directory.
    Directory,
    /// Executable regular file.
    Executable,
    /// Non-executable regular file.
    RegularFile,
    /// Named pipe.
    Fifo,
    /// Socket.
    Socket,
    /// Character device.
    CharacterDevice,
    /// Block device.
    BlockDevice,
    /// Missing target of an existing symbolic link.
    Missing,
}

/// Completion candidate with replacement bytes and optional display text.
///
/// Use [`CompletionCandidate::with_file_kind`] to classify an application-provided
/// filename without requiring a host path. [`CompletionCandidate::new`] and
/// [`CompletionCandidate::plain`] leave filename classification to the editor.
/// Filename metadata travels with the row through filtering, sorting,
/// deduplication, listing, insertion, menu cycling, and export.
/// [`CompletionCandidate::set_display`] retains metadata while
/// [`CompletionCandidate::set_replacement`] drops it so later lookups fall
/// back to spelling-based lookup. `Debug` and equality use only the visible
/// replacement and display text, and so does display provenance below.
pub struct CompletionCandidate {
    /// Replacement.
    pub replacement: Vec<u8>,
    /// Display.
    pub display: Option<String>,
    filename: Option<CandidateFilename>,
    /// True only when `display` already carries built-in rendered listing
    /// text from `filename_display_name` (raw bytes marked, controls
    /// caret-escaped). Application `String` display text is never rendered,
    /// so listing escapes it again; built-in rows skip that escape.
    display_rendered: bool,
}

/// Private metadata owned by a filename candidate.
///
/// The original spelling travels with the row through filtering, sorting,
/// deduplication, listing, insertion, menu cycling, and export. A hook that
/// edits only display text keeps this association; a hook that changes
/// replacement bytes fails closed to spelling-based filesystem rules because
/// the stored original no longer matches.
#[derive(Clone, Debug)]
struct CandidateFilename {
    original: Vec<u8>,
    metadata: crate::completion::filename::FilenameMetadata,
}

impl Clone for CompletionCandidate {
    fn clone(&self) -> Self {
        Self {
            replacement: self.replacement.clone(),
            display: self.display.clone(),
            filename: self.filename.clone(),
            display_rendered: self.display_rendered,
        }
    }
}

impl PartialEq for CompletionCandidate {
    fn eq(&self, other: &Self) -> bool {
        self.replacement == other.replacement && self.display == other.display
    }
}

impl Eq for CompletionCandidate {}

impl std::fmt::Debug for CompletionCandidate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompletionCandidate")
            .field("replacement", &self.replacement)
            .field("display", &self.display)
            .finish()
    }
}

impl CompletionCandidate {
    /// Candidate with replacement and optional display text. The display
    /// text is ordinary application text, never rendered listing text.
    pub fn new(replacement: Vec<u8>, display: Option<String>) -> Self {
        Self {
            replacement,
            display,
            filename: None,
            display_rendered: false,
        }
    }

    /// Plain candidate without separate display text.
    pub fn plain(replacement: Vec<u8>) -> Self {
        Self::new(replacement, None)
    }

    /// Replacement bytes.
    pub fn replacement_bytes(&self) -> &[u8] {
        &self.replacement
    }

    /// Display text, if any.
    pub fn display_text(&self) -> Option<&str> {
        self.display.as_deref()
    }

    /// Whether `display` already carries built-in rendered listing text.
    pub(crate) fn display_is_rendered(&self) -> bool {
        self.display_rendered
    }

    /// Replace the display text. Filename metadata is retained because only
    /// the display spelling changed. The replacement is ordinary application
    /// text again, even on a built-in filename candidate: a hook-supplied
    /// string carries no rendered markers, so listing must escape it.
    pub fn set_display(&mut self, display: Option<String>) {
        self.display = display;
        self.display_rendered = false;
    }

    /// Replace the replacement bytes. Owned filename metadata is dropped
    /// because the stored original spelling no longer applies; later lookups
    /// fail closed to spelling-based filesystem rules. Display provenance is
    /// kept because the display text itself is unchanged: rendered text stays
    /// rendered, application text stays application text.
    pub fn set_replacement(&mut self, replacement: Vec<u8>) {
        self.replacement = replacement;
        self.filename = None;
    }
}

/// Read-only layout information for [`crate::Hooks::display_completion_matches`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompletionDisplayContext<'a> {
    /// Finalized candidates in the editor's list order, before column layout.
    pub candidates: &'a [CompletionCandidate],
    /// Width of the widest item as prepared for the built-in list, in terminal
    /// cells, excluding column padding.
    pub longest_match_width: usize,
    /// Available width in terminal columns, including any limit set by
    /// `completion-display-width`.
    pub terminal_width: usize,
}

/// Borrowed finalized candidates for [`crate::Hooks::select_completion_candidate`].
///
/// The editor applies the response's [`CompletionOptions`] before invoking
/// the hook: by default it sorts and deduplicates, while `nosort` and
/// `preserve_duplicates` disable those steps respectively. The editor owns
/// insertion and quoting; the hook selects an index into that finalized list.
/// `None` keeps normal list or common-prefix behavior. The hook receives the
/// original line, point, and matched word before common-prefix mutation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompletionPickerContext<'a> {
    /// Finalized candidates in insertion and list order after configured
    /// sorting and duplicate handling.
    pub candidates: &'a [CompletionCandidate],
    /// Raw edit line before any common-prefix mutation.
    pub line: &'a [u8],
    /// Byte point before any common-prefix mutation.
    pub point: usize,
    /// Matched completion word before any common-prefix mutation.
    pub word: &'a [u8],
    /// Requested completion type, before any list-to-insert mapping.
    pub completion_type: CompletionType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// CompletionAction.
pub enum CompletionAction {
    /// Replace.
    Replace,
    /// DisplayOnly.
    DisplayOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
/// CompletionOptions.
pub struct CompletionOptions {
    /// Nospace.
    pub nospace: bool,
    /// Treat candidates as filenames for insertion, including filename quoting
    /// unless `noquote` disables it.
    pub filenames: bool,
    /// Force filename-style quoting, overriding `noquote`. Extra bytes from
    /// [`crate::Hooks::filename_quote_characters`] apply when the editor builds
    /// an escaped unquoted spelling, including non-filename candidates.
    pub fullquote: bool,
    /// Disable default filename quoting unless `fullquote` is set.
    pub noquote: bool,
    /// Skip sorting candidates, preserving post-filter order for listing,
    /// insertion, and picker selection.
    pub nosort: bool,
    /// Keep duplicate replacement candidates instead of keeping only the
    /// first candidate for each replacement in the ordered list. False (the
    /// default) keeps the first occurrence.
    pub preserve_duplicates: bool,
    /// Bashdefault.
    pub bashdefault: bool,
    /// Default.
    pub default: bool,
    /// Dirnames.
    pub dirnames: bool,
    /// Plusdirs.
    pub plusdirs: bool,
    /// Append character.
    pub append_character: Option<char>,
    /// Suppress append.
    pub suppress_append: bool,
    /// Suppress a generated closing shell quote for this response (false by
    /// default). Independent of `suppress_append` and does not alter output
    /// supplied by [`crate::Hooks::quote_completion`].
    pub suppress_quote: bool,
    /// Override `mark-symlinked-directories` for symlink-to-directory
    /// insertion for this response (`None` keeps editor policy). An explicit
    /// value affects only insertion, gated by the effective `mark-directories`
    /// value (response override when set, otherwise editor policy); listing
    /// uses `mark-directories` (including its per-response override), and
    /// `export-completions` keeps editor policy.
    pub mark_symlinked_directories: Option<bool>,
    /// Override `mark-directories` for this response (`None` keeps editor
    /// policy). The effective value gates ordinary-directory and
    /// symlink-to-directory insertion and listing slashes; symlink-to-directory
    /// insertion additionally requires `mark-symlinked-directories`. Export
    /// keeps editor policy.
    pub mark_directories: Option<bool>,
    /// Replacement prefix.
    pub replacement_prefix: Option<Vec<u8>>,
    /// Replacement suffix.
    pub replacement_suffix: Option<Vec<u8>>,
    /// Filter prefix.
    pub filter_prefix: Option<Vec<u8>>,
    /// Filter suffix.
    pub filter_suffix: Option<Vec<u8>>,
    /// Action.
    pub action: Option<CompletionAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
/// CompletionResponse.
pub struct CompletionResponse {
    /// Candidates.
    pub candidates: Vec<CompletionCandidate>,
    /// Optional raw-byte prefix to use instead of deriving the longest shared
    /// prefix from the candidates for insertion, display, and exported matches.
    /// The override is honored only when at least one candidate exists and it
    /// is a byte prefix of every candidate replacement; otherwise the editor
    /// falls back to the derived prefix. An empty override deliberately
    /// suppresses common-prefix insertion.
    pub common_prefix: Option<Vec<u8>>,
    /// Options.
    pub options: CompletionOptions,
}

impl CompletionOptions {
    pub(crate) fn quote_filename(&self) -> bool {
        // Bash's `fullquote` completion option overrides `noquote`.
        self.fullquote || (self.filenames && !self.noquote)
    }
}

#[cfg(test)]
mod tests {
    use super::CompletionQuoteState;

    #[test]
    fn completion_quote_state_validates_sorted_disjoint_byte_ranges() {
        assert!(CompletionQuoteState::new(vec![1..3, 4..6], None, false).is_valid_for_line(6));
        assert!(CompletionQuoteState::new(Vec::new(), None, false).is_valid_for_line(0));
        assert!(
            !CompletionQuoteState::new(std::iter::once(2..2).collect(), None, false)
                .is_valid_for_line(4)
        );
        assert!(!CompletionQuoteState::new(vec![1..4, 3..5], None, false).is_valid_for_line(5));
        assert!(!CompletionQuoteState::new(vec![3..4, 1..2], None, false).is_valid_for_line(5));
        assert!(
            !CompletionQuoteState::new(std::iter::once(4..6).collect(), None, false)
                .is_valid_for_line(5)
        );
    }
}
