use super::EditorState;
use std::ops::Range;

#[derive(Debug, Clone, Default)]
pub(crate) struct InputState {
    /// The current key has more input behind it or is part of a macro expansion.
    pub(crate) typeahead: bool,
    pub(crate) quoted_insert: bool,
    /// Remaining raw bytes for a negative-count quoted insert.
    pub(crate) quoted_insert_remaining: u32,
    /// The armed quoted insert is consuming the tail of a multibyte key.
    pub(crate) quoted_multibyte_tail: bool,
    /// The current literal insertion is the lead byte of a quoted key.
    pub(crate) quoted_single_byte: bool,
    pub(crate) interrupted: bool,
    pub(crate) pending_key: PendingKey,
    pub(crate) executing_key_sequence: Vec<u8>,
    pub(crate) command_key: Option<crate::command::CommandKeyRequest>,
    /// Operations suspended for completion confirmation or paging.
    pub(crate) completion_continuation: Option<crate::hooks::CompletionContinuation>,
    /// Idle acceptance belongs to the whole listing, not an individual hook frame.
    pub(crate) idle_accept: bool,
    /// Replay of a read-deadline timeout hook: suppress completion listing display.
    ///
    /// Set only around the `ReadDeadline` hook replay in `ActiveRead::finish`
    /// so a hook-queued completion listing cannot start an interactive
    /// confirmation or pager continuation the timed-out read would abandon.
    /// Generation and non-listing insertion still run.
    pub(crate) read_deadline_hook: bool,
    /// Defer automatic byte-count acceptance while hook operations are suspended.
    pub(crate) defer_byte_count_auto_accept: bool,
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
    pub(crate) replace_escape: Option<ReplaceEscape>,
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

impl InputState {
    pub(crate) fn pending_key_sequence(&self) -> &[u8] {
        if !self.pending_key.is_empty() {
            return self.pending_key.key().raw();
        }
        if let Some(command) = &self.named_command {
            return &command.pending_bytes;
        }
        &self.pending_char_bytes
    }
}

#[derive(Debug, Clone)]
pub(crate) enum ReplaceEscape {
    /// An ignored replacement ESC is waiting for the next event or timeout.
    Prefix(Option<u8>),
    /// A redundant ESC run may still introduce a following CSI/SS3 key.
    Run(Option<u8>),
}

/// A slice of input for lookup and its original bytes, if Meta changed it.
#[derive(Clone, Copy)]
pub(crate) struct KeyBytes<'a> {
    lookup: &'a [u8],
    mapped: Option<(&'a [u8], &'a [usize])>,
}

impl<'a> KeyBytes<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self {
            lookup: bytes,
            mapped: None,
        }
    }

    pub(crate) fn as_slice(self) -> &'a [u8] {
        self.lookup
    }

    pub(crate) fn raw(self) -> &'a [u8] {
        self.mapped.map_or(self.lookup, |(raw, _)| raw)
    }

    pub(crate) fn slice(self, range: Range<usize>) -> Self {
        let mapped = self.mapped.map(|(raw, ends)| {
            let base = ends[0];
            let start = ends[range.start] - base;
            let end = ends[range.end] - base;
            (&raw[start..end], &ends[range.start..=range.end])
        });
        Self {
            lookup: &self.lookup[range],
            mapped,
        }
    }

    pub(crate) fn suffix(self, start: usize) -> Self {
        self.slice(start..self.lookup.len())
    }
}

/// A key sequence under lookup. Only translated input needs extra storage.
#[derive(Debug, Clone, Default)]
pub(crate) struct PendingKey {
    bytes: Vec<u8>,
    raw: Vec<u8>,
    // For each boundary in `bytes`, the corresponding boundary in `raw`.
    // A converted high-bit byte belongs to its synthetic ESC, not its tail:
    // a fallback binding consuming just the ESC already consumed that byte.
    raw_ends: Vec<usize>,
}

impl PendingKey {
    pub(crate) fn as_slice(&self) -> &[u8] {
        &self.bytes
    }

    pub(crate) fn key(&self) -> KeyBytes<'_> {
        KeyBytes {
            lookup: self.as_slice(),
            mapped: (!self.raw_ends.is_empty()).then_some((&self.raw, &self.raw_ends)),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.bytes.clear();
        self.raw.clear();
        self.raw_ends.clear();
    }

    pub(crate) fn push_mapped(&mut self, byte: u8, raw: &[u8]) {
        if self.raw_ends.is_empty() && raw != [byte] {
            self.raw.extend_from_slice(&self.bytes);
            self.raw_ends.extend(0..=self.bytes.len());
        }
        self.bytes.push(byte);
        if !self.raw_ends.is_empty() {
            self.raw.extend_from_slice(raw);
            self.raw_ends.push(self.raw.len());
        }
    }

    pub(crate) fn extend(&mut self, key: KeyBytes<'_>) {
        if self.raw_ends.is_empty() && key.mapped.is_none() {
            self.bytes.extend_from_slice(key.lookup);
        } else {
            for (i, &byte) in key.lookup.iter().enumerate() {
                self.push_mapped(byte, key.slice(i..i + 1).raw());
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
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
