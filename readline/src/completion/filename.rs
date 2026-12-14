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
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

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

fn filesystem_symlink_target_file_color_class(
    metadata: &fs::Metadata,
) -> (&'static str, Option<u32>) {
    // Pinned GNU selects target set-ID classes before executable or regular
    // file classes for the measured permission-bit variants.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode() & 0o7777;
        let class = if mode & 0o4000 != 0 {
            "su"
        } else if mode & 0o2000 != 0 {
            "sg"
        } else if filename_is_executable(metadata) {
            "ex"
        } else {
            "fi"
        };
        (class, Some(mode))
    }
    #[cfg(not(unix))]
    {
        (
            if filename_is_executable(metadata) {
                "ex"
            } else {
                "fi"
            },
            None,
        )
    }
}

fn filesystem_symlink_target_color_class(path: &Path) -> Option<(&'static str, Option<u32>)> {
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => {
            // Classify symlink directory targets with the same mode logic
            // as direct filesystem directories (tw/st/ow/di).
            Some((filesystem_directory_color_class(&metadata), None))
        }
        Ok(metadata) if metadata.is_file() => {
            Some(filesystem_symlink_target_file_color_class(&metadata))
        }
        Ok(metadata) => CompletionFileKind::from_special_file_type(metadata.file_type())
            .color_class()
            .map(|class| (class, None)),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(("or", None)),
        _ => None,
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

fn filesystem_file_color_class(metadata: &fs::Metadata) -> &'static str {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode();
        if mode & 0o4000 != 0 {
            "su"
        } else if mode & 0o2000 != 0 {
            "sg"
        } else if metadata_is_executable(metadata) {
            "ex"
        } else {
            "fi"
        }
    }
    #[cfg(not(unix))]
    {
        if metadata_is_executable(metadata) {
            "ex"
        } else {
            "fi"
        }
    }
}

#[cfg(unix)]
fn filesystem_multihardlink_style(path: &std::path::Path, colors: &str) -> Option<String> {
    // Measured GNU Readline 8.3 p6 `mh` scope: the lstat path has more than
    // one hard link and is a regular file (direct listing) or a symlink (the
    // visible link of an `ln=target` listing). A present non-empty `mh` wins
    // over the regular-file suffix/`fi` chain once classification reaches it,
    // while an absent, explicitly empty or reset-valued (`0`/`00`) `mh`
    // falls through. Other file types never reach this helper.
    use std::os::unix::fs::MetadataExt;
    let metadata = path.symlink_metadata().ok()?;
    let file_type = metadata.file_type();
    if !(file_type.is_file() || file_type.is_symlink()) || metadata.nlink() <= 1 {
        return None;
    }
    match ls_color_type_code(colors, "mh") {
        Some(multihardlink) if !multihardlink.is_empty() && !ls_color_is_reset(&multihardlink) => {
            Some(multihardlink)
        }
        _ => None,
    }
}

#[cfg(not(unix))]
fn filesystem_multihardlink_style(_path: &std::path::Path, _colors: &str) -> Option<String> {
    None
}

#[cfg(unix)]
fn filesystem_has_setgid_bit(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.symlink_metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o2000 != 0)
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

fn filesystem_directory_color_class(metadata: &fs::Metadata) -> &'static str {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode();
        if mode & 0o1000 != 0 {
            if mode & 0o0002 != 0 { "tw" } else { "st" }
        } else if mode & 0o0002 != 0 {
            "ow"
        } else {
            "di"
        }
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        "di"
    }
}

fn filesystem_setuid_color_code(
    colors: &str,
    setgid: bool,
    executable: bool,
    path: Option<&[u8]>,
    multihardlink: Option<&str>,
) -> Option<String> {
    match ls_color_type_code(colors, "su") {
        Some(su) if !su.is_empty() && !ls_color_is_reset(&su) => Some(su),
        Some(_) => {
            // Measured GNU Readline 8.3 p6: a non-executable file without the
            // setgid bit resolves as a regular file once `su` is inactive,
            // skipping `ex` for the suffix/`fi`/`mh` chain below.
            if !executable
                && !setgid
                && let Some(path) = path
            {
                return ls_color_regular_file_code(colors, path, multihardlink);
            }
            if setgid {
                match ls_color_type_code(colors, "sg") {
                    Some(sg) if !sg.is_empty() && !ls_color_is_reset(&sg) => {
                        return Some(sg);
                    }
                    None => return Some("30;43".to_string()),
                    Some(_) => {}
                }
            }
            ls_color_executable_fallback_code(colors, path, multihardlink)
        }
        None => Some("37;41".to_string()),
    }
}

fn filesystem_target_class_style_is_active(style: &str) -> bool {
    !style.is_empty() && !ls_color_is_reset(style) && style != "target"
}

enum SymlinkTargetModeColor {
    Color(String),
    RegularFileFallback,
    ContinueWithClass,
}

fn filesystem_symlink_target_mode_color_code(
    colors: &str,
    mode: u32,
    target_name: Option<&[u8]>,
    multihardlink: Option<&str>,
) -> Option<SymlinkTargetModeColor> {
    let executable = || match ls_color_executable_fallback_code(colors, target_name, multihardlink)
    {
        Some(code) => SymlinkTargetModeColor::Color(code),
        None => SymlinkTargetModeColor::RegularFileFallback,
    };
    let inactive_setgid = || {
        if mode & 0o111 == 0 {
            SymlinkTargetModeColor::RegularFileFallback
        } else {
            executable()
        }
    };
    let setgid = |regular_file_fallback| match ls_color_type_code(colors, "sg") {
        Some(style) if filesystem_target_class_style_is_active(&style) => {
            SymlinkTargetModeColor::Color(style)
        }
        Some(style) if style == "target" => executable(),
        Some(_) if regular_file_fallback => inactive_setgid(),
        Some(_) => executable(),
        None => SymlinkTargetModeColor::Color("30;43".to_string()),
    };

    match mode & 0o6000 {
        0o2000 => Some(setgid(true)),
        0o4000 => Some(match ls_color_type_code(colors, "su") {
            Some(style) if filesystem_target_class_style_is_active(&style) => {
                SymlinkTargetModeColor::Color(style)
            }
            Some(style) if style == "target" => SymlinkTargetModeColor::ContinueWithClass,
            Some(_) if mode & 0o111 == 0 => SymlinkTargetModeColor::RegularFileFallback,
            Some(_) => SymlinkTargetModeColor::ContinueWithClass,
            None => SymlinkTargetModeColor::Color("37;41".to_string()),
        }),
        0o6000 => Some(match ls_color_type_code(colors, "su") {
            Some(style) if filesystem_target_class_style_is_active(&style) => {
                SymlinkTargetModeColor::Color(style)
            }
            Some(style) if style == "target" => setgid(false),
            Some(_) => setgid(true),
            None => SymlinkTargetModeColor::Color("37;41".to_string()),
        }),
        _ => None,
    }
}

fn sticky_directory_fallback_color_code(colors: &str) -> Option<String> {
    match ls_color_type_code(colors, "ow") {
        Some(ow) if !ow.is_empty() && !ls_color_is_reset(&ow) => Some(ow),
        None => Some("34;42".to_string()),
        Some(_) => match ls_color_type_code(colors, "st") {
            Some(st) if !st.is_empty() && !ls_color_is_reset(&st) => Some(st),
            None => Some("37;44".to_string()),
            Some(_) => None,
        },
    }
}

fn directory_di_or_builtin_color_code(colors: &str) -> String {
    ls_color_type_code(colors, "di").unwrap_or_else(|| "01;34".to_string())
}

fn symlink_target_di_fallback_color_code(colors: &str) -> Option<String> {
    match ls_color_type_code(colors, "di") {
        Some(style) if style == "target" => None,
        Some(style) => Some(style),
        None => Some("01;34".to_string()),
    }
}

fn directory_class_fallback_color_code(
    kind: &str,
    colors: &str,
    is_target: bool,
) -> Option<String> {
    // Shared GNU Readline 8.3 p6 `tw`/`ow`/`st` fallback for direct
    // directories and `ln=target` directory targets. Direct styles are
    // returned verbatim; target styles map the `target` sentinel to no SGR
    // and ignore the visible-name suffix, matching the measured
    // `ln=target` directory-target matrix.
    if let Some(style) = ls_color_type_code(colors, kind) {
        let reset = ls_color_is_reset(&style);
        if matches!(kind, "ow" | "st") && reset {
            // Pinned GNU treats reset-valued `ow`/`st` as inactive and
            // falls straight to `di` or its built-in style, before suffixes.
            if is_target {
                return symlink_target_di_fallback_color_code(colors);
            }
            return Some(directory_di_or_builtin_color_code(colors));
        }
        if !style.is_empty() && !(kind == "tw" && reset) {
            if is_target && style == "target" {
                return None;
            }
            return Some(style);
        }
        // Pinned GNU Readline 8.3 p6 falls from an empty or reset-valued
        // `tw` entry through `ow` then `st` before using ordinary `di`.
        if kind == "tw" {
            if let Some(fallback) = sticky_directory_fallback_color_code(colors) {
                if is_target && fallback == "target" {
                    return None;
                }
                return Some(fallback);
            }
            if is_target {
                return symlink_target_di_fallback_color_code(colors);
            }
            return Some(directory_di_or_builtin_color_code(colors));
        }
        // Pinned GNU Readline 8.3 p6 `ow`/`st` empty entries fall back to
        // `di` or the built-in directory style before matching suffixes,
        // including when `di` is absent.
        // `ln=target` directory targets ignore the visible-name suffix and
        // fall straight to `di` or its built-in style.
        if is_target {
            return symlink_target_di_fallback_color_code(colors);
        }
        return Some(directory_di_or_builtin_color_code(colors));
    }
    // Pinned GNU Readline 8.3 p6 uses the built-in special-directory
    // styles before the measured `*.txt` suffix when the class is absent.
    // Measured `ow`/`st` absent entries use their built-in styles rather
    // than a matching suffix.
    Some(
        match kind {
            "tw" => "30;42",
            "ow" => "34;42",
            "st" => "37;44",
            _ => unreachable!(),
        }
        .to_string(),
    )
}

