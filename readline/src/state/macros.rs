use std::sync::Arc;

use crate::keymap::{EditCommand, KeyBinding};

use super::EditorState;

/// Maximum number of simultaneously active macro expansions.
///
/// GNU Readline defines `MAX_MACRO_LEVEL` as 16 and rejects the push once
/// `macro_level > MAX_MACRO_LEVEL`, so 17 nested macro inputs can be active
/// while the 18th entry fails.
pub(crate) const MAX_MACRO_DEPTH: usize = 17;

/// Raw keys for display and replay, with batch boundaries that distinguish
/// standalone search exits from Meta prefixes.
#[derive(Debug, Clone, Default)]
pub(crate) struct MacroInput {
    pub(crate) bytes: Vec<u8>,
    pub(crate) ends: Vec<usize>,
}

/// A suspended expansion shares its definition, even for counted calls.
#[derive(Debug)]
pub(crate) struct MacroReplay {
    input: Arc<MacroInput>,
    offset: usize,
    boundary: usize,
    remaining: u32,
}

impl MacroReplay {
    pub(crate) fn new(input: Arc<MacroInput>, count: u32) -> Self {
        Self {
            input,
            offset: 0,
            boundary: 0,
            remaining: count,
        }
    }

    pub(crate) fn from_bytes(bytes: Vec<u8>) -> Self {
        Self::new(
            Arc::new(MacroInput {
                bytes,
                ends: Vec::new(),
            }),
            1,
        )
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.remaining == 0 || self.input.bytes.is_empty()
    }

    pub(crate) fn next_byte(&mut self) -> Option<(u8, bool)> {
        if self.is_empty() {
            return None;
        }
        let byte = self.input.bytes[self.offset];
        self.offset += 1;
        let boundary = self.input.ends.get(self.boundary) == Some(&self.offset);
        if boundary {
            self.boundary += 1;
        }
        if self.offset == self.input.bytes.len() {
            self.remaining -= 1;
            self.offset = 0;
            self.boundary = 0;
        }
        Some((byte, !boundary && self.offset != 0))
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct MacroState {
    pub(crate) keyboard_macro: Option<MacroInput>,
    pub(crate) last_keyboard_macro: Option<Arc<MacroInput>>,
    pub(crate) replaying_macro: bool,
    pub(crate) last_recorded_self_insert: bool,
    pub(crate) macro_depth: usize,
    /// Start of a still-pending numeric prefix recorded in the active macro.
    pub(crate) numeric_arg_recording_start: Option<usize>,
}

impl EditorState {
    /// Discard an active keyboard-macro definition without promoting it.
    ///
    /// GNU `rl_start_kbd_macro` calls `_rl_abort_internal()` when invoked
    /// while already defining (`RL_STATE_MACRODEF`); the partial definition
    /// is dropped and the completed definition, if any, is left intact.
    pub(crate) fn abort_keyboard_macro_definition(&mut self) {
        self.macro_state.keyboard_macro = None;
        self.macro_state.last_recorded_self_insert = false;
        self.macro_state.numeric_arg_recording_start = None;
    }

    /// Start a fresh keyboard-macro definition.
    ///
    /// The caller handles the active-recording case via
    /// [`Self::abort_keyboard_macro_definition`]; this helper only resets to
    /// a fresh (or appended) definition when not already recording.
    pub(crate) fn start_keyboard_macro(
        &mut self,
        append_previous: bool,
    ) -> Option<Arc<MacroInput>> {
        let previous_macro = append_previous
            .then(|| self.macro_state.last_keyboard_macro.clone())
            .flatten();
        self.macro_state.keyboard_macro =
            Some(previous_macro.as_deref().cloned().unwrap_or_default());
        self.macro_state.last_recorded_self_insert = false;
        self.macro_state.numeric_arg_recording_start = None;
        previous_macro
    }

    pub(crate) fn end_keyboard_macro(&mut self) {
        if let Some(start) = self.macro_state.numeric_arg_recording_start.take()
            && let Some(macro_bytes) = self.macro_state.keyboard_macro.as_mut()
        {
            // The numeric prefix belongs to end-kbd-macro's argument, not
            // to the definition being recorded.
            macro_bytes.bytes.truncate(start);
            macro_bytes.ends.retain(|&end| end <= start);
        }
        if let Some(macro_bytes) = self.macro_state.keyboard_macro.take() {
            self.macro_state.last_keyboard_macro = Some(Arc::new(macro_bytes));
        }
        self.macro_state.last_recorded_self_insert = false;
    }

    pub(crate) fn record_macro_binding(&mut self, key: &[u8], binding: &KeyBinding) {
        if self.macro_state.keyboard_macro.is_none()
            || self.macro_state.replaying_macro
            || self.vi.replaying_vi_change
        {
            return;
        }
        if matches!(
            binding,
            KeyBinding::Command(
                EditCommand::StartKbdMacro
                    | EditCommand::EndKbdMacro
                    | EditCommand::CallLastKbdMacro
            )
        ) {
            return;
        }

        if matches!(
            binding,
            KeyBinding::Command(EditCommand::DigitArgument | EditCommand::UniversalArgument)
        ) && self.numeric_arg.is_none()
            && self.macro_state.numeric_arg_recording_start.is_none()
        {
            self.macro_state.numeric_arg_recording_start = self
                .macro_state
                .keyboard_macro
                .as_ref()
                .map(|m| m.bytes.len());
        }

        // Only group ASCII typeahead. Grouping arbitrary bytes could
        // leave a lone UTF-8 lead byte in the recording. Macro
        // expansions record every insert in execution order.
        let is_self_insert =
            matches!(binding, KeyBinding::Command(EditCommand::SelfInsert)) && key.is_ascii();
        if is_self_insert
            && self.macro_state.last_recorded_self_insert
            && self.macro_state.macro_depth == 0
        {
            return;
        }
        if let Some(macro_bytes) = self.macro_state.keyboard_macro.as_mut() {
            macro_bytes.bytes.extend_from_slice(key);
        }
        self.macro_state.last_recorded_self_insert = is_self_insert;
    }

    /// Search and replacement targets bypass keymap dispatch, except ESC
    /// which re-enters it as a prefix and is recorded with its binding.
    pub(crate) fn record_character_argument(&mut self, key: &[u8]) {
        if key != [0x1b] {
            self.record_macro_raw_keys(key);
        }
    }

    pub(crate) fn record_macro_raw_keys(&mut self, bytes: &[u8]) {
        if !self.macro_state.replaying_macro
            && !self.vi.replaying_vi_change
            && let Some(macro_bytes) = self.macro_state.keyboard_macro.as_mut()
        {
            macro_bytes.bytes.extend_from_slice(bytes);
            self.macro_state.last_recorded_self_insert = false;
        }
    }
}
