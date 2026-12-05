use crate::buffer::LineBuffer;
use crate::terminal::TerminalSize;

#[derive(Debug, Default)]
pub(crate) struct DisplayState {
    pub(crate) horizontal: crate::display::horizontal::HorizontalViewport,
    pub(crate) line_hint: Option<RenderedLineHint>,
    pub(crate) rendered_rows: u16,
    pub(crate) rendered_cursor_row: u16,
    /// Host prompt contained HT and needs terminal-aware geometry on redraw.
    pub(crate) host_prompt_has_tabs: bool,
    pub(crate) last_terminal_size: Option<TerminalSize>,
    /// Text that was inserted but not drawn yet.
    ///
    /// GNU Readline defers the redisplay of typed text until the input
    /// batch ends. The editor draws the pending text before a key that
    /// interrupts it, so the text comes before what the key writes.
    pub(crate) pending_text: bool,
}

/// A suffix from the most recent successful redraw and the exact input it describes.
#[derive(Debug)]
pub(crate) struct RenderedLineHint {
    pub(crate) source_line: Vec<u8>,
    pub(crate) source_point: usize,
    pub(crate) suffix: Vec<u8>,
}

impl DisplayState {
    pub(crate) fn take_matching_line_hint(&mut self, buffer: &LineBuffer) -> Option<Vec<u8>> {
        let hint = self.line_hint.take()?;
        (hint.source_line == buffer.as_bytes() && hint.source_point == buffer.point())
            .then_some(hint.suffix)
    }
}
