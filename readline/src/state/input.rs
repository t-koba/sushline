use super::EditorState;
use std::borrow::Cow;

#[derive(Debug, Default)]
pub(crate) struct InputState {
    pub(crate) quoted_insert: bool,
    /// Remaining raw bytes for a negative-count quoted insert.
    pub(crate) quoted_insert_remaining: u32,
    /// The armed quoted insert is consuming the tail of a multibyte key.
    pub(crate) quoted_multibyte_tail: bool,
    /// The current literal insertion is the lead byte of a quoted key.
    pub(crate) quoted_single_byte: bool,
    pub(crate) interrupted: bool,
    pub(crate) pending_key: PendingKey,
    pub(crate) command_key: Option<crate::command::CommandKeyRequest>,
    /// Application-command operations suspended while a completion list is paged.
    pub(crate) command_completion: Option<Vec<crate::command::CommandFrame>>,
    /// Bytes already buffered for key lookup but left over when a line ends.
    pub(crate) key_dispatch_remainder: Vec<u8>,
    /// The bytes of a character a pending command has not taken yet.
    ///
    /// A command that takes a character waits for the whole character, so
    /// the bytes of an incomplete one are held here until the rest of it
    /// arrives.
    pub(crate) pending_char_bytes: Vec<u8>,
    pub(crate) skipping_csi: bool,
    pub(crate) csi_sequence_started: bool,
    /// The one-byte `[`/`O` introducer that started a skip, if any.
    pub(crate) csi_bare_introducer: Option<u8>,
    /// A fresh ESC inside that skip is waiting for its matching introducer.
    pub(crate) csi_introducer_pending: bool,
    pub(crate) arrow_key_prefix: bool,
    pub(crate) pending_replace: bool,
    /// An ignored vi replacement ESC is waiting for the next input event.
    pub(crate) pending_replace_esc: bool,
    /// Consecutive bare ESCs after an ignored replacement are being skipped.
    pub(crate) pending_replace_esc_run: bool,
    pub(crate) named_command: Option<PendingNamedCommand>,
    pub(crate) prefix_meta: bool,
    /// Whether the last dispatched key ran a command.
    ///
    /// GNU Readline defers the redisplay of typed text until the input
    /// batch ends, and redraws after every other key. The editor redraws
    /// the same way, so a pasted line is drawn once.
    pub(crate) applied_command: bool,
    /// Whether the last dispatched key changed the display.
    ///
    /// A key that changes the display without running a command, like
    /// the query of an incremental search, redraws as well: GNU Readline
    /// redraws the search display for every query key.
    pub(crate) changed_display: bool,
    // Byte length of the synthetic Meta sequence retained in the pending key.
    pub(crate) prefix_meta_command_len: usize,
}

/// A key sequence under lookup. Keep track of synthetic Meta pairs so a
/// fallback binding's key request can consume the original input instead.
#[derive(Debug, Default)]
pub(crate) struct PendingKey {
    bytes: Vec<u8>,
    meta_offsets: Vec<usize>,
}

impl PendingKey {
    pub(crate) fn as_slice(&self) -> &[u8] {
        &self.bytes
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.bytes.clear();
        self.meta_offsets.clear();
    }

    pub(crate) fn push(&mut self, byte: u8) {
        self.bytes.push(byte);
    }

    pub(crate) fn extend(&mut self, bytes: &[u8], before_meta: Option<&[u8]>) {
        if let Some(original) = before_meta {
            let mut offset = self.bytes.len();
            for byte in original {
                if byte & 0x80 != 0 {
                    self.meta_offsets.push(offset);
                    offset += 1;
                }
                offset += 1;
            }
        }
        self.bytes.extend_from_slice(bytes);
    }

