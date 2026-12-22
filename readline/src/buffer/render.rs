//! Pure buffer rendering.
//!
//! This module owns conversion from buffer bytes to display strings and point
//! widths, including control-character and meta-byte display semantics.

use super::{
    DecodedUnit, LineBuffer, decoded_units, private_byte_char, private_byte_value,
    utf8_sequence_len,
};
use crate::hooks::{HighlightSpan, is_valid_sgr};
use crate::width::{advance_cell, char_width, cluster_width, visible_width};
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone)]
pub struct RenderOptions<'a> {
    pub active_region: bool,
    pub active_region_start: Cow<'a, [u8]>,
    pub active_region_end: Cow<'a, [u8]>,
    pub output_meta: bool,
    pub byte_oriented: bool,
    pub utf8_locale: bool,
}

impl Default for RenderOptions<'static> {
    fn default() -> Self {
        Self {
            active_region: false,
            active_region_start: Cow::Borrowed(b""),
            active_region_end: Cow::Borrowed(b""),
            output_meta: true,
            byte_oriented: false,
            utf8_locale: true,
        }
    }
}

/// Spaces rendering a TAB at unwrapped absolute column `col`: terminal tab
/// stops every 8 columns.
pub(crate) fn tab_expansion(col: usize) -> &'static str {
    const SPACES: &str = "        ";
    &SPACES[..8 - col % 8]
}

/// The character that marks a raw byte in rendered text.
///
/// Rendered text carries the bytes the terminal is to receive, and a byte
/// that spells out no character cannot be written as one. Such a byte is
/// written as this marker followed by the placeholder character for the
/// byte, so a character an application uses for its own glyphs is never
/// read as a byte.
pub(crate) const RAW_BYTE_MARKER: char = '\u{200b}';

/// Append the rendered text of a raw byte: the marker and the byte's placeholder.
fn push_raw_byte_text(out: &mut String, byte: u8) {
    out.push(RAW_BYTE_MARKER);
    out.push(private_byte_char(byte));
}

/// The rendered text of a raw byte: the marker and the byte's placeholder.
fn raw_byte_text(byte: u8) -> String {
    let mut out = String::new();
    push_raw_byte_text(&mut out, byte);
    out
}

/// Genuine text with the raw-byte marker escaped.
///
/// The marker is a character an application may use in its own text, so a
/// genuine one is written twice: the reader takes a doubled marker as one
/// character, and a marker followed by a placeholder as a marked byte.
pub(crate) fn escape_raw_marker(text: &str) -> String {
    if !text.contains(RAW_BYTE_MARKER) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    push_escaped_raw_marker(&mut out, text);
    out
}

/// Append genuine text with the raw-byte marker escaped.
pub(crate) fn push_escaped_raw_marker(out: &mut String, text: &str) {
    for ch in text.chars() {
        if ch == RAW_BYTE_MARKER {
            out.push(RAW_BYTE_MARKER);
        }
        out.push(ch);
    }
}

/// Append a genuine character as rendered text, with the marker escaped.
fn push_genuine_char(out: &mut String, ch: char) {
    if ch == RAW_BYTE_MARKER {
        out.push(RAW_BYTE_MARKER);
    }
    out.push(ch);
}

/// The display of a byte that spells out no character.
///
/// With `output-meta` the byte is written as it is, marked so that it
/// survives the round trip through rendered text; otherwise it is written
/// as octal notation.
pub(super) fn display_raw_byte(byte: u8, output_meta: bool) -> String {
    let mut out = String::new();
    push_display_raw_byte(&mut out, byte, output_meta);
    out
}

/// Append the display of a byte that spells out no character.
pub(super) fn push_display_raw_byte(out: &mut String, byte: u8, output_meta: bool) {
    if !output_meta || byte.is_ascii_control() {
        out.push('\\');
        out.push(char::from(b'0' + ((byte >> 6) & 7)));
        out.push(char::from(b'0' + ((byte >> 3) & 7)));
        out.push(char::from(b'0' + (byte & 7)));
        return;
    }
    push_raw_byte_text(out, byte);
}

pub(crate) fn display_char(
    ch: char,
    output_meta: bool,
    byte_oriented: bool,
    utf8_locale: bool,
    col: usize,
) -> String {
    let mut out = String::new();
    push_display_char(&mut out, ch, output_meta, byte_oriented, utf8_locale, col);
    out
}

