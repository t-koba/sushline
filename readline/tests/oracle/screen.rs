//! A terminal screen model for screen-level oracle assertions.
//!
//! The model renders the bytes a program wrote to a PTY onto a grid of rows
//! and columns, so an assertion can observe what a user sees on the terminal
//! instead of what the program wrote to the stream. The model covers the
//! control sequences the editor and GNU Readline use. It records basic SGR
//! foreground state on cells for screen-level color assertions. Printable
//! Unicode scalars occupy their `unicode-width` cell count, and zero-width
//! scalars attach to the preceding cell when present. It does not simulate
//! grapheme shaping or terminal reflow. Wrapping is deferred xterm-style: filling
//! the last cell arms a pending wrap that the next printable completes.

use std::iter::Peekable;
use std::str::Chars;

/// A cell's foreground state in the screen model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Foreground {
    Default,
    Ansi(u8),
    Other,
}

/// A rendered terminal screen.
pub(super) struct Screen {
    rows: usize,
    columns: usize,
    cells: Vec<Vec<Option<String>>>,
    foregrounds: Vec<Vec<Foreground>>,
    foreground: Foreground,
    row: usize,
    column: usize,
    saved: (usize, usize),
    wrap_pending: bool,
}

impl Screen {
    /// A screen of `rows` rows and `columns` columns.
    pub(super) fn new(rows: usize, columns: usize) -> Self {
        Self {
            rows,
            columns,
            cells: vec![vec![Some(" ".to_string()); columns]; rows],
            foregrounds: vec![vec![Foreground::Default; columns]; rows],
            foreground: Foreground::Default,
            row: 0,
            column: 0,
            saved: (0, 0),
            wrap_pending: false,
        }
    }

    /// Widens the grid without reflowing rows already rendered at the old
    /// width. The cursor keeps its row and clamps to the new width; any
    /// pending deferred wrap is cleared.
    pub(super) fn resize(&mut self, columns: usize) {
        assert!(columns >= self.columns, "screen fixture only widens");
        for row in &mut self.cells {
            row.resize(columns, Some(" ".to_string()));
        }
        for row in &mut self.foregrounds {
            row.resize(columns, Foreground::Default);
        }
        self.columns = columns;
        self.column = self.column.min(columns - 1);
        self.saved.1 = self.saved.1.min(columns - 1);
        self.wrap_pending = false;
    }

    /// Renders the bytes a program wrote to the terminal.
    pub(super) fn feed(&mut self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        let mut characters = text.chars().peekable();
        while let Some(character) = characters.next() {
            match character {
                '\x1b' => self.escape(&mut characters),
                '\r' => {
                    self.column = 0;
                    self.wrap_pending = false;
                }
                '\n' => {
                    self.advance_row();
                    self.wrap_pending = false;
                }
                '\x08' => {
                    self.column = self.column.saturating_sub(1);
                    self.wrap_pending = false;
                }
                '\t' => {
                    let next_stop = ((self.column / 8) + 1) * 8;
                    // xterm-style HT stops at the right margin if no tab stop
                    // remains on the visible row.
                    self.column = next_stop.min(self.columns.saturating_sub(1));
                    self.wrap_pending = false;
                }
                '\x07' => {}
                _ => self.put(character),
            }
        }
    }

    /// Whether any row of the screen shows `text`.
    pub(super) fn shows(&self, text: &str) -> bool {
        (0..self.rows).any(|row| self.row_text(row).contains(text))
    }

    /// The rendered rows at the last point where a row starts with `text`.
    ///
    /// A display that is drawn and then replaced (the pending numeric
    /// argument indicator, which the prompt replaces) is on the screen only
    /// between two writes, so every prefix of the stream is rendered. The
    /// indicator takes the place of the prompt, so it starts the row, and
    /// the last prefix whose row starts with it is the settled display: the
    /// prompt that follows starts the row again. A prefix that ends inside
    /// a multibyte character renders that character as a replacement
    /// character, so the text a case looks for has to be ASCII.
    pub(super) fn last_rows_starting_with(&self, bytes: &[u8], text: &str) -> Option<Vec<String>> {
        let mut rows = None;
        for end in 1..=bytes.len() {
            let mut screen = Screen::new(self.rows, self.columns);
            screen.feed(&bytes[..end]);
            if screen.rows_text().iter().any(|row| row.starts_with(text)) {
                rows = Some(screen.rows_text());
            }
        }
        rows
    }

    /// The rendered rows, for a failure message.
    pub(super) fn rows_text(&self) -> Vec<String> {
        (0..self.rows).map(|row| self.row_text(row)).collect()
    }

    /// The zero-based rendered cursor position (row, column).
    pub(super) fn cursor(&self) -> (usize, usize) {
        (self.row, self.column)
    }

