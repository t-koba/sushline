use super::*;
use crate::{DisplayStream, Terminal, TerminalIo};
use std::fs::{File, OpenOptions};
use std::sync::{Mutex, MutexGuard};

fn key(unit: u16, code: u16, flags: u32, repeat: u16) -> KEY_EVENT_RECORD {
    KEY_EVENT_RECORD {
        bKeyDown: 1,
        wRepeatCount: repeat,
        wVirtualKeyCode: code,
        uChar: KEY_EVENT_RECORD_0 { UnicodeChar: unit },
        dwControlKeyState: flags,
        ..Default::default()
    }
}

#[test]
fn capped_finite_wait_rechecks_the_original_deadline() {
    use std::cell::Cell;

    let timeout = Duration::from_secs(60 * 24 * 60 * 60);
    let capped_wait = Duration::from_millis(u64::from(INFINITE - 1));
    let elapsed = Cell::new(Duration::ZERO);
    let wait_count = Cell::new(0);
    let mut requested_waits = Vec::new();
    let ready = wait_for_input(
        Some(timeout),
        || elapsed.get(),
        |wait_millis| {
            requested_waits.push(wait_millis);
            wait_count.set(wait_count.get() + 1);
            elapsed.set(if wait_count.get() == 1 {
                capped_wait
            } else {
                timeout
            });
            WAIT_TIMEOUT
        },
    )
    .unwrap();

    assert!(!ready);
    assert_eq!(wait_count.get(), 2);
    assert_eq!(
        requested_waits,
        [
            INFINITE - 1,
            timeout.saturating_sub(capped_wait).as_millis() as u32
        ]
    );
}

#[test]
fn native_key_encoding() {
    let mut console = Console::default();
    for (unit, code, flags, repeat, expected) in [
        (0x00e9, 0, 0, 2, "éé"),
        (3, 0x43, LEFT_CTRL_PRESSED, 1, "\x03"),
        (0, 0x20, LEFT_CTRL_PRESSED, 1, "\0"),
        (97, 0x41, LEFT_ALT_PRESSED, 1, "\x1ba"),
        (0x20ac, 0x45, RIGHT_ALT_PRESSED | LEFT_CTRL_PRESSED, 1, "€"),
        (0, 0x25, 0, 1, "\x1b[D"),
        (0, 0x27, LEFT_CTRL_PRESSED, 1, "\x1b[1;5C"),
        (0, 0x2e, 0, 1, "\x1b[3~"),
        (9, 0x09, SHIFT_PRESSED, 1, "\x1b[Z"),
        (0, 0x7b, 0, 1, "\x1b[24~"),
        (0, 0x10, SHIFT_PRESSED, 1, ""),
    ] {
        assert_eq!(
            console.key(key(unit, code, flags, repeat)),
            expected.as_bytes()
        );
    }
    assert!(
        console
            .key(KEY_EVENT_RECORD {
                bKeyDown: 0,
                ..key(97, 0, 0, 1)
            })
            .is_empty()
    );
    assert!(console.key(key(0xd83d, 0, 0, 1)).is_empty());
    assert_eq!(console.key(key(0xde80, 0, 0, 1)), "🚀".as_bytes());
    assert!(console.key(key(0xd83d, 0, 0, 1)).is_empty());
    assert_eq!(console.key(key(97, 0, 0, 1)), "�a".as_bytes());
    assert_eq!(console.key(key(0xdc00, 0, 0, 1)), "�".as_bytes());
}

// Console allocation and standard handles are process-wide, so keep each
// fixture isolated from the other console tests even under Rust's test runner.
static TEST_CONSOLE_LOCK: Mutex<()> = Mutex::new(());

// This test deliberately creates a console even on a headless CI runner.
// Never skip: a Windows job without usable console APIs is not evidence.
struct TestConsole {
    old: [HANDLE; 3],
    input: File,
    output: File,
    // Drop the guard after the console files, so the next fixture cannot race cleanup.
    _lock: MutexGuard<'static, ()>,
}