/// Append the rendered text of `ch`.
pub(crate) fn push_display_char(
    out: &mut String,
    ch: char,
    output_meta: bool,
    byte_oriented: bool,
    utf8_locale: bool,
    col: usize,
) {
    // UTF-8 locales preserve valid multibyte characters in character mode.
    // Byte-oriented mode or a non-UTF-8 locale renders constituent bytes;
    // `output-meta` selects raw bytes versus octal notation.
    if renders_byte_split(ch, byte_oriented, utf8_locale) {
        out.push_str(&byte_split_prefix(ch, ch.len_utf8(), output_meta));
        return;
    }
    // GNU expands TAB to spaces up to the next multiple-of-8 tab stop
    // (patch 0 Bash 5.3 PTY oracle: `a<TAB>b` after the 15-column
    // `SUSHLINE_READY>` prompt renders 8 spaces; a lone TAB one space).
    // Unconditional: the oracle expands even with `echo-control-characters`
    // off. Tab stops use the unwrapped absolute column from line start so
    // the buffer render and screen-position math share one basis.
    if ch == '\t' {
        out.push_str(tab_expansion(col));
        return;
    }
    // Bash 5.3 PTY probes keep quoted-inserted SOH and DEL caret-visible
    // regardless of `echo-control-characters`.
    match ch {
        '\n' => out.push_str("\r\n"),
        '\x00'..='\x1f' => {
            out.push('^');
            out.push(char::from_u32((ch as u32) + 0x40).unwrap_or('@'));
        }
        '\x7f' => out.push_str("^?"),
        _ => push_genuine_char(out, ch),
    }
}

/// Whether `ch` renders as a per-byte expansion under these options: a valid
/// non-ASCII scalar with byte-oriented mode or a non-UTF-8 locale.
fn renders_byte_split(ch: char, byte_oriented: bool, utf8_locale: bool) -> bool {
    !ch.is_ascii() && (byte_oriented || !utf8_locale)
}

/// Display prefix for the first `prefix_len` bytes of `ch`'s UTF-8 encoding
/// under byte-split rendering. The caller guarantees the byte-split case and
/// `prefix_len <= ch.len_utf8()`; the full-length prefix is the whole
/// character's expansion, so rendered bytes never change.
fn byte_split_prefix(ch: char, prefix_len: usize, output_meta: bool) -> String {
    let mut buf = [0; 4];
    let bytes = ch.encode_utf8(&mut buf).as_bytes().to_vec();
    bytes[..prefix_len.min(bytes.len())]
        .iter()
        .map(|byte| {
            if output_meta {
                raw_byte_text(*byte)
            } else {
                format!("\\{byte:03o}")
            }
        })
        .collect()
}

/// Cell width of a byte-split prefix without changing rendered bytes.
fn byte_split_prefix_width(ch: char, prefix_len: usize, output_meta: bool) -> usize {
    byte_split_prefix(ch, prefix_len, output_meta)
        .chars()
        .map(char_width)
        .sum()
}

/// Appends bytes as rendered text.
///
/// A byte that is not a character is written as the marker and the byte's
/// placeholder, so the bytes the terminal is to receive survive the round
/// trip through rendered text.
pub(crate) fn append_bytes_lossless(out: &mut String, bytes: &[u8]) {
    for byte in bytes {
        if byte.is_ascii() {
            out.push(*byte as char);
        } else {
            out.push_str(&raw_byte_text(*byte));
        }
    }
}

pub(crate) fn bytes_lossless(bytes: &[u8]) -> String {
    let mut out = String::new();
    append_bytes_lossless(&mut out, bytes);
    out
}

/// Appends bytes as characters.
///
/// The bytes are read as characters where they spell one out, and a byte
/// that spells out no character is written as its placeholder. The text is
/// compared with the buffer's characters, so it carries no raw-byte marker.
pub(crate) fn append_bytes_decoded_lossless(out: &mut String, bytes: &[u8]) {
    for (_, _, unit) in decoded_units(bytes) {
        match unit {
            DecodedUnit::Char(ch) => out.push(ch),
            DecodedUnit::Raw(byte) => out.push(private_byte_char(byte)),
        }
    }
}

/// The cursor moves GNU Readline writes after a literal TAB in a search
/// query, skipping the three cells of the query terminator it leaves drawn.
pub(crate) const SEARCH_TAB_CORRECTION: &str = "\x1b[C\x1b[C\x1b[C";
pub(crate) const SEARCH_TAB_CORRECTIONS: usize = 3;