    /// The foreground applied to a rendered cell.
    pub(super) fn foreground_at(&self, row: usize, column: usize) -> Foreground {
        self.foregrounds[row][column]
    }

    /// The rendered text of a row, without its trailing spaces.
    fn row_text(&self, row: usize) -> String {
        let mut text = String::new();
        for value in self.cells[row].iter().flatten() {
            text.push_str(value);
        }
        text.trim_end().to_string()
    }

    fn cell_width(cell: &Option<String>) -> usize {
        cell.as_deref()
            .map(|text| {
                text.chars()
                    .map(|character| unicode_width::UnicodeWidthChar::width(character).unwrap_or(0))
                    .sum()
            })
            .unwrap_or(0)
    }

    fn clear_cell(&mut self, row: usize, column: usize) {
        if column >= self.columns {
            return;
        }
        if self.cells[row][column].is_none() {
            if column > 0 && Self::cell_width(&self.cells[row][column - 1]) == 2 {
                self.cells[row][column - 1] = Some(" ".to_string());
                self.foregrounds[row][column - 1] = Foreground::Default;
            }
        } else if Self::cell_width(&self.cells[row][column]) == 2
            && column + 1 < self.columns
            && self.cells[row][column + 1].is_none()
        {
            self.cells[row][column + 1] = Some(" ".to_string());
            self.foregrounds[row][column + 1] = Foreground::Default;
        }
        self.cells[row][column] = Some(" ".to_string());
        self.foregrounds[row][column] = Foreground::Default;
    }

    fn normalize_row(&mut self, row: usize) {
        let mut column = 0;
        while column < self.columns {
            let width = Self::cell_width(&self.cells[row][column]);
            if width == 2 && column + 1 < self.columns && self.cells[row][column + 1].is_none() {
                column += 2;
            } else {
                if width == 2 || self.cells[row][column].is_none() {
                    self.cells[row][column] = Some(" ".to_string());
                    self.foregrounds[row][column] = Foreground::Default;
                }
                column += 1;
            }
        }
    }

    fn advance_row(&mut self) {
        if self.row == self.rows - 1 {
            self.cells.rotate_left(1);
            self.cells[self.row].fill_with(|| Some(" ".to_string()));
            self.foregrounds.rotate_left(1);
            self.foregrounds[self.row].fill(Foreground::Default);
        } else {
            self.row += 1;
        }
    }

    fn put(&mut self, character: char) {
        if character.is_control() {
            return;
        }
        let width = unicode_width::UnicodeWidthChar::width(character).unwrap_or(0);
        if width == 0 {
            if self.wrap_pending {
                let mut previous = self.column;
                if self.cells[self.row][previous].is_none() && previous > 0 {
                    previous -= 1;
                }
                if let Some(value) = self.cells[self.row][previous].as_mut() {
                    value.push(character);
                }
            } else if self.column > 0 {
                let mut previous = self.column - 1;
                if self.cells[self.row][previous].is_none() && previous > 0 {
                    previous -= 1;
                }
                if let Some(value) = self.cells[self.row][previous].as_mut() {
                    value.push(character);
                }
            }
            return;
        }
        if width > self.columns {
            return;
        }
        if self.wrap_pending {
            self.advance_row();
            self.column = 0;
            self.wrap_pending = false;
        }
        if self.column + width > self.columns {
            self.advance_row();
            self.column = 0;
        }
        for column in self.column..self.column + width {
            self.clear_cell(self.row, column);
        }
        self.cells[self.row][self.column] = Some(character.to_string());
        self.foregrounds[self.row][self.column] = self.foreground;
        if width == 2 {
            self.cells[self.row][self.column + 1] = None;
            self.foregrounds[self.row][self.column + 1] = self.foreground;
        }
        if self.column + width == self.columns {
            self.wrap_pending = true;
            // The cursor rests on the rightmost cell while the wrap is
            // pending, including for a wide character ending at the margin.
            self.column = self.columns - 1;
        } else {
            self.column += width;
        }
    }

    fn escape(&mut self, characters: &mut Peekable<Chars<'_>>) {
        match characters.next() {
            Some('[') => self.control_sequence(characters),
            Some(']') => {
                // An operating system command ends with BEL or with the
                // string terminator.
                while let Some(character) = characters.next() {
                    if character == '\x07' {
                        break;
                    }
                    if character == '\x1b' {
                        characters.next();
                        break;
                    }
                }
            }
            Some('7') => self.saved = (self.row, self.column),
            Some('8') => {
                self.row = self.saved.0;
                self.column = self.saved.1;
                self.wrap_pending = false;
            }
            Some('(') | Some(')') => {
                // A character set selection ends with a final byte.
                characters.next();
            }
            _ => {}
        }
    }