impl TestConsole {
    fn new() -> Self {
        let lock = TEST_CONSOLE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let old = unsafe {
            [
                GetStdHandle(STD_INPUT_HANDLE),
                GetStdHandle(STD_OUTPUT_HANDLE),
                GetStdHandle(STD_ERROR_HANDLE),
            ]
        };
        unsafe {
            FreeConsole();
        }
        assert_ne!(
            unsafe { AllocConsole() },
            0,
            "{}",
            io::Error::last_os_error()
        );
        let open = |name| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(name)
                .unwrap()
        };
        let console = Self {
            old,
            input: open("CONIN$"),
            output: open("CONOUT$"),
            _lock: lock,
        };
        console.handles();
        console
    }
    fn handles(&self) {
        for (which, handle) in [
            (STD_INPUT_HANDLE, self.input.as_raw_handle()),
            (STD_OUTPUT_HANDLE, self.output.as_raw_handle()),
            (STD_ERROR_HANDLE, self.output.as_raw_handle()),
        ] {
            assert_ne!(unsafe { SetStdHandle(which, handle) }, 0);
        }
    }
    fn mode(&self, input: bool) -> u32 {
        let mut mode = 0;
        let handle = if input { &self.input } else { &self.output };
        assert_ne!(
            unsafe { GetConsoleMode(handle.as_raw_handle(), &mut mode) },
            0
        );
        mode
    }
    fn info(&self) -> CONSOLE_SCREEN_BUFFER_INFO {
        let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
        assert_ne!(
            unsafe { GetConsoleScreenBufferInfo(self.output.as_raw_handle(), &mut info) },
            0,
            "{}",
            io::Error::last_os_error()
        );
        info
    }
    fn assert_cursor(&self, x: i16, y: i16) {
        let position = self.info().dwCursorPosition;
        assert_eq!((position.X, position.Y), (x, y));
    }
    fn assert_cursor_at_margin(&self, columns: i16, row: i16) {
        let info = self.info();
        let COORD { X: x, Y: y } = info.dwCursorPosition;
        // A host may report pending wrap at the last cell or just past it.
        assert!(
            y == row && (x == columns - 1 || x == columns),
            "cursor at ({x}, {y}) for {columns} columns (buffer {}x{}, window {}..{} by {}..{})",
            info.dwSize.X,
            info.dwSize.Y,
            info.srWindow.Left,
            info.srWindow.Right,
            info.srWindow.Top,
            info.srWindow.Bottom
        );
    }
    fn assert_full_row(&self, columns: i16) {
        self.assert_cursor_at_margin(columns, 0);
        assert_eq!(self.cell(columns - 1, 0), u16::from(b'x'));
        assert_eq!(self.cell(0, 1), u16::from(b'X'));
    }
    fn cell(&self, x: i16, y: i16) -> u16 {
        let mut chars = [0u16; 1];
        let mut read = 0;
        assert_ne!(
            unsafe {
                ReadConsoleOutputCharacterW(
                    self.output.as_raw_handle(),
                    chars.as_mut_ptr(),
                    1,
                    COORD { X: x, Y: y },
                    &mut read,
                )
            },
            0,
            "{}",
            io::Error::last_os_error()
        );
        assert_eq!(read, 1);
        chars[0]
    }
    fn send(&self, records: &[INPUT_RECORD]) {
        let mut written = 0;
        assert_ne!(
            unsafe {
                WriteConsoleInputW(
                    self.input.as_raw_handle(),
                    records.as_ptr(),
                    records.len() as u32,
                    &mut written,
                )
            },
            0
        );
        assert_eq!(written as usize, records.len());
    }
}

impl Drop for TestConsole {
    fn drop(&mut self) {
        for (which, handle) in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
            .into_iter()
            .zip(self.old)
        {
            unsafe {
                SetStdHandle(which, handle);
            }
        }
        unsafe {
            FreeConsole();
        }
    }
}

fn viewport_size(window: SMALL_RECT) -> TerminalSize {
    TerminalSize {
        columns: (window.Right - window.Left + 1) as u16,
        rows: (window.Bottom - window.Top + 1) as u16,
    }
}

