use crate::completion::filename::filename_candidate_prefix_len;
use crate::completion::insert::{
    CandidateSelection, CompletionReplacement, extend_with_trailing_char, has_ansi_c_closer,
    is_custom_ansi_c_quote, leave_quoted_filename_suffix_open, preserve_quoted_filename_closer,
    should_append_completion_char,
};
use crate::completion::quoting::{
    CompletionEdit, completion_suffix, completion_suffix_overlap_len,
};
use crate::completion::{CompletionAction, CompletionResponse, CompletionType};
use crate::editor::{Editor, ReadlineError};
use crate::hooks::{HookEditor, Hooks};
use crate::state::{EditorState, MenuCompletionState, repeat_count};
use crate::terminal::TerminalIo;
use crate::variables::BoolVariable;
use history::HistoryBackend;
use std::sync::Arc;

struct MenuCompleteContext {
    edit: CompletionEdit,
    end: usize,
    previous_match_index: Option<usize>,
    quote_hook_ansi_c_closer_available: bool,
}

fn menu_completion_type(backward: bool) -> CompletionType {
    if backward {
        CompletionType::MenuCompleteBackward
    } else {
        CompletionType::MenuComplete
    }
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(super) fn menu_complete(
        &mut self,
        state: &mut EditorState,
        response: CompletionResponse,
        backward: bool,
        old_menu_complete: bool,
        edit: CompletionEdit,
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        if response.candidates.is_empty() {
            self.ding()?;
            return Ok(());
        }
        if response.options.action == Some(CompletionAction::DisplayOnly) {
            self.display_completions_for_word(state, response.into(), &edit.word_bytes, hooks)?;
            return Ok(());
        }
        if response.candidates.len() == 1 {
            let completion_type = menu_completion_type(backward);
            self.insert_completion_response(state, response, &edit, completion_type, hooks)?;
            return Ok(());
        }

        let context = MenuCompleteContext {
            end: edit.end,
            previous_match_index: None,
            quote_hook_ansi_c_closer_available: edit.ansi_c_quote
                && has_ansi_c_closer(edit.line.get(edit.start..).unwrap_or_default()),
            edit,
        };
        self.menu_complete_with_context(
            state,
            response.into(),
            backward,
            old_menu_complete,
            hooks,
            context,
        )
    }

    pub(super) fn menu_complete_from_previous(
        &mut self,
        state: &mut EditorState,
        previous: MenuCompletionState,
        backward: bool,
        old_menu_complete: bool,
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        let context = MenuCompleteContext {
            end: previous.end,
            previous_match_index: Some(previous.index),
            quote_hook_ansi_c_closer_available: previous.quote_hook_ansi_c_closer_available,
            edit: previous.edit,
        };
        let response = previous.response;
        self.menu_complete_with_context(
            state,
            response,
            backward,
            old_menu_complete,
            hooks,
            context,
        )
    }

    fn menu_complete_with_context(
        &mut self,
        state: &mut EditorState,
        response: Arc<CompletionResponse>,
        backward: bool,
        old_menu_complete: bool,
        hooks: &mut impl Hooks,
        context: MenuCompleteContext,
    ) -> Result<(), ReadlineError> {
        let (next_index, ring_on_prefix) = self.menu_complete_cycle(
            state,
            response.candidates.len(),
            backward,
            context.previous_match_index,
        );
        let completion_type = menu_completion_type(backward);
        let skip_completed_text = self.variable_is_on("skip-completed-text");
        let suffix = completion_suffix(
            state
                .buffer
                .as_bytes()
                .get(context.end..)
                .unwrap_or_default(),
        );
        let suffix_range = context.end..context.end + suffix.len();
        let quoted_filename_completion = context.edit.quote.is_some()
            && response.options.filenames
            && response.options.quote_filename();
        let completion_suffix_overlap = if skip_completed_text
            && quoted_filename_completion
            && next_index > 0
            && context.previous_match_index.is_none()
        {
            let candidate = response.candidates[next_index - 1].replacement_bytes();
            let candidate_prefix_len = filename_candidate_prefix_len(
                candidate,
                &context.edit.word_bytes,
                &self.filename_options(),
            );
            // Do not skip right-side bytes when only a case-insensitive prefix match exists.
            let candidate_suffix = match candidate_prefix_len {
                Some(prefix_len)
                    if candidate.get(..prefix_len) == Some(context.edit.word_bytes.as_slice()) =>
                {
                    candidate.get(prefix_len..).unwrap_or_default()
                }
                Some(_) => &[],
                None => candidate,
            };
            completion_suffix_overlap_len(candidate_suffix, suffix)
        } else {
            0
        };
        let next_byte = suffix.get(completion_suffix_overlap).copied();
        let filename_options = self.filename_options();
        let expand_tilde = self.variables.is_on("expand-tilde");
        let (replacement_tuple, menu_edited) =
            self.completion_hook(state, hooks, |hooks, editor| {
                Self::menu_complete_replacement(
                    &response,
                    &context,
                    next_index,
                    hooks,
                    editor,
                    &filename_options,
                    expand_tilde,
                    completion_type,
                    next_byte,
                )
            })?;
        if menu_edited {
            return Ok(());
        }
        let (mut replacement_bytes, is_directory, quote_hook_used) = replacement_tuple;
        if context.quote_hook_ansi_c_closer_available
            && quote_hook_used
            && context.edit.ansi_c_quote
            && replacement_bytes.starts_with(b"$'")
            && !has_ansi_c_closer(&replacement_bytes)
        {
            replacement_bytes.push(b'\'');
        }
        if old_menu_complete && ring_on_prefix {
            replacement_bytes.clear();
            replacement_bytes.extend_from_slice(context.edit.original_word());
        }
        if self.menu_complete_display(
            state,
            &response,
            &context.edit,
            context.previous_match_index,
            next_index,
            hooks,
        )? {
            return Ok(());
        }
        // Hook edits abort the cycle above. Reborrow the current menu tail,
        // which may already be shorter than the initial draft's suffix.
        let suffix = state
            .buffer
            .as_bytes()
            .get(suffix_range)
            .unwrap_or_default();
        let suffix_overlap = if next_index > 0 {
            completion_suffix_overlap
                + preserve_quoted_filename_closer(
                    &response,
                    &context.edit,
                    is_directory,
                    suffix.get(completion_suffix_overlap..).unwrap_or_default(),
                    &mut replacement_bytes,
                    quote_hook_used,
                )
        } else {
            0
        };
        if next_index > 0
            && !is_directory
            && !is_custom_ansi_c_quote(&context.edit, &replacement_bytes, quote_hook_used)
        {
            leave_quoted_filename_suffix_open(
                &response,
                &context.edit,
                completion_type,
                suffix,
                suffix_overlap,
                response.candidates[next_index - 1].replacement_bytes(),
                &mut replacement_bytes,
            );
        }
        let replacement_end = context.end + suffix_overlap;
        let append_completion_char = next_index > 0
            && should_append_completion_char(
                &response,
                &context.edit,
                response.candidates[next_index - 1].replacement_bytes(),
            );
        if next_index > 0
            && !is_directory
            && append_completion_char
            && (!quoted_filename_completion
                || suffix_overlap == suffix.len()
                || response.options.append_character.is_some())
            && !state
                .buffer
                .as_bytes()
                .get(replacement_end)
                .is_some_and(u8::is_ascii_whitespace)
        {
            extend_with_trailing_char(&mut replacement_bytes, &response.options);
        }
        state
            .buffer
            .replace_range_bytes(context.edit.start, replacement_end, &replacement_bytes);
        state.completion.menu_completion = Some(MenuCompletionState {
            index: next_index,
            end: context.edit.start + replacement_bytes.len(),
            quote_hook_ansi_c_closer_available: context.quote_hook_ansi_c_closer_available,
            edit: context.edit,
            response,
        });
        // Active cycles already ring when menu_complete_display wraps to the prefix.
        if ring_on_prefix && context.previous_match_index.is_none() {
            self.ding()?;
        }
        Ok(())
    }

    fn menu_complete_cycle(
        &self,
        state: &mut EditorState,
        candidate_count: usize,
        backward: bool,
        previous_match_index: Option<usize>,
    ) -> (usize, bool) {
        let arg = state.take_numeric_arg();
        let signed_arg = arg.unwrap_or(1);
        let backward = if signed_arg < 0 { !backward } else { backward };
        let steps = repeat_count(arg) as usize;
        let match_count = candidate_count + 1;
        if previous_match_index.is_none() && self.flag(BoolVariable::MenuCompleteDisplayPrefix) {
            return (0, false);
        }
        let current = previous_match_index.unwrap_or(0);
        let next_index = match (backward, current) {
            (true, current) => {
                let offset = steps % match_count;
                (current + match_count - offset) % match_count
            }
            (false, current) => (current + steps) % match_count,
        };
        let ring_on_prefix = arg.is_some()
            && signed_arg >= 0
            && next_index == 0
            && steps.is_multiple_of(match_count);
        (next_index, ring_on_prefix)
    }

    #[allow(clippy::too_many_arguments)]
    fn menu_complete_replacement(
        response: &CompletionResponse,
        context: &MenuCompleteContext,
        next_index: usize,
        hooks: &mut impl Hooks,
        editor: &mut HookEditor,
        filename_options: &crate::completion::filename::FilenameOptions,
        expand_tilde: bool,
        completion_type: CompletionType,
        next_byte: Option<u8>,
    ) -> (Vec<u8>, bool, bool) {
        if next_index == 0 {
            // No prefix to insert means preserving the original raw word, not erasing it.
            let replacement = Self::requote_common_prefix(
                response,
                &context.edit,
                completion_type,
                hooks,
                editor,
                expand_tilde,
            )
            .unwrap_or_else(|| context.edit.original_word().to_vec());
            return (replacement, false, false);
        }
        let CompletionReplacement {
            bytes: replacement,
            is_directory,
            quote_hook_used,
        } = Self::completion_replacement_with_directory(
            response,
            &context.edit,
            CandidateSelection {
                index: next_index - 1,
            },
            completion_type,
            hooks,
            editor,
            filename_options,
            expand_tilde,
            next_byte,
        );
        (replacement, is_directory, quote_hook_used)
    }

    fn menu_complete_display(
        &mut self,
        state: &mut EditorState,
        response: &Arc<CompletionResponse>,
        edit: &CompletionEdit,
        previous_match_index: Option<usize>,
        next_index: usize,
        hooks: &mut impl Hooks,
    ) -> Result<bool, ReadlineError> {
        if previous_match_index.is_none() {
            if self.flag(BoolVariable::ShowAllIfAmbiguous)
                && self.display_completions_for_word(
                    state,
                    Arc::clone(response),
                    &edit.word_bytes,
                    hooks,
                )?
            {
                return Ok(true);
            }
            if self.flag(BoolVariable::MenuCompleteDisplayPrefix) && next_index == 0 {
                self.ding()?;
            }
        } else if next_index == 0 {
            self.ding()?;
        }
        Ok(false)
    }
}
