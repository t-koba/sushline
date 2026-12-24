use super::insert::RequoteOptions;
use crate::buffer::{CompletionWordStartScan, WordBeforePointScan};
use crate::completion::builtin::*;
use crate::completion::display::*;
use crate::completion::filename::FilenameOptions;
use crate::completion::quoting::*;
use crate::completion::{
    CompletionAction, CompletionCandidate, CompletionContext, CompletionOptions,
    CompletionPickerContext, CompletionRequest, CompletionResponse, CompletionType,
    CompletionWordScope, MenuCompletionEntryResult,
};
use crate::editor::{Editor, ReadlineError};
use crate::hooks::Hooks;
use crate::keymap::KeyMapName;
use crate::state::{CompletionAttemptState, EditorState};
use crate::terminal::TerminalIo;
use history::HistoryBackend;

enum FilenamePass<'a> {
    Files,
    Directories,
    Supplement,
    GlobFallback(&'a [u8]),
}

pub(crate) struct FilenameLookupScope<'a> {
    context: &'a CompletionContext,
    word: Option<std::borrow::Cow<'a, [u8]>>,
}

impl<'a> FilenameLookupScope<'a> {
    pub(crate) fn new(
        context: &'a CompletionContext,
        application_scope_matches: bool,
        application_word: Option<&'a [u8]>,
    ) -> Self {
        Self {
            context,
            word: application_scope_matches
                .then(|| application_word.unwrap_or(&context.word).into()),
        }
    }
}

impl CompletionType {
    fn is_retry(self, state: &EditorState) -> bool {
        self == Self::Complete
            && state
                .completion
                .last_attempt
                .as_ref()
                .is_some_and(|attempt| {
                    attempt.point == state.buffer.byte_point()
                        && attempt.line == state.buffer.as_bytes()
                })
    }
}

fn picker_insertion_type(completion_type: CompletionType) -> Option<CompletionType> {
    match completion_type {
        CompletionType::Complete
        | CompletionType::Command
        | CompletionType::Filename
        | CompletionType::Hostname
        | CompletionType::Username
        | CompletionType::Variable
        | CompletionType::GlobCompleteWord => Some(completion_type),
        CompletionType::PossibleCompletions => Some(CompletionType::Complete),
        CompletionType::PossibleCommandCompletions => Some(CompletionType::Command),
        CompletionType::PossibleFilenameCompletions => Some(CompletionType::Filename),
        CompletionType::PossibleHostnameCompletions => Some(CompletionType::Hostname),
        CompletionType::PossibleUsernameCompletions => Some(CompletionType::Username),
        CompletionType::PossibleVariableCompletions => Some(CompletionType::Variable),
        CompletionType::GlobListExpansions => Some(CompletionType::GlobCompleteWord),
        _ => None,
    }
}

