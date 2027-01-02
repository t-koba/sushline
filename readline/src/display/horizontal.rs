//! Stateful, cell-based single-line redisplay. The prompt and buffer share a
//! viewport; indicators replace cells, rather than being added to its width.

use crate::buffer::{RAW_BYTE_MARKER, bytes_lossless, rendered_string_to_bytes};
use crate::width::{advance_cell, char_width, cluster_width};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Default)]
pub(crate) struct HorizontalViewport {
    /// The scrolled-off buffer bytes: the visible text starts here.
    offset: usize,
    /// The cell margin that precedes the visible text.
    margin: usize,
    visible: Range<usize>,
    /// Physical cells emitted before the first complete visible buffer unit.
    split_columns: usize,
    /// Cursor byte index at the preceding layout, for incremental UTF-8 input.
    last_point_bytes: usize,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DisplayLine {
    units: Vec<Unit>,
    text: String,
    prefix: String,
    pub(crate) width: usize,
    pub(crate) point: usize,
    /// The cursor's byte offset in the buffer text.
    pub(crate) point_bytes: usize,
    /// The prompt's visible byte width: GNU measures the whole line in
    /// bytes, so a multibyte prompt reaches the scroll edge before its cell
    /// width does.
    pub(crate) prompt_bytes: usize,
}

#[derive(Debug, Clone)]
struct Unit {
    /// Length in the contiguous rendered text, not the original buffer.
    len: usize,
    width: usize,
    /// The buffer bytes the unit covers; zero for prompt and hidden text.
    bytes: usize,
    hidden: bool,
    /// Contiguous plain ASCII buffer cells have identical byte/text/cell offsets.
    linear_ascii: bool,
}

impl Unit {
    fn is_linear_buffer(&self) -> bool {
        self.linear_ascii
    }
}

impl DisplayLine {
    fn cells(&self) -> impl Iterator<Item = (&Unit, &str)> {
        let mut text = self.text.as_str();
        self.units.iter().map(move |unit| {
            let (cell, rest) = text.split_at(unit.len);
            text = rest;
            (unit, cell)
        })
    }

    fn push_unit(
        &mut self,
        len: usize,
        width: usize,
        bytes: usize,
        hidden: bool,
        linear_ascii: bool,
    ) {
        self.units.push(Unit {
            len,
            width,
            bytes,
            hidden,
            linear_ascii,
        });
        self.width += width;
    }

    /// Count terminal bytes, not rendered-text bytes: a marked raw byte
    /// takes one byte on the wire. Zero-width marks remain visible units.
    pub(crate) fn push_cell(&mut self, text: &str, width: usize) {
        self.prompt_bytes += rendered_string_to_bytes(text).len();
        self.text.push_str(text);
        self.push_unit(text.len(), width, 0, false, false);
    }

    pub(crate) fn push_geometry_width(&mut self, width: usize) {
        for _ in 0..width {
            self.push_unit(0, 1, 0, false, false);
        }
    }

    pub(crate) fn push_buffer_cell(
        &mut self,
        bytes: usize,
        render: impl FnOnce(&mut String) -> usize,
    ) {
        let start = self.text.len();
        let width = render(&mut self.text);
        let text = &self.text[start..];
        let len = text.len();
        let linear = width > 0 && bytes == len && width == len && text.is_ascii();
        let joins_previous = linear && self.units.last().is_some_and(Unit::is_linear_buffer);
        if joins_previous {
            let previous = self.units.last_mut().expect("checked above");
            previous.len += len;
            previous.width += width;
            previous.bytes += bytes;
            self.width += width;
        } else {
            self.push_unit(len, width, bytes, false, linear);
        }
    }

    pub(crate) fn push_hidden(&mut self, text: &str) {
        if text.contains('\n') {
            self.finish_prompt_line(text);
        } else {
            self.text.push_str(text);
            self.push_unit(text.len(), 0, 0, true, false);
        }
    }

    /// Prompt text: count unmarked ANSI sequences as logical prompt width
    /// while emitting their complete bytes. A carriage return starts a new
    /// physical column origin for the horizontal layout. Explicit Readline
    /// hidden spans are supplied separately by the prompt parser at zero width.
    pub(crate) fn push_prompt_text(&mut self, text: &str) {
        let mut chars = text.char_indices().peekable();
        let mut run = String::new();
        while let Some((start, ch)) = chars.next() {
            if ch == '\n' {
                self.push_text_run(&mut run);
                self.finish_prompt_line("\n");
            } else if ch == '\r' {
                self.push_text_run(&mut run);
                self.finish_prompt_line("\r");
            } else if ch == '\x1b' {
                self.push_text_run(&mut run);
                match chars.next().map(|(_, ch)| ch) {
                    Some('[') => {
                        for (_, ch) in chars.by_ref() {
                            if ('@'..='~').contains(&ch) {
                                break;
                            }
                        }
                    }
                    Some(']') => {
                        let mut previous = '\0';
                        for (_, ch) in chars.by_ref() {
                            if ch == '\x07' || (previous == '\x1b' && ch == '\\') {
                                break;
                            }
                            previous = ch;
                        }
                    }
                    _ => {}
                }
                let end = chars.peek().map_or(text.len(), |(idx, _)| *idx);
                self.push_prompt_escape(&text[start..end]);
            } else if ch == RAW_BYTE_MARKER {
                self.push_text_run(&mut run);
                let width = match chars.peek().map(|(_, next)| *next) {
                    Some(RAW_BYTE_MARKER) => {
                        chars.next();
                        0
                    }
                    Some(next) if (0xe000..=0xe0ff).contains(&(next as u32)) => {
                        chars.next();
                        1
                    }
                    _ => 0,
                };
                let end = chars.peek().map_or(text.len(), |(idx, _)| *idx);
                self.push_cell(&text[start..end], width);
            } else {
                // Controls are single-scalar grapheme clusters, so the run
                // measures them at their scalar width like any other cell.
                run.push(ch);
            }
        }
        self.push_text_run(&mut run);
    }

