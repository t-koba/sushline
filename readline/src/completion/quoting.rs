use std::ops::Range;

use crate::state::EditorState;

#[derive(Clone, Debug)]
pub(crate) struct CompletionEdit {
    pub(crate) start: usize,
    pub(super) body_start: usize,
    pub(crate) end: usize,
    pub(crate) word_bytes: Vec<u8>,
    pub(crate) quote: Option<char>,
    pub(crate) found_quote: bool,
    pub(crate) quoted_ranges: Vec<Range<usize>>,
    pub(crate) quote_override: Option<(Option<char>, bool)>,
    pub(crate) ansi_c_quote: bool,
    pub(crate) line: Vec<u8>,
    pub(crate) point: usize,
    // Built-in lookup may use a reopened segment, while callbacks and the
    // replacement range continue to describe the entire original word.
    pub(super) filename_segment: Option<FilenameSegment>,
    pub(super) builtin_filename_completion: bool,
    #[cfg(windows)]
    pub(super) filename_prefix: Range<usize>,
    // Native bounds apply only after callbacks decline. Retain their original
    // word for quote hooks, whose returned spelling still replaces that word.
    #[cfg(windows)]
    pub(super) hook_word: Option<(usize, Vec<u8>, Option<char>)>,
}

#[derive(Clone, Debug)]
pub(super) struct FilenameSegment {
    pub(super) raw_start: usize,
    pub(super) word_bytes: Vec<u8>,
    pub(super) word_prefix: Vec<u8>,
}

impl CompletionEdit {
    pub(super) fn select_builtin_filename(
        &mut self,
        _context: &crate::completion::CompletionContext,
        segment: Option<FilenameSegment>,
    ) {
        #[cfg(windows)]
        if _context.word_start < self.start {
            self.hook_word = Some((self.start, self.word_bytes.clone(), self.quote));
            self.start = _context.word_start;
            self.body_start = self.filename_prefix.end;
            let (word, quote, found_quote) =
                dequote_completion_prefix(&self.line, self.filename_prefix.clone(), self.end, true);
            self.word_bytes = word;
            self.quote = quote;
            self.found_quote = found_quote;
            self.ansi_c_quote = self.line[self.body_start..self.end].starts_with(b"$'");
        }
        if let Some((quote, found_quote)) = self.quote_override {
            self.quote = quote;
            self.found_quote = found_quote;
        }
        self.filename_segment = segment;
        self.builtin_filename_completion = true;
    }

    pub(super) fn matching_word(&self) -> &[u8] {
        self.filename_segment
            .as_ref()
            .map_or(&self.word_bytes, |segment| &segment.word_bytes)
    }

    pub(super) fn has_initial_open_quote(&self) -> bool {
        if self.ansi_c_quote {
            return false;
        }
        let Some(quote) = self.quote.filter(|quote| matches!(quote, '\'' | '"')) else {
            return false;
        };
        let Some(raw) = self.line.get(self.body_start..self.end) else {
            return false;
        };
        let quote_byte = quote as u8;
        if raw.first() != Some(&quote_byte) {
            return false;
        }
        let Some(after_opening_quote) = self.line.get(self.body_start + 1..) else {
            return false;
        };
        let has_closing_quote = if quote == '"' {
            contains_unescaped_double_quote(after_opening_quote)
        } else {
            after_opening_quote.contains(&quote_byte)
        };
        !has_closing_quote
    }

    pub(super) fn reopened_filename_segment(&self) -> Option<FilenameSegment> {
        if self.ansi_c_quote {
            return None;
        }
        let raw = self.line.get(self.body_start..self.end)?;
        let (_, quote, opening, _) = dequote_completion_word_with_opening(raw, false);
        let opening = opening.filter(|opening| *opening > 0)?;
        if !matches!(quote, Some('\'' | '"')) || opening + 1 == raw.len() {
            return None;
        }
        let raw_start = self.body_start + opening;
        Some(FilenameSegment {
            raw_start,
            word_bytes: dequote_completion_word_bytes(&raw[opening..]).0,
            word_prefix: dequote_completion_prefix(
                &self.line,
                self.start..self.body_start,
                raw_start,
                false,
            )
            .0,
        })
    }
}

