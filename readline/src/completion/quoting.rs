use std::borrow::Cow;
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
    pub(super) fn original_word(&self) -> &[u8] {
        self.line.get(self.start..self.end).unwrap_or_default()
    }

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
        if !matches!(raw.first(), Some(b'\'' | b'"')) {
            return None;
        }
        let (quote, opening, _) = scan_completion_word(raw, false, |_| {});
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
    unescaped_quote_index(bytes, b'"').is_some()
}

// An even run of backslashes leaves the following delimiter unescaped.
pub(super) fn unescaped_quote_index(bytes: &[u8], quote: u8) -> Option<usize> {
    let mut preceding_backslashes = 0;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\\' {
            preceding_backslashes += 1;
        } else {
            if *byte == quote && preceding_backslashes % 2 == 0 {
                return Some(index);
            }
            preceding_backslashes = 0;
        }
    }
    None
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
    let mut word = Vec::with_capacity(end - prefix.start);
    if !prefix.is_empty() {
        word.push(line[prefix.start]);
    }
    let (quote, _, found_quote) =
        scan_completion_word(&line[prefix.end..end], native_separators, |byte| {
            word.push(byte)
        });
    (word, quote, found_quote)
}

fn dequote_completion_word_bytes(raw: &[u8]) -> (Vec<u8>, Option<char>) {
    let (word, quote, _) = dequote_completion_prefix(raw, 0..0, raw.len(), false);
    (word, quote)
}

pub(crate) fn completion_quote_state(raw: &[u8]) -> (Option<char>, bool) {
    let (quote, _, found_quote) = scan_completion_word(raw, false, |_| {});
    (quote, found_quote)
}

// Only built-in filename lookup opts into native separators. Application
// requests retain the generic shell-dequoted word on every platform.
pub(super) fn filename_completion_context<'a>(
    context: &'a crate::completion::CompletionContext,
    segment: Option<&FilenameSegment>,
    edit: &CompletionEdit,
) -> Cow<'a, crate::completion::CompletionContext> {
    #[cfg(not(windows))]
    let (start, word): (_, Cow<'_, [u8]>) = match segment {
        Some(segment) => (segment.raw_start, Cow::Borrowed(&segment.word_bytes)),
        None => (edit.start, Cow::Borrowed(&edit.word_bytes)),
    };
    #[cfg(windows)]
    let (start, word) = {
        let prefix = segment.map_or_else(
            || edit.filename_prefix.clone(),
            |segment| segment.raw_start..segment.raw_start,
        );
        (
            prefix.start,
            Cow::<'_, [u8]>::Owned(
                dequote_completion_prefix(&context.line, prefix, context.word_end, true).0,
            ),
        )
    };
    if start == context.word_start && word.as_ref() == context.word {
        return Cow::Borrowed(context);
    }
    Cow::Owned(crate::completion::CompletionContext {
        word_start: start,
        word: word.into_owned(),
        ..context.clone()
    })
}

// Use the same unquoted escape policy for native bounds and dequoting: a
// separator before another separator is literal, so the latter can escape a
// component's leading space or metacharacter. Never opt the global scanner in.
pub(super) fn native_filename_escape(next: u8) -> bool {
    next.is_ascii_whitespace() || b"\"'`$!&|;<>()[]{}*?~#".contains(&next)
}