#[test]
fn stderr_display_does_not_require_stdout_console() {
    let console = TestConsole::new();
    assert_ne!(unsafe { SetStdHandle(STD_OUTPUT_HANDLE, 0 as HANDLE) }, 0);
    let mut terminal = Terminal::new();
    terminal.set_display_stream(DisplayStream::Stderr);
    terminal.enter_raw_mode().unwrap();
    assert_eq!(
        terminal.size().unwrap(),
        viewport_size(console.info().srWindow)
    );
    terminal.write("\x1b[Hx").unwrap();
    terminal.flush().unwrap();
    assert_eq!(console.cell(0, 0), u16::from(b'x'));
    assert!(terminal.diagnostics_use_terminal());
    terminal.restore_mode().unwrap();
}

#[test]
fn native_console_lifecycle_events_and_output() {
    let console = TestConsole::new();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        exercise_native_console_lifecycle(&console);
    }));
    drop(console);
    if let Err(payload) = outcome {
        if let Some(message) = payload.downcast_ref::<String>() {
            panic!("{message}");
        }
        if let Some(message) = payload.downcast_ref::<&'static str>() {
            panic!("{message}");
        }
        panic!("native console test panicked with a non-string payload");
    }
}

fn exercise_native_console_lifecycle(console: &TestConsole) {
    let original = (console.mode(true), console.mode(false));
    let codepages = unsafe { (GetConsoleCP(), GetConsoleOutputCP()) };
    let mut terminal = Terminal::new();
    terminal.enter_raw_mode().unwrap();
    terminal.enter_raw_mode().unwrap();
    assert_eq!(
        console.mode(true)
            & (ENABLE_LINE_INPUT
                | ENABLE_ECHO_INPUT
                | ENABLE_PROCESSED_INPUT
                | ENABLE_QUICK_EDIT_MODE),
        0
    );
    assert_ne!(console.mode(true) & ENABLE_WINDOW_INPUT, 0);
    assert_ne!(console.mode(false) & ENABLE_VIRTUAL_TERMINAL_PROCESSING, 0);
    assert_eq!(console.mode(false) & DISABLE_NEWLINE_AUTO_RETURN, 0);
    assert_eq!(
        Terminal::new().enter_raw_mode().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert_ne!(
        unsafe { FlushConsoleInputBuffer(console.input.as_raw_handle()) },
        0
    );
    assert_eq!(
        terminal.read_event(Some(Duration::ZERO)).unwrap(),
        TerminalEvent::Timeout
    );
    console.send(&[
        INPUT_RECORD {
            EventType: FOCUS_EVENT as u16,
            ..Default::default()
        },
        INPUT_RECORD {
            EventType: KEY_EVENT as u16,
            Event: INPUT_RECORD_0 {
                KeyEvent: key(0x00e9, 0, 0, 2),
            },
        },
        INPUT_RECORD {
            EventType: KEY_EVENT as u16,
            Event: INPUT_RECORD_0 {
                KeyEvent: key(3, 0x43, LEFT_CTRL_PRESSED, 1),
            },
        },
    ]);
    assert_eq!(
        terminal.read_event(Some(Duration::ZERO)).unwrap(),
        TerminalEvent::Wakeup
    );
    let timeout = Some(Duration::from_secs(1));
    assert_eq!(
        terminal.read_event(timeout).unwrap(),
        TerminalEvent::Bytes("éé".as_bytes().to_vec())
    );
    assert_eq!(
        terminal.read_event(timeout).unwrap(),
        TerminalEvent::Bytes(vec![3])
    );
    let info = console.info();
    let mut window = info.srWindow;
    window.Right -= 1;
    assert_ne!(
        unsafe { SetConsoleWindowInfo(console.output.as_raw_handle(), 1, &window) },
        0
    );
    let buffer = COORD {
        X: info.dwSize.X - 1,
        Y: info.dwSize.Y,
    };
    assert_ne!(
        unsafe { SetConsoleScreenBufferSize(console.output.as_raw_handle(), buffer) },
        0
    );
    let size = viewport_size(console.info().srWindow);
    assert_ne!(
        size,
        viewport_size(info.srWindow),
        "viewport did not resize"
    );
    assert_eq!(terminal.size().unwrap(), size);
    assert_eq!(
        terminal.read_event(timeout).unwrap(),
        TerminalEvent::Resize(size)
    );
    terminal.write("\x1b[Hé🚀").unwrap();
    terminal.flush().unwrap();
    // ReadConsoleOutputCharacterW reports screen-buffer cells, not UTF-16
    // units; supplementary-plane readback also varies across console hosts.
    // Keep exact readback scoped to the BMP character while exercising the
    // emoji write and flush through the same output path.
    let mut chars = [0u16; 1];
    let mut read = 0;
    assert_ne!(
        unsafe {
            ReadConsoleOutputCharacterW(
                console.output.as_raw_handle(),
                chars.as_mut_ptr(),
                1,
                COORD { X: 0, Y: 0 },
                &mut read,
            )
        },
        0
    );
    assert_eq!(read, 1);
    assert_eq!(chars, [0x00e9]);
    // An invalid byte renders as one U+FFFD cell instead of failing.
    terminal.write("\x1b[H").unwrap();
    terminal.flush().unwrap();
    terminal.write_bytes(&[0xff]).unwrap();
    terminal.flush().unwrap();
    assert_ne!(
        unsafe {
            ReadConsoleOutputCharacterW(
                console.output.as_raw_handle(),
                chars.as_mut_ptr(),
                1,
                COORD { X: 0, Y: 0 },
                &mut read,
            )
        },
        0
    );
    assert_eq!(read, 1);
    assert_eq!(chars, [0xfffd]);
    assert!(terminal.diagnostics_use_terminal());
    terminal.write_diagnostic("diagnostic\r\n").unwrap();
    terminal.restore_mode().unwrap();
    terminal.restore_mode().unwrap();
    assert_eq!((console.mode(true), console.mode(false)), original);
    terminal.enter_raw_mode().unwrap();
    drop(terminal);
    assert_eq!((console.mode(true), console.mode(false)), original);
    assert_eq!(unsafe { (GetConsoleCP(), GetConsoleOutputCP()) }, codepages);

    // A restore error retains ownership for retry, attempts the other mode,
    // and prevents an incomplete session from being reused as raw mode.
    let mut terminal = Terminal::new();
    terminal.enter_raw_mode().unwrap();
    let nonconsole: OwnedHandle = tempfile::tempfile().unwrap().into();
    let saved_input = std::mem::replace(
        &mut terminal.console.saved.as_mut().unwrap().input,
        nonconsole,
    );
    assert!(terminal.restore_mode().is_err());
    assert_eq!(console.mode(false), original.1);
    assert_eq!(
        terminal.enter_raw_mode().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    terminal.console.saved.as_mut().unwrap().input = saved_input;
    terminal.restore_mode().unwrap();
    assert_eq!((console.mode(true), console.mode(false)), original);

    // Failed entry must not change either mode or retain the raw-mode lease.
    let redirected = tempfile::tempfile().unwrap();
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE] {
        assert_ne!(
            unsafe { SetStdHandle(which, redirected.as_raw_handle()) },
            0
        );
        assert_eq!(
            Terminal::new().enter_raw_mode().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!((console.mode(true), console.mode(false)), original);
        console.handles();
    }
    assert_ne!(
        unsafe { SetStdHandle(STD_ERROR_HANDLE, redirected.as_raw_handle()) },
        0
    );
    let mut terminal = Terminal::new();
    assert!(!terminal.diagnostics_use_terminal());
    terminal.write_diagnostic("redirected diagnostic").unwrap();
    console.handles();
    terminal.enter_raw_mode().unwrap();
    // Duplicated handles keep cleanup directed to the original console.
    assert_ne!(
        unsafe { SetStdHandle(STD_INPUT_HANDLE, redirected.as_raw_handle()) },
        0
    );
    terminal.restore_mode().unwrap();
    assert_eq!((console.mode(true), console.mode(false)), original);
}

#[test]
fn failed_final_restore_releases_console_lease() {
    let console = TestConsole::new();
    let original = (console.mode(true), console.mode(false));

    let mut terminal = Terminal::new();
    terminal.enter_raw_mode().unwrap();
    let saved_input = std::mem::replace(
        &mut terminal.console.saved.as_mut().unwrap().input,
        tempfile::tempfile().unwrap().into(),
    );
    assert!(terminal.restore_mode().is_err());
    drop(terminal);

    // Restore the fixture's input mode through the retained console handle;
    // the dropped backend had only the injected non-console replacement left.
    set_mode(&saved_input, original.0).unwrap();
    assert_eq!((console.mode(true), console.mode(false)), original);

    let mut next = Terminal::new();
    next.enter_raw_mode().unwrap();
    next.restore_mode().unwrap();
    assert_eq!((console.mode(true), console.mode(false)), original);
}

#[test]
fn native_console_editor_accepts_utf8_with_utf8_defaults() {
    let console = TestConsole::new();
    let config = || crate::Config {
        inputrc_path: crate::InputrcPath::Disabled,
        ..crate::Config::default()
    };
    // The backend exchanges UTF-8 at the byte boundary, so editor defaults agree.
    let probe = crate::Editor::new(config(), Terminal::new(), crate::History::new());
    assert!(probe.variables().utf8_locale());
    assert!(probe.variables().is_on("input-meta"));
    assert!(probe.variables().is_on("output-meta"));
    assert!(!probe.variables().is_on("convert-meta"));

    let send_line = |console: &TestConsole| {
        console.send(&[
            INPUT_RECORD {
                EventType: KEY_EVENT as u16,
                Event: INPUT_RECORD_0 {
                    KeyEvent: key(0x00e9, 0, 0, 1),
                },
            },
            INPUT_RECORD {
                EventType: KEY_EVENT as u16,
                Event: INPUT_RECORD_0 {
                    KeyEvent: key(0x0d, 0x0d, 0, 1),
                },
            },
        ]);
    };

    send_line(&console);
    let mut editor = crate::Editor::new(config(), Terminal::new(), crate::History::new());
    assert_eq!(
        editor.read_line(crate::Prompt::new("> "), &mut ()).unwrap(),
        crate::ReadlineResult::Line("é".as_bytes().to_vec())
    );

    // An explicit inputrc override stays effective on the native console.
    send_line(&console);
    let mut overridden = crate::Editor::new(config(), Terminal::new(), crate::History::new());
    overridden.load_inputrc_str("set convert-meta on").unwrap();
    assert!(overridden.variables().is_on("convert-meta"));
    assert_ne!(
        overridden
            .read_line(crate::Prompt::new("> "), &mut ())
            .unwrap(),
        crate::ReadlineResult::Line("é".as_bytes().to_vec())
    );
}

// Request a narrow buffer so the renderer's full-row boundary stays small;
// tests use the actual post-resize geometry because Windows may clamp it.
const DEFERRED_WIDTH: i16 = 24;
const DEFERRED_ROWS: i16 = 8;

fn narrow_console(console: &TestConsole) -> (CONSOLE_SCREEN_BUFFER_INFO, i16) {
    let saved = console.info();
    let output = console.output.as_raw_handle();
    let window = SMALL_RECT {
        Left: 0,
        Top: 0,
        Right: DEFERRED_WIDTH - 1,
        Bottom: DEFERRED_ROWS - 1,
    };
    assert_ne!(
        unsafe { SetConsoleWindowInfo(output, 1, &window) },
        0,
        "{}",
        io::Error::last_os_error()
    );
    let buffer = COORD {
        X: DEFERRED_WIDTH,
        Y: DEFERRED_ROWS,
    };
    assert_ne!(
        unsafe { SetConsoleScreenBufferSize(output, buffer) },
        0,
        "{}",
        io::Error::last_os_error()
    );
    assert_ne!(
        unsafe { SetConsoleCursorPosition(output, COORD { X: 0, Y: 0 }) },
        0,
        "{}",
        io::Error::last_os_error()
    );
    // The host can adjust the requested dimensions. Seed the first two
    // buffer rows and exercise the right edge of the resulting viewport.
    let info = console.info();
    let window = info.srWindow;
    let size = viewport_size(window);
    assert_eq!((window.Left, window.Top), (0, 0));
    assert!(
        size.columns >= 4 && size.rows >= 2,
        "viewport too small: {size:?}"
    );
    assert_eq!(
        info.dwSize.X as u16, size.columns,
        "buffer width {} differs from viewport {} (window columns {}..{})",
        info.dwSize.X, size.columns, window.Left, window.Right
    );
    let cells = info.dwSize.X as u32 * 2;
    let mut written = 0;
    assert_ne!(
        unsafe {
            FillConsoleOutputCharacterW(
                output,
                u16::from(b'X'),
                cells,
                COORD { X: 0, Y: 0 },
                &mut written,
            )
        },
        0,
        "{}",
        io::Error::last_os_error()
    );
    assert_eq!(written, cells);
    (saved, size.columns as i16)
}

fn restore_geometry(console: &TestConsole, saved: &CONSOLE_SCREEN_BUFFER_INFO) {
    let output = console.output.as_raw_handle();
    assert_ne!(
        unsafe { SetConsoleScreenBufferSize(output, saved.dwSize) },
        0,
        "{}",
        io::Error::last_os_error()
    );
    assert_ne!(
        unsafe { SetConsoleWindowInfo(output, 1, &saved.srWindow) },
        0,
        "{}",
        io::Error::last_os_error()
    );
    assert_ne!(
        unsafe { SetConsoleCursorPosition(output, saved.dwCursorPosition) },
        0,
        "{}",
        io::Error::last_os_error()
    );
}

fn with_deferred_wrap_console(test: impl FnOnce(&TestConsole, &mut Terminal, i16)) {
    let console = TestConsole::new();
    let (saved, columns) = narrow_console(&console);
    let mut terminal = Terminal::new();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        test(&console, &mut terminal, columns);
    }));
    drop(terminal);
    restore_geometry(&console, &saved);
    drop(console);
    if let Err(payload) = outcome {
        if let Some(message) = payload.downcast_ref::<String>() {
            panic!("{message}");
        }
        if let Some(message) = payload.downcast_ref::<&'static str>() {
            panic!("{message}");
        }
        panic!("deferred-wrap console test panicked with a non-string payload");
    }
}