fn contains_unescaped_double_quote(bytes: &[u8]) -> bool {
    // An even run of backslashes leaves a following double quote unescaped.
    let mut preceding_backslashes = 0;
    for byte in bytes {
        if *byte == b'\\' {
            preceding_backslashes += 1;
        } else {
            if *byte == b'"' && preceding_backslashes % 2 == 0 {
                return true;
            }
            preceding_backslashes = 0;
        }
    }
    false
}

pub(super) fn retained_completion_prefix(
    line: &[u8],
    start: usize,
    special_prefixes: &[u8],
) -> Range<usize> {
    // A nonzero start is always immediately after an actual, unquoted break.
    let retain = start > 0 && special_prefixes.contains(&line[start - 1]);
    start - usize::from(retain)..start
}

pub(super) fn dequote_completion_prefix(
    line: &[u8],
    prefix: Range<usize>,
    end: usize,
    native_separators: bool,
) -> (Vec<u8>, Option<char>, bool) {
    let (mut word, quote, _, found_quote) =
        dequote_completion_word_with_opening(&line[prefix.end..end], native_separators);
    if !prefix.is_empty() {
        word.insert(0, line[prefix.start]);
    }
    (word, quote, found_quote)
}

pub(super) fn dequote_completion_word_bytes(raw: &[u8]) -> (Vec<u8>, Option<char>) {
    let (word, quote, _, _) = dequote_completion_word_with_opening(raw, false);
    (word, quote)
}

pub(crate) fn completion_quote_state(raw: &[u8]) -> (Option<char>, bool) {
    let (_, quote, _, found_quote) = dequote_completion_word_with_opening(raw, false);
    (quote, found_quote)
}

// Only built-in filename lookup opts into native separators. Application
// requests retain the generic shell-dequoted word on every platform.
pub(super) fn filename_completion_context(
    context: &crate::completion::CompletionContext,
    segment: Option<&FilenameSegment>,
    _edit: &CompletionEdit,
) -> crate::completion::CompletionContext {
    let mut context = context.clone();
    #[cfg(not(windows))]
    if let Some(segment) = segment {
        context.word_start = segment.raw_start;
        context.word = segment.word_bytes.clone();
    }
    #[cfg(windows)]
    {
        let prefix = segment.map_or_else(
            || _edit.filename_prefix.clone(),
            |segment| segment.raw_start..segment.raw_start,
        );
        context.word_start = prefix.start;
        context.word = dequote_completion_prefix(&context.line, prefix, context.word_end, true).0;
    }
    context
}

// Use the same unquoted escape policy for native bounds and dequoting: a
// separator before another separator is literal, so the latter can escape a
// component's leading space or metacharacter. Never opt the global scanner in.
pub(super) fn native_filename_escape(next: u8) -> bool {
    next.is_ascii_whitespace() || b"\"'`$!&|;<>()[]{}*?~#".contains(&next)
}