fn is_list_type(completion_type: CompletionType) -> bool {
    matches!(
        completion_type,
        CompletionType::PossibleCompletions
            | CompletionType::PossibleCommandCompletions
            | CompletionType::PossibleFilenameCompletions
            | CompletionType::PossibleHostnameCompletions
            | CompletionType::PossibleUsernameCompletions
            | CompletionType::PossibleVariableCompletions
            | CompletionType::GlobListExpansions
    )
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(super) fn record_readline_completion(
        &mut self,
        key: &[u8],
        completion_type: CompletionType,
        retry: bool,
        old_menu_complete: bool,
    ) {
        let what_to_do = match completion_type {
            CompletionType::Complete
            | CompletionType::Command
            | CompletionType::Filename
            | CompletionType::Hostname
            | CompletionType::Username
            | CompletionType::Variable => {
                if retry {
                    b'?'
                } else if self.variable_is_on("show-all-if-ambiguous") {
                    b'!'
                } else if self.variable_is_on("show-all-if-unmodified") {
                    b'@'
                } else {
                    b'\t'
                }
            }
            CompletionType::PossibleCompletions
            | CompletionType::PossibleCommandCompletions
            | CompletionType::PossibleFilenameCompletions
            | CompletionType::PossibleHostnameCompletions
            | CompletionType::PossibleUsernameCompletions
            | CompletionType::PossibleVariableCompletions => b'?',
            CompletionType::InsertCompletions => b'*',
            CompletionType::MenuComplete | CompletionType::MenuCompleteBackward => b'%',
            _ => return,
        };
        let update_key = match completion_type {
            CompletionType::Complete
            | CompletionType::PossibleCompletions
            | CompletionType::InsertCompletions => true,
            CompletionType::MenuComplete | CompletionType::MenuCompleteBackward => {
                old_menu_complete
            }
            // Bash's type-specific wrappers call rl_complete_internal directly;
            // they change the operation code but do not record an invoking key.
            _ => false,
        };
        self.readline_completion
            .update(i32::from(what_to_do), update_key.then_some(key));
    }

    /// An explicit hook edit or a selection consumes the request.
    fn try_picker(
        &mut self,
        state: &mut EditorState,
        response: &CompletionResponse,
        edit: &CompletionEdit,
        completion_type: CompletionType,
        hooks: &mut impl Hooks,
    ) -> Result<bool, ReadlineError> {
        let Some(insertion_type) = picker_insertion_type(completion_type) else {
            return Ok(false);
        };
        if response.options.action == Some(CompletionAction::DisplayOnly) {
            return Ok(false);
        }
        if response.candidates.is_empty() {
            return Ok(false);
        }
        if !is_list_type(completion_type) && response.candidates.len() < 2 {
            return Ok(false);
        }
        let context = CompletionPickerContext {
            candidates: &response.candidates,
            line: &edit.line,
            point: edit.point,
            word: edit.matching_word(),
            completion_type,
        };
        let (selected, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks.select_completion_candidate(context, editor)
        })?;
        if edited {
            return Ok(true);
        }
        let Some(index) = selected else {
            return Ok(false);
        };
        let Some(candidate) = response.candidates.get(index) else {
            self.ding()?;
            return Ok(false);
        };
        state.completion.last_attempt = None;
        let single = CompletionResponse {
            candidates: vec![candidate.clone()],
            common_prefix: response.common_prefix.clone(),
            options: response.options.clone(),
        };
        let stored = is_list_type(completion_type).then(|| single.clone());
        self.insert_completion_response(state, single, edit, insertion_type, hooks)?;
        if stored.is_some() {
            state.completion.last_completion = stored;
        }
        Ok(true)
    }

    pub(crate) fn complete(
        &mut self,
        state: &mut EditorState,
        key: &[u8],
        mut completion_type: CompletionType,
        old_menu_complete: bool,
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        if self.variable_is_on("disable-completion") {
            if insert_disabled_completion_key(state, key) {
                state.record_undo();
            } else {
                self.ding()?;
            }
            return Ok(());
        }
        // vi-complete can call complete, but GNU remembers the bound command,
        // not the delegated operation, when deciding the next retry.
        let primes_retry = completion_type == CompletionType::Complete;
        if completion_type == CompletionType::ViComplete {
            completion_type = match key {
                b"*" => CompletionType::InsertCompletions,
                b"=" => CompletionType::PossibleCompletions,
                _ => CompletionType::Complete,
            };
        }
        let retry = completion_type.is_retry(state);
        if !primes_retry {
            state.completion.last_attempt = None;
        }
        if matches!(
            completion_type,
            CompletionType::MenuComplete | CompletionType::MenuCompleteBackward
        ) && let Some(previous) = state.completion.menu_completion.take()
        {
            self.menu_complete_from_previous(
                state,
                previous,
                completion_type == CompletionType::MenuCompleteBackward,
                old_menu_complete,
                hooks,
            )?;
            return Ok(());
        }

        self.record_readline_completion(key, completion_type, retry, old_menu_complete);
        let Some(mut edit) = self.completion_edit(state, hooks)? else {
            return Ok(());
        };
        // GNU reports '?' on retry, but the command (including picker policy)
        // remains complete, not possible-completions.
        let provider_mode = if retry {
            CompletionType::PossibleCompletions
        } else {
            completion_type
        };
        let Some(response) =
            self.completion_response(state, key, provider_mode, &mut edit, hooks)?
        else {
            return Ok(());
        };
        if self.try_picker(state, &response, &edit, completion_type, hooks)? {
            return Ok(());
        }
        match completion_type {
            kind if is_list_type(kind) || (retry && response.candidates.len() > 1) => {
                // Only a listing by complete retains the previous attempt.
                let word = if retry {
                    edit.matching_word()
                } else {
                    &edit.word_bytes
                };
                if self.display_completions_for_word(state, &response, word, hooks)? {
                    return Ok(());
                }
                state.completion.last_completion = Some(response);
            }
            CompletionType::MenuComplete | CompletionType::MenuCompleteBackward => {
                self.menu_complete(
                    state,
                    response,
                    completion_type == CompletionType::MenuCompleteBackward,
                    old_menu_complete,
                    &edit,
                    hooks,
                )?;
            }
            CompletionType::InsertCompletions => {
                if response.candidates.is_empty() {
                    self.ding()?;
                    return Ok(());
                }
                let expand_tilde = self.variables.is_on("expand-tilde");
                // Requote each candidate in its own hook batch so a queued edit is
                // judged by its replay outcome: only a batch that actually edits the
                // draft stops the assembly. A queued no-op (such as an undo with an
                // empty undo list) replays as unedited and keeps the remaining
                // candidates.
                let quote_options = RequoteOptions {
                    quote_filename: response.options.quote_filename(),
                    filename_candidates: response.options.filenames,
                    close_quote: !response.options.suppress_quote,
                    slash_after_quote: false,
                    multiple_matches: false,
                };
                let mut quoted = Vec::with_capacity(response.candidates.len());
                for candidate in &response.candidates {
                    let (requoted, requote_edited) =
                        self.completion_hook(state, hooks, |hooks, editor| {
                            Self::requote_completion_bytes(
                                candidate.replacement_bytes(),
                                &edit,
                                completion_type,
                                quote_options,
                                hooks,
                                editor,
                                expand_tilde,
                            )
                        })?;
                    if requote_edited {
                        return Ok(());
                    }
                    quoted.push(requoted);
                }
                state.buffer.delete_range_bytes(edit.start, edit.end);
                for replacement_bytes in &quoted {
                    state.buffer.insert_bytes(replacement_bytes);
                    state.buffer.insert_char(' ');
                }
                state.completion.last_completion = Some(response);
            }
            CompletionType::GlobExpandWord => {
                if !response.candidates.is_empty() {
                    let mut expanded = Vec::new();
                    for (idx, candidate) in response.candidates.iter().enumerate() {
                        if idx > 0 {
                            expanded.push(b' ');
                        }
                        expanded.extend_from_slice(candidate.replacement_bytes());
                    }
                    if response.candidates.len() > 1 {
                        expanded.push(b' ');
                    }
                    state
                        .buffer
                        .replace_range_bytes(edit.start, edit.end, &expanded);
                } else {
                    self.ding()?;
                }
                state.completion.last_completion = Some(response);
            }
            _ => {
                if self.insert_completion_response(
                    state,
                    response,
                    &edit,
                    completion_type,
                    hooks,
                )? {
                    return Ok(());
                }
                state.completion.last_attempt = (primes_retry
                    && state.buffer.as_bytes() == edit.line)
                    .then_some(CompletionAttemptState {
                        line: edit.line,
                        point: state.buffer.byte_point(),
                    });
            }
        }
        Ok(())
    }

    /// Generate and display possible completions for a command (with key)
    /// or a startup/idle hook (no key, normal confirmation, no picker).
    pub(crate) fn list_completions(
        &mut self,
        state: &mut EditorState,
        command_key: Option<&[u8]>,
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        state.completion.menu_completion = None;
        if self.variable_is_on("disable-completion") {
            self.ding()?;
            return Ok(());
        }

        if let Some(key) = command_key {
            self.readline_completion.update(b'?' as i32, Some(key));
        }
        let Some(mut edit) = self.completion_edit(state, hooks)? else {
            return Ok(());
        };
        let Some(response) = self.completion_response(
            state,
            command_key.unwrap_or_default(),
            CompletionType::PossibleCompletions,
            &mut edit,
            hooks,
        )?
        else {
            return Ok(());
        };
        let edited = if command_key.is_none() {
            self.display_completions_for_word(state, &response, &edit.word_bytes, hooks)?
        } else if self.try_picker(
            state,
            &response,
            &edit,
            CompletionType::PossibleCompletions,
            hooks,
        )? {
            return Ok(());
        } else {
            self.display_completions_for_word_without_query(
                state,
                &response,
                &edit.word_bytes,
                hooks,
            )?
        };
        if !edited {
            state.completion.last_completion = Some(response);
        }
        Ok(())
    }

    pub(super) fn completion_response(
        &mut self,
        state: &mut EditorState,
        key: &[u8],
        completion_type: CompletionType,
        edit: &mut CompletionEdit,
        hooks: &mut impl Hooks,
    ) -> Result<Option<CompletionResponse>, ReadlineError> {
        // Owned filename metadata moves with each row through filtering,
        // sorting, and deduplication, so no side map is finalized here.
        let Some((mut response, context)) =
            self.generate_completion_response(state, key, completion_type, edit, hooks)?
        else {
            return Ok(None);
        };
        sort_completion_response(&mut response);
        dedup_completion_response(&mut response);
        let had_candidates = !response.candidates.is_empty();
        let ((), edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks.prune_completion_candidates(&context, &mut response.candidates, editor)
        })?;
        if edited || (had_candidates && response.candidates.is_empty()) {
            return Ok(None);
        }
        Ok(Some(response))
    }

    pub(super) fn generate_completion_response(
        &mut self,
        state: &mut EditorState,
        key: &[u8],
        completion_type: CompletionType,
        edit: &mut CompletionEdit,
        hooks: &mut impl Hooks,
    ) -> Result<Option<(CompletionResponse, CompletionContext)>, ReadlineError> {
        let mut request = CompletionRequest {
            context: CompletionContext {
                line: state.buffer.as_bytes().to_vec(),
                point: state.buffer.byte_point(),
                word_start: edit.start,
                word_end: edit.end,
                word: edit.word_bytes.clone(),
                quote_character: edit.quote,
                found_quote: edit.found_quote,
                quoted_ranges: edit.quoted_ranges.clone(),
                key: key.to_vec(),
                completion_type,
                readline: self.readline_completion,
            },
        };
        // Preserve the editor's filename scope and spelling independently of
        // both application word substitutions.
        let segment = edit.reopened_filename_segment();
        let filename_context =
            filename_completion_context(&request.context, segment.as_ref(), edit);
        let filename_scope_matches = filename_context == request.context;
        let (dequoted_word, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks.dequote_completion_word(
                &request.context,
                CompletionWordScope::Application,
                editor,
            )
        })?;
        if edited {
            return Ok(None);
        }
        if let Some(word) = &dequoted_word {
            request.context.word.clone_from(word);
        }
        let (rewrite, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks.rewrite_completion_word(&request.context, editor)
        })?;
        if edited {
            return Ok(None);
        }
        if let Some(word) = rewrite {
            request.context.word = word;
        }
        let mut filename_scope = FilenameLookupScope::new(
            &filename_context,
            filename_scope_matches,
            dequoted_word.as_deref(),
        );
        let Some((mut response, builtin_filenames)) = self.resolve_completion_response(
            state,
            &request,
            &edit.word_bytes,
            &mut filename_scope,
            hooks,
        )?
        else {
            return Ok(None);
        };
        if builtin_filenames {
            edit.select_builtin_filename(&filename_context, segment);
        }
        apply_extended_completion_options(&mut response);
        let edited =
            self.run_completion_filter(state, &request.context, &mut response.candidates, hooks)?;
        Ok((!edited).then_some((response, request.context)))
    }

    pub(crate) fn run_completion_filter(
        &mut self,
        state: &mut EditorState,
        context: &CompletionContext,
        candidates: &mut Vec<CompletionCandidate>,
        hooks: &mut impl Hooks,
    ) -> Result<bool, ReadlineError> {
        let ((), edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks.filter_completion_candidates(context, candidates, editor)
        })?;
        Ok(edited)
    }

    fn filename_lookup(
        &mut self,
        state: &mut EditorState,
        scope: &mut FilenameLookupScope<'_>,
        pass: FilenamePass<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<Option<CompletionResponse>, ReadlineError> {
        let (word, context) = if let FilenamePass::GlobFallback(original) = pass {
            (original, None)
        } else {
            if scope.word.is_none() {
                let (word, edited) = self.completion_hook(state, hooks, |hooks, editor| {
                    hooks.dequote_completion_word(
                        scope.context,
                        CompletionWordScope::Filename,
                        editor,
                    )
                })?;
                if edited {
                    return Ok(None);
                }
                // Cache even the native spelling for a subsequent plusdirs pass.
                scope.word =
                    Some(word.map_or_else(|| scope.context.word.as_slice().into(), Into::into));
            }
            (scope.word.as_deref().unwrap(), Some(scope.context))
        };
        let rewrite = if matches!(pass, FilenamePass::Supplement) {
            None
        } else {
            let quote = context.and_then(|source| source.quote_character);
            let (rewrite, edited) = self.completion_hook(state, hooks, |hooks, editor| {
                hooks.rewrite_filename_lookup_word(word, quote, editor)
            })?;
            if edited {
                return Ok(None);
            }
            rewrite
        };
        let filename_options = self.filename_options();
        let directories_only = matches!(pass, FilenamePass::Directories | FilenamePass::Supplement);
        let lookup_word = rewrite.as_deref().unwrap_or(word).to_vec();
        let display_word = context
            .map_or(word, |source| source.word.as_slice())
            .to_vec();
        let context_owned = context.cloned();
        // Each filename rewrite runs in its own hook batch (see
        // `match_filenames_batched`) so a queued no-op undo keeps the
        // remaining rewrites and entries instead of truncating to empty.
        self.match_filenames_batched(
            state,
            &lookup_word,
            &display_word,
            context_owned.as_ref(),
            &filename_options,
            hooks,
            directories_only,
        )
    }

    fn resolve_completion_response(
        &mut self,
        state: &mut EditorState,
        request: &CompletionRequest,
        original_word: &[u8],
        filename_scope: &mut FilenameLookupScope<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<Option<(CompletionResponse, bool)>, ReadlineError> {
        let (attempt, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks.complete(request.clone(), editor)
        })?;
        if edited {
            return Ok(None);
        }
        let Some(mut response) = attempt else {
            return self.default_completion(state, request, original_word, filename_scope, hooks);
        };
        let mut empty_application_response = false;
        let mut builtin_filename_fallback = false;
        if response.candidates.is_empty()
            && (response.options.bashdefault
                || response.options.default
                || response.options.dirnames
                || response.options.plusdirs)
        {
            let options = std::mem::take(&mut response.options);
            if options.bashdefault {
                let (fallback, edited) = self.completion_hook(state, hooks, |hooks, editor| {
                    hooks.default_complete(request, editor)
                })?;
                if edited {
                    return Ok(None);
                }
                if let Some(application_response) = fallback {
                    response = application_response;
                }
            }
            empty_application_response = response.candidates.is_empty();
            if empty_application_response && (options.default || options.dirnames) {
                let pass = if options.default {
                    FilenamePass::Files
                } else {
                    FilenamePass::Directories
                };
                let Some(fallback) = self.filename_lookup(state, filename_scope, pass, hooks)?
                else {
                    return Ok(None);
                };
                response = fallback;
                builtin_filename_fallback = true;
            }
            merge_completion_options(&mut response.options, options);
        }
        if response.options.plusdirs {
            // `plusdirs` supplements COMPREPLY even when it is nonempty. Keep
            // callback replacements full-word, while matching these built-in
            // directory candidates against the active filename segment.
            let pass = if empty_application_response {
                FilenamePass::Directories
            } else {
                FilenamePass::Supplement
            };
            let Some(directories) = self.filename_lookup(state, filename_scope, pass, hooks)?
            else {
                return Ok(None);
            };
            response.candidates.extend(directories.candidates);
            builtin_filename_fallback |= empty_application_response;
        }
        Ok(Some((response, builtin_filename_fallback)))
    }

    pub(super) fn completion_edit(
        &mut self,
        state: &mut EditorState,
        hooks: &mut impl Hooks,
    ) -> Result<Option<CompletionEdit>, ReadlineError> {
        let vi_command = matches!(self.keymap.current_builtin(), KeyMapName::ViCommand);
        // Fetch each word-selection input in its own hook batch so a queued edit is
        // judged by its replay outcome: only a batch that actually edits the
        // draft aborts the edit. A queued no-op (such as an undo with an empty
        // undo list) replays as unedited and keeps the remaining inputs.
        let (quote_state_raw, quote_edited) =
            self.completion_hook(state, hooks, |hooks, editor| {
                let line = editor.state.buffer.as_bytes();
                let point = editor.state.buffer.byte_point();
                hooks.completion_quote_state(line, point, editor)
            })?;
        if quote_edited {
            return Ok(None);
        }
        let line_len = state.buffer.as_bytes().len();
        let quote_state =
            quote_state_raw.filter(|quote_state| quote_state.is_valid_for_line(line_len));
        let (word_breaks, breaks_edited) =
            self.completion_hook(state, hooks, |hooks, editor| {
                hooks
                    .completion_word_breaks(editor)
                    .unwrap_or_else(|| b" \t\n".to_vec())
            })?;
        if breaks_edited {
            return Ok(None);
        }
        let (quote_chars, chars_edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks.completion_quote_characters(editor)
        })?;
        if chars_edited {
            return Ok(None);
        }
        let (special_prefixes, prefixes_edited) =
            self.completion_hook(state, hooks, |hooks, editor| {
                hooks.completion_special_prefixes(editor)
            })?;
        if prefixes_edited {
            return Ok(None);
        }
        self.build_completion_edit_batched(
            state,
            hooks,
            vi_command,
            quote_state,
            &word_breaks,
            quote_chars.as_deref(),
            special_prefixes.as_deref().unwrap_or_default(),
        )
    }

    /// Backward word scan with every quoted-break probe in its own hook batch.
    /// Returns `Ok(None)` when a probe batch edits the draft (the scan is
    /// discarded like the pre-`ca2e7bd7` explicit-edit path); a no-op replay
    /// keeps scanning. Shared by dynamic history and spell correction.
    pub(crate) fn word_before_point_batched(
        &mut self,
        state: &mut EditorState,
        hooks: &mut impl Hooks,
        word_breaks: &[u8],
    ) -> Result<Option<Vec<u8>>, ReadlineError> {
        let line = state.buffer.as_bytes().to_vec();
        let point = state.buffer.byte_point().min(line.len());
        // Scan backwards for the nearest unquoted break; quoted breaks are
        // skipped. No unquoted break leaves the word starting at zero.
        let mut scan = WordBeforePointScan::new(&line, point, word_breaks);
        let mut word_start = 0usize;
        while let Some(probe_index) = scan.next_break() {
            let Some(quoted) =
                self.probe_completion_break_quoted(state, hooks, &line, None, probe_index)?
            else {
                return Ok(None);
            };
            if !quoted {
                word_start = probe_index + 1;
                break;
            }
        }
        Ok(Some(line[word_start..point].to_vec()))
    }

    /// Resolve one quoted-break probe: a valid quote state answers directly,
    /// otherwise the probe runs in its own hook batch. Returns `Ok(None)` when
    /// the batch edits the draft (the scan aborts like the pre-`ca2e7bd7`
    /// explicit-edit path); a no-op replay keeps scanning with the hook's answer.
    fn probe_completion_break_quoted(
        &mut self,
        state: &mut EditorState,
        hooks: &mut impl Hooks,
        line: &[u8],
        quote_state: Option<&crate::completion::CompletionQuoteState>,
        byte_index: usize,
    ) -> Result<Option<bool>, ReadlineError> {
        if let Some(quote_state) = quote_state {
            return Ok(Some(quote_state.is_quoted_at(byte_index)));
        }
        let (quoted, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks.completion_word_break_is_quoted(line, byte_index, editor)
        })?;
        Ok((!edited).then_some(quoted))
    }

    #[allow(clippy::too_many_arguments)]
    fn build_completion_edit_batched(
        &mut self,
        state: &mut EditorState,
        hooks: &mut impl Hooks,
        vi_command: bool,
        quote_state: Option<crate::completion::CompletionQuoteState>,
        word_breaks: &[u8],
        quote_chars: Option<&[u8]>,
        special_prefixes: &[u8],
    ) -> Result<Option<CompletionEdit>, ReadlineError> {
        // Every quoted-break probe runs in its own hook batch: after each
        // probe batch, a replay that edited the draft stops the scan
        // immediately (the edit is discarded like the pre-`ca2e7bd7` guard),
        // while a no-op replay keeps scanning with the hook's answer.
        let line = state.buffer.as_bytes().to_vec();
        let point = state.buffer.byte_point().min(line.len());
        let mut end = point;
        let mut point_break_quoted: Option<bool> = None;
        if vi_command
            && let Some(&byte) = line.get(point)
            && word_breaks.contains(&byte)
        {
            let Some(quoted) = self.probe_completion_break_quoted(
                state,
                hooks,
                &line,
                quote_state.as_ref(),
                point,
            )?
            else {
                return Ok(None);
            };
            point_break_quoted = Some(quoted);
        }
        if vi_command && point_break_quoted != Some(false) {
            end = state.buffer.next_char_boundary(point).min(line.len());
        }
        let quote_chars_resolved = quote_chars.unwrap_or(b"'\"");
        let raw_end = end.min(line.len());
        // Both bounds share the buffer's resumable scan: the ordinary word lets
        // any byte escape its successor, while native filenames use the quoting
        // owner's escape policy. Each candidate break still probes in its own
        // hook batch below.
        let mut scan = CompletionWordStartScan::new(
            &line,
            raw_end,
            word_breaks,
            Some(quote_chars_resolved),
            |_| true,
        );
        while let Some(probe_index) = scan.next_break() {
            let quoted = match (probe_index == point, point_break_quoted) {
                (true, Some(cached)) => cached,
                _ => {
                    let Some(quoted) = self.probe_completion_break_quoted(
                        state,
                        hooks,
                        &line,
                        quote_state.as_ref(),
                        probe_index,
                    )?
                    else {
                        return Ok(None);
                    };
                    quoted
                }
            };
            scan.observe_break(probe_index, quoted);
        }
        let body_start = scan.start();
        #[cfg(windows)]
        let filename_prefix = {
            let mut native_scan = CompletionWordStartScan::new(
                &line,
                raw_end,
                word_breaks,
                Some(quote_chars_resolved),
                crate::completion::quoting::native_filename_escape,
            );
            while let Some(probe_index) = native_scan.next_break() {
                let Some(quoted) = self.probe_completion_break_quoted(
                    state,
                    hooks,
                    &line,
                    quote_state.as_ref(),
                    probe_index,
                )?
                else {
                    return Ok(None);
                };
                native_scan.observe_break(probe_index, quoted);
            }
            crate::completion::quoting::retained_completion_prefix(
                &line,
                native_scan.start(),
                special_prefixes,
            )
        };
        let prefix = crate::completion::quoting::retained_completion_prefix(
            &line,
            body_start,
            special_prefixes,
        );
        let start = prefix.start;
        let ansi_c_quote = line
            .get(body_start..end)
            .is_some_and(|raw| raw.starts_with(b"$'"));
        let (word_bytes, quote, found_quote) =
            crate::completion::quoting::dequote_completion_prefix(&line, prefix, end, false);
        let mut edit = CompletionEdit {
            start,
            body_start,
            end,
            word_bytes,
            quote,
            found_quote,
            quoted_ranges: Vec::new(),
            quote_override: None,
            ansi_c_quote,
            line: line.clone(),
            point,
            filename_segment: None,
            builtin_filename_completion: false,
            #[cfg(windows)]
            filename_prefix,
            #[cfg(windows)]
            hook_word: None,
        };
        if let Some(quote_state) = quote_state {
            edit.quote = quote_state.quote_character;
            edit.found_quote = quote_state.found_quote;
            edit.quoted_ranges = quote_state.quoted_ranges;
            edit.quote_override = Some((edit.quote, edit.found_quote));
        }
        Ok(Some(edit))
    }

    pub(super) fn filename_options(&self) -> FilenameOptions {
        FilenameOptions::from_variables(&self.variables)
    }

    pub(crate) fn editing_word_breaks(
        &mut self,
        state: &mut EditorState,
        hooks: &mut impl Hooks,
    ) -> Result<Option<Option<String>>, ReadlineError> {
        let (breaks, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks
                .editing_word_breaks(editor)
                .map(|bytes| crate::buffer::bytes_decoded_lossless(&bytes))
        })?;
        Ok(if edited { None } else { Some(breaks) })
    }

    fn menu_completion_response(
        &mut self,
        state: &mut EditorState,
        text: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<(Option<CompletionResponse>, bool), ReadlineError> {
        let mut candidates = Vec::new();
        let mut filenames = false;
        let mut index = 0usize;
        loop {
            let (next, edited) = self.completion_hook(state, hooks, |hooks, editor| {
                hooks.menu_completion_entry(text, index, editor)
            })?;
            if edited {
                return Ok((None, true));
            }
            let next_is_filename = matches!(&next, MenuCompletionEntryResult::FilenameEntry(_));
            match next {
                MenuCompletionEntryResult::Entry(entry)
                | MenuCompletionEntryResult::FilenameEntry(entry) => {
                    filenames |= next_is_filename;
                    candidates.push(CompletionCandidate::plain(entry));
                }
                MenuCompletionEntryResult::UseDefault if index == 0 => return Ok((None, false)),
                MenuCompletionEntryResult::UseDefault | MenuCompletionEntryResult::End => break,
            }
            let Some(next_index) = index.checked_add(1) else {
                break;
            };
            index = next_index;
        }
        // Measured GNU behavior for `rl_filename_completion_desired` set inside
        // `rl_menu_completion_entry_function`: the prune hook still observes a
        // filename response and existing directories still take a trailing slash
        // on menu insertion, but the inserted candidate bytes are never filename
        // quoted. `noquote` keeps directory detection (which only reads
        // `filenames`) while `quote_filename()` reports false so menu insertion
        // stays raw.
        let noquote = filenames;
        Ok((
            Some(CompletionResponse {
                candidates,
                options: CompletionOptions {
                    filenames,
                    noquote,
                    ..CompletionOptions::default()
                },
                ..CompletionResponse::default()
            }),
            false,
        ))
    }

    // The boolean identifies the built-in filename provider, not merely a
    // response whose candidates an application marked as filenames.
    pub(crate) fn default_completion(
        &mut self,
        state: &mut EditorState,
        request: &CompletionRequest,
        original_word: &[u8],
        filename_scope: &mut FilenameLookupScope<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<Option<(CompletionResponse, bool)>, ReadlineError> {
        let kind = request.context.completion_type;
        let mut builtin_filenames = false;
        let response = match kind {
            CompletionType::Command | CompletionType::PossibleCommandCompletions => {
                let (response, edited) = self.completion_hook(state, hooks, |hooks, editor| {
                    complete_commands_with_hooks_bytes(original_word, hooks, editor)
                })?;
                if edited {
                    return Ok(None);
                }
                response
            }
            CompletionType::Username | CompletionType::PossibleUsernameCompletions => {
                let (response, edited) = self.completion_hook(state, hooks, |hooks, editor| {
                    complete_users(original_word, hooks, editor)
                })?;
                if edited {
                    return Ok(None);
                }
                response
            }
            CompletionType::Variable | CompletionType::PossibleVariableCompletions => {
                let (response, edited) = self.completion_hook(state, hooks, |hooks, editor| {
                    complete_variables(original_word, hooks, editor)
                })?;
                if edited {
                    return Ok(None);
                }
                response
            }
            CompletionType::Filename
            | CompletionType::PossibleFilenameCompletions
            | CompletionType::Complete
            | CompletionType::MenuComplete
            | CompletionType::MenuCompleteBackward
            | CompletionType::InsertCompletions
            | CompletionType::PossibleCompletions => {
                if !matches!(
                    kind,
                    CompletionType::Filename | CompletionType::PossibleFilenameCompletions
                ) {
                    let (fallback, edited) =
                        self.completion_hook(state, hooks, |hooks, editor| {
                            hooks.default_complete(request, editor)
                        })?;
                    if edited {
                        return Ok(None);
                    }
                    if let Some(response) = fallback {
                        return Ok(Some((response, false)));
                    }
                }
                if matches!(
                    kind,
                    CompletionType::MenuComplete | CompletionType::MenuCompleteBackward
                ) {
                    let (response, edited) =
                        self.menu_completion_response(state, &request.context.word, hooks)?;
                    if edited {
                        return Ok(None);
                    }
                    if let Some(response) = response {
                        return Ok(Some((response, false)));
                    }
                }
                let Some(response) =
                    self.filename_lookup(state, filename_scope, FilenamePass::Files, hooks)?
                else {
                    return Ok(None);
                };
                builtin_filenames = true;
                response
            }
            CompletionType::GlobCompleteWord
            | CompletionType::GlobExpandWord
            | CompletionType::GlobListExpansions => {
                let utf8_locale = self.variables.utf8_locale();
                let (hook_response, edited) =
                    self.completion_hook(state, hooks, |hooks, editor| {
                        glob_expand_matches(original_word, hooks, editor)
                    })?;
                if edited {
                    return Ok(None);
                }
                if let Some(response) = hook_response {
                    response
                } else if let Some(enumerated) = glob_enumerate(original_word, utf8_locale) {
                    enumerated
                } else {
                    return Ok(self
                        .filename_lookup(
                            state,
                            filename_scope,
                            FilenamePass::GlobFallback(original_word),
                            hooks,
                        )?
                        .map(|response| (response, false)));
                }
            }
            CompletionType::Hostname | CompletionType::PossibleHostnameCompletions => {
                let (response, edited) = self.completion_hook(state, hooks, |hooks, editor| {
                    complete_hosts(original_word, hooks, editor)
                })?;
                if edited {
                    return Ok(None);
                }
                response
            }
            CompletionType::DynamicHistory => CompletionResponse::default(),
            CompletionType::ViComplete => unreachable!("vi-complete is normalized before dispatch"),
        };
        Ok(Some((response, builtin_filenames)))
    }
}
