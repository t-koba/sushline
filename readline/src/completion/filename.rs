use crate::completion::{
    CompletionCandidate, CompletionContext, CompletionFileKind, CompletionResponse,
    SymlinkTargetKind,
};
use crate::editor::{Editor, ReadlineError};
use crate::hooks::{HookEditor, Hooks};
use crate::locale::LocaleLowercase;
use crate::state::EditorState;
use crate::terminal::TerminalIo;
use crate::variables::Variables;
use history::HistoryBackend;
use std::borrow::Cow;
use std::fs;
#[cfg(test)]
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
use matching::completion_prefix_matches_bytes;
pub(super) use matching::filename_candidate_prefix_len;
#[cfg(test)]
pub(crate) use matching::glob_match_bytes;
pub(crate) use matching::{glob_match, glob_match_filename_bytes};

pub(super) struct DirectoryCompletion {
    pub(super) append_slash: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum FilenameMetadata {
    Annotated(CompletionFileKind),
    Filesystem {
        path: PathBuf,
        kind: CompletionFileKind,
        /// True when `rewrite_filename_entry` changed the visible basename.
        /// Only then does default classification stat the visible spelling;
        /// unrewritten rows keep the cached kind.
        alias: bool,
    },
}

impl FilenameMetadata {
    pub(crate) fn is_basename_rewritten(&self) -> bool {
        matches!(self, Self::Filesystem { alias: true, .. })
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

    /// Built-in filename row with owned metadata whose display already
    /// carries rendered listing text from `filename_display_name` (plus an
    /// optional `/` suffix): listing must not escape the raw-byte markers
    /// again.
    fn rendered_filename_candidate(
        replacement: Vec<u8>,
        display: Option<String>,
        metadata: FilenameMetadata,
    ) -> Self {
        Self {
            display_rendered: true,
            ..Self::filename_candidate(replacement, display, metadata)
        }
    }

    /// Built-in filename row without owned metadata whose display already
    /// carries rendered listing text from `filename_display_name` (plus an
    /// optional `/` suffix): listing must not escape the raw-byte markers
    /// again.
    fn rendered_plain_filename_candidate(replacement: Vec<u8>, display: Option<String>) -> Self {
        Self {
            display_rendered: true,
            ..Self::new(replacement, display)
        }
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
            Self::from_metadata(&metadata, || path.is_dir())
        })
    }