fn dequote_completion_word_with_opening(
    raw: &[u8],
    native_separators: bool,
) -> (Vec<u8>, Option<char>, Option<usize>, bool) {
    let ansi_c_quote = raw.starts_with(b"$'");
    let mut found_quote = ansi_c_quote;
    let mut idx = if ansi_c_quote { 2 } else { 0 };
    // A plain single- or double-quoted word can continue through unquoted escaped bytes
    // and reopened quotes. Its quote at point, not its first delimiter, governs
    // both filename requoting and decoding the right-hand suffix.
    let track_quote_transitions = matches!(raw.first().copied(), Some(b'\'' | b'"'));
    let mut quote = if ansi_c_quote {
        Some('\'')
    } else {
        match raw.first().copied() {
            Some(b'\'') => {
                idx = 1;
                found_quote = true;
                Some('\'')
            }
            Some(b'"') => {
                idx = 1;
                found_quote = true;
                Some('"')
            }
            _ => None,
        }
    };
    let mut opening = quote.map(|_| 0);
    let mut out = Vec::with_capacity(raw.len().saturating_sub(idx));
    let mut escaped = false;
    while let Some(byte) = raw.get(idx).copied() {
        idx += 1;
        if escaped {
            out.push(byte);
            escaped = false;
            continue;
        }
        if byte == b'\\' && quote != Some('\'') {
            if quote == Some('"') {
                match raw.get(idx).copied() {
                    Some(b'$' | b'`' | b'"' | b'\\') => escaped = true,
                    Some(b'\n') => idx += 1,
                    Some(_) | None => out.push(b'\\'),
                }
            } else if native_separators
                && raw
                    .get(idx)
                    .is_none_or(|&next| !native_filename_escape(next))
            {
                // Ordinary component bytes and consecutive separators (UNC
                // included) are literal; shell whitespace/metacharacters
                // still accept an intentional backslash escape.
                out.push(b'\\');
            } else {
                escaped = true;
            }
            continue;
        }
        if quote == Some(byte as char) {
            if track_quote_transitions {
                quote = None;
                opening = None;
            }
            continue;
        }
        if track_quote_transitions && quote.is_none() && matches!(byte, b'\'' | b'"') {
            quote = Some(byte as char);
            opening = Some(idx - 1);
            found_quote = true;
            continue;
        }
        if !ansi_c_quote && quote.is_none() && matches!(byte, b'\'' | b'"') {
            found_quote = true;
        }
        out.push(byte);
    }
    // A pending unquoted escape after a quoted segment has no filename
    // byte yet. In particular, point between the backslash and apostrophe must
    // still match candidates for the decoded prefix, not a literal backslash.
    if escaped && !track_quote_transitions {
        out.push(b'\\');
    }
    (out, quote, opening, found_quote)
}
pub(super) fn quote_filename_bytes(
    bytes: &[u8],
    escape_leading_tilde: bool,
    escape_leading_hash: bool,
    single_quote_line_feeds: bool,
) -> Vec<u8> {
    quote_filename_bytes_with_separators(
        bytes,
        escape_leading_tilde,
        escape_leading_hash,
        single_quote_line_feeds,
        false,
        b"",
    )
}

// Native separators are literal only in unquoted built-in Windows filenames.
// Keep all other shell escaping shared with generic filename quoting.
pub(super) fn quote_filename_bytes_with_separators(
    bytes: &[u8],
    escape_leading_tilde: bool,
    escape_leading_hash: bool,
    single_quote_line_feeds: bool,
    native_separators: bool,
    extra_escaped_bytes: &[u8],
) -> Vec<u8> {
    if single_quote_line_feeds && bytes.contains(&b'\n') {
        return quote_single_quoted_bytes(bytes);
    }
    let mut out = Vec::with_capacity(bytes.len());
    let escape_closing_brackets = bytes.contains(&b'[');
    let escape_brace_expansion = bytes.contains(&b'{');
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(
            byte,
            b' ' | b'\t'
                | b'\n'
                | b'\''
                | b'"'
                | b'$'
                | b'`'
                | b'!'
                | b'&'
                | b'|'
                | b';'
                | b'<'
                | b'>'
                | b'('
                | b')'
                | b'['
                | b'{'
                | b'*'
                | b'?'
        ) || (*byte == b'\\' && !native_separators)
            || (*byte == b']' && escape_closing_brackets)
            || (escape_brace_expansion && matches!(*byte, b'}' | b','))
            || (index == 0
                && ((*byte == b'~' && escape_leading_tilde)
                    || (*byte == b'#' && escape_leading_hash)))
            || extra_escaped_bytes.contains(byte)
        {
            out.push(b'\\');
        }
        out.push(*byte);
    }
    out
}

pub(super) fn skip_completed_suffix_bytes(replacement: &[u8], suffix: &[u8]) -> Vec<u8> {
    let overlap = completed_suffix_overlap_len(replacement, suffix);
    replacement[..replacement.len().saturating_sub(overlap)].to_vec()
}

pub(super) fn completed_suffix_overlap_len(replacement: &[u8], suffix: &[u8]) -> usize {
    (1..=suffix.len())
        .rev()
        .find(|count| replacement.ends_with(&suffix[..*count]))
        .unwrap_or(0)
}

// Only skip text at the cursor when it matches the candidate's remaining prefix.
pub(super) fn completion_suffix_overlap_len(completion: &[u8], suffix: &[u8]) -> usize {
    completion
        .iter()
        .zip(suffix)
        .take_while(|(completion_byte, suffix_byte)| completion_byte == suffix_byte)
        .count()
}

