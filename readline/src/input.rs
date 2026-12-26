use crate::buffer::{LineBuffer, decode_unit_at};
use crate::editor::{Editor, EditorOutcome, ReadlineError, ReadlineResult};
use crate::hooks::Hooks;
use crate::keymap::{EditCommand, KeyBinding, KeyMapName};
use crate::state::*;
use crate::terminal::{SigintPolicy, TerminalIo};
use crate::variables::BoolVariable;
use history::HistoryBackend;

mod named_command;
mod search;

const BRACKETED_PASTE_START_SEQUENCE: &[u8] = b"\x1b[200~";
const BRACKETED_PASTE_END_SEQUENCE: &[u8] = b"\x1b[201~";

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(crate) fn handle_terminal_signal(
        &mut self,
        state: &mut EditorState,
        signal: i32,
    ) -> Result<Option<ReadlineResult>, ReadlineError> {
        if crate::terminal::is_sigint_signal(signal) {
            self.terminal.restore_mode()?;
            #[cfg(unix)]
            self.terminal.reraise_caught_sigint()?;
            self.handle_input_interrupt(state)?;
            if state.input.interrupted {
                return Ok(Some(ReadlineResult::Interrupted));
            }
            // Keep the current editor state and queued terminal bytes while
            // restoring the editor's terminal modes for the continuing read.
            self.reset_after_signal()?;
            return Ok(None);
        }
        self.terminal.restore_mode()?;
        #[cfg(unix)]
        unsafe {
            libc::raise(signal);
        }
        #[cfg(not(unix))]
        let _ = state;
        #[cfg(not(unix))]
        let _ = signal;
        self.terminal.enter_raw_mode()?;
        Ok(None)
    }

    pub(crate) fn handle_input_interrupt(
        &mut self,
        state: &mut EditorState,
    ) -> Result<(), ReadlineError> {
        self.echo_signal_interrupt(state)?;
        // An active search or numeric argument owns the next key. Abort that
        // transient state so a continuing read treats the following byte as
        // ordinary editing input, as SIGINT does in GNU Readline.
        state.cancel_pending_command();
        state.input.interrupted = self.sigint_policy == SigintPolicy::Interrupted;
        Ok(())
    }

    pub(super) fn handle_bytes(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        self.handle_key_bytes(state, KeyBytes::new(bytes), hooks)
    }

    fn handle_key_bytes(
        &mut self,
        state: &mut EditorState,
        mut input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        // Command-key requests and completion displays consume input before
        // keymap dispatch. Resume suspended commands or hooks
        // in this same loop when confirmation and paging finish.
        loop {
            if state.input.command_key.is_some() {
                let Some((&byte, rest)) = input.as_slice().split_first() else {
                    return Ok(EditorOutcome::Continue);
                };
                let outcome = self.resume_application_command(state, Some(byte), hooks)?;
                if !matches!(outcome, EditorOutcome::Continue) {
                    state.input.key_dispatch_remainder.extend_from_slice(rest);
                    return Ok(outcome);
                }
                input = input.suffix(1);
                continue;
            }
            if state.completion.display.is_some() {
                let Some((&byte, rest)) = input.as_slice().split_first() else {
                    return Ok(EditorOutcome::Continue);
                };
                self.handle_completion_byte(state, byte, hooks)?;
                if state.completion.display.is_none()
                    && !state.input.interrupted
                    && let Some(outcome) = self.resume_after_completion(state, hooks)?
                    && !matches!(outcome, EditorOutcome::Continue)
                {
                    state.input.key_dispatch_remainder.extend_from_slice(rest);
                    return Ok(outcome);
                }
                if state.input.interrupted {
                    return Ok(EditorOutcome::Continue);
                }
                input = input.suffix(1);
                continue;
            }
            if let Some(outcome) = self.resume_after_completion(state, hooks)?
                && !matches!(outcome, EditorOutcome::Continue)
            {
                state
                    .input
                    .key_dispatch_remainder
                    .extend_from_slice(input.as_slice());
                return Ok(outcome);
            }
            if state.input.command_key.is_none()
                && state.completion.display.is_none()
                && state.input.completion_continuation.is_none()
            {
                break;
            }
        }
        if !self.variables.is_on("sushline-vi-registers") {
            state.vi.pending_vi_register = false;
            state.vi.active_vi_register = None;
        }
        // An ESC while a vi mark or register waits for its name starts a key
        // sequence, not that name, whether its tail is in this KeyBytes,
        // another terminal event, or a keyboard-macro expansion. Consume the
        // ESC through ordinary pending-key handling; that path applies the
        // configured key-sequence timeout if the sequence stays incomplete.
        if input.as_slice().first() == Some(&0x1b)
            && (state.vi.pending_vi_mark.is_some() || state.vi.pending_vi_register)
        {
            state.vi.pending_vi_mark.take();
            state.vi.pending_mark_operator.take();
            state.vi.pending_vi_register = false;
        }
        if state.input.prefix_meta {
            return self.handle_meta_prefix(state, input, hooks);
        }
        if state.input.skipping_csi {
            return self.handle_csi_skip(state, input, hooks);
        }
        if state.input.quoted_insert {
            return self.handle_quoted_insert(state, input, hooks);
        }
        // Once the named-command prompt is open, every byte belongs to the
        // query until a query control ends it. Translating high bytes to Meta
        // here would let byte-oriented mode dispatch them as editing commands
        // instead of showing the raw query text GNU shows.
        if state.input.named_command.is_some() {
            return self.handle_named_command(state, input, hooks);
        }
        // A paste is literal input, including any suffix already mapped for
        // key lookup in the same batch as the opening marker.
        if state.paste.bracketed_paste {
            let rest = self.consume_bracketed_paste(state, input.raw());
            return if rest.is_empty() {
                Ok(EditorOutcome::Continue)
            } else {
                self.handle_bytes(state, rest, hooks)
            };
        }
        let translated = self.translate_meta_input(input);
        let input = translated.as_ref().map_or(input, PendingKey::key);
        let bytes = input.as_slice();
        if let Some(outcome) = self.handle_pending_vi_mark(state, input, hooks)? {
            return Ok(outcome);
        }
        if self.variables.is_on("sushline-vi-registers")
            && let Some(outcome) = self.handle_pending_vi_register(state, input, hooks)?
        {
            return Ok(outcome);
        }
        if let Some(outcome) = self.handle_pending_char_search(state, input, hooks)? {
            return Ok(outcome);
        }
        if state.input.pending_replace {
            return self.handle_replace_input(state, input, hooks);
        }
        if let Some(escape) = state.input.replace_escape.take() {
            if bytes.first() == Some(&0x1b) {
                // A second ESC starts a redundant bare ESC run; the ignored
                // replacement ESC must not become part of that sequence.
                state.input.pending_key.clear();
                return self.handle_replace_esc_run(state, input, hooks);
            }
            match escape {
                ReplaceEscape::Prefix(raw) if state.input.pending_key.is_empty() => {
                    state.input.pending_key.push_mapped(0x1b, raw.as_slice());
                }
                ReplaceEscape::Run(raw) if matches!(bytes.first(), Some(b'[' | b'O')) => {
                    state.input.pending_key.push_mapped(0x1b, raw.as_slice());
                }
                _ => {}
            }
        }
        if let Some(outcome) = self.handle_numeric_argument_continuation(state, input, hooks)? {
            return Ok(outcome);
        }
        // Fragmentation-invariant: batched bytes take the same path as split
        // reads (longest-match split with complete-char SelfInsert and
        // incomplete-lead buffering in handle_key_dispatch), so mixed
        // control/multibyte chunks cannot swallow bindings and
        // macro/overwrite/undo stay consistent.
        self.handle_key_dispatch(state, input, hooks)
    }

    /// Dispatch the bytes of one terminal event.
    ///
    /// GNU Readline reads the available input as one batch, processes it
    /// character by character, and redisplays once. The editor dispatches
    /// keys one byte at a time but consumes literal paste as a block. It
    /// reports the bytes that follow an accepted line, so the next read
    /// continues with them the way GNU continues with its input stream.
    ///
    /// The result carries the outcome of the dispatch, the bytes that
    /// follow an accepted line, and whether the batch was drawn.
    pub(super) fn dispatch_input_bytes<'a>(
        &mut self,
        state: &mut EditorState,
        bytes: &'a [u8],
        hooks: &mut impl Hooks,
    ) -> Result<(EditorOutcome, &'a [u8], bool), ReadlineError> {
        // Only self-inserts already waiting in this batch are typeahead.
        state.macro_state.last_recorded_self_insert = false;
        let mut rest = bytes;
        let mut drawn = false;
        while !rest.is_empty() {
            if state.auto_accept_ready() {
                return Ok((EditorOutcome::Accepted, rest, drawn));
            }
            let batch = rest;
            let (byte, tail) = batch.split_at(1);
            rest = tail;
            if state.input.command_key.is_some() {
                let outcome = self.handle_bytes(state, byte, hooks)?;
                if !matches!(outcome, EditorOutcome::Continue) {
                    return Ok((outcome, rest, drawn));
                }
                self.render(state)?;
                drawn = true;
                continue;
            }
            if state.completion.display.is_some() {
                let outcome = self.handle_bytes(state, byte, hooks)?;
                if !matches!(outcome, EditorOutcome::Continue) {
                    return Ok((outcome, rest, drawn));
                }
                if state.input.interrupted {
                    return Ok((EditorOutcome::Continue, rest, drawn));
                }
                if state.completion.display.is_none() {
                    self.render(state)?;
                    drawn = true;
                }
                continue;
            }
            if state.paste.bracketed_paste {
                // Literal bytes cannot change the line or trigger acceptance
                // until the terminator. Dispatch its suffix as ordinary keys.
                state.input.applied_command = false;
                state.input.changed_display = false;
                rest = self.consume_bracketed_paste(state, batch);
                if !state.paste.bracketed_paste {
                    self.render(state)?;
                    drawn = true;
                }
                continue;
            }
            // Only an unquoted input byte is an interrupt. A terminal
            // signal takes its own path regardless of the active prompt.
            if byte[0] == 0x03
                && !state.input.quoted_insert
                && !state.search.quoted_pending
                && !state
                    .input
                    .named_command
                    .as_ref()
                    .is_some_and(|query| query.quoted_pending)
            {
                self.handle_input_interrupt(state)?;
                if state.input.interrupted {
                    return Ok((EditorOutcome::Continue, rest, drawn));
                }
                self.render(state)?;
                drawn = true;
                continue;
            }
            // A key that is not text interrupts the pending text, so the
            // text is drawn before the key writes anything, like GNU
            // Readline, which draws the line before it rings the bell.
            if state.display.pending_text
                && byte[0].is_ascii_control()
                && !state.input.quoted_insert
            {
                self.render(state)?;
                drawn = true;
            }
            state.input.applied_command = false;
            state.input.changed_display = false;
            state.input.typeahead = !rest.is_empty();
            let outcome = self.dispatch_stream_byte(state, byte, state.input.typeahead, hooks);
            state.input.typeahead = false;
            let outcome = outcome?;
            if state.input.interrupted {
                return Ok((outcome, rest, drawn));
            }
            // GNU Readline defers the redisplay of typed text until the
            // input batch ends and redraws after every other key, so a
            // pasted line is drawn once and a command is drawn at once. A
            // key that changes the display without running a command, like
            // a search query, redraws as well.
            let applied_command = state.input.applied_command;
            let changed_display = state.input.changed_display;
            let ends_the_read = !matches!(outcome, EditorOutcome::Continue);
            if (applied_command || changed_display) && !ends_the_read {
                self.render(state)?;
                drawn = true;
            }
            if !matches!(outcome, EditorOutcome::Continue) {
                return Ok((outcome, rest, drawn));
            }
        }
        let outcome = if state.auto_accept_ready() {
            EditorOutcome::Accepted
        } else {
            EditorOutcome::Continue
        };
        Ok((outcome, rest, drawn))
    }

    // Query ownership is independent of whether the byte came from the
    // terminal or a macro. Redisplay and queued suffixes belong to the caller.
    fn dispatch_stream_byte(
        &mut self,
        state: &mut EditorState,
        byte: &[u8],
        has_more: bool,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        // An ESC that shares an input batch with following bytes starts
        // a key sequence in GNU Readline, so it ends the search as a
        // meta prefix rather than as an isearch terminator. Establish
        // the selected line at the match point and let the ESC continue
        // through ordinary dispatch with the rest of the batch. A lone
        // ESC, including one at the end of a batch, still terminates.
        if !state.search.quoted_pending
            && has_more
            && byte == b"\x1b"
            && self.is_isearch_terminator(byte)
            && let Some(mut search) = state.search.reverse_search.take()
        {
            state.input.changed_display = true;
            self.restore_isearch_line_for_editing(state, &mut search, false);
        }
        if state.search.non_incremental_search.is_some() {
            self.handle_non_incremental_search(state, byte)
        } else if state.search.reverse_search.is_some() {
            self.handle_reverse_search(state, byte[0], hooks)
        } else {
            self.handle_bytes(state, byte, hooks)
        }
    }

    /// Replay uses current bindings, so a recorded key can itself call the
    /// last keyboard macro. Count both kinds of expansion on the same stack.
    pub(super) fn dispatch_macro_bytes(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
        ends: &[usize],
        count: u32,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        if state.macro_state.macro_depth >= MAX_MACRO_DEPTH {
            return Ok(EditorOutcome::MacroOverflow);
        }
        state.macro_state.macro_depth += 1;
        let mut result = Ok(EditorOutcome::Continue);
        for _ in 0..count {
            result = self.dispatch_macro_pass(state, bytes, ends, hooks);
            if state.input.interrupted || !matches!(result, Ok(EditorOutcome::Continue)) {
                break;
            }
        }
        state.macro_state.macro_depth -= 1;
        if !state.macro_state.replaying_macro {
            state.macro_state.last_recorded_self_insert = false;
        }
        let outcome = result?;
        if state.macro_state.macro_depth == 0
            && matches!(
                outcome,
                EditorOutcome::MacroOverflow | EditorOutcome::MacroAborted
            )
        {
            // Discard macro suffixes but keep physical input. Abort has
            // already rung; only overflow needs a diagnostic and bell.
            state.input.pending_key.clear();
            state.input.prefix_meta_command_len = 0;
            if matches!(outcome, EditorOutcome::MacroOverflow) {
                self.write_diagnostic_below_rendered_line(
                    state,
                    "readline: maximum macro execution nesting level exceeded",
                )?;
                self.ding()?;
            }
            return Ok(EditorOutcome::Continue);
        }
        Ok(outcome)
    }

    /// Dispatch a macro expansion one byte at a time, sharing the input stream
    /// with key requests. If a macro ends the read, resume its suffix in the
    /// next prompt, before the remaining terminal bytes.
    fn dispatch_macro_pass(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
        mut ends: &[usize],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let mut rest = bytes;
        let mut outcome = EditorOutcome::Continue;
        while !rest.is_empty() && !state.auto_accept_ready() {
            let (byte, tail) = rest.split_at(1);
            rest = tail;
            let boundary = ends.first() == Some(&(bytes.len() - rest.len()));
            if boundary {
                ends = &ends[1..];
            }
            // Recorded key boundaries matter for ESC, but even the last key
            // in a macro is replayed input and should not delay the next key.
            let outer = std::mem::replace(&mut state.input.typeahead, true);
            let result =
                self.dispatch_stream_byte(state, byte, !boundary && !rest.is_empty(), hooks);
            state.input.typeahead = outer;
            outcome = result?;
            if state.input.interrupted || !matches!(outcome, EditorOutcome::Continue) {
                break;
            }
        }
        if matches!(outcome, EditorOutcome::Continue) && state.auto_accept_ready() {
            outcome = EditorOutcome::Accepted;
        }
        if (state.input.interrupted || !matches!(outcome, EditorOutcome::Continue))
            && !matches!(
                outcome,
                EditorOutcome::MacroAborted | EditorOutcome::MacroOverflow
            )
        {
            self.pending_macro_replay
                .bytes
                .append(&mut state.input.key_dispatch_remainder);
            self.pending_macro_replay
                .append_suffix(rest, ends, bytes.len() - rest.len());
        }
        Ok(outcome)
    }

    /// Replay keyboard-macro bytes without recording them again.
    pub(super) fn replay_macro_bytes(
        &mut self,
        state: &mut EditorState,
        input: &MacroInput,
        count: u32,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let previous_replaying = state.macro_state.replaying_macro;
        state.macro_state.replaying_macro = true;
        let result = self.dispatch_macro_bytes(state, &input.bytes, &input.ends, count, hooks);
        state.macro_state.replaying_macro = previous_replaying;
        result
    }

    fn handle_meta_prefix(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        state.input.prefix_meta = false;
        let bytes = input.as_slice();
        if bytes.is_empty() {
            return Ok(EditorOutcome::Continue);
        }

        let (next, rest) = split_first_unit(bytes);
        let mut prefixed = PendingKey::default();
        prefixed.push_mapped(0x1b, &[]);
        prefixed.extend(input.slice(0..next.len()));
        let was_prefix_meta_command_len = state.input.prefix_meta_command_len;
        state.input.prefix_meta_command_len = prefixed.as_slice().len();
        let result = self.handle_key_bytes(state, prefixed.key(), hooks);
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                state.input.prefix_meta_command_len = was_prefix_meta_command_len;
                return Err(error);
            }
        };
        if state.input.pending_key.is_empty() || !matches!(&outcome, EditorOutcome::Continue) {
            state.input.prefix_meta_command_len = was_prefix_meta_command_len;
        }
        if rest.is_empty() || !matches!(&outcome, EditorOutcome::Continue) {
            return Ok(outcome);
        }
        self.handle_key_bytes(state, input.suffix(next.len()), hooks)
    }

    fn handle_csi_skip(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let bytes = input.as_slice();
        if state.input.arrow_key_prefix {
            state.input.skipping_csi = false;
            state.input.csi_sequence_started = false;
            state.input.arrow_key_prefix = false;
            if bytes.is_empty() {
                return Ok(EditorOutcome::Continue);
            }
            // GNU switches to its arrow-key-prefix keymap: lowercase
            // a/b/c/d mirror A/B/C/D for history and character movement,
            // even when the consumed introducer was a one-byte binding
            // such as `[`.
            let command = match bytes[0] {
                b'A' | b'a' => Some("previous-history"),
                b'B' | b'b' => Some("next-history"),
                b'C' | b'c' => Some("forward-char"),
                b'D' | b'd' => Some("backward-char"),
                _ => None,
            };
            if let Some(command) = command {
                self.apply_named_command(state, command, &bytes[..1], &bytes[..1], hooks)?;
            } else {
                state.consume_numeric_arg_unless_prefix();
                self.ding()?;
            }
            return self.handle_key_bytes(state, input.suffix(1), hooks);
        }
        let consumed = state.consume_csi_bytes(bytes);
        if consumed < bytes.len() {
            return self.handle_key_bytes(state, input.suffix(consumed), hooks);
        }
        Ok(EditorOutcome::Continue)
    }

    /// Number of continuation bytes in a UTF-8 sequence led by `byte`.
    fn utf8_continuation_count(byte: u8) -> u32 {
        match byte {
            0xc0..=0xdf => 1,
            0xe0..=0xef => 2,
            0xf0..=0xf7 => 3,
            _ => 0,
        }
    }

    fn handle_quoted_insert(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let bytes = input.as_slice();
        let remaining = state.input.quoted_insert_remaining;
        if remaining == 0 {
            state.input.quoted_insert = false;
            state.input.quoted_single_byte = true;
            state.record_macro_raw_keys(bytes);
            let result = self.insert_literal(state, bytes);
            state.input.quoted_single_byte = false;
            result?;
            // GNU quotes the lead byte of a multibyte key as a normal literal,
            // then applies bytewise overwrite to the continuation bytes that
            // follow it. Arm that tail only for the vi replace case.
            if state.overwrite_mode && self.char_motion_is_bytewise() && bytes.len() == 1 {
                let tail = Self::utf8_continuation_count(bytes[0]);
                if tail > 0 {
                    state.input.quoted_insert = true;
                    state.input.quoted_insert_remaining = tail;
                    state.input.quoted_multibyte_tail = true;
                }
            }
            return Ok(EditorOutcome::Continue);
        }
        if state.input.quoted_multibyte_tail
            && !bytes
                .first()
                .is_some_and(|byte| (0x80..=0xbf).contains(byte))
        {
            // A raw high byte not followed by a UTF-8 continuation was a
            // literal quoted byte, not a multibyte key; dispatch the rest
            // normally instead of consuming it as a character tail.
            state.input.quoted_insert = false;
            state.input.quoted_insert_remaining = 0;
            state.input.quoted_multibyte_tail = false;
            return self.handle_key_bytes(state, input, hooks);
        }
        let take = remaining.min(bytes.len() as u32) as usize;
        state.record_macro_raw_keys(&bytes[..take]);
        for byte in &bytes[..take] {
            self.insert_literal_with_count(state, &[*byte], 1)?;
            state.input.quoted_insert_remaining -= 1;
        }
        if state.input.quoted_insert_remaining == 0 {
            state.input.quoted_insert = false;
            state.input.quoted_multibyte_tail = false;
        }
        if take < bytes.len() {
            return self.handle_key_bytes(state, input.suffix(take), hooks);
        }
        Ok(EditorOutcome::Continue)
    }

    fn consume_bracketed_paste<'a>(
        &mut self,
        state: &mut EditorState,
        input: &'a [u8],
    ) -> &'a [u8] {
        let pending = &mut state.paste.bracketed_paste_pending;
        for (index, &byte) in input.iter().enumerate() {
            // Only a marker ending at this byte can be new, even when the
            // terminal delivers the paste one byte at a time.
            pending.push(if byte == b'\r' { b'\n' } else { byte });
            if pending.ends_with(BRACKETED_PASTE_END_SEQUENCE) {
                pending.truncate(pending.len() - BRACKETED_PASTE_END_SEQUENCE.len());
                self.finish_bracketed_paste(state);
                return &input[index + 1..];
            }
        }
        &[]
    }

    pub(super) fn finish_bracketed_paste(&mut self, state: &mut EditorState) {
        let start = state
            .paste
            .bracketed_paste_start
            .take()
            .unwrap_or_else(|| state.buffer.point());
        let pending = std::mem::take(&mut state.paste.bracketed_paste_pending);
        state.paste.bracketed_paste = false;
        // The binding recorded the opener. Close the frame even when EOF
        // finished it, so replay cannot swallow the following keystrokes.
        state.record_macro_raw_keys(&pending);
        state.record_macro_raw_keys(BRACKETED_PASTE_END_SEQUENCE);
        // A paste inserts once, even in overwrite mode. Only subsequent
        // typed characters replace text; a prefix count never repeats a paste.
        state.take_numeric_arg();
        if !pending.is_empty() {
            self.begin_literal_insert(state, pending.len() == 1, false);
            state.record_vi_insert_bytes(&pending);
            state.record_inserted_overwrite_bytes(start, &pending);
            if state.buffer.is_empty() {
                state.buffer = LineBuffer::from_bytes(pending);
            } else {
                state.buffer.insert_bytes(&pending);
            }
            state.after_self_insert();
        }
        state.mark = Some(start);
    }

    /// Consume a redundant ESC run after an ignored vi replacement ESC.
    fn handle_replace_esc_run(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let bytes = input.as_slice();
        let esc_run = bytes.iter().take_while(|byte| **byte == 0x1b).count();
        let raw = input.slice(0..esc_run).raw().last().copied();
        if esc_run == bytes.len() {
            state.input.replace_escape = Some(ReplaceEscape::Run(raw));
            return Ok(EditorOutcome::Continue);
        }
        if matches!(bytes[esc_run], b'[' | b'O') {
            state.input.pending_key.push_mapped(0x1b, raw.as_slice());
        }
        self.handle_key_bytes(state, input.suffix(esc_run), hooks)
    }

    fn handle_replace_input(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        // GNU reads a whole character as the replacement key in a UTF-8
        // locale, but only one byte when byte motion is in effect. Hold an
        // incomplete character across split reads in the character path, or
        // a lead byte would be committed and its continuations ring as keys.
        let bytewise = self.char_motion_is_bytewise();
        let mut buffered = std::mem::take(&mut state.input.pending_char_bytes);
        buffered.extend_from_slice(input.as_slice());
        if !bytewise && is_incomplete_utf8_prefix(&buffered) {
            state.input.pending_char_bytes = buffered;
            return Ok(EditorOutcome::Continue);
        }
        let bytes = buffered.as_slice();
        // Fragmentation-invariant: only the first unit is the replacement;
        // trailing bytes are separate input like split reads.
        if bytes.is_empty() {
            state.input.pending_replace = false;
            state.consume_numeric_arg_unless_prefix();
            return Ok(EditorOutcome::Continue);
        }
        let (first, rest) = if bytewise {
            split_first_byte(bytes)
        } else {
            split_first_unit(bytes)
        };
        let count = repeat_count(state.take_numeric_arg());
        state.input.pending_replace = false;
        let replacement = replacement_unit(first);
        if replacement.is_empty() && first == [0x1b] {
            // An ESC used as the replacement is ignored, but GNU still lets
            // it introduce the next key sequence, so a following arrow moves
            // the cursor. Decide on the next input event: an ESC there starts
            // a redundant ESC run and must not inherit this prefix, while any
            // other byte needs it to complete its sequence.
            let escape = input.slice(0..1);
            state.input.replace_escape = Some(ReplaceEscape::Prefix(escape.raw().first().copied()));
            // Keep the ESC in the ordinary pending-key buffer so the
            // editor's keyseq-timeout expires this prefix; the flag above
            // only records how the next key should be interpreted.
            state.input.pending_key.clear();
            state.input.pending_key.extend(escape);
        }
        if !replacement.is_empty() {
            // Vi command-mode `$` leaves the byte point just past the last
            // character; GNU replaces the last character under the cursor.
            state.back_off_final_unit(bytewise);
            state.record_undo();
            let mut first_undo_point = None;
            let mut last_replaced = None;
            let mut last_displaced = None;
            for _ in 0..count {
                let start = state.buffer.point();
                if first_undo_point.is_none() {
                    first_undo_point = Some(if bytewise {
                        start + 1
                    } else {
                        state.buffer.next_boundary(start).unwrap_or(start + 1)
                    });
                }
                // In bytewise mode `r` overwrites one destination byte, not
                // the whole byte sequence that happens to contain point.
                let replaced = if bytewise {
                    if start < state.buffer.len_bytes() {
                        last_displaced = Some(state.buffer.range_bytes(start, start + 1));
                        state
                            .buffer
                            .replace_range_bytes(start, start + 1, &replacement);
                        true
                    } else {
                        false
                    }
                } else {
                    let displaced = state
                        .buffer
                        .range_bytes(start, state.buffer.next_boundary(start).unwrap_or(start));
                    if state.buffer.replace_char_at_point_bytes(&replacement) {
                        last_displaced = Some(displaced);
                        true
                    } else {
                        false
                    }
                };
                if !replaced {
                    break;
                }
                last_replaced = Some(start);
            }
            state.undo.pending_replace_undo_point = first_undo_point;
            // GNU keeps an undo entry for an identical replacement, so the
            // next `u` consumes it silently instead of undoing an older edit.
            match last_replaced {
                Some(start) => {
                    state.buffer.set_point(start);
                    state.finish_noop_replace_undo();
                }
                None => {
                    state.record_noop_undo();
                    self.ding()?;
                }
            }
            // GNU keeps only the last displaced unit in the vi register;
            // a counted replace therefore makes that final unit pasteable.
            if let Some(displaced) = last_displaced {
                state.push_kill(displaced, KillDirection::Forward, false);
            }
            if let Some(mut change) = state.vi.vi_insert_change.take() {
                change.keys.extend_from_slice(first);
                state.set_vi_redo(change);
            }
            state.after_non_kill_command();
            state.input.changed_display = true;
        }
        if rest.is_empty() {
            return Ok(EditorOutcome::Continue);
        }
        self.handle_character_suffix(state, input, rest, hooks)
    }

    fn insert_literal(&mut self, state: &mut EditorState, bytes: &[u8]) -> std::io::Result<()> {
        let count = repeat_count(state.take_numeric_arg());
        self.insert_literal_with_count(state, bytes, count)
    }

    fn begin_literal_insert(&self, state: &mut EditorState, single_byte: bool, overwrites: bool) {
        state.display.pending_text = true;
        state.record_insert_undo(
            single_byte,
            self.keymap.current_builtin() == KeyMapName::ViInsert,
            overwrites,
        );
    }

    fn insert_literal_with_count(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
        count: u32,
    ) -> std::io::Result<()> {
        let overwrites = state.overwrite_mode && !state.input.quoted_single_byte;
        self.begin_literal_insert(state, count == 1 && bytes.len() == 1, overwrites);
        if !state.overwrite_mode {
            state.buffer.insert_repeated_bytes(bytes, count)?;
        } else {
            let bytewise = self.char_motion_is_bytewise();
            let raw_overwrite = state.input.quoted_multibyte_tail
                || (!state.input.quoted_single_byte && bytes.iter().any(|byte| *byte >= 0x80));
            for _ in 0..count {
                let start = state.buffer.byte_point();
                // A quoted single byte is inserted, never overwritten, in vi
                // replace mode; backspace rings at the replace origin or removes
                // the trailing insertion after printable replace steps.
                if state.input.quoted_single_byte {
                    state.buffer.insert_bytes(bytes);
                    state.record_inserted_overwrite_bytes(start, bytes);
                    continue;
                }
                // In bytewise overwrite mode unquoted literal bytes and the tail
                // of a quoted multibyte key overwrite raw bytes one at a time,
                // while a single quoted byte is inserted. Non-bytewise modes keep
                // whole-character overwrite.
                if bytewise && raw_overwrite {
                    state.overwrite_raw(bytes);
                } else if !bytewise {
                    for &byte in bytes {
                        state.overwrite_character(&[byte]);
                    }
                } else {
                    state.overwrite_step(start, bytes);
                }
            }
            if bytewise && raw_overwrite {
                state.mark_noop_undo_if_unchanged();
            }
        }
        state.record_vi_insert_bytes(bytes);
        state.after_typed_insert(overwrites);
        Ok(())
    }

    fn handle_numeric_argument_continuation(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<Option<EditorOutcome>, ReadlineError> {
        let bytes = input.as_slice();
        if state.numeric_arg.is_none() || !state.input.pending_key.is_empty() {
            return Ok(None);
        }
        // A count before `c0` does not turn the zero motion into another
        // count digit: GNU still runs `c0` and leaves the count on the change.
        if bytes.first() == Some(&b'0')
            && state.vi.vi_operator.is_some()
            && state
                .vi
                .vi_operator_key
                .as_deref()
                .is_some_and(|key| key.last() == Some(&b'c'))
        {
            return Ok(None);
        }
        // Fragmentation-invariant: a batched chunk may carry a digit run
        // plus the terminating sequence (e.g. `1\x1bl` after `M--`).
        // Consume the leading run digit-by-digit like the one-byte path,
        // then dispatch any remainder so batched and split reads agree.
        // A buffered keymap prefix (e.g. a lone ESC awaiting its Meta
        // partner after one-byte reads) owns the incoming bytes: stripping
        // digits here would orphan the prefix and corrupt dispatch, so the
        // continuation only runs with no prefix pending.
        let run = bytes
            .iter()
            .take_while(|byte| matches!(byte, b'0'..=b'9' | b'-'))
            .count();
        if run == 0 {
            return Ok(None);
        }
        let mut overflowed = false;
        for byte in &bytes[..run] {
            if update_numeric_argument(state, &[*byte]) {
                overflowed = true;
            } else if state.vi.vi_operator.is_some() {
                if let Some(change) = state.vi.vi_operator_key.as_mut() {
                    change.push(*byte);
                }
            } else {
                // Continuation digits are part of the same vi count and must
                // be saved for dot-replay, just like the first digit.
                state.vi.vi_count_keys.push(*byte);
            }
        }
        if overflowed {
            self.ding()?;
        }
        if run < bytes.len() {
            let outcome = self.handle_key_bytes(state, input.suffix(run), hooks)?;
            return Ok(Some(outcome));
        }
        Ok(Some(EditorOutcome::Continue))
    }

    fn handle_key_dispatch(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        state.input.pending_key.extend(input);
        let mut buffered = std::mem::take(&mut state.input.pending_key);
        let result = self.dispatch_pending_key(state, &mut buffered, hooks);
        if !buffered.is_empty() && state.input.pending_key.is_empty() {
            // Retain the lookup storage across ordinary dispatches. Recursive
            // macro or suffix processing may already own a new pending key.
            buffered.clear();
            state.input.pending_key = buffered;
        }
        result
    }

    fn dispatch_pending_key(
        &mut self,
        state: &mut EditorState,
        buffered: &mut PendingKey,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let input = buffered.key();
        let pending = input.as_slice();
        // Buffer an incomplete UTF-8 lead across events on ordinary reads, so
        // torn input assembles into one SelfInsert before undo grouping. The
        // bytewise-count mode instead inserts default text bytes immediately
        // unless the prefix belongs to an explicit key binding.
        if is_incomplete_utf8_prefix(pending)
            && matches!(
                self.keymap.lookup(self.keymap.current(), &pending[..1]),
                Some(KeyBinding::Command(EditCommand::SelfInsert))
            )
            && (!state.limit_is_per_input_byte()
                || self.keymap.has_prefix(self.keymap.current(), pending))
        {
            state.input.pending_key = std::mem::take(buffered);
            return Ok(EditorOutcome::Continue);
        }

        // In vi replace mode GNU dispatches ESC as vi-movement-mode before a
        // CSI/SS3 arrow can match, so the remaining bytes become command-mode
        // keys. A bracketed-paste start still owns its longer binding: wait
        // while the pending bytes can become that sequence, then split an
        // ESC-prefixed key that cannot.
        if state.overwrite_tracking
            && pending.len() > 1
            && pending[0] == 0x1b
            && !BRACKETED_PASTE_START_SEQUENCE.starts_with(pending)
            && let Some(binding) = self.keymap.lookup(self.keymap.current(), &[0x1b]).cloned()
        {
            state.input.prefix_meta_command_len = 0;
            let outcome = self.apply_key_binding(state, binding, input.slice(0..1), hooks)?;
            return self.dispatch_key_suffix(state, input.suffix(1), outcome, hooks);
        }
        // A binding on a prefix is the fallback, not a replacement for its
        // submap. In particular, a direct ESC/C-x binding must not disconnect
        // explicit emacs-meta/emacs-ctlx bindings.
        if self.keymap.has_prefix(self.keymap.current(), pending) {
            state.input.pending_key = std::mem::take(buffered);
            return Ok(EditorOutcome::Continue);
        }

        if let Some(binding) = self.keymap.lookup(self.keymap.current(), pending).cloned() {
            state.input.prefix_meta_command_len = 0;
            return self.apply_key_binding(state, binding, input, hooks);
        }

        if let Some((len, binding)) = self
            .keymap
            .longest_matching_prefix(self.keymap.current(), pending)
            .map(|(len, binding)| (len, binding.clone()))
        {
            // Ordinary reads insert a complete multibyte char as one SelfInsert
            // so it opens one undo entry; bytewise-count reads retain raw byte
            // boundaries so the count can stop inside that character.
            let mut use_len = len;
            if matches!(binding, KeyBinding::Command(EditCommand::SelfInsert))
                && len == 1
                && pending[0] >= 0x80
            {
                let char_len = split_first_unit(pending).0.len();
                if !state.limit_is_per_input_byte()
                    && char_len > 1
                    && std::str::from_utf8(&pending[..char_len]).is_ok()
                {
                    use_len = char_len;
                }
            }
            state.input.prefix_meta_command_len = 0;
            let outcome = self.apply_key_binding(state, binding, input.slice(0..use_len), hooks)?;
            return self.dispatch_key_suffix(state, input.suffix(use_len), outcome, hooks);
        }

        // A bracketed-paste end marker outside a paste is not payload. GNU
        // rings once, then processes the marker's final `~` as ordinary input.
        // Buffer its otherwise-unbound prefixes so split reads behave alike;
        // normal key bindings and prefixes take precedence above.
        if pending.len() > 1
            && pending.len() < BRACKETED_PASTE_END_SEQUENCE.len()
            && BRACKETED_PASTE_END_SEQUENCE.starts_with(pending)
        {
            state.input.pending_key = std::mem::take(buffered);
            return Ok(EditorOutcome::Continue);
        }
        if let Some(remainder) = pending.strip_prefix(BRACKETED_PASTE_END_SEQUENCE) {
            state.input.prefix_meta_command_len = 0;
            self.ding()?;
            let end = BRACKETED_PASTE_END_SEQUENCE.len();
            let outcome = self.handle_key_bytes(state, input.slice(end - 1..end), hooks)?;
            if !matches!(outcome, EditorOutcome::Continue) {
                return Ok(outcome);
            }
            if !remainder.is_empty() {
                return self.handle_key_bytes(state, input.suffix(end), hooks);
            }
            return Ok(EditorOutcome::Continue);
        }

        self.handle_unbound(state, input, hooks)
    }

    fn dispatch_key_suffix(
        &mut self,
        state: &mut EditorState,
        suffix: KeyBytes<'_>,
        outcome: EditorOutcome,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        match outcome {
            EditorOutcome::Continue if !suffix.as_slice().is_empty() => {
                if state.input.command_key.is_some() {
                    self.handle_bytes(state, suffix.raw(), hooks)
                } else {
                    self.handle_key_bytes(state, suffix, hooks)
                }
            }
            EditorOutcome::Accepted | EditorOutcome::Eof => {
                state
                    .input
                    .key_dispatch_remainder
                    .extend_from_slice(suffix.raw());
                Ok(outcome)
            }
            outcome => Ok(outcome),
        }
    }

    /// A zero-width vi change is replayed without its trailing ESC: in vi
    /// command mode the ESC backs point onto the inserted text, but GNU
    /// leaves the redo point after it, so a later dot edits the next span.
    fn vi_change_replay_omits_escape(change: &ViChange) -> bool {
        let body = &change.keys;
        if change.exit != b"\x1b" {
            return false;
        }
        let motion = body
            .iter()
            .position(|byte| !byte.is_ascii_digit())
            .unwrap_or(body.len());
        body.get(motion) == Some(&b'c')
            && matches!(body.get(motion + 1), Some(b'0' | b'h' | b'b' | b'B' | b'^'))
    }

    pub(super) fn replay_vi_change(
        &mut self,
        state: &mut EditorState,
        original_change: std::sync::Arc<ViChange>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let omit_escape = Self::vi_change_replay_omits_escape(&original_change);
        if omit_escape {
            state.vi.zero_width_redo_replays += 1;
            state.vi.replaying_vi_change = true;
        }
        let mut outcome = self.replay_vi_keys(state, &original_change.keys, hooks)?;
        if matches!(outcome, EditorOutcome::Continue) {
            // Pasted and quoted text can contain newlines, ESC or bound keys.
            // Dispatch only the recorded command and its exit as keystrokes.
            if !original_change.text.is_empty()
                && self.keymap.current_builtin() == KeyMapName::ViInsert
            {
                // R can mix replacement and insertion. Replace the recorded
                // span once; the byte length of the text says nothing about it.
                let start = state.buffer.point();
                let units = original_change.overwrite_units;
                self.begin_literal_insert(state, original_change.text.len() == 1, units != 0);
                let bytewise = self.char_motion_is_bytewise();
                for _ in 0..units {
                    if !state.move_forward_unit(bytewise) {
                        break;
                    }
                }
                state.buffer.replace_range_bytes(
                    start,
                    state.buffer.point(),
                    &original_change.text,
                );
                state.after_self_insert();
            }
            if omit_escape {
                state.finish_vi_insert_change(&[]);
                self.keymap.set_current(KeyMapName::ViCommand);
                state.after_non_kill_command();
                if state.vi.zero_width_redo_replays > 1 {
                    state.record_noop_undo();
                }
            } else if !original_change.exit.is_empty() {
                // The exit is one complete binding. Waiting for a longer ESC
                // sequence would finish this synthetic insertion on the next
                // real key, overwriting the restored redo with empty text.
                outcome =
                    self.handle_unbound(state, KeyBytes::new(&original_change.exit), hooks)?;
            }
        }
        state.restore_vi_redo(original_change);
        state.vi.replaying_vi_change = false;
        Ok(outcome)
    }

    fn replay_vi_keys(
        &mut self,
        state: &mut EditorState,
        mut rest: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let valid_utf8 = std::str::from_utf8(rest).is_ok();
        while !rest.is_empty() {
            let (unit, tail) = if valid_utf8 {
                split_first_unit(rest)
            } else {
                split_first_byte(rest)
            };
            let outcome = self.handle_bytes(state, unit, hooks)?;
            if !matches!(outcome, EditorOutcome::Continue) {
                return Ok(outcome);
            }
            rest = tail;
        }
        Ok(EditorOutcome::Continue)
    }

    fn translate_meta_input(&self, input: KeyBytes<'_>) -> Option<PendingKey> {
        let bytes = input.as_slice();
        if !self.flag(BoolVariable::ConvertMeta) || !bytes.iter().any(|byte| byte & 0x80 != 0) {
            return None;
        }

        let mut translated = PendingKey::default();
        for (i, &byte) in bytes.iter().enumerate() {
            let raw = input.slice(i..i + 1).raw();
            if byte & 0x80 != 0 {
                translated.push_mapped(0x1b, raw);
                translated.push_mapped(byte & 0x7f, &[]);
            } else {
                translated.push_mapped(byte, raw);
            }
        }
        Some(translated)
    }

    fn handle_pending_vi_mark(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<Option<EditorOutcome>, ReadlineError> {
        let Some(action) = state.vi.pending_vi_mark.take() else {
            return Ok(None);
        };

        // GNU Readline's vi mark commands read one byte, so a multibyte
        // name is not a name: the byte rings and the rest of the character
        // arrives as ordinary input.
        // Fragmentation-invariant: only the first byte answers the pending
        // mark; trailing bytes are separate input like split reads.
        let (first, rest) = split_first_byte(input.as_slice());
        let outcome = self.handle_pending_vi_mark_single(state, action, first)?;
        if !rest.is_empty() {
            let remainder_outcome = self.handle_key_bytes(state, input.suffix(1), hooks)?;
            return Ok(Some(remainder_outcome));
        }
        Ok(Some(outcome))
    }

    fn handle_pending_vi_mark_single(
        &mut self,
        state: &mut EditorState,
        action: ViMarkAction,
        bytes: &[u8],
    ) -> Result<EditorOutcome, ReadlineError> {
        let Ok(text) = std::str::from_utf8(bytes) else {
            self.ding()?;
            return Ok(EditorOutcome::Continue);
        };

        // GNU Readline names a vi mark by a lowercase ASCII letter, and
        // rings for any other name.
        if let Some(ch) = text.chars().find(|ch| ch.is_ascii_lowercase()) {
            match action {
                ViMarkAction::Set => {
                    state.vi.vi_marks.insert(ch, state.buffer.point());
                }
                ViMarkAction::Goto => {
                    let op_start = state.vi.pending_mark_operator.take();
                    if let Some(point) = state.vi.vi_marks.get(&ch).copied() {
                        state.buffer.set_point(point);
                        self.finish_vi_motion_operator(state, op_start, bytes, false, None);
                        state.input.changed_display = true;
                    } else {
                        state.cancel_pending_command();
                        self.ding()?;
                    }
                }
            }
            state.after_non_kill_command();
            state.consume_numeric_arg_unless_prefix();
        } else {
            self.ding()?;
            state.consume_numeric_arg_unless_prefix();
        }

        Ok(EditorOutcome::Continue)
    }

    fn handle_pending_vi_register(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<Option<EditorOutcome>, ReadlineError> {
        if !state.vi.pending_vi_register {
            return Ok(None);
        }
        state.vi.pending_vi_register = false;

        // The register is named by one byte, like the vi mark commands:
        // a multibyte name is not a name and the rest of the character
        // arrives as ordinary input.
        // Fragmentation-invariant: only the first byte selects the register;
        // trailing bytes are separate input like split reads.
        let (first, rest) = split_first_byte(input.as_slice());
        let outcome = self.handle_pending_vi_register_single(state, first)?;
        if !rest.is_empty() {
            let remainder_outcome = self.handle_key_bytes(state, input.suffix(1), hooks)?;
            return Ok(Some(remainder_outcome));
        }
        Ok(Some(outcome))
    }

    fn handle_pending_vi_register_single(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
    ) -> Result<EditorOutcome, ReadlineError> {
        let Ok(text) = std::str::from_utf8(bytes) else {
            self.ding()?;
            state.consume_numeric_arg_unless_prefix();
            return Ok(EditorOutcome::Continue);
        };

        if let Some(ch) = text.chars().find(|ch| !ch.is_control()) {
            state.vi.active_vi_register = Some(ch);
            state.after_non_kill_command();
            state.consume_numeric_arg_unless_prefix();
        } else {
            self.ding()?;
            state.consume_numeric_arg_unless_prefix();
        }

        Ok(EditorOutcome::Continue)
    }

    fn handle_pending_char_search(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<Option<EditorOutcome>, ReadlineError> {
        if state.vi.pending_char_search.is_none() {
            return Ok(None);
        }
        // An ESC target is a literal search target here, unlike the vi
        // mark and register names: the search fails and rings, and any
        // following sequence tail dispatches ordinarily (see the bash
        // oracle fixtures for char search with an ESC target).
        // A byte-oriented search takes one raw byte; otherwise the bytes of
        // an incomplete character wait for the rest of it and the search
        // stays pending.
        let bytewise = self.variables.is_on("byte-oriented");
        let Some((first, rest)) = take_pending_character(state, input.as_slice(), bytewise) else {
            return Ok(Some(EditorOutcome::Continue));
        };
        let Some(search) = state.vi.pending_char_search.take() else {
            return Ok(None);
        };
        let count = state.vi.pending_char_search_count.take().unwrap_or(1);
        let search = if count < 0 { search.reversed() } else { search };
        let op_start = state.vi.pending_char_search_operator.take();

        // Fragmentation-invariant: only the first character is the search
        // key; trailing bytes are separate input like split reads.
        if let Some(ch) = char_search_key(&first) {
            let success = self.apply_char_search(
                state,
                search,
                ch,
                count.unsigned_abs() as usize,
                bytewise,
                crate::command::CharSearchBehavior {
                    repeat: false,
                    keep_partial: op_start.is_some(),
                },
            )?;
            // GNU remembers the target even when the first search fails:
            // `,` can then repeat it in the opposite direction.
            state.vi.last_char_search = Some((search, ch));
            if success {
                let widen = matches!(
                    search,
                    crate::state::CharSearchMode::Forward | crate::state::CharSearchMode::Backward
                );
                self.finish_vi_motion_operator(state, op_start, &first, true, widen.then_some(ch));
                state.after_non_kill_command();
                state.consume_numeric_arg_unless_prefix();
                state.input.changed_display = true;
            } else {
                // GNU rings again when a pending operator loses its motion.
                if op_start.is_some() {
                    self.ding()?;
                }
                state.cancel_pending_command();
            }
        } else {
            state.cancel_pending_command();
            if op_start.is_some() {
                self.ding()?;
            }
            self.ding()?;
            if first == [0x1b] {
                // The failed search consumed ESC, but GNU still lets that ESC
                // start a fresh key sequence: a following CSI/SS3 arrow moves
                // the cursor. Re-inject it as a keymap prefix.
                self.handle_key_dispatch(state, input.slice(0..1), hooks)?;
            }
        }

        if !rest.is_empty() {
            let remainder_outcome = self.handle_character_suffix(state, input, &rest, hooks)?;
            return Ok(Some(remainder_outcome));
        }
        Ok(Some(EditorOutcome::Continue))
    }

    fn handle_character_suffix(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        rest: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        if let Some(start) = input.as_slice().len().checked_sub(rest.len()) {
            self.handle_key_bytes(state, input.suffix(start), hooks)
        } else {
            // A malformed character left some of the previous raw input, too.
            self.handle_bytes(state, rest, hooks)
        }
    }

    pub(super) fn handle_unbound(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let bytes = input.as_slice();
        let prefix_meta_command_len = state.input.prefix_meta_command_len;
        state.input.prefix_meta_command_len = 0;
        if state.input.pending_replace {
            return self.handle_replace_input(state, input, hooks);
        }

        // A binding may also prefix longer sequences (for example, vi-insert
        // ESC and the terminal's ESC-prefixed cursor keys). While bytes are
        // still arriving, the prefix wins; once keyseq-timeout expires, use
        // the exact binding before treating its bytes as unbound input.
        // Replacement ESC has its own timeout semantics: it is ignored and
        // may still introduce a promptly arriving terminal sequence.
        if state.input.replace_escape.is_none()
            && let Some(binding) = self.keymap.lookup(self.keymap.current(), bytes).cloned()
        {
            state.input.prefix_meta_command_len = 0;
            return self.apply_key_binding(state, binding, input, hooks);
        }

        if matches!(self.keymap.current_builtin(), KeyMapName::ViCommand) {
            // GNU cancels a pending vi operator silently when the next key is
            // unbound; an ordinary unbound key would ring here.
            let pending_operator = state.vi.vi_operator.is_some();
            state.cancel_pending_command();
            if pending_operator {
                state.mark_vi_redo_cancelled_operator();
            }
            // Redundant bare ESCs are silent no-ops in vi command mode:
            // Bash accepts after them without ringing. Drop the whole
            // leading ESC run, then keep processing what follows so that
            // batched reads cannot swallow trailing input.
            let esc_run = bytes.iter().take_while(|byte| **byte == 0x1b).count();
            if esc_run > 0 {
                let rest = &bytes[esc_run..];
                if rest.is_empty() {
                    return Ok(EditorOutcome::Continue);
                }
                return self.handle_key_bytes(state, input.suffix(bytes.len() - rest.len()), hooks);
            }
            if !pending_operator {
                self.ding()?;
            }
            state.consume_numeric_arg_unless_prefix();
            let (_, rest) = split_first_unit(bytes);
            if rest.is_empty() {
                return Ok(EditorOutcome::Continue);
            }
            return self.handle_key_bytes(state, input.suffix(bytes.len() - rest.len()), hooks);
        }

        // Unknown Meta-style ESC keys ring; CSI and SS3 keep their literal fallback.
        let unbound_meta_prefix = bytes.len() > 1
            && bytes.first() == Some(&0x1b)
            && !matches!(bytes.get(1), Some(&b'[') | Some(&b'O'));
        if prefix_meta_command_len > 0 && bytes.len() > prefix_meta_command_len {
            // Only the generated prefix gets literal fallback; redispatch later bytes normally.
            state.input.prefix_meta_command_len = prefix_meta_command_len;
            let outcome =
                self.handle_unbound(state, input.slice(0..prefix_meta_command_len), hooks)?;
            if !matches!(&outcome, EditorOutcome::Continue) {
                return Ok(outcome);
            }
            return self.handle_key_bytes(state, input.suffix(prefix_meta_command_len), hooks);
        }

        let unbound_ctlx_prefix = prefix_meta_command_len == 0
            && bytes.len() > 1
            && bytes.first() == Some(&0x18)
            && self.keymap.has_prefix(self.keymap.current(), &bytes[..1]);
        if (unbound_meta_prefix && prefix_meta_command_len == 0) || unbound_ctlx_prefix {
            // An unbound ESC sequence or leaf under an active C-x prefix rings
            // once, consumes the prefix and first complete input unit, then
            // processes any trailing bytes normally.
            self.ding()?;
            state.consume_numeric_arg_unless_prefix();
            let (_, rest) = split_first_unit(&bytes[1..]);
            if rest.is_empty() {
                return Ok(EditorOutcome::Continue);
            }
            return self.handle_key_bytes(state, input.suffix(bytes.len() - rest.len()), hooks);
        }

        // Unknown CSI/SS3 keys under a live key-sequence prefix take the same
        // keymap-miss path as other unbound sequences: ring once, consume the
        // live prefix plus the byte that failed lookup, then process the rest.
        let unbound_csi_prefix = bytes.len() > 2
            && bytes.first() == Some(&0x1b)
            && matches!(bytes.get(1), Some(&b'[') | Some(&b'O'))
            && self.keymap.has_prefix(self.keymap.current(), &bytes[..2]);
        if unbound_csi_prefix {
            let mut prefix_len = 2;
            while prefix_len < bytes.len()
                && self
                    .keymap
                    .has_prefix(self.keymap.current(), &bytes[..=prefix_len])
            {
                prefix_len += 1;
            }
            let consumed = (prefix_len + 1).min(bytes.len());
            self.ding()?;
            state.consume_numeric_arg_unless_prefix();
            return self.handle_key_bytes(state, input.suffix(consumed), hooks);
        }

        let mut insertable = Vec::new();
        if let Ok(text) = std::str::from_utf8(bytes) {
            for ch in text.chars().filter(|ch| !ch.is_control()) {
                insertable.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
            }
        } else {
            insertable.extend(
                bytes
                    .iter()
                    .copied()
                    .filter(|byte| !byte.is_ascii_control()),
            );
        }
        if !insertable.is_empty() {
            state.record_macro_binding(&insertable, &KeyBinding::Command(EditCommand::SelfInsert));
            self.insert_literal(state, &insertable)?;
            return Ok(EditorOutcome::Continue);
        }
        // Unbound input with nothing insertable still ends the argument:
        // insert_literal already consumed it on the insert paths above.
        state.consume_numeric_arg_unless_prefix();
        Ok(EditorOutcome::Continue)
    }
}

/// True while `bytes` could still become one valid UTF-8 char with more
/// input: a valid lead byte plus only continuation bytes so far, shorter
/// than the char length.
fn is_incomplete_utf8_prefix(bytes: &[u8]) -> bool {
    matches!(
        std::str::from_utf8(bytes),
        Err(error) if error.valid_up_to() == 0 && error.error_len().is_none()
    )
}

/// Splits the first input unit (one ASCII byte or one complete multibyte
/// char, falling back to one byte) from the remainder, so batched chunks
/// take the same path as split reads. Empty input splits as empty/empty.
fn split_first_unit(bytes: &[u8]) -> (&[u8], &[u8]) {
    bytes.split_at(first_unit_len(bytes))
}

/// Splits the first byte of the input from the remainder, so a command
/// that reads one byte takes it whether the input arrives in one batch or
/// one byte at a time.
fn split_first_byte(bytes: &[u8]) -> (&[u8], &[u8]) {
    if bytes.is_empty() {
        return (&[], &[]);
    }
    bytes.split_at(1)
}

/// Assembles the key a pending character search consumes.
///
/// In byte-oriented mode the target is exactly one raw byte and the rest of
/// the input is redispatched. Otherwise GNU Readline reads a whole character
/// before a command that takes one consumes it, so a multibyte search
/// target is one character: the search matches it and the rest of it never
/// reaches the line. The bytes of an incomplete character wait here for the
/// rest of it.
fn take_pending_character(
    state: &mut EditorState,
    bytes: &[u8],
    bytewise: bool,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut buffered = std::mem::take(&mut state.input.pending_char_bytes);
    buffered.extend_from_slice(bytes);
    if bytewise {
        if buffered.is_empty() {
            return Some((Vec::new(), Vec::new()));
        }
        let rest = buffered.split_off(1);
        return Some((buffered, rest));
    }
    if is_incomplete_utf8_prefix(&buffered) {
        state.input.pending_char_bytes = buffered;
        return None;
    }
    let (first, rest) = split_first_unit(&buffered);
    Some((first.to_vec(), rest.to_vec()))
}

fn first_unit_len(bytes: &[u8]) -> usize {
    decode_unit_at(bytes, 0).map_or(0, |(end, _)| end)
}

fn replacement_unit(bytes: &[u8]) -> Vec<u8> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        text.chars()
            .find(|ch| !ch.is_control())
            .map(|ch| {
                let mut buf = [0; 4];
                ch.encode_utf8(&mut buf).as_bytes().to_vec()
            })
            .unwrap_or_default()
    } else {
        bytes
            .iter()
            .copied()
            .filter(|byte| *byte >= 0x80)
            .take(1)
            .collect()
    }
}

fn char_search_key(bytes: &[u8]) -> Option<char> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        text.chars().find(|ch| !ch.is_control())
    } else {
        bytes
            .iter()
            .copied()
            .find(|byte| *byte >= 0x80)
            .map(LineBuffer::search_char_for_byte)
    }
}