pub(super) fn filename_ls_color_code(
    word: &[u8],
    replacement: &[u8],
    metadata: Option<&FilenameMetadata>,
    colors: &str,
) -> Option<String> {
    if !ls_color_spec_is_valid(colors) {
        return None;
    }
    let path = match metadata {
        Some(FilenameMetadata::Annotated(_)) => None,
        Some(FilenameMetadata::Filesystem { path, .. }) => Some(Cow::Borrowed(path.as_path())),
        None => Some(Cow::Owned(completion_replacement_path(word, replacement)?)),
    };
    let path = path.as_deref();
    let kind = match metadata {
        Some(FilenameMetadata::Annotated(kind)) => kind.color_class()?,
        _ => {
            let path = path?;
            let metadata = path.symlink_metadata().ok()?;
            let file_type = metadata.file_type();
            // Filesystem coloring keeps its own platform policy for executables.
            // Unix filesystem directories use sticky/other-writable mode bits
            // (tw/st/ow/di); other platforms and portable annotations stay di.
            if file_type.is_dir() {
                filesystem_directory_color_class(&metadata)
            } else if file_type.is_symlink() {
                "ln"
            } else if file_type.is_file() {
                filesystem_file_color_class(&metadata)
            } else {
                CompletionFileKind::from_special_file_type(file_type).color_class()?
            }
        }
    };
    if matches!(kind, "tw" | "ow" | "st") {
        return directory_class_fallback_color_code(kind, colors, false);
    }
    if kind == "di" && !matches!(metadata, Some(FilenameMetadata::Annotated(_))) {
        // Pinned GNU Readline 8.3 p6 selects a filesystem directory's `di`
        // class before the measured `*.txt` suffix: explicit empty stays
        // empty, and an absent class uses the built-in directory style.
        return Some(ls_color_type_code(colors, "di").unwrap_or_else(|| "01;34".to_string()));
    }
    if kind == "di"
        && let Some(color) =
            ls_color_code_from_spec(&filename_display_name(replacement), path, kind, colors)
    {
        // Portable annotations retain their existing pattern-based color path.
        return Some(color);
    }
    if kind == "fi"
        && let Some(path) = path
    {
        // Measured GNU Readline 8.3 p6: a present non-empty `mh` wins over
        // `*suffix` for multi-link regular files, while an absent, explicitly
        // empty or reset-valued (`0`/`00`) `mh` falls back to the ordinary
        // regular-file handling below (suffix, then `fi`).
        if let Some(multihardlink) = filesystem_multihardlink_style(path, colors) {
            return Some(multihardlink);
        }
        return ls_color_regular_file_code(colors, path.as_os_str().as_encoded_bytes(), None);
    }
    if kind == "ex" && !matches!(metadata, Some(FilenameMetadata::Annotated(_))) {
        // Measured GNU `ex` chain for filesystem executables: active verbatim,
        // inactive falls through to `mh` for multi-link files, then
        // suffix/`fi`; absent uses `01;32`.
        let multihardlink = path.and_then(|path| filesystem_multihardlink_style(path, colors));
        return ls_color_executable_fallback_code(
            colors,
            path.map(|path| path.as_os_str().as_encoded_bytes()),
            multihardlink.as_deref(),
        );
    }
    if kind == "su" {
        // Direct files use their own setgid bit when `su` is empty or reset.
        #[cfg(unix)]
        let setgid = path.is_some_and(filesystem_has_setgid_bit);
        #[cfg(not(unix))]
        let setgid = false;
        let executable = path.is_some_and(|path| {
            path.symlink_metadata()
                .is_ok_and(|metadata| metadata_is_executable(&metadata))
        });
        let multihardlink = path.and_then(|path| filesystem_multihardlink_style(path, colors));
        return filesystem_setuid_color_code(
            colors,
            setgid,
            executable,
            path.map(|path| path.as_os_str().as_encoded_bytes()),
            multihardlink.as_deref(),
        );
    }
    if kind == "sg" {
        if let Some(color) = ls_color_type_code(colors, "sg") {
            if !color.is_empty() && !ls_color_is_reset(&color) {
                return Some(color);
            }
            // Measured GNU Readline 8.3 p6: inactive `sg` on a non-executable
            // file resolves as a regular file, skipping `ex` for the
            // suffix/`fi`/`mh` chain below.
            let executable = path.is_some_and(|path| {
                path.symlink_metadata()
                    .is_ok_and(|metadata| metadata_is_executable(&metadata))
            });
            let path_bytes = path.map(|path| path.as_os_str().as_encoded_bytes());
            let multihardlink = path.and_then(|path| filesystem_multihardlink_style(path, colors));
            if !executable && let Some(path_bytes) = path_bytes {
                return ls_color_regular_file_code(colors, path_bytes, multihardlink.as_deref());
            }
            return ls_color_executable_fallback_code(colors, path_bytes, multihardlink.as_deref());
        }
        return Some("30;43".to_string());
    }
    let color = ls_color_type_code(colors, kind);
    if matches!(kind, "cd" | "bd") && color.is_none() {
        return Some("01;33".to_string());
    }
    if kind == "ln"
        && !matches!(metadata, Some(FilenameMetadata::Annotated(_)))
        && path.is_some_and(|path| fs::metadata(path).is_err())
    {
        // Measured GNU resolves a filesystem symlink with an unresolvable
        // target as an orphan before the `ln=target` target-class path: any
        // `stat` failure counts (missing target, loop, not-a-directory
        // component, denied access, or even a mid-race write), keying off
        // the failure itself. A present `or` value wins verbatim (even
        // empty, reset, or `target`), else a present `ln` value wins
        // verbatim, else the built-in `01;36` applies.
        if let Some(orphan) = ls_color_type_code(colors, "or") {
            return Some(orphan);
        }
        if let Some(link) = ls_color_type_code(colors, "ln") {
            return Some(link);
        }
        return Some("01;36".to_string());
    }
    if kind == "ln" && color.as_deref() == Some("target") {
        let (mut target_kind, target_mode) = match metadata {
            Some(FilenameMetadata::Annotated(CompletionFileKind::SymlinkWithTarget { target })) => {
                (target.color_class(), None)
            }
            Some(FilenameMetadata::Annotated(_)) => return None,
            _ => filesystem_symlink_target_color_class(path?)?,
        };
        // Measured GNU Readline 8.3 p6: under `ln=target`, a visible link with
        // more than one hard link whose target reaches the regular-file stage
        // (plain `fi`, or an inactive `ex`/`su`/`sg` class) uses an active
        // `mh` style. Active or built-in target classes, the `or` orphan
        // path above, and other target kinds keep their existing styles.
        let link_multihardlink = path.and_then(|path| filesystem_multihardlink_style(path, colors));
        if let Some(mode_color) = target_mode.and_then(|mode| {
            filesystem_symlink_target_mode_color_code(
                colors,
                mode,
                Some(replacement),
                link_multihardlink.as_deref(),
            )
        }) {
            match mode_color {
                SymlinkTargetModeColor::Color(color) => {
                    // `ex` fallthrough already resolved to suffix/`fi`/built-in
                    // (or regular-file fallback); other configured values stay
                    // verbatim, including the literal `target`.
                    return Some(color);
                }
                SymlinkTargetModeColor::RegularFileFallback => target_kind = "fi",
                SymlinkTargetModeColor::ContinueWithClass => {}
            }
        }
        // The pinned fixture measures visible-name suffix precedence for
        // links to regular files; a multi-link visible link uses `mh` first,
        // then the suffix. Leave missing and other target classes on their
        // existing target-class path.
        if target_kind == "fi" {
            if let Some(multihardlink) = link_multihardlink.as_deref() {
                return Some(multihardlink.to_owned());
            }
            if let Some(suffix) = ls_color_suffix_code(colors, replacement) {
                return Some(suffix);
            }
        }
        if matches!(target_kind, "tw" | "ow" | "st") {
            return directory_class_fallback_color_code(target_kind, colors, true);
        }
        if target_kind == "su" {
            let color = filesystem_setuid_color_code(
                colors,
                false,
                true,
                Some(replacement),
                link_multihardlink.as_deref(),
            );
            return color.filter(|color| color != "target");
        }
        let color = ls_color_type_code(colors, target_kind);
        if color.as_deref() == Some("target")
            && (target_kind != "ex" || matches!(metadata, Some(FilenameMetadata::Annotated(_))))
        {
            return None;
        }
        if target_kind == "ex" && !matches!(metadata, Some(FilenameMetadata::Annotated(_))) {
            // Measured GNU `ln=target` executable-target chain: active `ex`
            // verbatim, inactive falls through to `mh` for a multi-link
            // visible link, then the visible-name suffix (even empty) else
            // `fi`; absent uses `01;32` without the suffix.
            match color {
                Some(ex) if !ex.is_empty() && !ls_color_is_reset(&ex) => return Some(ex),
                Some(_) => {
                    return ls_color_regular_file_code(
                        colors,
                        replacement,
                        link_multihardlink.as_deref(),
                    );
                }
                None => return Some("01;32".to_string()),
            }
        }
        // Pinned GNU Readline 8.3 p6 defaults only these measured target
        // classes; other explicitly empty class values stay empty (executable
        // targets resolved above). A host-PTY probe pins `01;35` for socket
        // targets with an absent `so` entry, matching the direct default.
        return color.or_else(|| match target_kind {
            "di" => Some("01;34".to_string()),
            "ex" => Some("01;32".to_string()),
            "pi" => Some("33".to_string()),
            "so" => Some("01;35".to_string()),
            "cd" | "bd" => Some("01;33".to_string()),
            _ => None,
        });
    }
    color.or_else(|| match kind {
        "di" => Some("01;34".to_string()),
        "ex" => Some("01;32".to_string()),
        "ln" => Some("01;36".to_string()),
        // Bash's tested default for regular files is no visible SGR style.
        "fi" => None,
        // Pinned GNU Readline 8.3 p6 special-file defaults for empty/absent LS_COLORS.
        "pi" => Some("33".to_string()),
        "so" => Some("01;35".to_string()),
        _ => None,
    })
}

fn filename_is_executable(metadata: &fs::Metadata) -> bool {
    cfg!(unix) && metadata_is_executable(metadata)
}

fn ls_color_suffix_code(mut colors: &str, path: &[u8]) -> Option<String> {
    let mut suffix_color = None;
    while !colors.is_empty() {
        let key = colors.strip_prefix('*');
        let (suffix, tail) = key.map_or((None, colors), ls_color_suffix_key);
        let (entry, rest) = if key.is_some() {
            // Suffix values skip backslash-pairs like class values, so an
            // escaped colon there is not an entry boundary.
            match tail.strip_prefix('=') {
                Some(value) => match ls_color_class_value_separator(value) {
                    Some(end) => {
                        let (entry, rest) = tail.split_at(1 + end);
                        (entry, &rest[1..])
                    }
                    None => (tail, ""),
                },
                None => tail.split_once(':').unwrap_or((tail, "")),
            }
        } else {
            ls_color_entry(colors)
        };
        if key.is_some()
            && let Some(value) = entry.strip_prefix('=')
            && suffix.is_some_and(|suffix| path.ends_with(&suffix))
        {
            suffix_color = Some(ls_color_value_decode(value).into_owned());
        }
        colors = rest;
    }
    suffix_color
}

fn ls_color_regular_file_code(
    colors: &str,
    path: &[u8],
    multihardlink: Option<&str>,
) -> Option<String> {
    // A multi-link path with an active `mh` wins over the suffix and `fi`.
    if let Some(multihardlink) = multihardlink {
        return Some(multihardlink.to_owned());
    }
    // The last matching suffix takes precedence over the regular-file class.
    ls_color_suffix_code(colors, path).or_else(|| ls_color_type_code(colors, "fi"))
}

// Decode only suffix keys; class names stay literal while style values decode separately.
// Readline's get_funky_string stops at an unescaped ':' or '=' in a key.
fn ls_color_suffix_key(key: &str) -> (Option<Cow<'_, [u8]>>, &str) {
    let mut bytes = key.as_bytes().iter();
    let mut decoded = None;
    while let Some(&byte) = bytes.as_slice().first() {
        if matches!(byte, b':' | b'=') {
            break;
        }
        bytes.next();
        let byte = if matches!(byte, b'\\' | b'^') {
            let prefix_len = key.len() - bytes.len() - 1;
            decoded.get_or_insert_with(|| key.as_bytes()[..prefix_len].to_vec());
            let Some(byte) = ls_color_key_escape(byte, &mut bytes) else {
                return (None, &key[key.len() - bytes.len()..]);
            };
            byte
        } else {
            byte
        };
        if let Some(suffix) = &mut decoded {
            suffix.push(byte);
        }
    }
    let (literal, tail) = key.split_at(key.len() - bytes.len());
    let suffix = decoded.map_or(Cow::Borrowed(literal.as_bytes()), Cow::Owned);
    (Some(suffix), tail)
}

fn ls_color_key_escape(prefix: u8, bytes: &mut std::slice::Iter<'_, u8>) -> Option<u8> {
    if prefix == b'^' {
        let value = match *bytes.as_slice().first()? {
            b'?' => 0x7f,
            byte @ b'@'..=b'~' => byte & 0x1f,
            _ => return None,
        };
        bytes.next();
        return Some(value);
    }

    let (radix, mut value) = match *bytes.next()? {
        digit @ b'0'..=b'7' => (8, digit - b'0'),
        b'x' | b'X' => (16, 0),
        byte => {
            return Some(match byte {
                b'a' => 0x07,
                b'b' => 0x08,
                b'e' => 0x1b,
                b'f' => 0x0c,
                b'n' => b'\n',
                b'r' => b'\r',
                b't' => b'\t',
                b'v' => 0x0b,
                b'?' => 0x7f,
                b'_' => b' ',
                _ => byte,
            });
        }
    };
    while let Some(digit) = bytes
        .as_slice()
        .first()
        .and_then(|&byte| char::from(byte).to_digit(radix))
    {
        value = value.wrapping_mul(radix as u8).wrapping_add(digit as u8);
        bytes.next();
    }
    Some(value)
}

fn ls_color_entry(colors: &str) -> (&str, &str) {
    let bytes = colors.as_bytes();
    let mut index = 0;
    let equal = loop {
        match bytes.get(index) {
            Some(b'\\') => index = (index + 2).min(bytes.len()),
            Some(b':') => return (&colors[..index], &colors[index + 1..]),
            Some(b'=') => break Some(index),
            Some(_) => index += 1,
            None => break None,
        }
    };
    let Some(equal) = equal else {
        return (colors, "");
    };
    let value_start = equal + 1;
    let Some(end) = ls_color_class_value_separator(&colors[value_start..]) else {
        return (colors, "");
    };
    let (entry, rest) = colors.split_at(value_start + end);
    (entry, &rest[1..])
}

fn ls_color_class_value_separator(value: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\' && index + 1 < bytes.len() {
            index += 2;
        } else if bytes[index] == b':' {
            return Some(index);
        } else {
            index += 1;
        }
    }
    None
}

/// Decode GNU Readline `LS_COLORS` value escapes.
///
/// Host PTY probes (directory/suffix color listings) show class and suffix
/// values decoding the same escape set: `\a \b \e \f \n \r \t \v \\ \' \"`
/// `\?` map to single bytes, `\_` maps to a space, `\x` consumes all
/// following hex digits (value mod 256, zero digits yield NUL), `\0`-`\7`
/// consumes all following octal digits (mod 256), any other `\c` is `c`
/// itself, and a trailing lone `\` contributes nothing. GNU caret notation
/// applies too: `^@`-`^_` (either case) emit `toupper(c) & 0x1f` consuming both
/// bytes, `^?` emits DEL without consuming the `?` (it stays literal), and `^`
/// before any other byte — or at the end of the value — truncates the decoded
/// value there. Escapes decode to raw bytes, so adjacent escapes spelling
/// valid UTF-8 decode to that text (e.g. `\xC3\xA9` yields `"\u{e9}"`);
/// decoded bytes are encoded losslessly (marker scheme) so emission reproduces
/// them verbatim, including isolated `\x80`-`\xFF` bytes. The scan is a
/// single pass over the raw value bytes: a `^` byte produced by an escape
/// (e.g. `\x5e`) is emitted directly and never rescanned as a caret start,
/// while a caret operand is the next raw byte even when it is `\` (operand
/// `\` yields `0x1c`). Ordinary chars pass through as their UTF-8 bytes.
/// Literal marker chars are escaped (marker scheme) so emission reproduces
/// them verbatim like their escaped spelling.
/// This deliberately differs from the suffix-key caret parser
/// (`ls_color_key_escape`), where `^?` consumes the `?`, the operand range is
/// wider, and an invalid operand rejects the key instead of truncating.
pub(super) fn ls_color_value_decode(value: &str) -> Cow<'_, str> {
    if !value.contains('\\') && !value.contains('^') {
        if !value.contains(crate::buffer::RAW_BYTE_MARKER) {
            return Cow::Borrowed(value);
        }
        return Cow::Owned(crate::buffer::escape_raw_marker(value));
    }
    let bytes = value.as_bytes();
    let mut decoded: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'^' {
            // GNU caret notation over the next raw byte.
            let Some(&operand) = bytes.get(index + 1) else {
                // A trailing lone caret truncates the value.
                break;
            };
            if operand == b'?' {
                // DEL is emitted but `?` stays literal for the next step.
                decoded.push(0x7f);
                index += 1;
                continue;
            }
            if matches!(operand, b'@'..=b'_' | b'a'..=b'z') {
                decoded.push(operand.to_ascii_uppercase() & 0x1f);
                index += 2;
                continue;
            }
            // Any other operand truncates the value at the caret.
            break;
        }
        if bytes[index] != b'\\' {
            decoded.push(bytes[index]);
            index += 1;
            continue;
        }
        let Some(&next) = bytes.get(index + 1) else {
            // A trailing lone backslash contributes nothing on the host.
            break;
        };
        match next {
            b'a' => {
                decoded.push(7);
                index += 2;
            }
            b'b' => {
                decoded.push(8);
                index += 2;
            }
            b'e' => {
                decoded.push(27);
                index += 2;
            }
            b'f' => {
                decoded.push(12);
                index += 2;
            }
            b'n' => {
                decoded.push(b'\n');
                index += 2;
            }
            b'r' => {
                decoded.push(b'\r');
                index += 2;
            }
            b't' => {
                decoded.push(b'\t');
                index += 2;
            }
            b'v' => {
                decoded.push(11);
                index += 2;
            }
            b'?' => {
                decoded.push(127);
                index += 2;
            }
            b'_' => {
                decoded.push(b' ');
                index += 2;
            }
            b'x' | b'X' => {
                index += 2;
                let mut byte: u8 = 0;
                while let Some(&hex) = bytes.get(index) {
                    let Some(digit) = char::from(hex).to_digit(16) else {
                        break;
                    };
                    index += 1;
                    byte = byte.wrapping_mul(16).wrapping_add(digit as u8);
                }
                decoded.push(byte);
            }
            b'0'..=b'7' => {
                index += 1; // Step past the backslash; the loop takes the digits.
                let mut byte: u8 = 0;
                while let Some(&digit) = bytes.get(index) {
                    if !matches!(digit, b'0'..=b'7') {
                        break;
                    }
                    index += 1;
                    byte = byte.wrapping_mul(8).wrapping_add(digit - b'0');
                }
                decoded.push(byte);
            }
            _ => {
                let tail = &value[index + 1..];
                let escaped = tail.chars().next().expect("byte index follows `\\`");
                let mut buf = [0u8; 4];
                decoded.extend_from_slice(escaped.encode_utf8(&mut buf).as_bytes());
                index += 1 + escaped.len_utf8();
            }
        }
    }
    Cow::Owned(crate::buffer::bytes_lossless(&decoded))
}

