use crate::completion::{
    CompletionCandidate, CompletionContext, CompletionFileKind, CompletionResponse,
    SymlinkTargetKind,
};
use crate::editor::{Editor, ReadlineError};
use crate::hooks::{HookEditor, Hooks};
use crate::locale::LocaleLowercase;
use crate::path_bytes::path_from_bytes;
use crate::path_bytes::{os_bytes, os_bytes_owned};
use crate::state::EditorState;
use crate::terminal::TerminalIo;
use crate::variables::Variables;
use history::HistoryBackend;
use std::borrow::Cow;
use std::fs;
#[cfg(all(test, unix))]
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

mod color;
mod ls_colors;
mod matching;
pub(super) use color::filename_ls_color_code_from_spec;
#[cfg(test)]
pub(crate) use color::ls_color_code_from_spec;
#[cfg(test)]
use color::{
    filename_ls_color_code, ls_color_regular_file_code, ls_color_suffix_code, ls_color_type_code,
};
#[cfg(test)]
use ls_colors::ls_color_spec_is_valid;
pub(super) use ls_colors::{LsColorSpec, ls_color_value_decode};
#[cfg(test)]
pub(crate) use matching::glob_match_bytes;
pub(crate) use matching::{glob_match, glob_match_filename_bytes};

pub(super) struct DirectoryCompletion {
    pub(super) append_slash: bool,
}

/// Per-row default-kind cache for a completion listing. Alternate stat paths
/// bypass it, and only a prior directory-mark check populates it.
#[derive(Default)]
pub(super) struct FilenameStatCache(Option<(PathBuf, CompletionFileKind)>);

impl FilenameStatCache {
    fn get(&self, path: &Path) -> Option<CompletionFileKind> {
        self.0
            .as_ref()
            .and_then(|(cached_path, kind)| (cached_path == path).then_some(*kind))
    }

    fn read_or_insert(&mut self, path: &Path) -> CompletionFileKind {
        if let Some(kind) = self.get(path) {
            return kind;
        }
        let kind = CompletionFileKind::read(path);
        self.0 = Some((path.to_path_buf(), kind));
        kind
    }
}

pub(super) struct FilenameListingContext<'a> {
    pub(super) mark_directories_override: Option<bool>,
    pub(super) stat_cache: Option<&'a mut FilenameStatCache>,
}

#[derive(Clone, Debug)]
pub(crate) enum FilenameMetadata {
    Annotated(CompletionFileKind),
    Filesystem {
        /// Original entry path retained for filesystem coloring.
        path: PathBuf,
        /// Cached only when `rewrite_filename_entry` kept the basename.
        /// Rewritten basenames are classified from their visible spelling.
        kind: Option<CompletionFileKind>,
    },
}

impl FilenameMetadata {
    pub(crate) fn is_basename_rewritten(&self) -> bool {
        matches!(self, Self::Filesystem { kind: None, .. })
    }
}

impl CompletionCandidate {
    /// Candidate with an application-supplied file kind, independent of the
    /// host filesystem. The kind applies when
    /// [`super::CompletionOptions::filenames`] is enabled and the replacement
    /// bytes match the annotated spelling.
    pub fn with_file_kind(
        replacement: Vec<u8>,
        display: Option<String>,
        kind: CompletionFileKind,
    ) -> Self {
        Self::filename_candidate(replacement, display, FilenameMetadata::Annotated(kind))
    }

    /// Shorthand for [`Self::with_file_kind`] with [`CompletionFileKind::Directory`].
    /// The replacement need not include a trailing slash.
    pub fn directory(replacement: Vec<u8>, display: Option<String>) -> Self {
        Self::with_file_kind(replacement, display, CompletionFileKind::Directory)
    }

    fn filename_candidate(
        replacement: Vec<u8>,
        display: Option<String>,
        metadata: FilenameMetadata,
    ) -> Self {
        // Application display text (including `with_file_kind`/`directory`
        // kinds): never rendered, so listing escapes it again.
        Self {
            filename: Some(super::CandidateFilename {
                original: replacement.clone(),
                metadata,
            }),
            replacement,
            display,
            display_rendered: false,
        }
    }

    /// Built-in labels already contain escaped raw-byte markers.
    fn rendered_filename_candidate(
        replacement: Vec<u8>,
        display: Option<String>,
        metadata: Option<FilenameMetadata>,
    ) -> Self {
        let mut row = match metadata {
            Some(metadata) => Self::filename_candidate(replacement, display, metadata),
            None => Self::new(replacement, display),
        };
        row.display_rendered = true;
        row
    }

    /// Filename metadata owned by this row, if the hook left the
    /// replacement spelling untouched. Display-only edits retain it; any
    /// replacement change (including in-place byte edits or whole-row
    /// replacement) fails closed to spelling-based filesystem rules.
    pub(crate) fn filename_metadata(&self) -> Option<&FilenameMetadata> {
        let state = self.filename.as_ref()?;
        (self.replacement == state.original).then_some(&state.metadata)
    }
}

impl CompletionFileKind {
    fn read(path: &Path) -> Self {
        path.symlink_metadata().map_or(Self::Other, |metadata| {
            Self::from_metadata(path, &metadata, || path.is_dir())
        })
    }

    fn from_metadata(
        path: &Path,
        metadata: &fs::Metadata,
        to_directory: impl FnOnce() -> bool,
    ) -> Self {
        if metadata.is_dir() {
            return Self::Directory;
        }
        if metadata.is_symlink() {
            return Self::Symlink {
                to_directory: to_directory(),
            };
        }
        if metadata.is_file() {
            return if filesystem_file_is_executable(path, metadata) {
                Self::Executable
            } else {
                Self::RegularFile
            };
        }
        Self::from_special_file_type(metadata.file_type())
    }

    #[cfg(unix)]
    fn from_special_file_type(file_type: fs::FileType) -> Self {
        use std::os::unix::fs::FileTypeExt;
        if file_type.is_socket() {
            Self::Socket
        } else if file_type.is_fifo() {
            Self::Fifo
        } else if file_type.is_char_device() {
            Self::CharacterDevice
        } else if file_type.is_block_device() {
            Self::BlockDevice
        } else {
            Self::Other
        }
    }

    #[cfg(not(unix))]
    fn from_special_file_type(_file_type: fs::FileType) -> Self {
        Self::Other
    }

    fn visible_stats_marker(self) -> Option<char> {
        match self {
            Self::Directory => Some('/'),
            Self::Symlink { .. } | Self::SymlinkWithTarget { .. } => Some('@'),
            Self::Executable => Some('*'),
            Self::Fifo => Some('|'),
            Self::Socket => Some('='),
            Self::CharacterDevice => Some('%'),
            Self::BlockDevice => Some('#'),
            Self::RegularFile | Self::Other => None,
        }
    }

