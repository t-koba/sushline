//! Reading from a non-terminal input stream on Unix.
//!
//! A pipe is not a terminal: the built-in backend must read it without raw
//! mode, keep the editor's key processing, and write no display output when
//! standard output is also a pipe.

#[cfg(unix)]
mod unix {
    use std::io::Write;
    use std::process::{Command, Output, Stdio};

    /// Run the harness over piped standard input and output.
    fn run(reads: usize, input: &[u8]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sushline-harness"))
            // Keep inputrc discovery deterministic across hosts.
            .env("INPUTRC", "/nonexistent/inputrc")
            .env("SUSHLINE_PROMPT", "prompt> ")
            .env("SUSHLINE_READS", reads.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run harness");
        child
            .stdin
            .take()
            .expect("piped stdin")
            .write_all(input)
            .expect("write harness input");
        child.wait_with_output().expect("collect harness output")
    }

    #[test]
    fn piped_input_reads_lines_without_terminal_output() {
        let output = run(2, b"one\ntwo\n");
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "SUSHLINE_ACCEPTED_1:one\nSUSHLINE_ACCEPTED_2:two\n"
        );
        assert!(output.stderr.is_empty());
    }

    #[test]
    fn piped_input_keeps_editing_keys() {
        // Ctrl-B moves before the last character; Ctrl-U kills the line.
        let output = run(2, b"abc\x02X\nhello\x15world\n");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "SUSHLINE_ACCEPTED_1:abXc\nSUSHLINE_ACCEPTED_2:world\n"
        );
    }

    #[test]
    fn piped_input_accepts_a_final_line_without_newline() {
        let output = run(1, b"last");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "SUSHLINE_ACCEPTED:last\n"
        );
    }

    #[test]
    fn empty_piped_input_reports_eof() {
        let output = run(1, b"");
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&output.stdout), "SUSHLINE_EOF\n");
    }

    #[test]
    fn pty_input_can_display_on_stderr_without_polluting_stdout() {
        use std::fs::File;
        use std::io::{self, Read};
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::time::{Duration, Instant};

        fn read_until(master: &mut File, expected: &[u8]) -> io::Result<Vec<u8>> {
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut bytes = Vec::new();
            while !bytes.windows(expected.len()).any(|part| part == expected) {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let millis = remaining.as_millis().min(i32::MAX as u128) as i32;
                let mut descriptor = libc::pollfd {
                    fd: master.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                let ready = unsafe { libc::poll(&mut descriptor, 1, millis) };
                if ready <= 0 {
                    return Err(if ready == 0 {
                        io::Error::new(io::ErrorKind::TimedOut, "prompt was not displayed")
                    } else {
                        io::Error::last_os_error()
                    });
                }
                let mut chunk = [0; 1024];
                let read = master.read(&mut chunk)?;
                if read == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "PTY closed before the prompt was displayed",
                    ));
                }
                bytes.extend_from_slice(&chunk[..read]);
            }
            Ok(bytes)
        }

        let mut master = -1;
        let mut slave = -1;
        let size = libc::winsize {
            ws_row: 24,
            ws_col: 80,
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
            "open PTY for split-stream display test"
        );
        let mut master = unsafe { File::from_raw_fd(master) };
        let slave = unsafe { File::from_raw_fd(slave) };
        let mut child = Command::new(env!("CARGO_BIN_EXE_sushline-harness"))
            .env("INPUTRC", "/nonexistent/inputrc")
            .env("SUSHLINE_PROMPT", "prompt> ")
            .env("SUSHLINE_READS", "1")
            .env("SUSHLINE_DISPLAY_STREAM", "stderr")
            .stdin(Stdio::from(slave.try_clone().expect("clone PTY slave")))
            .stdout(Stdio::piped())
            .stderr(Stdio::from(slave))
            .spawn()
            .expect("run harness with split display stream");
        let display = match read_until(&mut master, b"prompt> ") {
            Ok(display) => display,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("built-in display did not reach stderr's PTY: {error}");
            }
        };
        assert!(display.windows(8).any(|part| part == b"prompt> "));
        master.write_all(b"answer\r").expect("send line to PTY");
        let output = child.wait_with_output().expect("collect harness output");
        assert!(output.status.success());
        assert_eq!(output.stdout, b"SUSHLINE_ACCEPTED:answer\n");
    }
}