pub(super) fn completion_suffix_bytes(edit: &CompletionEdit, state: &EditorState) -> Vec<u8> {
    completion_suffix_bytes_at(edit.end, state)
}

pub(super) fn completion_suffix_bytes_at(end: usize, state: &EditorState) -> Vec<u8> {
    state
        .buffer
        .as_bytes()
        .get(end..)
        .unwrap_or_default()
        .iter()
        .copied()
        .take_while(|byte| !byte.is_ascii_whitespace())
        .collect::<Vec<_>>()
}

pub(super) fn insert_disabled_completion_key(state: &mut EditorState, key: &[u8]) -> bool {
    if key == b"\t" {
        state.buffer.insert_char('\t');
        return true;
    }
    let Ok(text) = std::str::from_utf8(key) else {
        return false;
    };
    let mut inserted = false;
    for ch in text.chars().filter(|ch| !ch.is_control()) {
        state.buffer.insert_char(ch);
        inserted = true;
    }
    inserted
}

pub(super) fn quote_single_quoted_bytes(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len() + 2);
    out.push(b'\'');
    for byte in value {
        if *byte == b'\'' {
            out.extend_from_slice(b"'\\''");
        } else {
            out.push(*byte);
        }
    }
    out.push(b'\'');
    out
}

// Bash PTY probes use `$'…'` spelling and leave backslashes raw; apostrophes
// use the same shell quote-concatenation form as ordinary single quotes.
pub(super) fn quote_ansi_c_quoted_filename_bytes(value: &[u8]) -> Vec<u8> {
    let quoted = quote_single_quoted_bytes(value);
    let mut out = Vec::with_capacity(quoted.len() + 1);
    out.push(b'$');
    out.extend_from_slice(&quoted);
    out
}

pub(super) fn quote_double_quoted_bytes(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len() + 2);
    out.push(b'"');
    for byte in value {
        if matches!(*byte, b'"' | b'\\' | b'$' | b'`') {
            out.push(b'\\');
        }
        out.push(*byte);
    }
    out.push(b'"');
    out
}

// Bash filename completion leaves `$` and backtick bytes raw in double quotes.
pub(super) fn quote_double_quoted_filename_bytes(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len() + 2);
    out.push(b'"');
    for byte in value {
        if matches!(*byte, b'"' | b'\\') {
            out.push(b'\\');
        }
        out.push(*byte);
    }
    out.push(b'"');
    out
}

#[cfg(test)]
mod tests {
    use super::{
        dequote_completion_word_bytes, quote_double_quoted_filename_bytes, quote_filename_bytes,
    };

    use crate::buffer::CompletionWordStartScan;

    /// Drive the shared production scan with the native escape policy, the
    /// same pairing the Windows filename bound uses; synchronous probes stand
    /// in for hook batches that report no edit.
    fn native_word_start(
        line: &[u8],
        end: usize,
        break_chars: &[u8],
        quote_chars: Option<&[u8]>,
        is_quoted: &mut impl FnMut(&[u8], usize) -> bool,
    ) -> usize {
        let mut scan = CompletionWordStartScan::new(
            line,
            end,
            break_chars,
            quote_chars,
            super::native_filename_escape,
        );
        while let Some(probe) = scan.next_break() {
            scan.observe_break(probe, is_quoted(line, probe));
        }
        scan.start()
    }

    /// Drive the shared production scan with the ordinary shell escape policy.
    fn generic_word_start(
        line: &[u8],
        end: usize,
        break_chars: &[u8],
        quote_chars: Option<&[u8]>,
        is_quoted: &mut impl FnMut(&[u8], usize) -> bool,
    ) -> usize {
        let mut scan = CompletionWordStartScan::new(line, end, break_chars, quote_chars, |_| true);
        while let Some(probe) = scan.next_break() {
            scan.observe_break(probe, is_quoted(line, probe));
        }
        scan.start()
    }