#[test]
fn native_console_deferred_wrap_at_exact_width() {
    with_deferred_wrap_console(|console, terminal, columns| {
        terminal.enter_raw_mode().unwrap();
        terminal.write("> ").unwrap();
        terminal.write(&"x".repeat((columns - 2) as usize)).unwrap();
        console.assert_full_row(columns);
        // Erase-to-line-end includes the cursor cell; the renderer wraps
        // before clearing so this edge is not lost to a pending-wrap marker.
        terminal.clear_after_cursor().unwrap();
        console.assert_cursor_at_margin(columns, 0);
        assert_eq!(console.cell(0, 0), u16::from(b'>'));
        assert_eq!(console.cell(columns - 1, 0), u16::from(b' '));
        assert_eq!(console.cell(0, 1), u16::from(b'X'));
        assert_eq!(console.cell(columns - 1, 1), u16::from(b'X'));
        terminal.write("\r\n").unwrap();
        console.assert_cursor(0, 1);
    });
}

#[test]
fn native_console_deferred_wrap_wider_text() {
    with_deferred_wrap_console(|console, terminal, columns| {
        terminal.enter_raw_mode().unwrap();
        terminal.write("> ").unwrap();
        terminal.write(&"x".repeat((columns - 2) as usize)).unwrap();
        console.assert_full_row(columns);
        // The next printable cell lands at the start of the next row.
        terminal.write("y").unwrap();
        console.assert_cursor(1, 1);
        assert_eq!(console.cell(0, 1), u16::from(b'y'));
        assert_eq!(console.cell(1, 1), u16::from(b'X'));
    });
}