fn ls_color_entries(mut colors: &str) -> impl Iterator<Item = (&str, &str)> {
    std::iter::from_fn(move || {
        loop {
            if colors.is_empty() {
                return None;
            }
            let (entry, rest) = ls_color_entry(colors);
            colors = rest;
            if let Some(entry) = entry.split_once('=') {
                return Some(entry);
            }
        }
    })
}

fn ls_color_spec_entry_is_valid(entry: &[u8]) -> bool {
    if entry.is_empty() {
        return true;
    }
    let Some(equal) = entry.iter().position(|&byte| byte == b'=') else {
        return false;
    };
    let key = &entry[..equal];
    if key.first() == Some(&b'*') {
        return true;
    }
    key.len() == 2
}

fn ls_color_spec_is_valid(colors: &str) -> bool {
    // Measured GNU Readline 8.3 p6 disables all coloring when any entry is
    // malformed: entries split at unescaped `:`, empty entries are tolerated,
    // and each non-empty entry needs `=` with a key that starts with `*` or
    // is exactly two bytes long.
    let bytes = colors.as_bytes();
    let mut index = 0;
    let mut start = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index = (index + 2).min(bytes.len());
            continue;
        }
        if bytes[index] == b':' {
            if !ls_color_spec_entry_is_valid(&bytes[start..index]) {
                return false;
            }
            index += 1;
            start = index;
            continue;
        }
        index += 1;
    }
    ls_color_spec_entry_is_valid(&bytes[start..])
}

fn ls_color_executable_fallback_code(
    colors: &str,
    path: Option<&[u8]>,
    multihardlink: Option<&str>,
) -> Option<String> {
    // Measured GNU Readline 8.3 p6 `ex` chain: active verbatim; present but
    // inactive (`""`, `0`, `00`) falls through to `mh` for a multi-link path,
    // then regular-file resolution on the path, or verbatim when no path is
    // available; absent uses `01;32`.
    match ls_color_type_code(colors, "ex") {
        Some(ex) if !ex.is_empty() && !ls_color_is_reset(&ex) => Some(ex),
        Some(ex) => match path {
            Some(path) => ls_color_regular_file_code(colors, path, multihardlink),
            None => Some(ex),
        },
        None => Some("01;32".to_string()),
    }
}

fn ls_color_is_reset(value: &str) -> bool {
    // Pinned GNU Readline 8.3 p6 treats exact `0`/`00` as inactive in the
    // measured `mh`/`su`/`sg`/`ex` paths, direct and target fallbacks, and
    // `tw`/`ow`/`st` classes.
    matches!(value, "0" | "00")
}

fn ls_color_type_code(colors: &str, kind: &str) -> Option<String> {
    let mut style = None;
    for (key, value) in ls_color_entries(colors) {
        if key == kind {
            style = Some(ls_color_value_decode(value).into_owned());
        }
    }
    style
}

pub(crate) fn ls_color_code_from_spec(
    name: &str,
    path: Option<&Path>,
    fallback_kind: &str,
    colors: &str,
) -> Option<String> {
    if !ls_color_spec_is_valid(colors) {
        return None;
    }
    let mut fallback = None;
    for (key, value) in ls_color_entries(colors) {
        if let Some(pattern) = key.strip_prefix('*')
            && (name.ends_with(pattern) || ls_colors_glob_match(pattern, name))
        {
            return Some(ls_color_value_decode(value).into_owned());
        }
        if key == "or"
            && let Some(path) = path
            && path.symlink_metadata().is_ok_and(|metadata| {
                metadata.file_type().is_symlink() && fs::metadata(path).is_err()
            })
        {
            return Some(ls_color_value_decode(value).into_owned());
        }
        if key == fallback_kind {
            fallback = Some(ls_color_value_decode(value).into_owned());
        }
    }
    fallback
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

fn ls_colors_glob_match(pattern: &str, value: &str) -> bool {
    glob_match(pattern, value)
}

pub(super) fn filename_candidate_prefix_len(
    candidate: &[u8],
    prefix: &[u8],
    opts: &FilenameOptions,
) -> Option<usize> {
    let locale_lowercase = if opts.ignore_case && opts.utf8_locale {
        opts.lc_ctype.as_deref().and_then(LocaleLowercase::new)
    } else {
        None
    };
    completion_prefix_len_bytes(candidate, prefix, opts, locale_lowercase.as_ref())
}

fn completion_prefix_matches_bytes(
    candidate: &[u8],
    prefix: &[u8],
    opts: &FilenameOptions,
    locale_lowercase: Option<&LocaleLowercase>,
) -> bool {
    completion_prefix_len_bytes(candidate, prefix, opts, locale_lowercase).is_some()
}

fn completion_prefix_len_bytes(
    candidate: &[u8],
    prefix: &[u8],
    opts: &FilenameOptions,
    locale_lowercase: Option<&LocaleLowercase>,
) -> Option<usize> {
    if candidate.starts_with(prefix) {
        return Some(prefix.len());
    }
    if !opts.ignore_case || candidate.len() < prefix.len() {
        return None;
    }
    if let Some(locale_lowercase) = locale_lowercase {
        return completion_prefix_len_utf8(candidate, prefix, opts.map_case, |character| {
            locale_lowercase.lowercase(character)
        });
    }
    candidate
        .iter()
        .zip(prefix.iter())
        .all(|(candidate, prefix)| completion_byte_eq(*candidate, *prefix, opts.map_case))
        .then_some(prefix.len())
}

#[cfg(test)]
fn completion_prefix_matches_utf8(
    candidate: &[u8],
    prefix: &[u8],
    map_case: bool,
    lowercase: impl FnMut(char) -> char,
) -> bool {
    completion_prefix_len_utf8(candidate, prefix, map_case, lowercase).is_some()
}

fn completion_prefix_len_utf8(
    candidate: &[u8],
    prefix: &[u8],
    map_case: bool,
    mut lowercase: impl FnMut(char) -> char,
) -> Option<usize> {
    let mut offset = 0;
    while offset < prefix.len() {
        match (
            decode_utf8_scalar(candidate, offset),
            decode_utf8_scalar(prefix, offset),
        ) {
            (Some((candidate_char, candidate_width)), Some((prefix_char, _))) => {
                let candidate_char = map_completion_case_char(candidate_char, map_case);
                let prefix_char = map_completion_case_char(prefix_char, map_case);
                if lowercase(candidate_char) != lowercase(prefix_char) {
                    return None;
                }
                offset += candidate_width;
            }
            _ => {
                if !completion_byte_eq(candidate[offset], prefix[offset], map_case) {
                    return None;
                }
                offset += 1;
            }
        }
    }
    (offset == prefix.len()).then_some(offset)
}

fn decode_utf8_scalar(bytes: &[u8], offset: usize) -> Option<(char, usize)> {
    let first = *bytes.get(offset)?;
    let width = match first {
        0x00..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    };
    let end = offset.checked_add(width)?;
    let scalar = std::str::from_utf8(bytes.get(offset..end)?)
        .ok()?
        .chars()
        .next()?;
    Some((scalar, width))
}

fn map_completion_case_char(character: char, map_case: bool) -> char {
    if map_case && character == '-' {
        '_'
    } else {
        character
    }
}

fn completion_byte_eq(candidate: u8, prefix: u8, map_case: bool) -> bool {
    let candidate = map_completion_case_byte(candidate, map_case);
    let prefix = map_completion_case_byte(prefix, map_case);
    completion_tolower_byte(candidate) == completion_tolower_byte(prefix)
}

fn map_completion_case_byte(byte: u8, map_case: bool) -> u8 {
    if map_case && byte == b'-' { b'_' } else { byte }
}

#[cfg(unix)]
fn completion_tolower_byte(byte: u8) -> u8 {
    let lowered = unsafe { libc::tolower(byte as libc::c_uchar as libc::c_int) };
    if (0..=u8::MAX as libc::c_int).contains(&lowered) {
        lowered as u8
    } else {
        byte
    }
}

#[cfg(not(unix))]
fn completion_tolower_byte(byte: u8) -> u8 {
    byte.to_ascii_lowercase()
}

pub(crate) fn glob_match(pattern: &str, value: &str) -> bool {
    fn inner(pattern: &[char], value: &[char]) -> bool {
        match (pattern.split_first(), value.split_first()) {
            (None, None) => true,
            (None, Some(_)) => false,
            (Some((&'\\', rest)), Some((&v, value_rest))) => {
                if let Some((&escaped, pattern_rest)) = rest.split_first() {
                    escaped == v && inner(pattern_rest, value_rest)
                } else {
                    v == '\\' && inner(rest, value_rest)
                }
            }
            (Some((&'*', rest)), _) => {
                inner(rest, value) || (!value.is_empty() && inner(pattern, &value[1..]))
            }
            (Some((&'?', rest)), Some((_, value_rest))) => inner(rest, value_rest),
            (Some((&'[', rest)), Some((&v, value_rest))) => {
                if let Some((matched, after_class)) = match_bracket_class(rest, v) {
                    matched && inner(after_class, value_rest)
                } else {
                    v == '[' && inner(rest, value_rest)
                }
            }
            (Some((&p, rest)), Some((&v, value_rest))) if p == v => inner(rest, value_rest),
            _ => false,
        }
    }
    inner(
        &pattern.chars().collect::<Vec<_>>(),
        &value.chars().collect::<Vec<_>>(),
    )
}

#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn glob_match_bytes(pattern: &[u8], value: &[u8]) -> bool {
    match (pattern.split_first(), value.split_first()) {
        (None, None) => true,
        (None, Some(_)) => false,
        (Some((&b'\\', rest)), Some((&v, value_rest))) => {
            if let Some((&escaped, pattern_rest)) = rest.split_first() {
                escaped == v && glob_match_bytes(pattern_rest, value_rest)
            } else {
                v == b'\\' && glob_match_bytes(rest, value_rest)
            }
        }
        (Some((&b'*', rest)), _) => {
            glob_match_bytes(rest, value)
                || (!value.is_empty() && glob_match_bytes(pattern, &value[1..]))
        }
        (Some((&b'?', rest)), Some((_, value_rest))) => glob_match_bytes(rest, value_rest),
        (Some((&b'[', rest)), Some((&v, value_rest))) => {
            if let Some((matched, after_class)) = match_bracket_class_bytes(rest, v) {
                matched && glob_match_bytes(after_class, value_rest)
            } else {
                v == b'[' && glob_match_bytes(rest, value_rest)
            }
        }
        (Some((&p, rest)), Some((&v, value_rest))) if p == v => glob_match_bytes(rest, value_rest),
        _ => false,
    }
}

pub(crate) fn glob_match_filename_bytes(pattern: &[u8], value: &[u8], utf8_locale: bool) -> bool {
    // Use character matching for valid UTF-8 patterns and names in UTF-8 locales.
    if utf8_locale
        && let (Ok(pattern), Ok(value)) = (std::str::from_utf8(pattern), std::str::from_utf8(value))
    {
        return glob_match(pattern, value);
    }
    glob_match_bytes(pattern, value)
}

#[cfg_attr(not(unix), allow(dead_code))]
fn match_bracket_class_bytes(pattern_after_open: &[u8], value: u8) -> Option<(bool, &[u8])> {
    let mut idx = 0;
    let mut negated = false;
    if matches!(pattern_after_open.first(), Some(b'!' | b'^')) {
        negated = true;
        idx += 1;
    }
    let mut matched = false;
    let mut saw_member = false;
    while idx < pattern_after_open.len() {
        let ch = pattern_after_open[idx];
        if ch == b'\\'
            && idx + 1 < pattern_after_open.len()
            && matches!(pattern_after_open[idx + 1], b'[' | b']')
        {
            saw_member = true;
            matched |= pattern_after_open[idx + 1] == value;
            idx += 2;
            continue;
        }
        if ch == b']' && saw_member {
            return Some((matched != negated, &pattern_after_open[idx + 1..]));
        }
        if ch == b'['
            && pattern_after_open.get(idx + 1) == Some(&b':')
            && let Some((class_matched, next_idx)) =
                match_posix_character_class_bytes(pattern_after_open, idx, value)
        {
            saw_member = true;
            matched |= class_matched;
            idx = next_idx;
            continue;
        }
        saw_member = true;
        if idx + 2 < pattern_after_open.len()
            && pattern_after_open[idx + 1] == b'-'
            && pattern_after_open[idx + 2] != b']'
        {
            let end = pattern_after_open[idx + 2];
            matched |= ch <= value && value <= end;
            idx += 3;
        } else {
            matched |= ch == value;
            idx += 1;
        }
    }
    None
}

