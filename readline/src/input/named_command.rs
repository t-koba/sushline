use super::*;

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(super) fn handle_named_command(
        &mut self,
        state: &mut EditorState,
        input: KeyBytes<'_>,
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        let bytes = input.as_slice();
        // Fragmentation-invariant: a batched chunk may mix query text with
        // the terminating Enter/ESC/DEL, so dispatch per unit like split
        // reads instead of swallowing embedded controls as query text.
        if bytes.len() > 1 {
            let mut pos = 0;
            while pos < bytes.len() {
                if state.input.named_command.is_none() {
                    return self.handle_key_bytes(state, input.suffix(pos), hooks);
                }
                let remaining = &bytes[pos..];
                // Single-byte controls first, matching the one-byte path.
                if remaining.len() == 1 || matches!(remaining[0], b'\r' | b'\n' | 0x07 | 0x7f) {
                    let single = [remaining[0]];
                    let outcome = self.handle_named_command_single(state, &single, hooks)?;
                    if !matches!(outcome, EditorOutcome::Continue) {
                        return Ok(outcome);
                    }
                    pos += 1;
                    continue;
                }
                let (first, _) = split_first_unit(remaining);
                let outcome = self.handle_named_command_single(state, first, hooks)?;
                if !matches!(outcome, EditorOutcome::Continue) {
                    return Ok(outcome);
                }
                pos += first.len();
            }
            return Ok(EditorOutcome::Continue);
        }
        self.handle_named_command_single(state, bytes, hooks)
    }

    fn handle_named_command_single(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
        hooks: &mut impl Hooks,
    ) -> Result<EditorOutcome, ReadlineError> {
        // Ctrl-V quotes just the next unit: consume the pending flag before
        // any query control is interpreted, so even a normally active control
        // reaches the query as literal text.
        if state
            .input
            .named_command
            .as_ref()
            .is_some_and(|command| command.quoted_pending)
        {
            if let Some(command) = state.input.named_command.as_mut() {
                command.quoted_pending = false;
            }
            match bytes {
                b"\x00" | b"\x1a" => return Ok(EditorOutcome::Continue),
                // A quoted LF still submits the query through the Enter arm
                // below; a quoted CR is literal text and renders as ^M.
                b"\n" => {}
                _ => {
                    if let Some(command) = state.input.named_command.as_mut() {
                        state.input.changed_display |=
                            append_named_query_bytes(command, bytes, true);
                    }
                    return Ok(EditorOutcome::Continue);
                }
            }
        }
        match bytes {
            // GNU treats an unquoted NUL inside the query like Enter: the
            // name is submitted and the remaining bytes edit the main line.
            b"\x00" | b"\r" | b"\n" => {
                let mut pending = state.input.named_command.take().unwrap_or_default();
                flush_named_query(&mut pending);
                let command = pending.query.trim();
                if command.is_empty() {
                    // GNU treats an empty name as a silent no-op that restores
                    // the line; only an unknown non-empty name rings. Mirror a
                    // named command's redraw and count consumption without the
                    // catch-all's bell.
                    state.input.applied_command = true;
                    state.after_non_kill_command();
                    state.consume_numeric_arg_unless_prefix();
                    return Ok(EditorOutcome::Continue);
                }
                if let Some(key) = pending.invoking_key {
                    match command {
                        "digit-argument" => {
                            if state.numeric_arg.is_none() {
                                state.take_numeric_arg();
                                if key.is_ascii_digit() {
                                    state.numeric_arg = Some((key - b'0') as i32);
                                    state.input.applied_command = true;
                                    state.after_non_kill_command();
                                    return Ok(EditorOutcome::Continue);
                                }
                                state.numeric_arg = Some(1);
                            }
                            // Dispatch the invoking byte, not the Meta
                            // sequence or the Enter that submitted the name.
                            return self.handle_bytes(state, &[key], hooks);
                        }
                        "self-insert" => {
                            // GNU inserts the invoking byte as a literal
                            // self-insert even when that byte is bound to
                            // another command. Applying SelfInsert directly
                            // keeps the count and undo/redraw semantics but
                            // avoids re-running the keymap on the byte.
                            return self.apply_binding(
                                state,
                                KeyBinding::Command(EditCommand::SelfInsert),
                                &[key],
                                hooks,
                            );
                        }
                        _ => {}
                    }
                }
                match pending.invoking_key {
                    Some(key) => self.apply_named_command(state, command, b"", &[key], hooks),
                    None => self.apply_named_command(state, command, b"", b"", hooks),
                }
            }
            &[0x07] => {
                // GNU rings once when abort dismisses the named-command
                // prompt, whether or not a query has been typed. Dismissing
                // the prompt without submitting a command must not carry a
                // pending count into the next ordinary key. Submitted named
                // commands (digit-argument/self-insert) keep it.
                self.ding()?;
                state.take_numeric_arg();
                if let Some(command) = state.input.named_command.as_mut() {
                    command.pending_bytes.clear();
                }
                state.input.named_command = None;
                state.input.changed_display = true;
                state.after_non_kill_command();
                Ok(EditorOutcome::Continue)
            }
            &[0x08] | &[0x7f] => {
                let mut changed_display = false;
                let mut ring = false;
                if let Some(command) = state.input.named_command.as_mut() {
                    let removed =
                        command.pending_bytes.pop().is_some() || command.query.pop().is_some();
                    // GNU's first empty-query erase backs over the visible `!`
                    // prefix without ringing; further erases ring while the
                    // marker remains hidden. Model both outcomes so redraws
                    // preserve the measured prompt-only line.
                    if removed {
                        changed_display = true;
                    } else if command.marker_hidden {
                        ring = true;
                    } else {
                        command.marker_hidden = true;
                        changed_display = true;
                    }
                }
                state.input.changed_display |= changed_display;
                if ring {
                    self.ding()?;
                }
                Ok(EditorOutcome::Continue)
            }
            &[0x15] | &[0x17] => {
                // GNU clears the whole query for both unix-line-discard and
                // unix-word-rubout here; only an empty query rings.
                let empty = state.input.named_command.as_ref().is_some_and(|command| {
                    command.query.is_empty() && command.pending_bytes.is_empty()
                });
                if let Some(command) = state.input.named_command.as_mut() {
                    command.query.clear();
                    command.pending_bytes.clear();
                    command.quoted_pending = false;
                }
                state.input.changed_display = true;
                if empty {
                    self.ding()?;
                }
                Ok(EditorOutcome::Continue)
            }
            &[0x16] => {
                if let Some(command) = state.input.named_command.as_mut() {
                    command.quoted_pending = true;
                }
                Ok(EditorOutcome::Continue)
            }
            &[b'\t'] | &[b' '] => {
                let before = state
                    .input
                    .named_command
                    .as_ref()
                    .map(|command| command.query.clone());
                self.complete_named_command_query(state, hooks)?;
                if before
                    != state
                        .input
                        .named_command
                        .as_ref()
                        .map(|command| command.query.clone())
                {
                    state.input.changed_display = true;
                }
                Ok(EditorOutcome::Continue)
            }
            _ => {
                if state.input.named_command.is_none() {
                    return self.handle_bytes(state, bytes, hooks);
                }
                if let Some(command) = state.input.named_command.as_mut() {
                    state.input.changed_display |= append_named_query_bytes(command, bytes, false);
                }
                Ok(EditorOutcome::Continue)
            }
        }
    }

    fn complete_named_command_query(
        &mut self,
        state: &mut EditorState,
        hooks: &mut impl Hooks,
    ) -> Result<(), ReadlineError> {
        let Some(pending) = state.input.named_command.as_ref() else {
            return Ok(());
        };
        let prefix = pending.query.as_bytes().to_vec();
        let builtin_names =
            crate::keymap::bind_function_names(self.variable_is_on("sushline-vi-registers"));
        let builtins: Vec<&'static str> = builtin_names
            .iter()
            .copied()
            .filter(|name| name.as_bytes().starts_with(prefix.as_slice()))
            .collect();
        let (named, edited) = self.completion_hook(state, hooks, |hooks, editor| {
            hooks
                .named_command_names(editor)
                .into_iter()
                .filter(|name| name.starts_with(&prefix))
                .collect::<Vec<_>>()
        })?;
        if edited {
            return Ok(());
        }
        // GNU rings once for a completion with no candidate, as ordinary
        // completion does. An empty query has every name as a candidate, so
        // it stays silent.
        if builtins.is_empty() && named.is_empty() {
            self.ding()?;
            return Ok(());
        }
        let common = crate::completion::display::longest_common_bytes_prefix(
            builtins
                .iter()
                .map(|name| name.as_bytes())
                .chain(named.iter().map(Vec::as_slice)),
        );
        if let Some(common) = common
            && common.len() > prefix.len()
            && let Some(pending) = state.input.named_command.as_mut()
        {
            pending.query = String::from_utf8_lossy(common).into_owned();
        } else if builtins.len() + named.len() > 1 {
            // An ambiguous query that cannot extend must reveal the names it
            // matches, just as ordinary completion lists its candidates.
            let mut candidates: Vec<Vec<u8>> = builtins
                .iter()
                .map(|name| name.as_bytes().to_vec())
                .collect();
            candidates.extend(named);
            let response = crate::completion::CompletionResponse {
                common_prefix: None,
                candidates: candidates
                    .into_iter()
                    .map(crate::completion::CompletionCandidate::plain)
                    .collect(),
                options: crate::completion::CompletionOptions::default(),
            };
            self.display_completions_for_word_without_query(state, response, &prefix, hooks)?;
        }
        Ok(())
    }
}