    fn push_text_run(&mut self, run: &mut String) {
        if run.is_empty() {
            return;
        }
        for cluster in UnicodeSegmentation::graphemes(run.as_str(), true) {
            self.push_cell(cluster, cluster_width(cluster));
        }
        run.clear();
    }

    /// Unmarked prompt escape: logical columns count like `Prompt::width`
    /// (ESC counts as one, other bytes by cell width) while the complete
    /// sequence replays verbatim. Never split the sequence when clipping.
    fn push_prompt_escape(&mut self, text: &str) {
        self.prompt_bytes += rendered_string_to_bytes(text).len();
        if text.contains('\n') {
            self.finish_prompt_line(text);
            return;
        }
        let width: usize = text
            .chars()
            .map(|ch| if ch == '\x1b' { 1 } else { char_width(ch) })
            .sum();
        self.text.push_str(text);
        self.push_unit(text.len(), width, 0, true, false);
    }

    fn finish_prompt_line(&mut self, suffix: &str) {
        self.prefix.push_str(&self.text);
        self.text.clear();
        self.units.clear();
        self.prefix.push_str(suffix);
        self.width = 0;
        // The scroll edge belongs to the final physical prompt row, so the
        // bytes before a newline or carriage return do not count towards it.
        self.prompt_bytes = 0;
    }

    /// Treat a composed prompt as the scrollable text itself, as GNU does
    /// for the prompt-only named-command line in horizontal mode.
    pub(crate) fn scroll_all_as_buffer(&mut self) {
        self.point_bytes = 0;
        let mut text = self.text.as_str();
        for unit in &mut self.units {
            let (cell, rest) = text.split_at(unit.len);
            text = rest;
            if !unit.hidden {
                let bytes = rendered_string_to_bytes(cell).len();
                self.point_bytes += bytes;
                if unit.width > 0 {
                    unit.bytes = bytes;
                }
            }
        }
        self.point = self.width;
        self.prompt_bytes = 0;
    }

    /// Replace the visible prompt cells on the final row while retaining its
    /// hidden terminal controls, then append another prompt line.
    pub(crate) fn replace_prompt_text(&mut self, replacement: Self) {
        self.text = self
            .cells()
            .filter(|(unit, _)| unit.hidden)
            .map(|(_, text)| text)
            .collect();
        self.units.clear();
        if !self.text.is_empty() {
            self.push_unit(self.text.len(), 0, 0, true, false);
        }
        self.width = 0;
        self.point = 0;
        self.point_bytes = 0;
        self.prompt_bytes = 0;
        self.append(replacement);
    }

    /// Unwrapped absolute column where the buffer starts when this prompt
    /// is drawn from `origin` on a `columns` display.
    ///
    /// Per-cell widths preserve explicitly hidden spans at zero width while
    /// unmarked escapes keep their logical columns; a prompt TAB moves to
    /// the next stop without wrapping and explicit CR/LF restart at column
    /// zero. A wide cell that cannot fit at the origin wraps before the
    /// glyph, so the base agrees with the frame measurement.
    pub(crate) fn buffer_base_from_origin(
        &self,
        origin: usize,
        columns: usize,
        tab_interval: usize,
    ) -> usize {
        let columns = columns.max(1);
        let tab_interval = tab_interval.max(1);
        let mut row = 0usize;
        let mut col = if self.prefix.is_empty() {
            origin.min(columns.saturating_sub(1))
        } else {
            0
        };
        let mut pending_wrap = false;
        for (unit, text) in self.cells() {
            if text.contains(['\r', '\n']) {
                row = 0;
                col = 0;
                pending_wrap = false;
                continue;
            }
            // A prompt TAB moves to the next stop without wrapping; realize
            // a deferred wide wrap first, like terminal output measurement.
            if !unit.hidden && text == "\t" {
                if pending_wrap {
                    row = row.saturating_sub(1);
                    col = columns - 1;
                    pending_wrap = false;
                }
                col = ((col / tab_interval) + 1) * tab_interval;
                col = col.min(columns - 1);
                continue;
            }
            if unit.hidden && unit.width > 0 {
                // Unmarked ANSI sequences are one clipping unit but their
                // logical columns are separate cells. A whole sequence must
                // not wrap atomically like a wide glyph.
                for ch in text.chars() {
                    let width = if ch == '\x1b' { 1 } else { char_width(ch) };
                    let (added, next) = advance_cell(col, width, columns);
                    row += added;
                    col = next;
                    if width > 0 {
                        pending_wrap = col == 0;
                    }
                }
                continue;
            }
            let (added, next) = advance_cell(col, unit.width, columns);
            row += added;
            col = next;
            if unit.width > 0 {
                pending_wrap = col == 0;
            }
        }
        row * columns + col
    }

