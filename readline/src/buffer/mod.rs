mod render;
mod word;

pub(crate) use render::{
    DisplayBuffer, RenderOptions, SEARCH_TAB_CORRECTION, SEARCH_TAB_CORRECTIONS, tab_expansion,
};
pub(crate) use render::{
    RAW_BYTE_MARKER, append_bytes_lossless, append_rendered_bytes, bytes_decoded_lossless,
    bytes_lossless, display_search_query_bytes, escape_raw_marker, rendered_string_to_bytes,
};
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};
use word::*;
pub(crate) use word::{CompletionWordStartScan, WordCase};

/// GNU's forward boundary counts control scalars; render width deliberately
/// reports them as zero, so that helper must not decide this command.
fn transpose_forward_counts(ch: char) -> bool {
    ch.is_control() || crate::width::char_width(ch) != 0
}

/// Count line-buffer characters: each valid UTF-8 scalar counts as one, each
/// invalid byte counts as one, and an incomplete trailing UTF-8 sequence
/// counts as one character total.
fn buffer_char_count(mut bytes: &[u8]) -> usize {
    let mut count = 0;
    while !bytes.is_empty() {
        match std::str::from_utf8(bytes) {
            Ok(text) => return count + text.chars().count(),
            Err(error) => {
                let (valid, rest) = bytes.split_at(error.valid_up_to());
                count += std::str::from_utf8(valid)
                    .expect("valid UTF-8 prefix")
                    .chars()
                    .count();
                let Some(invalid) = error.error_len() else {
                    return count + 1;
                };
                count += invalid;
                bytes = &rest[invalid..];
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

impl DecodedUnit {
    fn as_char(self) -> char {
        match self {
            Self::Char(ch) => ch,
            Self::Raw(byte) => private_byte_char(byte),
        }
    }
}

/// The decoded scalar or raw byte spanning `idx`. UTF-8 has at most three
/// continuation bytes, even if a run of raw bytes looks much longer.
pub(crate) fn decoded_unit_containing(
    bytes: &[u8],
    idx: usize,
) -> Option<(usize, usize, DecodedUnit)> {
    let byte = *bytes.get(idx)?;
    let mut start = idx;
    while start > idx.saturating_sub(3) && bytes[start] & 0xc0 == 0x80 {
        start -= 1;
    }
    let (end, unit) = decode_unit_at(bytes, start)?;
    if end > idx {
        Some((start, end, unit))
    } else {
        Some((idx, idx + 1, DecodedUnit::Raw(byte)))
    }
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
    /// Cached [`Self::len_chars`] result, or `usize::MAX` when invalid;
    /// every content mutation resets it to the sentinel, so unchanged drafts
    /// (cursor motion, repeated cutoff checks) never rescan the whole buffer.
    /// A single atomic keeps `LineBuffer` `Sync` as before with no torn
    /// flag/value pair; the cache is derived state excluded from equality.
    len_chars_cache: std::sync::atomic::AtomicUsize,
}

impl Default for LineBuffer {
    fn default() -> Self {
        Self {
            bytes: Vec::new(),
            point: 0,
            len_chars_cache: std::sync::atomic::AtomicUsize::new(usize::MAX),
        }
    }
}

impl Clone for LineBuffer {
    fn clone(&self) -> Self {
        use std::sync::atomic::Ordering::Relaxed;
        Self {
            bytes: self.bytes.clone(),
            point: self.point,
            len_chars_cache: std::sync::atomic::AtomicUsize::new(
                self.len_chars_cache.load(Relaxed),
            ),
        }
    }
}

impl PartialEq for LineBuffer {
    fn eq(&self, other: &Self) -> bool {
        self.bytes == other.bytes && self.point == other.point
    }
}

impl Eq for LineBuffer {}

/// Two non-overlapping units with an optional separator between them.
pub(crate) struct Transposition {
    pub(crate) start: usize,
    left_end: usize,
    right_start: usize,
    pub(crate) end: usize,
    pub(crate) undo_point: usize,
}

impl Transposition {
    fn characters(start: usize, middle: usize, end: usize) -> Self {
        Self {
            start,
            left_end: middle,
            right_start: middle,
            end,
            undo_point: middle,
        }
    }

    pub(crate) fn apply(&self, buffer: &mut LineBuffer) {
        // Left, gap, right -> gap, left, right -> right, gap, left.
        // Raw byte rotation can change UTF-8 decoding at either boundary.
        buffer.invalidate_len_chars();
        if self.left_end != self.right_start {
            buffer.bytes[self.start..self.right_start].rotate_left(self.left_end - self.start);
        }
        buffer.bytes[self.start..self.end].rotate_left(self.right_start - self.start);
        buffer.point = self.end;
    }
}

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
            len_chars_cache: std::sync::atomic::AtomicUsize::new(usize::MAX),
        }
    }

    /// From bytes.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        let point = bytes.len();
        Self {
            bytes,
            point,
            len_chars_cache: std::sync::atomic::AtomicUsize::new(usize::MAX),
        }
    }

    /// Return a lossy UTF-8 view of the buffer's bytes.
    ///
    /// Invalid UTF-8 sequences are replaced with U+FFFD. Use [`Self::as_bytes`]
    /// to preserve the original bytes.
    pub fn as_string(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// As bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Number of characters in the buffer: each valid UTF-8 scalar counts
    /// as one, each invalid byte counts as one, and an incomplete trailing
    /// UTF-8 sequence counts as one character total. The result is cached
    /// and only recomputed after a content-changing mutation.
    pub fn len_chars(&self) -> usize {
        use std::sync::atomic::Ordering::Relaxed;
        let cached = self.len_chars_cache.load(Relaxed);
        if cached != usize::MAX {
            return cached;
        }
        let count = buffer_char_count(&self.bytes);
        self.len_chars_cache.store(count, Relaxed);
        count
    }

    fn invalidate_len_chars(&self) {
        self.len_chars_cache
            .store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
    }

    /// Point.
    pub fn point(&self) -> usize {
        self.point
    }

    /// Byte point.
    pub fn byte_point(&self) -> usize {
        self.point
    }

    /// Line length in bytes.
    pub fn len_bytes(&self) -> usize {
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
        if point == self.bytes.len() {
            self.bytes.extend_from_slice(bytes);
            let cached = self.len_chars_cache.get_mut();
            if *cached != usize::MAX {
                // Only an incomplete UTF-8 suffix (at most three bytes) can
                // change on append. If the window splits an earlier scalar,
                // its continuation bytes contribute equally to both counts.
                let start = point.saturating_sub(3);
                *cached += buffer_char_count(&self.bytes[start..])
                    - buffer_char_count(&self.bytes[start..point]);
            }
        } else {
            self.invalidate_len_chars();
            self.bytes.splice(point..point, bytes.iter().copied());
        }
        self.point = point + bytes.len();
    }

    /// Insert all copies with one shift of the suffix, without building a
    /// second copy of the repeated text.
    pub(crate) fn insert_repeated_bytes(
        &mut self,
        bytes: &[u8],
        count: u32,
    ) -> std::io::Result<()> {
        if count == 1 {
            self.insert_bytes(bytes);
            return Ok(());
        }
        // Even a valid prefix can expand a register beyond Vec's capacity.
        // Saturation forces try_reserve to reject multiplication overflow.
        let len = bytes.len().saturating_mul(count as usize);
        self.bytes
            .try_reserve(len)
            .map_err(|_| std::io::ErrorKind::OutOfMemory)?;
        let point = self.point.min(self.bytes.len());
        self.invalidate_len_chars();
        self.bytes
            .splice(point..point, bytes.iter().copied().cycle().take(len));
        self.point = point + len;
        Ok(())
    }

    /// Replace the GNU character at point, including any combining marks.
    pub fn replace_char_at_point_bytes(&mut self, bytes: &[u8]) -> bool {
        let Some(end) = self.next_grapheme_boundary_checked(self.point) else {
            return false;
        };
        self.invalidate_len_chars();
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
        self.invalidate_len_chars();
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

    /// Follow a counted motion to its endpoint, then remove the span in
    /// buffer order. Stop at the first boundary the motion cannot cross.
    pub(crate) fn delete_by_motion(
        &mut self,
        count: u32,
        mut motion: impl FnMut(&mut Self) -> bool,
    ) -> Vec<u8> {
        let origin = self.point;
        for _ in 0..count {
            if !motion(self) {
                break;
            }
        }
        self.delete_range_bytes(origin.min(self.point), origin.max(self.point))
    }

    /// Delete range bytes.
    pub fn delete_range_bytes(&mut self, start: usize, end: usize) -> Vec<u8> {
        let (start, end) = self.normalized_range(start, end);
        let deleted = self.bytes[start..end].to_vec();
        self.invalidate_len_chars();
        self.bytes.drain(start..end);
        self.point = start;
        deleted
    }

    fn decoded_char_at(&self, idx: usize) -> Option<(usize, char)> {
        decode_unit_at(&self.bytes, idx).map(|(end, unit)| (end, unit.as_char()))
    }

    /// Previous complete unit, skipping a scalar that straddles the target.
    fn prev_char(&self, idx: usize) -> Option<(usize, char)> {
        let target = idx.min(self.bytes.len());
        let (start, end, unit) = decoded_unit_containing(&self.bytes, target.checked_sub(1)?)?;
        if end > target {
            return self.prev_char(start);
        }
        Some((start, unit.as_char()))
    }

    fn chars_from(&self, mut start: usize) -> impl Iterator<Item = (usize, char)> + '_ {
        std::iter::from_fn(move || {
            let (end, ch) = self.decoded_char_at(start)?;
            let idx = start;
            start = end;
            Some((idx, ch))
        })
    }

    // ASCII brackets cannot occur inside a multibyte scalar.
    pub(crate) fn matching_bracket(&self, pos: usize) -> Option<usize> {
        fn scan(
            indices: impl Iterator<Item = usize>,
            bytes: &[u8],
            from: u8,
            to: u8,
        ) -> Option<usize> {
            let mut depth = 0usize;
            for idx in indices {
                if bytes[idx] == from {
                    depth += 1;
                } else if bytes[idx] == to {
                    if depth == 0 {
                        return Some(idx);
                    }
                    depth -= 1;
                }
            }
            None
        }
        let from = self.bytes[pos];
        for (open, close) in [(b'(', b')'), (b'[', b']'), (b'{', b'}')] {
            if from == open {
                return scan(pos + 1..self.bytes.len(), &self.bytes, open, close);
            }
            if from == close {
                return scan((0..pos).rev(), &self.bytes, close, open);
            }
        }
        None
    }

    /// Delete one raw byte at point.
    pub fn delete_byte(&mut self) -> Option<Vec<u8>> {
        if self.point >= self.bytes.len() {
            return None;
        }
        self.invalidate_len_chars();
        Some(vec![self.bytes.remove(self.point)])
    }

    /// Delete one raw byte before point.
    pub fn backward_delete_byte(&mut self) -> Option<Vec<u8>> {
        if self.point == 0 {
            return None;
        }
        self.point -= 1;
        self.invalidate_len_chars();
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
        self.invalidate_len_chars();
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
        self.invalidate_len_chars();
        self.bytes.drain(start..self.point);
        self.point = start;
        Some(deleted)
    }

    /// Backward replace char with space.
    pub fn backward_replace_char_with_space(&mut self) -> bool {
        let Some(start) = self.prev_grapheme_boundary_checked(self.point) else {
            return false;
        };
        self.invalidate_len_chars();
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

    /// Plan counted character transposition at point.
    pub(crate) fn character_transposition(&self, count: i32) -> Option<Transposition> {
        let at_end = self.point == self.bytes.len();
        if count == 0 || (count < 0 && !at_end) {
            return None;
        }
        // Point may be inside a scalar or a cluster. Find the end of the
        // containing grapheme first, then step back over it and its neighbor.
        // At EOL the last two graphemes swap regardless of nonzero count.
        let mut right_end = self.next_grapheme_boundary(self.point);
        let left_end = self.prev_grapheme_boundary_checked(right_end)?;
        let left_start = self.prev_grapheme_boundary_checked(left_end)?;
        for _ in 1..count {
            let Some(next) = self.next_boundary(right_end) else {
                break;
            };
            right_end = next;
        }
        Some(Transposition::characters(left_start, left_end, right_end))
    }

    /// Transpose in byte-oriented mode. GNU takes the left unit one raw byte
    /// back but finds the right boundary with character-aware motion that
    /// skips zero-width scalars, so combining marks do not satisfy the count
    /// while control scalars (wcwidth -1 in GNU) do.
    /// A point inside a scalar ends at that scalar's next byte boundary.
    pub(crate) fn byte_transposition(&self, count: i32) -> Option<Transposition> {
        if count <= 0 || self.bytes.is_empty() {
            return None;
        }
        let mut point = self.point;
        if point == self.bytes.len() {
            point -= 1;
        }
        if point == 0 {
            return None;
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
        Some(Transposition::characters(left_start, point, right_end))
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

    pub(crate) fn prev_char_boundary_checked(&self, idx: usize) -> Option<usize> {
        self.prev_char(idx).map(|(idx, _)| idx)
    }

    /// Bound for scanning a valid UTF-8 run around the current point.
    const GRAPHEME_CHUNK_BYTES: usize = 64;

    /// A small valid UTF-8 chunk of the non-control run starting at `start`.
    /// A synthetic control marks a run boundary so the cursor sees a break.
    fn valid_run_forward_chunk(&self, start: usize) -> String {
        let mut text = String::new();
        let mut pos = start;
        while text.len() < Self::GRAPHEME_CHUNK_BYTES {
            match decode_unit_at(&self.bytes, pos) {
                Some((end, DecodedUnit::Char(ch))) if !ch.is_control() => {
                    text.push(ch);
                    pos = end;
                }
                _ => {
                    text.push('\0');
                    break;
                }
            }
        }
        text
    }

    /// A small valid UTF-8 chunk of the non-control run ending at `end`.
    /// Coordinates are byte offsets plus one, leaving room for a synthetic
    /// control before a run that starts at byte zero.
    fn valid_run_backward_chunk(&self, end: usize) -> (String, usize) {
        let mut chars = Vec::new();
        let mut pos = end;
        let mut total = 0_usize;
        let mut at_run_start = false;
        while total < Self::GRAPHEME_CHUNK_BYTES {
            let Some((start, _)) = self.prev_char(pos) else {
                at_run_start = true;
                break;
            };
            match decode_unit_at(&self.bytes, start) {
                Some((unit_end, DecodedUnit::Char(ch))) if unit_end == pos && !ch.is_control() => {
                    chars.push(ch);
                    total += unit_end - start;
                    pos = start;
                }
                _ => {
                    at_run_start = true;
                    break;
                }
            }
        }
        chars.reverse();
        let mut text = String::with_capacity(total + usize::from(at_run_start));
        let chunk_start = if at_run_start {
            text.push('\0');
            pos
        } else {
            pos + 1
        };
        text.extend(chars);
        (text, chunk_start)
    }

    /// End of the extended grapheme containing the non-control scalar that
    /// starts at `scalar_start`, using local chunks of its valid UTF-8 run.
    fn next_non_control_grapheme_boundary(&self, scalar_start: usize) -> usize {
        let mut cursor = GraphemeCursor::new(scalar_start + 1, usize::MAX, true);
        let mut chunk_buf_start = scalar_start;
        loop {
            let chunk = self.valid_run_forward_chunk(chunk_buf_start);
            let chunk_start = chunk_buf_start + 1;
            match cursor.next_boundary(&chunk, chunk_start) {
                Ok(Some(end)) => return end - 1,
                Ok(None) | Err(GraphemeIncomplete::InvalidOffset) => return self.bytes.len(),
                Err(GraphemeIncomplete::NextChunk) => {
                    chunk_buf_start = cursor.cur_cursor().saturating_sub(1);
                }
                Err(GraphemeIncomplete::PreContext(requested)) => {
                    let (context, context_start) =
                        self.valid_run_backward_chunk(requested.saturating_sub(1));
                    cursor.provide_context(&context, context_start);
                }
                Err(GraphemeIncomplete::PrevChunk) => return self.bytes.len(),
            }
        }
    }

    /// Start of the extended grapheme containing the non-control scalar that
    /// ends at `scalar_end`, using local chunks of its valid UTF-8 run.
    fn prev_non_control_grapheme_boundary(&self, scalar_end: usize) -> usize {
        let mut cursor = GraphemeCursor::new(scalar_end + 1, usize::MAX, true);
        loop {
            let end_coord = cursor.cur_cursor();
            if end_coord == 0 {
                return 0;
            }
            let (chunk, chunk_start) = self.valid_run_backward_chunk(end_coord - 1);
            match cursor.prev_boundary(&chunk, chunk_start) {
                Ok(Some(start)) => return start.saturating_sub(1),
                Ok(None) | Err(GraphemeIncomplete::InvalidOffset) => return 0,
                Err(GraphemeIncomplete::PrevChunk) => continue,
                Err(GraphemeIncomplete::PreContext(requested)) => {
                    let (context, context_start) =
                        self.valid_run_backward_chunk(requested.saturating_sub(1));
                    cursor.provide_context(&context, context_start);
                }
                Err(GraphemeIncomplete::NextChunk) => return 0,
            }
        }
    }

    fn next_grapheme_boundary(&self, idx: usize) -> usize {
        let idx = self.clamp_boundary(idx);
        if idx >= self.bytes.len() {
            return self.bytes.len();
        }
        if self.bytes[idx].is_ascii() && self.bytes.get(idx + 1).is_none_or(|byte| byte.is_ascii())
        {
            return idx + 1;
        }
        let Some((start, end, unit)) = decoded_unit_containing(&self.bytes, idx) else {
            return self.bytes.len();
        };
        match unit {
            DecodedUnit::Raw(_) => end,
            DecodedUnit::Char(ch) if ch.is_control() => end,
            DecodedUnit::Char(_) => self.next_non_control_grapheme_boundary(start),
        }
    }

    fn next_grapheme_boundary_checked(&self, idx: usize) -> Option<usize> {
        (idx < self.bytes.len()).then(|| self.next_grapheme_boundary(idx))
    }

    /// End of the character at `idx`, when `idx` is inside the line.
    pub fn next_boundary(&self, idx: usize) -> Option<usize> {
        self.next_grapheme_boundary_checked(idx)
    }

    fn prev_grapheme_boundary_checked(&self, idx: usize) -> Option<usize> {
        let idx = self.clamp_boundary(idx);
        if idx == 0 {
            return None;
        }
        // A non-ASCII Prepend character can belong to the ASCII base.
        if self.bytes[idx - 1].is_ascii() && (idx == 1 || self.bytes[idx - 2].is_ascii()) {
            return Some(idx - 1);
        }
        // Byte commands can leave point inside a scalar. Step from the last
        // complete decoded unit in that case.
        let (previous, _) = self.prev_char(idx)?;
        match decode_unit_at(&self.bytes, previous) {
            Some((end, DecodedUnit::Char(ch))) if !ch.is_control() => {
                Some(self.prev_non_control_grapheme_boundary(end))
            }
            _ => Some(previous),
        }
    }

    /// If the point lies inside the final grapheme, move it to that
    /// grapheme's start. Interior graphemes are left alone.
    pub(crate) fn snap_final_grapheme_point(&mut self) {
        let idx = self.point;
        if idx == 0 || idx >= self.bytes.len() {
            return;
        }
        if let Some(prev) = self.prev_grapheme_boundary_checked(idx)
            && self.next_grapheme_boundary(prev) == self.bytes.len()
        {
            self.point = prev;
        }
    }
}

#[cfg(test)]
mod tests;
