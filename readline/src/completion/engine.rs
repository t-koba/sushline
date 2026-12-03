use super::insert::RequoteOptions;
use crate::completion::builtin::*;
use crate::completion::display::*;
use crate::completion::filename::{
    FilenameMatches, FilenameOptions, complete_directories_in_context,
    complete_filenames_in_context,
};
use crate::completion::quoting::*;
use crate::completion::{CompletionContext, CompletionRequest, CompletionResponse, CompletionType};
use crate::editor::{Editor, ReadlineError};
use crate::hooks::Hooks;
use crate::keymap::KeyMapName;
use crate::state::EditorState;
use crate::terminal::TerminalIo;

impl<T> Editor<T>
where
    T: TerminalIo,
{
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
        if completion_type == CompletionType::ViComplete {
            completion_type = match key {
                b"*" => CompletionType::InsertCompletions,
                b"=" => CompletionType::PossibleCompletions,
                _ => CompletionType::Complete,
            };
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

        let mut edit = self.completion_edit(state, hooks);
        let response = self.completion_response(state, key, completion_type, &mut edit, hooks);
        match completion_type {
            CompletionType::PossibleCompletions
            | CompletionType::PossibleCommandCompletions
            | CompletionType::PossibleFilenameCompletions
            | CompletionType::PossibleHostnameCompletions
            | CompletionType::PossibleUsernameCompletions
            | CompletionType::PossibleVariableCompletions
            | CompletionType::GlobListExpansions => {
                self.display_completions_for_word(
                    state,
                    &response,
                    &edit.word_bytes,
                    &edit.filename_matches,
                    hooks,
                )?;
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
                state.buffer.delete_range_bytes(edit.start, edit.end);
                for candidate in &response.candidates {
                    let replacement_bytes = self.requote_completion_bytes(
                        candidate.replacement_bytes(),
                        &edit,
                        completion_type,
                        RequoteOptions {
                            quote_filename: response.options.quote_filename(),
                            filename_candidates: response.options.filenames,
                            close_quote: !response.options.suppress_quote,
                            close_ansi_c_quote: !response.options.suppress_quote,
                            slash_after_quote: false,
                        },
                        hooks,
                    );
                    state.buffer.insert_bytes(&replacement_bytes);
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
            _ => self.insert_completion_response(state, response, &edit, completion_type, hooks)?,
        }
        Ok(())
    }

    /// Generate and display possible completions without confirmation, as an
    /// application-command list operation. Configured paging remains active.
    pub(crate) fn list_completions(
        &mut self,
        state: &mut EditorState,
        key: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        state.completion.menu_completion = None;
        if self.variable_is_on("disable-completion") {
            self.ding()?;
            return Ok(());
        }

        let mut edit = self.completion_edit(state, hooks);
        let response = self.completion_response(
            state,
            key,
            CompletionType::PossibleCompletions,
            &mut edit,
            hooks,
        );
        self.display_completions_for_word_without_query_with_matches(
            state,
            &response,
            &edit.word_bytes,
            &edit.filename_matches,
            hooks,
        )?;
        state.completion.last_completion = Some(response);
        Ok(())
    }

    pub(super) fn completion_response(
        &mut self,
        state: &EditorState,
        key: &[u8],
        completion_type: CompletionType,
        edit: &mut CompletionEdit,
        hooks: &mut impl Hooks,
    ) -> CompletionResponse {
        let mut response =
            self.generate_completion_response(state, key, completion_type, edit, hooks);
        sort_completion_response(&mut response);
        dedup_completion_response(&mut response);
        response
    }

    pub(super) fn generate_completion_response(
        &mut self,
        state: &EditorState,
        key: &[u8],
        completion_type: CompletionType,
        edit: &mut CompletionEdit,
        hooks: &mut impl Hooks,
    ) -> CompletionResponse {
        let mut request = CompletionRequest {
            context: CompletionContext {
                line: state.buffer.as_bytes().to_vec(),
                point: state.buffer.byte_point(),
                word_start: state.buffer.byte_index_for_char_index(edit.start),
                word_end: state.buffer.byte_index_for_char_index(edit.end),
                word: edit.word_bytes.clone(),
                quote_character: edit.quote,
                found_quote: edit.found_quote,
                key: key.to_vec(),
                completion_type,
            },
        };
        // Built-in lookup and editing retain the original word. Only a
        // built-in filename result can select the platform's filename scope.
        let segment = edit.reopened_filename_segment();
        let filename_context =
            filename_completion_context(&request.context, segment.as_ref(), edit);
        if let Some(word) = hooks.rewrite_completion_word(&request.context) {
            request.context.word = word;
        }
        let (mut response, builtin_filenames) = self.resolve_completion_response(
            &request,
            &edit.word_bytes,
            &filename_context,
            hooks,
            &mut edit.filename_matches,
        );
        if builtin_filenames {
            edit.select_builtin_filename(&filename_context, segment);
        }
        apply_extended_completion_options(&mut response, &mut edit.filename_matches);
        hooks.filter_completion_candidates(&request.context, &mut response.candidates);
        response
    }

    fn resolve_completion_response(
        &mut self,
        request: &CompletionRequest,
        original_word: &[u8],
        filename_context: &CompletionContext,
        hooks: &mut impl Hooks,
        matches: &mut FilenameMatches,
    ) -> (CompletionResponse, bool) {
        let Some(mut response) = hooks.complete(request.clone()) else {
            return self.default_completion(
                request,
                original_word,
                filename_context,
                hooks,
                matches,
            );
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
            if options.bashdefault
                && let Some(application_response) = hooks.default_complete(request)
            {
                response = application_response;
            }
            empty_application_response = response.candidates.is_empty();
            if empty_application_response {
                if options.default {
                    response = complete_filenames_in_context(
                        filename_context,
                        &self.filename_options(),
                        hooks,
                        matches,
                    );
                } else if options.dirnames {
                    response = complete_directories_in_context(
                        filename_context,
                        &self.filename_options(),
                        hooks,
                        matches,
                        true,
                    );
                }
                builtin_filename_fallback |=
                    options.default || options.dirnames || options.plusdirs;
            }
            merge_completion_options(&mut response.options, options);
        }
        if response.options.plusdirs {
            // `plusdirs` supplements COMPREPLY even when it is nonempty. Keep
            // callback replacements full-word, while matching these built-in
            // directory candidates against the active filename segment.
            response.candidates.extend(
                complete_directories_in_context(
                    filename_context,
                    &self.filename_options(),
                    hooks,
                    matches,
                    empty_application_response,
                )
                .candidates,
            );
            builtin_filename_fallback |= empty_application_response;
        }
        (response, builtin_filename_fallback)
    }

    pub(super) fn completion_edit(
        &self,
        state: &EditorState,
        hooks: &mut impl Hooks,
    ) -> CompletionEdit {
        let word_breaks = self.completion_word_breaks(hooks);
        let quote_chars = hooks.completion_quote_characters();
        let special_prefixes = hooks.completion_special_prefixes();
        let mut is_quoted = |line: &[u8], byte_index: usize| {
            hooks.completion_word_break_is_quoted(line, byte_index)
        };
        completion_edit(
            state,
            &word_breaks,
            quote_chars.as_deref(),
            special_prefixes.as_deref().unwrap_or_default(),
            matches!(self.keymap.current_builtin(), KeyMapName::ViCommand),
            &mut is_quoted,
        )
    }

    pub(super) fn filename_options(&self) -> FilenameOptions {
        FilenameOptions::from_variables(&self.variables)
    }

    pub(crate) fn completion_word_breaks(&self, hooks: &mut impl Hooks) -> Vec<u8> {
        hooks
            .completion_word_breaks()
            .unwrap_or_else(|| b" \t\n".to_vec())
    }

    pub(crate) fn editing_word_breaks(&self, hooks: &mut impl Hooks) -> Option<String> {
        hooks
            .editing_word_breaks()
            .map(|bytes| crate::buffer::bytes_decoded_lossless(&bytes))
    }

    // The boolean identifies the built-in filename provider, not merely a
    // response whose candidates an application marked as filenames.
    pub(crate) fn default_completion(
        &mut self,
        request: &CompletionRequest,
        original_word: &[u8],
        filename_context: &CompletionContext,
        hooks: &mut impl Hooks,
        matches: &mut FilenameMatches,
    ) -> (CompletionResponse, bool) {
        let kind = request.context.completion_type;
        let mut builtin_filenames = false;
        let response = match kind {
            CompletionType::Command | CompletionType::PossibleCommandCompletions => {
                complete_commands_with_hooks_bytes(original_word, hooks)
            }
            CompletionType::Username | CompletionType::PossibleUsernameCompletions => {
                complete_users(original_word, hooks)
            }
            CompletionType::Variable | CompletionType::PossibleVariableCompletions => {
                complete_variables(original_word, hooks)
            }
            CompletionType::Filename | CompletionType::PossibleFilenameCompletions => {
                builtin_filenames = true;
                complete_filenames_in_context(
                    filename_context,
                    &self.filename_options(),
                    hooks,
                    matches,
                )
            }
            CompletionType::Complete
            | CompletionType::MenuComplete
            | CompletionType::MenuCompleteBackward
            | CompletionType::InsertCompletions
            | CompletionType::PossibleCompletions => {
                hooks.default_complete(request).unwrap_or_else(|| {
                    builtin_filenames = true;
                    complete_filenames_in_context(
                        filename_context,
                        &self.filename_options(),
                        hooks,
                        matches,
                    )
                })
            }
            CompletionType::GlobCompleteWord
            | CompletionType::GlobExpandWord
            | CompletionType::GlobListExpansions => {
                glob_complete_bytes(original_word, hooks, &self.variables, matches)
            }
            CompletionType::Hostname | CompletionType::PossibleHostnameCompletions => {
                complete_hosts(original_word, hooks)
            }
            CompletionType::DynamicHistory => CompletionResponse::default(),
            CompletionType::ViComplete => unreachable!("vi-complete is normalized before dispatch"),
        };
        (response, builtin_filenames)
    }
}
