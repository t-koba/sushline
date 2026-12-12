//! Redisplay orchestration.
//!
//! This module converts prompt and buffer render output into terminal writes.
//! Cell-width calculations go through `crate::width`; byte rendering remains
//! owned by `buffer::render`.

pub(crate) mod horizontal;

use crate::buffer::{
    RenderOptions, SEARCH_TAB_CORRECTION, SEARCH_TAB_CORRECTIONS, bytes_lossless,
    escape_raw_marker, rendered_string_to_bytes, tab_expansion,
};
use crate::editor::{Editor, ReadlineError};
use crate::hooks::{HighlightSpan, LineHint, is_valid_sgr};
use crate::keymap::KeyMapName;
use crate::prompt::Prompt;
use crate::redisplay::{RedisplayContext, RedisplayIo};
use crate::state::{EditorState, RenderedLineHint, SearchDirection};
use crate::terminal::{TerminalIo, TerminalSize, escape};
use crate::variables::BoolVariable;
use crate::width::{
    last_line_width, last_line_width_for_output_with_tab_interval,
    last_line_width_for_output_with_tab_interval_from, measured_rows_for_output_with_tab_interval,
    measured_rows_for_output_with_tab_interval_from, visible_width,
};
use history::HistoryBackend;
use std::borrow::Cow;
use std::io;

/// Rendered prompt-plus-buffer frame shared by full and signal-origin partial
/// redraws.
struct PreparedWrappedFrame {
    output: String,
    right_prompt: Option<(String, usize)>,
    last_row: usize,
    point_row: usize,
    point_col: usize,
    measured_rows: u16,
    ends_at_wrap_boundary: bool,
}

/// The SGR state established by a preserved prompt prefix, without replaying
/// its cursor, screen, title, or other terminal controls.
fn sgr_sequences_in_prompt_prefix(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = String::new();
    let mut offset = 0;
    while offset < bytes.len() {
        let Some(relative) = bytes[offset..].iter().position(|byte| *byte == 0x1b) else {
            break;
        };
        let start = offset + relative;
        match bytes.get(start + 1).copied() {
            Some(b'[') => {
                let mut end = start + 2;
                while end < bytes.len() && !(0x40..=0x7e).contains(&bytes[end]) {
                    end += 1;
                }
                if end == bytes.len() {
                    break;
                }
                if bytes[end] == b'm' && is_valid_sgr(&text[start..=end]) {
                    output.push_str(&text[start..=end]);
                }
                offset = end + 1;
            }
            Some(b']' | b'P' | b'X' | b'^' | b'_') => {
                offset = skip_prompt_control_string(bytes, start + 2, bytes[start + 1] == b']');
            }
            _ => offset = start + 1,
        }
    }
    output
}

