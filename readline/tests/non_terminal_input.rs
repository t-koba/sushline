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
}