    /// The prompt bytes represented by this display line.
    pub(crate) fn rendered_text(&self) -> String {
        let mut text = self.prefix.clone();
        text.push_str(&self.text);
        text
    }

    pub(crate) fn append(&mut self, other: Self) {
        if !other.prefix.is_empty() {
            self.finish_prompt_line(&other.prefix);
        }
        self.point = self.width + other.point;
        self.point_bytes = other.point_bytes;
        self.prompt_bytes += other.prompt_bytes;
        self.width += other.width;
        self.text.push_str(&other.text);
        self.units.extend(other.units);
    }
}

impl HorizontalViewport {
    pub(crate) fn layout(&mut self, line: &DisplayLine, columns: usize) -> (String, usize) {
        let previous_point_bytes = self.last_point_bytes;
        // Leave the final terminal cell unused: neither output nor cursor
        // placement should trigger automatic wrapping in horizontal mode.
        let capacity = columns.saturating_sub(1);
        self.split_columns = 0;
        if capacity == 0 {
            // With no displayable cells, there is no viewport to preserve.
            // Reset both coordinates so a later resize cannot reuse a margin
            // that no longer matches the cleared byte offset.
            self.offset = 0;
            self.margin = 0;
            self.visible = 0..0;
            self.last_point_bytes = line.point_bytes;
            return (line.prefix.clone(), 0);
        }
        let edge = columns.saturating_sub(2).max(1);
        let third = (edge / 3).max(1);
        // Bash 5.3 ASCII PTY checkpoints activate at columns-2, but restore
        // the full line after shrinking to columns-4. Keep that hysteresis:
        // merely fitting the row, or moving point below the activation edge,
        // must not discard a scrolled window. Scroll roughly a third of the
        // screen; a large jump (or batch) differs from repeated small steps.
        let scroll = (2 * third).min(capacity);
        let margin = self.margin;
        let restoring_prompt = margin > 0 && line.point <= margin + third && line.point < edge;
        if line.width <= columns.saturating_sub(4) {
            self.set_margin(line, 0);
        } else if line.point <= margin + third {
            // At 80 columns, the normalized margin is 50: Bash keeps it at
            // logical points 79/78/77, but restores the prompt at point 76.
            self.set_margin(
                line,
                if line.point < edge {
                    0
                } else {
                    line.point - third
                },
            );
        } else if self.offset == 0 && line.prompt_bytes + line.point_bytes >= edge {
            // The cursor's byte position in the whole line reached the edge:
            // the window starts, and the last bytes of the line stay visible.
            self.set_offset(line, line.point_bytes.saturating_sub(scroll - 1));
        } else if self.offset > 0 && line.point_bytes - self.offset >= edge - 1 {
            // The window exists and the cursor left it: GNU counts the
            // scroll offset in bytes, so a multibyte tail scrolls further
            // than its cell width alone suggests.
            self.set_offset(line, line.point_bytes.saturating_sub(scroll - 1));
        }
        let completed_wide_unit_bytes = line
            .units
            .iter()
            .rev()
            .find(|unit| unit.bytes > 0)
            .filter(|unit| unit.width == 2 && unit.bytes == 3)
            .map(|unit| unit.bytes);
        if let Some(bytes) = completed_wide_unit_bytes.filter(|_| {
            self.offset > 0
                && line.point == line.width
                && line.point_bytes == previous_point_bytes.saturating_add(1)
        }) {
            // In the bytewise wide-tail fixture, advance by all three UTF-8
            // bytes when the final byte completes the two-cell unit. Batch
            // input uses the ordinary layout path above.
            self.set_offset(line, self.offset.saturating_add(bytes));
        }
        let left = usize::from(self.margin > 0);
        let mut right = usize::from(line.width > self.margin + capacity && capacity > left);
        let start = self.margin + left;
        let mut end = self.margin + capacity - right;
        if restoring_prompt && line.point_bytes == 0 && left == 0 && self.offset == 0 && right > 0 {
            // The pinned wide-edge restoration is bounded by buffer bytes,
            // not display cells. Apply it only at the actual prompt point;
            // nonzero restored points must remain visible in rendered text.
            let byte_budget = end.saturating_sub(start).saturating_sub(line.prompt_bytes);
            end = Self::prefix_end_at_byte_budget(line, end, byte_budget);
        }
        let mut out = line.prefix.clone();
        if left > 0 {
            out.push('<');
        }
        let mut col = 0;
        let mut base_visible = false;
        let mut bytes = 0;
        for (unit, text) in line.cells() {
            let next = col + unit.width;
            let split = self.offset.saturating_sub(bytes);
            bytes += unit.bytes;
            if unit.hidden {
                // Replay hidden bytes even outside the window, including
                // resets after clipped text. Logical-width prompt escapes
                // advance the column but never clip or split; they keep the
                // preceding base visibility for combining marks.
                out.push_str(text);
            } else if unit.is_linear_buffer() {
                // Contiguous single-cell ASCII buffer cells share one unit;
                // slice the run at the same cell boundaries as individual
                // units without expanding it again for clipping.
                let visible_start = start.saturating_sub(col).min(unit.width);
                let visible_end = end.saturating_sub(col).min(unit.width);
                if visible_start < visible_end {
                    out.push_str(&text[visible_start..visible_end]);
                }
                base_visible = visible_start < visible_end && visible_end == unit.width;
            } else if unit.width == 0 {
                // Zero-width buffer marks follow the preceding base, even
                // across intervening hidden units.
                if base_visible {
                    out.push_str(text);
                }
            } else if split > 0
                && split < unit.bytes
                && text.len() == unit.bytes
                && text.chars().count() == 1
            {
                // A byte offset inside a rendered multibyte scalar retains
                // its continuation bytes. Use the existing raw-byte encoding,
                // not a sliced str or replacement text. The pinned wide-edge
                // fixture replays each remaining byte as one terminal cell.
                let suffix = &text.as_bytes()[split..];
                // These cells precede `start`, so reserve their space before
                // rendering complete units. They can also require a right
                // marker even when the logical cell window alone would fit.
                right = usize::from(
                    line.width > self.margin + capacity.saturating_sub(suffix.len())
                        && capacity > left,
                );
                self.split_columns = suffix.len().min(capacity - left - right);
                end = self.margin + capacity - right - self.split_columns;
                out.push_str(&bytes_lossless(&suffix[..self.split_columns]));
                base_visible = false;
            } else if col >= start && next <= end {
                out.push_str(text);
                base_visible = true;
            } else {
                base_visible = false;
                // Other cell boundaries still clip whole glyphs/expansions;
                // never split a caret pair, octal escape or prompt unit.
                let overlap = next.min(end).saturating_sub(col.max(start));
                out.extend(std::iter::repeat_n(' ', overlap));
            }
            col = next;
        }
        self.visible = start..end.min(line.width);
        if right > 0 {
            out.push('>');
        }
        let cursor = line
            .point
            .saturating_sub(self.margin)
            .saturating_add(self.split_columns)
            .min(capacity);
        self.last_point_bytes = line.point_bytes;
        (out, cursor)
    }