#[test]
fn native_console_deferred_wrap_backspace_at_edge() {
    with_deferred_wrap_console(|console, terminal, columns| {
        terminal.enter_raw_mode().unwrap();
        terminal.write(&"x".repeat(columns as usize)).unwrap();
        console.assert_full_row(columns);
        terminal.write("\x08").unwrap();
        console.assert_cursor(columns - 2, 0);
        terminal.write("y").unwrap();
        console.assert_cursor(columns - 1, 0);
        assert_eq!(console.cell(columns - 2, 0), u16::from(b'y'));
        assert_eq!(console.cell(columns - 1, 0), u16::from(b'x'));
        assert_eq!(console.cell(0, 1), u16::from(b'X'));
    });
}

#[test]
fn native_console_deferred_wrap_cursor_at_edge() {
    with_deferred_wrap_console(|console, terminal, columns| {
        terminal.enter_raw_mode().unwrap();
        terminal.write(&"x".repeat(columns as usize)).unwrap();
        console.assert_full_row(columns);
        terminal.write("\x1b[D").unwrap();
        console.assert_cursor(columns - 2, 0);
        terminal.write(&format!("\x1b[{columns}G")).unwrap();
        console.assert_cursor(columns - 1, 0);
        assert_eq!(console.cell(0, 1), u16::from(b'X'));
    });
}

