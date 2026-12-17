mod render;
mod word;
pub(crate) use render::{
    DisplayBuffer, RenderOptions, SEARCH_TAB_CORRECTION, SEARCH_TAB_CORRECTIONS, tab_expansion,
};
pub(crate) use render::{
    RAW_BYTE_MARKER, append_bytes_lossless, bytes_decoded_lossless, bytes_lossless,
    display_search_query_bytes, escape_raw_marker, rendered_string_to_bytes,
};
use word::*;
pub(crate) use word::{CompletionWordStartScan, WordBeforePointScan};

/// GNU's forward boundary counts control scalars; render width deliberately
/// reports them as zero, so that helper must not decide this command.
fn transpose_forward_counts(ch: char) -> bool {
    ch.is_control() || crate::width::char_width(ch) != 0
}

/// Count line-buffer characters: each valid UTF-8 scalar counts as one, each
/// invalid byte counts as one, and an incomplete trailing UTF-8 sequence
/// counts as one character total.
pub(crate) fn buffer_char_count(bytes: &[u8]) -> usize {
    let mut count = 0;
    let mut index = 0;
    while index < bytes.len() {
        match std::str::from_utf8(&bytes[index..]) {
            Ok(text) => {
                count += text.chars().count();
                break;
            }
            Err(error) => {
                let valid = error.valid_up_to();
                if valid > 0 {
                    let text = std::str::from_utf8(&bytes[index..index + valid])
                        .expect("valid UTF-8 prefix");
                    count += text.chars().count();
                    index += valid;
                    continue;
                }
                if error.error_len().is_some() {
                    count += 1;
                    index += 1;
                } else {
                    // Incomplete trailing sequence counts as one character.
                    count += 1;
                    break;
                }
            }
        }
    }
    count
}

/// Word class GNU uses for one raw byte in a C locale: 0 whitespace, 1 word
/// and 2 punctuation. With `break_chars`, every non-whitespace byte that is
/// not a break is a word byte, including high bytes; without them, only ASCII
/// letters, digits and `_` are word bytes. For bigword motions any non-space
/// byte is a word byte.
pub(crate) fn vi_byte_class(byte: u8, break_chars: Option<&str>, bigword: bool) -> u8 {
    if byte.is_ascii_whitespace() {
        return 0;
    }
    let is_word = match break_chars {
        Some(breaks) => !breaks.as_bytes().contains(&byte),
        None => byte.is_ascii_alphanumeric() || byte == b'_',
    };
    if bigword || is_word { 1 } else { 2 }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// WordStyle.
pub enum WordStyle {
    /// Readline.
    Readline,
}

/// A decoded unit of the buffer: a character the bytes spell out, or a byte
/// that spells out no character.
///
/// The two are told apart so that rendered text can carry the bytes the
/// terminal is to receive: a character is written as itself, and a byte
/// that spells out no character is written as a marked placeholder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DecodedUnit {
    /// A character the bytes spell out.
    Char(char),
    /// A byte that spells out no character.
    Raw(u8),
}

pub(crate) fn utf8_sequence_len(first: u8) -> usize {
    match first {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => 1,
    }
}

pub(crate) fn decode_unit_at(bytes: &[u8], idx: usize) -> Option<(usize, DecodedUnit)> {
    let first = *bytes.get(idx)?;
    let needed = utf8_sequence_len(first);
    if needed > 1
        && idx + needed <= bytes.len()
        && let Ok(text) = std::str::from_utf8(&bytes[idx..idx + needed])
        && let Some(ch) = text.chars().next()
    {
        return Some((idx + needed, DecodedUnit::Char(ch)));
    }
    let unit = if first.is_ascii() {
        DecodedUnit::Char(first as char)
    } else {
        DecodedUnit::Raw(first)
    };
    Some((idx + 1, unit))
}

fn decoded_units(bytes: &[u8]) -> impl Iterator<Item = (usize, usize, DecodedUnit)> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        let (end, unit) = decode_unit_at(bytes, start)?;
        let range = (start, end, unit);
        start = end;
        Some(range)
    })
}