fn skip_prompt_control_string(bytes: &[u8], mut offset: usize, osc: bool) -> usize {
    while offset < bytes.len() {
        if (osc && bytes[offset] == 0x07)
            || (bytes[offset] == 0x1b && bytes.get(offset + 1) == Some(&b'\\'))
        {
            return offset + if bytes[offset] == 0x07 { 1 } else { 2 };
        }
        offset += 1;
    }
    bytes.len()
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    fn effective_terminal_size(&self, size: TerminalSize) -> TerminalSize {
        let mut size = normalize_terminal_size(size);
        // GNU Readline leaves the last physical column unused when the
        // terminal wraps immediately at the right margin (`am` without
        // `xenl`), so redisplay never relies on the terminal's wrap timing.
        if !self.auto_wrap && size.columns > 1 {
            size.columns -= 1;
        }
        size
    }

    fn terminal_size_or_default(&self) -> TerminalSize {
        self.terminal.size().unwrap_or(TerminalSize {
            columns: 80,
            rows: 24,
        })
    }

    pub(crate) fn usable_terminal_size(&self) -> TerminalSize {
        let size = self
            .screen_size_override
            .unwrap_or_else(|| self.terminal_size_or_default());
        self.effective_terminal_size(size)
    }

    fn tracked_terminal_size(&self, state: &EditorState) -> TerminalSize {
        state
            .display
            .last_terminal_size
            .map(|size| self.effective_terminal_size(size))
            .unwrap_or_else(|| self.usable_terminal_size())
    }

    pub(crate) fn set_application_message(
        &mut self,
        state: &mut EditorState,
        text: &str,
    ) -> io::Result<()> {
        state.display.message = Some(Prompt::new(text));
        self.render(state)
    }

    pub(crate) fn clear_application_message(&mut self, state: &mut EditorState) -> io::Result<()> {
        if state.display.message.take().is_some() {
            self.render(state)?;
        }
        Ok(())
    }

    pub(crate) fn update_read_screen_size(
        &mut self,
        state: &mut EditorState,
        size: Option<TerminalSize>,
    ) -> io::Result<TerminalSize> {
        let (size, screen_size_override) = match size {
            Some(size) => (size, Some(size)),
            None => (self.terminal_size_or_default(), None),
        };
        self.clear_current_display_frame(state)?;
        self.screen_size_override = screen_size_override;
        state.display.last_terminal_size = Some(size);
        let usable = self.effective_terminal_size(size);
        self.render_session_frame(state)?;
        Ok(usable)
    }

    /// Gather highlighter spans and the hinter suffix for a line redraw.
    fn highlighted_hint_suffix(
        &mut self,
        state: &EditorState,
        show_hint: bool,
    ) -> (Vec<HighlightSpan>, Option<Vec<u8>>) {
        let mut highlights = self.line_highlights(state);
        let hint_suffix = (if show_hint {
            self.line_hint(state)
        } else {
            None
        })
        .map(|hint| {
            let start = state.buffer.as_bytes().len();
            highlights.push(HighlightSpan::new(
                start,
                start + hint.suffix.len(),
                hint.sgr,
            ));
            hint.suffix
        });
        (highlights, hint_suffix)
    }

    /// Rendered prompt-plus-buffer frame shared by full and signal-origin
    /// partial redraws: buffer rendering plus measurement without terminal
    /// writes. The origin is the state's host-observed column, which the
    /// signal-origin tail requires to be zero.
    fn prepare_wrapped_buffer_frame(
        &self,
        state: &EditorState,
        prompt_text: &str,
        base: usize,
        columns: usize,
        highlights: &[HighlightSpan],
        suffix: &[u8],
    ) -> PreparedWrappedFrame {
        let display_buffer = state.buffer.display_buffer(suffix);
        let options = self.render_options();
        let (buffer_text, _) =
            display_buffer.render_text(state.mark, options.clone(), base, highlights);
        let (last_row, point_row, point_col) =
            display_buffer.rendered_rows_and_point(base, columns, options);
        let output = format!("{prompt_text}{buffer_text}");
        let origin = self.origin_column(state);
        let (measured_rows, ends_at_wrap_boundary) =
            self.measure_terminal_output_from_origin(&output, columns, origin);
        let right_prompt = self.right_prompt_for_frame(
            state,
            &output,
            columns,
            origin,
            measured_rows,
            ends_at_wrap_boundary,
        );
        PreparedWrappedFrame {
            output,
            right_prompt,
            last_row,
            point_row,
            point_col,
            measured_rows,
            ends_at_wrap_boundary,
        }
    }

    /// Find a safe position for the optional right prompt. It is deliberately
    /// omitted for overlays, multiline text, wrapping, and horizontal scrolling.
    fn right_prompt_for_frame(
        &self,
        state: &EditorState,
        output: &str,
        columns: usize,
        origin: usize,
        measured_rows: u16,
        ends_at_wrap_boundary: bool,
    ) -> Option<(String, usize)> {
        if self.flag(BoolVariable::HorizontalScrollMode)
            || state.line_is_hidden()
            || state.display.message.is_some()
            || state.numeric_arg.is_some()
            || active_search_prompt(state).is_some()
            || state.search.non_incremental_search.is_some()
            || state.input.named_command.is_some()
            || state.prompt.visible().contains(['\n', '\r'])
            || output.contains(['\n', '\r'])
            || measured_rows != 0
            || ends_at_wrap_boundary
        {
            return None;
        }
        let right_prompt = state.prompt.right_prompt()?;
        let text = right_prompt.visible();
        // Tabs and line breaks depend on their physical origin, so omit them
        // rather than guess a right edge. Prompt markers and terminal styling
        // have already been resolved by `Prompt`.
        if text.is_empty() || text.contains(['\n', '\r', '\t']) {
            return None;
        }
        let tab_interval = (self.terminal.tab_stop_interval() as usize).max(1);
        let width = last_line_width_for_output_with_tab_interval(text, columns, tab_interval);
        let column = columns.checked_sub(width.checked_add(1)?)?;
        let line_end = last_line_width_for_output_with_tab_interval_from(
            output,
            columns,
            tab_interval,
            origin,
        );
        (width > 0 && column > line_end).then(|| (text.to_owned(), column))
    }

    /// Emit a prepared wrapped frame: terminal writes, wrap handling, and
    /// cursor placement. `row_base` offsets the settled row accounting so the
    /// signal-origin tail can preserve earlier wrapped prompt rows.
    fn emit_wrapped_buffer_frame(
        &mut self,
        state: &mut EditorState,
        frame: &PreparedWrappedFrame,
        row_base: u16,
    ) -> io::Result<()> {
        self.terminal
            .write_bytes(&rendered_string_to_bytes(&frame.output))?;
        // At an exact boundary, defer the erase until after the wrap: on a
        // deferred-wrap console the cursor still occupies the final glyph's
        // cell, and erase-to-line-end would clear it. The wrap moves to the
        // pending row, where the clear is harmless; rows_back and
        // move_to_column below restore the point afterwards.
        if frame.ends_at_wrap_boundary {
            self.terminal.write(self.wrap_sequence())?;
        }
        self.terminal.clear_after_cursor()?;
        if let Some((right_prompt, column)) = &frame.right_prompt {
            self.terminal.move_to_column(*column as u16)?;
            self.terminal
                .write_bytes(&rendered_string_to_bytes(&escape_raw_marker(right_prompt)))?;
            // Keep the right prompt's SGR state from leaking into the next
            // application write; each editor redraw establishes line styling.
            self.terminal.write("\x1b[0m")?;
        }
        state.display.horizontal = horizontal::HorizontalViewport::default();
        state.display.rendered_rows = row_base.saturating_add(frame.measured_rows);
        let rows_back = frame.last_row.saturating_sub(frame.point_row) as u16;
        if rows_back > 0 {
            self.terminal.move_up(rows_back)?;
        }
        state.display.rendered_cursor_row = state.display.rendered_rows.saturating_sub(rows_back);
        self.terminal.move_to_column(frame.point_col as u16)?;
        self.terminal.flush()
    }

    /// Redraw only the rows after the last explicit prompt newline after a
    /// signal-origin automatic widening, leaving earlier wrapped prompt rows
    /// on the screen like GNU Readline 8.3-p6 does for the pinned wrapped-prompt
    /// frames. The settled physical prefix is derived from the cursor row so
    /// consecutive widens keep the rows rendered at the original width.
    /// Returns true when the partial frame was written.
    ///
    /// The explicit full-redraw paths (`update_read_screen_size`, Ctrl-L) and
    /// ordinary host-supplied `Resize` events keep reflowing the whole prompt;
    /// this only covers signal-origin (`SignalResize`) widening with an origin
    /// of zero, no horizontal scrolling, and no replacement or hidden-line
    /// display.
    pub(crate) fn render_automatic_widen_preserving_prompt_prefix(
        &mut self,
        state: &mut EditorState,
        old_columns: usize,
        old_cursor_row: u16,
    ) -> io::Result<bool> {
        if self.flag(BoolVariable::HorizontalScrollMode)
            || state.completion.display.is_some()
            || self.has_redisplay_callback()
            || state.line_is_hidden()
        {
            return Ok(false);
        }
        let origin = self.origin_column(state);
        if origin != 0 {
            return Ok(false);
        }
        let columns = self.tracked_terminal_columns(state);
        let old_columns = old_columns.max(1);
        if columns <= old_columns {
            return Ok(false);
        }
        let (prompt, _, geometry) = self.effective_prompt_with_geometry(state);
        let Some(newline) = prompt.rfind('\n') else {
            return Ok(false);
        };
        let prefix = &prompt[..=newline];
        let tail_prompt = format!(
            "{}{}",
            sgr_sequences_in_prompt_prefix(prefix),
            &prompt[newline + 1..]
        );
        let tab_interval = (self.terminal.tab_stop_interval() as usize).max(1);
        let old_prefix_rows = measured_rows_for_output_with_tab_interval_from(
            prefix,
            old_columns,
            tab_interval,
            origin,
        )
        .0;
        if old_prefix_rows == 0 || old_cursor_row < old_prefix_rows {
            return Ok(false);
        }
        state.display.line_hint = None;
        state.display.pending_text = false;
        let (highlights, hint_suffix) = self.highlighted_hint_suffix(state, true);
        let suffix = hint_suffix.as_deref().unwrap_or_default();
        let base = self.buffer_base_column(state, &geometry);
        let base_old = geometry.buffer_base_from_origin(origin, old_columns, tab_interval);
        // The physical prompt prefix survives earlier automatic widens: the
        // screen still shows the rows rendered at the original width, not a
        // reflow at the intermediate width. Derive the settled prefix from
        // the cursor row and the tail-local cursor row at the old width so
        // consecutive widens keep the same physical rows; the reflowed prefix
        // at the intermediate width would be smaller.
        let old_tail = self.prepare_wrapped_buffer_frame(
            state,
            &tail_prompt,
            base_old,
            old_columns,
            &highlights,
            suffix,
        );
        let old_tail_point = old_tail.point_row as u16;
        if old_tail_point > old_cursor_row {
            return Ok(false);
        }
        let physical_prefix = old_cursor_row.saturating_sub(old_tail_point);
        if physical_prefix == 0 {
            return Ok(false);
        }
        let physical_prefix = physical_prefix.max(old_prefix_rows);
        let tail = self.prepare_wrapped_buffer_frame(
            state,
            &tail_prompt,
            base,
            columns,
            &highlights,
            suffix,
        );
        // Keep the measurement and the position table consistent; fall back
        // to a full redraw when they disagree.
        if tail.measured_rows != tail.last_row as u16 {
            return Ok(false);
        }
        let rows_to_tail = old_cursor_row.saturating_sub(physical_prefix);
        if rows_to_tail > 0 {
            self.terminal.move_up(rows_to_tail)?;
        }
        self.terminal.move_to_column(0)?;
        self.terminal.clear_to_screen_end()?;
        self.terminal.move_to_column(0)?;
        self.emit_wrapped_buffer_frame(state, &tail, physical_prefix)?;
        state.display.has_rendered_frame = true;
        state.display.line_hint = hint_suffix.map(|suffix| RenderedLineHint {
            source_line: state.buffer.as_bytes().to_vec(),
            source_point: state.buffer.point(),
            suffix,
        });
        Ok(true)
    }

    /// Terminal columns, always at least one (normalized sizes never report zero).
    pub(crate) fn tracked_terminal_columns(&self, state: &EditorState) -> usize {
        self.tracked_terminal_size(state).columns as usize
    }

    fn measure_terminal_output(&self, output: &str, columns: usize) -> (u16, bool) {
        measured_rows_for_output_with_tab_interval(
            output,
            columns,
            self.terminal.tab_stop_interval() as usize,
        )
    }

    fn terminal_output_last_line_width(&self, output: &str, columns: usize) -> usize {
        last_line_width_for_output_with_tab_interval(
            output,
            columns,
            self.terminal.tab_stop_interval() as usize,
        )
    }

    /// Host-observed starting column for this read, clamped to the display.
    pub(crate) fn origin_column(&self, state: &EditorState) -> usize {
        let columns = self.tracked_terminal_columns(state).max(1);
        state.display.initial_column.min(columns.saturating_sub(1))
    }

    fn measure_terminal_output_from_origin(
        &self,
        output: &str,
        columns: usize,
        origin: usize,
    ) -> (u16, bool) {
        measured_rows_for_output_with_tab_interval_from(
            output,
            columns,
            self.terminal.tab_stop_interval() as usize,
            origin,
        )
    }

    fn terminal_output_last_line_width_from_origin(
        &self,
        output: &str,
        columns: usize,
        origin: usize,
    ) -> usize {
        last_line_width_for_output_with_tab_interval_from(
            output,
            columns,
            self.terminal.tab_stop_interval() as usize,
            origin,
        )
    }

    /// Buffer start column for cursor math from the owning prompt geometry.
    /// Per-cell widths preserve explicitly hidden spans while keeping the
    /// existing TAB and CR/LF behavior; a wide cell that cannot fit at the
    /// origin wraps before the glyph.
    pub(crate) fn buffer_base_column(
        &self,
        state: &EditorState,
        line: &horizontal::DisplayLine,
    ) -> usize {
        line.buffer_base_from_origin(
            self.origin_column(state),
            self.tracked_terminal_columns(state),
            self.terminal.tab_stop_interval() as usize,
        )
    }

    fn prompt_geometry_width(
        &self,
        state: &EditorState,
        output: &str,
        logical_width: usize,
    ) -> usize {
        // Prompt::width is logical; cursor geometry follows terminal HT
        // stops and CR resets whenever they appear in the rendered prompt.
        let has_tab = output.as_bytes().contains(&b'\t');
        let has_cr = output.as_bytes().contains(&b'\r');
        let has_newline = output.as_bytes().contains(&b'\n');
        if has_newline || has_cr {
            // A row after an explicit newline or CR starts at column zero.
            self.terminal_output_last_line_width(output, self.tracked_terminal_columns(state))
        } else if has_tab {
            let columns = self.tracked_terminal_columns(state);
            let origin = self.origin_column(state);
            self.terminal_output_last_line_width_from_origin(output, columns, origin)
                .saturating_sub(origin)
        } else {
            logical_width
        }
    }

    pub(crate) fn completion_display_width(&self, state: &EditorState) -> usize {
        let terminal_width = if self.screen_size_override.is_some() {
            self.tracked_terminal_columns(state)
        } else {
            let size = state
                .display
                .last_terminal_size
                .or_else(|| self.terminal.size().ok());
            if let Some(size) = size
                && size.columns > 0
            {
                self.effective_terminal_size(size).columns as usize
            } else {
                std::env::var("COLUMNS")
                    .ok()
                    .and_then(|value| value.parse::<usize>().ok())
                    .filter(|value| *value > 0)
                    .unwrap_or(80)
            }
        };
        self.variables
            .get("completion-display-width")
            .and_then(|value| value.parse::<isize>().ok())
            .filter(|value| *value >= 0)
            .map(|value| (value as usize).min(terminal_width))
            .unwrap_or(terminal_width)
    }

    pub(crate) fn terminal_screen_rows(&self, state: &EditorState) -> usize {
        self.tracked_terminal_size(state).rows as usize
    }

    pub(super) fn current_buffer_base_column(&self, state: &EditorState) -> usize {
        let (_, _, line) = self.effective_prompt_with_geometry(state);
        self.buffer_base_column(state, &line)
    }

    /// Seed display geometry for a prompt the host has already written.
    pub(crate) fn note_prompt_already_displayed(&self, state: &mut EditorState) {
        state.display.last_terminal_size = self
            .screen_size_override
            .or_else(|| self.terminal.size().ok());
        let columns = self.tracked_terminal_columns(state);
        state.display.rendered_terminal_columns = Some(columns);
        let origin = self.origin_column(state);
        let (mut rows, pending_wrap) =
            self.measure_terminal_output_from_origin(state.prompt.visible(), columns, origin);
        if pending_wrap {
            rows = rows.saturating_sub(1);
        }
        state.display.rendered_rows = rows;
        state.display.rendered_cursor_row = rows;
        state.display.has_rendered_frame = true;
    }

    pub(crate) fn effective_prompt(&self, state: &EditorState) -> (String, usize) {
        let (prompt, width, _) = self.effective_prompt_with_geometry(state);
        (prompt, width)
    }

    fn effective_prompt_with_geometry(
        &self,
        state: &EditorState,
    ) -> (String, usize, horizontal::DisplayLine) {
        if let Some((prompt, extra)) = active_search_prompt(state) {
            let width = last_line_width(&prompt) + extra;
            let geometry = search_prompt_geometry(&prompt, width);
            return (prompt, width, geometry);
        }
        if let Some(search) = state.search.non_incremental_search.as_ref() {
            let (prompt, extra) = search.prompt_text();
            let width = last_line_width(&prompt) + extra;
            let geometry = search_prompt_geometry(&prompt, width);
            return (prompt, width, geometry);
        }
        if let Some(prompt) =
            named_command_prompt(state, self.flag(BoolVariable::MarkModifiedLines))
        {
            let width = self.prompt_geometry_width(state, &prompt, last_line_width(&prompt));
            let mut geometry = horizontal::DisplayLine::default();
            geometry.push_prompt_text(&prompt);
            return (prompt, width, geometry);
        }
        if let Some(indicator) = numeric_arg_indicator(state) {
            // GNU Readline draws the pending argument in place of the whole
            // prompt, so the mode indicator and the decorations go with it.
            let width = visible_width(&indicator);
            let mut geometry = horizontal::DisplayLine::default();
            geometry.push_prompt_text(&indicator);
            return (indicator, width, geometry);
        }
        if let Some(message) = state.display.message.as_ref() {
            // Replace only visible prompt text on the current row. Retaining
            // hidden terminal controls prevents earlier-line styling from
            // leaking when its reset is in the replaced prompt segment.
            let mut geometry = self.prompt_line(state).0;
            geometry.replace_prompt_text(message.horizontal_line());
            let prompt = geometry.rendered_text();
            let width = self.prompt_geometry_width(state, &prompt, message.width());
            return (prompt, width, geometry);
        }
        let (geometry, prefix_width) = self.prompt_line(state);
        let prompt = geometry.rendered_text();
        let width = self.prompt_geometry_width(
            state,
            &prompt,
            state.prompt.width_after_prefix(prefix_width),
        );
        (prompt, width, geometry)
    }

    fn prompt_decorations(&self, state: &EditorState) -> String {
        let mut decorations = String::new();
        decorations.push_str(modified_prompt_mark(
            state,
            self.flag(BoolVariable::MarkModifiedLines),
        ));
        if self.flag(BoolVariable::ShowModeInPrompt)
            && let Some(operator) = state.vi_operator_prompt()
        {
            decorations.push_str(operator);
        }
        decorations
    }

    fn prompt_line(&self, state: &EditorState) -> (horizontal::DisplayLine, usize) {
        // Parse the raw mode Prompt separately, just like the normal Prompt:
        // marker-stripped output loses the hidden spans' cell annotations.
        let mode = self.mode_prompt();
        let decorations = self.prompt_decorations(state);
        let prefix_width = mode.width() + last_line_width(&decorations);
        let mut line = mode.horizontal_line();
        line.push_prompt_text(&decorations);
        line.append(state.prompt.horizontal_line());
        (line, prefix_width)
    }

    fn horizontal_prompt(&self, state: &EditorState) -> horizontal::DisplayLine {
        if let Some((prompt, _)) = active_search_prompt(state) {
            return horizontal_search_prompt_line(&prompt);
        }
        if let Some(indicator) = numeric_arg_indicator(state) {
            // The indicator takes the place of the whole prompt.
            let mut line = horizontal::DisplayLine::default();
            line.push_prompt_text(&indicator);
            return line;
        }
        let mut line = self.prompt_line(state).0;
        if let Some(message) = state.display.message.as_ref() {
            line.replace_prompt_text(message.horizontal_line());
        }
        line
    }

    pub(super) fn render_options(&self) -> RenderOptions<'_> {
        RenderOptions {
            active_region: self.flag(BoolVariable::EnableActiveRegion),
            active_region_start: self
                .variables
                .get_bytes("active-region-start-color")
                .map(|bytes| Cow::Borrowed(bytes.as_slice()))
                .unwrap_or(Cow::Borrowed(b"\x1b[7m")),
            active_region_end: self
                .variables
                .get_bytes("active-region-end-color")
                .map(|bytes| Cow::Borrowed(bytes.as_slice()))
                .unwrap_or(Cow::Borrowed(b"\x1b[0m")),
            output_meta: self.flag(BoolVariable::OutputMeta),
            byte_oriented: self.flag(BoolVariable::ByteOriented),
            utf8_locale: self.variables.utf8_locale(),
        }
    }

    pub(super) fn render(&mut self, state: &mut EditorState) -> io::Result<()> {
        if state.completion.display.is_some() {
            state.display.line_hint = None;
            return Ok(());
        }
        self.render_line(state)
    }

    pub(super) fn render_session_frame(&mut self, state: &mut EditorState) -> io::Result<()> {
        self.render_line(state)?;
        if state.completion.display.is_some() {
            self.move_below_rendered_line(state)?;
            self.show_completion_display(state)?;
        }
        Ok(())
    }

    pub(super) fn write_session_message(
        &mut self,
        state: &mut EditorState,
        text: &str,
    ) -> io::Result<()> {
        self.move_below_rendered_line(state)?;
        self.terminal.write(text)?;
        self.end_display_output(state)?;
        self.render_session_frame(state)
    }

    fn line_highlights(&mut self, state: &EditorState) -> Vec<HighlightSpan> {
        let Some(highlighter) = self.line_highlighter.as_mut() else {
            return Vec::new();
        };
        let highlighter = highlighter
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let spans = highlighter(state.buffer.as_bytes(), state.buffer.point());
        state.buffer.normalize_highlight_spans(spans)
    }

    fn line_hint(&mut self, state: &EditorState) -> Option<LineHint> {
        let history = &self.history;
        let hinter = self
            .line_hinter
            .as_mut()?
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        hinter(state.buffer.as_bytes(), state.buffer.point(), history)
            .filter(|hint| !hint.suffix.is_empty() && is_valid_sgr(&hint.sgr))
    }

    fn render_line(&mut self, state: &mut EditorState) -> io::Result<()> {
        self.render_line_with_hint(state, true)
    }

    pub(crate) fn render_line_without_hint(&mut self, state: &mut EditorState) -> io::Result<()> {
        self.render_line_with_hint(state, false)
    }

    /// Clear the previous frame and invoke the redisplay replacement callback.
    ///
    /// The callback replaces built-in prompt/line rendering only; completion
    /// listings, host-posted session messages, and diagnostics use their
    /// existing output paths. Echo-area messages appear through the effective
    /// prompt. The configured line highlighter and hinter are bypassed for
    /// this redraw. An invalid frame (cursor beyond the last row) is an I/O
    /// error, never a panic.
    fn render_with_redisplay_callback(&mut self, state: &mut EditorState) -> io::Result<()> {
        let cursor_row = self.current_frame_cursor_row(state);
        let origin = self.origin_column(state);
        if state.display.has_rendered_frame || state.display.rendered_rows > 0 || cursor_row > 0 {
            if cursor_row > 0 {
                self.terminal.move_up(cursor_row)?;
            }
            self.terminal.move_to_column(origin as u16)?;
            if state.display.has_rendered_frame
                && state.display.rendered_rows == 0
                && cursor_row == 0
            {
                self.terminal.clear_after_cursor()?;
            } else {
                self.terminal.clear_to_screen_end()?;
            }
        }
        self.terminal.move_to_column(origin as u16)?;
        let (prompt, prompt_width) = self.effective_prompt(state);
        let terminal_size = self.usable_terminal_size();
        let line_is_hidden = state.line_is_hidden();
        let point = state.buffer.point();
        let mark = state.mark;
        let frame = {
            let line: &[u8] = state.buffer.as_bytes();
            let context = RedisplayContext {
                line,
                point,
                mark,
                prompt: &prompt,
                prompt_width,
                start_column: origin,
                line_is_hidden,
                terminal_size,
            };
            let slot = self
                .redisplay_callback
                .as_mut()
                .expect("redisplay callback checked before rendering");
            let callback = slot
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let io = RedisplayIo::new(&mut self.terminal);
            callback(context, io)?
        };
        if frame.cursor_row > frame.last_row {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "redisplay cursor row exceeds last rendered row",
            ));
        }
        state.display.rendered_rows = frame.last_row;
        state.display.rendered_cursor_row = frame.cursor_row;
        state.display.has_rendered_frame = true;
        state.display.horizontal = horizontal::HorizontalViewport::default();
        self.terminal.flush()
    }

    fn render_line_with_hint(
        &mut self,
        state: &mut EditorState,
        show_hint: bool,
    ) -> io::Result<()> {
        state.display.line_hint = None;
        state.display.pending_text = false;
        let columns = self.tracked_terminal_columns(state);
        state.display.rendered_terminal_columns = Some(columns);
        if self.has_redisplay_callback() {
            return self.render_with_redisplay_callback(state);
        }
        let cursor_row = self.current_frame_cursor_row(state);
        let origin = self.origin_column(state);
        if state.display.rendered_rows > 0 || cursor_row > 0 {
            if cursor_row > 0 {
                self.terminal.move_up(cursor_row)?;
            }
            self.terminal.move_to_column(origin as u16)?;
            self.terminal.clear_to_screen_end()?;
        }
        self.terminal.move_to_column(origin as u16)?;
        let (prompt, _, geometry) = self.effective_prompt_with_geometry(state);
        // GNU non-incremental search (emacs `:` and vi `/`/`?`, patch 0
        // Bash 5.3 PTY oracle) replaces the line with the search prompt
        // while the query is entered; the match appears only after Enter
        // executes. GNU's named-command query likewise hides the line.
        // Render prompt-only here so the original line stays hidden until
        // execute/abort.
        if state.line_is_hidden() {
            if self.flag(BoolVariable::HorizontalScrollMode) {
                // GNU scrolls the whole prompt-only line, including the
                // named-command prefix, instead of wrapping it: the original
                // buffer is not part of this line, so start a fresh viewport
                // and put the point at the end of the composed query.
                let mut line = horizontal_search_prompt_line(&prompt);
                line.scroll_all_as_buffer();
                if state
                    .input
                    .named_command
                    .as_ref()
                    .is_some_and(|pending| pending.query.is_empty())
                {
                    state.display.horizontal = horizontal::HorizontalViewport::default();
                }
                let available = columns.saturating_sub(origin).max(1);
                let (output, column) = state.display.horizontal.layout(&line, available);
                self.terminal
                    .write_bytes(&rendered_string_to_bytes(&output))?;
                self.terminal.clear_after_cursor()?;
                state.display.rendered_rows = self
                    .measure_terminal_output_from_origin(&output, columns, origin)
                    .0;
                state.display.rendered_cursor_row = state.display.rendered_rows;
                self.terminal
                    .move_to_column(origin.saturating_add(column) as u16)?;
                state.display.has_rendered_frame = true;
                return self.terminal.flush();
            }
            self.terminal
                .write_bytes(&rendered_string_to_bytes(&prompt))?;
            let (rendered_rows, ends_at_wrap_boundary) =
                self.measure_terminal_output_from_origin(&prompt, columns, origin);
            // Clear only after the wrap sequence: at an exact boundary the
            // cursor is still on the last cell of the prompt's row, so an
            // earlier erase-to-line-end would remove that glyph.
            if ends_at_wrap_boundary {
                self.terminal.write(self.wrap_sequence())?;
            }
            self.terminal.clear_after_cursor()?;
            state.display.rendered_rows = rendered_rows;
            state.display.rendered_cursor_row = state.display.rendered_rows;
            let end_width =
                self.terminal_output_last_line_width_from_origin(&prompt, columns, origin);
            self.terminal
                .move_to_column((end_width % columns.max(1)) as u16)?;
            state.display.has_rendered_frame = true;
            return self.terminal.flush();
        }
        let (highlights, hint_suffix) = self.highlighted_hint_suffix(state, show_hint);
        let base = self.buffer_base_column(state, &geometry);
        self.draw_visible_line(
            state,
            &prompt,
            base,
            columns,
            &highlights,
            hint_suffix.as_deref().unwrap_or_default(),
        )?;
        state.display.has_rendered_frame = true;
        state.display.line_hint = hint_suffix.map(|suffix| RenderedLineHint {
            source_line: state.buffer.as_bytes().to_vec(),
            source_point: state.buffer.point(),
            suffix,
        });
        Ok(())
    }

    fn draw_visible_line(
        &mut self,
        state: &mut EditorState,
        prompt: &str,
        base: usize,
        columns: usize,
        highlights: &[HighlightSpan],
        suffix: &[u8],
    ) -> io::Result<()> {
        let display_buffer = state.buffer.display_buffer(suffix);
        let options = self.render_options();
        let origin = self.origin_column(state);
        if self.flag(BoolVariable::HorizontalScrollMode) {
            let mut line = self.horizontal_prompt(state);
            let buffer = display_buffer.horizontal_line(state.mark, options, base, highlights);
            line.append(buffer);
            let available = columns.saturating_sub(origin).max(1);
            let (output, column) = state.display.horizontal.layout(&line, available);
            self.terminal
                .write_bytes(&rendered_string_to_bytes(&output))?;
            self.terminal.clear_after_cursor()?;
            state.display.rendered_rows = self
                .measure_terminal_output_from_origin(&output, columns, origin)
                .0;
            state.display.rendered_cursor_row = state.display.rendered_rows;
            self.terminal
                .move_to_column(origin.saturating_add(column) as u16)?;
            return self.terminal.flush();
        }
        let frame =
            self.prepare_wrapped_buffer_frame(state, prompt, base, columns, highlights, suffix);
        self.emit_wrapped_buffer_frame(state, &frame, 0)
    }

    fn wrap_sequence(&self) -> &'static str {
        if self.auto_wrap { "\r\n" } else { "\r\n\r" }
    }

    /// Erase the currently rendered session frame before replacing its state.
    pub(crate) fn clear_current_display_frame(
        &mut self,
        state: &mut EditorState,
    ) -> io::Result<()> {
        let cursor_row = self.current_frame_cursor_row(state);
        let origin = self.origin_column(state) as u16;
        if state.display.has_rendered_frame || state.display.rendered_rows > 0 || cursor_row > 0 {
            if cursor_row > 0 {
                self.terminal.move_up(cursor_row)?;
            }
            self.terminal.move_to_column(origin)?;
            if state.display.has_rendered_frame
                && state.display.rendered_rows == 0
                && cursor_row == 0
            {
                self.terminal.clear_after_cursor()?;
            } else {
                self.terminal.clear_to_screen_end()?;
            }
            self.terminal.flush()?;
        }
        Self::reset_display_frame(state);
        Ok(())
    }

    /// End output below the edit line and start a new redisplay frame.
    pub(crate) fn end_display_output(&mut self, state: &mut EditorState) -> io::Result<()> {
        self.terminal.write("\r\n")?;
        self.terminal.flush()?;
        Self::reset_display_frame(state);
        state.display.initial_column = 0;
        Ok(())
    }

    /// Hand redisplay the current row without clearing the previous frame.
    pub(crate) fn reset_display_frame(state: &mut EditorState) {
        state.display.rendered_rows = 0;
        state.display.rendered_cursor_row = 0;
        state.display.has_rendered_frame = false;
    }

    pub(crate) fn write_tracked_newline(&mut self, state: &mut EditorState) -> io::Result<()> {
        self.terminal.write("\r\n")?;
        state.display.rendered_cursor_row = state.display.rendered_cursor_row.saturating_add(1);
        Ok(())
    }

    fn note_tracked_output(&self, state: &mut EditorState, text: &str) {
        let columns = self.tracked_terminal_columns(state);
        state.display.rendered_cursor_row = state
            .display
            .rendered_cursor_row
            .saturating_add(self.measure_terminal_output(text, columns).0);
    }

    pub(crate) fn write_tracked(&mut self, state: &mut EditorState, text: &str) -> io::Result<()> {
        self.terminal.write(text)?;
        self.note_tracked_output(state, text);
        Ok(())
    }

    pub(crate) fn write_tracked_bytes(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
    ) -> io::Result<()> {
        self.terminal.write_bytes(bytes)?;
        self.note_tracked_output(state, &String::from_utf8_lossy(bytes));
        Ok(())
    }

    pub(crate) fn write_below_rendered_line(
        &mut self,
        state: &mut EditorState,
        text: &str,
    ) -> io::Result<()> {
        self.move_below_rendered_line(state)?;
        self.write_tracked(state, text)
    }

    /// Write a readline error message below the rendered line.
    ///
    /// The message and its terminator go to the terminal's diagnostic sink,
    /// which the built-in terminal points at standard error like GNU
    /// Readline. A sink that is not the terminal's own screen leaves the
    /// display untouched: the message consumes no terminal row, so the next
    /// redisplay starts at the rendered line again instead of erasing what
    /// the terminal already showed above it.
    pub(crate) fn write_diagnostic_below_rendered_line(
        &mut self,
        state: &mut EditorState,
        text: &str,
    ) -> io::Result<()> {
        self.write_diagnostic_bytes_below_rendered_line(state, text.as_bytes())
    }

    pub(crate) fn write_diagnostic_bytes_below_rendered_line(
        &mut self,
        state: &mut EditorState,
        bytes: &[u8],
    ) -> io::Result<()> {
        let on_terminal = self.terminal.diagnostics_use_terminal();
        if on_terminal {
            self.move_below_rendered_line(state)?;
        }
        self.terminal.write_diagnostic_bytes(bytes)?;
        self.terminal.write_diagnostic_bytes(b"\n")?;
        if on_terminal {
            // The message reached the terminal's screen, so its rows moved
            // the cursor the display model tracks. Only cursor accounting
            // needs a text view; the diagnostic itself keeps its exact bytes.
            self.note_tracked_output(state, &String::from_utf8_lossy(bytes));
            state.display.rendered_cursor_row = state.display.rendered_cursor_row.saturating_add(1);
        }
        Ok(())
    }

    pub(crate) fn move_below_rendered_line(&mut self, state: &mut EditorState) -> io::Result<()> {
        let rows_down = state
            .display
            .rendered_rows
            .saturating_sub(state.display.rendered_cursor_row)
            .saturating_add(1);
        for _ in 0..rows_down {
            self.terminal.write("\r\n")?;
        }
        state.display.rendered_cursor_row = state.display.rendered_rows.saturating_add(1);
        Ok(())
    }

    /// Erase the visible rows occupied by the prompt and edit display without scrolling.
    pub(crate) fn erase_rendered_line(&mut self, state: &mut EditorState) -> io::Result<()> {
        let screen_rows = self.terminal_screen_rows(state).max(1);
        let rendered_rows = state.display.rendered_rows as usize + 1;
        let visible_rows = rendered_rows.min(screen_rows);
        let first_visible_row = rendered_rows.saturating_sub(visible_rows);
        let cursor_row = (state
            .display
            .rendered_cursor_row
            .min(state.display.rendered_rows) as usize)
            .saturating_sub(first_visible_row)
            .min(visible_rows - 1);
        let rows_below = visible_rows - cursor_row - 1;

        // Clear downward from the editing point, then upward through the
        // remaining rendered rows. Cursor-down does not scroll at the screen
        // edge, unlike CRLF, which would displace the display. The first
        // rendered row starts at the host-observed origin so unterminated
        // output before the prompt survives; later rows start at column zero.
        let origin = self.origin_column(state) as u16;
        let first_row = rendered_rows.saturating_sub(visible_rows);
        let cursor_is_first = first_row.saturating_add(cursor_row) == 0;
        self.terminal
            .move_to_column(if cursor_is_first { origin } else { 0 })?;
        self.terminal.clear_after_cursor()?;
        for offset in 0..rows_below {
            self.terminal.move_down(1)?;
            // Rows below the cursor are never the first rendered row when
            // the cursor itself is not on it; when the whole frame is one
            // row there are no rows below.
            let row = first_row
                .saturating_add(cursor_row)
                .saturating_add(offset + 1);
            self.terminal
                .move_to_column(if row == 0 { origin } else { 0 })?;
            self.terminal.clear_after_cursor()?;
        }
        if rows_below > 0 {
            self.terminal.move_up(rows_below as u16)?;
        }
        for index in 0..cursor_row {
            self.terminal.move_up(1)?;
            let row = first_row
                .saturating_add(cursor_row)
                .saturating_sub(index + 1);
            self.terminal
                .move_to_column(if row == 0 { origin } else { 0 })?;
            self.terminal.clear_after_cursor()?;
        }
        self.terminal.flush()?;
        Self::reset_display_frame(state);
        Ok(())
    }

    pub(crate) fn clear_display_and_reset(&mut self, state: &mut EditorState) -> io::Result<()> {
        self.terminal.clear_display()?;
        Self::reset_display_frame(state);
        Ok(())
    }

    fn mode_prompt(&self) -> Prompt {
        if !self.flag(BoolVariable::ShowModeInPrompt) {
            return Prompt::new("");
        }
        let raw = match self.keymap.current_builtin() {
            KeyMapName::ViCommand => self
                .variables
                .get_bytes("vi-cmd-mode-string")
                .map(Vec::as_slice)
                .map(bytes_lossless)
                .unwrap_or_else(|| "(cmd)".to_string()),
            KeyMapName::ViInsert => self
                .variables
                .get_bytes("vi-ins-mode-string")
                .map(Vec::as_slice)
                .map(bytes_lossless)
                .unwrap_or_else(|| "(ins)".to_string()),
            _ => self
                .variables
                .get_bytes("emacs-mode-string")
                .map(Vec::as_slice)
                .map(bytes_lossless)
                .unwrap_or_else(|| "@".to_string()),
        };
        // The mode string is read as bytes, so its text is rendered text
        // already: it carries the raw-byte markers of the render domain.
        Prompt::marked_text(raw)
    }
}

