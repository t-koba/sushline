use crate::completion::display::response_common_prefix_bytes;
use crate::completion::filename::{
    filename_candidate_prefix_len, filename_directory_completion, is_named_user_tilde_path,
};
use crate::completion::quoting::*;
use crate::completion::{
    CompletionAction, CompletionCandidate, CompletionOptions, CompletionResponse, CompletionType,
};
use crate::editor::{Editor, ReadlineError};
use crate::hooks::{HookEditor, Hooks, QuoteContext};
use crate::state::EditorState;
use crate::terminal::TerminalIo;
use crate::variables::BoolVariable;
use history::HistoryBackend;

pub(super) struct CompletionReplacement {
    pub(super) bytes: Vec<u8>,
    pub(super) is_directory: bool,
    pub(super) ansi_c_suffix_bytes: usize,
    pub(super) quote_hook_used: bool,
    pub(super) extra_escaped_bytes: Vec<u8>,
}

pub(super) fn closed_ansi_c_safe_candidate(
    edit: &CompletionEdit,
    candidate: &CompletionCandidate,
    completion_type: CompletionType,
    is_directory: bool,
    quote_hook_used: bool,
    extra_escaped_bytes: &[u8],
    suffix: &[u8],
) -> Option<Vec<u8>> {
    let raw_word = edit.line.get(edit.start..edit.end).unwrap_or_default();
    let closed_ansi_c_word = raw_word.len() > 2
        && raw_word.starts_with(b"$'")
        && raw_word.last() == Some(&b'\'')
        && edit.point == edit.end;
    let safe_unquoted_candidate =
        quote_filename_bytes(candidate.replacement_bytes(), true, true, true).as_slice()
            == candidate.replacement_bytes()
            && !candidate
                .replacement_bytes()
                .iter()
                .any(|byte| extra_escaped_bytes.contains(byte));
    // An explicit application quote hook owns its spelling, even for a safe word.
    (edit.ansi_c_quote
        && matches!(
            completion_type,
            CompletionType::Complete
                | CompletionType::Filename
                | CompletionType::MenuComplete
                | CompletionType::MenuCompleteBackward
        )
        && closed_ansi_c_word
        && safe_unquoted_candidate
        && !quote_hook_used
        && !candidate.replacement_bytes().is_empty()
        && suffix.is_empty()
        && !is_directory)
        .then(|| candidate.replacement_bytes().to_vec())
}

pub(super) fn should_append_completion_char(
    response: &CompletionResponse,
    edit: &CompletionEdit,
    candidate: &[u8],
) -> bool {
    if response.options.filenames
        && edit.quote.is_some()
        && response.options.quote_filename()
        && response.options.append_character.is_none()
    {
        // Tested Bash 5.3 menu behavior appends a separator for these leading
        // bytes even though the quoted replacement itself leaves them raw.
        quote_filename_bytes(candidate, true, true, true).as_slice() != candidate
    } else {
        true
    }
}

pub(super) fn preserve_quoted_filename_closer(
    response: &CompletionResponse,
    edit: &CompletionEdit,
    is_directory: bool,
    suffix: &[u8],
    replacement: &mut Vec<u8>,
) -> usize {
    if edit.ansi_c_quote || !response.options.filenames || !response.options.quote_filename() {
        return 0;
    }
    let Some(quote @ ('\'' | '"')) = edit.quote else {
        return 0;
    };
    let quote_byte = quote as u8;
    // For directories, consume only the closer and preserve adjacent word bytes.
    if suffix.first() != Some(&quote_byte) || (!is_directory && suffix.len() != 1) {
        return 0;
    }
    if replacement.last() != Some(&quote_byte)
        && !(is_directory && replacement.ends_with(&[quote_byte, b'/']))
    {
        replacement.push(quote_byte);
    }
    1
}

pub(super) fn leave_quoted_filename_suffix_open(
    response: &CompletionResponse,
    edit: &CompletionEdit,
    completion_type: CompletionType,
    suffix: &[u8],
    suffix_overlap: usize,
    candidate: &[u8],
    replacement: &mut Vec<u8>,
) {
    let menu_completion = matches!(
        completion_type,
        CompletionType::MenuComplete | CompletionType::MenuCompleteBackward
    );
    // Programmable ANSI-C filename candidates close before unconsumed suffix
    // text; built-in completion keeps that suffix inside its original quote.
    if (edit.ansi_c_quote && !edit.builtin_filename_completion && !menu_completion)
        || suffix_overlap >= suffix.len()
        || (menu_completion && should_append_completion_char(response, edit, candidate))
        || !response.options.filenames
        || !response.options.quote_filename()
    {
        return;
    }
    let Some(quote) = edit.quote else {
        return;
    };
    let quote_byte = quote as u8;
    if suffix.last() == Some(&quote_byte) && replacement.last() == Some(&quote_byte) {
        replacement.pop();
    }
}

#[derive(Clone, Copy)]
pub(super) struct RequoteOptions {
    pub(super) quote_filename: bool,
    pub(super) filename_candidates: bool,
    pub(super) close_quote: bool,
    pub(super) close_ansi_c_quote: bool,
    pub(super) slash_after_quote: bool,
    pub(super) multiple_matches: bool,
}

#[derive(Clone, Copy)]
pub(super) struct CandidateSelection {
    pub(super) index: usize,
    pub(super) multiple_matches: bool,
}