/// Render raw query bytes for a search prompt.
///
/// Valid UTF-8 sequences become characters and control bytes become printable
/// caret notation; a byte that spells out no character keeps its lossless raw
/// byte representation instead of a replacement character. The returned text
/// is already in display domain, so callers must not escape the raw-byte
/// marker again. A literal TAB is the exception: GNU writes the raw byte and
/// then moves the cursor past the query terminator, so it is returned that
/// way. The second value is the physical column advance, which `visible_width`
/// cannot see for a raw TAB or the cursor moves.
pub(crate) fn display_search_query_bytes(bytes: &[u8], start_col: usize) -> (String, usize) {
    let mut out = String::new();
    let mut col = start_col;
    let mut idx = 0;
    while idx < bytes.len() {
        let first = bytes[idx];
        if first == b'\t' {
            // Bash 5.3 / Readline 8.3 PTY evidence: the quoted TAB in a
            // search query is written raw, followed by exactly three CSI-C
            // moves whatever column it starts at. The terminal expands the
            // TAB to the next stop; ordinary buffer TAB expansion is
            // untouched and still uses spaces.
            out.push('\t');
            out.push_str(SEARCH_TAB_CORRECTION);
            col += tab_expansion(col).len() + SEARCH_TAB_CORRECTIONS;
            idx += 1;
            continue;
        }
        let needed = utf8_sequence_len(first);
        let piece = if needed > 1
            && idx + needed <= bytes.len()
            && let Ok(text) = std::str::from_utf8(&bytes[idx..idx + needed])
            && let Some(ch) = text.chars().next()
        {
            idx += needed;
            display_char(ch, false, false, true, col)
        } else {
            idx += 1;
            if first.is_ascii() {
                display_char(first as char, false, false, true, col)
            } else {
                raw_byte_text(first)
            }
        };
        col += visible_width(&piece);
        out.push_str(&piece);
    }
    (out, col - start_col)
}

pub(crate) fn bytes_decoded_lossless(bytes: &[u8]) -> String {
    let mut out = String::new();
    append_bytes_decoded_lossless(&mut out, bytes);
    out
}

/// The bytes the terminal is to receive for a rendered text.
///
/// A marked byte is written as the marker and the byte's placeholder, and a
/// genuine marker is written twice; every other character is written as
/// itself.
pub(crate) fn rendered_string_to_bytes(rendered: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(rendered.len());
    let mut chars = rendered.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != RAW_BYTE_MARKER {
            push_char_bytes(&mut out, ch);
            continue;
        }
        match chars.peek().copied() {
            // A genuine marker, escaped by writing it twice.
            Some(RAW_BYTE_MARKER) => {
                chars.next();
                push_char_bytes(&mut out, RAW_BYTE_MARKER);
            }
            // A raw byte, written as the marker and the byte's placeholder.
            Some(next) => match private_byte_value(next) {
                Some(byte) => {
                    chars.next();
                    out.push(byte);
                }
                None => push_char_bytes(&mut out, RAW_BYTE_MARKER),
            },
            None => push_char_bytes(&mut out, RAW_BYTE_MARKER),
        }
    }
    out
}

/// The bytes of a character.
fn push_char_bytes(out: &mut Vec<u8>, ch: char) {
    let mut buf = [0; 4];
    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
}

impl LineBuffer {
    pub(crate) fn display_buffer<'a>(&'a self, suffix: &'a [u8]) -> DisplayBuffer<'a> {
        DisplayBuffer {
            line: self,
            suffix,
            point: self.point,
        }
    }

    pub(crate) fn normalize_highlight_spans(
        &self,
        mut spans: Vec<HighlightSpan>,
    ) -> Vec<HighlightSpan> {
        if spans.is_empty() {
            return spans;
        }
        let units: Vec<_> = decoded_units(&self.bytes).collect();
        let mut unit_index = 0;
        let mut previous_end = 0;
        let mut normalized_end = 0;
        for span in &mut spans {
            let (raw_start, raw_end) = (span.start, span.end);
            if raw_start >= raw_end
                || raw_end > self.bytes.len()
                || raw_start < previous_end
                || !is_valid_sgr(&span.sgr)
            {
                return Vec::new();
            }
            previous_end = raw_end;
            while unit_index < units.len() && units[unit_index].1 <= raw_start {
                unit_index += 1;
            }
            let start = units
                .get(unit_index)
                .filter(|(idx, _, _)| *idx < raw_start)
                .map_or(raw_start, |(idx, _, _)| *idx);
            let mut end = raw_end;
            let mut next_unit = unit_index;
            while let Some(&(_, unit_end, _)) = units.get(next_unit) {
                if raw_end < unit_end {
                    end = unit_end;
                    next_unit += 1;
                    break;
                }
                if raw_end == unit_end {
                    next_unit += 1;
                    break;
                }
                next_unit += 1;
            }
            if start >= end || normalized_end > start {
                return Vec::new();
            }
            span.start = start;
            span.end = end;
            normalized_end = end;
            unit_index = next_unit;
        }
        spans
    }