#[derive(Debug)]
/// LineBuffer.
pub struct LineBuffer {
    bytes: Vec<u8>,
    point: usize,
    /// Inclusive end for the pending leading-cluster end-word operator.
    operator_grapheme_end: Option<usize>,
    /// Cached [`Self::char_count`] result, or `usize::MAX` when invalid;
    /// every content mutation resets it to the sentinel, so unchanged drafts
    /// (cursor motion, repeated cutoff checks) never rescan the whole buffer.
    /// A single atomic keeps `LineBuffer` `Sync` as before with no torn
    /// flag/value pair; the cache is derived state excluded from equality.
    char_count_cache: std::sync::atomic::AtomicUsize,
}

impl Default for LineBuffer {
    fn default() -> Self {
        Self {
            bytes: Vec::new(),
            point: 0,
            operator_grapheme_end: None,
            char_count_cache: std::sync::atomic::AtomicUsize::new(usize::MAX),
        }
    }
}

impl Clone for LineBuffer {
    fn clone(&self) -> Self {
        use std::sync::atomic::Ordering::Relaxed;
        Self {
            bytes: self.bytes.clone(),
            point: self.point,
            operator_grapheme_end: self.operator_grapheme_end,
            char_count_cache: std::sync::atomic::AtomicUsize::new(
                self.char_count_cache.load(Relaxed),
            ),
        }
    }
}

impl PartialEq for LineBuffer {
    fn eq(&self, other: &Self) -> bool {
        self.bytes == other.bytes
            && self.point == other.point
            && self.operator_grapheme_end == other.operator_grapheme_end
    }
}

impl Eq for LineBuffer {}

impl LineBuffer {
    /// New.
    pub fn new() -> Self {
        Self::default()
    }

    /// From.
    pub fn from(text: &str) -> Self {
        Self {
            bytes: text.as_bytes().to_vec(),
            point: text.len(),
            operator_grapheme_end: None,
            char_count_cache: std::sync::atomic::AtomicUsize::new(usize::MAX),
        }
    }