    fn color_class(self) -> Option<&'static str> {
        match self {
            Self::Directory => Some("di"),
            Self::Symlink { .. } | Self::SymlinkWithTarget { .. } => Some("ln"),
            Self::Executable => Some("ex"),
            Self::RegularFile => Some("fi"),
            Self::Fifo => Some("pi"),
            Self::Socket => Some("so"),
            Self::CharacterDevice => Some("cd"),
            Self::BlockDevice => Some("bd"),
            Self::Other => None,
        }
    }

    fn is_directory(self) -> bool {
        matches!(
            self,
            Self::Directory
                | Self::Symlink { to_directory: true }
                | Self::SymlinkWithTarget {
                    target: SymlinkTargetKind::Directory,
                }
        )
    }

    fn directory(
        self,
        opts: &FilenameOptions,
        mark_directories_override: Option<bool>,
    ) -> Option<DirectoryCompletion> {
        let effective_mark = mark_directories_override.unwrap_or(opts.mark_directories);
        let append_slash = if self == Self::Directory {
            effective_mark
        } else {
            effective_mark && opts.mark_symlinked_directories
        };
        self.is_directory()
            .then_some(DirectoryCompletion { append_slash })
    }

    fn listing_marks_directory(
        self,
        opts: &FilenameOptions,
        mark_directories_override: Option<bool>,
    ) -> bool {
        self.is_directory() && mark_directories_override.unwrap_or(opts.mark_directories)
    }
}

impl SymlinkTargetKind {
    fn color_class(self) -> &'static str {
        match self {
            Self::Directory => "di",
            Self::Executable => "ex",
            Self::RegularFile => "fi",
            Self::Fifo => "pi",
            Self::Socket => "so",
            Self::CharacterDevice => "cd",
            Self::BlockDevice => "bd",
            Self::Missing => "or",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct FilenameOptions {
    pub(crate) ignore_case: bool,
    pub(crate) map_case: bool,
    pub(crate) mark_directories: bool,
    pub(crate) mark_symlinked_directories: bool,
    pub(crate) match_hidden_files: bool,
    pub(crate) expand_tilde: bool,
    utf8_locale: bool,
    lc_ctype: Option<String>,
}

impl FilenameOptions {
    pub(crate) fn from_variables(variables: &Variables) -> Self {
        Self {
            ignore_case: variables.is_on("completion-ignore-case"),
            map_case: variables.is_on("completion-map-case"),
            mark_directories: variables.is_on("mark-directories"),
            mark_symlinked_directories: variables.is_on("mark-symlinked-directories"),
            match_hidden_files: variables.is_on("match-hidden-files"),
            expand_tilde: variables.is_on("expand-tilde"),
            utf8_locale: variables.utf8_locale(),
            lc_ctype: variables.lc_ctype().map(str::to_owned),
        }
    }
}

#[cfg(test)]
pub(crate) fn complete_filenames_bytes(
    word: &[u8],
    opts: &FilenameOptions,
    hooks: &mut impl Hooks,
) -> CompletionResponse {
    test_filename_matches(word, opts, hooks, false)
}

#[cfg(test)]
pub(crate) fn complete_directories_bytes(
    word: &[u8],
    opts: &FilenameOptions,
) -> CompletionResponse {
    test_filename_matches(word, opts, &mut (), true)
}

#[cfg(test)]
fn test_filename_matches(
    word: &[u8],
    opts: &FilenameOptions,
    hooks: &mut impl Hooks,
    directories_only: bool,
) -> CompletionResponse {
    let config = crate::Config {
        inputrc_path: crate::InputrcPath::Disabled,
        ..crate::Config::default()
    };
    let mut editor = Editor::new(
        config,
        crate::editor::MemoryTerminal::default(),
        history::History::new(),
    );
    let mut state = EditorState::new(crate::Prompt::new(""), Some(word.to_vec()));
    editor
        .match_filenames_batched(&mut state, word, word, None, opts, hooks, directories_only)
        .expect("filename completion failed")
        .expect("unexpected cancellation by a filename hook")
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    /// Filesystem enumeration with each filename rewrite in its own hook batch.
    /// A queued edit is judged by its replay outcome: only a batch that
    /// actually edits the draft cancels the pass. A queued no-op (such as an
    /// undo with an empty undo list) replays as unedited and keeps the
    /// remaining rewrites and entries.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn match_filenames_batched(
        &mut self,
        state: &mut EditorState,
        word: &[u8],
        display_word_source: &[u8],
        context: Option<&CompletionContext>,
        opts: &FilenameOptions,
        hooks: &mut impl Hooks,
        directories_only: bool,
    ) -> Result<Option<CompletionResponse>, ReadlineError> {
        let tilde_context = context.map_or(LeadingTildeContext::Unquoted, leading_tilde_context);
        if word.starts_with(b"~/") && tilde_context == LeadingTildeContext::Escaped {
            return Ok(Some(filenames_response(Vec::new())));
        }
        let rewritten_lookup = word != display_word_source;
        let lookup_word = expand_filename_lookup_word(word, tilde_context);
        let display_word = if opts.expand_tilde || tilde_context == LeadingTildeContext::Quoted {
            if !rewritten_lookup {
                Cow::Borrowed(lookup_word.as_ref())
            } else {
                expand_filename_lookup_word(display_word_source, tilde_context)
            }
        } else {
            Cow::Borrowed(display_word_source)
        };
        let (dir_bytes, prefix_raw, _) = split_word_path_bytes(&lookup_word);
        let (_, _, display_dir) = split_word_path_bytes(display_word.as_ref());
        let (rewritten_directory, directory_edited) =
            self.completion_hook(state, hooks, |hooks, editor| {
                hooks.rewrite_filename_directory(dir_bytes, editor)
            })?;
        if directory_edited {
            return Ok(None);
        }
        let lookup_directory = rewritten_directory.as_deref().unwrap_or(dir_bytes);
        let Some(dir) = path_from_bytes(lookup_directory) else {
            return Ok(Some(filenames_response(Vec::new())));
        };
        let (rewritten_display, display_edited) =
            self.completion_hook(state, hooks, |hooks, editor| {
                hooks.rewrite_filename_display_directory(display_dir, editor)
            })?;
        if display_edited {
            return Ok(None);
        }
        let output_dir = rewritten_display.as_deref().unwrap_or(display_dir);
        let has_display_dir = !display_dir.is_empty() || !output_dir.is_empty();
        let preserve_metadata =
            rewritten_lookup || lookup_directory != dir_bytes || output_dir != display_dir;
        let locale_lowercase = opts.lowercase_locale();
        let Ok(entries) = fs::read_dir(dir) else {
            return Ok(Some(filenames_response(Vec::new())));
        };
        let (rewritten_prefix, prefix_edited) =
            self.completion_hook(state, hooks, |hooks, editor| {
                hooks.rewrite_filename_prefix(prefix_raw, editor)
            })?;
        if prefix_edited {
            return Ok(None);
        }
        let prefix = rewritten_prefix.as_deref().unwrap_or(prefix_raw);
        let mut candidates = Vec::new();
        let mut directory_candidate_count = 0;
        {
            // Keep only the current basename while each hook runs instead of
            // retaining every directory entry until matching is complete.
            for (os_name, entry) in entries
                .flatten()
                .map(|entry| (entry.file_name(), Some(entry)))
                .chain([".", ".."].map(|name| (name.into(), None)))
            {
                let (row, entry_edited) = self.completion_hook(state, hooks, |hooks, editor| {
                    let original = os_bytes(&os_name)?;
                    let rewritten = hooks.rewrite_filename_entry(original, editor);
                    let name = rewritten.as_deref().unwrap_or(original);
                    if (name.first() == Some(&b'.')
                        && !opts.match_hidden_files
                        && prefix.first() != Some(&b'.'))
                        || (prefix.is_empty() && matches!(name, b"." | b".."))
                        || !(name.starts_with(prefix)
                            || opts.matches_folded_prefix(name, prefix, locale_lowercase.as_ref()))
                    {
                        return None;
                    }
                    let alias = name != original;
                    let (mut is_directory, metadata) = if preserve_metadata && !alias {
                        let path = dir.join(&os_name);
                        let kind = CompletionFileKind::read(&path);
                        (
                            kind.is_directory(),
                            Some(FilenameMetadata::Filesystem {
                                path,
                                kind: Some(kind),
                            }),
                        )
                    } else {
                        // Rewritten basenames have no reusable kind: classify
                        // their visible spelling below. Enumeration normally
                        // gives us the original entry's directory bit without
                        // another filesystem call.
                        let alias_path = alias.then(|| dir.join(&os_name));
                        let directory = match entry.and_then(|entry| entry.file_type().ok()) {
                            Some(ty) if !ty.is_symlink() => ty.is_dir(),
                            _ => alias_path
                                .as_deref()
                                .map_or_else(|| dir.join(&os_name).is_dir(), Path::is_dir),
                        };
                        let metadata = alias_path
                            .map(|path| FilenameMetadata::Filesystem { path, kind: None });
                        (directory, metadata)
                    };
                    if directories_only && !is_directory {
                        return None;
                    }
                    let replacement = join_display_dir(output_dir, name);
                    // The replacement already carries the output directory.
                    // Only aliases need a fresh lookup absent a stat override.
                    if (opts.mark_directories || alias)
                        && let Some(kind) = filename_stat_kind(
                            &[],
                            &replacement,
                            metadata.as_ref(),
                            hooks,
                            editor,
                            None,
                            |path, _| path.filter(|_| alias).map(CompletionFileKind::read),
                        )
                    {
                        is_directory = kind.is_directory();
                    }
                    let display = (is_directory || has_display_dir).then(|| {
                        let mut label = filename_display_name(name);
                        if is_directory && opts.mark_directories {
                            label.push('/');
                        }
                        label
                    });
                    let candidate = CompletionCandidate::rendered_filename_candidate(
                        replacement,
                        display,
                        metadata,
                    );
                    Some((candidate, is_directory))
                })?;
                if entry_edited {
                    return Ok(None);
                }
                if let Some((candidate, is_directory)) = row {
                    directory_candidate_count += usize::from(is_directory);
                    candidates.push(candidate);
                }
            }
        }
        let mut response = filenames_response(candidates);
        response.options.nospace = directory_candidate_count == 1 && response.candidates.len() == 1;
        Ok(Some(response))
    }
}

fn expand_filename_lookup_word(word: &[u8], tilde_context: LeadingTildeContext) -> Cow<'_, [u8]> {
    // Bash leaves slashless tilde words alone during filename completion.
    if tilde_context == LeadingTildeContext::Escaped
        || !word.starts_with(b"~")
        || !word.contains(&b'/')
    {
        return Cow::Borrowed(word);
    }
    let Some(mut expanded) = expand_tilde_word_bytes(word) else {
        return Cow::Borrowed(word);
    };
    // Retain the final slash of `~user/` without changing generic expansion.
    if !word.starts_with(b"~/") && word.ends_with(b"/") && !expanded.ends_with(b"/") {
        expanded.push(b'/');
    }
    Cow::Owned(expanded)
}

