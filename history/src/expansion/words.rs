use super::{HistoryExpansionPolicy, join_words};

/// Iterate over borrowed history words, retaining quotes, escapes and operators.
/// Use [`history_tokenize`] to own every word or [`history_arg_extract`] to
/// copy only a selected argument or range.
pub fn command_words<'a>(
    line: &'a [u8],
    policy: &HistoryExpansionPolicy,
) -> impl Iterator<Item = &'a [u8]> {
    command_word_spans(line, policy).map(|(start, end)| &line[start..end])
}

/// Collect the words from [`command_words`] as owned byte strings.
pub fn history_tokenize(line: &[u8], policy: &HistoryExpansionPolicy) -> Vec<Vec<u8>> {
    command_words(line, policy).map(<[u8]>::to_vec).collect()
}

/// A numeric word position or an explicit selector for the final word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryWordIndex {
    /// A zero-based numeric word index. Every integer, including 36, is numeric.
    Index(usize),
    /// The final word, selected separately from numeric indices.
    Last,
}

impl From<usize> for HistoryWordIndex {
    fn from(index: usize) -> Self {
        Self::Index(index)
    }
}

/// Extract an inclusive zero-based word range from a history line.
///
/// The first word has index zero. Use [`HistoryWordIndex::Last`] to select the
/// final word; unlike GNU History's C API, numeric index 36 is not overloaded
/// as a sentinel. A reversed resolved range returns an empty vector; an
/// out-of-range endpoint returns `None`.
pub fn history_arg_extract(
    first: impl Into<HistoryWordIndex>,
    last: impl Into<HistoryWordIndex>,
    line: &[u8],
    policy: &HistoryExpansionPolicy,
) -> Option<Vec<u8>> {
    use HistoryWordIndex::{Index, Last};
    let mut words = command_words(line, policy);
    match (first.into(), last.into()) {
        (Last, Last) => Some(words.last()?.to_vec()),
        (Last, Index(end)) => {
            let word = words.nth(end)?;
            Some(if words.next().is_none() {
                word.to_vec()
            } else {
                Vec::new()
            })
        }
        (Index(start), Last) => {
            let first = words.nth(start)?;
            Some(join_words(std::iter::once(first).chain(words)))
        }
        (Index(start), Index(end)) => {
            let first = words.nth(start)?;
            if end < start {
                return Some(Vec::new());
            }
            let mut result = first.to_vec();
            for _ in start..end {
                result.push(b' ');
                result.extend_from_slice(words.next()?);
            }
            Some(result)
        }
    }
}

pub(super) fn command_word_spans(
    line: &[u8],
    policy: &HistoryExpansionPolicy,
) -> impl Iterator<Item = (usize, usize)> {
    let mut idx = 0;
    std::iter::from_fn(move || {
        // CR, form feed and vertical tab remain word bytes.
        while matches!(line.get(idx), Some(b' ' | b'\t' | b'\n')) {
            idx += 1;
        }
        if idx == line.len() {
            return None;
        }
        let start = idx;
        idx = command_word_end(line, policy, start);
        Some((start, idx))
    })
}

fn command_word_end(line: &[u8], policy: &HistoryExpansionPolicy, start: usize) -> usize {
    let mut quote = None;
    let mut escape = false;
    let mut idx = start;
    while let Some(byte) = line.get(idx).copied() {
        if escape {
            escape = false;
            idx += 1;
            continue;
        }
        if byte == b'\\' && quote != Some(b'\'') {
            escape = true;
            idx += 1;
            continue;
        }
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
            idx += 1;
            continue;
        }
        if byte == b'$' && matches!(line.get(idx + 1), Some(b'\'' | b'"')) {
            quote = line.get(idx + 1).copied();
            idx += 2;
            continue;
        }
        if matches!(byte, b'@' | b'!' | b'?' | b'+' | b'*') && line.get(idx + 1) == Some(&b'(') {
            // GNU History 8.3 keeps the five extended-glob-shaped prefixes
            // and their balanced parenthesized word together during tokenization.
            idx = paired_group_end(line, idx + 2, b'(', b')');
            continue;
        }
        if byte == b'$' && line.get(idx + 1) == Some(&b'(') {
            idx = command_substitution_end(line, idx);
            continue;
        }
        if matches!(byte, b'<' | b'>') && line.get(idx + 1) == Some(&b'(') {
            idx = paired_group_end(line, idx + 2, b'(', b')');
            continue;
        }
        if byte == b'`' {
            idx = backtick_group_end(line, idx);
            continue;
        }
        if matches!(byte, b'\'' | b'"') {
            quote = Some(byte);
            idx += 1;
            continue;
        }
        if matches!(byte, b' ' | b'\t' | b'\n') {
            return idx;
        }
        if policy.word_delimiters.contains(&byte) {
            if line[start..idx].iter().all(u8::is_ascii_digit)
                && let Some(len) = history_redirection_word_len(line, start)
            {
                return start + len;
            }
            if idx != start {
                return idx;
            }
            let operator_len = shell_operator_len(line, idx);
            if operator_len > 0 {
                return idx + operator_len;
            }
            // A configured non-operator delimiter starts a field containing
            // every contiguous configured delimiter byte. Operators,
            // redirections, and whitespace join this run when configured;
            // field-entry operator/redirection handling above remains special.
            let mut end = idx + 1;
            while line
                .get(end)
                .is_some_and(|next| policy.word_delimiters.contains(next))
            {
                end += 1;
            }
            return end;
        }
        idx += 1;
    }
    line.len()
}

