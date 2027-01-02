use super::{
    DisplayStream, READLINE_SIGNALS, SIGWINCH_RECEIVED, TerminalEvent, TerminalSize,
    poll_for_input, poll_timeout_millis, prepare_readline_termios, read_error_event,
};
use std::time::Duration;

const RESIZE_PROBE_ENV: &str = "SUSHLINE_READ_ERROR_RESIZE_PROBE";
const RESIZE_ROWS: u16 = 29;
const RESIZE_COLUMNS: u16 = 93;

#[test]
fn poll_timeout_rounds_up_and_caps() {
    assert_eq!(poll_timeout_millis(None), -1);
    assert_eq!(poll_timeout_millis(Some(Duration::ZERO)), 0);
    assert_eq!(poll_timeout_millis(Some(Duration::from_nanos(1))), 1);
    assert_eq!(poll_timeout_millis(Some(Duration::from_micros(999))), 1);
    assert_eq!(poll_timeout_millis(Some(Duration::from_millis(1))), 1);
    assert_eq!(poll_timeout_millis(Some(Duration::from_micros(1001))), 2);
    assert_eq!(
        poll_timeout_millis(Some(Duration::from_millis(i32::MAX as u64 + 1))),
        i32::MAX
    );
}

#[test]
fn capped_poll_rechecks_the_original_deadline() {
    use std::cell::Cell;

    let timeout = Duration::from_secs(50 * 24 * 60 * 60);
    let capped_poll = Duration::from_millis(i32::MAX as u64);
    let elapsed = Cell::new(Duration::ZERO);
    let poll_count = Cell::new(0);
    let mut poll_timeouts = Vec::new();
    let event = poll_for_input(
        Some(timeout),
        || elapsed.get(),
        |poll_timeout| {
            poll_timeouts.push(poll_timeout);
            poll_count.set(poll_count.get() + 1);
            elapsed.set(if poll_count.get() == 1 {
                capped_poll
            } else {
                timeout
            });
            0
        },
        || Ok(None),
    )
    .unwrap();

    assert_eq!(event, Some(TerminalEvent::Timeout));
    assert_eq!(poll_count.get(), 2);
    assert_eq!(poll_timeouts, [i32::MAX, i32::MAX]);
}

#[test]
fn interrupted_resize_child_probe() {
    if std::env::var(RESIZE_PROBE_ENV).as_deref() != Ok("1") {
        return;
    }
    SIGWINCH_RECEIVED.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        read_error_event(
            std::io::Error::from_raw_os_error(libc::EINTR),
            DisplayStream::Stdout,
            true,
            &[false; READLINE_SIGNALS.len()],
        )
        .unwrap(),
        TerminalEvent::SignalResize {
            signal: libc::SIGWINCH,
            size: TerminalSize {
                columns: RESIZE_COLUMNS,
                rows: RESIZE_ROWS,
            },
        }
    );
    assert_eq!(
        read_error_event(
            std::io::Error::from_raw_os_error(libc::EINTR),
            DisplayStream::Stdout,
            true,
            &[false; READLINE_SIGNALS.len()],
        )
        .unwrap(),
        TerminalEvent::Wakeup,
        "the pending resize is consumed once"
    );
}

#[test]
fn interrupted_read_reports_pending_resize_from_pty() {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::process::{Command, Stdio};

    let mut master = -1;
    let mut slave = -1;
    let size = libc::winsize {
        ws_row: RESIZE_ROWS,
        ws_col: RESIZE_COLUMNS,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                &size,
            )
        },
        0,
        "open PTY for isolated resize-error probe"
    );
    let _master = unsafe { OwnedFd::from_raw_fd(master) };
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "terminal::unix::tests::interrupted_resize_child_probe",
            "--exact",
            "--nocapture",
        ])
        .env(RESIZE_PROBE_ENV, "1")
        .stdin(Stdio::from(slave))
        .output()
        .expect("spawn isolated resize-error probe");
    assert!(
        output.status.success(),
        "resize-error probe failed: {:?}\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("running 1 test")
            && stdout.contains("terminal::unix::tests::interrupted_resize_child_probe ... ok"),
        "resize-error probe did not execute its child test:\n{stdout}"
    );
}

#[test]
fn interrupted_poll_or_read_without_caught_event_yields_wakeup() {
    // Without a pending caught event, syscall EINTR yields an early wake;
    // the isolated child probe above covers pending SIGWINCH.
    assert_eq!(
        read_error_event(
            std::io::Error::from_raw_os_error(libc::EINTR),
            DisplayStream::Stdout,
            true,
            &[false; READLINE_SIGNALS.len()],
        )
        .unwrap(),
        TerminalEvent::Wakeup
    );
    assert_eq!(
        read_error_event(
            std::io::Error::from_raw_os_error(libc::EIO),
            DisplayStream::Stdout,
            false,
            &[false; READLINE_SIGNALS.len()],
        )
        .unwrap_err()
        .raw_os_error(),
        Some(libc::EIO),
        "other I/O errors must not become timeouts"
    );
}

#[test]
fn synthetic_eight_bit_mode_prepares_strip_flags_by_character_size_and_meta() {
    unsafe {
        let mut cs8: libc::termios = std::mem::zeroed();
        cs8.c_cflag = libc::CS8;
        cs8.c_iflag = libc::ISTRIP | libc::INPCK | libc::IXON;
        prepare_readline_termios(&mut cs8, false);
        assert_eq!(cs8.c_iflag & libc::ISTRIP, 0, "CS8 must clear ISTRIP");
        assert_eq!(cs8.c_iflag & libc::INPCK, 0, "CS8 must clear INPCK");

        let mut cs7: libc::termios = std::mem::zeroed();
        cs7.c_cflag = libc::CS7;
        cs7.c_iflag = libc::ISTRIP | libc::INPCK;
        prepare_readline_termios(&mut cs7, false);
        assert_ne!(cs7.c_iflag & libc::ISTRIP, 0);
        assert_ne!(cs7.c_iflag & libc::INPCK, 0);

        prepare_readline_termios(&mut cs7, true);
        assert_eq!(cs7.c_iflag & libc::ISTRIP, 0, "CS7+meta must clear ISTRIP");
        assert_eq!(cs7.c_iflag & libc::INPCK, 0, "CS7+meta must clear INPCK");
    }
}