pub(crate) fn filenames_response(candidates: Vec<CompletionCandidate>) -> CompletionResponse {
    CompletionResponse {
        candidates,
        options: crate::completion::CompletionOptions {
            filenames: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

pub(crate) fn filename_matches_response(matches: Vec<Vec<u8>>) -> CompletionResponse {
    filenames_response(
        matches
            .into_iter()
            .map(CompletionCandidate::plain)
            .collect(),
    )
}

fn is_path_separator(byte: u8) -> bool {
    byte == b'/' || (cfg!(windows) && byte == b'\\')
}

pub(crate) fn split_word_path_bytes(word: &[u8]) -> (&[u8], &[u8], &[u8]) {
    if let Some(pos) = word.iter().rposition(|byte| is_path_separator(*byte)) {
        let prefix = &word[pos + 1..];
        // Keep the separator in the lookup word for a Windows drive root
        // (`C:\` is a root, `C:` the drive's current directory), for a
        // leading root separator, and when the word itself ends with one.
        let dir_end = if cfg!(windows) || pos == 0 || prefix.is_empty() {
            pos + 1
        } else {
            pos
        };
        return (&word[..dir_end], prefix, &word[..=pos]);
    }
    if cfg!(windows) && word.len() >= 2 && word[0].is_ascii_alphabetic() && word[1] == b':' {
        // No separator: look up the drive's current directory, not its root,
        // and retain the drive designator without inserting a separator.
        return (&word[..2], &word[2..], &word[..2]);
    }
    (b".", word, &[])
}

pub(crate) fn join_display_dir(display_dir: &[u8], name: &[u8]) -> Vec<u8> {
    let mut replacement = Vec::with_capacity(display_dir.len() + name.len());
    replacement.extend_from_slice(display_dir);
    replacement.extend_from_slice(name);
    replacement
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LeadingTildeContext {
    Unquoted,
    Quoted,
    Escaped,
}

fn leading_tilde_context(context: &CompletionContext) -> LeadingTildeContext {
    let Some(raw_word) = context.line.get(context.word_start..context.word_end) else {
        return LeadingTildeContext::Unquoted;
    };
    let escaped_word = raw_word.strip_prefix(b"\"").unwrap_or(raw_word);
    if escaped_word
        .strip_prefix(b"\\~")
        .is_some_and(|rest| rest.contains(&b'/'))
    {
        return LeadingTildeContext::Escaped;
    }
    let quoted_word = raw_word
        .strip_prefix(b"$'")
        .or_else(|| raw_word.strip_prefix(b"'"))
        .or_else(|| raw_word.strip_prefix(b"\""));
    if quoted_word.is_some_and(|word| word.starts_with(b"~/") || is_named_user_tilde_path(word)) {
        return LeadingTildeContext::Quoted;
    }
    LeadingTildeContext::Unquoted
}

pub(crate) fn is_executable_file(path: &Path, pathext: Option<&std::ffi::OsStr>) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        let _ = pathext;
        metadata_is_executable(&metadata)
    }
    #[cfg(windows)]
    {
        metadata.is_file() && windows_path_extension_is_executable(path, pathext)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pathext;
        metadata.is_file()
    }
}

fn filesystem_file_is_executable(path: &Path, metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        const READLINE_VISIBLE_STATS_EXTENSIONS: &str = ".EXE;.CMD;.BAT;.COM";
        let _ = metadata;
        // GNU Readline's Windows visible-stats marker uses a fixed extension
        // list, not the caller's PATH-search PATHEXT setting.
        windows_path_extension_is_executable(
            path,
            Some(std::ffi::OsStr::new(READLINE_VISIBLE_STATS_EXTENSIONS)),
        )
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        metadata_is_executable(metadata)
    }
}

fn metadata_is_executable(metadata: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

#[cfg(any(windows, test))]
fn windows_path_extension_is_executable(path: &Path, pathext: Option<&std::ffi::OsStr>) -> bool {
    const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";
    let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
        return false;
    };
    let extensions = match pathext {
        Some(pathext) => {
            let Some(pathext) = pathext.to_str() else {
                return false;
            };
            pathext
        }
        None => DEFAULT_PATHEXT,
    };
    extensions.split(';').any(|candidate| {
        candidate
            .trim()
            .trim_start_matches('.')
            .eq_ignore_ascii_case(extension)
    })
}

fn filename_stat_kind(
    word: &[u8],
    replacement: &[u8],
    metadata: Option<&FilenameMetadata>,
    hooks: &mut dyn Hooks,
    editor: &mut HookEditor,
    cache: Option<&mut FilenameStatCache>,
    default_kind: impl FnOnce(
        Option<&Path>,
        Option<&mut FilenameStatCache>,
    ) -> Option<CompletionFileKind>,
) -> Option<CompletionFileKind> {
    let (cached_kind, word) = match metadata {
        Some(FilenameMetadata::Annotated(kind)) => return Some(*kind),
        // Built-in rows already include the full output prefix, even if it
        // was rewritten to be empty. Do not put the typed directory back.
        // A rewritten basename (alias) has no cached kind: it falls back to
        // the visible spelling so GNU Readline 8.3-p6 and Sushline both
        // treat a missing alias as a non-directory.
        Some(FilenameMetadata::Filesystem { kind, .. }) => (*kind, &[][..]),
        None => (None, word),
    };
    let path = completion_replacement_path(word, replacement);
    if let Some(bytes) = path.as_deref().and_then(|path| os_bytes(path.as_os_str()))
        && let Some(alternate) = hooks.rewrite_filename_stat_path(bytes, editor)
    {
        return Some(CompletionFileKind::read(path_from_bytes(&alternate)?));
    }
    cached_kind.or_else(|| default_kind(path.as_deref(), cache))
}

fn filename_kind(
    word: &[u8],
    replacement: &[u8],
    metadata: Option<&FilenameMetadata>,
    hooks: &mut impl Hooks,
    editor: &mut HookEditor,
    cache: Option<&mut FilenameStatCache>,
) -> Option<CompletionFileKind> {
    filename_stat_kind(
        word,
        replacement,
        metadata,
        hooks,
        editor,
        cache,
        |path, cache| {
            let path = path?;
            Some(match cache {
                Some(cache) => cache.read_or_insert(path),
                None => CompletionFileKind::read(path),
            })
        },
    )
}

pub(super) fn filename_directory_completion(
    word: &[u8],
    replacement: &[u8],
    opts: &FilenameOptions,
    metadata: Option<&FilenameMetadata>,
    hooks: &mut impl Hooks,
    mark_directories_override: Option<bool>,
    editor: &mut HookEditor,
) -> Option<DirectoryCompletion> {
    filename_kind(word, replacement, metadata, hooks, editor, None)?
        .directory(opts, mark_directories_override)
}

pub(super) fn filename_listing_marks_directory(
    word: &[u8],
    replacement: &[u8],
    opts: &FilenameOptions,
    metadata: Option<&FilenameMetadata>,
    hooks: &mut impl Hooks,
    editor: &mut HookEditor,
    context: FilenameListingContext<'_>,
) -> bool {
    filename_kind(
        word,
        replacement,
        metadata,
        hooks,
        editor,
        context.stat_cache,
    )
    .is_some_and(|kind| kind.listing_marks_directory(opts, context.mark_directories_override))
}

pub(super) fn cached_filename_listing_marks_directory(
    metadata: &FilenameMetadata,
    opts: &FilenameOptions,
    mark_directories_override: Option<bool>,
) -> bool {
    let kind = match metadata {
        FilenameMetadata::Annotated(kind) => *kind,
        FilenameMetadata::Filesystem {
            kind: Some(kind), ..
        } => *kind,
        FilenameMetadata::Filesystem { kind: None, .. } => return false,
    };
    kind.listing_marks_directory(opts, mark_directories_override)
}

pub(crate) fn filename_visible_stats_marker(
    word: &[u8],
    replacement: &[u8],
    metadata: Option<&FilenameMetadata>,
    hooks: &mut impl Hooks,
    editor: &mut HookEditor,
) -> Option<char> {
    filename_visible_stats_marker_with_cache(word, replacement, metadata, hooks, editor, None)
}

pub(super) fn filename_visible_stats_marker_with_cache(
    word: &[u8],
    replacement: &[u8],
    metadata: Option<&FilenameMetadata>,
    hooks: &mut impl Hooks,
    editor: &mut HookEditor,
    cache: Option<&mut FilenameStatCache>,
) -> Option<char> {
    filename_stat_kind(
        word,
        replacement,
        metadata,
        hooks,
        editor,
        cache,
        |_, cache| {
            // Only the hook uses the typed directory. By default visible stats
            // stat the replacement itself, ignoring any trailing slashes.
            let end = replacement
                .iter()
                .rposition(|byte| *byte != b'/')
                .map_or(0, |pos| pos + 1);
            let expanded = expand_tilde_bytes(&replacement[..end]);
            let path = path_from_bytes(&expanded)?;
            Some(match cache {
                Some(cache) => cache
                    .get(path)
                    .unwrap_or_else(|| CompletionFileKind::read(path)),
                None => CompletionFileKind::read(path),
            })
        },
    )?
    .visible_stats_marker()
}

pub(super) fn escape_filename_control_bytes(mut bytes: &[u8], mut emit: impl FnMut(&[u8])) {
    while let Some(i) = bytes.iter().position(u8::is_ascii_control) {
        emit(&bytes[..i]);
        emit(&[b'^', bytes[i] ^ 0x40]);
        bytes = &bytes[i + 1..];
    }
    emit(bytes);
}

pub(super) fn filename_display_name(replacement: &[u8]) -> String {
    let without_trailing_slashes = replacement
        .iter()
        .rposition(|byte| !is_path_separator(*byte))
        .map(|idx| &replacement[..=idx])
        .unwrap_or(replacement);
    let name = without_trailing_slashes
        .iter()
        .rposition(|byte| is_path_separator(*byte))
        .map(|idx| &without_trailing_slashes[idx + 1..])
        .unwrap_or(without_trailing_slashes);
    // GNU `fnprint` lists control bytes as caret notation (`^[` for ESC,
    // `^?` for DEL) so the listing stays inert text. Use the same byte
    // escaping for export records while leaving replacement bytes untouched.
    let mut out = String::with_capacity(name.len());
    escape_filename_control_bytes(name, |chunk| {
        crate::buffer::append_bytes_lossless(&mut out, chunk)
    });
    out
}

fn completion_replacement_path<'a>(word: &[u8], replacement: &'a [u8]) -> Option<Cow<'a, Path>> {
    let replacement = expand_tilde_bytes(replacement);
    let path = match &replacement {
        Cow::Borrowed(bytes) => Cow::Borrowed(path_from_bytes(bytes)?),
        Cow::Owned(bytes) => Cow::Owned(path_from_bytes(bytes)?.to_owned()),
    };
    // Only a basename with a typed parent needs the local directory check.
    if !word.is_empty()
        && !replacement.iter().any(|byte| is_path_separator(*byte))
        && let Some(pos) = word.iter().rposition(|byte| is_path_separator(*byte))
        && !path.is_dir()
    {
        let mut joined = expand_tilde_bytes(&word[..=pos]).into_owned();
        joined.extend_from_slice(&replacement);
        return Some(Cow::Owned(path_from_bytes(&joined)?.to_owned()));
    }
    Some(path)
}