    /// End of the complete buffer prefix that fits the restored byte budget.
    fn prefix_end_at_byte_budget(line: &DisplayLine, cell_end: usize, byte_budget: usize) -> usize {
        let mut cell = 0;
        let mut bytes = 0;
        for unit in &line.units {
            let next = cell + unit.width;
            if unit.is_linear_buffer() {
                let cells_left = cell_end.saturating_sub(cell).min(unit.width);
                let bytes_left = byte_budget.saturating_sub(bytes).min(unit.bytes);
                let kept = cells_left.min(bytes_left);
                if kept < unit.width {
                    return cell + kept;
                }
            } else if next > cell_end {
                break;
            }
            bytes += unit.bytes;
            if bytes > byte_budget {
                return cell;
            }
            cell = next;
        }
        cell_end
    }

    /// Set the cell margin and the byte offset that matches it.
    fn set_margin(&mut self, line: &DisplayLine, margin: usize) {
        self.margin = margin;
        self.offset = if margin == 0 {
            0
        } else {
            self.offset_at_cell(line, margin + 1)
        };
    }

    /// Set the byte offset and the cell margin that matches it.
    fn set_offset(&mut self, line: &DisplayLine, offset: usize) {
        self.offset = offset;
        self.margin = self.margin_at_offset(line);
    }

    /// The cell margin that precedes the first complete buffer unit at the
    /// offset. Layout emits any split scalar's suffix separately, without
    /// changing the margin used for subsequent movement and restoration.
    fn margin_at_offset(&self, line: &DisplayLine) -> usize {
        let mut cell: usize = 0;
        let mut bytes: usize = 0;
        for unit in &line.units {
            if unit.bytes > 0 {
                if bytes >= self.offset {
                    return cell.saturating_sub(1);
                }
                if unit.is_linear_buffer() && self.offset <= bytes + unit.bytes {
                    return cell + self.offset - bytes - 1;
                }
            }
            cell += unit.width;
            bytes += unit.bytes;
        }
        cell.saturating_sub(1)
    }

    /// The byte offset of the buffer text at `cell`.
    fn offset_at_cell(&self, line: &DisplayLine, cell: usize) -> usize {
        let mut col: usize = 0;
        let mut bytes: usize = 0;
        for unit in &line.units {
            if unit.bytes > 0 {
                if col >= cell {
                    return bytes;
                }
                if unit.is_linear_buffer() && cell <= col + unit.width {
                    return bytes + cell - col;
                }
            }
            col += unit.width;
            bytes += unit.bytes;
        }
        bytes
    }