    fn control_sequence(&mut self, characters: &mut Peekable<Chars<'_>>) {
        let mut parameters = String::new();
        let mut final_byte = None;
        for character in characters.by_ref() {
            if ('\x40'..='\x7e').contains(&character) {
                final_byte = Some(character);
                break;
            }
            parameters.push(character);
        }
        let Some(final_byte) = final_byte else {
            return;
        };
        self.apply(&parameters, final_byte);
    }

    fn apply(&mut self, parameters: &str, final_byte: char) {
        let numbers: Vec<usize> = parameters
            .trim_start_matches('?')
            .split(';')
            .map(|value| value.parse().unwrap_or(0))
            .collect();
        let count = |index: usize| -> usize {
            match numbers.get(index) {
                Some(0) | None => 1,
                Some(value) => *value,
            }
        };
        match final_byte {
            'A' => {
                self.wrap_pending = false;
                self.row = self.row.saturating_sub(count(0));
            }
            'B' => {
                self.wrap_pending = false;
                self.row = (self.row + count(0)).min(self.rows - 1);
            }
            'C' => {
                self.wrap_pending = false;
                self.column = (self.column + count(0)).min(self.columns - 1);
            }
            'D' => {
                self.wrap_pending = false;
                self.column = self.column.saturating_sub(count(0));
            }
            'G' => {
                self.wrap_pending = false;
                self.column = (count(0) - 1).min(self.columns - 1);
            }
            'H' | 'f' => {
                self.wrap_pending = false;
                self.row = (count(0) - 1).min(self.rows - 1);
                self.column = (count(1) - 1).min(self.columns - 1);
            }
            '@' => {
                self.wrap_pending = false;
                self.insert_characters(count(0));
            }
            'P' => {
                self.wrap_pending = false;
                self.delete_characters(count(0));
            }
            'J' => {
                self.wrap_pending = false;
                self.erase_display(numbers.first().copied().unwrap_or(0));
            }
            'K' => {
                self.wrap_pending = false;
                self.erase_line(numbers.first().copied().unwrap_or(0));
            }
            'm' => self.apply_sgr(parameters),
            'h' | 'l' => {}
            's' => {
                self.wrap_pending = false;
                self.saved = (self.row, self.column);
            }
            'u' => {
                self.wrap_pending = false;
                self.row = self.saved.0;
                self.column = self.saved.1;
            }
            _ => {}
        }
    }