    /// Move screen line.
    pub(crate) fn move_screen_line(
        &mut self,
        prompt_width: usize,
        columns: usize,
        rows: isize,
        options: RenderOptions<'_>,
    ) {
        let columns = columns.max(1);
        let positions = self
            .display_buffer(&[])
            .screen_positions(prompt_width, columns, options);
        let Some(&(current_row, current_col)) = positions
            .iter()
            .find_map(|(idx, pos)| (*idx == self.point).then_some(pos))
        else {
            return;
        };
        let target_row = if rows < 0 {
            current_row.saturating_sub(rows.unsigned_abs())
        } else {
            current_row.saturating_add(rows as usize)
        };
        let mut best: Option<(usize, usize)> = None;
        for (idx, (row, col)) in positions {
            if row != target_row {
                continue;
            }
            if col >= current_col {
                self.point = idx;
                return;
            }
            // Lower-column fallback keeps the nearest cell: interior bytes
            // of a valid scalar share the scalar-start cell, so only a
            // strictly nearer column replaces the candidate. This retains
            // the first byte index at each cell, which `screen_positions`
            // orders as the scalar boundary.
            match best {
                Some((best_col, _)) if col <= best_col => {}
                _ => best = Some((col, idx)),
            }
        }
        if let Some((_, idx)) = best {
            self.point = idx;
        }
    }

    /// Indivisible display units on the prompt's absolute tab-stop basis.
    #[cfg(test)]
    pub(crate) fn horizontal_line(
        &self,
        mark: Option<usize>,
        options: RenderOptions<'_>,
        base_col: usize,
    ) -> crate::display::horizontal::DisplayLine {
        self.display_buffer(&[])
            .horizontal_line(mark, options, base_col, &[])
    }

    /// Render text.
    ///
    /// `base_col` is the unwrapped absolute column where buffer display
    /// starts (the prompt last-line width); TAB stops count from it, sharing
    /// the basis with `screen_positions`.
    pub(crate) fn render_text(
        &self,
        mark: Option<usize>,
        options: RenderOptions<'_>,
        base_col: usize,
    ) -> (String, usize) {
        self.display_buffer(&[])
            .render_text(mark, options, base_col, &[])
    }

    /// Display-only prefix ending before output would advance past `rows`.
    pub(crate) fn wrapped_prefix(
        &self,
        prompt_width: usize,
        columns: usize,
        rows: usize,
        options: RenderOptions<'_>,
    ) -> (Self, usize) {
        let positions = self
            .display_buffer(&[])
            .screen_positions(prompt_width, columns, options);
        let mut end = 0;
        let mut end_row = prompt_width / columns;
        for (_, next, unit) in decoded_units(&self.bytes) {
            // The table has one entry per byte index, including interiors.
            let (_, (row, col)) = positions[next];
            // A full last row leaves a pending wrap; a literal newline
            // would actually move the cursor off that row.
            if row >= rows && (row != rows || col != 0 || matches!(unit, DecodedUnit::Char('\n'))) {
                break;
            }
            end = next;
            end_row = row;
        }
        let mut prefix = Self::from_bytes(self.bytes[..end].to_vec());
        prefix.set_point(self.point);
        (prefix, end_row)
    }

    pub(crate) fn rendered_rows_and_point(
        &self,
        prompt_width: usize,
        columns: usize,
        options: RenderOptions<'_>,
    ) -> (usize, usize, usize) {
        self.display_buffer(&[])
            .rendered_rows_and_point(prompt_width, columns, options)
    }

    /// Screen (row, column) for a buffer byte index, wrapping at `columns`.
    pub(crate) fn rendered_position(
        &self,
        target: usize,
        prompt_width: usize,
        columns: usize,
        options: RenderOptions<'_>,
    ) -> (usize, usize) {
        let columns = columns.max(1);
        let target = target.min(self.bytes.len());
        let mut found = None;
        self.display_buffer(&[]).walk_screen_positions(
            prompt_width,
            columns,
            options,
            |idx, pos| {
                if found.is_none() && idx == target {
                    found = Some(pos);
                }
            },
        );
        found.unwrap_or((0, prompt_width % columns))
    }

    fn region(&self, mark: Option<usize>, active: bool) -> Option<(usize, usize)> {
        if !active {
            return None;
        }
        let mark = self.clamp_boundary(mark?);
        let start = mark.min(self.point);
        let end = mark.max(self.point);
        (start != end).then_some((start, end))
    }
}

#[derive(Debug, Clone)]
enum RenderUnitKind<'a> {
    Decoded(DecodedUnit),
    Cluster {
        text: &'a str,
        first_scalar_len: usize,
        width: usize,
    },
}

#[derive(Debug, Clone)]
struct RenderUnit<'a> {
    start: usize,
    end: usize,
    kind: RenderUnitKind<'a>,
}