fn scan_completion_word(
    raw: &[u8],
    native_separators: bool,
    mut emit: impl FnMut(u8),
) -> (Option<char>, Option<usize>, bool) {
    // Only an ordinary leading quote permits closing and reopening segments.
    let (mut quote, mut idx, track_quote_transitions) = match raw {
        [b'$', b'\'', ..] => (Some('\''), 2, false),
        [first @ (b'\'' | b'"'), ..] => (Some(*first as char), 1, true),
        _ => (None, 0, false),
    };
    let mut found_quote = quote.is_some();
    let mut opening = quote.map(|_| 0);
    let mut escaped = false;
    while let Some(byte) = raw.get(idx).copied() {
        idx += 1;
        if escaped {
            emit(byte);
            escaped = false;
            continue;
        }
        if byte == b'\\' && quote != Some('\'') {
            if quote == Some('"') {
                match raw.get(idx).copied() {
                    Some(b'$' | b'`' | b'"' | b'\\') => escaped = true,
                    Some(b'\n') => idx += 1,
                    Some(_) | None => emit(b'\\'),
                }
            } else if native_separators
                && raw
                    .get(idx)
                    .is_none_or(|&next| !native_filename_escape(next))
            {
                // Ordinary component bytes and consecutive separators (UNC
                // included) are literal; shell whitespace/metacharacters
                // still accept an intentional backslash escape.
                emit(b'\\');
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
        if quote.is_none() && matches!(byte, b'\'' | b'"') {
            found_quote = true;
        }
        emit(byte);
    }
    // A pending unquoted escape after a quoted segment has no filename
    // byte yet. In particular, point between the backslash and apostrophe must
    // still match candidates for the decoded prefix, not a literal backslash.
    if escaped && !track_quote_transitions {
        emit(b'\\');
    }
    (quote, opening, found_quote)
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
            // Native mode escapes `{` itself, so `,` needs no escape and
            // cannot be mistaken for a native path separator on dequoting.
            || (escape_brace_expansion && (*byte == b'}' || (!native_separators && *byte == b',')))
            // The native dequoter treats a backslash before these bytes as a
            // shell escape. Add one after a path separator so both survive.
            || (native_separators
                && index > 0
                && bytes[index - 1] == b'\\'
                && native_filename_escape(*byte))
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

pub(super) fn completed_suffix_overlap_len(replacement: &[u8], suffix: &[u8]) -> usize {
    (1..=suffix.len().min(replacement.len()))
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

pub(super) fn completion_suffix(raw: &[u8]) -> &[u8] {
    raw.split(u8::is_ascii_whitespace)
        .next()
        .unwrap_or_default()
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

// Bash filename completion leaves `$` and backtick bytes raw in double quotes.
pub(super) fn quote_double_quoted_bytes(value: &[u8], filename: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len() + 2);
    out.push(b'"');
    for byte in value {
        if matches!(*byte, b'"' | b'\\') || (!filename && matches!(*byte, b'$' | b'`')) {
            out.push(b'\\');
        }
        out.push(*byte);
    }
    out.push(b'"');
    out
}

#[cfg(test)]
mod tests {
    use super::{dequote_completion_word_bytes, quote_double_quoted_bytes, quote_filename_bytes};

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
                super::dequote_completion_prefix(raw, 4..4, raw.len(), true).0,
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
                super::dequote_completion_prefix(raw, 0..0, raw.len(), true).0,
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
                super::dequote_completion_prefix(raw, 0..0, raw.len(), true).0,
                dequote_completion_word_bytes(raw).0,
            );
        }
    }

    #[test]
    fn native_windows_paths_round_trip_with_shell_escapes() {
        for (value, expected) in [
            (
                br"\\server\share\dir\".as_slice(),
                br"\\server\share\dir\".as_slice(),
            ),
            (
                br"\\server\share\dir name[x]\child&file",
                br"\\server\share\dir\ name\[x\]\child\&file",
            ),
            (br"C:\dir\]a\}b\~c\#d", br"C:\dir\\]a\\}b\\~c\\#d"),
            (br"C:\dir\{a,b}", br"C:\dir\\{a,b\}"),
        ] {
            let mut word = value.to_vec();
            for _ in 0..2 {
                let quoted =
                    super::quote_filename_bytes_with_separators(&word, true, true, true, true, b"");
                assert_eq!(quoted, expected);
                word = super::dequote_completion_prefix(&quoted, 0..0, quoted.len(), true).0;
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
            quote_double_quoted_bytes(b"$`\"\\", true),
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
