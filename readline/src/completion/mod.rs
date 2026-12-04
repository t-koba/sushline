pub(crate) mod builtin;
pub(crate) mod display;
pub(crate) mod engine;
pub(crate) mod export;
pub(crate) mod filename;
mod insert;
mod menu;
pub(crate) mod quoting;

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
    /// PossibleCompletions.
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
    /// Completion quote character selected by the editor's parser at this point,
    /// if any. This is completion metadata, not a per-byte shell quote query;
    /// ANSI-C `$'` words retain the apostrophe marker used by that completion
    /// mode. [`crate::Hooks::completion_quote_characters`] selects boundaries,
    /// not the shell parser's quote markers.
    pub quote_character: Option<char>,
    /// Whether the parser found an unescaped quote opener in the completion word
    /// prefix, even if that quote was later closed. This does not by itself mean
    /// the point is currently inside a quoted region.
    pub found_quote: bool,
    /// Key.
    pub key: Vec<u8>,
    /// Completion type.
    pub completion_type: CompletionType,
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
    /// Symbolic link.
    Symlink {
        /// Whether directory insertion and listing rules apply to this link.
        to_directory: bool,
    },
    /// Non-executable regular file.
    RegularFile,
    /// Executable regular file.
    Executable,
    /// Named pipe.
    Fifo,
    /// Socket.
    Socket,
    /// Other kind without a type marker or color class.
    Other,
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
/// replacement and display text.
pub struct CompletionCandidate {
    /// Replacement.
    pub replacement: Vec<u8>,
    /// Display.
    pub display: Option<String>,
    filename: Option<CandidateFilename>,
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
    /// Candidate with replacement and optional display text.
    pub fn new(replacement: Vec<u8>, display: Option<String>) -> Self {
        Self {
            replacement,
            display,
            filename: None,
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

    /// Replace the display text. Filename metadata is retained because only
    /// the display spelling changed.
    pub fn set_display(&mut self, display: Option<String>) {
        self.display = display;
    }

    /// Replace the replacement bytes. Owned filename metadata is dropped
    /// because the stored original spelling no longer applies; later lookups
    /// fail closed to spelling-based filesystem rules.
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
    /// [`crate::Hooks::filename_quote_characters`] still apply only to filenames.
    pub fullquote: bool,
    /// Disable default filename quoting unless `fullquote` is set.
    pub noquote: bool,
    /// Nosort.
    pub nosort: bool,
    /// Preserve duplicate replacement candidates instead of keeping only the
    /// first candidate for each replacement after sorting. False (the default)
    /// keeps the existing first-occurrence behavior.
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