// Include the actual closer, but not adjacent shell words. Whitespace and escaped
// quotes within the open double-quoted filename are still part of its raw suffix.
fn double_quoted_filename_suffix(raw_suffix: &[u8]) -> &[u8] {
    let mut index = 0;
    while let Some(byte) = raw_suffix.get(index) {
        match byte {
            b'\\' => index += 2,
            b'"' => return &raw_suffix[..=index],
            _ => index += 1,
        }
    }
    raw_suffix
}

fn shell_filename_suffix_overlap_len(
    completion: &[u8],
    raw_suffix: &[u8],
    quote: Option<char>,
) -> Option<usize> {
    let mut semantic_suffix = Vec::new();
    let mut raw_prefix_lengths = Vec::new();
    let mut index = 0;
    while let Some(byte) = raw_suffix.get(index).copied() {
        match byte {
            b'\'' if quote == Some('\'') => {
                // A quoted apostrophe closes the quote, escapes the byte, and reopens it.
                if !raw_suffix[index..].starts_with(b"'\\''") {
                    break; // Keep a standalone shell closer out of the semantic overlap.
                }
                semantic_suffix.push(b'\'');
                index += 4;
                raw_prefix_lengths.push(index);
            }
            b'\\' if quote != Some('\'') => match raw_suffix.get(index + 1).copied() {
                Some(b'\n') => index += 2,
                Some(escaped)
                    if quote.is_none() || matches!(escaped, b'"' | b'\\' | b'$' | b'`') =>
                {
                    semantic_suffix.push(escaped);
                    index += 2;
                    raw_prefix_lengths.push(index);
                }
                _ => {
                    semantic_suffix.push(b'\\');
                    index += 1;
                    raw_prefix_lengths.push(index);
                }
            },
            b'"' if quote == Some('"') => break, // Keep the existing shell closer.
            b'\'' | b'"' if quote.is_none() => return None,
            byte if quote.is_none() && byte.is_ascii_whitespace() => break,
            byte => {
                semantic_suffix.push(byte);
                index += 1;
                raw_prefix_lengths.push(index);
            }
        }
    }

    let overlap = completion_suffix_overlap_len(completion, &semantic_suffix);
    Some(
        overlap
            .checked_sub(1)
            .and_then(|index| raw_prefix_lengths.get(index).copied())
            .unwrap_or(0),
    )
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    /// Returns true if a display hook edit invalidated the completion attempt.
    pub(super) fn insert_completion_response(
        &mut self,
        state: &mut EditorState,
        response: CompletionResponse,
        edit: &CompletionEdit,
        completion_type: CompletionType,
        hooks: &mut impl Hooks,
    ) -> Result<bool, ReadlineError> {
        if response.candidates.is_empty() {
            self.ding()?;
            return Ok(false);
        }
        if response.options.action == Some(CompletionAction::DisplayOnly) {
            return self.display_completions_for_word(
                state,
                &response,
                edit.matching_word(),
                hooks,
            );
        }
        let raw_word = edit.line.get(edit.start..edit.end).unwrap_or_default();
        if response.options.filenames
            && response.options.quote_filename()
            && matches!(
                completion_type,
                CompletionType::Complete | CompletionType::Filename
            )
            && !edit.ansi_c_quote
            && edit.quote == Some('\'')
            && raw_word.len() > 1
            && raw_word.first() == Some(&b'\'')
            && raw_word.last() == Some(&b'\'')
        {
            // Point immediately after a reopened single-quote delimiter has no
            // text in that segment. Bash runtime probes leave this boundary
            // unchanged, rather than requoting the preceding concatenation.
            self.ding()?;
            return Ok(false);
        }
        let skip_completed_text = self.variable_is_on("skip-completed-text");
        if response.candidates.len() == 1 {
            let candidate = &response.candidates[0];
            let suffix = completion_suffix_bytes(edit, state);
            let ansi_c_quoted_completion = edit.ansi_c_quote && response.options.quote_filename();
            let ansi_c_filename_completion = edit.ansi_c_quote && response.options.filenames;
            // Only an exact typed filename prefix can justify consuming its right suffix.
            let filename_case_insensitive_prefix_only_match = skip_completed_text
                && response.options.filenames
                && response.options.quote_filename()
                && filename_candidate_prefix_len(
                    candidate.replacement_bytes(),
                    edit.matching_word(),
                    &self.filename_options(),
                )
                .is_some()
                && !candidate
                    .replacement_bytes()
                    .starts_with(edit.matching_word());
            // Radix escapes remain raw in the typed ANSI-C word. If that raw
            // prefix does not match the candidate, an equal right suffix is
            // not evidence that Bash should consume the user's existing text.
            let ansi_c_filename_prefix_mismatch = ansi_c_filename_completion
                && !candidate
                    .replacement_bytes()
                    .starts_with(edit.matching_word());
            let mut ansi_c_suffix_overlap = if skip_completed_text
                && ansi_c_filename_completion
                && !filename_case_insensitive_prefix_only_match
                && !ansi_c_filename_prefix_mismatch
            {
                completed_suffix_overlap_len(candidate.replacement_bytes(), &suffix)
            } else {
                0
            };
            let next_byte = if ansi_c_suffix_overlap > 0 {
                suffix.get(ansi_c_suffix_overlap).copied()
            } else {
                suffix.first().copied()
            };
            let original = state.buffer.range_bytes(edit.start, edit.end);
            let filename_options = self.filename_options();
            let expand_tilde = self.variables.is_on("expand-tilde");
            let (replacement_data, edited) =
                self.completion_hook(state, hooks, |hooks, editor| {
                    Self::completion_replacement_with_directory(
                        &response,
                        edit,
                        CandidateSelection {
                            index: 0,
                            multiple_matches: false,
                        },
                        completion_type,
                        hooks,
                        editor,
                        &filename_options,
                        expand_tilde,
                        next_byte,
                    )
                })?;
            if edited {
                return Ok(true);
            }
            let CompletionReplacement {
                bytes: mut replacement_bytes,
                is_directory,
                ansi_c_suffix_bytes,
                quote_hook_used,
                extra_escaped_bytes,
            } = replacement_data;
            if let Some(unquoted) = closed_ansi_c_safe_candidate(
                edit,
                candidate,
                completion_type,
                is_directory,
                quote_hook_used,
                &extra_escaped_bytes,
                &suffix,
            ) {
                // A closed ANSI-C word needs no delimiters around a shell-safe
                // match. Keep open quotes, suffixes, and directory
                // cases on their existing paths so closers and separators survive.
                replacement_bytes = unquoted;
            }
            let has_quote_suffix = suffix.get(ansi_c_suffix_overlap) == Some(&b'\'')
                && suffix.len() == ansi_c_suffix_overlap + 1;
            let has_existing_ansi_c_quote = ansi_c_quoted_completion
                && ansi_c_suffix_bytes > 0
                && suffix.get(ansi_c_suffix_overlap) == Some(&b'\'');
            let mut preserves_existing_ansi_c_quote = has_existing_ansi_c_quote;
            if has_existing_ansi_c_quote {
                ansi_c_suffix_overlap += 1;
                if ansi_c_suffix_bytes > 1 && suffix.get(ansi_c_suffix_overlap) == Some(&b'/') {
                    ansi_c_suffix_overlap += 1;
                }
            } else if ansi_c_quoted_completion
                && ansi_c_suffix_bytes == 0
                && (has_quote_suffix || ansi_c_quote_suffix_bytes(&original) > 0)
            {
                replacement_bytes.push(b'\'');
                if has_quote_suffix {
                    ansi_c_suffix_overlap += 1;
                }
                preserves_existing_ansi_c_quote = true;
            }
            let quoted_filename_suffix_overlap = if is_directory
                || matches!(
                    completion_type,
                    CompletionType::MenuComplete | CompletionType::MenuCompleteBackward
                ) {
                preserve_quoted_filename_closer(
                    &response,
                    edit,
                    is_directory,
                    &suffix,
                    &mut replacement_bytes,
                )
            } else {
                0
            };
            let append_completion_char =
                !matches!(
                    completion_type,
                    CompletionType::MenuComplete | CompletionType::MenuCompleteBackward
                ) || should_append_completion_char(&response, edit, candidate.replacement_bytes());
            let mut replacement_end = edit.end;
            if quoted_filename_suffix_overlap > 0 {
                replacement_end += quoted_filename_suffix_overlap;
                if !state
                    .buffer
                    .as_bytes()
                    .get(replacement_end)
                    .is_some_and(u8::is_ascii_whitespace)
                    && !is_directory
                    && append_completion_char
                {
                    extend_with_trailing_char(&mut replacement_bytes, &response.options);
                }
            } else if skip_completed_text && !suffix.is_empty() {
                let overlap = if filename_case_insensitive_prefix_only_match {
                    0
                } else if ansi_c_filename_completion {
                    ansi_c_suffix_overlap
                } else {
                    completed_suffix_overlap_len(&replacement_bytes, &suffix)
                };
                if overlap == suffix.len() {
                    replacement_end += suffix.len();
                    let suffix_ends_with_quote = edit
                        .quote
                        .is_some_and(|quote| suffix.last() == Some(&(quote as u8)));
                    // Keep the existing delimiter behavior for a closer-only suffix,
                    // but do not append another delimiter after consuming a quoted filename tail.
                    if !state
                        .buffer
                        .as_bytes()
                        .get(replacement_end)
                        .is_some_and(u8::is_ascii_whitespace)
                        && !is_directory
                        && append_completion_char
                        && (!suffix_ends_with_quote
                            || suffix.len() == 1
                            || should_append_completion_char(
                                &response,
                                edit,
                                candidate.replacement_bytes(),
                            ))
                    {
                        extend_with_trailing_char(&mut replacement_bytes, &response.options);
                    }
                } else if ansi_c_filename_completion {
                    // Keep the quoted completion intact and consume only the
                    // overlapping part of the existing suffix.
                    replacement_end += overlap;
                } else {
                    replacement_bytes.truncate(replacement_bytes.len().saturating_sub(overlap));
                }
            } else if preserves_existing_ansi_c_quote {
                // The closing quote is syntax, not completed filename text;
                // consume it even when skip-completed-text is disabled.
                replacement_end += ansi_c_suffix_overlap;
                if suffix.len() == ansi_c_suffix_overlap
                    && !state
                        .buffer
                        .as_bytes()
                        .get(replacement_end)
                        .is_some_and(u8::is_ascii_whitespace)
                    && !is_directory
                    && append_completion_char
                {
                    extend_with_trailing_char(&mut replacement_bytes, &response.options);
                }
            } else if suffix.is_empty()
                && !state
                    .buffer
                    .as_bytes()
                    .get(edit.end)
                    .is_some_and(u8::is_ascii_whitespace)
                && !is_directory
                && append_completion_char
            {
                extend_with_trailing_char(&mut replacement_bytes, &response.options);
            }
            if !is_directory {
                leave_quoted_filename_suffix_open(
                    &response,
                    edit,
                    completion_type,
                    &suffix,
                    replacement_end.saturating_sub(edit.end),
                    candidate.replacement_bytes(),
                    &mut replacement_bytes,
                );
            }
            state
                .buffer
                .replace_range_bytes(edit.start, replacement_end, &replacement_bytes);
        } else {
            let standard_completion = matches!(
                completion_type,
                CompletionType::Complete
                    | CompletionType::Command
                    | CompletionType::Filename
                    | CompletionType::Hostname
                    | CompletionType::Username
                    | CompletionType::Variable
            );
            let show_all_if_ambiguous =
                standard_completion && self.flag(BoolVariable::ShowAllIfAmbiguous);
            let show_all_if_unmodified =
                standard_completion && self.flag(BoolVariable::ShowAllIfUnmodified);
            let listing_mode = show_all_if_ambiguous || show_all_if_unmodified;
            // With no shared nonempty prefix, the LCD remains the typed text.
            let mut nontrivial_lcd = false;
            let expand_tilde_for_lcd = self.variables.is_on("expand-tilde");
            let (lcd_prefix, lcd_edited) =
                self.completion_hook(state, hooks, |hooks, editor| {
                    Self::requote_common_prefix_with_prefix(
                        &response,
                        edit,
                        completion_type,
                        hooks,
                        editor,
                        expand_tilde_for_lcd,
                    )
                })?;
            if lcd_edited {
                return Ok(true);
            }
            if let Some((common_prefix, mut replacement_bytes)) = lcd_prefix {
                let quoting_desired = response.options.fullquote
                    || (response.options.filenames && response.options.quote_filename());
                // Readline compares the dequoted word only when quoting is
                // desired. Bash's filename dequote does not expand ANSI-C
                // escapes, so keep that spelling raw for this comparison.
                let raw_text = edit.line.get(edit.start..edit.end).unwrap_or_default();
                let has_quoted_text = raw_text != edit.word_bytes && !edit.ansi_c_quote;
                let match_text = if quoting_desired && has_quoted_text {
                    edit.word_bytes.as_slice()
                } else {
                    raw_text
                };
                nontrivial_lcd = match_text != common_prefix;
                let insert_common_prefix = !listing_mode || common_prefix.len() >= match_text.len();
                let shell_escaped_regular_filename = response.options.filenames
                    && !edit.ansi_c_quote
                    && !matches!(
                        completion_type,
                        CompletionType::MenuComplete | CompletionType::MenuCompleteBackward
                    )
                    && (matches!(edit.quote, None | Some('"'))
                        || (edit.quote == Some('\'') && response.options.quote_filename()));
                let single_quoted_regular_filename =
                    shell_escaped_regular_filename && edit.quote == Some('\'');
                let raw_suffix = state.buffer.as_bytes().get(edit.end..).unwrap_or_default();
                let suffix = if shell_escaped_regular_filename && edit.quote == Some('"') {
                    double_quoted_filename_suffix(raw_suffix).to_vec()
                } else {
                    completion_suffix_bytes(edit, state)
                };
                let mut replacement_end = edit.end;
                if skip_completed_text {
                    if response.options.filenames {
                        let overlap = filename_candidate_prefix_len(
                            &common_prefix,
                            edit.matching_word(),
                            &self.filename_options(),
                        )
                        .filter(|prefix_len| {
                            common_prefix.get(..*prefix_len) == Some(edit.matching_word())
                        })
                        .map(|prefix_len| {
                            let completion_suffix =
                                common_prefix.get(prefix_len..).unwrap_or_default();
                            let overlap = completion_suffix_overlap_len(completion_suffix, &suffix);
                            if shell_escaped_regular_filename {
                                // Match shell-decoded bytes but consume the encoded buffer length.
                                shell_filename_suffix_overlap_len(
                                    completion_suffix,
                                    if edit.quote == Some('"') {
                                        &suffix
                                    } else {
                                        raw_suffix
                                    },
                                    edit.quote,
                                )
                                .unwrap_or(overlap)
                            } else {
                                overlap
                            }
                        })
                        .unwrap_or(0);
                        replacement_end += overlap;
                    } else {
                        replacement_bytes =
                            skip_completed_suffix_bytes(&replacement_bytes, &suffix);
                    }
                }
                if single_quoted_regular_filename && raw_suffix.starts_with(b"'\\''") {
                    // Reconcile the closer at point even with skipping disabled.
                    // Semantic overlap may consume the whole apostrophe concatenation,
                    // but the newly inserted common prefix still leaves its quote open.
                    replacement_end = replacement_end.max(edit.end + 1);
                    if replacement_bytes.last() == Some(&b'\'') {
                        replacement_bytes.pop();
                    }
                } else if single_quoted_regular_filename
                    && suffix.first() == Some(&b'\'')
                    && suffix.len() > 1
                {
                    // Keep a standalone closer before adjacent text at point, but leave
                    // the inserted common prefix open so the marker lands before it.
                    if replacement_bytes.last() == Some(&b'\'') {
                        replacement_bytes.pop();
                    }
                } else if response.options.filenames {
                    leave_quoted_filename_suffix_open(
                        &response,
                        edit,
                        completion_type,
                        &suffix,
                        replacement_end.saturating_sub(edit.end),
                        &common_prefix,
                        &mut replacement_bytes,
                    );
                }
                if insert_common_prefix {
                    state.buffer.replace_range_bytes(
                        edit.start,
                        replacement_end,
                        &replacement_bytes,
                    );
                }
            }
            let should_display =
                show_all_if_ambiguous || (show_all_if_unmodified && !nontrivial_lcd);
            if standard_completion && !listing_mode {
                self.ding()?;
            }
            if should_display
                && self.display_completions_for_word(
                    state,
                    &response,
                    edit.matching_word(),
                    hooks,
                )?
            {
                return Ok(true);
            }
            state.completion.last_completion = Some(response);
        }
        Ok(false)
    }

    pub(crate) fn complete_into_braces(
        &mut self,
        state: &mut EditorState,
        key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        let Some(mut edit) = self.completion_edit(state, hooks)? else {
            return Ok(());
        };
        let Some(response) =
            self.completion_response(state, key, CompletionType::Complete, &mut edit, hooks)?
        else {
            return Ok(());
        };
        if response.candidates.is_empty() {
            self.ding()?;
            return Ok(());
        }
        if response.candidates.len() == 1 {
            return self
                .insert_completion_response(state, response, &edit, CompletionType::Complete, hooks)
                .map(drop);
        }

        let prefix = response_common_prefix_bytes(&response).unwrap_or_default();
        let quote_options = RequoteOptions {
            quote_filename: response.options.quote_filename(),
            filename_candidates: response.options.filenames,
            close_quote: !response.options.suppress_quote,
            close_ansi_c_quote: !response.options.suppress_quote,
            slash_after_quote: false,
            multiple_matches: true,
        };
        let candidate_quote_options = RequoteOptions {
            multiple_matches: false,
            ..quote_options
        };
        let expand_tilde = self.variables.is_on("expand-tilde");
        if edit.quote.is_some() {
            let (mut joined, braced_edited) =
                self.completion_hook(state, hooks, |hooks, editor| {
                    let mut braced = Vec::with_capacity(prefix.len() + 2);
                    braced.extend_from_slice(&prefix);
                    braced.push(b'{');
                    for (idx, candidate) in response.candidates.iter().enumerate() {
                        if idx > 0 {
                            braced.push(b',');
                        }
                        braced.extend_from_slice(candidate_suffix(candidate, &prefix));
                    }
                    braced.push(b'}');
                    Self::requote_completion_bytes(
                        &braced,
                        &edit,
                        CompletionType::Complete,
                        quote_options,
                        hooks,
                        editor,
                        expand_tilde,
                    )
                })?;
            if braced_edited {
                return Ok(());
            }
            extend_with_trailing_char(&mut joined, &response.options);
            state
                .buffer
                .replace_range_bytes(edit.start, edit.end, &joined);
            return Ok(());
        }
        // Requote each braced piece in its own hook batch so a queued edit is
        // judged by its replay outcome: only a batch that actually edits the
        // draft stops the assembly. A queued no-op (such as an undo with an
        // empty undo list) replays as unedited and keeps the remaining pieces.
        let (mut joined, prefix_edited) = self.completion_hook(state, hooks, |hooks, editor| {
            Self::requote_completion_bytes(
                &prefix,
                &edit,
                CompletionType::Complete,
                quote_options,
                hooks,
                editor,
                expand_tilde,
            )
        })?;
        if prefix_edited {
            return Ok(());
        }
        joined.push(b'{');
        for (idx, candidate) in response.candidates.iter().enumerate() {
            let (suffix, suffix_edited) = self.completion_hook(state, hooks, |hooks, editor| {
                Self::requote_completion_bytes(
                    candidate_suffix(candidate, &prefix),
                    &edit,
                    CompletionType::Complete,
                    candidate_quote_options,
                    hooks,
                    editor,
                    expand_tilde,
                )
            })?;
            if suffix_edited {
                return Ok(());
            }
            if idx > 0 {
                joined.push(b',');
            }
            joined.extend_from_slice(&suffix);
        }
        joined.push(b'}');
        extend_with_trailing_char(&mut joined, &response.options);
        state
            .buffer
            .replace_range_bytes(edit.start, edit.end, &joined);
        Ok(())
    }

    pub(super) fn requote_completion_bytes(
        value: &[u8],
        edit: &CompletionEdit,
        completion_type: CompletionType,
        options: RequoteOptions,
        hooks: &mut impl Hooks,
        editor: &mut HookEditor,
        expand_tilde: bool,
    ) -> Vec<u8> {
        Self::requote_completion_bytes_with_hook(
            value,
            edit,
            completion_type,
            options,
            hooks,
            editor,
            expand_tilde,
        )
        .0
    }

    fn requote_completion_bytes_with_hook(
        value: &[u8],
        edit: &CompletionEdit,
        completion_type: CompletionType,
        options: RequoteOptions,
        hooks: &mut impl Hooks,
        editor: &mut HookEditor,
        expand_tilde: bool,
    ) -> (Vec<u8>, bool, Vec<u8>) {
        // Quote hooks still replace the full callback word. Present a full
        // semantic value, not the built-in provider's segment-relative candidate.
        let full_value = edit.filename_segment.as_ref().map(|segment| {
            let mut full = segment.word_prefix.clone();
            full.extend_from_slice(value);
            full
        });
        let (word_start, word, quote) = (edit.start, edit.word_bytes.as_slice(), edit.quote);
        #[cfg(windows)]
        let (word_start, word, quote) = edit
            .hook_word
            .as_ref()
            .map_or((word_start, word, quote), |(start, word, quote)| {
                (*start, word.as_slice(), *quote)
            });
        if let Some(quoted) = hooks.quote_completion(
            QuoteContext {
                value: full_value.as_deref().unwrap_or(value),
                line: &edit.line,
                point: edit.point,
                word_start,
                word_end: edit.end,
                word,
                quote,
                completion_type,
                multiple_matches: options.multiple_matches,
                quote_filename: options.quote_filename,
            },
            editor,
        ) {
            return (quoted, true, Vec::new());
        }
        // A queued no-op replays as unedited, so always consult the hook; a
        // replayed edit discards this requote with its batch.
        let extra_escaped_bytes =
            if options.quote_filename && (edit.quote.is_none() || edit.ansi_c_quote) {
                hooks.filename_quote_characters(editor).unwrap_or_default()
            } else {
                Vec::new()
            };
        let raw_start = edit
            .filename_segment
            .as_ref()
            .map_or(edit.start, |segment| segment.raw_start);
        let raw_word = edit.line.get(raw_start..edit.end).unwrap_or_default();
        let is_unescaped_named_user_path =
            is_named_user_tilde_path(edit.matching_word()) && !raw_word.starts_with(b"\\~");
        // Guarded Readline 8.3 fixtures retain a bare literal prefix unescaped:
        // `~/` for HOME absent/nonempty and `~` for HOME-empty. Keep this to
        // built-in filename completion; other tilde words and commands differ.
        let preserve_bare_tilde_value = match crate::home::env_home() {
            Some(home) if home.is_empty() => value == b"~",
            _ => value == b"~/",
        };
        let preserve_bare_tilde = edit.builtin_filename_completion
            && completion_type == CompletionType::Filename
            && raw_word == b"~"
            && !expand_tilde
            && preserve_bare_tilde_value;
        let escape_leading_tilde = options.filename_candidates
            && !preserve_bare_tilde
            && !edit.matching_word().starts_with(b"~/")
            && !is_unescaped_named_user_path
            && matches!(
                completion_type,
                CompletionType::Complete
                    | CompletionType::Filename
                    | CompletionType::MenuComplete
                    | CompletionType::MenuCompleteBackward
                    | CompletionType::InsertCompletions
            );
        // Bash escapes a leading filename `#` at line start or after whitespace.
        let starts_shell_word = edit.start == 0
            || edit
                .line
                .get(edit.start.saturating_sub(1))
                .is_some_and(u8::is_ascii_whitespace);
        let escape_leading_hash =
            options.filename_candidates && starts_shell_word && value.first() == Some(&b'#');
        // Preserve Bash's backslash-LF spelling for an unexpanded `~/` path.
        let single_quote_line_feeds = !(raw_word.starts_with(b"~/") && value.starts_with(b"~/"));
        let replacement = match edit.quote {
            Some('\'') if edit.ansi_c_quote => {
                let slash_after_quote = options.filename_candidates
                    && options.slash_after_quote
                    && value.ends_with(b"/");
                let quoted_value = if slash_after_quote {
                    &value[..value.len() - 1]
                } else {
                    value
                };
                let mut quoted = if options.quote_filename {
                    quote_ansi_c_quoted_filename_bytes(quoted_value)
                } else {
                    // Keep the active ANSI-C syntax while passing candidate bytes
                    // through when filename quoting is disabled.
                    let mut raw = b"$'".to_vec();
                    raw.extend_from_slice(quoted_value);
                    raw.push(b'\'');
                    raw
                };
                if !options.close_ansi_c_quote {
                    quoted.pop();
                }
                if slash_after_quote {
                    quoted.push(b'/');
                }
                quoted
            }
            Some('\'') => {
                let slash_after_quote = options.slash_after_quote && value.ends_with(b"/");
                let quoted_value = if slash_after_quote {
                    &value[..value.len() - 1]
                } else {
                    value
                };
                let mut quoted = quote_single_quoted_bytes(quoted_value);
                if !options.close_quote {
                    quoted.pop();
                }
                if slash_after_quote {
                    quoted.push(b'/');
                }
                quoted
            }
            Some('"') if options.filename_candidates => {
                let slash_after_quote = options.slash_after_quote && value.ends_with(b"/");
                let quoted_value = if slash_after_quote {
                    &value[..value.len() - 1]
                } else {
                    value
                };
                let mut quoted = quote_double_quoted_filename_bytes(quoted_value);
                if !options.close_quote {
                    quoted.pop();
                }
                if slash_after_quote {
                    quoted.push(b'/');
                }
                quoted
            }
            Some('"') => {
                let mut quoted = quote_double_quoted_bytes(value);
                if !options.close_quote {
                    quoted.pop();
                }
                quoted
            }
            _ if options.quote_filename => {
                let mut quoted = quote_filename_bytes_with_separators(
                    value,
                    escape_leading_tilde,
                    escape_leading_hash,
                    single_quote_line_feeds,
                    cfg!(windows)
                        && edit.builtin_filename_completion
                        && options.filename_candidates,
                    &extra_escaped_bytes,
                );
                if !options.close_quote && single_quote_line_feeds && value.contains(&b'\n') {
                    quoted.pop();
                }
                quoted
            }
            _ => value.to_vec(),
        };
        let replacement = if edit.filename_segment.is_some() {
            let mut full = edit.line[edit.start..raw_start].to_vec();
            full.extend_from_slice(&replacement);
            full
        } else {
            replacement
        };
        (replacement, false, extra_escaped_bytes)
    }

    pub(super) fn requote_common_prefix(
        response: &CompletionResponse,
        edit: &CompletionEdit,
        completion_type: CompletionType,
        hooks: &mut impl Hooks,
        editor: &mut HookEditor,
        expand_tilde: bool,
    ) -> Option<Vec<u8>> {
        Self::requote_common_prefix_with_prefix(
            response,
            edit,
            completion_type,
            hooks,
            editor,
            expand_tilde,
        )
        .map(|(_, replacement)| replacement)
    }

    fn requote_common_prefix_with_prefix(
        response: &CompletionResponse,
        edit: &CompletionEdit,
        completion_type: CompletionType,
        hooks: &mut impl Hooks,
        editor: &mut HookEditor,
        expand_tilde: bool,
    ) -> Option<(Vec<u8>, Vec<u8>)> {
        let prefix = response_common_prefix_bytes(response)?;
        if prefix.is_empty() {
            return None;
        }
        let replacement = Self::requote_completion_bytes(
            &prefix,
            edit,
            completion_type,
            RequoteOptions {
                quote_filename: response.options.quote_filename(),
                filename_candidates: response.options.filenames,
                // Built-in completion leaves an initial open quote open after
                // ambiguous common-prefix insertion; reopened segments remain open too.
                close_quote: !response.options.suppress_quote
                    && edit.filename_segment.is_none()
                    && !(edit.builtin_filename_completion && edit.has_initial_open_quote()),
                // Bash also leaves ANSI-C quotes open after ambiguous common-prefix insertion.
                close_ansi_c_quote: false,
                slash_after_quote: false,
                multiple_matches: response.candidates.len() > 1,
            },
            hooks,
            editor,
            expand_tilde,
        );
        Some((prefix, replacement))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn completion_replacement_with_directory(
        response: &CompletionResponse,
        edit: &CompletionEdit,
        selection: CandidateSelection,
        completion_type: CompletionType,
        hooks: &mut impl Hooks,
        editor: &mut HookEditor,
        filename_options: &crate::completion::filename::FilenameOptions,
        expand_tilde: bool,
        next_byte: Option<u8>,
    ) -> CompletionReplacement {
        let candidate = &response.candidates[selection.index];
        let filename_directory = if response.options.filenames {
            let mut filename_options = filename_options.clone();
            if let Some(mark_symlinked_directories) = response.options.mark_symlinked_directories {
                filename_options.mark_symlinked_directories = mark_symlinked_directories;
            }
            filename_directory_completion(
                edit.matching_word(),
                candidate.replacement_bytes(),
                &filename_options,
                candidate.filename_metadata(),
                hooks,
                response.options.mark_directories,
                editor,
            )
        } else {
            None
        };
        let append_slash = filename_directory.as_ref().is_some_and(|directory| {
            directory.append_slash
                && !candidate.replacement_bytes().ends_with(b"/")
                && next_byte != Some(b'/')
        });
        let quoted_directory = !edit.ansi_c_quote
            && edit.quote.is_some()
            && response.options.filenames
            && response.options.quote_filename()
            && filename_directory.is_some();
        let ansi_c_directory_completion =
            edit.ansi_c_quote && response.options.filenames && filename_directory.is_some();
        let ansi_c_directory = ansi_c_directory_completion && response.options.quote_filename();
        // ANSI-C directory completions stay open unless filename quoting requires
        // closing the quote so an appended slash can follow escaped text.
        let directory_needs_quote = (quoted_directory || ansi_c_directory)
            && quote_filename_bytes(candidate.replacement_bytes(), true, true, true).as_slice()
                != candidate.replacement_bytes();
        let close_quote =
            !response.options.suppress_quote && (!quoted_directory || directory_needs_quote);
        // Unquoted insertion keeps any right-hand text inside the existing
        // ANSI-C quote rather than closing it before the cursor.
        let preserve_ansi_c_suffix =
            edit.ansi_c_quote && !response.options.quote_filename() && next_byte.is_some();
        let close_ansi_c_quote = !response.options.suppress_quote
            && (!ansi_c_directory_completion || directory_needs_quote)
            && !preserve_ansi_c_suffix;
        let mut raw = candidate.replacement_bytes().to_vec();
        if append_slash {
            raw.push(b'/');
        }
        let (replacement, quote_hook_used, extra_escaped_bytes) =
            Self::requote_completion_bytes_with_hook(
                &raw,
                edit,
                completion_type,
                RequoteOptions {
                    quote_filename: response.options.quote_filename(),
                    filename_candidates: response.options.filenames,
                    close_quote,
                    close_ansi_c_quote,
                    slash_after_quote: append_slash && directory_needs_quote,
                    multiple_matches: selection.multiple_matches,
                },
                hooks,
                editor,
                expand_tilde,
            );
        let is_directory =
            filename_directory.is_some() || candidate.replacement_bytes().ends_with(b"/");
        let ansi_c_suffix_bytes = if edit.ansi_c_quote && response.options.quote_filename() {
            ansi_c_quote_suffix_bytes(&replacement)
        } else {
            0
        };
        CompletionReplacement {
            bytes: replacement,
            is_directory,
            ansi_c_suffix_bytes,
            quote_hook_used,
            extra_escaped_bytes,
        }
    }
}

pub(super) fn ansi_c_quote_suffix_bytes(bytes: &[u8]) -> usize {
    let (quote_index, suffix_bytes) = if bytes.ends_with(b"'/") {
        (bytes.len() - 2, 2)
    } else if bytes.last() == Some(&b'\'') {
        (bytes.len() - 1, 1)
    } else {
        return 0;
    };
    let preceding_backslashes = bytes[..quote_index]
        .iter()
        .rev()
        .take_while(|&&byte| byte == b'\\')
        .count();
    if preceding_backslashes % 2 == 0 {
        suffix_bytes
    } else {
        0
    }
}

fn candidate_suffix<'a>(candidate: &'a CompletionCandidate, prefix: &[u8]) -> &'a [u8] {
    candidate
        .replacement_bytes()
        .strip_prefix(prefix)
        .unwrap_or_else(|| candidate.replacement_bytes())
}