/// The modified-line marker GNU prepends when `mark-modified-lines` is on.
/// Ordinary and named-command prompts share this rule so their decorations
/// cannot drift apart.
fn modified_prompt_mark(state: &EditorState, mark_modified: bool) -> &'static str {
    if mark_modified && state.history_entry_index.is_some() && state.history_modified {
        "*"
    } else {
        ""
    }
}

/// Build the GNU named-command prompt: the application prompt stays and
/// `!query` is appended to it. Mode indicators are suppressed while the
/// query is active, like GNU's show-mode-in-prompt redraw.
fn named_command_prompt(state: &EditorState, mark_modified: bool) -> Option<String> {
    let pending = state.input.named_command.as_ref()?;
    Some(format!(
        "{}{}{}{}",
        modified_prompt_mark(state, mark_modified),
        crate::buffer::escape_raw_marker(state.prompt.visible()),
        if pending.marker_hidden { "" } else { "!" },
        escape_named_query_controls(&crate::buffer::escape_raw_marker(&pending.query))
    ))
}

/// Renders control bytes GNU echoes in caret notation inside a prompt.
fn escape_named_query_controls(text: &str) -> String {
    if !text.chars().any(|ch| ch.is_ascii_control()) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() * 2);
    for ch in text.chars() {
        if ch.is_ascii_control() {
            let shown = if ch == '\u{7f}' {
                '?'
            } else {
                char::from(ch as u8 + 0x40)
            };
            out.push('^');
            out.push(shown);
        } else {
            out.push(ch);
        }
    }
    out
}