#[test]
fn native_console_bare_lf_keeps_implicit_carriage_return() {
    with_deferred_wrap_console(|console, terminal, columns| {
        terminal.enter_raw_mode().unwrap();
        terminal.write(&"x".repeat(columns as usize)).unwrap();
        console.assert_full_row(columns);
        // Without DNAR, LF performs the implicit carriage return as well as
        // the line feed, even when VT processing defers right-edge wrapping.
        terminal.write("\n").unwrap();
        console.assert_cursor(0, 1);
        assert_eq!(console.cell(0, 1), u16::from(b'X'));
    });
}

#[derive(Debug, PartialEq)]
struct RedisplaySample {
    keys_sent: usize,
    cursor: (i16, i16),
    last_cell: u16,
    second_last_cell: u16,
    next_row_first: u16,
    next_row_last: u16,
}

// Feeds the editor one native key event per redisplay and records the screen
// immediately after each redisplay, before the next key is injected.
struct EditorKeys<'a> {
    console: &'a TestConsole,
    events: Vec<INPUT_RECORD>,
    sent: usize,
    samples: Vec<RedisplaySample>,
    last_column: i16,
}

impl crate::Hooks for EditorKeys<'_> {
    fn check_signals(&mut self, _editor: &mut crate::HookEditor<'_>) -> Option<i32> {
        let cursor = self.console.info().dwCursorPosition;
        self.samples.push(RedisplaySample {
            keys_sent: self.sent,
            cursor: (cursor.X, cursor.Y),
            last_cell: self.console.cell(self.last_column, 0),
            second_last_cell: self.console.cell(self.last_column - 1, 0),
            next_row_first: self.console.cell(0, 1),
            next_row_last: self.console.cell(self.last_column, 1),
        });
        if let Some(event) = self.events.get(self.sent) {
            self.console.send(&[*event]);
            self.sent += 1;
        }
        None
    }
}

