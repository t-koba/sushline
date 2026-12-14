//! Per-editor redisplay replacement.
//!
//! Set a callback with [`crate::Editor::set_redisplay_callback`] to replace
//! the built-in prompt and edit-line rendering. The editor still owns the
//! redraw path, terminal lifecycle, editing, and acceptance. Blocking reads
//! keep the editor's event loop; host-driven sessions keep the caller's event
//! loop and event feeding. In either path, the editor clears the previous
//! frame, places the cursor at column zero of its first row, invokes the
//! callback, records the returned [`RedisplayFrame`], and flushes. The callback
//! leaves the terminal cursor at the edit point and reports its row. There is
//! no process-global state.
//!
//! The callback owns the complete prompt-and-line frame and must draw any
//! prompt content it wants shown, including in already-prompted reads. It
//! receives the raw line bytes and byte point (including cursor-only moves),
//! the mark, the effective prompt text/bytes and width, whether
//! the line is currently hidden by a search or named-command prompt, and the
//! usable terminal dimensions. It draws through [`RedisplayIo`] only, so it
//! cannot read events or change terminal modes. When set, the callback
//! bypasses the configured line highlighter and hinter for that redraw; the
//! accepted bytes are unchanged.

use crate::terminal::{TerminalIo, TerminalSize};
use std::io;

/// Borrowed view of the line state for one redisplay replacement call.
///
/// `line` holds the raw edit-line bytes, which need not be valid UTF-8, and
/// `point` is the byte index of the editing cursor. `prompt` is the effective
/// prompt text the built-in renderer would draw (search, numeric-argument,
/// message, mode, and decoration states included) and `prompt_width` is its
/// cursor width. `prompt_bytes` holds the exact terminal bytes for that
/// prompt: invalid prompt bytes are preserved verbatim there, while `prompt`
/// is a lossy render-domain view. Prefer `prompt_bytes` with
/// [`RedisplayIo::write_bytes`] to redraw a byte-preserving prompt exactly.
/// `line_is_hidden` reports a search or named-command overlay
/// that hides the edit line in the built-in renderer. `start_column` is the
/// zero-based terminal column where the callback begins rendering.
/// `terminal_size` carries the editor's usable dimensions after zero-size and
/// wrap-policy normalization.
#[derive(Debug)]
pub struct RedisplayContext<'a> {
    /// Raw edit-line bytes for this redraw.
    pub line: &'a [u8],
    /// Byte index of the editing cursor.
    pub point: usize,
    /// Byte index of the mark, if set.
    pub mark: Option<usize>,
    /// Effective prompt text the built-in renderer would draw.
    pub prompt: &'a str,
    /// Exact terminal bytes for [`Self::prompt`].
    pub prompt_bytes: &'a [u8],
    /// Cursor width of [`Self::prompt`].
    pub prompt_width: usize,
    /// Zero-based terminal column where this redraw begins.
    pub start_column: usize,
    /// Whether a search or named-command overlay hides the edit line.
    pub line_is_hidden: bool,
    /// Usable terminal dimensions after editor normalization.
    /// On a [`crate::TerminalEvent::Resize`] redraw, these reflect the event
    /// even if the terminal backend still reports the previous size.
    pub terminal_size: TerminalSize,
}

/// Editor-owned frame geometry reported by a redisplay replacement.
///
/// Both rows are zero-based: a single visual row reports `last_row == 0` and
/// `cursor_row == 0`. The editor rejects a frame whose cursor row lies beyond
/// its last row with an I/O error instead of panicking. The callback leaves
/// the physical cursor at the edit point; `cursor_row` reports its row, while
/// the callback chooses the column through [`RedisplayIo::move_to_column`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RedisplayFrame {
    /// Zero-based last rendered row.
    pub last_row: u16,
    /// Zero-based row holding the cursor.
    pub cursor_row: u16,
}

impl RedisplayFrame {
    /// Create a frame from zero-based last and cursor rows.
    pub fn new(last_row: u16, cursor_row: u16) -> Self {
        Self {
            last_row,
            cursor_row,
        }
    }

    /// Frame for output confined to a single visual row.
    pub fn single_line() -> Self {
        Self {
            last_row: 0,
            cursor_row: 0,
        }
    }
}

/// Output-only terminal view handed to a redisplay replacement callback.
///
/// This exposes only the write, clear, cursor, and flush operations needed to
/// render. It deliberately withholds `read_event` and the raw-mode lifecycle,
/// which stay owned by the editor.
pub struct RedisplayIo<'a> {
    terminal: &'a mut dyn TerminalIo,
}

impl<'a> RedisplayIo<'a> {
    pub(crate) fn new(terminal: &'a mut dyn TerminalIo) -> Self {
        Self { terminal }
    }

    /// Write UTF-8 text to the terminal.
    pub fn write(&mut self, text: &str) -> io::Result<()> {
        self.terminal.write(text)
    }

    /// Write raw bytes to the terminal without UTF-8 decoding.
    pub fn write_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.terminal.write_bytes(bytes)
    }

    /// Flush pending terminal output.
    pub fn flush(&mut self) -> io::Result<()> {
        self.terminal.flush()
    }

    /// Clear from the cursor to the end of the line.
    pub fn clear_after_cursor(&mut self) -> io::Result<()> {
        self.terminal.clear_after_cursor()
    }

    /// Clear from the cursor to the end of the screen.
    pub fn clear_to_screen_end(&mut self) -> io::Result<()> {
        self.terminal.clear_to_screen_end()
    }

    /// Move the cursor to a zero-based terminal column.
    pub fn move_to_column(&mut self, column: u16) -> io::Result<()> {
        self.terminal.move_to_column(column)
    }

    /// Move the cursor up by `rows` terminal rows.
    pub fn move_up(&mut self, rows: u16) -> io::Result<()> {
        self.terminal.move_up(rows)
    }

    /// Move the cursor down by `rows` terminal rows without scrolling.
    pub fn move_down(&mut self, rows: u16) -> io::Result<()> {
        self.terminal.move_down(rows)
    }
}

/// Per-editor redisplay replacement callback.
///
/// Stored behind a mutex like the line highlighter so `Send`-only closures
/// keep [`crate::Editor`] `Send` and `Sync`.
pub(crate) type RedisplayCallback = dyn for<'a, 'b> FnMut(RedisplayContext<'a>, RedisplayIo<'b>) -> io::Result<RedisplayFrame>
    + Send;