/// ASCII control bytes GNU echoes into an execute-named-command query as
/// caret notation. Command and editing controls are handled before the query
/// text path; the measured set here is echoed rather than interpreted.
fn named_query_control_is_text(ch: char) -> bool {
    matches!(
        ch as u32,
        0x01 | 0x02
            | 0x04
            | 0x05
            | 0x06
            | 0x0b
            | 0x0c
            | 0x0e
            | 0x0f
            | 0x10
            | 0x12
            | 0x14
            | 0x18
            | 0x19
            | 0x1b
            | 0x1d
            | 0x1e
            | 0x1f
    )
}

/// Append query bytes, buffering an incomplete UTF-8 sequence until its
/// remaining bytes arrive. Editing controls are handled before this path;
/// only the measured caret-echoed controls stay in the command name. A quoted
/// byte bypasses that filter and is appended literally.
fn append_named_query_bytes(
    pending: &mut PendingNamedCommand,
    bytes: &[u8],
    keep_controls: bool,
) -> bool {
    fn push_chars(query: &mut String, text: &str, keep_controls: bool) -> bool {
        let before = query.len();
        query
            .extend(text.chars().filter(|ch| {
                keep_controls || !ch.is_control() || named_query_control_is_text(*ch)
            }));
        query.len() != before
    }

    let mut raw = std::mem::take(&mut pending.pending_bytes);
    raw.extend_from_slice(bytes);
    let mut consumed = 0;
    let mut changed = false;
    while consumed < raw.len() {
        let slice = &raw[consumed..];
        match std::str::from_utf8(slice) {
            Ok(text) => {
                changed |= push_chars(&mut pending.query, text, keep_controls);
                consumed = raw.len();
            }
            Err(error) => {
                let valid = error.valid_up_to();
                if valid > 0 {
                    let text = std::str::from_utf8(&slice[..valid]).expect("valid UTF-8 prefix");
                    changed |= push_chars(&mut pending.query, text, keep_controls);
                    consumed += valid;
                }
                match error.error_len() {
                    Some(len) => {
                        consumed += len;
                        // Keep the byte in the name as a replacement scalar:
                        // GNU does not silently drop it and dispatch a name
                        // that would have been valid without it.
                        changed |= push_chars(&mut pending.query, "\u{fffd}", keep_controls);
                    }
                    None => break,
                }
            }
        }
    }
    pending.pending_bytes.extend_from_slice(&raw[consumed..]);
    changed
}