/// The indicator GNU Readline draws while a numeric argument is pending.
///
/// GNU Readline 8.3 draws `(arg: N) ` in place of the whole prompt while a
/// numeric argument is pending, and the indicator grows with the argument. A
/// sign-only prefix shows its sign, so `M--` draws `(arg: -1) `. The mode
/// indicator is part of the prompt, so it is replaced as well. Measured on
/// the Bash 5.3 host, whose Readline is the 8.3 release, in a PTY.
fn numeric_arg_indicator(state: &EditorState) -> Option<String> {
    let argument = state.numeric_arg?;
    Some(format!("(arg: {argument}) "))
}

fn normalize_terminal_size(size: TerminalSize) -> TerminalSize {
    TerminalSize {
        columns: if size.columns == 0 { 80 } else { size.columns },
        rows: if size.rows == 0 { 24 } else { size.rows },
    }
}

/// Build the horizontal line for a search prompt.
///
/// A raw TAB and its CSI-C moves form one clippable prompt cell: the bytes
/// are emitted when the cell is visible and replaced with spaces when it is
/// clipped. Its logical width is the physical column advance, so it agrees
/// with the wrap-mode prompt measurement.
fn horizontal_search_prompt_line(prompt: &str) -> horizontal::DisplayLine {
    let mut line = horizontal::DisplayLine::default();
    let mut rest = prompt;
    let mut column = 0;
    while let Some(position) = rest.find('\t') {
        let before = &rest[..position];
        line.push_prompt_text(before);
        column += visible_width(before);
        let after = &rest[position + 1..];
        if let Some(tail) = after.strip_prefix(SEARCH_TAB_CORRECTION) {
            let width = tab_expansion(column).len() + SEARCH_TAB_CORRECTIONS;
            line.push_cell(format!("\t{SEARCH_TAB_CORRECTION}"), width);
            column += width;
            rest = tail;
        } else {
            line.push_prompt_text("\t");
            rest = after;
        }
    }
    line.push_prompt_text(rest);
    line
}