    #[test]
    fn native_filename_bounds_honor_application_quoted_breaks() {
        let line = b"run pre^ fix";
        let mut is_caret_quoted = |raw: &[u8], byte_index: usize| {
            assert_eq!(raw, line);
            raw.get(byte_index) == Some(&b' ') && byte_index > 0 && raw[byte_index - 1] == b'^'
        };
        assert_eq!(
            native_word_start(line, line.len(), b" ", None, &mut is_caret_quoted,),
            4
        );
        assert_eq!(
            native_word_start(line, line.len(), b" ", None, &mut |_, _| false,),
            9
        );
    }

    #[test]
    fn native_filename_bounds_cover_escaped_separators() {
        // Same fixtures as the Windows bound below: a backslash before a
        // separator is literal under the native policy, so the native bound
        // stays at the first break while the generic bound splits later.
        for (raw, expected) in [
            (
                br"run C:\dir\\ space\\child".as_slice(),
                br"C:\dir\ space\\child".as_slice(),
            ),
            (br"run C:\dir\\&break\child", br"C:\dir\&break\child"),
        ] {
            assert_eq!(
                native_word_start(raw, raw.len(), b" \t\n&", None, &mut |_, _| false),
                4
            );
            assert!(
                generic_word_start(raw, raw.len(), b" \t\n&", None, &mut |_, _| false) > 4,
                "fixture must split under generic bounds"
            );
            assert_eq!(
                super::dequote_completion_word_with_opening(&raw[4..], true).0,
                expected
            );
        }
    }