    pub(crate) fn raw_suffix(&self, used: usize) -> Cow<'_, [u8]> {
        let mut pairs = self
            .meta_offsets
            .iter()
            .copied()
            .filter(|offset| offset + 2 > used);
        let Some(first) = pairs.next() else {
            return Cow::Borrowed(&self.bytes[used..]);
        };
        let mut raw = Vec::new();
        let mut start = used;
        for offset in std::iter::once(first).chain(pairs) {
            if offset >= start {
                raw.extend_from_slice(&self.bytes[start..offset]);
                raw.push(self.bytes[offset + 1] | 0x80);
            }
            start = offset + 2;
        }
        raw.extend_from_slice(&self.bytes[start..]);
        Cow::Owned(raw)
    }
}

#[derive(Debug, Default)]
pub(crate) struct PendingNamedCommand {
    pub(crate) query: String,
    pub(crate) invoking_key: Option<u8>,
    /// Whether Backspace/DEL erased the visible `!` prefix at an empty query.
    pub(crate) marker_hidden: bool,
    /// Bytes of a UTF-8 character that arrived in fragments.
    pub(crate) pending_bytes: Vec<u8>,
    /// Ctrl-V in the query quotes the next input byte.
    pub(crate) quoted_pending: bool,
}

impl EditorState {
    /// Consumes skip-csi-sequence bytes, returning how many were taken.
    ///
    /// A byte after a fresh ESC that does not match the bare introducer is
    /// left for normal dispatch instead of being swallowed by the skip.
    pub(crate) fn consume_csi_bytes(&mut self, bytes: &[u8]) -> usize {
        for (index, byte) in bytes.iter().enumerate() {
            if self.input.csi_introducer_pending {
                self.input.csi_introducer_pending = false;
                if Some(*byte) == self.input.csi_bare_introducer {
                    self.input.csi_sequence_started = true;
                    continue;
                }
                self.input.skipping_csi = false;
                self.input.csi_sequence_started = false;
                self.input.csi_bare_introducer = None;
                return index;
            }
            if !self.input.csi_sequence_started {
                if *byte == 0x1b {
                    continue;
                }
                if matches!(*byte, b'[' | b'O') {
                    self.input.csi_sequence_started = true;
                    continue;
                }
                self.input.skipping_csi = false;
                break;
            }
            if *byte == 0x1b {
                if self.input.csi_bare_introducer.is_some() {
                    self.input.csi_introducer_pending = true;
                } else {
                    // An explicit binding has already consumed its
                    // introducer; a fresh ESC ends the skip and the next
                    // byte is ordinary input.
                    self.input.skipping_csi = false;
                    self.input.csi_sequence_started = false;
                    return index + 1;
                }
                continue;
            }
            if *byte < 0x20 || *byte == 0x7f {
                // GNU ends an explicit skip at a control byte or DEL and
                // consumes it; later bytes are ordinary input.
                self.input.skipping_csi = false;
                self.input.csi_sequence_started = false;
                self.input.csi_bare_introducer = None;
                return index + 1;
            }
            if (0x40..=0x7e).contains(byte) {
                self.input.skipping_csi = false;
                self.input.csi_sequence_started = false;
                self.input.csi_bare_introducer = None;
                break;
            }
        }
        bytes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prompt::Prompt;

    fn bare_bracket_skip() -> EditorState {
        let mut state = EditorState::new(Prompt::new(""), None);
        state.input.skipping_csi = true;
        state.input.csi_sequence_started = true;
        state.input.csi_bare_introducer = Some(b'[');
        state
    }

    #[test]
    fn nested_introducer_pending_survives_a_split_read() {
        let mut state = bare_bracket_skip();
        assert_eq!(state.consume_csi_bytes(b"\x1b"), 1);
        assert!(state.input.csi_introducer_pending);
        assert_eq!(state.consume_csi_bytes(b"[A"), 2);
        assert!(!state.input.skipping_csi);
        assert!(!state.input.csi_introducer_pending);
    }

    #[test]
    fn a_mismatched_introducer_is_left_for_dispatch() {
        let mut state = bare_bracket_skip();
        assert_eq!(state.consume_csi_bytes(b"\x1bO"), 1);
        assert!(!state.input.skipping_csi);
        assert!(!state.input.csi_sequence_started);
        assert_eq!(state.input.csi_bare_introducer, None);
    }
}