    fn apply_sgr(&mut self, parameters: &str) {
        let mut parameters = parameters.split(';');
        while let Some(parameter) = parameters.next() {
            let code = if parameter.is_empty() {
                Some(0)
            } else {
                parameter
                    .split(':')
                    .next()
                    .and_then(|part| part.parse::<u8>().ok())
            };
            let Some(code) = code else { continue };
            match code {
                0 | 39 => self.foreground = Foreground::Default,
                30..=37 | 90..=97 => self.foreground = Foreground::Ansi(code),
                38 => {
                    self.foreground = Foreground::Other;
                    match parameters.next() {
                        Some("5") => {
                            parameters.next();
                        }
                        Some("2") => {
                            for _ in 0..3 {
                                parameters.next();
                            }
                        }
                        _ => {}
                    }
                }
                48 => match parameters.next() {
                    Some("5") => {
                        parameters.next();
                    }
                    Some("2") => {
                        for _ in 0..3 {
                            parameters.next();
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    /// Inserts blank characters at the cursor, pushing the rest of the row
    /// to the right.
    fn insert_characters(&mut self, count: usize) {
        let row = self.row;
        for _ in 0..count {
            self.cells[row].insert(self.column, Some(" ".to_string()));
            self.foregrounds[row].insert(self.column, Foreground::Default);
        }
        self.cells[row].truncate(self.columns);
        self.foregrounds[row].truncate(self.columns);
        self.normalize_row(row);
    }

    /// Deletes characters at the cursor, pulling the rest of the row to the
    /// left.
    fn delete_characters(&mut self, count: usize) {
        let row = self.row;
        for _ in 0..count {
            if self.column < self.cells[row].len() {
                self.cells[row].remove(self.column);
                self.cells[row].push(Some(" ".to_string()));
                self.foregrounds[row].remove(self.column);
                self.foregrounds[row].push(Foreground::Default);
            }
        }
        self.normalize_row(row);
    }

    fn erase_display(&mut self, mode: usize) {
        match mode {
            0 => {
                self.erase_line(0);
                for row in (self.row + 1)..self.rows {
                    self.clear_row(row);
                }
            }
            1 => {
                for row in 0..self.row {
                    self.clear_row(row);
                }
                self.erase_line(1);
            }
            _ => {
                for row in 0..self.rows {
                    self.clear_row(row);
                }
            }
        }
    }

    fn erase_line(&mut self, mode: usize) {
        let row = self.row;
        match mode {
            0 => {
                for column in self.column..self.columns {
                    self.clear_cell(row, column);
                }
            }
            1 => {
                for column in 0..=self.column.min(self.columns - 1) {
                    self.clear_cell(row, column);
                }
            }
            _ => self.clear_row(row),
        }
    }

    fn clear_row(&mut self, row: usize) {
        self.cells[row] = vec![Some(" ".to_string()); self.columns];
        self.foregrounds[row] = vec![Foreground::Default; self.columns];
    }
}

#[cfg(test)]
mod tests {
    use super::Screen;

    #[cfg(target_os = "linux")]
    #[test]
    fn clear_redraw_resets_wrapped_text_and_cursor() {
        let mut screen = Screen::new(3, 4);
        screen.feed(b"obsolete text");
        screen.feed(b"\x1b[H\x1b[2J1234\r\n56");
        assert_eq!(screen.rows_text(), ["1234", "56", ""]);
        assert_eq!(screen.cursor(), (1, 2));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn widening_keeps_wrapped_rows_in_place() {
        let mut screen = Screen::new(3, 4);
        screen.feed(b"abcdef");
        assert_eq!(screen.rows_text(), ["abcd", "ef", ""]);
        assert_eq!(screen.cursor(), (1, 2));

        screen.resize(8);
        assert_eq!(screen.rows_text(), ["abcd", "ef", ""]);
        assert_eq!(screen.cursor(), (1, 2));
    }

    #[test]
    fn wide_characters_occupy_two_cells_and_cursor_motion_uses_cells() {
        let mut screen = Screen::new(2, 80);
        screen.feed("P>abcdefghi中jklmno".as_bytes());
        assert_eq!(screen.row_text(0), "P>abcdefghi中jklmno");
        assert_eq!(screen.cursor(), (0, 19));

        screen.feed(b"\x1b[6D");
        assert_eq!(screen.cursor(), (0, 13));
    }

    #[test]
    fn wide_character_at_margin_leaves_cursor_on_rightmost_cell() {
        let mut screen = Screen::new(2, 4);
        screen.feed("ab\u{4e2d}".as_bytes());
        assert_eq!(screen.cursor(), (0, 3));

        screen.feed(b"\x1b[D");
        assert_eq!(screen.cursor(), (0, 2));

        let mut screen = Screen::new(2, 4);
        screen.feed("ab\u{4e2d}c".as_bytes());
        assert_eq!(screen.rows_text(), ["ab\u{4e2d}", "c"]);
        assert_eq!(screen.cursor(), (1, 1));
    }

    #[test]
    fn zero_width_scalar_attaches_to_previous_cell() {
        let mut screen = Screen::new(2, 12);
        screen.feed("e\u{301}X".as_bytes());
        assert_eq!(screen.row_text(0), "e\u{301}X");
        assert_eq!(screen.cursor(), (0, 2));
    }

    #[test]
    fn overwriting_wide_character_clears_its_continuation() {
        let mut screen = Screen::new(2, 10);
        screen.feed("中\rX\x1b[2CY".as_bytes());
        assert_eq!(screen.row_text(0), "X  Y");
        assert_eq!(screen.cursor(), (0, 4));
    }

    #[test]
    fn erasing_from_wide_continuation_clears_the_character() {
        let mut screen = Screen::new(2, 10);
        screen.feed("中\r\x1b[2G\x1b[K".as_bytes());
        assert_eq!(screen.row_text(0), "");
    }

    #[test]
    fn character_shifts_preserve_wide_cell_pairs() {
        let mut inserted = Screen::new(2, 12);
        inserted.feed("aX中b\r\x1b[1@Z".as_bytes());
        assert_eq!(inserted.row_text(0), "ZaX中b");

        let mut deleted = Screen::new(2, 12);
        deleted.feed("a中b\r\x1b[1P".as_bytes());
        assert_eq!(deleted.row_text(0), "中b");
    }

    #[test]
    fn deleted_characters_pull_the_row_left() {
        let mut screen = Screen::new(2, 10);
        screen.feed(b"abcdef\x1b[3D\x1b[2P");
        assert_eq!(screen.row_text(0), "abcf");
    }

    #[test]
    fn inserted_characters_push_the_row_right() {
        let mut screen = Screen::new(2, 10);
        screen.feed(b"abcdef\x1b[3D\x1b[2@");
        assert_eq!(screen.row_text(0), "abc  def");
    }
}