    fn from_metadata(metadata: &fs::Metadata, to_directory: impl FnOnce() -> bool) -> Self {
        if metadata.is_dir() {
            return Self::Directory;
        }
        if metadata.is_symlink() {
            return Self::Symlink {
                to_directory: to_directory(),
            };
        }
        if metadata.is_file() {
            return if metadata_is_executable(metadata) {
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
    hooks: &mut dyn Hooks,
) -> CompletionResponse {
    crate::hooks::with_detached_hook_editor(|editor| {
        match_filenames(word, word, None, opts, hooks, false, editor)
    })
}

/// Detached/test-only filename enumeration without a live read: there is no
/// replay here, so the pre-replay predicate keeps its historical role for
/// scratch editors. Live reads use [`Editor::match_filenames_batched`].
#[cfg(test)]
pub(crate) fn match_filenames(
    word: &[u8],
    display_word_source: &[u8],
    context: Option<&CompletionContext>,
    opts: &FilenameOptions,
    hooks: &mut dyn Hooks,
    directories_only: bool,
    editor: &mut HookEditor,
) -> CompletionResponse {
    let tilde_context = context.map_or(LeadingTildeContext::Unquoted, leading_tilde_context);
    if word.starts_with(b"~/") && tilde_context == LeadingTildeContext::Escaped {
        return filenames_response(Vec::new());
    }
    // In the measured Bash 5.3 cases, an unquoted ~/ resolves against HOME
    // for lookup regardless of expand-tilde, while the option controls whether
    // that expanded path is inserted. A quoted ~/ also resolves and inserts
    // the HOME path with the option off. Escaped leading tilde paths are not
    // expanded by the context-aware entry point.
    let rewritten_lookup = word != display_word_source;
    let lookup_word = expand_filename_lookup_word(word, opts, tilde_context);
    let display_word = if opts.expand_tilde || tilde_context == LeadingTildeContext::Quoted {
        if !rewritten_lookup {
            Cow::Borrowed(lookup_word.as_slice())
        } else {
            Cow::Owned(expand_filename_lookup_word(
                display_word_source,
                opts,
                tilde_context,
            ))
        }
    } else {
        Cow::Borrowed(display_word_source)
    };
    let (dir_bytes, prefix, _) = split_word_path_bytes(&lookup_word);
    let (_, _, display_dir) = split_word_path_bytes(display_word.as_ref());
    let rewritten_directory = hooks.rewrite_filename_directory(&dir_bytes, editor);
    if editor.has_queued_explicit_edit() {
        return filenames_response(Vec::new());
    }
    let lookup_directory = rewritten_directory.as_deref().unwrap_or(&dir_bytes);
    let Some(dir) = path_from_bytes(lookup_directory) else {
        return filenames_response(Vec::new());
    };
    let rewritten_display = hooks.rewrite_filename_display_directory(&display_dir, editor);
    if editor.has_queued_explicit_edit() {
        return filenames_response(Vec::new());
    }
    let output_dir = rewritten_display.as_deref().unwrap_or(&display_dir);
    let has_display_dir = !display_dir.is_empty() || !output_dir.is_empty();
    let preserve_metadata =
        rewritten_lookup || lookup_directory != dir_bytes || output_dir != display_dir;
    let locale_lowercase = if opts.ignore_case && opts.utf8_locale {
        opts.lc_ctype.as_deref().and_then(LocaleLowercase::new)
    } else {
        None
    };
    let mut candidates = Vec::new();
    let mut directory_candidate_count = 0;
    if let Ok(entries) = fs::read_dir(&dir) {
        let rewritten_prefix = hooks.rewrite_filename_prefix(prefix, editor);
        if editor.has_queued_explicit_edit() {
            return filenames_response(Vec::new());
        }
        let prefix = rewritten_prefix.as_deref().unwrap_or(prefix);
        // read_dir omits the dot entries. Offer them to the hook too, but
        // exclude the spellings `.` and `..` when completing an empty prefix.
        let names = entries
            .flatten()
            .map(|entry| entry.file_name())
            .chain([".", ".."].map(std::ffi::OsString::from));
        for os_name in names {
            if editor.has_queued_explicit_edit() {
                return filenames_response(Vec::new());
            }
            let Some(original) = os_str_to_completion_bytes(&os_name) else {
                continue;
            };
            let rewritten = hooks.rewrite_filename_entry(&original, editor);
            if editor.has_queued_explicit_edit() {
                return filenames_response(Vec::new());
            }
            let name = rewritten.as_deref().unwrap_or(&original);
            if (name.first() == Some(&b'.')
                && !opts.match_hidden_files
                && prefix.first() != Some(&b'.'))
                || (prefix.is_empty() && matches!(name, b"." | b".."))
                || !completion_prefix_matches_bytes(name, prefix, opts, locale_lowercase.as_ref())
            {
                continue;
            }

            let path = dir.join(os_name);
            let kind = CompletionFileKind::read(&path);
            if directories_only && !kind.is_directory() {
                continue;
            }
            let replacement = join_display_dir(output_dir, name);
            let alias = name != original.as_slice();
            let metadata = FilenameMetadata::Filesystem { path, kind, alias };
            // The stat path override affects suffix classification, not matching.
            // A rewritten basename (alias) classifies from the visible
            // spelling by default so a missing alias is not a directory; an
            // explicit stat-path alternate still overrides either case.
            let classified_kind = if opts.mark_directories || alias {
                filename_stat_kind(
                    &display_word,
                    &replacement,
                    Some(&metadata),
                    hooks,
                    editor,
                    std::convert::identity,
                    CompletionFileKind::read,
                )
                .unwrap_or(kind)
            } else {
                kind
            };
            let is_directory = classified_kind.is_directory();
            directory_candidate_count += usize::from(is_directory);
            let display = (is_directory || has_display_dir).then(|| {
                let mut label = filename_display_name(name);
                if is_directory && opts.mark_directories {
                    label.push('/');
                }
                label
            });
            if preserve_metadata || name != original {
                candidates.push(CompletionCandidate::rendered_filename_candidate(
                    replacement,
                    display,
                    metadata,
                ));
            } else {
                candidates.push(CompletionCandidate::rendered_plain_filename_candidate(
                    replacement,
                    display,
                ));
            }
        }
    }
    let mut response = filenames_response(candidates);
    response.options.nospace = directory_candidate_count == 1 && response.candidates.len() == 1;
    response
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
        let lookup_word = expand_filename_lookup_word(word, opts, tilde_context);
        let display_word = if opts.expand_tilde || tilde_context == LeadingTildeContext::Quoted {
            if !rewritten_lookup {
                Cow::Borrowed(lookup_word.as_slice())
            } else {
                Cow::Owned(expand_filename_lookup_word(
                    display_word_source,
                    opts,
                    tilde_context,
                ))
            }
        } else {
            Cow::Borrowed(display_word_source)
        };
        let (dir_bytes, prefix_raw, _) = split_word_path_bytes(&lookup_word);
        let (_, _, display_dir) = split_word_path_bytes(display_word.as_ref());
        let (rewritten_directory, directory_edited) =
            self.completion_hook(state, hooks, |hooks, editor| {
                hooks.rewrite_filename_directory(&dir_bytes, editor)
            })?;
        if directory_edited {
            return Ok(None);
        }
        let lookup_directory = rewritten_directory.as_deref().unwrap_or(&dir_bytes);
        let Some(dir) = path_from_bytes(lookup_directory) else {
            return Ok(Some(filenames_response(Vec::new())));
        };
        let (rewritten_display, display_edited) =
            self.completion_hook(state, hooks, |hooks, editor| {
                hooks.rewrite_filename_display_directory(&display_dir, editor)
            })?;
        if display_edited {
            return Ok(None);
        }
        let output_dir = rewritten_display.as_deref().unwrap_or(&display_dir);
        let has_display_dir = !display_dir.is_empty() || !output_dir.is_empty();
        let preserve_metadata =
            rewritten_lookup || lookup_directory != dir_bytes || output_dir != display_dir;
        let locale_lowercase = if opts.ignore_case && opts.utf8_locale {
            opts.lc_ctype.as_deref().and_then(LocaleLowercase::new)
        } else {
            None
        };
        // Collect directory names before the prefix rewrite so the read itself
        // needs no hook batch.
        let Ok(entries) = fs::read_dir(&dir) else {
            return Ok(Some(filenames_response(Vec::new())));
        };
        let names: Vec<std::ffi::OsString> = entries
            .flatten()
            .map(|entry| entry.file_name())
            .chain([".", ".."].map(std::ffi::OsString::from))
            .collect();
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
            let output_dir_owned = output_dir.to_vec();
            let display_word_owned = display_word.into_owned();
            for os_name in names {
                let (row, entry_edited) = self.completion_hook(state, hooks, |hooks, editor| {
                    let original = os_str_to_completion_bytes(&os_name)?;
                    let rewritten = hooks.rewrite_filename_entry(&original, editor);
                    let name = rewritten.as_deref().unwrap_or(&original);
                    if (name.first() == Some(&b'.')
                        && !opts.match_hidden_files
                        && prefix.first() != Some(&b'.'))
                        || (prefix.is_empty() && matches!(name, b"." | b".."))
                        || !completion_prefix_matches_bytes(
                            name,
                            prefix,
                            opts,
                            locale_lowercase.as_ref(),
                        )
                    {
                        return None;
                    }
                    let path = dir.join(&os_name);
                    let kind = CompletionFileKind::read(&path);
                    if directories_only && !kind.is_directory() {
                        return None;
                    }
                    let replacement = join_display_dir(&output_dir_owned, name);
                    let alias = name != original.as_slice();
                    let metadata = FilenameMetadata::Filesystem { path, kind, alias };
                    let classified_kind = if opts.mark_directories || alias {
                        filename_stat_kind(
                            &display_word_owned,
                            &replacement,
                            Some(&metadata),
                            hooks,
                            editor,
                            std::convert::identity,
                            CompletionFileKind::read,
                        )
                        .unwrap_or(kind)
                    } else {
                        kind
                    };
                    let is_directory = classified_kind.is_directory();
                    let display = (is_directory || has_display_dir).then(|| {
                        let mut label = filename_display_name(name);
                        if is_directory && opts.mark_directories {
                            label.push('/');
                        }
                        label
                    });
                    let candidate = if preserve_metadata || name != original {
                        CompletionCandidate::rendered_filename_candidate(
                            replacement,
                            display,
                            metadata,
                        )
                    } else {
                        CompletionCandidate::rendered_plain_filename_candidate(replacement, display)
                    };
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

fn expand_filename_lookup_word(
    word: &[u8],
    opts: &FilenameOptions,
    tilde_context: LeadingTildeContext,
) -> Vec<u8> {
    let expands_leading_tilde =
        word.starts_with(b"~/") && !matches!(tilde_context, LeadingTildeContext::Escaped);
    // Bash leaves slashless tilde words alone during filename completion.
    // Named-user slash paths are the measured exception; preserve their final
    // slash for `~user/` without changing generic tilde expansion.
    let is_slashless_tilde = word.starts_with(b"~") && !word.contains(&b'/');
    let is_named_user_path = is_named_user_tilde_path(word);
    let mut expanded = if tilde_context != LeadingTildeContext::Escaped
        && ((opts.expand_tilde && !is_slashless_tilde)
            || expands_leading_tilde
            || is_named_user_path)
    {
        expand_tilde_bytes(word)
    } else {
        word.to_vec()
    };
    if is_named_user_path && word.ends_with(b"/") && !expanded.ends_with(b"/") {
        expanded.push(b'/');
    }
    expanded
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

pub(crate) fn split_word_path_bytes(word: &[u8]) -> (Vec<u8>, &[u8], Vec<u8>) {
    if word.last().is_some_and(|byte| is_path_separator(*byte)) {
        return (word.to_vec(), &b""[..], word.to_vec());
    }
    if let Some(pos) = word.iter().rposition(|byte| is_path_separator(*byte)) {
        if pos == 0 {
            return (word[..1].to_vec(), &word[1..], word[..1].to_vec());
        }
        // Keep the separator for Windows lookup: `C:\` is a drive root,
        // whereas `C:` alone refers to that drive's current directory.
        let dir_end = if cfg!(windows) { pos + 1 } else { pos };
        return (
            word[..dir_end].to_vec(),
            &word[pos + 1..],
            word[..=pos].to_vec(),
        );
    }
    if cfg!(windows) && word.len() >= 2 && word[0].is_ascii_alphabetic() && word[1] == b':' {
        // No separator: look up the drive's current directory, not its root,
        // and retain the drive designator without inserting a separator.
        return (word[..2].to_vec(), &word[2..], word[..2].to_vec());
    }
    (b".".to_vec(), word, Vec::new())
}

pub(crate) fn join_display_dir(display_dir: &[u8], name: &[u8]) -> Vec<u8> {
    let mut replacement = Vec::with_capacity(display_dir.len() + name.len());
    replacement.extend_from_slice(display_dir);
    replacement.extend_from_slice(name);
    replacement
}

#[cfg(test)]
pub(crate) fn complete_directories_bytes(
    word: &[u8],
    opts: &FilenameOptions,
) -> CompletionResponse {
    crate::hooks::with_detached_hook_editor(|editor| {
        match_filenames(word, word, None, opts, &mut (), true, editor)
    })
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

pub(crate) fn is_executable_file(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata_is_executable(&metadata))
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

#[cfg(unix)]
pub(crate) fn os_str_to_completion_bytes(value: &std::ffi::OsStr) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    Some(value.as_bytes().to_vec())
}

#[cfg(not(unix))]
pub(crate) fn os_str_to_completion_bytes(value: &std::ffi::OsStr) -> Option<Vec<u8>> {
    value.to_str().map(|value| value.as_bytes().to_vec())
}

fn filename_stat_kind(
    word: &[u8],
    replacement: &[u8],
    metadata: Option<&FilenameMetadata>,
    hooks: &mut dyn Hooks,
    editor: &mut HookEditor,
    default_path: impl FnOnce(Option<PathBuf>) -> Option<PathBuf>,
    read_kind: impl FnOnce(&Path) -> CompletionFileKind,
) -> Option<CompletionFileKind> {
    let (cached_kind, alias, word) = match metadata {
        Some(FilenameMetadata::Annotated(kind)) => return Some(*kind),
        // Built-in rows already include the full output prefix, even if it
        // was rewritten to be empty. Do not put the typed directory back.
        Some(FilenameMetadata::Filesystem { kind, alias, .. }) => (Some(*kind), *alias, &[][..]),
        None => (None, false, word),
    };
    let path = completion_replacement_path(word, replacement);
    if let Some(bytes) = path
        .as_deref()
        .and_then(|path| os_str_to_completion_bytes(path.as_os_str()))
        && let Some(alternate) = hooks.rewrite_filename_stat_path(&bytes, editor)
    {
        return Some(read_kind(&path_from_bytes(&alternate)?));
    }
    if alias {
        // A rewritten basename (alias) falls back to the visible spelling so
        // GNU Readline 8.3-p6 and Sushline both treat a missing alias as a
        // non-directory. Unrewritten rows keep the cached kind.
        return Some(read_kind(&default_path(path)?));
    }
    cached_kind.or_else(|| Some(read_kind(&default_path(path)?)))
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
    filename_stat_kind(
        word,
        replacement,
        metadata,
        hooks,
        editor,
        std::convert::identity,
        CompletionFileKind::read,
    )?
    .directory(opts, mark_directories_override)
}

pub(super) fn filename_listing_marks_directory(
    word: &[u8],
    replacement: &[u8],
    opts: &FilenameOptions,
    metadata: Option<&FilenameMetadata>,
    hooks: &mut impl Hooks,
    mark_directories_override: Option<bool>,
    editor: &mut HookEditor,
) -> bool {
    filename_stat_kind(
        word,
        replacement,
        metadata,
        hooks,
        editor,
        std::convert::identity,
        CompletionFileKind::read,
    )
    .is_some_and(|kind| kind.listing_marks_directory(opts, mark_directories_override))
}

pub(super) fn cached_filename_listing_marks_directory(
    metadata: &FilenameMetadata,
    opts: &FilenameOptions,
    mark_directories_override: Option<bool>,
) -> bool {
    let kind = match metadata {
        FilenameMetadata::Annotated(kind) | FilenameMetadata::Filesystem { kind, .. } => *kind,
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
    filename_stat_kind(
        word,
        replacement,
        metadata,
        hooks,
        editor,
        |_| {
            // Only the hook uses the typed directory. By default visible stats
            // stat the replacement itself, ignoring any trailing slashes.
            let end = replacement
                .iter()
                .rposition(|byte| *byte != b'/')
                .map_or(0, |pos| pos + 1);
            path_from_bytes(&expand_tilde_bytes(&replacement[..end]))
        },
        |path| {
            path.symlink_metadata()
                .map_or(CompletionFileKind::Other, |metadata| {
                    CompletionFileKind::from_metadata(&metadata, || false)
                })
        },
    )?
    .visible_stats_marker()
}

pub(super) fn escape_filename_control_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut escaped = Vec::with_capacity(bytes.len());
    for byte in bytes {
        if *byte < 0x20 {
            escaped.extend_from_slice(&[b'^', *byte + 0x40]);
        } else if *byte == 0x7f {
            escaped.extend_from_slice(b"^?");
        } else {
            escaped.push(*byte);
        }
    }
    escaped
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
    let mut out = String::new();
    crate::buffer::append_bytes_lossless(&mut out, &escape_filename_control_bytes(name));
    out
}

fn completion_replacement_path(word: &[u8], replacement: &[u8]) -> Option<PathBuf> {
    let replacement = expand_tilde_bytes(replacement);
    let path = path_from_bytes(&replacement)?;
    if path.is_dir() || replacement.iter().any(|byte| is_path_separator(*byte)) {
        return Some(path);
    }
    if let Some(pos) = word.iter().rposition(|byte| is_path_separator(*byte)) {
        let mut joined = expand_tilde_bytes(&word[..=pos]);
        joined.extend_from_slice(&replacement);
        return path_from_bytes(&joined);
    }
    Some(path)
}

#[cfg(unix)]
pub(crate) fn path_from_bytes(bytes: &[u8]) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(OsString::from_vec(bytes.to_vec())))
}

#[cfg(not(unix))]
pub(crate) fn path_from_bytes(bytes: &[u8]) -> Option<PathBuf> {
    std::str::from_utf8(bytes).ok().map(PathBuf::from)
}

pub(crate) fn is_named_user_tilde_path(word: &[u8]) -> bool {
    word.strip_prefix(b"~")
        .and_then(|rest| rest.iter().position(|byte| *byte == b'/'))
        .is_some_and(|slash| slash > 0)
}

pub(crate) fn expand_tilde_bytes(line: &[u8]) -> Vec<u8> {
    expand_tilde_word_bytes(line).unwrap_or_else(|| line.to_vec())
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
    let current_bytes = os_str_to_completion_bytes(current_directory.as_os_str())?;
    if let Some(pwd) = pwd {
        let pwd_path = Path::new(pwd);
        if pwd_path.is_absolute()
            && let Ok(canonical_pwd) = pwd_path.canonicalize()
            && current_directory
                .canonicalize()
                .is_ok_and(|canonical_current| canonical_current == canonical_pwd)
            && let Some(pwd_bytes) = os_str_to_completion_bytes(pwd)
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
    // `~+` resolves from a valid shell PWD, preserving its logical spelling.
    if let Some(suffix) = word.strip_prefix(b"~+/") {
        let mut directory = current_shell_directory_bytes()?;
        if !directory.ends_with(b"/") {
            directory.push(b'/');
        }
        directory.extend_from_slice(suffix);
        return Some(directory);
    }
    // `~-` uses OLDPWD without validating it against the current directory.
    if let Some(suffix) = word.strip_prefix(b"~-/") {
        let mut directory = std::env::var_os("OLDPWD")
            .and_then(|directory| os_str_to_completion_bytes(&directory))?;
        if !directory.ends_with(b"/") {
            directory.push(b'/');
        }
        directory.extend_from_slice(suffix);
        return Some(directory);
    }
    if word == b"~" {
        return crate::home::resolve(home, None, lookup_home)
            .and_then(|home| os_str_to_completion_bytes(home.as_os_str()));
    }
    if let Some(rest) = word.strip_prefix(b"~/") {
        let mut home = crate::home::resolve(home, None, lookup_home)
            .and_then(|home| os_str_to_completion_bytes(home.as_os_str()))?;
        home.push(b'/');
        home.extend_from_slice(rest);
        return Some(home);
    }
    let rest = word.strip_prefix(b"~")?;
    let (user, suffix) = if let Some(pos) = rest.iter().position(|byte| *byte == b'/') {
        (&rest[..pos], &rest[pos + 1..])
    } else {
        (rest, &b""[..])
    };
    if user.is_empty() {
        return None;
    }
    let mut home = crate::home::resolve(home, Some(user), lookup_home)
        .and_then(|home| os_str_to_completion_bytes(home.as_os_str()))?;
    if !suffix.is_empty() {
        home.push(b'/');
        home.extend_from_slice(suffix);
    }
    Some(home)
}

#[cfg(test)]
mod color_tests;

#[cfg(test)]
mod tests {
    use super::*;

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
                assert_eq!(candidate.display.as_deref(), Some("report.txt"));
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
                        && candidate.display.as_deref() == Some("report.txt")
                }),
                "missing drive-relative file candidate"
            );
        }
        let word = format!("{drive}fo").into_bytes();
        let expected = format!("{drive}folder").into_bytes();
        let response = complete_directories_bytes(&word, &opts);
        assert_eq!(response.candidates.len(), 1);
        assert!(response.candidates[0].replacement_bytes() == expected);
        assert_eq!(response.candidates[0].display.as_deref(), Some("folder/"));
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
        assert_eq!(response.candidates[0].display.as_deref(), Some("folder/"));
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
        struct Rewrite;
        impl Hooks for Rewrite {
            fn rewrite_filename_entry(
                &mut self,
                name: &[u8],
                _editor: &mut crate::hooks::HookEditor<'_>,
            ) -> Option<Vec<u8>> {
                (name == b"folder").then(|| b"shown-dir".to_vec())
            }
        }
        let alias_word = format!("{parent}\\shown").into_bytes();
        let alias = format!("{parent}\\shown-dir").into_bytes();
        let response = complete_filenames_bytes(&alias_word, &opts, &mut Rewrite);
        assert_eq!(response.candidates.len(), 1);
        assert_eq!(response.candidates[0].replacement_bytes(), alias);
        // The visible alias does not exist, so it classifies as a
        // non-directory even though the original is a directory.
        assert!(
            crate::hooks::with_detached_hook_editor(|editor| {
                filename_directory_completion(
                    &alias_word,
                    &alias,
                    &opts,
                    response.candidates[0].filename_metadata(),
                    &mut (),
                    None,
                    editor,
                )
            })
            .is_none()
        );

        opts.mark_directories = false;
        let response = complete_directories_bytes(&word, &opts);
        assert_eq!(response.candidates[0].replacement_bytes(), expected);
        assert_eq!(response.candidates[0].display.as_deref(), Some("folder"));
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
        let mut word = os_str_to_completion_bytes(dir.path().as_os_str()).unwrap();
        word.extend_from_slice(b"/part\\f");
        let mut expected = os_str_to_completion_bytes(dir.path().as_os_str()).unwrap();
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
        let current_bytes = os_str_to_completion_bytes(current.path().as_os_str())
            .expect("current directory bytes");
        let logical_bytes =
            os_str_to_completion_bytes(logical.as_os_str()).expect("logical PWD bytes");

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
        std::fs::write(dir.path().join(&path), b"x").unwrap();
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
        let listed = candidate.display.as_deref().expect("file display");
        assert_eq!(listed, "probe^[[2Jend");
        assert!(!listed.contains('\u{1b}'));
        // The shared basename helper used by the listing fallback agrees.
        assert_eq!(
            filename_display_name(candidate.replacement_bytes()),
            "probe^[[2Jend"
        );
    }
}
