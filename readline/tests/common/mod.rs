use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use readline::{TerminalEvent, TerminalIo, TerminalSize};

type EventReader = dyn FnMut(Option<Duration>) -> TerminalEvent + Send;

#[derive(Default)]
pub struct MemoryTerminal {
    events: VecDeque<TerminalEvent>,
    pub reject_reads: bool,
    pub read_from: Option<Mutex<Box<EventReader>>>,
    pub fail_on_write: Option<&'static str>,
    pub fail_on_write_bytes: Option<&'static [u8]>,
    pub shared_fail: Option<Arc<AtomicBool>>,
    pub restores: usize,
    pub out: String,
    shared_out: Option<Arc<Mutex<String>>>,
    pub diagnostic_bytes: Vec<u8>,
    pub columns: u16,
    pub rows: u16,
    pub tty_special: Vec<(u8, &'static str)>,
    pub meta_enabled: Vec<bool>,
    pub keypad_enabled: Vec<bool>,
    pub moved_columns: Vec<u16>,
    pub moved_up: Vec<u16>,
    pub moved_down: Vec<u16>,
    pub cleared_screen: usize,
    pub cleared_lines: usize,
    pub below_content: bool,
    pub trace_cursor_ops: bool,
    pub trace_screen_ops: bool,
    pub track_screen_rows: bool,
    utf8_byte_io: bool,
    pub screen_row: u16,
    pub scrolls: usize,
}

impl MemoryTerminal {
    // The session test reads output while the active session borrows its editor.
    #[allow(dead_code)]
    pub fn capture_output(&mut self) -> Arc<Mutex<String>> {
        let output = Arc::new(Mutex::new(self.out.clone()));
        self.shared_out = Some(output.clone());
        output
    }

    fn write_output(&mut self, text: &str) {
        self.out.push_str(text);
        if self.track_screen_rows {
            let rows = self.rows.max(1);
            for _ in text.bytes().filter(|byte| *byte == b'\n') {
                if self.screen_row + 1 < rows {
                    self.screen_row += 1;
                } else {
                    self.scrolls += 1;
                }
            }
        }
        if let Some(output) = &self.shared_out {
            output.lock().unwrap().push_str(text);
        }
    }

    pub fn with_events(events: Vec<TerminalEvent>) -> Self {
        Self {
            events: events.into(),
            reject_reads: false,
            read_from: None,
            fail_on_write: None,
            fail_on_write_bytes: None,
            shared_fail: None,
            restores: 0,
            out: String::new(),
            shared_out: None,
            diagnostic_bytes: Vec::new(),
            columns: 80,
            rows: 24,
            tty_special: Vec::new(),
            meta_enabled: Vec::new(),
            keypad_enabled: Vec::new(),
            moved_columns: Vec::new(),
            moved_up: Vec::new(),
            moved_down: Vec::new(),
            cleared_screen: 0,
            cleared_lines: 0,
            below_content: false,
            trace_cursor_ops: false,
            trace_screen_ops: false,
            track_screen_rows: false,
            utf8_byte_io: false,
            screen_row: 0,
            scrolls: 0,
        }
    }

    #[allow(dead_code)]
    pub fn with_utf8_byte_io(mut self) -> Self {
        self.utf8_byte_io = true;
        self
    }
}

impl TerminalIo for MemoryTerminal {
    fn uses_utf8_io(&self) -> bool {
        self.utf8_byte_io
    }

    fn enter_raw_mode(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn restore_mode(&mut self) -> io::Result<()> {
        self.restores += 1;
        Ok(())
    }

    fn read_event(&mut self, timeout: Option<Duration>) -> io::Result<TerminalEvent> {
        assert!(!self.reject_reads, "the host supplies input events");
        Ok(match &mut self.read_from {
            Some(read) => read.get_mut().unwrap()(timeout),
            None => self.events.pop_front().unwrap_or(TerminalEvent::Timeout),
        })
    }

    fn write(&mut self, text: &str) -> io::Result<()> {
        if self
            .shared_fail
            .as_ref()
            .is_some_and(|failed| failed.load(Ordering::Relaxed))
        {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if self.fail_on_write == Some(text) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.write_output(text);
        Ok(())
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self
            .shared_fail
            .as_ref()
            .is_some_and(|failed| failed.load(Ordering::Relaxed))
        {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        // Match the configured sequence inside a payload: coalescing adjacent
        // output bytes must not disable a terminal-write failure regression.
        if self.fail_on_write_bytes.is_some_and(|expected| {
            expected.is_empty() || bytes.windows(expected.len()).any(|part| part == expected)
        }) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.write_output(&String::from_utf8_lossy(bytes));
        Ok(())
    }

    fn write_diagnostic_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.diagnostic_bytes.extend_from_slice(bytes);
        self.write_diagnostic(&String::from_utf8_lossy(bytes))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn size(&self) -> io::Result<TerminalSize> {
        Ok(TerminalSize {
            columns: self.columns,
            rows: self.rows,
        })
    }

    fn clear_after_cursor(&mut self) -> io::Result<()> {
        if self.trace_screen_ops {
            self.write_output("\x1b[K");
        }
        self.cleared_lines += 1;
        Ok(())
    }

    fn clear_to_screen_end(&mut self) -> io::Result<()> {
        if self.trace_cursor_ops || self.trace_screen_ops {
            self.write_output("\x1b[J");
        }
        self.cleared_screen += 1;
        self.below_content = false;
        Ok(())
    }

    fn clear_display(&mut self) -> io::Result<()> {
        self.cleared_screen += 1;
        self.below_content = false;
        self.write_output("\r\x1b[J");
        Ok(())
    }

    fn move_to_column(&mut self, column: u16) -> io::Result<()> {
        self.moved_columns.push(column);
        if self.trace_screen_ops {
            if column == 0 {
                self.write_output("\r");
            } else {
                self.write_output(&format!("\x1b[{}G", column + 1));
            }
        }
        Ok(())
    }

    fn set_meta_key_enabled(&mut self, enabled: bool) -> io::Result<()> {
        self.meta_enabled.push(enabled);
        Ok(())
    }

    fn set_application_keypad_enabled(&mut self, enabled: bool) -> io::Result<()> {
        self.keypad_enabled.push(enabled);
        Ok(())
    }

    fn move_up(&mut self, rows: u16) -> io::Result<()> {
        if self.trace_cursor_ops || self.trace_screen_ops {
            self.write_output(&format!("\x1b[{rows}A"));
        }
        self.moved_up.push(rows);
        if self.track_screen_rows {
            self.screen_row = self.screen_row.saturating_sub(rows);
        }
        Ok(())
    }

    fn move_down(&mut self, rows: u16) -> io::Result<()> {
        if self.trace_cursor_ops || self.trace_screen_ops {
            self.write_output(&format!("\x1b[{rows}B"));
        }
        self.moved_down.push(rows);
        if self.track_screen_rows {
            self.screen_row = self
                .screen_row
                .saturating_add(rows)
                .min(self.rows.saturating_sub(1));
        }
        Ok(())
    }

    fn tty_special_bindings(&self) -> Vec<(u8, &'static str)> {
        self.tty_special.clone()
    }
}