pub(crate) fn is_named_user_tilde_path(word: &[u8]) -> bool {
    word.strip_prefix(b"~")
        .and_then(|rest| rest.iter().position(|byte| *byte == b'/'))
        .is_some_and(|slash| slash > 0)
}

fn expand_tilde_bytes(line: &[u8]) -> Cow<'_, [u8]> {
    if line.starts_with(b"~")
        && let Some(expanded) = expand_tilde_word_bytes(line)
    {
        return Cow::Owned(expanded);
    }
    Cow::Borrowed(line)
}

fn current_shell_directory_bytes() -> Option<Vec<u8>> {
    let current_directory = std::env::current_dir().ok()?;
    let pwd = std::env::var_os("PWD");
    current_directory_bytes_for_pwd(pwd.as_deref(), &current_directory)
}

fn current_directory_bytes_for_pwd(
    pwd: Option<&std::ffi::OsStr>,
    current_directory: &Path,
) -> Option<Vec<u8>> {
    let current_bytes = os_bytes_owned(current_directory.as_os_str())?;
    if let Some(pwd) = pwd {
        let pwd_path = Path::new(pwd);
        if pwd_path.is_absolute()
            && let Ok(canonical_pwd) = pwd_path.canonicalize()
            && current_directory
                .canonicalize()
                .is_ok_and(|canonical_current| canonical_current == canonical_pwd)
            && let Some(pwd_bytes) = os_bytes_owned(pwd)
        {
            return Some(pwd_bytes);
        }
    }
    Some(current_bytes)
}