fn history_redirection_word_len(line: &[u8], idx: usize) -> Option<usize> {
    let mut cursor = idx;
    while line.get(cursor).is_some_and(u8::is_ascii_digit) {
        cursor += 1;
    }
    let operator_start = cursor;
    let first = line.get(cursor).copied()?;
    if !matches!(first, b'<' | b'>') {
        return None;
    }
    cursor += 1;
    let mut here_string = false;
    if line.get(cursor) == Some(&first) {
        cursor += 1;
        // Here-strings use three `<` bytes; keep the full operator together
        // with either a bare word or an IO-number prefix.
        if first == b'<' && line.get(cursor) == Some(&b'<') {
            cursor += 1;
            here_string = true;
        }
    }
    if !here_string && line.get(cursor) == Some(&b'&') {
        cursor += 1;
        while line.get(cursor).is_some_and(u8::is_ascii_digit) {
            cursor += 1;
        }
    }
    (cursor > operator_start + 1 || operator_start > idx).then_some(cursor - idx)
}

fn shell_operator_len(line: &[u8], idx: usize) -> usize {
    const OPERATORS: &[&[u8]] = &[
        b"<<<", b"<<-", b"&&", b"||", b";;", b"<<", b">>", b"<&", b">&", b">|", b"&>",
    ];
    for operator in OPERATORS {
        if line[idx..].starts_with(operator) {
            return operator.len();
        }
    }
    matches!(
        line.get(idx),
        Some(b'|' | b'&' | b';' | b'<' | b'>' | b'(' | b')')
    ) as usize
}

fn command_substitution_end(line: &[u8], idx: usize) -> usize {
    // GNU History scans `$()` as a nested delimiter: quotes do not shield
    // parentheses until the group closes, but backslash still quotes one byte.
    let mut depth = 1usize;
    let mut escape = false;
    let mut cursor = idx + 2;
    while let Some(byte) = line.get(cursor).copied() {
        if escape {
            escape = false;
            cursor += 1;
            continue;
        }
        if byte == b'\\' {
            escape = true;
            cursor += 1;
            continue;
        }
        if byte == b'(' {
            depth += 1;
        } else if byte == b')' {
            depth -= 1;
            if depth == 0 {
                return cursor + 1;
            }
        }
        cursor += 1;
    }
    line.len()
}

fn paired_group_end(line: &[u8], mut cursor: usize, open: u8, close: u8) -> usize {
    let mut depth = 1usize;
    let mut quote = None;
    let mut escape = false;
    while let Some(byte) = line.get(cursor).copied() {
        if escape {
            escape = false;
            cursor += 1;
            continue;
        }
        if byte == b'\\' && quote != Some(b'\'') {
            escape = true;
            cursor += 1;
            continue;
        }
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
            cursor += 1;
            continue;
        }
        if matches!(byte, b'\'' | b'"') {
            quote = Some(byte);
            cursor += 1;
            continue;
        }
        if byte == open {
            depth += 1;
        } else if byte == close {
            depth -= 1;
            if depth == 0 {
                return cursor + 1;
            }
        }
        cursor += 1;
    }
    line.len()
}

fn backtick_group_end(line: &[u8], idx: usize) -> usize {
    let mut escape = false;
    let mut cursor = idx + 1;
    while let Some(byte) = line.get(cursor).copied() {
        if escape {
            escape = false;
            cursor += 1;
            continue;
        }
        if byte == b'\\' {
            escape = true;
            cursor += 1;
            continue;
        }
        cursor += 1;
        if byte == b'`' {
            break;
        }
    }
    cursor
}