pub(super) fn extend_with_trailing_char(replacement: &mut Vec<u8>, options: &CompletionOptions) {
    let trailing = if options.nospace {
        None
    } else if let Some(ch) = options.append_character {
        Some(ch)
    } else if !options.suppress_append {
        Some(' ')
    } else {
        None
    };
    if let Some(ch) = trailing {
        let mut buf = [0; 4];
        replacement.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::{double_quoted_filename_suffix, shell_filename_suffix_overlap_len};

    #[test]
    fn double_quoted_filename_suffix_includes_spaces_and_only_the_unescaped_closer() {
        for (raw, expected) in [
            (br#"\" a-" rest"#.as_slice(), br#"\" a-""#.as_slice()),
            (br#"\\" rest"#, br#"\\""#),
            (br#"\\\" a-"tail"#, br#"\\\" a-""#),
            (br#"\q a-" rest"#, br#"\q a-""#),
            (br#"a-" rest"#, br#"a-""#),
            (br#"\" a-"#, br#"\" a-"#),
            (b"a\\", b"a\\"),
        ] {
            assert_eq!(double_quoted_filename_suffix(raw), expected, "{raw:?}");
        }
    }

    #[test]
    fn double_quoted_suffix_overlap_consumes_raw_escape_lengths_not_the_closer() {
        for (completion, raw_suffix, expected) in [
            (b"\"".as_slice(), b"\\\"\"".as_slice(), 2),
            (b"\" a-", b"\\\" a-\"", 5),
            (b"\" a-", b"\\\" a-X\"", 5),
            (b"\" a-", b"\\\" b-\"", 3),
            (b"\" a-", b"\\\"\" a-", 2),
            (b"\\", b"\\\\\"", 2),
            (b"$", b"\\$\"", 2),
            (b"`", b"\\`\"", 2),
            (b"\\q", b"\\q\"", 2),
            (b"q", b"\\q\"", 0),
            (b"\"", b"\"", 0),
            (b"\"", b"\\\"X\"", 2),
            (b" '", b" '\"", 2),
            (b"ab", b"a\\\nb\"", 4),
            (b"b", b"\\\nb\"", 3),
            (b"x", b"\\\nb\"", 0),
        ] {
            assert_eq!(
                shell_filename_suffix_overlap_len(completion, raw_suffix, Some('"')),
                Some(expected),
                "completion={completion:?}, raw_suffix={raw_suffix:?}"
            );
        }
    }

    #[test]
    fn single_quoted_suffix_overlap_consumes_concatenation_not_the_closer() {
        for (completion, raw_suffix, expected) in [
            (b"'".as_slice(), b"'\\'''".as_slice(), 4),
            (b"'tail", b"'\\''tail'", 8),
            (b"'tail", b"'\\''tall'", 6),
            (b"''", b"'\\'''\\'''", 8),
            (b"x", b"'\\'''", 0),
            (b"'", b"'", 0),
            (b"\\", b"\\'", 1),
            (b" a", b" a' rest", 2),
            (b"\"", b"\"'", 1),
        ] {
            assert_eq!(
                shell_filename_suffix_overlap_len(completion, raw_suffix, Some('\'')),
                Some(expected),
                "completion={completion:?}, raw_suffix={raw_suffix:?}"
            );
        }
    }

    #[test]
    fn unquoted_suffix_overlap_keeps_its_existing_escape_and_quote_rules() {
        for (completion, raw_suffix, expected) in [
            (b"*".as_slice(), b"\\*X".as_slice(), Some(2)),
            (b"\\", b"\\\\", Some(2)),
            (b"q", b"\\q", Some(2)),
            (b"a b", b"a b", Some(1)),
            (b"ab", b"a\\\nb", Some(4)),
            (b"\"", b"\"", None),
            (b"'", b"'", None),
        ] {
            assert_eq!(
                shell_filename_suffix_overlap_len(completion, raw_suffix, None),
                expected,
                "completion={completion:?}, raw_suffix={raw_suffix:?}"
            );
        }
    }
}