fn expand_tilde_word_bytes(word: &[u8]) -> Option<Vec<u8>> {
    expand_tilde_word_bytes_with_home(
        word,
        crate::home::env_home().as_deref(),
        crate::home::passwd_home_dir,
    )
}

fn expand_tilde_word_bytes_with_home(
    word: &[u8],
    home: Option<&std::ffi::OsStr>,
    lookup_home: impl FnOnce(Option<&[u8]>) -> Option<std::ffi::OsString>,
) -> Option<Vec<u8>> {
    let rest = word.strip_prefix(b"~")?;
    let (head, suffix) = match rest.iter().position(|byte| *byte == b'/') {
        Some(pos) => (&rest[..pos], Some(&rest[pos + 1..])),
        None => (rest, None),
    };
    // `~+` resolves from a valid shell PWD, preserving its logical spelling;
    // `~-` uses OLDPWD without validating it against the current directory.
    let mut expanded = match head {
        b"" => crate::home::resolve(home, None, lookup_home)
            .and_then(|home| os_bytes_owned(home.as_os_str()))?,
        b"+" if suffix.is_some() => current_shell_directory_bytes()?,
        b"-" if suffix.is_some() => {
            std::env::var_os("OLDPWD").and_then(|directory| os_bytes_owned(&directory))?
        }
        user => crate::home::resolve(home, Some(user), lookup_home)
            .and_then(|home| os_bytes_owned(home.as_os_str()))?,
    };
    if let Some(suffix) = suffix {
        // `~/` always keeps its separator, `~+`/`~-` add one only when the
        // base lacks it, and `~user/` keeps generic expansion's empty suffix.
        let needs_separator = match head {
            b"+" | b"-" => !expanded.ends_with(b"/"),
            b"" => true,
            _ => !suffix.is_empty(),
        };
        if needs_separator {
            expanded.push(b'/');
        }
        expanded.extend_from_slice(suffix);
    }
    Some(expanded)
}