/// Complete a query ending in an unfinished UTF-8 sequence before dispatch.
fn flush_named_query(pending: &mut PendingNamedCommand) {
    if !pending.pending_bytes.is_empty() {
        pending.pending_bytes.clear();
        pending.query.push('\u{fffd}');
    }
}

#[cfg(test)]
mod named_query_tests {
    use super::{append_named_query_bytes, flush_named_query};
    use crate::state::PendingNamedCommand;

    #[test]
    fn echoed_controls_stay_in_query_and_command_controls_are_dropped() {
        let mut pending = PendingNamedCommand::default();
        assert!(append_named_query_bytes(
            &mut pending,
            b"\x1b\x01\x06\x0f\x12\x19\x1d\x1e\x1fa",
            false
        ));
        assert_eq!(
            pending.query,
            "\u{1b}\u{1}\u{6}\u{f}\u{12}\u{19}\u{1d}\u{1e}\u{1f}a"
        );
        assert!(append_named_query_bytes(&mut pending, b"\x07b\x7fc", false));
        assert_eq!(
            pending.query,
            "\u{1b}\u{1}\u{6}\u{f}\u{12}\u{19}\u{1d}\u{1e}\u{1f}abc"
        );
    }

    #[test]
    fn invalid_query_bytes_survive_as_replacement_scalars() {
        let mut pending = PendingNamedCommand::default();
        assert!(append_named_query_bytes(
            &mut pending,
            b"\xffaccept-line",
            false
        ));
        assert_eq!(pending.query, "\u{fffd}accept-line");
        assert!(!append_named_query_bytes(&mut pending, &[0xe2], false));
        flush_named_query(&mut pending);
        assert_eq!(pending.query, "\u{fffd}accept-line\u{fffd}");
        assert!(pending.pending_bytes.is_empty());
    }

    #[test]
    fn quoted_controls_stay_in_query_and_fragmented_utf8_still_joins() {
        let mut pending = PendingNamedCommand::default();
        assert!(append_named_query_bytes(
            &mut pending,
            b"\x16\x15\x07\x0d\x7f",
            true
        ));
        assert_eq!(pending.query, "\u{16}\u{15}\u{7}\u{d}\u{7f}");

        assert!(!append_named_query_bytes(&mut pending, &[0xe2], true));
        assert!(!append_named_query_bytes(&mut pending, &[0x80], true));
        assert!(append_named_query_bytes(&mut pending, &[0x8b], true));
        assert_eq!(pending.query, "\u{16}\u{15}\u{7}\u{d}\u{7f}\u{200b}");
        assert!(pending.pending_bytes.is_empty());
    }

    #[test]
    fn fragmented_utf8_query_bytes_form_one_character() {
        let mut pending = PendingNamedCommand::default();
        assert!(!append_named_query_bytes(&mut pending, &[0xe2], false));
        assert!(!append_named_query_bytes(&mut pending, &[0x80], false));
        assert!(append_named_query_bytes(&mut pending, &[0x8b], false));
        assert_eq!(pending.query, "\u{200b}");
        assert!(pending.pending_bytes.is_empty());

        assert!(append_named_query_bytes(&mut pending, b"ab", false));
        assert_eq!(pending.query, "\u{200b}ab");
    }
}