fn editor_key_event(unit: u16, code: u16, flags: u32) -> INPUT_RECORD {
    INPUT_RECORD {
        EventType: KEY_EVENT as u16,
        Event: INPUT_RECORD_0 {
            KeyEvent: key(unit, code, flags, 1),
        },
    }
}

fn editor_redisplay_samples(
    console: &TestConsole,
    columns: i16,
    typed: usize,
) -> (crate::ReadlineResult, Vec<RedisplaySample>) {
    assert_ne!(
        unsafe { FlushConsoleInputBuffer(console.input.as_raw_handle()) },
        0,
        "{}",
        io::Error::last_os_error()
    );
    let mut events: Vec<INPUT_RECORD> = (0..typed)
        .map(|_| editor_key_event(u16::from(b'x'), u16::from(b'X'), 0))
        .collect();
    events.push(editor_key_event(8, 0x08, 0)); // backspace
    events.push(editor_key_event(2, 0x42, LEFT_CTRL_PRESSED)); // backward-char
    events.push(editor_key_event(6, 0x46, LEFT_CTRL_PRESSED)); // forward-char
    events.push(editor_key_event(13, 0x0d, 0)); // accept-line
    let expected = events.len();
    let mut hooks = EditorKeys {
        console,
        events,
        sent: 0,
        samples: Vec::new(),
        last_column: columns - 1,
    };
    let mut editor = crate::Editor::new(
        crate::Config {
            inputrc_path: crate::InputrcPath::Disabled,
            ..crate::Config::default()
        },
        Terminal::new(),
        crate::History::new(),
    );
    let result = editor
        .read_line(crate::Prompt::new("> "), &mut hooks)
        .unwrap();
    assert_eq!(hooks.sent, expected);
    (result, hooks.samples)
}