impl RenderUnit<'_> {
    fn point_offset(&self, point: usize, options: &RenderOptions<'_>) -> usize {
        match &self.kind {
            RenderUnitKind::Cluster {
                first_scalar_len,
                width,
                ..
            } => {
                if point - self.start < *first_scalar_len {
                    0
                } else {
                    *width
                }
            }
            RenderUnitKind::Decoded(DecodedUnit::Char(ch))
                if renders_byte_split(*ch, options.byte_oriented, options.utf8_locale) =>
            {
                byte_split_prefix_width(*ch, point - self.start, options.output_meta)
            }
            RenderUnitKind::Decoded(_) => 0,
        }
    }
}

fn push_render_units<'a>(
    bytes: &'a [u8],
    base: usize,
    character_mode: bool,
    out: &mut Vec<RenderUnit<'a>>,
) {
    let mut units = decoded_units(bytes).peekable();
    while let Some((idx, next, unit)) = units.next() {
        if character_mode
            && let DecodedUnit::Char(ch) = unit
            && !ch.is_control()
        {
            let mut run_end = next;
            while let Some(&(_, peek_end, DecodedUnit::Char(next_ch))) = units.peek() {
                if next_ch.is_control() {
                    break;
                }
                units.next();
                run_end = peek_end;
            }
            let text = std::str::from_utf8(&bytes[idx..run_end])
                .expect("a run of decoded characters is valid UTF-8");
            for (offset, cluster) in text.grapheme_indices(true) {
                let start = base + idx + offset;
                let end = start + cluster.len();
                let first = cluster.chars().next().expect("graphemes are nonempty");
                let first_scalar_len = first.len_utf8();
                let kind = if cluster.len() == first_scalar_len {
                    RenderUnitKind::Decoded(DecodedUnit::Char(first))
                } else {
                    RenderUnitKind::Cluster {
                        text: cluster,
                        first_scalar_len,
                        width: cluster_width(cluster),
                    }
                };
                out.push(RenderUnit { start, end, kind });
            }
            continue;
        }
        out.push(RenderUnit {
            start: base + idx,
            end: base + next,
            kind: RenderUnitKind::Decoded(unit),
        });
    }
}

fn snap_region_to_units(
    region: Option<(usize, usize)>,
    units: &[RenderUnit<'_>],
) -> Option<(usize, usize)> {
    let (mut start, mut end) = region?;
    for unit in units {
        if unit.start < start && start < unit.end {
            start = unit.start;
        }
        if unit.start < end && end < unit.end {
            end = unit.end;
        }
    }
    Some((start, end))
}

/// Temporary display buffer, with the suffix logically appended after the edit line.
/// Decode the two segments separately so a hint cannot change the last input
/// glyph or the cursor geometry by completing a partial UTF-8 sequence.
/// The active region belongs only to the first segment, even if it ends
/// inside a decoded scalar.
pub(crate) struct DisplayBuffer<'a> {
    line: &'a LineBuffer,
    pub(crate) point: usize,
    suffix: &'a [u8],
}