fn search_prompt_geometry(prompt: &str, width: usize) -> horizontal::DisplayLine {
    let mut line = horizontal_search_prompt_line(prompt);
    line.push_geometry_width(width.saturating_sub(line.width));
    line
}

fn active_search_prompt(state: &EditorState) -> Option<(String, usize)> {
    let search = state.search.reverse_search.as_ref()?;
    let direction = match search.direction {
        SearchDirection::Backward => "reverse-i-search",
        SearchDirection::Forward => "i-search",
    };
    let failed = if search.query.is_empty() || (search.match_line.is_some() && !search.nul_failed) {
        ""
    } else {
        "failed "
    };
    let prefix = format!("({failed}{direction})");
    // The backtick separating the prefix from the query occupies one cell,
    // so the first query byte is drawn one column past the prefix.
    let (query, extra) =
        crate::state::render_search_query(&search.query, prefix.chars().count() + 1);
    // A literal TAB in the query leaves the terminator drawn and advances the
    // physical column one cell past the query's rendered width; an ordinary
    // query has no such bias. Paired Bash 5.3 fixtures pin both cases.
    let extra = if extra > 0 { extra + 1 } else { extra };
    Some((format!("{prefix}`{query}': "), extra))
}

impl<T, H: HistoryBackend> Editor<T, H>
where
    T: TerminalIo,
{
    pub(crate) fn blink_matching_paren(
        &mut self,
        state: &mut EditorState,
        inserted: &str,
    ) -> Result<(), ReadlineError> {
        // Built-in blink geometry assumes built-in rendering; a replacement
        // owns cursor placement, so there is nothing to blink against.
        if self.has_redisplay_callback() {
            return Ok(());
        }
        if !inserted.ends_with(')') {
            return Ok(());
        }
        let Some(match_pos) = state.buffer.matching_open_paren_before_point() else {
            return Ok(());
        };
        let (prompt, prompt_width, geometry) = self.effective_prompt_with_geometry(state);
        let size = self.tracked_terminal_size(state);
        let columns = size.columns as usize;
        let origin = self.origin_column(state);
        let base = self.buffer_base_column(state, &geometry);
        if self.flag(BoolVariable::HorizontalScrollMode) {
            // Self-insert calls blink before its ordinary redisplay. First
            // update the horizontal viewport so the mapping and the screen
            // describe the same prompt, buffer, and scroll margin.
            self.render(state)?;
            let highlights = self.line_highlights(state);
            let mut buffer = state.buffer.clone();
            buffer.set_point(match_pos);
            let line = buffer.display_buffer(&[]).horizontal_line(
                None,
                self.render_options(),
                base,
                &highlights,
            );
            // Viewport positions are relative to the edit-line origin; add
            // that origin only when moving the physical terminal cursor.
            let position = prompt_width + line.point;
            let Some(column) = state.display.horizontal.visible_column(position) else {
                // GNU temporarily scrolls an offscreen opener into view to
                // blink it, then restores the cursor's original viewport.
                let point = state.buffer.byte_point();
                state.buffer.set_point(match_pos);
                self.render(state)?;
                std::thread::sleep(std::time::Duration::from_millis(500));
                state.buffer.set_point(point);
                self.render(state)?;
                return Ok(());
            };
            self.terminal.write(escape::SAVE_CURSOR)?;
            self.terminal
                .move_to_column(origin.saturating_add(column) as u16)?;
            self.terminal.flush()?;
            std::thread::sleep(std::time::Duration::from_millis(500));
            self.terminal.write(escape::RESTORE_CURSOR)?;
            return Ok(());
        }
        let (match_row, match_col) =
            state
                .buffer
                .rendered_position(match_pos, base, columns, self.render_options());
        let (last_row, point_row, _) =
            state
                .buffer
                .rendered_rows_and_point(base, columns, self.render_options());
        let rows = size.rows as usize;
        let offscreen = last_row.saturating_sub(match_row) >= rows;
        if offscreen {
            // The full redraw scrolls the opener offscreen. Draw only the
            // visible prefix, move to the opener, then restore the real line.
            let highlights = self.line_highlights(state);
            let (mut preview, end_row) = state.buffer.wrapped_prefix(
                base,
                columns,
                rows.max(match_row + 1),
                self.render_options(),
            );
            preview.set_point(match_pos);
            let (buffer, _) = preview.display_buffer(&[]).render_text(
                state.mark,
                self.render_options(),
                base,
                &highlights,
            );
            let frame = format!("{prompt}{buffer}");
            let (_, pending_wrap) =
                self.measure_terminal_output_from_origin(&frame, columns, origin);
            let preview_result = (|| {
                self.terminal.move_up(state.display.rendered_cursor_row)?;
                self.terminal.move_to_column(origin as u16)?;
                self.terminal.clear_to_screen_end()?;
                self.terminal
                    .write_bytes(&rendered_string_to_bytes(&frame))?;
                let rows_back = end_row.saturating_sub(match_row + usize::from(pending_wrap));
                if rows_back > 0 {
                    self.terminal.move_up(rows_back as u16)?;
                }
                self.terminal.move_to_column(match_col as u16)?;
                self.terminal.flush()
            })();
            preview_result?;
            std::thread::sleep(std::time::Duration::from_millis(500));
            self.terminal.move_up(match_row as u16)?;
            self.terminal.move_to_column(origin as u16)?;
            self.terminal.clear_to_screen_end()?;
            Self::reset_display_frame(state);
            self.render(state)?;
            return Ok(());
        }
        self.terminal.write(escape::SAVE_CURSOR)?;
        if point_row > match_row {
            self.terminal.move_up((point_row - match_row) as u16)?;
        }
        self.terminal.move_to_column(match_col as u16)?;
        self.terminal.flush()?;
        std::thread::sleep(std::time::Duration::from_millis(500));
        self.terminal.write(escape::RESTORE_CURSOR)?;
        Ok(())
    }
}