    /// From bytes.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        let point = bytes.len();
        Self {
            bytes,
            point,
            operator_grapheme_end: None,
            char_count_cache: std::sync::atomic::AtomicUsize::new(usize::MAX),
        }
    }

    /// Return a lossy UTF-8 view of the buffer's bytes.
    ///
    /// Invalid UTF-8 sequences are replaced with U+FFFD. Use [`Self::as_bytes`]
    /// to preserve the original bytes.
    pub fn as_string(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }

    /// As bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Number of characters in the buffer: each valid UTF-8 scalar counts
    /// as one, each invalid byte counts as one, and an incomplete trailing
    /// UTF-8 sequence counts as one character total. The result is cached
    /// and only recomputed after a content-changing mutation.
    pub(crate) fn char_count(&self) -> usize {
        use std::sync::atomic::Ordering::Relaxed;
        let cached = self.char_count_cache.load(Relaxed);
        if cached != usize::MAX {
            return cached;
        }
        let count = buffer_char_count(&self.bytes);
        self.char_count_cache.store(count, Relaxed);
        count
    }

    fn invalidate_char_count(&self) {
        self.char_count_cache
            .store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
    }

    /// Point.
    pub fn point(&self) -> usize {
        self.point
    }

    /// Byte index for char index.
    pub fn byte_index_for_char_index(&self, index: usize) -> usize {
        if index >= self.bytes.len() {
            self.bytes.len()
        } else {
            index
        }
    }

    /// Byte point.
    pub fn byte_point(&self) -> usize {
        self.point
    }

    /// Len chars.
    pub fn len_chars(&self) -> usize {
        self.bytes.len()
    }

    /// Is empty.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Set point.
    pub fn set_point(&mut self, point: usize) {
        self.point = self.clamp_boundary(point);
    }

    /// Insert char.
    pub fn insert_char(&mut self, ch: char) {
        let mut buf = [0; 4];
        self.insert_bytes(ch.encode_utf8(&mut buf).as_bytes());
    }

    /// Insert str.
    pub fn insert_str(&mut self, text: &str) {
        self.insert_bytes(text.as_bytes());
    }

    /// Insert bytes.
    pub fn insert_bytes(&mut self, bytes: &[u8]) {
        let point = self.point.min(self.bytes.len());
        self.invalidate_char_count();
        self.bytes.splice(point..point, bytes.iter().copied());
        self.point = point + bytes.len();
    }

    /// Replace the GNU character at point, including any combining marks.
    pub fn replace_char_at_point_bytes(&mut self, bytes: &[u8]) -> bool {
        let Some(end) = self.next_grapheme_boundary_checked(self.point) else {
            return false;
        };
        self.invalidate_char_count();
        self.bytes.splice(self.point..end, bytes.iter().copied());
        self.point += bytes.len();
        true
    }

    /// Replace range.
    pub fn replace_range(&mut self, start: usize, end: usize, text: &str) {
        self.replace_range_bytes(start, end, text.as_bytes());
    }

    /// Replace range bytes.
    pub fn replace_range_bytes(&mut self, start: usize, end: usize, bytes: &[u8]) {
        let (start, end) = self.normalized_range(start, end);
        self.invalidate_char_count();
        self.bytes.splice(start..end, bytes.iter().copied());
        self.point = start + bytes.len();
    }

    /// Char at point.
    pub fn char_at_point(&self) -> Option<char> {
        self.char_at(self.point)
    }

    /// Char before point.
    pub fn char_before_point(&self) -> Option<char> {
        self.prev_char(self.point).map(|(_, ch)| ch)
    }

    /// Next nonblank from.
    pub fn next_nonblank_from(&self, from: usize) -> usize {
        let mut idx = self.clamp_boundary(from);
        while let Some(ch) = self.char_at(idx) {
            if !ch.is_whitespace() {
                break;
            }
            idx = self.next_char_boundary(idx);
        }
        idx
    }

    /// Set char at point.
    pub fn set_char_at_point(&mut self, ch: char) -> bool {
        let Some(end) = self.next_char_boundary_checked(self.point) else {
            return false;
        };
        let mut bytes = [0; 4];
        self.invalidate_char_count();
        self.bytes.splice(
            self.point..end,
            ch.encode_utf8(&mut bytes).as_bytes().iter().copied(),
        );
        true
    }

    pub(crate) fn search_char_for_byte(byte: u8) -> char {
        if byte < 0x80 {
            byte as char
        } else {
            private_byte_char(byte)
        }
    }

    /// Recover the raw byte carried by a character-search key.
    pub(crate) fn search_byte_for_char(ch: char) -> Option<u8> {
        if ch.is_ascii() {
            Some(ch as u8)
        } else {
            private_byte_value(ch)
        }
    }

    /// Set char before point.
    pub fn set_char_before_point(&mut self, ch: char) -> bool {
        let Some(start) = self.prev_char_boundary_checked(self.point) else {
            return false;
        };
        let mut bytes = [0; 4];
        self.invalidate_char_count();
        self.bytes.splice(
            start..self.point,
            ch.encode_utf8(&mut bytes).as_bytes().iter().copied(),
        );
        self.point = start + ch.len_utf8();
        true
    }

    /// Insert comment.
    pub fn insert_comment(&mut self, comment: &str) {
        self.point = 0;
        self.insert_str(comment);
    }

    /// Toggle comment.
    pub fn toggle_comment(&mut self, comment: &str) {
        self.point = 0;
        if !comment.is_empty() && self.bytes.starts_with(comment.as_bytes()) {
            self.delete_range_bytes(0, comment.len());
        } else {
            self.insert_str(comment);
        }
    }

    /// Range bytes.
    pub fn range_bytes(&self, start: usize, end: usize) -> Vec<u8> {
        let (start, end) = self.normalized_range(start, end);
        self.bytes[start..end].to_vec()
    }

    /// Delete range bytes.
    pub fn delete_range_bytes(&mut self, start: usize, end: usize) -> Vec<u8> {
        let (start, end) = self.normalized_range(start, end);
        let deleted = self.bytes[start..end].to_vec();
        self.invalidate_char_count();
        self.bytes.drain(start..end);
        self.point = start;
        deleted
    }

    fn decoded_char_at(&self, idx: usize) -> Option<(usize, char)> {
        decode_unit_at(&self.bytes, idx).map(|(end, unit)| {
            let ch = match unit {
                DecodedUnit::Char(ch) => ch,
                DecodedUnit::Raw(byte) => private_byte_char(byte),
            };
            (end, ch)
        })
    }

    /// Previous decoded scalar, stepping backward over its UTF-8 bytes.
    /// Unlike `decoded_prev_char`, this does not rescan the whole prefix.
    fn decoded_prev_char_backward(&self, idx: usize) -> Option<(usize, char)> {
        let target = idx.min(self.bytes.len());
        if target == 0 {
            return None;
        }
        let mut leader = target - 1;
        let mut scanned = 0;
        while leader > 0 && self.bytes[leader] & 0xc0 == 0x80 && scanned < 3 {
            leader -= 1;
            scanned += 1;
        }
        // A UTF-8 scalar has at most three continuation bytes. A longer run
        // cannot be one scalar, so the previous unit is its last raw byte;
        // stopping there also avoids rescanning the whole run on each step.
        if scanned == 3 && self.bytes[leader] & 0xc0 == 0x80 {
            let (end, ch) = self.decoded_char_at(target - 1)?;
            return (end == target).then_some((target - 1, ch));
        }
        let (end, ch) = self.decoded_char_at(leader)?;
        if end == target {
            return Some((leader, ch));
        }
        if end > target {
            // The target lies inside a sequence; step back to the last
            // complete unit before its leader.
            return self.decoded_prev_char_backward(leader);
        }
        // Raw bytes follow a complete unit: the previous unit is the last of
        // those bytes, not the earlier leader.
        let (raw_end, raw_ch) = self.decoded_char_at(target - 1)?;
        (raw_end == target).then_some((target - 1, raw_ch))
    }

    fn decoded_prev_char(&self, idx: usize) -> Option<(usize, char)> {
        let target = idx.min(self.bytes.len());
        let mut current = 0;
        let mut previous = None;
        while current < target {
            let Some((next, ch)) = self.decoded_char_at(current) else {
                break;
            };
            if next > target {
                break;
            }
            previous = Some((current, ch));
            current = next;
        }
        previous
    }

    fn decoded_char_indices(&self) -> Vec<(usize, char)> {
        self.decoded_char_indices_in_range(0, self.bytes.len())
    }

    fn decoded_char_indices_in_range(&self, start: usize, end: usize) -> Vec<(usize, char)> {
        let mut out = Vec::new();
        let mut idx = self.clamp_boundary(start);
        let end = end.min(self.bytes.len());
        while idx < end {
            let Some((next, ch)) = self.decoded_char_at(idx) else {
                break;
            };
            out.push((idx, ch));
            idx = next;
        }
        out
    }

    fn decoded_chars_in_range(&self, start: usize, end: usize) -> Vec<char> {
        self.decoded_char_indices_in_range(start, end)
            .into_iter()
            .map(|(_, ch)| ch)
            .collect()
    }

    pub(crate) fn matching_open_paren_before_point(&self) -> Option<usize> {
        if self.point == 0 || self.char_before_point() != Some(')') {
            return None;
        }
        let mut depth = 0_usize;
        for (idx, ch) in self
            .decoded_char_indices_in_range(0, self.point)
            .into_iter()
            .rev()
        {
            match ch {
                ')' => depth += 1,
                '(' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(idx);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// First bracket at or after `start`, in byte order, like GNU's vi `%`
    /// scan from point to the next bracket.
    pub(crate) fn first_bracket_from(&self, start: usize) -> Option<(usize, char)> {
        self.decoded_char_indices_in_range(start, self.bytes.len())
            .into_iter()
            .find(|(_, ch)| matches!(ch, '(' | ')' | '[' | ']' | '{' | '}'))
    }

    pub(crate) fn find_matching_bracket_forward(
        &self,
        start: usize,
        open: char,
        close: char,
    ) -> Option<usize> {
        let mut depth = 0usize;
        for (idx, ch) in self.decoded_char_indices_in_range(start, self.bytes.len()) {
            if ch == open {
                depth += 1;
            } else if ch == close {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx);
                }
            }
        }
        None
    }

    pub(crate) fn find_matching_bracket_backward(
        &self,
        start: usize,
        open: char,
        close: char,
    ) -> Option<usize> {
        let mut depth = 0usize;
        for (idx, ch) in self
            .decoded_char_indices_in_range(0, start.saturating_add(1))
            .into_iter()
            .rev()
        {
            if ch == close {
                depth += 1;
            } else if ch == open {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx);
                }
            }
        }
        None
    }

    /// Delete one raw byte at point.
    pub fn delete_byte(&mut self) -> Option<Vec<u8>> {
        if self.point >= self.bytes.len() {
            return None;
        }
        self.invalidate_char_count();
        Some(vec![self.bytes.remove(self.point)])
    }

    /// Delete one raw byte before point.
    pub fn backward_delete_byte(&mut self) -> Option<Vec<u8>> {
        if self.point == 0 {
            return None;
        }
        self.point -= 1;
        self.invalidate_char_count();
        Some(vec![self.bytes.remove(self.point)])
    }

    /// Delete char.
    pub fn delete_char(&mut self) -> bool {
        self.delete_char_bytes().is_some()
    }

    /// Delete char bytes.
    pub fn delete_char_bytes(&mut self) -> Option<Vec<u8>> {
        let end = self.next_grapheme_boundary_checked(self.point)?;
        let deleted = self.bytes[self.point..end].to_vec();
        self.invalidate_char_count();
        self.bytes.drain(self.point..end);
        Some(deleted)
    }

    /// Backward delete char.
    pub fn backward_delete_char(&mut self) -> bool {
        self.backward_delete_char_bytes().is_some()
    }

    /// Backward delete char bytes.
    pub fn backward_delete_char_bytes(&mut self) -> Option<Vec<u8>> {
        let start = self.prev_grapheme_boundary_checked(self.point)?;
        let deleted = self.bytes[start..self.point].to_vec();
        self.invalidate_char_count();
        self.bytes.drain(start..self.point);
        self.point = start;
        Some(deleted)
    }

    /// Backward replace char with space.
    pub fn backward_replace_char_with_space(&mut self) -> bool {
        let Some(start) = self.prev_grapheme_boundary_checked(self.point) else {
            return false;
        };
        self.invalidate_char_count();
        self.bytes.splice(start..self.point, *b" ");
        self.point = start;
        true
    }

    /// Move beginning.
    pub fn move_beginning(&mut self) {
        self.point = 0;
    }

    /// Move end.
    pub fn move_end(&mut self) {
        self.point = self.bytes.len();
    }

    /// Move forward.
    pub fn move_forward(&mut self) -> bool {
        let Some(next) = self.next_grapheme_boundary_checked(self.point) else {
            return false;
        };
        self.point = next;
        true
    }

    /// Move backward.
    pub fn move_backward(&mut self) -> bool {
        let Some(prev) = self.prev_grapheme_boundary_checked(self.point) else {
            return false;
        };
        self.point = prev;
        true
    }

    /// Move forward byte.
    pub fn move_forward_byte(&mut self) -> bool {
        if self.point >= self.bytes.len() {
            return false;
        }
        self.point += 1;
        true
    }

    /// Move backward byte.
    pub fn move_backward_byte(&mut self) -> bool {
        if self.point == 0 {
            return false;
        }
        self.point -= 1;
        true
    }

    /// Transpose chars.
    pub fn transpose_chars(&mut self) -> bool {
        self.transpose_chars_by_count(1)
    }

    /// Apply counted character transposition at point.
    pub(crate) fn transpose_chars_by_count(&mut self, count: i32) -> bool {
        let bounds = self.grapheme_boundaries();
        if count == 0 || bounds.len() < 3 {
            return false;
        }
        let grapheme_count = bounds.len() - 1;
        let at_end = self.point == self.bytes.len();
        let (left_index, right_index) = if at_end {
            (grapheme_count - 2, grapheme_count - 1)
        } else if count > 0 {
            let point_index = bounds
                .partition_point(|boundary| *boundary <= self.point)
                .saturating_sub(1);
            let Some(left_index) = point_index.checked_sub(1) else {
                return false;
            };
            let distance = count as usize - 1;
            let right_index = point_index.saturating_add(distance).min(grapheme_count - 1);
            (left_index, right_index)
        } else {
            return false;
        };
        let left_start = bounds[left_index];
        let left_end = bounds[left_index + 1];
        let right_end = bounds[right_index + 1];
        let left = self.bytes[left_start..left_end].to_vec();
        let following = self.bytes[left_end..right_end].to_vec();
        let mut replacement = Vec::with_capacity(following.len() + left.len());
        replacement.extend_from_slice(&following);
        replacement.extend_from_slice(&left);
        self.invalidate_char_count();
        self.bytes.splice(left_start..right_end, replacement);
        self.point = right_end;
        true
    }

    /// Transpose in byte-oriented mode. GNU takes the left unit one raw byte
    /// back but finds the right boundary with character-aware motion that
    /// skips zero-width scalars, so combining marks do not satisfy the count
    /// while control scalars (wcwidth -1 in GNU) do.
    /// A point inside a scalar ends at that scalar's next byte boundary.
    pub(crate) fn transpose_bytes_by_count(&mut self, count: i32) -> bool {
        if count <= 0 || self.bytes.is_empty() {
            return false;
        }
        let mut point = self.point;
        if point == self.bytes.len() {
            point -= 1;
        }
        if point == 0 {
            return false;
        }
        let left_start = point - 1;
        let mut right_end = point;
        let mut remaining = count as usize;
        while right_end < self.bytes.len() && remaining > 0 {
            let Some((next, ch)) = self.decoded_char_at(right_end) else {
                break;
            };
            if transpose_forward_counts(ch) {
                remaining -= 1;
            }
            right_end = next;
        }
        let left = self.bytes[left_start..point].to_vec();
        let following = self.bytes[point..right_end].to_vec();
        let mut replacement = Vec::with_capacity(following.len() + left.len());
        replacement.extend_from_slice(&following);
        replacement.extend_from_slice(&left);
        self.invalidate_char_count();
        self.bytes.splice(left_start..right_end, replacement);
        self.point = right_end;
        true
    }

    fn normalized_range(&self, start: usize, end: usize) -> (usize, usize) {
        let start = start.min(self.bytes.len());
        let end = end.min(self.bytes.len()).max(start);
        (start, end)
    }

    fn clamp_boundary(&self, idx: usize) -> usize {
        idx.min(self.bytes.len())
    }

    fn char_at(&self, idx: usize) -> Option<char> {
        self.decoded_char_at(idx).map(|(_, ch)| ch)
    }

    fn prev_char(&self, idx: usize) -> Option<(usize, char)> {
        self.decoded_prev_char(idx)
    }

    fn next_char(&self, idx: usize) -> Option<(usize, char)> {
        let idx = self.next_char_boundary(idx);
        self.decoded_char_at(idx).map(|(_, ch)| (idx, ch))
    }

    pub(crate) fn next_char_boundary(&self, idx: usize) -> usize {
        let idx = self.clamp_boundary(idx);
        self.decoded_char_at(idx)
            .map(|(next, _)| next)
            .unwrap_or(self.bytes.len())
    }

    pub(crate) fn next_char_boundary_checked(&self, idx: usize) -> Option<usize> {
        (idx < self.bytes.len()).then(|| self.next_char_boundary(idx))
    }

    pub(crate) fn prev_char_boundary_checked(&self, idx: usize) -> Option<usize> {
        self.prev_char(idx).map(|(idx, _)| idx)
    }

    fn grapheme_boundaries(&self) -> Vec<usize> {
        let mut out = vec![0];
        let mut idx = 0;
        while idx < self.bytes.len() {
            idx = self.next_grapheme_boundary(idx);
            out.push(idx);
        }
        out
    }

    fn next_grapheme_boundary(&self, idx: usize) -> usize {
        let idx = self.clamp_boundary(idx);
        if self.char_at(idx).is_none() {
            return self.bytes.len();
        };
        let leading_extend = self
            .char_at(idx)
            .is_some_and(|ch| is_grapheme_extend(ch) || ch == '\u{200d}');
        let mut end = self.next_char_boundary(idx);
        if leading_extend {
            // A leading mark, Jamo or joiner run absorbs the base character
            // that follows it, as GNU's vi `x` and `r` boundaries do.
            while let Some(ch) = self.char_at(end) {
                end = self.next_char_boundary(end);
                if !is_grapheme_extend(ch) && ch != '\u{200d}' {
                    break;
                }
            }
        }
        while let Some(ch) = self.char_at(end) {
            if is_grapheme_extend(ch) {
                end = self.next_char_boundary(end);
                continue;
            }
            if ch == '\u{200d}' {
                // A joiner after a base ends the GNU vi character; the
                // joined character that follows is a separate character.
                end = self.next_char_boundary(end);
            }
            break;
        }
        end
    }

    fn next_grapheme_boundary_checked(&self, idx: usize) -> Option<usize> {
        (idx < self.bytes.len()).then(|| self.next_grapheme_boundary(idx))
    }

    pub(crate) fn set_operator_grapheme_end(&mut self, end: usize) {
        self.operator_grapheme_end = Some(end);
    }

    pub(crate) fn take_operator_grapheme_end(&mut self) -> Option<usize> {
        self.operator_grapheme_end.take()
    }

    /// End of the character at `idx`, when `idx` is inside the line.
    pub fn next_boundary(&self, idx: usize) -> Option<usize> {
        self.next_grapheme_boundary_checked(idx)
    }

    fn prev_grapheme_boundary_checked(&self, idx: usize) -> Option<usize> {
        let mut idx = self.clamp_boundary(idx);
        if idx == 0 {
            return None;
        }
        let mut prev = self.decoded_prev_char_backward(idx)?.0;
        // Trailing marks belong to the base before them when moving backward;
        // a leading mark stays its own character, as GNU's ESC backoff shows.
        while prev > 0 {
            let Some(ch) = self.char_at(prev) else {
                break;
            };
            if !is_grapheme_extend(ch) && ch != '\u{200d}' {
                break;
            }
            prev = self.decoded_prev_char_backward(prev)?.0;
        }
        idx = prev;
        Some(idx)
    }

    /// If the point lies inside the final grapheme, move it to that
    /// grapheme's start. Interior graphemes are left alone.
    pub(crate) fn snap_final_grapheme_point(&mut self) {
        let idx = self.point;
        if idx == 0 || idx >= self.bytes.len() {
            return;
        }
        if let Some(prev) = self.prev_grapheme_boundary_checked(idx)
            && self.next_grapheme_boundary(prev) > idx
            && self.next_grapheme_boundary(prev) == self.bytes.len()
        {
            self.point = prev;
        }
    }

    fn replace_mapped_chars<F>(&mut self, start: usize, end: usize, mut f: F)
    where
        F: FnMut(usize, char) -> String,
    {
        let mut replacement = String::new();
        for (idx, ch) in self
            .decoded_chars_in_range(start, end)
            .into_iter()
            .enumerate()
        {
            replacement.push_str(&f(idx, ch));
        }
        self.invalidate_char_count();
        self.bytes
            .splice(start..end, replacement.as_bytes().iter().copied());
    }
}

#[cfg(test)]
mod tests;