#[cfg(test)]
mod color_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_command_extensions_follow_pathext_case_insensitively() {
        let extensions = std::ffi::OsStr::new(".EXE;.cmd;.PS1");
        assert!(windows_path_extension_is_executable(
            Path::new("tool.exe"),
            Some(extensions)
        ));
        assert!(windows_path_extension_is_executable(
            Path::new("script.PS1"),
            Some(extensions)
        ));
        assert!(!windows_path_extension_is_executable(
            Path::new("notes.txt"),
            Some(extensions)
        ));
        assert!(!windows_path_extension_is_executable(
            Path::new("extensionless"),
            Some(extensions)
        ));
    }

    #[test]
    fn windows_command_extensions_default_only_when_pathext_is_unset() {
        for path in ["tool.EXE", "script.cmd", "batch.BAT", "command.com"] {
            assert!(windows_path_extension_is_executable(Path::new(path), None));
        }
        assert!(!windows_path_extension_is_executable(
            Path::new("notes.txt"),
            None
        ));
        assert!(!windows_path_extension_is_executable(
            Path::new("tool.exe"),
            Some(std::ffi::OsStr::new(""))
        ));
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_colored_stats_use_readline_executable_extensions() {
        let root = tempfile::tempdir().expect("colored-stats fixture");
        let spec = "fi=31:ex=32";
        for (name, expected) in [
            ("tool.EXE", "32"),
            ("notes.txt", "31"),
            ("script.ps1", "31"),
        ] {
            let path = root.path().join(name);
            fs::write(&path, b"").expect("write colored-stats fixture");
            let replacement = os_bytes_owned(path.as_os_str()).expect("path bytes");
            assert_eq!(
                filename_ls_color_code(b"", &replacement, None, spec).as_deref(),
                Some(expected),
                "{name}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_visible_stats_mark_only_readline_executable_extensions() {
        let root = tempfile::tempdir().expect("visible-stats fixture");
        for (name, expected) in [
            ("tool.EXE", Some('*')),
            ("script.cmd", Some('*')),
            ("batch.BAT", Some('*')),
            ("command.com", Some('*')),
            ("notes.txt", None),
            ("script.ps1", None),
            ("extensionless", None),
        ] {
            let path = root.path().join(name);
            fs::write(&path, b"").expect("write visible-stats fixture");
            assert_eq!(
                CompletionFileKind::read(&path).visible_stats_marker(),
                expected,
                "{name}"
            );
        }
    }

    #[test]
    fn tilde_filename_uses_current_uid_when_home_is_unset() {
        for (word, expected) in [
            (b"~".as_slice(), b"/synthetic-home/".as_slice()),
            (b"~/", b"/synthetic-home//"),
            (b"~/child/", b"/synthetic-home//child/"),
        ] {
            assert_eq!(
                expand_tilde_word_bytes_with_home(word, None, |user| {
                    assert_eq!(user, None);
                    Some(std::ffi::OsString::from("/synthetic-home/"))
                }),
                Some(expected.to_vec()),
            );
            assert_eq!(
                expand_tilde_word_bytes_with_home(word, None, |_| None),
                None
            );
        }
    }

    #[test]
    fn tilde_filename_named_lookup_preserves_existing_suffix_rules() {
        for (word, expected) in [
            (b"~synthetic-user".as_slice(), b"/nss-home".as_slice()),
            (b"~synthetic-user/", b"/nss-home"),
            (b"~synthetic-user/child/", b"/nss-home/child/"),
        ] {
            assert_eq!(
                expand_tilde_word_bytes_with_home(
                    word,
                    Some(std::ffi::OsStr::new("/ignored")),
                    |user| {
                        assert_eq!(user, Some(b"synthetic-user".as_slice()));
                        Some(std::ffi::OsString::from("/nss-home"))
                    }
                ),
                Some(expected.to_vec()),
            );
            assert_eq!(
                expand_tilde_word_bytes_with_home(word, None, |_| None),
                None
            );
        }
    }

    fn test_options() -> FilenameOptions {
        FilenameOptions {
            ignore_case: false,
            map_case: false,
            mark_directories: true,
            mark_symlinked_directories: true,
            match_hidden_files: true,
            expand_tilde: false,
            utf8_locale: false,
            lc_ctype: None,
        }
    }

    #[test]
    fn rewritten_filename_entries_classify_the_visible_alias() {
        let dir = tempfile::tempdir().expect("alias fixture");
        fs::create_dir(dir.path().join("source-dir")).expect("source directory");
        fs::write(dir.path().join("source-file"), b"").expect("source file");
        fs::create_dir(dir.path().join("visible-dir")).expect("visible directory");
        struct Rewrite;
        impl Hooks for Rewrite {
            fn rewrite_filename_entry(
                &mut self,
                name: &[u8],
                _editor: &mut crate::hooks::HookEditor<'_>,
            ) -> Option<Vec<u8>> {
                match name {
                    b"source-dir" => Some(b"missing-dir".to_vec()),
                    b"source-file" => Some(b"visible-dir".to_vec()),
                    b"visible-dir" => Some(b"not-visible".to_vec()),
                    _ => None,
                }
            }
        }
        let mut hooks = Rewrite;
        let opts = test_options();
        for (prefix, alias, is_directory) in [
            (b"miss".as_slice(), "missing-dir", false),
            (b"vis", "visible-dir", true),
        ] {
            let mut word = os_bytes_owned(dir.path().as_os_str()).expect("directory path bytes");
            word.push(std::path::MAIN_SEPARATOR as u8);
            word.extend_from_slice(prefix);
            let response = complete_filenames_bytes(&word, &opts, &mut hooks);
            assert_eq!(response.candidates.len(), 1);
            let candidate = &response.candidates[0];
            assert_eq!(
                candidate.replacement_bytes(),
                os_bytes_owned(dir.path().join(alias).as_os_str()).unwrap()
            );
            let metadata = candidate.filename_metadata();
            assert!(metadata.is_some_and(FilenameMetadata::is_basename_rewritten));
            let directory = crate::hooks::with_detached_hook_editor(|editor| {
                filename_directory_completion(
                    &word,
                    candidate.replacement_bytes(),
                    &opts,
                    metadata,
                    &mut (),
                    None,
                    editor,
                )
            })
            .is_some();
            assert_eq!(directory, is_directory);
            assert_eq!(response.options.nospace, is_directory);
        }
    }

    #[cfg(unix)]
    #[test]
    fn stat_path_hook_overrides_cached_default_classification() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("stat-path fixture");
        let file = dir.path().join("ordinary");
        let executable = dir.path().join("alternate");
        fs::write(&file, b"").expect("ordinary file");
        fs::write(&executable, b"").expect("alternate executable");
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))
            .expect("executable mode");
        let replacement = os_bytes_owned(file.as_os_str()).expect("file path bytes");
        let alternate = os_bytes_owned(executable.as_os_str()).expect("alternate path bytes");
        let mut cache = FilenameStatCache::default();
        let opts = test_options();
        assert!(!crate::hooks::with_detached_hook_editor(|editor| {
            filename_listing_marks_directory(
                b"",
                &replacement,
                &opts,
                None,
                &mut (),
                editor,
                FilenameListingContext {
                    mark_directories_override: None,
                    stat_cache: Some(&mut cache),
                },
            )
        }));

        struct Alternate(Vec<u8>);
        impl Hooks for Alternate {
            fn rewrite_filename_stat_path(
                &mut self,
                _path: &[u8],
                _editor: &mut crate::hooks::HookEditor<'_>,
            ) -> Option<Vec<u8>> {
                Some(self.0.clone())
            }
        }
        assert_eq!(
            crate::hooks::with_detached_hook_editor(|editor| {
                filename_visible_stats_marker_with_cache(
                    b"",
                    &replacement,
                    None,
                    &mut Alternate(alternate),
                    editor,
                    Some(&mut cache),
                )
            }),
            Some('*')
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_preserve_separators_in_lookup_and_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("nested");
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join("report.txt"), b"").unwrap();
        let native = nested.to_str().unwrap().replace('/', "\\");
        let slash = native.replace('\\', "/");
        let mixed = format!("{}/nested", dir.path().to_str().unwrap().replace('/', "\\"));
        for (parent, separator) in [(native, "\\"), (slash, "/"), (mixed, "\\")] {
            let expected = format!("{parent}{separator}report.txt").into_bytes();
            // Check both a partial basename and a trailing directory separator.
            for prefix in ["rep", ""] {
                let word = format!("{parent}{separator}{prefix}").into_bytes();
                let response = complete_filenames_bytes(&word, &test_options(), &mut ());
                assert_eq!(response.candidates.len(), 1);
                let candidate = &response.candidates[0];
                assert_eq!(candidate.replacement_bytes(), expected);
                assert_eq!(candidate.display_text(), Some("report.txt"));
                assert_eq!(filename_display_name(&expected), "report.txt");
                assert_eq!(
                    completion_replacement_path(&word, &expected).unwrap(),
                    nested.join("report.txt")
                );
                assert!(!response.options.nospace);
            }
        }
        for word in [b"C:\\rep".as_slice(), b"C:/rep"] {
            let (lookup, prefix, display) = split_word_path_bytes(word);
            assert_eq!(lookup, &word[..3]);
            assert_eq!(display, &word[..3]);
            assert_eq!(prefix, b"rep");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_split_drive_relative_designators() {
        for word in [b"C:rep".as_slice(), b"z:rep", b"C:"] {
            let (lookup, prefix, display) = split_word_path_bytes(word);
            assert_eq!(lookup, &word[..2]);
            assert_eq!(display, &word[..2]);
            assert_eq!(prefix, &word[2..]);
        }
        for word in [b"1:rep".as_slice(), b":rep", b"CC:rep", b"\xc3\xa9:rep"] {
            let (lookup, prefix, display) = split_word_path_bytes(word);
            assert_eq!(lookup, b".");
            assert_eq!(prefix, word);
            assert!(display.is_empty());
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_complete_drive_relative_names() {
        // Set only the child's CWD: other tests never observe the fixture,
        // and the parent can remove it after the child has exited.
        if std::env::var_os("SUSHLINE_DRIVE_RELATIVE_PROVIDER_CHILD").is_none() {
            let dir =
                tempfile::tempdir().unwrap_or_else(|_| panic!("create drive-relative fixture"));
            assert!(fs::write(dir.path().join("report.txt"), b"").is_ok());
            assert!(fs::create_dir(dir.path().join("folder")).is_ok());
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "completion::filename::tests::windows_paths_complete_drive_relative_names",
                    "--test-threads=1",
                ])
                .env("SUSHLINE_DRIVE_RELATIVE_PROVIDER_CHILD", "1")
                .current_dir(dir.path())
                .status()
                .expect("run drive-relative provider child");
            assert!(status.success(), "drive-relative provider child failed");
            return;
        }
        let cwd = std::env::current_dir().expect("read fixture directory");
        let cwd = cwd.to_str().expect("UTF-8 fixture directory").as_bytes();
        assert!(cwd.len() >= 3 && cwd[0].is_ascii_alphabetic() && cwd[1] == b':');
        let drive = std::str::from_utf8(&cwd[..2]).unwrap();
        let opts = test_options();
        for prefix in ["rep", ""] {
            let word = format!("{drive}{prefix}").into_bytes();
            let response = complete_filenames_bytes(&word, &opts, &mut ());
            assert_eq!(
                response.candidates.len(),
                if prefix.is_empty() { 2 } else { 1 }
            );
            let expected = format!("{drive}report.txt").into_bytes();
            assert!(
                response.candidates.iter().any(|candidate| {
                    candidate.replacement_bytes() == expected
                        && candidate.display_text() == Some("report.txt")
                }),
                "missing drive-relative file candidate"
            );
        }
        let word = format!("{drive}fo").into_bytes();
        let expected = format!("{drive}folder").into_bytes();
        let response = complete_directories_bytes(&word, &opts);
        assert_eq!(response.candidates.len(), 1);
        assert!(response.candidates[0].replacement_bytes() == expected);
        assert_eq!(response.candidates[0].display_text(), Some("folder/"));
        assert!(response.options.nospace);
        assert!(
            crate::hooks::with_detached_hook_editor(|editor| filename_directory_completion(
                &word,
                &expected,
                &opts,
                None,
                &mut (),
                None,
                editor
            ))
            .is_some()
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_reconstruct_and_mark_directories() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("folder")).unwrap();
        fs::write(dir.path().join("file.txt"), b"").unwrap();
        let parent = dir.path().to_str().unwrap().replace('/', "\\");
        let word = format!("{parent}\\fo").into_bytes();
        let expected = format!("{parent}\\folder").into_bytes();
        let mut opts = test_options();
        let response = complete_directories_bytes(&word, &opts);
        assert_eq!(response.candidates.len(), 1);
        assert_eq!(response.candidates[0].replacement_bytes(), expected);
        assert_eq!(response.candidates[0].display_text(), Some("folder/"));
        assert!(response.options.nospace);
        // A full replacement must not be joined to the typed parent twice;
        // a basename-only replacement must be resolved against that parent.
        for replacement in [expected.as_slice(), b"folder"] {
            assert_eq!(
                completion_replacement_path(&word, replacement).unwrap(),
                dir.path().join("folder")
            );
            let marking = crate::hooks::with_detached_hook_editor(|editor| {
                filename_directory_completion(
                    &word,
                    replacement,
                    &opts,
                    None,
                    &mut (),
                    None,
                    editor,
                )
            })
            .unwrap();
            assert!(marking.append_slash);
        }
        assert!(
            crate::hooks::with_detached_hook_editor(|editor| filename_directory_completion(
                &word,
                b"file.txt",
                &opts,
                None,
                &mut (),
                None,
                editor
            ))
            .is_none()
        );
        assert_eq!(
            filename_display_name(&format!("{parent}\\folder\\").into_bytes()),
            "folder"
        );
        opts.mark_directories = false;
        let response = complete_directories_bytes(&word, &opts);
        assert_eq!(response.candidates[0].replacement_bytes(), expected);
        assert_eq!(response.candidates[0].display_text(), Some("folder"));
        let marking = crate::hooks::with_detached_hook_editor(|editor| {
            filename_directory_completion(&word, b"folder", &opts, None, &mut (), None, editor)
        })
        .unwrap();
        assert!(!marking.append_slash);
    }

    #[cfg(unix)]
    #[test]
    fn backslash_remains_a_literal_filename_byte() {
        let dir = tempfile::tempdir().unwrap();
        let name = b"part\\file";
        fs::write(dir.path().join(path_from_bytes(name).unwrap()), b"").unwrap();
        let mut word = os_bytes_owned(dir.path().as_os_str()).unwrap();
        word.extend_from_slice(b"/part\\f");
        let mut expected = os_bytes_owned(dir.path().as_os_str()).unwrap();
        expected.push(b'/');
        expected.extend_from_slice(name);
        let response = complete_filenames_bytes(&word, &test_options(), &mut ());
        assert_eq!(response.candidates.len(), 1);
        assert_eq!(response.candidates[0].replacement_bytes(), expected);
        assert_eq!(filename_display_name(&expected), "part\\file");
        for word in [b"part\\f".as_slice(), b"C:rep"] {
            let (lookup, prefix, display) = split_word_path_bytes(word);
            assert_eq!(lookup, b".");
            assert_eq!(prefix, word);
            assert!(display.is_empty());
        }
    }

    #[cfg(unix)]
    #[test]
    fn invalid_utf8_filename_bytes_survive_matching_and_replacement() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        if LocaleLowercase::new("C.UTF-8").is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let filename = [0xff, b' ', b'A', b'l', b'p', b'h', b'a'];
        fs::write(
            dir.path()
                .join(std::ffi::OsString::from_vec(filename.to_vec())),
            b"",
        )
        .unwrap();
        let mut word = dir.path().as_os_str().as_bytes().to_vec();
        word.extend_from_slice(b"/\xff alp");
        let mut opts = test_options();
        opts.ignore_case = true;
        opts.utf8_locale = true;
        opts.lc_ctype = Some("C.UTF-8".to_string());

        let response = complete_filenames_bytes(&word, &opts, &mut ());
        assert_eq!(response.candidates.len(), 1);
        assert!(
            response.candidates[0]
                .replacement_bytes()
                .ends_with(&filename)
        );
    }

    #[cfg(unix)]
    #[test]
    fn current_directory_validation_rejects_stale_pwd_and_preserves_logical_pwd() {
        use std::os::unix::fs::symlink;

        let current = tempfile::tempdir().expect("current directory fixture");
        let stale = tempfile::tempdir().expect("stale PWD fixture");
        let logical_root = tempfile::tempdir().expect("logical PWD fixture");
        let logical = logical_root.path().join("logical-cwd");
        symlink(current.path(), &logical).expect("create logical PWD symlink");
        let current_bytes =
            os_bytes_owned(current.path().as_os_str()).expect("current directory bytes");
        let logical_bytes = os_bytes_owned(logical.as_os_str()).expect("logical PWD bytes");

        assert!(
            current_directory_bytes_for_pwd(Some(stale.path().as_os_str()), current.path())
                .as_deref()
                == Some(current_bytes.as_slice()),
            "stale PWD did not fall back to the current directory"
        );
        assert!(
            current_directory_bytes_for_pwd(None, current.path()).as_deref()
                == Some(current_bytes.as_slice()),
            "unset PWD did not fall back to the current directory"
        );
        assert!(
            current_directory_bytes_for_pwd(Some(std::ffi::OsStr::new("relative")), current.path())
                .as_deref()
                == Some(current_bytes.as_slice()),
            "relative PWD did not fall back to the current directory"
        );
        assert!(
            current_directory_bytes_for_pwd(Some(logical.as_os_str()), current.path()).as_deref()
                == Some(logical_bytes.as_slice()),
            "valid logical PWD spelling was not preserved"
        );
    }

    #[test]
    fn control_bytes_render_as_caret_notation() {
        assert_eq!(filename_display_name(b"probe\x1b[2Jend"), "probe^[[2Jend");
        assert_eq!(filename_display_name(b"a\x07b"), "a^Gb");
        assert_eq!(filename_display_name(b"a\x08b"), "a^Hb");
        assert_eq!(filename_display_name(b"a\tb"), "a^Ib");
        assert_eq!(filename_display_name(b"a\nb"), "a^Jb");
        assert_eq!(filename_display_name(b"a\x0bb"), "a^Kb");
        assert_eq!(filename_display_name(b"a\x0cb"), "a^Lb");
        assert_eq!(filename_display_name(b"a\rb"), "a^Mb");
        assert_eq!(filename_display_name(b"a\x7fb"), "a^?b");
        assert_eq!(filename_display_name(b"plain"), "plain");
    }

    #[test]
    fn basename_and_lossless_bytes_are_preserved() {
        assert_eq!(
            filename_display_name(b"/tmp/dir/probe\x1b[2Jend"),
            "probe^[[2Jend"
        );
        assert_eq!(filename_display_name(b"dir/"), "dir");
        let display = filename_display_name(&[0xff, b'a']);
        assert_eq!(
            crate::buffer::rendered_string_to_bytes(&display),
            vec![0xff, b'a']
        );
    }

    #[test]
    fn discovered_control_filename_lists_caret_but_replaces_raw() {
        let dir = tempfile::tempdir().unwrap();
        let raw: Vec<u8> = b"probe\x1b[2Jend".to_vec();
        let path = super::path_from_bytes(&raw).unwrap();
        std::fs::write(dir.path().join(path), b"x").unwrap();
        let word = dir
            .path()
            .join("probe")
            .to_string_lossy()
            .into_owned()
            .into_bytes();
        let response = complete_filenames_bytes(&word, &test_options(), &mut ());
        assert_eq!(response.candidates.len(), 1);
        let candidate = &response.candidates[0];
        assert!(candidate.replacement_bytes().ends_with(&raw));
        let listed = candidate.display_text().expect("file display");
        assert_eq!(listed, "probe^[[2Jend");
        assert!(!listed.contains('\u{1b}'));
        // The shared basename helper used by the listing fallback agrees.
        assert_eq!(
            filename_display_name(candidate.replacement_bytes()),
            "probe^[[2Jend"
        );
    }
}