#[cfg(test)]
mod terminal_size_tests {
    use super::{
        TerminalSize, normalize_terminal_size, search_prompt_geometry,
        sgr_sequences_in_prompt_prefix,
    };

    #[test]
    fn zero_dimensions_use_defaults_independently() {
        for (columns, rows, expected_columns, expected_rows) in [
            (0, 0, 80, 24),
            (0, 37, 80, 37),
            (91, 0, 91, 24),
            (91, 37, 91, 37),
        ] {
            assert_eq!(
                normalize_terminal_size(TerminalSize { columns, rows }),
                TerminalSize {
                    columns: expected_columns,
                    rows: expected_rows,
                }
            );
        }
    }

    #[test]
    fn search_prompt_geometry_keeps_literal_tab_cursor_bias() {
        let prompt = "(failed reverse-i-search)`\t\x1b[C\x1b[C\x1b[C': ";
        let geometry = search_prompt_geometry(prompt, 39);

        assert_eq!(geometry.width, 39);
        assert_eq!(geometry.buffer_base_from_origin(0, 80, 8), 39);
    }

    #[test]
    fn prompt_prefix_sgr_replay_excludes_other_terminal_controls() {
        let prefix = "\x1b[32mgreen\x1b[2J\x1b[0m\x1b]title\x1b[31m\x07\x1bPdata\x1b[34m\x1b\\\x1b[?25m\x1b[38:2::1:2:3m";
        assert_eq!(
            sgr_sequences_in_prompt_prefix(prefix),
            "\x1b[32m\x1b[0m\x1b[38:2::1:2:3m"
        );
    }
}
