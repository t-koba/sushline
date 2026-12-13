use super::insert::RequoteOptions;
use crate::completion::builtin::*;
use crate::completion::display::*;
use crate::completion::filename::{FilenameOptions, match_filenames};
use crate::completion::quoting::*;
use crate::completion::{
    CompletionAction, CompletionCandidate, CompletionContext, CompletionPickerContext,
    CompletionRequest, CompletionResponse, CompletionType, CompletionWordScope,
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
                // Quote each candidate with the live editor; an explicit edit
                // cancels the whole insertion.
                let (quoted, edited) = self.completion_hook(state, hooks, |hooks, editor| {
                    let mut quoted = Vec::with_capacity(response.candidates.len());
                    for candidate in &response.candidates {
                        quoted.push(Self::requote_completion_bytes(
                            candidate.replacement_bytes(),
                            &edit,
                            completion_type,
                            RequoteOptions {
                                quote_filename: response.options.quote_filename(),
                                filename_candidates: response.options.filenames,
                                close_quote: !response.options.suppress_quote,
                                close_ansi_c_quote: !response.options.suppress_quote,
                                slash_after_quote: false,
                                multiple_matches: false,
                            },
                            hooks,
                            editor,
                            expand_tilde,
                        ));
                        if editor.has_queued_explicit_edit() {
                            break;
                        }
                    }
                    quoted
                })?;
                if edited {
                    return Ok(());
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
        let Some(mut response) =
            self.generate_completion_response(state, key, completion_type, edit, hooks)?
        else {
            return Ok(None);
        };
        sort_completion_response(&mut response);
        dedup_completion_response(&mut response);
        Ok(Some(response))
    }

    pub(super) fn generate_completion_response(
        &mut self,
        state: &mut EditorState,
        key: &[u8],
        completion_type: CompletionType,
        edit: &mut CompletionEdit,
        hooks: &mut impl Hooks,
    ) -> Result<Option<CompletionResponse>, ReadlineError> {
        let mut request = CompletionRequest {
            context: CompletionContext {
                line: state.buffer.as_bytes().to_vec(),
                point: state.buffer.byte_point(),
                word_start: state.buffer.byte_index_for_char_index(edit.start),
                word_end: state.buffer.byte_index_for_char_index(edit.end),
                word: edit.word_bytes.clone(),
                quote_character: edit.quote,
                found_quote: edit.found_quote,
                quoted_ranges: edit.quoted_ranges.clone(),
                key: key.to_vec(),
                completion_type,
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
        Ok((!edited).then_some(response))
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
        let (response, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            match_filenames(
                &lookup_word,
                &display_word,
                context_owned.as_ref(),
                &filename_options,
                hooks,
                directories_only,
                editor,
            )
        })?;
        if edited {
            return Ok(None);
        }
        Ok(Some(response))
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
        let (edit, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            let state_ref = editor.state;
            Self::build_completion_edit(state_ref, hooks, editor, vi_command)
        })?;
        Ok(if edited { None } else { edit })
    }

    fn build_completion_edit(
        state: &EditorState,
        hooks: &mut impl Hooks,
        editor: &mut crate::HookEditor<'_>,
        vi_command: bool,
    ) -> Option<CompletionEdit> {
        let line = state.buffer.as_bytes();
        let point = state.buffer.byte_point();
        let quote_state = hooks
            .completion_quote_state(line, point, editor)
            .filter(|quote_state| quote_state.is_valid_for_line(line.len()));
        if editor.has_queued_explicit_edit() {
            return None;
        }
        let word_breaks = hooks
            .completion_word_breaks(editor)
            .unwrap_or_else(|| b" \t\n".to_vec());
        if editor.has_queued_explicit_edit() {
            return None;
        }
        let quote_chars = hooks.completion_quote_characters(editor);
        if editor.has_queued_explicit_edit() {
            return None;
        }
        let special_prefixes = hooks.completion_special_prefixes(editor);
        if editor.has_queued_explicit_edit() {
            return None;
        }
        let mut is_quoted = |line: &[u8], byte_index: usize| {
            quote_state.as_ref().map_or_else(
                || {
                    if editor.has_queued_explicit_edit() {
                        false
                    } else {
                        hooks.completion_word_break_is_quoted(line, byte_index, editor)
                    }
                },
                |quote_state| quote_state.is_quoted_at(byte_index),
            )
        };
        let mut edit = completion_edit(
            state,
            &word_breaks,
            quote_chars.as_deref(),
            special_prefixes.as_deref().unwrap_or_default(),
            vi_command,
            &mut is_quoted,
        );
        if let Some(quote_state) = quote_state {
            edit.quote = quote_state.quote_character;
            edit.found_quote = quote_state.found_quote;
            edit.quoted_ranges = quote_state.quoted_ranges;
            edit.quote_override = Some((edit.quote, edit.found_quote));
        }
        Some(edit)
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