fn match_posix_character_class_bytes(
    pattern: &[u8],
    idx: usize,
    value: u8,
) -> Option<(bool, usize)> {
    let mut end = idx + 2;
    while end + 1 < pattern.len() {
        if pattern[end] == b':' && pattern[end + 1] == b']' {
            let name = &pattern[idx + 2..end];
            let matched = match name {
                b"alnum" => value.is_ascii_alphanumeric(),
                b"alpha" => value.is_ascii_alphabetic(),
                b"ascii" => value.is_ascii(),
                b"blank" => matches!(value, b' ' | b'\t'),
                b"cntrl" => value.is_ascii_control(),
                b"digit" => value.is_ascii_digit(),
                b"graph" => value.is_ascii_graphic(),
                b"lower" => value.is_ascii_lowercase(),
                b"print" => value.is_ascii_graphic() || value == b' ',
                b"punct" => value.is_ascii_punctuation(),
                b"space" => matches!(value, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r'),
                b"upper" => value.is_ascii_uppercase(),
                b"xdigit" => value.is_ascii_hexdigit(),
                _ => return None,
            };
            return Some((matched, end + 2));
        }
        end += 1;
    }
    None
}

fn match_bracket_class(pattern_after_open: &[char], value: char) -> Option<(bool, &[char])> {
    let mut idx = 0;
    let mut negated = false;
    if matches!(pattern_after_open.first(), Some('!' | '^')) {
        negated = true;
        idx += 1;
    }
    let mut matched = false;
    let mut saw_member = false;
    while idx < pattern_after_open.len() {
        let ch = pattern_after_open[idx];
        if ch == '\\'
            && idx + 1 < pattern_after_open.len()
            && matches!(pattern_after_open[idx + 1], '[' | ']')
        {
            saw_member = true;
            matched |= pattern_after_open[idx + 1] == value;
            idx += 2;
            continue;
        }
        if ch == ']' && saw_member {
            return Some((matched != negated, &pattern_after_open[idx + 1..]));
        }
        if ch == '['
            && pattern_after_open.get(idx + 1) == Some(&':')
            && let Some((class_matched, next_idx)) =
                match_posix_character_class(pattern_after_open, idx, value)
        {
            saw_member = true;
            matched |= class_matched;
            idx = next_idx;
            continue;
        }
        saw_member = true;
        if idx + 2 < pattern_after_open.len()
            && pattern_after_open[idx + 1] == '-'
            && pattern_after_open[idx + 2] != ']'
        {
            let end = pattern_after_open[idx + 2];
            if ch <= value && value <= end {
                matched = true;
            }
            idx += 3;
        } else {
            if ch == value {
                matched = true;
            }
            idx += 1;
        }
    }
    None
}

fn match_posix_character_class(chars: &[char], idx: usize, value: char) -> Option<(bool, usize)> {
    let mut end = idx + 2;
    while end + 1 < chars.len() {
        if chars[end] == ':' && chars[end + 1] == ']' {
            let name = chars[idx + 2..end].iter().collect::<String>();
            let matched = match name.as_str() {
                "alnum" => value.is_alphanumeric(),
                "alpha" => value.is_alphabetic(),
                "ascii" => value.is_ascii(),
                "blank" => matches!(value, ' ' | '\t'),
                "cntrl" => value.is_control(),
                "digit" => value.is_ascii_digit(),
                "graph" => !value.is_whitespace() && !value.is_control(),
                "lower" => value.is_lowercase(),
                "print" => !value.is_control(),
                "punct" => value.is_ascii_punctuation(),
                "space" => value.is_whitespace(),
                "upper" => value.is_uppercase(),
                "xdigit" => value.is_ascii_hexdigit(),
                _ => return None,
            };
            return Some((matched, end + 2));
        }
        end += 1;
    }
    None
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
mod tests {
    use super::*;

    #[test]
    fn regular_file_colors_use_the_last_literal_suffix_before_fi() {
        let dir = tempfile::tempdir().expect("temp dir");
        let spec = "*.tar.gz=33:*.gz=32:*alpha.tx?=34:fi=31";
        for (name, expected) in [
            ("alpha.tar.gz", "32"),
            ("alpha.txt", "31"),
            ("alpha.GZ", "31"),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, b"").expect("write regular-file fixture");
            let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
            assert_eq!(
                filename_ls_color_code(b"al", &replacement, None, spec).as_deref(),
                Some(expected),
                "{name}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn filesystem_directory_classes_precede_measured_suffix_colors() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let plain = dir.path().join("match-dir.txt");
        let sticky = dir.path().join("match-sticky.txt");
        let other_writable = dir.path().join("match-ow.txt");
        let sticky_only = dir.path().join("match-st.txt");
        let file = dir.path().join("match-file.txt");
        fs::create_dir(&plain).expect("mkdir plain directory fixture");
        fs::create_dir(&sticky).expect("mkdir sticky directory fixture");
        fs::create_dir(&other_writable).expect("mkdir other-writable directory fixture");
        fs::create_dir(&sticky_only).expect("mkdir sticky-only directory fixture");
        fs::write(&file, b"").expect("write regular-file fixture");
        fs::set_permissions(&plain, fs::Permissions::from_mode(0o755))
            .expect("chmod plain directory fixture");
        fs::set_permissions(&sticky, fs::Permissions::from_mode(0o1777))
            .expect("chmod sticky directory fixture");
        fs::set_permissions(&other_writable, fs::Permissions::from_mode(0o777))
            .expect("chmod other-writable directory fixture");
        fs::set_permissions(&sticky_only, fs::Permissions::from_mode(0o1700))
            .expect("chmod sticky-only directory fixture");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644))
            .expect("chmod regular-file fixture");
        for (path, mode) in [
            (&plain, 0o755),
            (&sticky, 0o1777),
            (&other_writable, 0o777),
            (&sticky_only, 0o1700),
        ] {
            assert_eq!(
                fs::metadata(path)
                    .expect("stat directory fixture")
                    .permissions()
                    .mode()
                    & 0o7777,
                mode,
                "{} lost its mode",
                path.display()
            );
        }

        let fixtures = [
            ("match-dir.txt", &plain, CompletionFileKind::Directory),
            ("match-sticky.txt", &sticky, CompletionFileKind::Directory),
            (
                "match-ow.txt",
                &other_writable,
                CompletionFileKind::Directory,
            ),
            ("match-st.txt", &sticky_only, CompletionFileKind::Directory),
            ("match-file.txt", &file, CompletionFileKind::RegularFile),
        ];
        let cases: [(&str, [&str; 5]); 4] = [
            (
                "di=36:ow=33:st=35:*.txt=32",
                ["36", "30;42", "33", "35", "32"],
            ),
            ("*.txt=32", ["01;34", "30;42", "34;42", "37;44", "32"]),
            ("di=36:ow=:st=:*.txt=32", ["36", "30;42", "36", "36", "32"]),
            ("di=36:tw=:ow=:st=:*.txt=32", ["36", "36", "36", "36", "32"]),
        ];
        for (spec, expected) in cases {
            for ((name, path, kind), want) in fixtures.iter().zip(expected) {
                let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                    Some(want),
                    "{name} with LS_COLORS={spec:?}"
                );
                let metadata = FilenameMetadata::Filesystem {
                    path: path.to_path_buf(),
                    kind: *kind,
                    alias: false,
                };
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, Some(&metadata), spec).as_deref(),
                    Some(want),
                    "cached {name} with LS_COLORS={spec:?}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn regular_file_color_suffix_uses_path_bytes_not_display_escapes() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("alpha\x07");
        fs::write(&path, b"").expect("write regular-file fixture");
        let metadata = FilenameMetadata::Filesystem {
            path,
            kind: CompletionFileKind::RegularFile,
            alias: false,
        };
        for (spec, expected) in [
            ("*\x07=32:fi=31", "32"),
            ("*^G=33:fi=31", "33"),
            (r"*\a=33:fi=31", "33"),
            (r"*\007=33:fi=31", "33"),
            (r"*^G=33:*\x07=32:fi=31", "32"),
            (r"*\^G=33:fi=31", "31"),
        ] {
            assert_eq!(
                filename_ls_color_code(b"al", b"alpha\x07", Some(&metadata), spec).as_deref(),
                Some(expected),
                "{spec:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn regular_file_color_suffix_keys_accept_escaped_delimiters_and_non_utf8_bytes() {
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let spec = r"fi=31:*\:fi=33:*tag\=end=34:*\xFF=35";
        for (name, expected) in [
            (&b"alpha:fi"[..], "33"),
            (&b"alpha-tag=end"[..], "34"),
            (&b"alpha\xff"[..], "35"),
            (&b"alpha.txt"[..], "31"),
        ] {
            let path = dir.path().join(std::ffi::OsStr::from_bytes(name));
            fs::write(&path, b"").expect("write regular-file fixture");
            let metadata = FilenameMetadata::Filesystem {
                path,
                kind: CompletionFileKind::RegularFile,
                alias: false,
            };
            assert_eq!(
                filename_ls_color_code(b"al", name, Some(&metadata), spec).as_deref(),
                Some(expected),
                "{name:?}"
            );
        }
    }

    #[test]
    fn escaped_suffix_key_colons_do_not_create_class_entries() {
        assert_eq!(
            ls_color_type_code(r"cd=36:*foo\:cd=35", "cd").as_deref(),
            Some("36")
        );
    }

    #[test]
    fn non_suffix_class_values_decode_escaped_colons() {
        assert_eq!(
            ls_color_type_code(r"di=31\:1", "di").as_deref(),
            Some("31:1")
        );
        assert_eq!(
            ls_color_type_code(r"di=31\:1:di=", "di").as_deref(),
            Some("")
        );
        assert_eq!(
            ls_color_code_from_spec("directory", None, "di", r"di=31\:1"),
            Some("31:1".to_string())
        );
        assert_eq!(
            ls_color_regular_file_code(r"fi=31\:1", b"file", None).as_deref(),
            Some("31:1")
        );
        assert_eq!(
            ls_color_regular_file_code(r"fi=31\:1:*.txt=32", b"file.txt", None).as_deref(),
            Some("32")
        );
    }

    #[test]
    fn ls_color_values_decode_gnu_backslash_escapes() {
        // Single-letter escapes measured on the host PTY.
        assert_eq!(
            ls_color_type_code(r"di=3\a1", "di").as_deref(),
            Some("3\x071")
        );
        assert_eq!(
            ls_color_type_code(r"di=3\e1", "di").as_deref(),
            Some("3\x1b1")
        );
        assert_eq!(ls_color_type_code(r"di=\?", "di").as_deref(), Some("\x7f"));
        assert_eq!(ls_color_type_code(r"di=\q", "di").as_deref(), Some("q"));
        // An escaped backslash before the entry colon decodes to one backslash.
        assert_eq!(
            ls_color_type_code(r"di=31\\:fi=34", "di").as_deref(),
            Some("31\\")
        );
        // `\x` consumes all following hex digits, value mod 256.
        assert_eq!(
            ls_color_type_code(r"di=3\x411", "di").as_deref(),
            Some("3\u{11}")
        );
        // Adjacent escapes spelling valid UTF-8 and isolated high bytes both
        // round-trip verbatim through the lossless marker encoding.
        assert_eq!(
            ls_color_type_code(r"di=\xC3\xA9", "di")
                .as_deref()
                .map(crate::buffer::rendered_string_to_bytes),
            Some(vec![0xc3, 0xa9])
        );
        assert_eq!(
            ls_color_type_code(r"di=\xE9", "di")
                .as_deref()
                .map(crate::buffer::rendered_string_to_bytes),
            Some(vec![0xe9])
        );
        // Octal consumes all following octal digits, value mod 256.
        assert_eq!(ls_color_type_code(r"di=\1011", "di").as_deref(), Some("\t"));
        assert_eq!(
            ls_color_type_code(r"di=\00001", "di").as_deref(),
            Some("\x01")
        );
        // `\x` with no hex digits yields NUL; following chars stay literal.
        assert_eq!(
            ls_color_type_code(r"di=\xZ1", "di").as_deref(),
            Some("\0Z1")
        );
        // Unknown escapes decode to the escaped char itself.
        assert_eq!(ls_color_type_code(r"di=\cA", "di").as_deref(), Some("cA"));
        // A trailing lone backslash contributes nothing, matching the host.
        assert_eq!(ls_color_type_code("di=31\\", "di").as_deref(), Some("31"));
        // Suffix values decode identically.
        assert_eq!(
            ls_color_suffix_code(r"*file=\x33\x31", b"match-file").as_deref(),
            Some("31")
        );
        assert_eq!(
            ls_color_suffix_code(r"*file=3\a1", b"match-file").as_deref(),
            Some("3\x071")
        );
        // GNU caret notation measured on the host PTY: `^X` emits
        // `toupper(X) & 0x1f` (lowercase included), `^?` emits DEL while the
        // `?` stays literal, and `^` before anything else — or at the end of
        // the value — truncates the decoded value there. Byte-exact checks go
        // through `rendered_string_to_bytes` since NUL and DEL travel inside
        // the lossless encoding.
        for (spec, expected) in [
            (r"di=3^A1", b"3\x011".as_slice()),
            (r"di=3^G1", b"3\x071".as_slice()),
            (r"di=3^@1", b"3\x001".as_slice()),
            (r"di=3^[1", b"3\x1b1".as_slice()),
            (r"di=3^\1", b"3\x1c1".as_slice()),
            (r"di=3^]1", b"3\x1d1".as_slice()),
            (r"di=3^^1", b"3\x1e1".as_slice()),
            (r"di=3^_1", b"3\x1f1".as_slice()),
            (r"di=3^a1", b"3\x011".as_slice()),
            (r"di=3^z1", b"3\x1a1".as_slice()),
            (r"di=3^?1", b"3\x7f?1".as_slice()),
            (r"di=3^01", b"3".as_slice()),
            (r"di=3^ 1", b"3".as_slice()),
            ("di=3^", b"3".as_slice()),
            // `\_` is a space, overriding the generic `\c` rule.
            (r"di=3\_1", b"3 1".as_slice()),
            (r"di=3a\_b1", b"3a b1".as_slice()),
            // The backslash branch wins at its own position: `\^` stays
            // literal, and sequential `^^A` decodes left to right.
            (r"di=3\^A1", b"3^A1".as_slice()),
            (r"di=3^^^A1", b"3\x1e\x011".as_slice()),
            // An escape that produces `^` is emitted, never rescanned:
            // `\x5e` stops at the caret, then the raw `^A` decodes to 0x01.
            (r"di=\x5e^A", b"^\x01".as_slice()),
            // A caret operand is the next raw byte even when it is `\`.
            (r"di=3^\A1", b"3\x1cA1".as_slice()),
        ] {
            assert_eq!(
                ls_color_type_code(spec, "di")
                    .as_deref()
                    .map(crate::buffer::rendered_string_to_bytes),
                Some(expected.to_vec()),
                "{spec:?}"
            );
        }
        // Suffix values decode caret and `\_` escapes identically.
        assert_eq!(
            ls_color_suffix_code(r"*file=3^G1", b"match-file").as_deref(),
            Some("3\x071")
        );
        assert_eq!(
            ls_color_suffix_code(r"*file=3\_1", b"match-file").as_deref(),
            Some("3 1")
        );
    }

    #[test]
    fn ls_color_literal_markers_encode_like_escaped_bytes() {
        // A literal U+200B pair must emit the same terminal bytes as the
        // escaped spelling of the same raw byte sequence.
        let literal = "3\u{200b}\u{200b}1";
        // Trailing `1` is spelled `\x31`: `\x` consumes all following hex digits.
        let escaped = r"3\xe2\x80\x8b\xe2\x80\x8b\x31";
        // Ordinary values keep the borrowed fast path.
        assert!(matches!(ls_color_value_decode("01;34"), Cow::Borrowed(_)));
        assert_eq!(ls_color_value_decode("01;34").as_ref(), "01;34");
        // Direct decode: both spellings render to the same terminal bytes.
        let literal_decoded = ls_color_value_decode(literal);
        assert!(matches!(literal_decoded, Cow::Owned(_)));
        let escaped_decoded = ls_color_value_decode(escaped);
        assert_eq!(
            crate::buffer::rendered_string_to_bytes(literal_decoded.as_ref()),
            crate::buffer::rendered_string_to_bytes(escaped_decoded.as_ref()),
        );
        assert_eq!(
            crate::buffer::rendered_string_to_bytes(literal_decoded.as_ref()),
            "3\u{200b}\u{200b}1".as_bytes(),
        );
        // Class path (`di=`).
        let literal_spec = format!("di={literal}");
        let escaped_spec = format!("di={escaped}");
        let literal_color = ls_color_type_code(&literal_spec, "di").expect("literal di color");
        let escaped_color = ls_color_type_code(&escaped_spec, "di").expect("escaped di color");
        assert_eq!(
            crate::buffer::rendered_string_to_bytes(&literal_color),
            crate::buffer::rendered_string_to_bytes(&escaped_color),
        );
        // Suffix path (`*.txt=`).
        let literal_suffix = format!("*.txt={literal}");
        let escaped_suffix = format!("*.txt={escaped}");
        let literal_suffix_color =
            ls_color_suffix_code(&literal_suffix, b"file.txt").expect("literal suffix color");
        let escaped_suffix_color =
            ls_color_suffix_code(&escaped_suffix, b"file.txt").expect("escaped suffix color");
        assert_eq!(
            crate::buffer::rendered_string_to_bytes(&literal_suffix_color),
            crate::buffer::rendered_string_to_bytes(&escaped_suffix_color),
        );
        // Ordinary class and suffix values stay verbatim.
        assert_eq!(
            ls_color_type_code("di=01;34", "di").as_deref(),
            Some("01;34")
        );
        assert_eq!(
            ls_color_suffix_code("*.txt=01;34", b"file.txt").as_deref(),
            Some("01;34")
        );
    }

    #[test]
    fn annotated_filename_colors_use_portable_classes() {
        use CompletionFileKind::*;

        let color = |kind, spec| {
            let name = b"virtual-item";
            let candidate = CompletionCandidate::with_file_kind(name.to_vec(), None, kind);
            filename_ls_color_code(b"vi", name, candidate.filename_metadata(), spec)
        };
        let spec = "di=31:ln=32:ex=33:fi=34:pi=35:so=36:cd=37:bd=38;5;42";
        for (kind, expected) in [
            (Directory, Some("31")),
            (Symlink { to_directory: true }, Some("32")),
            (
                Symlink {
                    to_directory: false,
                },
                Some("32"),
            ),
            (Executable, Some("33")),
            (RegularFile, Some("34")),
            (Fifo, Some("35")),
            (Socket, Some("36")),
            (CharacterDevice, Some("37")),
            (BlockDevice, Some("38;5;42")),
            (Other, None),
        ] {
            assert_eq!(color(kind, spec).as_deref(), expected, "{kind:?}");
        }
        assert_eq!(color(Directory, "*item=37:di=31").as_deref(), Some("37"));
        assert_eq!(color(RegularFile, "*item=37:fi=34").as_deref(), Some("34"));
    }

    const LINK_TARGET_COLORS: &str =
        "ln=target:fi=31:ex=32:di=34:or=35:mi=36:pi=37:so=38:cd=39:bd=40";

    #[test]
    fn annotated_symlink_target_colors_keep_link_markers() {
        use CompletionFileKind::{Symlink, SymlinkWithTarget};
        use SymlinkTargetKind::*;

        let name = b"virtual-link";
        for (kind, expected) in [
            (SymlinkWithTarget { target: Directory }, Some("34")),
            (SymlinkWithTarget { target: Executable }, Some("32")),
            (
                SymlinkWithTarget {
                    target: RegularFile,
                },
                Some("31"),
            ),
            (SymlinkWithTarget { target: Missing }, Some("35")),
            (SymlinkWithTarget { target: Fifo }, Some("37")),
            (SymlinkWithTarget { target: Socket }, Some("38")),
            (
                SymlinkWithTarget {
                    target: CharacterDevice,
                },
                Some("39"),
            ),
            (
                SymlinkWithTarget {
                    target: BlockDevice,
                },
                Some("40"),
            ),
            (Symlink { to_directory: true }, None),
            (
                Symlink {
                    to_directory: false,
                },
                None,
            ),
        ] {
            let candidate = CompletionCandidate::with_file_kind(name.to_vec(), None, kind);
            let metadata = candidate.filename_metadata();
            let color = |spec| filename_ls_color_code(b"vi", name, metadata, spec);
            assert_eq!(color(LINK_TARGET_COLORS).as_deref(), expected, "{kind:?}");
            assert_eq!(color("ln=36").as_deref(), Some("36"), "{kind:?}");
            assert_eq!(
                color(
                    "ln=target:di=target:ex=target:fi=target:or=target:pi=target:so=target:cd=target:bd=target"
                ),
                None
            );
            assert_eq!(
                crate::hooks::with_detached_hook_editor(|editor| filename_visible_stats_marker(
                    b"vi",
                    name,
                    metadata,
                    &mut (),
                    editor
                )),
                Some('@')
            );
        }
        let executable = CompletionCandidate::with_file_kind(
            name.to_vec(),
            None,
            SymlinkWithTarget { target: Executable },
        );
        assert_eq!(
            filename_ls_color_code(b"vi", name, executable.filename_metadata(), "ln=target:ex=",)
                .as_deref(),
            Some(""),
            "annotated targets retain the Sushline empty-class style"
        );
    }

    #[test]
    fn annotated_symlink_targets_use_measured_default_colors() {
        use CompletionFileKind::SymlinkWithTarget;
        use SymlinkTargetKind::{BlockDevice, Directory, Missing, RegularFile, Socket};

        let name = b"virtual-link";
        let color = |kind, spec| {
            let candidate = CompletionCandidate::with_file_kind(name.to_vec(), None, kind);
            let metadata = candidate.filename_metadata();
            filename_ls_color_code(b"vi", name, metadata, spec)
        };
        let directory = SymlinkWithTarget { target: Directory };
        assert_eq!(color(directory, "ln=target").as_deref(), Some("01;34"));
        assert_eq!(color(directory, "ln=target:di=").as_deref(), Some(""));
        assert_eq!(color(directory, "ln=target:di=34").as_deref(), Some("34"));

        let block_device = SymlinkWithTarget {
            target: BlockDevice,
        };
        assert_eq!(color(block_device, "ln=target").as_deref(), Some("01;33"));
        assert_eq!(color(block_device, "ln=target:bd=").as_deref(), Some(""));
        assert_eq!(
            color(block_device, "ln=target:bd=32").as_deref(),
            Some("32")
        );

        let socket = SymlinkWithTarget { target: Socket };
        assert_eq!(color(socket, "ln=target").as_deref(), Some("01;35"));
        assert_eq!(color(socket, "ln=target:so=").as_deref(), Some(""));
        assert_eq!(
            color(SymlinkWithTarget { target: Missing }, "ln=target",),
            None
        );

        assert_eq!(
            color(
                SymlinkWithTarget {
                    target: RegularFile,
                },
                "ln=target",
            ),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn filesystem_symlink_target_colors_require_a_measured_target_class() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{FileTypeExt, PermissionsExt, symlink};
        use std::os::unix::net::UnixListener;
        use std::path::Path;

        let dir = tempfile::tempdir().expect("temp dir");
        fs::create_dir(dir.path().join("dir")).unwrap();
        for (name, mode) in [
            ("file", 0o644),
            ("exec", 0o755),
            ("setuid-exec", 0o4755),
            ("setgid-exec", 0o2755),
            ("both-exec", 0o6755),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, b"").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            let actual = fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
            assert_eq!(actual, mode, "{name} lost its mode");
        }
        let fifo = dir.path().join("fifo");
        let fifo_c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: the path is a NUL-terminated temporary fixture path and the
        // mode is a valid permission mask; the FIFO is removed with the tempdir.
        assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
        let _socket = UnixListener::bind(dir.path().join("socket")).unwrap();
        let sticky_dir = dir.path().join("sticky-dir");
        fs::create_dir(&sticky_dir).unwrap();
        fs::set_permissions(&sticky_dir, fs::Permissions::from_mode(0o1777)).unwrap();
        symlink("dir", dir.path().join("match-plain-dir")).unwrap();
        symlink("sticky-dir", dir.path().join("match-sticky-dir")).unwrap();
        symlink("setuid-exec", dir.path().join("match-setuid-exec")).unwrap();
        symlink("setgid-exec", dir.path().join("match-setgid-exec")).unwrap();
        symlink("both-exec", dir.path().join("match-both-exec")).unwrap();
        for (name, expected) in [
            ("match-plain-dir", Some("36")),
            ("match-sticky-dir", Some("32")),
        ] {
            let replacement =
                os_str_to_completion_bytes(dir.path().join(name).as_os_str()).unwrap();
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, "ln=target:di=36:tw=32",)
                    .as_deref(),
                expected,
                "{name} with mode-aware target colors"
            );
        }
        let replacement =
            os_str_to_completion_bytes(dir.path().join("match-setuid-exec").as_os_str()).unwrap();
        assert_eq!(
            filename_ls_color_code(b"mat", &replacement, None, "ln=target:ex=35:su=31").as_deref(),
            Some("31"),
            "mode-04755 executable target uses its measured `su` class"
        );
        for (spec, expected) in [
            ("ln=target", Some("37;41")),
            ("ln=target:ex=35", Some("37;41")),
            ("ln=target:ex=35:su=", Some("35")),
            ("ln=target:ex=35:su=0", Some("35")),
            ("ln=target:ex=35:su=00", Some("35")),
        ] {
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                expected,
                "mode-04755 executable target with LS_COLORS={spec:?}"
            );
        }
        for (target, name, expected) in [
            (Some("dir"), "match-dir", Some("34")),
            (Some("exec"), "match-exec", Some("32")),
            (Some("file"), "match-file", Some("31")),
            (Some("missing"), "match-missing", Some("35")),
            (Some("fifo"), "match-fifo", Some("37")),
            (Some("socket"), "match-socket", Some("38")),
            // A self-loop fails `stat` with ELOOP, so GNU styles it as an
            // orphan like the dangling link above.
            (Some("match-loop"), "match-loop", Some("35")),
            (None, "match-absent", None),
        ] {
            let path = dir.path().join(name);
            if let Some(target) = target {
                symlink(target, &path).unwrap();
            }
            let replacement = os_str_to_completion_bytes(path.as_os_str()).unwrap();
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, LINK_TARGET_COLORS).as_deref(),
                expected,
                "{name}"
            );
        }
        let target_names = ["match-exec", "match-setgid-exec", "match-both-exec"];
        for (name, expected) in target_names.iter().zip(["35", "31", "33"]) {
            let replacement =
                os_str_to_completion_bytes(dir.path().join(name).as_os_str()).unwrap();
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, "ln=target:ex=35:sg=31:su=33",)
                    .as_deref(),
                Some(expected),
                "{name} with measured executable-target classes"
            );
            assert_eq!(
                crate::hooks::with_detached_hook_editor(|editor| filename_visible_stats_marker(
                    b"mat",
                    &replacement,
                    None,
                    &mut (),
                    editor
                )),
                Some('@'),
                "{name} keeps the symlink marker"
            );
        }
        let target_fallback_cases: [(&str, [&str; 3]); 9] = [
            ("ln=target:ex=35", ["35", "30;43", "37;41"]),
            ("ln=target:ex=35:sg=:su=", ["35", "35", "35"]),
            ("ln=target:ex=35:sg=0:su=00", ["35", "35", "35"]),
            ("ln=target:ex=35:su=", ["35", "30;43", "30;43"]),
            ("ln=target:ex=35:su=00", ["35", "30;43", "30;43"]),
            ("ln=target:ex=35:sg=31", ["35", "31", "37;41"]),
            ("ln=target:ex=35:sg=31:su=", ["35", "31", "31"]),
            ("ln=target:ex=35:sg=31:su=0", ["35", "31", "31"]),
            ("ln=target:ex=35:sg=0:su=33", ["35", "35", "33"]),
        ];
        for (spec, expected) in target_fallback_cases {
            for (name, want) in target_names.iter().zip(expected) {
                let replacement =
                    os_str_to_completion_bytes(dir.path().join(name).as_os_str()).unwrap();
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                    Some(want),
                    "{name} with target fallback map {spec:?}"
                );
                assert_eq!(
                    crate::hooks::with_detached_hook_editor(
                        |editor| filename_visible_stats_marker(
                            b"mat",
                            &replacement,
                            None,
                            &mut (),
                            editor
                        )
                    ),
                    Some('@'),
                    "{name} keeps the symlink marker with {spec:?}"
                );
            }
        }
        for (spec, expected) in [
            ("ln=target:ex=:sg=:su=", None),
            ("ln=target:ex=target:sg=:su=", Some("target")),
        ] {
            for name in target_names {
                let replacement =
                    os_str_to_completion_bytes(dir.path().join(name).as_os_str()).unwrap();
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                    expected,
                    "{name} with filesystem executable-target fallback {spec:?}"
                );
            }
        }
        let annotated = FilenameMetadata::Annotated(CompletionFileKind::SymlinkWithTarget {
            target: SymlinkTargetKind::Executable,
        });
        assert_eq!(
            filename_ls_color_code(
                b"mat",
                b"match-annotated-exec",
                Some(&annotated),
                "ln=target:ex=target",
            )
            .as_deref(),
            None,
            "portable annotated target retains the non-filesystem sentinel behavior"
        );
        if Path::new("/dev/null")
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.file_type().is_char_device())
        {
            let path = dir.path().join("match-char");
            symlink("/dev/null", &path).unwrap();
            let replacement = os_str_to_completion_bytes(path.as_os_str()).unwrap();
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, LINK_TARGET_COLORS).as_deref(),
                Some("39"),
                "character-device target"
            );
        }
        for (name, spec, expected) in [
            ("match-dir", "ln=target", Some("01;34")),
            ("match-exec", "ln=target", Some("01;32")),
            ("match-fifo", "ln=target", Some("33")),
            ("match-socket", "ln=target", Some("01;35")),
            ("match-char", "ln=target", Some("01;33")),
            ("match-dir", "ln=target:di=", Some("")),
            ("match-exec", "ln=target:ex=", None),
            ("match-fifo", "ln=target:pi=", Some("")),
            ("match-socket", "ln=target:so=", Some("")),
            ("match-socket", "ln=target:so=0", Some("0")),
            ("match-socket", "ln=target:so=00", Some("00")),
            ("match-char", "ln=target:cd=", Some("")),
            ("match-file", "ln=target", None),
        ] {
            let replacement =
                os_str_to_completion_bytes(dir.path().join(name).as_os_str()).unwrap();
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                expected,
                "{name} with LS_COLORS={spec:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn ln_target_suffix_precedence_uses_the_visible_link_spelling() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("target.txt"), b"").expect("write target.txt");
        fs::write(dir.path().join("target.bin"), b"").expect("write target.bin");
        for (name, target) in [
            ("match-target-suffix", "target.txt"),
            ("match-class", "target.bin"),
            ("match-link-suffix.txt", "target.bin"),
            ("match-both-suffixes.txt", "target.txt"),
            ("match-broken.txt", "missing-target"),
        ] {
            symlink(target, dir.path().join(name)).expect("link fixture");
        }
        fs::write(dir.path().join("match-unmarked-control"), b"").expect("write control");
        let spec = "ln=target:*.txt=32:fi=31";
        for (name, expected) in [
            ("match-both-suffixes.txt", Some("32")),
            ("match-link-suffix.txt", Some("32")),
            ("match-target-suffix", Some("31")),
            ("match-class", Some("31")),
            ("match-unmarked-control", Some("31")),
        ] {
            let replacement =
                os_str_to_completion_bytes(dir.path().join(name).as_os_str()).unwrap();
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                expected,
                "{name} with LS_COLORS={spec:?}"
            );
        }
        // An explicitly empty visible-link suffix stays empty.
        let link = os_str_to_completion_bytes(dir.path().join("match-link-suffix.txt").as_os_str())
            .unwrap();
        assert_eq!(
            filename_ls_color_code(b"mat", &link, None, "ln=target:*.txt=:fi=31").as_deref(),
            Some(""),
            "empty visible-link suffix stays empty"
        );
        // Preserve the existing missing-target `or` class outside the
        // measured regular-file suffix case.
        let broken =
            os_str_to_completion_bytes(dir.path().join("match-broken.txt").as_os_str()).unwrap();
        assert_eq!(
            filename_ls_color_code(b"mat", &broken, None, "ln=target:*.txt=32:or=35").as_deref(),
            Some("35"),
            "missing target retains its `or` class"
        );
    }

    #[cfg(unix)]
    #[test]
    fn filesystem_orphan_symlink_colors_prefer_or_over_ln() {
        use std::os::unix::fs::symlink;

        // Measured GNU resolves a filesystem symlink with an unresolvable
        // target as an orphan before the `ln=target` target-class path: a
        // present `or` value wins verbatim, else a present `ln` value wins
        // verbatim, else the built-in `01;36` applies. `mi` is ignored.
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("match-file"), b"").expect("write target");
        symlink("match-file", dir.path().join("match-link")).expect("link fixture");
        symlink("missing-target", dir.path().join("match-orphan")).expect("orphan fixture");
        let orphan =
            os_str_to_completion_bytes(dir.path().join("match-orphan").as_os_str()).unwrap();
        let link = os_str_to_completion_bytes(dir.path().join("match-link").as_os_str()).unwrap();
        let orphan_metadata = FilenameMetadata::Filesystem {
            path: dir.path().join("match-orphan"),
            kind: CompletionFileKind::Symlink {
                to_directory: false,
            },
            alias: false,
        };
        for (spec, expected) in [
            ("ln=36:or=31:fi=34", "31"),
            ("ln=36:or=:fi=34", ""),
            ("ln=36:or=0:fi=34", "0"),
            ("ln=36:or=00:fi=34", "00"),
            ("ln=36:or=target:fi=34", "target"),
            ("ln=target:or=31:fi=34", "31"),
            ("ln=target:fi=34", "target"),
            ("ln=36:fi=34", "36"),
            ("ln=:fi=34", ""),
            ("or=31:fi=34", "31"),
            ("ln=36:or=31:mi=33:fi=34", "31"),
            ("ln=36:mi=33:fi=34", "36"),
            ("fi=34", "01;36"),
            ("", "01;36"),
        ] {
            assert_eq!(
                filename_ls_color_code(b"mat", &orphan, None, spec).as_deref(),
                Some(expected),
                "orphan with LS_COLORS={spec:?}"
            );
            assert_eq!(
                filename_ls_color_code(b"mat", &orphan, Some(&orphan_metadata), spec).as_deref(),
                Some(expected),
                "cached orphan with LS_COLORS={spec:?}"
            );
        }
        // A non-orphan symlink keeps the existing `ln`/target behavior.
        for (spec, expected) in [
            ("ln=36:or=31:fi=34", "36"),
            ("ln=target:or=31:fi=34", "34"),
            ("ln=target:fi=34", "34"),
            ("or=31:fi=34", "01;36"),
        ] {
            assert_eq!(
                filename_ls_color_code(b"mat", &link, None, spec).as_deref(),
                Some(expected),
                "link with LS_COLORS={spec:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn filesystem_unresolvable_symlink_targets_share_orphan_style() {
        use std::os::unix::fs::symlink;

        // Measured GNU treats any `stat` failure behind a symlink as an
        // orphan, not just a missing target: a self-loop (ELOOP) and a link
        // through a regular file (ENOTDIR) take the same `or` path as a
        // dangling link.
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("match-file"), b"").expect("write target");
        symlink("match-file", dir.path().join("match-valid")).expect("link fixture");
        symlink("missing-target", dir.path().join("match-dangling")).expect("dangling fixture");
        symlink("match-loop", dir.path().join("match-loop")).expect("loop fixture");
        fs::write(dir.path().join("hostfile"), b"").expect("write host file");
        symlink("hostfile/inner", dir.path().join("match-notdir")).expect("notdir fixture");
        assert_eq!(
            fs::metadata(dir.path().join("match-dangling"))
                .expect_err("dangling link must not resolve")
                .kind(),
            ErrorKind::NotFound,
            "dangling link fails with ENOENT"
        );
        let mut orphans = Vec::new();
        for name in ["match-dangling", "match-loop", "match-notdir"] {
            let err = fs::metadata(dir.path().join(name)).expect_err("link must not resolve");
            if name != "match-dangling" {
                assert_ne!(
                    err.kind(),
                    ErrorKind::NotFound,
                    "{name} must fail without ENOENT"
                );
            }
            orphans.push(
                os_str_to_completion_bytes(dir.path().join(name).as_os_str()).expect("path bytes"),
            );
        }
        let valid = os_str_to_completion_bytes(dir.path().join("match-valid").as_os_str())
            .expect("path bytes");
        for orphan in &orphans {
            for (spec, expected) in [
                ("ln=36:or=31", "31"),
                ("or=31", "31"),
                ("ln=target", "target"),
                ("ln=target:or=31", "31"),
            ] {
                assert_eq!(
                    filename_ls_color_code(b"mat", orphan, None, spec).as_deref(),
                    Some(expected),
                    "orphan with LS_COLORS={spec:?}"
                );
            }
        }
        // A resolvable link keeps the existing `ln`/target behavior.
        for (spec, expected) in [
            ("ln=36:or=31:fi=34", "36"),
            ("or=31:fi=34", "01;36"),
            ("ln=target:or=31:fi=34", "34"),
        ] {
            assert_eq!(
                filename_ls_color_code(b"mat", &valid, None, spec).as_deref(),
                Some(expected),
                "valid link with LS_COLORS={spec:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn filesystem_permission_denied_symlink_target_uses_orphan_style() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        // A link whose target `stat` fails with EACCES is an orphan too. The
        // permission gate does not hold for privileged users, so detect that
        // behaviorally and skip instead of asserting on a resolved link.
        let dir = tempfile::tempdir().expect("temp dir");
        let denied = dir.path().join("denied-dir");
        fs::create_dir(&denied).expect("denied dir");
        fs::write(denied.join("target"), b"").expect("write target");
        symlink("denied-dir/target", dir.path().join("match-eacces")).expect("eacces fixture");
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).expect("chmod denied dir");
        let restore = || fs::set_permissions(&denied, fs::Permissions::from_mode(0o700));
        if fs::metadata(denied.join("target")).is_ok() {
            restore().expect("restore denied dir");
            eprintln!(
                "Skipping EACCES orphan fixture: permission gate does not hold (privileged user?)"
            );
            return;
        }
        assert_eq!(
            fs::metadata(dir.path().join("match-eacces"))
                .expect_err("link must not resolve")
                .kind(),
            ErrorKind::PermissionDenied,
            "denied link must fail with EACCES"
        );
        let link = os_str_to_completion_bytes(dir.path().join("match-eacces").as_os_str())
            .expect("path bytes");
        for (spec, expected) in [
            ("ln=36:or=31", "31"),
            ("ln=target", "target"),
            ("ln=target:or=31", "31"),
        ] {
            assert_eq!(
                filename_ls_color_code(b"mat", &link, None, spec).as_deref(),
                Some(expected),
                "EACCES orphan with LS_COLORS={spec:?}"
            );
        }
        restore().expect("restore denied dir");
    }

    #[test]
    fn annotated_devices_use_visible_markers_and_color_fallbacks() {
        use CompletionFileKind::{BlockDevice, CharacterDevice};

        let name = b"virtual-device";
        for (kind, marker) in [(CharacterDevice, '%'), (BlockDevice, '#')] {
            let candidate = CompletionCandidate::with_file_kind(name.to_vec(), None, kind);
            let metadata = candidate.filename_metadata();
            assert_eq!(
                crate::hooks::with_detached_hook_editor(|editor| filename_visible_stats_marker(
                    b"vi",
                    name,
                    metadata,
                    &mut (),
                    editor
                )),
                Some(marker)
            );
            for spec in ["", "fi=31"] {
                assert_eq!(
                    filename_ls_color_code(b"vi", name, metadata, spec).as_deref(),
                    Some("01;33"),
                    "{kind:?} with LS_COLORS={spec:?}"
                );
            }
            assert_eq!(
                filename_ls_color_code(b"vi", name, metadata, "cd=:bd=").as_deref(),
                Some(""),
                "an explicitly empty class stays empty for {kind:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn dev_null_is_classified_as_a_character_device() {
        use std::os::unix::fs::FileTypeExt;

        let path = Path::new("/dev/null");
        if !path
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.file_type().is_char_device())
        {
            eprintln!("Skipping character-device fixture: /dev/null is not a character device");
            return;
        }
        assert_eq!(
            CompletionFileKind::read(path),
            CompletionFileKind::CharacterDevice
        );
        assert_eq!(
            filename_ls_color_code(b"/dev/nul", b"/dev/null", None, "bd=35:cd=36").as_deref(),
            Some("36")
        );
    }

    #[cfg(unix)]
    #[test]
    fn executable_files_use_measured_setuid_and_setgid_classes() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let spec = "fi=34:ex=32:su=33:sg=35";
        for (name, mode, expected) in [
            ("match-plain", 0o755, "32"),
            ("match-setuid", 0o4755, "33"),
            ("match-setgid", 0o2755, "35"),
            ("match-both", 0o6755, "33"),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, b"").expect("write executable fixture");
            fs::set_permissions(&path, fs::Permissions::from_mode(mode))
                .expect("chmod executable fixture");
            let actual = fs::metadata(&path)
                .expect("stat executable fixture")
                .permissions()
                .mode()
                & 0o7777;
            assert_eq!(actual, mode, "{name} lost its mode");
            let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                Some(expected),
                "{name}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn executable_files_fall_back_without_setuid_setgid_class() {
        use std::os::unix::fs::PermissionsExt;

        // Measured GNU Readline 8.3 p6 fallbacks for the same four
        // executable modes: absent `su`/`sg` keeps `37;41`/`30;43`,
        // explicit-empty or reset-valued `su`/`sg` falls through to the next
        // measured class, and empty LS_COLORS uses `01;32` for plain files.
        let dir = tempfile::tempdir().expect("temp dir");
        let fixtures = [
            ("match-plain", 0o755),
            ("match-setuid", 0o4755),
            ("match-setgid", 0o2755),
            ("match-both", 0o6755),
        ];
        for (name, mode) in fixtures {
            let path = dir.path().join(name);
            fs::write(&path, b"").expect("write fallback fixture");
            fs::set_permissions(&path, fs::Permissions::from_mode(mode))
                .expect("chmod fallback fixture");
            let actual = fs::metadata(&path)
                .expect("stat fallback fixture")
                .permissions()
                .mode()
                & 0o7777;
            assert_eq!(actual, mode, "{name} lost its mode");
        }
        let cases: [(&str, [&str; 4]); 5] = [
            ("ex=32", ["32", "37;41", "30;43", "37;41"]),
            ("ex=32:su=:sg=", ["32", "32", "32", "32"]),
            ("ex=35:sg=0:su=00", ["35", "35", "35", "35"]),
            ("ex=35:sg=00:su=00", ["35", "35", "35", "35"]),
            ("", ["01;32", "37;41", "30;43", "37;41"]),
        ];
        for (spec, expected) in cases {
            for ((name, _), want) in fixtures.iter().zip(expected.iter()) {
                let path = dir.path().join(name);
                let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                    Some(*want),
                    "{name} with LS_COLORS={spec:?}"
                );
                let metadata = FilenameMetadata::Filesystem {
                    path: path.clone(),
                    kind: CompletionFileKind::Executable,
                    alias: false,
                };
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, Some(&metadata), spec).as_deref(),
                    Some(*want),
                    "cached {name} with LS_COLORS={spec:?}"
                );
            }
        }
    }

    #[test]
    fn ls_color_malformed_spec_disables_all_coloring() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("match.txt");
        fs::write(&path, b"").expect("write regular-file fixture");
        let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
        let color = |spec| filename_ls_color_code(b"mat", &replacement, None, spec);
        for (spec, expected) in [
            ("fi=34", Some("34")),
            ("fi=34:", Some("34")),
            (":fi=34", Some("34")),
            ("fi=34::*.txt=33", Some("33")),
            ("*=31:fi=34", Some("31")),
            ("\u{e9}=32:fi=34", Some("34")),
            (r"f\=i=34:fi=35", Some("35")),
            (r"\*=32:fi=34", Some("34")),
            (r"di=31\\:fi=34", Some("34")),
            ("xx=32:fi=34", Some("34")),
            ("", None),
        ] {
            assert!(
                ls_color_spec_is_valid(spec),
                "valid spec rejected: {spec:?}"
            );
            assert_eq!(color(spec).as_deref(), expected, "valid spec {spec:?}");
            assert_eq!(
                ls_color_code_from_spec("match.txt", None, "fi", spec).as_deref(),
                expected,
                "valid spec via code_from_spec {spec:?}"
            );
        }
        assert!(ls_color_spec_is_valid("**=32:fi=34"));
        assert_eq!(
            color("**=32:fi=34").as_deref(),
            Some("34"),
            "double-star suffix stays literal"
        );
        for spec in [
            ".txt=32:fi=34",
            "fi=34:.txt=32",
            "f=32:fi=34",
            "afi=34:fi=35",
            "fi34:*.txt=32",
            "ab:fi=34",
            "fi=34:*",
            "fi=34:*ab",
            "*.txt=32:badentry",
            r"f\:i=34:fi=35",
            r"ab\=cd=32:fi=34",
            "\u{e9}\u{e9}=32:fi=34",
            "=32:fi=34",
            "a*b=32:fi=34",
            "readline-colored-completion-prefix=35:fi=34",
            ".txt=32",
        ] {
            assert!(
                !ls_color_spec_is_valid(spec),
                "invalid spec accepted: {spec:?}"
            );
            assert_eq!(color(spec), None, "malformed spec {spec:?}");
            assert_eq!(
                ls_color_code_from_spec("match.txt", None, "fi", spec),
                None,
                "malformed spec via code_from_spec {spec:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn executable_su_sg_inactive_colors_fall_through_to_suffix() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = tempfile::tempdir().expect("temp dir");
        for (name, mode) in [
            ("match-exec.txt", 0o755),
            ("match-su.txt", 0o4755),
            ("match-sg.txt", 0o2755),
            ("match.txt", 0o644),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, b"").expect("write fixture");
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod fixture");
            assert_eq!(
                fs::metadata(&path)
                    .expect("stat fixture")
                    .permissions()
                    .mode()
                    & 0o7777,
                mode,
                "{name} lost its mode"
            );
        }
        symlink("match-exec.txt", dir.path().join("match-lex.txt")).expect("link fixture");
        let replacement = |name: &str| {
            os_str_to_completion_bytes(dir.path().join(name).as_os_str()).expect("path bytes")
        };
        for (name, spec, expected) in [
            ("match-exec.txt", "ex=:*.txt=32:fi=34", Some("32")),
            ("match-exec.txt", "ex=:fi=34", Some("34")),
            ("match-exec.txt", "ex=", None),
            ("match-exec.txt", "ex=0:*.txt=33:fi=34", Some("33")),
            ("match-exec.txt", "ex=00:*.txt=33:fi=34", Some("33")),
            ("match-exec.txt", "ex=000:*.txt=33:fi=34", Some("000")),
            ("match-su.txt", "su=:ex=:*.txt=32:fi=34", Some("32")),
            ("match-su.txt", "su=:ex=0:*.txt=32:fi=34", Some("32")),
            ("match-sg.txt", "sg=:ex=:*.txt=32:fi=34", Some("32")),
            ("match-sg.txt", "sg=:ex=0:*.txt=32:fi=34", Some("32")),
            ("match-lex.txt", "ln=target:ex=:*.txt=33:fi=34", Some("33")),
            ("match-lex.txt", "ln=target:ex=:fi=34", Some("34")),
            ("match-lex.txt", "ln=target:ex=", None),
            ("match-lex.txt", "ln=target:ex=0", None),
            ("match-lex.txt", "ln=target:ex=0:*.txt=33:fi=34", Some("33")),
        ] {
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement(name), None, spec).as_deref(),
                expected,
                "{name} with LS_COLORS={spec:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn empty_special_mode_colors_fall_through_on_measured_maps() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let sticky = dir.path().join("match-tw");
        fs::create_dir(&sticky).expect("mkdir sticky fixture");
        fs::set_permissions(&sticky, fs::Permissions::from_mode(0o1777))
            .expect("chmod sticky fixture");
        for (spec, expected) in [
            ("di=36:tw=:ow=33:st=35", "33"),
            ("di=36:tw=:ow=:st=35", "35"),
        ] {
            let replacement = os_str_to_completion_bytes(sticky.as_os_str()).expect("path bytes");
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                Some(expected),
                "sticky directory with LS_COLORS={spec:?}"
            );
            let metadata = FilenameMetadata::Filesystem {
                path: sticky.clone(),
                kind: CompletionFileKind::Directory,
                alias: false,
            };
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, Some(&metadata), spec).as_deref(),
                Some(expected),
                "cached sticky directory with LS_COLORS={spec:?}"
            );
        }

        let setuid = dir.path().join("match-setuid");
        let both = dir.path().join("match-both");
        for (path, mode) in [(&setuid, 0o4755), (&both, 0o6755)] {
            fs::write(path, b"").expect("write executable fixture");
            fs::set_permissions(path, fs::Permissions::from_mode(mode))
                .expect("chmod executable fixture");
            assert_eq!(
                fs::metadata(path)
                    .expect("stat executable fixture")
                    .permissions()
                    .mode()
                    & 0o7777,
                mode
            );
        }
        // Pinned GNU Readline falls from an empty `su` to non-empty `sg`,
        // then to built-in `sg` if absent; an explicitly empty `sg` falls to `ex`.
        for (spec, setuid_expected, both_expected) in [
            ("ex=32:su=:sg=31", "32", "31"),
            ("ex=32:su=", "32", "30;43"),
            ("ex=32:su=:sg=", "32", "32"),
        ] {
            for (path, expected) in [(&setuid, setuid_expected), (&both, both_expected)] {
                let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                    Some(expected),
                    "{} with LS_COLORS={spec:?}",
                    path.display()
                );
                let metadata = FilenameMetadata::Filesystem {
                    path: path.clone(),
                    kind: CompletionFileKind::Executable,
                    alias: false,
                };
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, Some(&metadata), spec).as_deref(),
                    Some(expected),
                    "cached {} with LS_COLORS={spec:?}",
                    path.display()
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn reset_special_directory_colors_fall_back_to_di_or_builtin_before_suffix() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let ow = dir.path().join("match-ow.txt");
        let st = dir.path().join("match-st.txt");
        let file = dir.path().join("match-file.txt");
        fs::create_dir(&ow).expect("mkdir other-writable fixture");
        fs::create_dir(&st).expect("mkdir sticky fixture");
        fs::write(&file, b"").expect("write regular-file fixture");
        for (path, mode) in [(&ow, 0o777), (&st, 0o1700), (&file, 0o644)] {
            fs::set_permissions(path, fs::Permissions::from_mode(mode))
                .expect("chmod reset fixture");
            assert_eq!(
                fs::metadata(path)
                    .expect("stat reset fixture")
                    .permissions()
                    .mode()
                    & 0o7777,
                mode,
                "{} lost its mode",
                path.display()
            );
        }

        let fixtures = [
            (ow.as_path(), CompletionFileKind::Directory),
            (st.as_path(), CompletionFileKind::Directory),
            (file.as_path(), CompletionFileKind::RegularFile),
        ];
        let cases: [(&str, [&str; 3]); 4] = [
            ("di=36:ow=0:st=35:*.txt=32", ["36", "35", "32"]),
            ("di=36:ow=33:st=00:*.txt=32", ["33", "36", "32"]),
            ("di=36:ow=0:st=00:*.txt=32", ["36", "36", "32"]),
            ("*.txt=32:ow=0:st=00", ["01;34", "01;34", "32"]),
        ];
        for (spec, expected) in cases {
            for ((path, kind), expected) in fixtures.iter().zip(expected.iter()) {
                let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                    Some(*expected),
                    "{} with LS_COLORS={spec:?}",
                    path.display()
                );
                let metadata = FilenameMetadata::Filesystem {
                    path: path.to_path_buf(),
                    kind: *kind,
                    alias: false,
                };
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, Some(&metadata), spec).as_deref(),
                    Some(*expected),
                    "cached {} with LS_COLORS={spec:?}",
                    path.display()
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn reset_sticky_directory_colors_follow_measured_fallbacks() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let tw = dir.path().join("match-tw.txt");
        let ow = dir.path().join("match-ow.txt");
        let st = dir.path().join("match-st.txt");
        let file = dir.path().join("match-file.txt");
        for path in [&tw, &ow, &st] {
            fs::create_dir(path).expect("mkdir directory fixture");
        }
        fs::write(&file, b"").expect("write regular-file fixture");
        for (path, mode) in [(&tw, 0o1777), (&ow, 0o777), (&st, 0o1700), (&file, 0o644)] {
            fs::set_permissions(path, fs::Permissions::from_mode(mode))
                .expect("chmod directory-color fixture");
            assert_eq!(
                fs::metadata(path)
                    .expect("stat directory-color fixture")
                    .permissions()
                    .mode()
                    & 0o7777,
                mode,
                "{} lost its mode",
                path.display()
            );
        }

        let fixtures = [
            (tw.as_path(), CompletionFileKind::Directory),
            (ow.as_path(), CompletionFileKind::Directory),
            (st.as_path(), CompletionFileKind::Directory),
            (file.as_path(), CompletionFileKind::RegularFile),
        ];
        let cases: [(&str, [&str; 4]); 4] = [
            ("di=36:tw=0:ow=33:st=35:*.txt=32", ["33", "33", "35", "32"]),
            ("di=36:tw=00:ow=:st=35:*.txt=32", ["35", "36", "35", "32"]),
            ("di=36:tw=0:ow=00:st=00:*.txt=32", ["36", "36", "36", "32"]),
            (
                "*.txt=32:tw=0:ow=00:st=00",
                ["01;34", "01;34", "01;34", "32"],
            ),
        ];
        for (spec, expected) in cases {
            for ((path, kind), expected) in fixtures.iter().zip(expected.iter()) {
                let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                    Some(*expected),
                    "{} with LS_COLORS={spec:?}",
                    path.display()
                );
                let metadata = FilenameMetadata::Filesystem {
                    path: path.to_path_buf(),
                    kind: *kind,
                    alias: false,
                };
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, Some(&metadata), spec).as_deref(),
                    Some(*expected),
                    "cached {} with LS_COLORS={spec:?}",
                    path.display()
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn ln_target_directory_targets_follow_measured_tw_ow_st_fallbacks() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        // Pinned GNU Readline 8.3 p6 `ln=target` matrix for visible `.txt`
        // links to mode-01777/0777/1700 directories. Target modes reuse the
        // direct directory classification (tw/ow/st); empty and reset
        // entries fall through ow -> st -> di, mirroring direct directories.
        let dir = tempfile::tempdir().expect("temp dir");
        for (name, mode) in [
            ("target-tw", 0o1777),
            ("target-ow", 0o0777),
            ("target-st", 0o1700),
        ] {
            let target = dir.path().join(name);
            fs::create_dir(&target).expect("mkdir link target");
            fs::set_permissions(&target, fs::Permissions::from_mode(mode))
                .expect("chmod link target");
            assert_eq!(
                fs::metadata(&target)
                    .expect("stat link target")
                    .permissions()
                    .mode()
                    & 0o7777,
                mode,
                "{name} lost its mode",
            );
        }
        for (link, target) in [
            ("match-tw.txt", "target-tw"),
            ("match-ow.txt", "target-ow"),
            ("match-st.txt", "target-st"),
        ] {
            symlink(target, dir.path().join(link)).expect("link fixture");
        }
        let cases: [(&str, [&str; 3]); 4] = [
            (
                "ln=target:di=36:tw=0:ow=33:st=35:*.txt=32",
                ["33", "33", "35"],
            ),
            (
                "ln=target:di=36:tw=00:ow=:st=35:*.txt=32",
                ["35", "36", "35"],
            ),
            (
                "ln=target:di=36:tw=0:ow=00:st=00:*.txt=32",
                ["36", "36", "36"],
            ),
            (
                "ln=target:*.txt=32:tw=0:ow=00:st=00",
                ["01;34", "01;34", "01;34"],
            ),
        ];
        for (spec, expected) in cases {
            for (link, want) in ["match-tw.txt", "match-ow.txt", "match-st.txt"]
                .iter()
                .zip(expected.iter())
            {
                let replacement = os_str_to_completion_bytes(dir.path().join(link).as_os_str())
                    .expect("path bytes");
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                    Some(*want),
                    "{link} with LS_COLORS={spec:?}",
                );
                assert_eq!(
                    crate::hooks::with_detached_hook_editor(
                        |editor| filename_visible_stats_marker(
                            b"mat",
                            &replacement,
                            None,
                            &mut (),
                            editor
                        )
                    ),
                    Some('@'),
                    "{link} keeps the symlink marker with {spec:?}",
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn hardlinked_regular_files_use_measured_mh_fallback_and_precedence() {
        // Pinned GNU Readline 8.3 p6: present `mh` wins for a two-link
        // regular file; absent or empty `mh` falls back to `fi`; a single
        // link keeps its `*.txt` suffix style.
        let dir = tempfile::tempdir().expect("temp dir");
        let hard = dir.path().join("match-hard.txt");
        let single = dir.path().join("match-single.txt");
        fs::write(&hard, b"").expect("write hard-link fixture");
        fs::write(&single, b"").expect("write single-link fixture");
        fs::hard_link(&hard, dir.path().join("anchor-hard.txt")).expect("link fixture");
        use std::os::unix::fs::MetadataExt;
        assert_eq!(hard.metadata().expect("stat hard").nlink(), 2);
        assert_eq!(single.metadata().expect("stat single").nlink(), 1);

        let cases = [
            ("fi=34:mh=31", ["31", "34"]),
            ("fi=34", ["34", "34"]),
            ("fi=34:mh=", ["34", "34"]),
            ("fi=34:mh=31:*.txt=32", ["31", "32"]),
        ];
        for (spec, expected) in cases {
            for ((name, path), want) in [("match-hard.txt", &hard), ("match-single.txt", &single)]
                .into_iter()
                .zip(expected)
            {
                let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                    Some(want),
                    "{name} with LS_COLORS={spec:?}"
                );
                let metadata = FilenameMetadata::Filesystem {
                    path: path.clone(),
                    kind: CompletionFileKind::RegularFile,
                    alias: false,
                };
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, Some(&metadata), spec).as_deref(),
                    Some(want),
                    "cached {name} with LS_COLORS={spec:?}"
                );
                assert_eq!(
                    crate::hooks::with_detached_hook_editor(|editor| {
                        filename_visible_stats_marker(
                            b"mat",
                            &replacement,
                            Some(&metadata),
                            &mut (),
                            editor,
                        )
                    }),
                    None,
                    "{name} keeps no visible-stats marker"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn hardlinked_executable_files_keep_ex_class() {
        // Measured GNU Readline 8.3 p6 with `LS_COLORS='ex=32:mh=31'`: both
        // hard-linked and single-link executables stay `ex` with `*`.
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let hard = dir.path().join("match-hard");
        let single = dir.path().join("match-single");
        fs::write(&hard, b"").expect("write hard-link fixture");
        fs::write(&single, b"").expect("write single-link fixture");
        fs::hard_link(&hard, dir.path().join("anchor-hard")).expect("link fixture");
        for path in [&hard, &single] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))
                .expect("chmod executable fixture");
        }
        let spec = "ex=32:mh=31";
        for name in ["match-hard", "match-single"] {
            let path = dir.path().join(name);
            let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                Some("32"),
                "{name} with LS_COLORS={spec:?}"
            );
            let metadata = FilenameMetadata::Filesystem {
                path: path.clone(),
                kind: CompletionFileKind::Executable,
                alias: false,
            };
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, Some(&metadata), spec).as_deref(),
                Some("32"),
                "cached {name} with LS_COLORS={spec:?}"
            );
            assert_eq!(
                crate::hooks::with_detached_hook_editor(|editor| {
                    filename_visible_stats_marker(
                        b"mat",
                        &replacement,
                        Some(&metadata),
                        &mut (),
                        editor,
                    )
                }),
                Some('*'),
                "{name} keeps the executable marker"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn multihardlink_visible_links_use_mh_for_regular_file_targets() {
        // Pinned GNU Readline 8.3 p6: under `ln=target`, a visible link with
        // more than one hard link uses an active `mh` style when its target
        // reaches the regular-file stage (plain `fi`, or an inactive
        // `ex` class). Directory, executable, FIFO, and orphan targets keep
        // their target class, and a single-link visible link keeps `fi`.
        use std::os::unix::{fs::PermissionsExt, fs::symlink};

        let dir = tempfile::tempdir().expect("temp dir");
        let hard = dir.path().join("match-hard");
        let single = dir.path().join("match-single");
        fs::write(&hard, b"").expect("write hard-link target");
        fs::write(&single, b"").expect("write single-link target");
        fs::hard_link(&hard, dir.path().join("anchor-hard")).expect("link target");
        let executable = dir.path().join("match-exec");
        fs::write(&executable, b"").expect("write executable target");
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))
            .expect("chmod executable target");
        symlink("match-single", dir.path().join("match-hlsl")).expect("link hard-linked symlink");
        symlink("match-hard", dir.path().join("match-tgthard"))
            .expect("link symlink to hard target");
        symlink("match-exec", dir.path().join("match-tgtexec"))
            .expect("link symlink to exec target");
        let subdir = dir.path().join("match-dir");
        fs::create_dir(&subdir).expect("mkdir symlink target");
        symlink("match-dir", dir.path().join("match-tgtdir")).expect("link symlink to dir target");
        symlink("no-such-target", dir.path().join("match-dang")).expect("link dangling symlink");
        fs::hard_link(
            dir.path().join("match-hlsl"),
            dir.path().join("match-hlsl2"),
        )
        .expect("link symlink itself");
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            dir.path()
                .join("match-hlsl")
                .symlink_metadata()
                .expect("stat link")
                .nlink(),
            2
        );

        // (fixture, expected style) under `ln=target` with an active `mh`.
        let spec = "ln=target:fi=30:di=31:or=33:pi=34:ex=37:mh=36";
        for (name, want) in [
            ("match-hlsl", "36"),
            ("match-hlsl2", "36"),
            ("match-tgthard", "30"),
            ("match-tgtexec", "37"),
            ("match-tgtdir", "31"),
            ("match-dang", "33"),
            ("match-hard", "36"),
            ("match-single", "30"),
        ] {
            let path = dir.path().join(name);
            let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                Some(want),
                "{name} with LS_COLORS={spec:?}"
            );
            let metadata = FilenameMetadata::Filesystem {
                path: path.clone(),
                kind: CompletionFileKind::Symlink {
                    to_directory: false,
                },
                alias: false,
            };
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, Some(&metadata), spec).as_deref(),
                Some(want),
                "cached {name} with LS_COLORS={spec:?}"
            );
        }
        // Without `mh` the hard-linked visible links fall back to `fi`.
        let spec = "ln=target:fi=30:di=31:or=33:pi=34:ex=37";
        for (name, want) in [
            ("match-hlsl", "30"),
            ("match-tgthard", "30"),
            ("match-hard", "30"),
        ] {
            let path = dir.path().join(name);
            let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                Some(want),
                "{name} with LS_COLORS={spec:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn inactive_ex_and_setid_classes_reach_mh_for_multihardlink_files() {
        // Pinned GNU Readline 8.3 p6: an inactive (`""`) `ex` falls through
        // to `mh` for multi-link files before the suffix/`fi` chain, and an
        // inactive `su`/`sg` on a non-executable file resolves as a regular
        // file, skipping `ex` for the same chain.
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let hard_exec = dir.path().join("match-hard-exec");
        let single_exec = dir.path().join("match-single-exec");
        fs::write(&hard_exec, b"").expect("write hard-link fixture");
        fs::write(&single_exec, b"").expect("write single-link fixture");
        fs::hard_link(&hard_exec, dir.path().join("anchor-hard-exec")).expect("link fixture");
        for path in [&hard_exec, &single_exec] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))
                .expect("chmod executable fixture");
        }
        let nosuid = dir.path().join("match-nosuid");
        fs::write(&nosuid, b"").expect("write setuid fixture");
        fs::set_permissions(&nosuid, fs::Permissions::from_mode(0o4644))
            .expect("chmod setuid fixture");

        let cases: [(&str, &[(&str, &str)]); 4] = [
            (
                "mh=36:fi=30:ex=",
                &[("match-hard-exec", "36"), ("match-single-exec", "30")],
            ),
            (
                "mh=36:fi=30:ex=0",
                &[("match-hard-exec", "36"), ("match-single-exec", "30")],
            ),
            ("su=:ex=37:fi=30:mh=36", &[("match-nosuid", "30")]),
            (
                "su=:sg=:ex=:mh=36:fi=30",
                &[("match-nosuid", "30"), ("match-hard-exec", "36")],
            ),
        ];
        for (spec, expected) in cases {
            for (name, want) in expected.iter() {
                let path = dir.path().join(name);
                let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                    Some(*want),
                    "{name} with LS_COLORS={spec:?}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn filesystem_directories_use_measured_sticky_classes() {
        use std::os::unix::fs::PermissionsExt;

        // Measured GNU Readline 8.3 p6 matrix with
        // LS_COLORS='di=34:tw=32:ow=33:st=35': 0755 is di, 1777 is tw,
        // 0777 is ow, and 1700 is st.
        let dir = tempfile::tempdir().expect("temp dir");
        let spec = "di=34:tw=32:ow=33:st=35";
        for (name, mode, expected) in [
            ("match-plain", 0o755, "34"),
            ("match-tw", 0o1777, "32"),
            ("match-ow", 0o0777, "33"),
            ("match-st", 0o1700, "35"),
        ] {
            let path = dir.path().join(name);
            fs::create_dir(&path).expect("mkdir sticky fixture");
            fs::set_permissions(&path, fs::Permissions::from_mode(mode))
                .expect("chmod sticky fixture");
            let actual = fs::metadata(&path)
                .expect("stat sticky fixture")
                .permissions()
                .mode()
                & 0o7777;
            assert_eq!(actual, mode, "{name} lost its mode");
            let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                Some(expected),
                "{name} with LS_COLORS={spec:?}"
            );
            let metadata = FilenameMetadata::Filesystem {
                path: path.clone(),
                kind: CompletionFileKind::Directory,
                alias: false,
            };
            assert_eq!(
                filename_ls_color_code(b"mat", &replacement, Some(&metadata), spec).as_deref(),
                Some(expected),
                "cached {name} with LS_COLORS={spec:?}"
            );
        }
        // Portable annotations stay di even when tw/ow/st are defined.
        let candidate = CompletionCandidate::with_file_kind(
            b"virtual-dir".to_vec(),
            None,
            CompletionFileKind::Directory,
        );
        assert_eq!(
            filename_ls_color_code(b"vi", b"virtual-dir", candidate.filename_metadata(), spec)
                .as_deref(),
            Some("34"),
            "annotated directory with LS_COLORS={spec:?}"
        );
    }
    #[cfg(unix)]
    #[test]
    fn filesystem_directories_follow_measured_fallbacks() {
        use std::os::unix::fs::PermissionsExt;

        // GNU Readline keeps built-in special-class styles for absent keys;
        // explicitly empty keys fall through, reaching di when all are empty.
        let dir = tempfile::tempdir().expect("temp dir");
        let fixtures = [
            ("match-plain", 0o755),
            ("match-tw", 0o1777),
            ("match-ow", 0o0777),
            ("match-st", 0o1700),
        ];
        for (name, mode) in fixtures {
            let path = dir.path().join(name);
            fs::create_dir(&path).expect("mkdir sticky fallback fixture");
            fs::set_permissions(&path, fs::Permissions::from_mode(mode))
                .expect("chmod sticky fallback fixture");
            let actual = fs::metadata(&path)
                .expect("stat sticky fallback fixture")
                .permissions()
                .mode()
                & 0o7777;
            assert_eq!(actual, mode, "{name} lost its mode");
        }
        let cases: [(&str, [&str; 4]); 5] = [
            ("di=36", ["36", "30;42", "34;42", "37;44"]),
            ("", ["01;34", "30;42", "34;42", "37;44"]),
            ("di=36:tw=:ow=:st=", ["36", "36", "36", "36"]),
            ("di=36:tw=", ["36", "34;42", "34;42", "37;44"]),
            ("di=36:tw=:ow=", ["36", "37;44", "36", "37;44"]),
        ];
        for (spec, expected) in cases {
            for ((name, _), want) in fixtures.iter().zip(expected.iter()) {
                let path = dir.path().join(name);
                let replacement = os_str_to_completion_bytes(path.as_os_str()).expect("path bytes");
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, None, spec).as_deref(),
                    Some(*want),
                    "{name} with LS_COLORS={spec:?}"
                );
                let metadata = FilenameMetadata::Filesystem {
                    path: path.clone(),
                    kind: CompletionFileKind::Directory,
                    alias: false,
                };
                assert_eq!(
                    filename_ls_color_code(b"mat", &replacement, Some(&metadata), spec).as_deref(),
                    Some(*want),
                    "cached {name} with LS_COLORS={spec:?}"
                );
            }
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

    #[test]
    fn utf8_prefix_comparison_advances_by_candidate_byte_width() {
        let lowercase = |character: char| character.to_lowercase().next().unwrap_or(character);
        assert!(completion_prefix_matches_utf8(
            "Kelvin".as_bytes(),
            b"kzz",
            false,
            lowercase,
        ));
        assert!(completion_prefix_matches_utf8(
            "Kelvin".as_bytes(),
            b"kzze",
            false,
            lowercase,
        ));
        assert!(!completion_prefix_matches_utf8(
            "Kelvin".as_bytes(),
            b"kzzz",
            false,
            lowercase,
        ));
    }

    #[test]
    fn locale_lowercase_uses_the_owned_utf8_ctype_locale() {
        let Some(locale) = LocaleLowercase::new("C.UTF-8") else {
            return;
        };
        assert_eq!(locale.lowercase('Ä'), 'ä');
        assert!(completion_prefix_matches_utf8(
            "ÄLPHA".as_bytes(),
            "älp".as_bytes(),
            false,
            |character| locale.lowercase(character),
        ));
        if cfg!(target_os = "windows") {
            // Windows NLS mappings beyond `Ä`/`ä` are not assumed to equal
            // POSIX; `C` keeps ASCII-only fallback via `None`.
            assert!(LocaleLowercase::new("C").is_none());
            return;
        }
        assert_eq!(locale.lowercase('K'), 'k');
        assert_eq!(locale.lowercase('Σ'), 'σ');
        assert_eq!(locale.lowercase('ς'), 'ς');
        assert!(!completion_prefix_matches_utf8(
            "İndex".as_bytes(),
            b"i",
            false,
            |character| locale.lowercase(character),
        ));
        assert!(completion_prefix_matches_utf8(
            "İndex".as_bytes(),
            b"in",
            false,
            |character| locale.lowercase(character),
        ));
        assert!(!completion_prefix_matches_utf8(
            "Σigma".as_bytes(),
            "ς".as_bytes(),
            false,
            |character| locale.lowercase(character),
        ));
        assert!(completion_prefix_matches_utf8(
            "Kelvin".as_bytes(),
            b"kzz",
            false,
            |character| locale.lowercase(character),
        ));

        let Some(c_locale) = LocaleLowercase::new("C") else {
            return;
        };
        assert_eq!(c_locale.lowercase('Ä'), 'Ä');
        assert!(!completion_prefix_matches_utf8(
            "ÄLPHA".as_bytes(),
            "älp".as_bytes(),
            false,
            |character| c_locale.lowercase(character),
        ));
    }

    #[test]
    fn utf8_prefix_comparison_falls_back_to_bytewise_matching_for_invalid_units() {
        let lowercase = |character: char| character.to_lowercase().next().unwrap_or(character);
        let candidate = [0xff, b' ', b'A', b'l', b'p', b'h', b'a'];
        assert!(completion_prefix_matches_utf8(
            &candidate,
            &[0xff, b' ', b'a', b'l', b'p'],
            false,
            lowercase,
        ));
        assert!(!completion_prefix_matches_utf8(
            &candidate,
            &[0xfe, b' ', b'a', b'l', b'p'],
            false,
            lowercase,
        ));
    }

    #[test]
    fn glob_bracket_classes_match_escaped_open_and_close_delimiters() {
        assert!(glob_match(r"[\]]", "]"));
        assert!(glob_match(r"[\[]", "["));
        assert!(!glob_match(r"[\]]", "["));
        assert!(!glob_match(r"[\[]", "]"));

        assert!(glob_match_filename_bytes(b"[\\]]", b"]", false));
        assert!(glob_match_filename_bytes(b"[\\[]", b"[", false));
        assert!(glob_match_filename_bytes(b"[\\]]", b"]", true));
        assert!(glob_match_filename_bytes(b"[\\[]", b"[", true));
    }

    #[test]
    fn glob_matching_uses_utf8_characters_only_in_utf8_locales() {
        assert!(super::glob_match_filename_bytes(
            b"?clair",
            "éclair".as_bytes(),
            true,
        ));
        assert!(!super::glob_match_filename_bytes(
            b"?clair",
            "éclair".as_bytes(),
            false,
        ));
        assert!(super::glob_match_filename_bytes(
            b"pre\xff*",
            b"pre\xff-match",
            true,
        ));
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