    /// Map a one-cell logical target in the last layout, excluding clipped
    /// cells and indicators. An invisible target is not clamped to another cell.
    pub(crate) fn visible_column(&self, position: usize) -> Option<usize> {
        self.visible
            .contains(&position)
            .then(|| position - self.margin + self.split_columns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::{LineBuffer, RenderOptions, rendered_string_to_bytes};
    use crate::prompt::{Prompt, PromptEscapes};
    use crate::width::visible_width;

    fn line(prompt: &str, text: &str, point: usize) -> DisplayLine {
        line_with(Prompt::new(prompt), text, point)
    }

    fn shell_line(prompt: &str, text: &str, point: usize) -> DisplayLine {
        line_with(
            Prompt::with_escapes(prompt, PromptEscapes::Shell),
            text,
            point,
        )
    }

    fn line_with(prompt: Prompt, text: &str, point: usize) -> DisplayLine {
        let mut line = prompt.horizontal_line();
        let mut buffer = LineBuffer::from(text);
        buffer.set_point(point);
        line.append(buffer.horizontal_line(None, RenderOptions::default(), prompt.width()));
        line
    }

    #[test]
    fn carriage_return_prompt_resets_horizontal_column_geometry() {
        let prompt = Prompt::new("abcd\r> ");
        assert_eq!(prompt.width(), 6);
        let mut line = prompt.horizontal_line();
        assert_eq!(line.prefix, "abcd\r");
        assert_eq!(line.width, 2);

        let mut buffer = LineBuffer::from("x");
        buffer.set_point(1);
        line.append(buffer.horizontal_line(None, RenderOptions::default(), 2));

        assert_eq!(
            HorizontalViewport::default().layout(&line, 24),
            ("abcd\r> x".to_owned(), 3)
        );

        let mut clipped_line = prompt.horizontal_line();
        let mut buffer = LineBuffer::from("0123456789");
        buffer.set_point(9);
        clipped_line.append(buffer.horizontal_line(None, RenderOptions::default(), 2));
        let (clipped, column) = HorizontalViewport::default().layout(&clipped_line, 8);
        assert!(clipped.starts_with("abcd\r<"), "{clipped:?}");
        assert!(column < 8);
    }

    #[test]
    fn horizontal_scroll_ascii_edges_and_return_to_prompt() {
        let mut viewport = HorizontalViewport::default();
        for len in 0..=90 {
            let text = "a".repeat(len);
            let result = viewport.layout(&line("SUSHLINE_READY>", &text, len), 80);
            if len == 90 {
                assert_eq!(result, (format!("<{}", "a".repeat(52)), 53));
            }
        }
        assert_eq!(
            viewport.layout(&line("SUSHLINE_READY>", &"a".repeat(90), 0), 80),
            (format!("SUSHLINE_READY>{}>", "a".repeat(63)), 15)
        );
        let text = "a".repeat(30);
        let mut viewport = HorizontalViewport::default();
        assert_eq!(
            viewport.layout(&line("P>", &text, 0), 12),
            (format!("P>{}>", "a".repeat(8)), 2)
        );
        assert_eq!(
            viewport.layout(&line("P>", &text, 8), 12),
            (format!("<{}>", "a".repeat(9)), 6)
        );
        // A small move left stays within the current viewport.
        assert_eq!(viewport.layout(&line("P>", &text, 7), 12).1, 5);
        assert_eq!(viewport.layout(&line("P>", &text, 0), 12).1, 2);
        // A prompt wider than the display (the regime where GNU's byte diff
        // can stop advancing) still terminates with the cursor on screen.
        for len in 0..=30 {
            let text = "あ".repeat(len);
            let (_, cursor) = viewport.layout(&line("SUSHLINE_READY>", &text, text.len()), 8);
            assert!(cursor < 8, "len {len}: cursor {cursor}");
        }
    }

    fn scrolled_digits() -> (HorizontalViewport, String) {
        let text = "0123456789".repeat(10);
        let mut viewport = HorizontalViewport::default();
        for len in 0..=text.len() {
            viewport.layout(&line("P>", &text[..len], len), 80);
        }
        assert!(viewport.margin > 0);
        (viewport, text)
    }

    #[test]
    fn horizontal_scroll_activates_before_the_line_overflows() {
        let mut viewport = HorizontalViewport::default();
        for len in 0..=77 {
            let text = "a".repeat(len);
            let layout = viewport.layout(&line("P>", &text, len), 80);
            match len + 2 {
                77 => assert_eq!(layout, (format!("P>{text}"), 77)),
                78 => assert_eq!(layout, (format!("<{}", "a".repeat(51)), 52)),
                79 => assert_eq!(layout, (format!("<{}", "a".repeat(52)), 53)),
                _ => {}
            }
        }
    }

    #[test]
    fn horizontal_scroll_restores_prompt_only_after_the_line_shrinks_past_hysteresis() {
        let (mut viewport, text) = scrolled_digits();
        viewport.layout(&line("P>", &text, text.len()), 80); // Ctrl-E
        for len in (20..text.len()).rev() {
            let layout = viewport.layout(&line("P>", &text[..len], len), 80);
            if len >= 75 {
                // Widths 79, 78 and 77 still retain the bytewise end window.
                assert_eq!(viewport.margin, 26);
                assert_eq!(layout, (format!("<{}", &text[25..len]), len + 2 - 26));
            } else {
                // Width 76 restores the full prompt, as do shorter lines.
                assert_eq!(viewport.margin, 0);
                assert_eq!(layout, (format!("P>{}", &text[..len]), len + 2));
            }
        }
    }

    #[test]
    fn horizontal_scroll_keeps_long_line_history_when_point_moves_below_the_edge() {
        for bytewise in [true, false] {
            let (mut viewport, text) = if bytewise {
                scrolled_digits()
            } else {
                (HorizontalViewport::default(), "0123456789".repeat(10))
            };
            let mut layout = line("P>", &text, text.len());
            viewport.layout(&layout, 80);
            // Bytewise typing gives margin 26; a single end jump gives 50.
            let margin = if bytewise { 26 } else { 50 };
            assert_eq!(viewport.margin, margin);
            for point in [77, 76, 75] {
                layout = line("P>", &text, point); // prompt adds two cells
                assert_eq!(
                    viewport.layout(&layout, 80),
                    (format!("<{}", &text[margin - 1..]), point + 2 - margin)
                );
                assert_eq!(viewport.margin, margin);
            }
            // Restore at buffer point 50 for bytewise typing, 74 for an end
            // jump. Both trajectories show the full prompt at point 50.
            for point in [margin + 24, 50] {
                layout = line("P>", &text, point);
                assert_eq!(
                    viewport.layout(&layout, 80),
                    (format!("P>{}>", &text[..76]), point + 2)
                );
                assert_eq!(viewport.margin, 0);
            }
        }
    }

    #[test]
    fn horizontal_scroll_restores_prompt_after_widening_past_hysteresis() {
        let (mut viewport, text) = scrolled_digits();
        let layout = line("P>", &text, text.len());
        let margin = viewport.margin;
        viewport.layout(&layout, 90);
        assert_eq!(viewport.margin, margin); // preserve history while overlong
        assert_eq!(viewport.layout(&layout, 120), (format!("P>{text}"), 102));
        assert_eq!(viewport.margin, 0);
        // Narrowing recomputes a window; an exact fit still retains it. The
        // columns-4 rule at other widths is a Sushline-only regression here.
        let scrolled = viewport.layout(&layout, 80);
        assert!(scrolled.0.starts_with('<'));
        assert_eq!(viewport.layout(&layout, 103), scrolled);
        assert_eq!(viewport.layout(&layout, 106), (format!("P>{text}"), 102));
        assert_eq!(viewport.margin, 0);
    }

    #[test]
    fn horizontal_scroll_combining_marks_follow_the_base_across_hidden_units() {
        for prompt in [
            "e\x1b[31m\u{301}\x1b[1m\u{302}",
            "e\x01\x1b[31m\x02\u{301}\x01\x1b[1m\x02\u{302}",
        ] {
            // Viewport width tracks logical prompt width: unmarked escapes
            // count, explicitly hidden spans stay at zero width.
            let parsed = Prompt::new(prompt);
            let marked = prompt.contains("\x01") || prompt.contains("\\[");
            assert_eq!(parsed.horizontal_line().width, parsed.width());
            if marked {
                assert_eq!(parsed.width(), 1);
            } else {
                assert_eq!(parsed.width(), 10);
            }
            let mut viewport = HorizontalViewport::default();
            let mut layout = line(prompt, &"x".repeat(20), 0);
            layout.push_hidden("\x1b[0m");
            if marked {
                assert_eq!(
                    viewport.layout(&layout, 8),
                    ("e\x1b[31m\u{301}\x1b[1m\u{302}xxxxx\x1b[0m>".into(), 1)
                );
            } else {
                // The prompt is wider than the screen, so the window starts
                // at the prompt's end and the base is clipped immediately.
                // The full escapes still replay in order for the visible tail.
                assert_eq!(
                    viewport.layout(&layout, 8),
                    ("<\x1b[31m\x1b[1mxxxxx\x1b[0m>".into(), 1)
                );
            }
            layout.point = layout.width;
            layout.point_bytes = 20;
            let (out, col) = viewport.layout(&layout, 8);
            // Hidden styles still replay, in order, but neither orphaned mark
            // can decorate the left indicator after its base is clipped.
            assert_eq!(out, "<\x1b[31m\x1b[1mxxx\x1b[0m");
            assert_eq!(col, 4);
            assert!(!out.contains("\u{301}"));
            assert!(!out.contains("\u{302}"));
        }
    }

    #[test]
    fn horizontal_scroll_does_not_split_byte_rendered_units() {
        let text = format!("{}中{}", "0".repeat(50), "1".repeat(49));
        for (byte_oriented, utf8_locale) in [(true, true), (false, false)] {
            for output_meta in [true, false] {
                let mut buffer = LineBuffer::from(text.as_str());
                buffer.set_point(text.len());
                let mut layout = Prompt::new("P>").horizontal_line();
                layout.append(buffer.horizontal_line(
                    None,
                    RenderOptions {
                        byte_oriented,
                        utf8_locale,
                        output_meta,
                        ..RenderOptions::default()
                    },
                    2,
                ));
                // The offset is still inside the buffer's three-byte scalar,
                // but its rendered unit is raw-byte markers or octal escapes.
                // Keep the baseline whole-unit clipping and cursor placement.
                let mut viewport = HorizontalViewport::default();
                assert_eq!(
                    viewport.layout(&layout, 80),
                    (format!("<{}", "1".repeat(49)), 50)
                );
            }
        }
    }

    #[test]
    fn horizontal_scroll_reserves_split_suffix_cells_at_the_right_edge() {
        // The 126-digit tail is the reviewer's full-right-edge reproduction.
        // With 77 digits, only the emitted suffix makes a right marker needed.
        for tail in [126, 77] {
            let text = format!("{}中{}", "0".repeat(24), "1".repeat(tail));
            let mut viewport = HorizontalViewport::default();
            let layout = line("P>", &text, 76);
            let (out, cursor) = viewport.layout(&layout, 80);
            assert_eq!((viewport.offset, viewport.margin), (25, 27));
            let raw = rendered_string_to_bytes(&out);
            let expected = [b"<\xb8\xad".as_slice(), "1".repeat(75).as_bytes(), b">"].concat();
            assert_eq!(raw, expected);
            // Replay each retained continuation byte as one replacement cell,
            // as in the pinned PTY fixture: no output reaches the wrap column.
            assert_eq!(visible_width(&String::from_utf8_lossy(&raw)), 79);
            assert_eq!(cursor, 52);
            assert_eq!(viewport.visible_column(28), Some(3));
            assert_eq!(viewport.visible_column(layout.point), Some(cursor));
            assert_eq!(viewport.visible_column(102), Some(77));
            for position in [27, 103, layout.width] {
                assert_eq!(viewport.visible_column(position), None);
            }
            // Restoring the prompt must also clear the suffix's column shift.
            viewport.layout(&line("P>", &text, 0), 80);
            assert_eq!(viewport.visible_column(2), Some(2));
        }
    }

    #[test]
    fn horizontal_scroll_restores_wide_utf8_prefix_with_byte_budget() {
        let text = format!("{}中{}", "0".repeat(50), "1".repeat(49));
        let mut viewport = HorizontalViewport::default();

        viewport.layout(&line("P>", &text, text.len()), 80);
        assert_eq!((viewport.offset, viewport.margin), (51, 53));

        assert_eq!(
            viewport.layout(&line("P>", &text, 0), 80),
            (format!("P>{}中{}>", "0".repeat(50), "1".repeat(23)), 2)
        );
    }

    #[test]
    fn horizontal_scroll_restored_nonzero_multibyte_point_remains_visible() {
        let text = "é".repeat(100);
        let mut viewport = HorizontalViewport::default();

        viewport.layout(&line("P>", &text, text.len()), 80);
        let layout = line("P>", &text, 140); // byte offset after 70 characters
        let (out, cursor) = viewport.layout(&layout, 80);

        assert_eq!(out, format!("P>{}>", "é".repeat(76)));
        assert_eq!(cursor, 72);
        assert_eq!(viewport.visible_column(layout.point), Some(cursor));
    }

    #[test]
    fn horizontal_scroll_maps_only_visible_cells_not_indicators() {
        let mut viewport = HorizontalViewport::default();
        let layout = line("P>", &"a".repeat(30), 8);
        viewport.layout(&layout, 12);
        assert_eq!(viewport.visible_column(5), Some(1));
        assert_eq!(viewport.visible_column(13), Some(9));
        for position in [0, 4, 14, 32] {
            assert_eq!(viewport.visible_column(position), None);
        }
        viewport.layout(&layout, 1);
        assert_eq!(viewport.visible_column(5), None);
    }

    #[test]
    fn horizontal_scroll_preserves_prompt_escapes_and_hidden_widths() {
        for prompt in [
            "\x01\x1b[31m\x02界>\x01\x1b[0m\x02",
            "\\[\\e[31m\\]界>\\[\\e[0m\\]",
            "\x1b[31m界>\x1b[0m",
        ] {
            let parsed = Prompt::with_escapes(prompt, PromptEscapes::Shell);
            let marked = prompt.starts_with("\x01") || prompt.starts_with("\\[");
            assert_eq!(parsed.horizontal_line().width, parsed.width());
            if marked {
                assert_eq!(parsed.width(), 3);
            } else {
                // Unmarked CSI bytes count as logical columns.
                assert_eq!(parsed.width(), 12);
            }
            let mut viewport = HorizontalViewport::default();
            let text = "é".repeat(30);
            let (out, col) = viewport.layout(&shell_line(prompt, &text, 0), 12);
            if marked {
                assert_eq!(out, format!("\x1b[31m界>\x1b[0m{}>", "é".repeat(7)));
                assert_eq!(col, 3);
            } else {
                // The prompt is wider than the screen, so the window starts
                // at the prompt's end; both escapes still emit complete and
                // unsplit.
                assert_eq!(out, format!("<\x1b[31m\x1b[0m{}>", "é".repeat(9)));
                assert_eq!(col, 1);
            }
            assert!(out.contains("\x1b[31m"));
            assert!(out.contains("\x1b[0m"));
            assert!(visible_width(&out) < 12);
            assert!(col < 12);
            let (out, col) = viewport.layout(&shell_line(prompt, &text, text.len()), 12);
            assert!(out.contains("\x1b[31m"));
            assert!(out.contains("\x1b[0m"));
            assert!(visible_width(&out) < 12);
            assert!(col < 12);
        }
        // Arbitrary bytes within a hidden span are retained and not counted.
        let prompt = Prompt::new("\x01hidden\x02P>");
        assert_eq!(prompt.horizontal_line().width, prompt.width());
        assert_eq!(prompt.width(), 2);
        let mut viewport = HorizontalViewport::default();
        assert_eq!(viewport.layout(&prompt.horizontal_line(), 12).0, "hiddenP>");
    }

    #[test]
    fn horizontal_scroll_does_not_strand_grapheme_cluster_tails() {
        for cluster in ["👨‍👩‍👧‍👦", "🇯🇵", "1\u{fe0f}\u{20e3}", "\u{263a}\u{fe0f}"]
        {
            let text = cluster.repeat(20);
            for columns in [4, 7, 12] {
                let mut viewport = HorizontalViewport::default();
                let layout = line("P>", &text, text.len());
                let (out, col) = viewport.layout(&layout, columns);
                assert!(col < columns, "{cluster:?} columns={columns}");
                assert!(
                    visible_width(&out) < columns,
                    "{cluster:?} columns={columns}"
                );
                let remainder = out.replace(cluster, "");
                assert!(
                    remainder.chars().all(|ch| " <>".contains(ch)),
                    "cluster={cluster:?} columns={columns} out={out:?}"
                );
            }
        }
    }

    #[test]
    fn horizontal_scroll_clips_units_except_at_multibyte_offsets() {
        for (text, options, atom) in [
            ("界", RenderOptions::default(), "界"),
            ("e\u{301}", RenderOptions::default(), "e\u{301}"),
            ("\x01", RenderOptions::default(), "^A"),
            (
                "é",
                RenderOptions {
                    output_meta: false,
                    byte_oriented: true,
                    ..RenderOptions::default()
                },
                "\\303\\251",
            ),
        ] {
            let buffer = LineBuffer::from(&text.repeat(20));
            let mut line = buffer.horizontal_line(None, options, 0);
            for columns in 1..25 {
                for point in 0..=line.width {
                    line.point = point;
                    let mut viewport = HorizontalViewport::default();
                    let (out, col) = viewport.layout(&line, columns);
                    assert!(visible_width(&out) < columns);
                    assert!(col < columns);
                    let split = viewport.offset % text.len();
                    let suffix = if text == "界" && split > 0 {
                        bytes_lossless(&text.as_bytes()[split..])
                    } else {
                        String::new()
                    };
                    let remainder = out.replace(atom, "").replace(&suffix, "");
                    assert!(remainder.chars().all(|ch| " <>".contains(ch)), "{out:?}");
                }
            }
        }
    }

    #[test]
    fn zero_capacity_layout_resets_viewport_before_resize() {
        let text = "a".repeat(100);
        let mut viewport = HorizontalViewport::default();
        let _ = viewport.layout(&line("P>", &text, text.len()), 80);
        let _ = viewport.layout(&line("P>", &text, text.len()), 1);

        // The cursor may move while no cells are available. After resizing,
        // layout must use the current line, not the stale margin from before
        // the zero-capacity interval.
        let moved = line("P>", &text, 29);
        let reused = viewport.layout(&moved, 12);
        let mut fresh = HorizontalViewport::default();
        assert_eq!(reused, fresh.layout(&moved, 12));
    }

    #[test]
    fn horizontal_scroll_uses_prompt_tab_basis_and_keeps_prompt_prefix_lines() {
        let mut viewport = HorizontalViewport::default();
        let layout = line("title\nP>", "a\tb", 3);
        assert_eq!(viewport.layout(&layout, 20), ("title\nP>a     b".into(), 9));
    }

    #[test]
    fn buffer_base_wraps_unmarked_escape_columns_one_cell_at_a_time() {
        let mut prompt = DisplayLine::default();
        prompt.push_prompt_text("\x1b[31mP>\x1b[0m");

        assert_eq!(prompt.width, 11);
        assert_eq!(prompt.buffer_base_from_origin(0, 10, 8), 11);
    }
}