impl DisplayBuffer<'_> {
    fn len(&self) -> usize {
        self.line.bytes.len() + self.suffix.len()
    }

    fn render_units(&self, options: RenderOptions<'_>) -> Vec<RenderUnit<'_>> {
        let character_mode = !options.byte_oriented && options.utf8_locale;
        let line_end = self.line.bytes.len();
        let mut units = Vec::new();
        push_render_units(&self.line.bytes, 0, character_mode, &mut units);
        push_render_units(self.suffix, line_end, character_mode, &mut units);
        units
    }

    /// Visit the screen position of every buffer byte index in order, as the
    /// full position table would record it: index 0 first, then each unit's
    /// interior bytes and its end.
    fn walk_screen_positions(
        &self,
        prompt_width: usize,
        columns: usize,
        options: RenderOptions<'_>,
        mut visit: impl FnMut(usize, (usize, usize)),
    ) {
        let mut row = prompt_width / columns;
        let mut col = prompt_width % columns;
        // Unwrapped absolute column from line start; TAB expansion shares
        // this basis with `render_text` so cursor math and output agree.
        let mut abs_col = prompt_width;
        visit(0, (row, col));
        let mut display = String::new();
        for unit in self.render_units(options.clone()) {
            let start_row = row;
            let start_col = col;
            match &unit.kind {
                RenderUnitKind::Cluster {
                    width,
                    first_scalar_len,
                    ..
                } => {
                    let (added, next_col) = advance_cell(col, *width, columns);
                    row += added;
                    col = next_col;
                    abs_col += *width;
                    // Scalar boundaries inside a grapheme share the trailing
                    // cell; bytes inside a scalar keep the scalar-start cell.
                    let first_scalar_end = unit.start + first_scalar_len;
                    for interior in (unit.start + 1)..unit.end {
                        visit(
                            interior,
                            if interior < first_scalar_end {
                                (start_row, start_col)
                            } else {
                                (row, col)
                            },
                        );
                    }
                    visit(unit.end, (row, col));
                }
                RenderUnitKind::Decoded(decoded) => {
                    display.clear();
                    match decoded {
                        DecodedUnit::Char(ch) => push_display_char(
                            &mut display,
                            *ch,
                            options.output_meta,
                            options.byte_oriented,
                            options.utf8_locale,
                            abs_col,
                        ),
                        DecodedUnit::Raw(byte) => {
                            push_display_raw_byte(&mut display, *byte, options.output_meta)
                        }
                    }
                    for rendered in display.chars() {
                        if rendered == '\n' {
                            row += 1;
                            col = 0;
                            // A newline also restarts the tab-stop basis like a row.
                            abs_col = 0;
                            continue;
                        }
                        let (added, next) = advance_cell(col, char_width(rendered), columns);
                        row += added;
                        col = next;
                        abs_col += char_width(rendered);
                    }
                    // Byte-wise motion can rest inside a valid UTF-8 sequence.
                    // Record each interior byte so point lookups stay exact;
                    // the rendered bytes are unchanged, only the position
                    // table gains entries. UTF-8 scalar rendering keeps the
                    // scalar start; byte-split rendering advances by the
                    // rendered prefix.
                    let idx = unit.start;
                    let next = unit.end;
                    if next > idx + 1 {
                        if let DecodedUnit::Char(ch) = decoded
                            && renders_byte_split(*ch, options.byte_oriented, options.utf8_locale)
                        {
                            let byte_len = next - idx;
                            for prefix_len in 1..byte_len {
                                let prefix =
                                    byte_split_prefix(*ch, prefix_len, options.output_meta);
                                let mut row_k = start_row;
                                let mut col_k = start_col;
                                for rendered in prefix.chars() {
                                    let (added, next_col) =
                                        advance_cell(col_k, char_width(rendered), columns);
                                    row_k += added;
                                    col_k = next_col;
                                }
                                visit(idx + prefix_len, (row_k, col_k));
                            }
                        } else {
                            for interior in (idx + 1)..next {
                                visit(interior, (start_row, start_col));
                            }
                        }
                    }
                    visit(next, (row, col));
                }
            }
        }
    }

    fn screen_positions(
        &self,
        prompt_width: usize,
        columns: usize,
        options: RenderOptions<'_>,
    ) -> Vec<(usize, (usize, usize))> {
        let mut positions = Vec::new();
        self.walk_screen_positions(prompt_width, columns, options, |idx, pos| {
            positions.push((idx, pos));
        });
        positions
    }

    pub(crate) fn horizontal_line(
        &self,
        mark: Option<usize>,
        options: RenderOptions<'_>,
        base_col: usize,
        highlights: &[HighlightSpan],
    ) -> crate::display::horizontal::DisplayLine {
        let mut line = crate::display::horizontal::DisplayLine::default();
        let units = self.render_units(options.clone());
        let region = snap_region_to_units(self.line.region(mark, options.active_region), &units);
        let mut highlight_index = 0;
        let mut current_highlight = None;
        let mut region_active = false;
        for unit in &units {
            let idx = unit.start;
            let next = unit.end;
            while highlights
                .get(highlight_index)
                .is_some_and(|span| span.end <= idx)
            {
                highlight_index += 1;
            }
            let highlight = highlights
                .get(highlight_index)
                .filter(|span| span.start < next && span.end > idx)
                .map(|_| highlight_index);
            if Some(idx) == region.map(|(start, _)| start) {
                if current_highlight.take().is_some() {
                    line.push_hidden("\x1b[0m".to_string());
                }
                line.push_hidden(bytes_lossless(options.active_region_start.as_ref()));
                region_active = true;
            } else if region.is_some_and(|(_, end)| end == idx)
                || (region_active && idx == self.line.bytes.len())
            {
                line.push_hidden(bytes_lossless(options.active_region_end.as_ref()));
                region_active = false;
                if let Some(index) = highlight {
                    line.push_hidden(highlights[index].sgr.clone());
                    current_highlight = Some(index);
                }
            }
            if !region_active && current_highlight != highlight {
                if current_highlight.take().is_some() {
                    line.push_hidden("\x1b[0m".to_string());
                }
                if let Some(index) = highlight {
                    line.push_hidden(highlights[index].sgr.clone());
                    current_highlight = Some(index);
                }
            }
            if idx == self.point {
                line.point = line.width;
            } else if self.point > idx && self.point < next {
                line.point = line.width + unit.point_offset(self.point, &options);
            }
            // Keep horizontal mode on one row even for quoted newlines.
            let (display, width) = match &unit.kind {
                RenderUnitKind::Cluster { text, width, .. } => (escape_raw_marker(text), *width),
                RenderUnitKind::Decoded(decoded) => {
                    let display = match decoded {
                        DecodedUnit::Char('\n') => "^J".to_string(),
                        DecodedUnit::Char(ch) => display_char(
                            *ch,
                            options.output_meta,
                            options.byte_oriented,
                            options.utf8_locale,
                            base_col + line.width,
                        ),
                        DecodedUnit::Raw(byte) => display_raw_byte(*byte, options.output_meta),
                    };
                    let width = display.chars().map(char_width).sum();
                    (display, width)
                }
            };
            let bytes = next - idx;
            line.push_buffer_cell(display, width, bytes);
        }
        if self.point == self.len() {
            line.point = line.width;
        }
        line.point_bytes = self.point;
        if region.is_some_and(|(_, end)| end == self.len()) {
            line.push_hidden(bytes_lossless(options.active_region_end.as_ref()));
        }
        if current_highlight.is_some() {
            line.push_hidden("\x1b[0m".to_string());
        }
        line
    }

    pub(crate) fn render_text(
        &self,
        mark: Option<usize>,
        options: RenderOptions<'_>,
        base_col: usize,
        highlights: &[HighlightSpan],
    ) -> (String, usize) {
        let units = self.render_units(options.clone());
        let region = snap_region_to_units(self.line.region(mark, options.active_region), &units);
        let mut out = String::new();
        let mut width = 0;
        let mut point_width = 0;
        // TAB stops share the `screen_positions` basis: the unwrapped
        // absolute column from line start, restarted after each newline.
        let mut tab_col = base_col;
        let mut highlight_index = 0;
        let mut current_highlight = None;
        let mut region_active = false;
        for unit in &units {
            let idx = unit.start;
            let next = unit.end;
            while highlights
                .get(highlight_index)
                .is_some_and(|span| span.end <= idx)
            {
                highlight_index += 1;
            }
            let highlight = highlights
                .get(highlight_index)
                .filter(|span| span.start < next && span.end > idx)
                .map(|_| highlight_index);
            if Some(idx) == region.map(|(start, _)| start) {
                if current_highlight.take().is_some() {
                    out.push_str("\x1b[0m");
                }
                append_bytes_lossless(&mut out, options.active_region_start.as_ref());
                region_active = true;
            } else if region.is_some_and(|(_, end)| end == idx)
                || (region_active && idx == self.line.bytes.len())
            {
                append_bytes_lossless(&mut out, options.active_region_end.as_ref());
                region_active = false;
                if let Some(index) = highlight {
                    out.push_str(&highlights[index].sgr);
                    current_highlight = Some(index);
                }
            }
            if !region_active && current_highlight != highlight {
                if current_highlight.take().is_some() {
                    out.push_str("\x1b[0m");
                }
                if let Some(index) = highlight {
                    out.push_str(&highlights[index].sgr);
                    current_highlight = Some(index);
                }
            }
            if idx == self.point {
                point_width = width;
            } else if self.point > idx && self.point < next {
                point_width = width + unit.point_offset(self.point, &options);
            }
            match &unit.kind {
                RenderUnitKind::Cluster { text, width: w, .. } => {
                    let w = *w;
                    width += w;
                    tab_col += w;
                    push_escaped_raw_marker(&mut out, text);
                }
                RenderUnitKind::Decoded(decoded) => {
                    let start = out.len();
                    match decoded {
                        DecodedUnit::Char(ch) => push_display_char(
                            &mut out,
                            *ch,
                            options.output_meta,
                            options.byte_oriented,
                            options.utf8_locale,
                            tab_col,
                        ),
                        DecodedUnit::Raw(byte) => {
                            push_display_raw_byte(&mut out, *byte, options.output_meta)
                        }
                    }
                    if matches!(decoded, DecodedUnit::Char('\n')) {
                        tab_col = 0;
                        continue;
                    }
                    let w = out[start..].chars().map(char_width).sum::<usize>();
                    width += w;
                    tab_col += w;
                }
            }
        }
        if self.point == self.len() {
            point_width = width;
        }
        if region.is_some_and(|(_, end)| end == self.len()) {
            append_bytes_lossless(&mut out, options.active_region_end.as_ref());
        }
        if current_highlight.is_some() {
            out.push_str("\x1b[0m");
        }
        (out, point_width)
    }

    /// Rendered rows and point.
    pub(crate) fn rendered_rows_and_point(
        &self,
        prompt_width: usize,
        columns: usize,
        options: RenderOptions<'_>,
    ) -> (usize, usize, usize) {
        let mut point_position = None;
        let mut total_row = 0;
        self.walk_screen_positions(prompt_width, columns.max(1), options, |idx, (row, col)| {
            if point_position.is_none() && idx == self.point {
                point_position = Some((row, col));
            }
            total_row = row;
        });
        let (point_row, point_col) = point_position.unwrap_or((0, 0));
        (total_row, point_row, point_col)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_meta_uses_locale_and_preserves_raw_invalid_bytes() {
        let raw_invalid = display_raw_byte(0xff, true);
        assert_eq!(rendered_string_to_bytes(&raw_invalid), vec![0xff]);
        assert_eq!(display_raw_byte(0xff, false), "\\377");
        assert_eq!(display_raw_byte(0x01, true), "\\001");

        assert_eq!(display_char('é', false, false, true, 0), "é");
        assert_eq!(display_char('é', false, false, false, 0), "\\303\\251");
        let raw_c_locale = display_char('é', true, false, false, 0);
        assert_eq!(rendered_string_to_bytes(&raw_c_locale), "é".as_bytes());
        let raw_byte_oriented = display_char('é', true, true, true, 0);
        assert_eq!(rendered_string_to_bytes(&raw_byte_oriented), "é".as_bytes());
        assert_eq!(display_char('é', false, true, true, 0), "\\303\\251");
        assert_eq!(display_char('\x01', false, false, true, 0), "^A");
        assert_eq!(display_char('\x7f', false, false, true, 0), "^?");
    }

    #[test]
    fn a_private_use_character_is_not_read_as_a_raw_byte() {
        // An application may use the private-use area for its own glyphs.
        // Such a character is written as itself, so the bytes the terminal
        // receives are the character's own.
        for ch in ['\u{e000}', '\u{e0b0}', '\u{e0ff}'] {
            let rendered = display_char(ch, true, false, true, 0);
            assert_eq!(rendered, ch.to_string());
            assert_eq!(
                rendered_string_to_bytes(&rendered),
                ch.to_string().into_bytes()
            );
        }
    }

    #[test]
    fn a_raw_byte_next_to_a_private_use_character_keeps_both() {
        let raw = display_raw_byte(0xff, true);
        let text = format!("{raw}\u{e0ff}{raw}");
        assert_eq!(
            rendered_string_to_bytes(&text),
            vec![0xff, 0xee, 0x83, 0xbf, 0xff]
        );
    }

    #[test]
    fn search_query_invalid_byte_keeps_its_lossless_representation() {
        let (rendered, columns) = display_search_query_bytes(b"a\xff\x1b", 0);
        assert_eq!(rendered, format!("a{}^[", raw_byte_text(0xff)));
        assert_eq!(columns, 4);
        assert_eq!(
            rendered_string_to_bytes(&rendered),
            vec![b'a', 0xff, b'^', b'[']
        );
    }

    #[test]
    fn search_query_literal_tab_writes_the_byte_and_three_cursor_moves() {
        // Bash 5.3 / Readline 8.3 PTY: a quoted TAB in the search query is
        // written raw and followed by three CSI-C moves at every start
        // column. Ordinary buffer TAB expansion still writes spaces.
        let (rendered, columns) = display_search_query_bytes(b"\t", 26);
        assert_eq!(rendered, "\t\x1b[C\x1b[C\x1b[C");
        assert_eq!(rendered_string_to_bytes(&rendered), b"\t\x1b[C\x1b[C\x1b[C");
        assert_eq!(columns, 9);

        let (rendered, columns) = display_search_query_bytes(b"a\tb", 26);
        assert_eq!(rendered, "a\t\x1b[C\x1b[C\x1b[Cb");
        assert_eq!(columns, 10);

        // The tab stop for a second TAB counts the first one's cursor moves.
        let (rendered, columns) = display_search_query_bytes(b"\t\t", 26);
        assert_eq!(rendered, "\t\x1b[C\x1b[C\x1b[C\t\x1b[C\x1b[C\x1b[C");
        assert_eq!(columns, 17);
        assert_eq!(display_char('\t', false, false, true, 26), "      ");
    }

    #[test]
    fn the_raw_byte_marker_is_escaped_in_genuine_text() {
        // The marker is a character an application may use in its own text,
        // so a genuine one is written twice and read back as one.
        let escaped = escape_raw_marker("a\u{200b}b");
        assert_eq!(rendered_string_to_bytes(&escaped), "a\u{200b}b".as_bytes());
        // A marked byte beside a genuine marker is still one byte.
        let marked = format!("{RAW_BYTE_MARKER}{RAW_BYTE_MARKER}");
        assert_eq!(
            rendered_string_to_bytes(&marked),
            RAW_BYTE_MARKER.to_string().into_bytes()
        );
    }
}