#[test]
fn native_console_editor_redisplay_preserves_glyph_at_wrap_boundary() {
    with_deferred_wrap_console(|console, _terminal, columns| {
        let typed = (columns - 2) as usize;
        let (result, samples) = editor_redisplay_samples(console, columns, typed);
        assert_eq!(result, crate::ReadlineResult::Line(vec![b'x'; typed - 1]));

        // "> " plus (columns - 2) glyphs ends at the right edge: the editor
        // writes its wrap, so the final glyph must survive the erase that
        // used to run before it.
        let boundary = samples.iter().find(|s| s.keys_sent == typed).unwrap();
        assert_eq!(boundary.cursor, (0, 1));
        assert_eq!(boundary.last_cell, u16::from(b'x'));
        assert_eq!(boundary.second_last_cell, u16::from(b'x'));
        assert_eq!(boundary.next_row_first, u16::from(b' '));
        assert_eq!(boundary.next_row_last, u16::from(b' '));

        let back = samples.iter().find(|s| s.keys_sent == typed + 1).unwrap();
        assert_eq!(back.cursor, (columns - 1, 0));
        assert_eq!(back.last_cell, u16::from(b' '));
        assert_eq!(back.second_last_cell, u16::from(b'x'));
        let left = samples.iter().find(|s| s.keys_sent == typed + 2).unwrap();
        assert_eq!(left.cursor, (columns - 2, 0));
        let right = samples.iter().find(|s| s.keys_sent == typed + 3).unwrap();
        assert_eq!(right.cursor, (columns - 1, 0));
    });
}

#[test]
fn native_console_editor_redisplay_nonboundary_control() {
    with_deferred_wrap_console(|console, _terminal, columns| {
        let typed = (columns - 3) as usize;
        let (result, samples) = editor_redisplay_samples(console, columns, typed);
        assert_eq!(result, crate::ReadlineResult::Line(vec![b'x'; typed - 1]));

        // One glyph short of the edge: erase-to-line-end still clears from
        // the cursor, leaving the final glyph at columns - 2. That clear is
        // line-scoped, so the fixture's row-one fill stays untouched when no
        // wrap sequence is emitted.
        let control = samples.iter().find(|s| s.keys_sent == typed).unwrap();
        assert_eq!(control.cursor, (columns - 1, 0));
        assert_eq!(control.last_cell, u16::from(b' '));
        assert_eq!(control.second_last_cell, u16::from(b'x'));
        assert_eq!(control.next_row_first, u16::from(b'X'));
        assert_eq!(control.next_row_last, u16::from(b'X'));
    });
}

#[test]
fn console_text_passes_valid_utf8_through() {
    assert_eq!(
        console_text("prompt> \u{65e5}\u{672c}".as_bytes()),
        "prompt> \u{65e5}\u{672c}"
    );
    assert_eq!(console_text(b""), "");
}

#[test]
fn console_text_replaces_each_invalid_byte_with_one_cell() {
    assert_eq!(console_text(b"P\xff> "), "P\u{fffd}> ");
    // An incomplete trailing sequence becomes one replacement per byte.
    assert_eq!(console_text(&[0xe3, 0x81]), "\u{fffd}\u{fffd}");
    assert_eq!(console_text(b"a\xff\xfeb"), "a\u{fffd}\u{fffd}b");
}