    #[test]
    fn native_filename_dequoting_preserves_separators_but_not_shell_escapes() {
        for (raw, expected) in [
            (br"C:\temp\rep".as_slice(), br"C:\temp\rep".as_slice()),
            (br"\\server\share\\rep", br"\\server\share\\rep"),
            (br"C:\temp\report\ file", br"C:\temp\report file"),
            (br"C:\temp\report\[x\]", br"C:\temp\report[x]"),
            (br"C:\temp\", br"C:\temp\"),
        ] {
            assert_eq!(
                super::dequote_completion_word_with_opening(raw, true).0,
                expected
            );
        }
        // Native lookup must not change the generic application request word.
        assert_eq!(
            dequote_completion_word_bytes(br"C:\temp\rep").0,
            b"C:temprep"
        );
        // Quoted shell escape rules are unchanged even for native lookup.
        for raw in [br#""C:\temp\\rep""#.as_slice(), br"'C:\temp\rep'"] {
            assert_eq!(
                super::dequote_completion_word_with_opening(raw, true).0,
                dequote_completion_word_bytes(raw).0,
            );
        }
    }

    /// Assemble what the batched production builder computes, with synchronous
    /// probes standing in for hook batches that report no edit. Both bounds
    /// drive the shared scan, so this exercises the production scanner.
    #[cfg(windows)]
    fn windows_test_edit(
        raw: &[u8],
        break_chars: &[u8],
        quote_chars: Option<&[u8]>,
        special_prefixes: &[u8],
        is_quoted: &mut impl FnMut(&[u8], usize) -> bool,
    ) -> super::CompletionEdit {
        let end = raw.len();
        let body_start = generic_word_start(raw, end, break_chars, quote_chars, &mut *is_quoted);
        let native_start = native_word_start(raw, end, break_chars, quote_chars, &mut *is_quoted);
        let prefix = super::retained_completion_prefix(raw, body_start, special_prefixes);
        let (word_bytes, quote, found_quote) =
            super::dequote_completion_prefix(raw, prefix.clone(), end, false);
        super::CompletionEdit {
            start: prefix.start,
            body_start,
            end,
            word_bytes,
            quote,
            found_quote,
            quoted_ranges: Vec::new(),
            quote_override: None,
            ansi_c_quote: raw[body_start..end].starts_with(b"$'"),
            line: raw.to_vec(),
            point: end,
            filename_segment: None,
            builtin_filename_completion: false,
            filename_prefix: super::retained_completion_prefix(raw, native_start, special_prefixes),
            hook_word: None,
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_honor_application_completion_boundaries() {
        use crate::completion::{CompletionContext, CompletionType};

        let raw = br"run @^C:\dir two^~ fix";
        let mut is_tilde_quoted = |line: &[u8], byte_index: usize| {
            assert_eq!(line, raw);
            raw.get(byte_index) == Some(&b' ') && byte_index > 0 && line[byte_index - 1] == b'~'
        };
        let edit = windows_test_edit(raw, b" @", Some(b"^"), b"@", &mut is_tilde_quoted);
        let context = CompletionContext {
            line: raw.to_vec(),
            point: raw.len(),
            word_start: edit.start,
            word_end: edit.end,
            word: edit.word_bytes.clone(),
            quote_character: edit.quote,
            found_quote: edit.found_quote,
            quoted_ranges: edit.quoted_ranges.clone(),
            key: b"\t".to_vec(),
            completion_type: CompletionType::Complete,
        };

        let native = super::filename_completion_context(&context, None, &edit);
        assert_eq!(native.word_start, 4);
        assert_eq!(native.word, br"@^C:\dir two^~ fix");
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_bounds_keep_escaped_leading_component_bytes() {
        use crate::completion::{CompletionContext, CompletionType};
        for (raw, expected) in [
            (
                br"run C:\dir\\ space\\child".as_slice(),
                br"C:\dir\ space\\child".as_slice(),
            ),
            (br"run C:\dir\\&break\child", br"C:\dir\&break\child"),
        ] {
            let mut edit = windows_test_edit(raw, b" \t\n&", None, b"", &mut |_, _| false);
            let generic_start = edit.start;
            assert!(generic_start > 4, "fixture must split under generic bounds");
            let context = CompletionContext {
                line: raw.to_vec(),
                point: raw.len(),
                word_start: edit.start,
                word_end: edit.end,
                word: edit.word_bytes.clone(),
                quote_character: edit.quote,
                found_quote: edit.found_quote,
                quoted_ranges: edit.quoted_ranges.clone(),
                key: b"\t".to_vec(),
                completion_type: CompletionType::Complete,
            };
            let native = super::filename_completion_context(&context, None, &edit);
            assert_eq!(native.word_start, 4);
            assert_eq!(native.word, expected);
            edit.select_builtin_filename(&native, None);
            assert_eq!(edit.start, 4);
            assert_eq!(edit.matching_word(), expected);
            let (start, word, quote) = edit.hook_word.unwrap();
            assert_eq!(start, generic_start);
            assert_eq!(word, context.word);
            assert_eq!(quote, None);
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_unc_prefix_round_trips_with_shell_escapes() {
        for (value, expected) in [
            (
                br"\\server\share\dir\".as_slice(),
                br"\\server\share\dir\".as_slice(),
            ),
            (
                br"\\server\share\dir name[x]\child&file",
                br"\\server\share\dir\ name\[x\]\child\&file",
            ),
        ] {
            let mut word = value.to_vec();
            for _ in 0..2 {
                let quoted =
                    super::quote_filename_bytes_with_separators(&word, true, true, true, true, b"");
                assert_eq!(quoted, expected);
                word = super::dequote_completion_word_with_opening(&quoted, true).0;
                assert_eq!(word, value);
            }
        }
        // Generic/application filenames still escape each backslash.
        assert_eq!(
            quote_filename_bytes(br"\\server\share", true, true, true),
            br"\\\\server\\share",
        );
    }

    #[test]
    fn filename_quoting_uses_single_quotes_for_line_feeds() {
        assert_eq!(
            quote_filename_bytes(b"safe-lf\nitem", true, false, true),
            b"'safe-lf\nitem'",
        );
        assert_eq!(
            quote_filename_bytes(b"~/safe-lf\nitem", false, false, false),
            b"~/safe-lf\\\nitem",
        );
    }

    #[test]
    fn filename_quoting_escapes_only_a_shell_comment_leading_hash_when_requested() {
        assert_eq!(
            quote_filename_bytes(b"#safe-item", false, true, true),
            b"\\#safe-item"
        );
        assert_eq!(
            quote_filename_bytes(b"#safe-item", false, false, true),
            b"#safe-item"
        );
        assert_eq!(
            quote_filename_bytes(b"safe-#item", false, true, true),
            b"safe-#item"
        );
    }

    #[test]
    fn double_quoted_filename_quoting_leaves_dollar_and_backtick_unescaped() {
        assert_eq!(
            quote_double_quoted_filename_bytes(b"$`\"\\"),
            b"\"$`\\\"\\\\\""
        );
    }

    #[test]
    fn filename_quoting_escapes_close_brackets_only_with_open_brackets() {
        assert_eq!(
            quote_filename_bytes(b"safe-right]item", false, false, true),
            b"safe-right]item"
        );
        assert_eq!(
            quote_filename_bytes(b"safe-set[abc]", false, false, true),
            b"safe-set\\[abc\\]"
        );
        assert_eq!(
            quote_filename_bytes(b"safe-rev]open[", false, false, true),
            b"safe-rev\\]open\\["
        );
    }

    #[test]
    fn filename_quoting_escapes_brace_closers_and_commas_with_open_braces() {
        assert_eq!(
            quote_filename_bytes(b"safe-right}item", false, false, true),
            b"safe-right}item"
        );
        assert_eq!(
            quote_filename_bytes(b"safe-a,b", false, false, true),
            b"safe-a,b"
        );
        assert_eq!(
            quote_filename_bytes(b"safe-pair{a,b}", false, false, true),
            b"safe-pair\\{a\\,b\\}"
        );
        assert_eq!(
            quote_filename_bytes(b"safe-open{a,b", false, false, true),
            b"safe-open\\{a\\,b"
        );
        assert_eq!(
            quote_filename_bytes(b"safe-rev}a,b{", false, false, true),
            b"safe-rev\\}a\\,b\\{"
        );
    }

    #[test]
    fn filename_quoting_escapes_only_a_leading_tilde() {
        assert_eq!(quote_filename_bytes(b"~", true, false, true), b"\\~");
        assert_eq!(
            quote_filename_bytes(b"~Alpha", true, false, true),
            b"\\~Alpha"
        );
        assert_eq!(
            quote_filename_bytes(b"alpha~beta", true, false, true),
            b"alpha~beta"
        );
        assert_eq!(
            quote_filename_bytes(b"alpha/~beta", true, false, true),
            b"alpha/~beta"
        );
        assert_eq!(
            quote_filename_bytes(b"~user/", false, false, true),
            b"~user/"
        );
    }

    #[test]
    fn single_quoted_words_decode_concatenated_segments_and_track_quote_at_point() {
        for (raw, expected, quote) in [
            (b"'safe".as_slice(), b"safe".as_slice(), Some('\'')),
            (b"'safe'".as_slice(), b"safe".as_slice(), None),
            (br"'safe'\".as_slice(), b"safe".as_slice(), None),
            (br"'safe'\'''\".as_slice(), b"safe'".as_slice(), None),
            (br"'safe'\''".as_slice(), b"safe'".as_slice(), Some('\'')),
            (br"'safe'\'''".as_slice(), b"safe'".as_slice(), None),
            (
                br"'safe'\'''\''".as_slice(),
                b"safe''".as_slice(),
                Some('\''),
            ),
        ] {
            assert_eq!(
                dequote_completion_word_bytes(raw),
                (expected.to_vec(), quote)
            );
        }
        // A backslash inside the single-quoted segment is still literal.
        assert_eq!(
            dequote_completion_word_bytes(br"'safe\name"),
            (br"safe\name".to_vec(), Some('\'')),
        );
    }

    #[test]
    fn double_quotes_only_dequote_bash_escapable_bytes() {
        assert_eq!(
            dequote_completion_word_bytes(b"\"\\~/Al"),
            (b"\\~/Al".to_vec(), Some('"')),
        );
        assert_eq!(
            dequote_completion_word_bytes(b"\"\\x"),
            (b"\\x".to_vec(), Some('"')),
        );
        for (raw, expected) in [
            (b"\"\\$".as_slice(), b"$".as_slice()),
            (b"\"\\`".as_slice(), b"`".as_slice()),
            (b"\"\\\"".as_slice(), b"\"".as_slice()),
            (b"\"\\\\".as_slice(), b"\\".as_slice()),
            (b"\"\\\n".as_slice(), b"".as_slice()),
        ] {
            assert_eq!(
                dequote_completion_word_bytes(raw),
                (expected.to_vec(), Some('"'))
            );
        }
        assert_eq!(
            dequote_completion_word_bytes(b"$'safe-prefix"),
            (b"safe-prefix".to_vec(), Some('\'')),
        );
    }
}
