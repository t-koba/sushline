//! Shared Bash/Sushline PTY setup used by the oracle groups; these helpers are
//! test infrastructure and do not assert an independent compatibility claim.

use super::host::require_oracle_host;
use portable_pty::{
    Child, CommandBuilder, ExitStatus, MasterPty, NativePtySystem, PtySize, PtySystem,
};
use std::fs;
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

pub(super) const READY_PROMPT: &str = "SUSHLINE_READY>";

pub(super) fn c_utf8_locale_available() -> bool {
    let Ok(locale) = Command::new("locale")
        .arg("charmap")
        .env("LC_ALL", "C.UTF-8")
        .output()
    else {
        return false;
    };
    locale.status.success()
        && String::from_utf8_lossy(&locale.stdout)
            .trim()
            .eq_ignore_ascii_case("UTF-8")
}
pub(super) fn run_bash_readline(keys: &[u8]) -> String {
    run_bash_readline_with_bindings(keys, "")
}

pub(super) fn run_bash_readline_with_bindings(keys: &[u8], bindings: &str) -> String {
    run_bash_readline_with_bindings_and_history(keys, bindings, &[])
}

pub(super) fn run_bash_readline_with_setup(keys: &[u8], setup: &str) -> String {
    let mut command = CommandBuilder::new("bash");
    isolate_startup_inputrc(&mut command);
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; {setup}; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    run_pty_with_size(
        command,
        keys,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    )
}

/// Runs the GNU host's interrupt case, retrying a host hang.
///
/// GNU Readline re-raises the interrupt for the shell, and the shell's
/// handler can land in the startup of its next session, so the host
/// sometimes waits instead of showing the next prompt. The host then
/// reaches no stop marker and the driver waits for its bound. That race
/// belongs to the host: Sushline's editor returns the interrupt without
/// re-raising it. The case therefore retries the host run, accepts only a
/// run that shows everything the case asserts, and reports the attempts it
/// made.
pub(super) fn run_bash_interactive_after_ctrl_c() -> String {
    let mut output = String::new();
    for attempt in 1..=BASH_INTERRUPT_ATTEMPTS {
        output = run_bash_interactive_after_ctrl_c_once();
        if bash_interrupt_run_is_complete(&output) {
            if attempt > 1 {
                eprintln!("the GNU host run needed {attempt} attempts");
            }
            return output;
        }
        eprintln!("the GNU host run attempt {attempt} did not reach the next prompt");
    }
    output
}

/// Attempts for the GNU host run of the interrupt case.
const BASH_INTERRUPT_ATTEMPTS: usize = 5;

/// The markers the interrupt case asserts about the host run.
const BASH_INTERRUPT_MARKERS: [&str; 4] = [
    "^C",
    "SUSHLINE_READY1>^C",
    "SUSHLINE_READY2>",
    "SUSHLINE_ACCEPTED:ok",
];

/// Whether the host run shows everything the interrupt case asserts.
fn bash_interrupt_run_is_complete(output: &str) -> bool {
    BASH_INTERRUPT_MARKERS
        .iter()
        .all(|marker| output.contains(marker))
}

fn run_bash_interactive_after_ctrl_c_once() -> String {
    run_bash_interactive_after_ctrl_c_once_with_keys(b"abc\x03")
}

fn run_bash_interactive_after_ctrl_c_once_with_keys(keys: &[u8]) -> String {
    // Unique prompts prevent partial-line redisplay from releasing the next PTY step.
    let mut command = CommandBuilder::new("bash");
    command.env("PS1", "SUSHLINE_READY1>");
    command.env("__sushline_prompt_count", "0");
    command.env(
        "PROMPT_COMMAND",
        "__sushline_prompt_count=$((__sushline_prompt_count + 1)); PS1=\"SUSHLINE_READY${__sushline_prompt_count}>\"",
    );
    command.args(["--noprofile", "--norc", "-i"]);
    run_pty_steps_until_with_timeout(
        command,
        &[
            ("SUSHLINE_READY1>", keys),
            (
                "SUSHLINE_READY2>",
                b"printf 'SUSHLINE_ACCEPTED:%s\\n' ok\r".as_slice(),
            ),
        ],
        "SUSHLINE_ACCEPTED:ok",
        INTERRUPT_HANG_BOUND,
    )
}

/// The hang bound the PTY drivers use.
///
/// The bound only limits a hang: a driver returns as soon as its own
/// evidence is complete.
pub(super) const PTY_HANG_BOUND: Duration = Duration::from_secs(15);

/// A PTY session that owns the child's lifetime.
///
/// The helpers share the openpty, spawn, reader thread, deadline and kill
/// body, so the lifecycle lives here and each helper decides when its own
/// evidence is complete.
struct PtySession {
    child: Box<dyn Child + Send + Sync>,
    /// The PTY master, kept open for the session's lifetime so that its
    /// file descriptor stays valid for a driver that has to change the
    /// terminal's settings.
    #[cfg_attr(not(unix), allow(dead_code))]
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    output: mpsc::Receiver<PtyEvent>,
    reader: Option<thread::JoinHandle<()>>,
    reader_end: Option<PtyReaderEnd>,
}

/// An event sent by the PTY reader thread.
enum PtyEvent {
    Chunk(Vec<u8>),
    ReaderEnded(PtyReaderEnd),
}

/// How the PTY reader thread stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PtyReaderEnd {
    Eof,
    Error(io::ErrorKind),
    ChannelDisconnected,
}

/// What a read from a [`PtySession`] returned.
enum PtyOutput {
    /// The child wrote these bytes.
    Chunk(Vec<u8>),
    /// The child wrote nothing within the timeout.
    Timeout,
    /// The PTY reader thread reached EOF, an I/O error, or disconnection.
    Closed,
}

impl PtySession {
    fn spawn(command: CommandBuilder, size: PtySize) -> Self {
        let pair = NativePtySystem::default().openpty(size).expect("open pty");
        let child = pair.slave.spawn_command(command).expect("spawn command");
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().expect("pty reader");
        let writer = pair.master.take_writer().expect("pty writer");
        let (tx, rx) = mpsc::channel();
        let reader_thread = thread::spawn(move || {
            let mut buf = [0_u8; 1024];
            let end = loop {
                match reader.read(&mut buf) {
                    Ok(0) => break PtyReaderEnd::Eof,
                    Ok(n) => {
                        if tx.send(PtyEvent::Chunk(buf[..n].to_vec())).is_err() {
                            break PtyReaderEnd::ChannelDisconnected;
                        }
                    }
                    // A stop/continue probe delivers SIGCHLD to the test
                    // process while the child is stopped; retry the read
                    // instead of ending the session on the interruption.
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => break PtyReaderEnd::Error(error.kind()),
                }
            };
            let _ = tx.send(PtyEvent::ReaderEnded(end));
        });
        Self {
            child,
            master: pair.master,
            writer,
            output: rx,
            reader: Some(reader_thread),
            reader_end: None,
        }
    }

    /// Writes the bytes to the child's terminal.
    fn write(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).expect("write keys");
        self.writer.flush().expect("flush keys");
    }

    /// Writes bytes while retaining how much was accepted before an error.
    fn write_with_progress(&mut self, bytes: &[u8]) -> (usize, Option<io::ErrorKind>) {
        let mut written = 0;
        while written < bytes.len() {
            match self.writer.write(&bytes[written..]) {
                Ok(0) => return (written, Some(io::ErrorKind::WriteZero)),
                Ok(count) => written += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return (written, Some(error.kind())),
            }
        }
        match self.writer.flush() {
            Ok(()) => (written, None),
            Err(error) => (written, Some(error.kind())),
        }
    }

    /// Reads what the child wrote, waiting at most `timeout`.
    fn read(&mut self, timeout: Duration) -> PtyOutput {
        match self.output.recv_timeout(timeout) {
            Ok(PtyEvent::Chunk(chunk)) => PtyOutput::Chunk(chunk),
            Ok(PtyEvent::ReaderEnded(end)) => {
                self.reader_end = Some(end);
                PtyOutput::Closed
            }
            Err(mpsc::RecvTimeoutError::Timeout) => PtyOutput::Timeout,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if self.reader_end.is_none() {
                    self.reader_end = Some(PtyReaderEnd::ChannelDisconnected);
                }
                PtyOutput::Closed
            }
        }
    }

    fn observe_queued_reader_end(&mut self) {
        loop {
            match self.output.try_recv() {
                Ok(PtyEvent::Chunk(_)) => {}
                Ok(PtyEvent::ReaderEnded(end)) => {
                    self.reader_end = Some(end);
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.reader_end.is_none() {
                        self.reader_end = Some(PtyReaderEnd::ChannelDisconnected);
                    }
                    return;
                }
            }
        }
    }

    fn reader_end(&self) -> Option<PtyReaderEnd> {
        self.reader_end
    }

    /// Whether the child has exited.
    fn exited(&mut self) -> bool {
        self.child.try_wait().ok().flatten().is_some()
    }

    /// The PTY master's file descriptor.
    ///
    /// The master stays open for the session's lifetime, so the descriptor
    /// is valid while the session runs. A driver that has to change the
    /// terminal's settings needs it.
    #[cfg(unix)]
    fn master_fd(&self) -> std::os::unix::io::RawFd {
        self.master.as_raw_fd().expect("PTY master file descriptor")
    }

    /// The child's exit status, if it has exited.
    ///
    /// The check does not block: a driver that waits for the child polls
    /// it, and a driver that only asks whether the child is still alive
    /// reads `None`.
    fn child_exit_status(&mut self) -> Option<ExitStatus> {
        self.child.try_wait().ok().flatten()
    }

    /// Ends the session: the child is killed and the reader thread joined.
    fn finish(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

/// The hang bound for the interrupt case.
///
/// The host reaches its second prompt in a fraction of a second, so a
/// shorter bound keeps a host that waits from taking the whole suite's
/// budget.
const INTERRUPT_HANG_BOUND: Duration = Duration::from_secs(5);

/// Clears any inherited startup inputrc from a launch.
///
/// Sushline discovers ambient `INPUTRC`/`HOME/.inputrc` before applying an
/// explicit overlay, and shell wrappers pass that environment through. An
/// empty startup file keeps host configuration from changing oracle results.
/// Fixtures that test discovery or layering set `INPUTRC` after this helper.
pub(super) fn isolate_startup_inputrc(command: &mut CommandBuilder) {
    command.env("INPUTRC", if cfg!(windows) { "NUL" } else { "/dev/null" });
}

/// Builds the Sushline harness with no inherited startup inputrc.
pub(super) fn sushline_harness_command() -> CommandBuilder {
    let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_sushline-harness"));
    isolate_startup_inputrc(&mut command);
    command
}

pub(super) fn run_bash_readline_eof_with_inputrc(keys: &[u8], inputrc: &str) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; if IFS= read -r -e -p "{READY_PROMPT}" line; then printf 'SUSHLINE_ACCEPTED:%s\n' "$line"; else printf 'SUSHLINE_EOF\n'; fi"#
        ),
    ]);
    run_pty_until(command, keys, "SUSHLINE_EOF")
}

pub(super) fn run_bash_readline_with_bindings_and_env(
    keys: &[u8],
    bindings: &str,
    env: &[(&str, &str)],
) -> String {
    run_bash_readline_with_size_and_env(
        keys,
        bindings,
        &[],
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        env,
    )
}

/// Runs an interactive command, types `before` at the prompt, waits for a
/// key-sequence timeout, then types `after` in the same read.
pub(super) fn run_pty_paused_until(
    mut command: CommandBuilder,
    before: &[u8],
    pause: Duration,
    after: &[u8],
    stop_marker: &str,
) -> String {
    require_oracle_host();
    command.env("TERM", "xterm-256color");
    command.cwd("/");
    let size = PtySize {
        rows: 24,
        cols: 80,
        pixel_width: 0,
        pixel_height: 0,
    };
    let mut session = PtySession::spawn(command, size);
    let deadline = Instant::now() + PTY_HANG_BOUND;
    let mut out = Vec::new();
    let mut sent = false;
    while Instant::now() < deadline {
        match session.read(Duration::from_millis(20)) {
            PtyOutput::Chunk(chunk) => {
                out.extend_from_slice(&chunk);
                if !sent && find_bytes(&out, READY_PROMPT.as_bytes()).is_some() {
                    session.write(before);
                    thread::sleep(pause);
                    session.write(after);
                    sent = true;
                }
                if stop_marker_line_complete(&out, stop_marker) {
                    break;
                }
            }
            PtyOutput::Timeout => {}
            PtyOutput::Closed => break,
        }
    }
    session.finish();
    lossy_output(&out)
}

pub(super) fn run_bash_readline_paused_with_bindings(
    bindings: &str,
    before: &[u8],
    pause: Duration,
    after: &[u8],
) -> String {
    let bind_command = shell_single_quote(bindings);
    let mut command = CommandBuilder::new("bash");
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; if [ -n {bind_command} ]; then bind {bind_command}; fi; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    run_pty_paused_until(command, before, pause, after, "SUSHLINE_ACCEPTED:")
}

pub(super) fn run_sushline_harness_paused_with_inputrc(
    inputrc: &str,
    before: &[u8],
    pause: Duration,
    after: &[u8],
) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", "");
    run_pty_paused_until(command, before, pause, after, "SUSHLINE_ACCEPTED:")
}

/// Runs the shell's own history expansion and returns the separated streams.
fn bash_history_expand_output(expansion: &str, history: &[&str]) -> std::process::Output {
    let history_commands = history
        .iter()
        .map(|entry| format!("history -s {}", shell_single_quote(entry)))
        .collect::<Vec<_>>()
        .join("; ");
    require_oracle_host();
    Command::new("bash")
        .args([
            "--noprofile",
            "--norc",
            "-i",
            "-c",
            &format!(
                "set +H; {history_commands}; history -p {}",
                shell_single_quote(expansion)
            ),
        ])
        .output()
        .expect("bash must be available for history oracle tests")
}

pub(super) fn run_bash_history_expand_bytes(expansion: &str, history: &[&str]) -> Vec<u8> {
    let output = bash_history_expand_output(expansion, history);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
        .stdout
        .strip_suffix(b"\n")
        .unwrap_or(&output.stdout)
        .to_vec()
}

pub(super) fn run_bash_history_expand(expansion: &str, history: &[&str]) -> String {
    String::from_utf8_lossy(&run_bash_history_expand_bytes(expansion, history)).into_owned()
}

/// The shell's own streams for a failing history expansion, separated.
pub(super) fn run_bash_history_expand_failure(
    expansion: &str,
    history: &[&str],
) -> (String, String) {
    let output = bash_history_expand_output(expansion, history);
    assert!(
        !output.status.success(),
        "{expansion}: expected history expansion failure, got {}",
        output.status
    );
    (
        String::from_utf8_lossy(&output.stdout).to_string(),
        String::from_utf8_lossy(&output.stderr).to_string(),
    )
}

pub(super) fn run_bash_readline_with_term(
    keys: &[u8],
    inputrc: &str,
    term: Option<&str>,
) -> String {
    run_bash_readline_with_term_and_size(
        keys,
        inputrc,
        term,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    )
}

pub(super) fn run_bash_readline_with_term_and_size(
    keys: &[u8],
    inputrc: &str,
    term: Option<&str>,
    size: PtySize,
) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    if let Some(term) = term {
        command.env("TERM", term);
    } else {
        command.env_remove("TERM");
    }
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    run_pty_with_size_until_preserving_term(command, keys, size, "SUSHLINE_ACCEPTED:")
}

pub(super) fn run_sushline_harness_with_term(
    keys: &[u8],
    inputrc: &str,
    term: Option<&str>,
) -> String {
    run_sushline_harness_with_term_and_size(
        keys,
        inputrc,
        term,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    )
}

pub(super) fn run_sushline_harness_with_term_and_size(
    keys: &[u8],
    inputrc: &str,
    term: Option<&str>,
    size: PtySize,
) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", "");
    if let Some(term) = term {
        command.env("TERM", term);
    } else {
        command.env_remove("TERM");
    }
    run_pty_with_size_until_preserving_term(command, keys, size, "SUSHLINE_ACCEPTED:")
}

pub(super) fn run_bash_readline_with_inputrc_file(keys: &[u8], inputrc: &str) -> String {
    run_bash_readline_with_inputrc_file_and_env(keys, inputrc, &[])
}

pub(super) fn run_bash_readline_with_inputrc_file_and_env(
    keys: &[u8],
    inputrc: &str,
    env: &[(&str, &str)],
) -> String {
    run_bash_readline_with_inputrc_file_and_env_removing(keys, inputrc, env, &[])
}

pub(super) fn run_bash_readline_with_inputrc_file_and_env_and_size(
    keys: &[u8],
    inputrc: &str,
    env: &[(&str, &str)],
    size: PtySize,
) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    for (name, value) in env {
        command.env(name, value);
    }
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    run_pty_with_size(command, keys, size)
}

/// Run a prompt-only fixture until the requested rendered row appears, with
/// no Enter that would replace the redraw evidence.
pub(super) fn run_bash_readline_inputrc_until_screen_row(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
    size: PtySize,
    row: &str,
    env: &[(&str, &str)],
) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let history_commands = if history.is_empty() {
        ":".to_string()
    } else {
        history
            .iter()
            .map(|entry| format!("history -s {}", shell_single_quote(entry)))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; {history_commands}; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    lossy_output(&run_pty_until_screen_row_raw(command, keys, size, row, env))
}

pub(super) fn run_sushline_harness_until_screen_row(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
    size: PtySize,
    row: &str,
    env: &[(&str, &str)],
) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", history.join("\n"));
    lossy_output(&run_pty_until_screen_row_raw(command, keys, size, row, env))
}

fn run_pty_until_screen_row_raw(
    mut command: CommandBuilder,
    keys: &[u8],
    size: PtySize,
    row: &str,
    env: &[(&str, &str)],
) -> Vec<u8> {
    require_oracle_host();
    for (name, value) in env {
        command.env(name, value);
    }
    command.env("TERM", "xterm-256color");
    command.cwd("/");
    let mut session = PtySession::spawn(command, size);
    let deadline = Instant::now() + PTY_HANG_BOUND;
    let mut out = Vec::new();
    let mut sent_keys = false;
    let mut row_seen = false;
    while Instant::now() < deadline {
        match session.read(Duration::from_millis(20)) {
            PtyOutput::Chunk(chunk) => {
                out.extend_from_slice(&chunk);
                if !sent_keys && find_bytes(&out, READY_PROMPT.as_bytes()).is_some() {
                    session.write(keys);
                    sent_keys = true;
                }
                if screen_shows_row_at_size(&out, row, size) {
                    row_seen = true;
                }
            }
            // A bell can follow the redraw that establishes the row; stop only
            // once the output has been quiet, without waiting for accept-line.
            PtyOutput::Timeout if row_seen => break,
            PtyOutput::Timeout => {}
            PtyOutput::Closed => break,
        }
    }
    session.finish();
    out
}

pub(super) fn bash_readline_with_inputrc_and_env_command(
    inputrc: &str,
    env: &[(&str, &str)],
) -> (CommandBuilder, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    for (name, value) in env {
        command.env(name, value);
    }
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    (command, dir)
}

pub(super) fn bash_readline_with_inputrc_and_history_env_command(
    inputrc: &str,
    home: &Path,
    history_file: &Path,
) -> (CommandBuilder, tempfile::TempDir) {
    let home = home.to_string_lossy().into_owned();
    let history_file = history_file.to_string_lossy().into_owned();
    let env = [("HOME", home.as_str()), ("HISTFILE", history_file.as_str())];
    bash_readline_with_inputrc_and_env_command(inputrc, &env)
}

pub(super) fn run_bash_readline_with_inputrc_file_and_env_in_dir(
    keys: &[u8],
    inputrc: &str,
    env: &[(&str, &str)],
    cwd: &std::path::Path,
) -> String {
    let (command, _guard) = bash_readline_with_inputrc_and_env_command(inputrc, env);
    run_pty_in_dir(command, keys, cwd)
}

/// Runs the same Bash fixture as the ordinary helper while retaining PTY failure evidence.
pub(super) fn run_bash_readline_with_inputrc_file_and_env_in_dir_diagnostic(
    keys: &[u8],
    inputrc: &str,
    env: &[(&str, &str)],
    cwd: &std::path::Path,
) -> PtyRunDiagnostics {
    let (command, _guard) = bash_readline_with_inputrc_and_env_command(inputrc, env);
    run_pty_in_dir_with_size_diagnostics(
        command,
        keys,
        cwd,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        "SUSHLINE_ACCEPTED:",
    )
}

pub(super) fn run_bash_programmable_completion_in_dir(
    keys: &[u8],
    inputrc: &str,
    options: &str,
    reply: Option<&str>,
    cwd: &std::path::Path,
) -> Vec<u8> {
    // Programmable completion must run at Bash's command prompt, not in `read -e`.
    let dir = tempfile::tempdir().expect("tempdir");
    let inputrc_path = dir.path().join("inputrc");
    fs::write(&inputrc_path, inputrc).expect("write inputrc");
    let rcfile_path = dir.path().join("bashrc");
    // Unit separator in BASH_COMPLETION_REPLY splits fixture candidates for multi-match probes.
    let rcfile = format!(
        r#"PS1='{READY_PROMPT}'
stty status undef dsusp undef lnext undef 2>/dev/null || true
_none() {{ BASH_COMPLETION_INVOKED=1; COMPREPLY=(); if [[ -n $BASH_COMPLETION_REPLY ]]; then IFS=$'\x1f' read -r -a COMPREPLY <<< "$BASH_COMPLETION_REPLY"; fi; }}
complete -F _none {options} echo
bind -x '"\C-g": printf "BASH_COMPLETION_INVOKED:%s\n" "${{BASH_COMPLETION_INVOKED-}}"; printf "BASH_READLINE_HEX:"; printf "%s" "$READLINE_LINE" | od -An -tx1 | tr -d " \n"; printf "\n"'"#
    );
    fs::write(&rcfile_path, rcfile).expect("write Bash rcfile");
    let inputrc_path = inputrc_path.to_string_lossy().into_owned();
    let rcfile_path = rcfile_path.to_string_lossy().into_owned();
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", inputrc_path);
    command.env("PS1", READY_PROMPT);
    command.env("BASH_COMPLETION_REPLY", reply.unwrap_or(""));
    command.args(["--noprofile", "--rcfile", &rcfile_path, "-i"]);
    run_pty_in_dir_with_size_raw_until(
        command,
        keys,
        cwd,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        "BASH_READLINE_HEX:",
    )
}

pub(super) fn run_bash_readline_with_inputrc_file_and_env_removing(
    keys: &[u8],
    inputrc: &str,
    env: &[(&str, &str)],
    removed_env: &[&str],
) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    for name in removed_env {
        command.env_remove(name);
    }
    for (name, value) in env {
        command.env(name, value);
    }
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    run_pty(command, keys)
}

pub(super) fn run_bash_readline_with_inputrc_file_and_history(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
) -> String {
    run_bash_readline_with_inputrc_file_and_history_and_env(keys, inputrc, history, &[])
}

pub(super) fn run_bash_readline_with_inputrc_file_and_history_and_env(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
    env: &[(&str, &str)],
) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let mut history_commands = history
        .iter()
        .map(|entry| format!("history -s {}", shell_single_quote(entry)))
        .collect::<Vec<_>>()
        .join("; ");
    if history_commands.is_empty() {
        history_commands = ":".to_string();
    }
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    for (name, value) in env {
        command.env(name, value);
    }
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; {history_commands}; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    run_pty(command, keys)
}

/// Runs `magic-space` in a real interactive Bash session.
///
/// The shared `read -e -c` harness does not engage Bash's history expansion,
/// so it cannot observe this command. The wrapper prints the accepted line
/// with a marker assembled from two literals; the echoed command therefore
/// never contains the marker that `accepted_line` parses.
pub(super) fn run_bash_interactive_magic_space(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
) -> String {
    require_oracle_host();
    let dir = tempfile::tempdir().expect("magic-space tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write magic-space inputrc");
    let history_commands = history
        .iter()
        .map(|entry| format!("history -s {}", shell_single_quote(entry)))
        .collect::<Vec<_>>()
        .join("; ");
    let seed = format!("{history_commands}\r");
    let command_text = String::from_utf8_lossy(keys);
    let wrapped = format!("{command_text}\x01printf 'SUSHLINE_AC%s:%s\\n' CEPTED '\x05'\r");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    command.env("PS1", READY_PROMPT);
    command.env("TERM", "xterm-256color");
    command.args(["--noprofile", "--norc", "-i"]);
    run_pty_steps_until(
        command,
        &[
            (READY_PROMPT, seed.as_bytes()),
            (READY_PROMPT, wrapped.as_bytes()),
        ],
        "SUSHLINE_ACCEPTED:",
    )
}

pub(super) fn run_bash_readline_with_reloaded_inputrc(
    keys: &[u8],
    initial_inputrc: &str,
    reloaded_inputrc: &str,
) -> String {
    run_bash_readline_with_reloaded_inputrc_and_history(
        keys,
        initial_inputrc,
        reloaded_inputrc,
        &[],
    )
}

pub(super) fn run_bash_readline_with_reloaded_inputrc_and_history(
    keys: &[u8],
    initial_inputrc: &str,
    reloaded_inputrc: &str,
    history: &[&str],
) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, initial_inputrc).expect("write initial inputrc");
    let mut history_commands = history
        .iter()
        .map(|entry| format!("history -s {}", shell_single_quote(entry)))
        .collect::<Vec<_>>()
        .join("; ");
    if history_commands.is_empty() {
        history_commands = ":".to_string();
    }
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; {history_commands}; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    run_pty_after_prompt(command, keys, || {
        fs::write(&path, reloaded_inputrc).expect("write reloaded inputrc");
    })
}

pub(super) fn run_bash_readline_with_inputrc_path(keys: &[u8], path: &std::path::Path) -> String {
    run_bash_readline_with_inputrc_path_and_env(keys, path, &[])
}

pub(super) fn run_bash_readline_with_inputrc_path_and_env(
    keys: &[u8],
    path: &std::path::Path,
    env: &[(&str, &str)],
) -> String {
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    for (name, value) in env {
        command.env(name, value);
    }
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    run_pty(command, keys)
}

pub(super) fn run_bash_readline_two_reads_with_inputrc_file_and_history(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let mut history_commands = history
        .iter()
        .map(|entry| format!("history -s {}", shell_single_quote(entry)))
        .collect::<Vec<_>>()
        .join("; ");
    if history_commands.is_empty() {
        history_commands = ":".to_string();
    }
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; {history_commands}; IFS= read -r -e -p "{READY_PROMPT}" line1; printf 'SUSHLINE_ACCEPTED_1:%s\n' "$line1"; IFS= read -r -e -p "{READY_PROMPT}" line2; printf 'SUSHLINE_ACCEPTED_2:%s\n' "$line2""#
        ),
    ]);
    run_pty_until(command, keys, "SUSHLINE_ACCEPTED_2:")
}

pub(super) fn run_bash_readline_three_reads_with_inputrc_file(
    keys: &[u8],
    inputrc: &str,
) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line1; printf 'SUSHLINE_ACCEPTED_1:%s\n' "$line1"; IFS= read -r -e -p "{READY_PROMPT}" line2; printf 'SUSHLINE_ACCEPTED_2:%s\n' "$line2"; IFS= read -r -e -p "{READY_PROMPT}" line3; printf 'SUSHLINE_ACCEPTED_3:%s\n' "$line3""#
        ),
    ]);
    run_pty_until(command, keys, "SUSHLINE_ACCEPTED_3:")
}

pub(super) fn run_bash_readline_with_bindings_and_history(
    keys: &[u8],
    bindings: &str,
    history: &[&str],
) -> String {
    run_bash_readline_with_size(
        keys,
        bindings,
        history,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    )
}

pub(super) fn run_bash_readline_with_size(
    keys: &[u8],
    bindings: &str,
    history: &[&str],
    size: PtySize,
) -> String {
    run_bash_readline_with_size_and_env(keys, bindings, history, size, &[])
}

pub(super) fn run_bash_readline_with_size_and_env(
    keys: &[u8],
    bindings: &str,
    history: &[&str],
    size: PtySize,
    env: &[(&str, &str)],
) -> String {
    let bind_command = shell_single_quote(bindings);
    let mut history_commands = history
        .iter()
        .map(|entry| format!("history -s {}", shell_single_quote(entry)))
        .collect::<Vec<_>>()
        .join("; ");
    if history_commands.is_empty() {
        history_commands = ":".to_string();
    }
    let mut command = CommandBuilder::new("bash");
    for (name, value) in env {
        command.env(name, value);
    }
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; {history_commands}; if [ -n {bind_command} ]; then bind {bind_command}; fi; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    run_pty_with_size(command, keys, size)
}

pub(super) fn run_sushline_harness(keys: &[u8]) -> String {
    run_sushline_harness_with_inputrc(keys, "")
}

pub(super) fn run_sushline_harness_with_inputrc(keys: &[u8], inputrc: &str) -> String {
    run_sushline_harness_with_inputrc_and_history(keys, inputrc, &[])
}

pub(super) fn run_sushline_harness_until(keys: &[u8], inputrc: &str, stop_marker: &str) -> String {
    let mut command = sushline_harness_command();
    // These interrupt fixtures exercise the explicit return-to-caller policy,
    // not the terminal's default re-delivery to SIG_DFL.
    command.env("SUSHLINE_SIGINT_POLICY", "interrupted");
    command.env("SUSHLINE_RERAISE_SIGINT_DEFAULT", "false");
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", "");
    run_pty_until(command, keys, stop_marker)
}

/// Runs the host's interrupt case with the given keys in the first step.
///
/// The keys may carry input that arrives with the interrupt, so the case can
/// observe whether the host accepts it in the next read.
pub(super) fn run_bash_interactive_after_ctrl_c_with_keys(keys: &[u8]) -> String {
    let mut output = String::new();
    for attempt in 1..=BASH_INTERRUPT_ATTEMPTS {
        output = run_bash_interactive_after_ctrl_c_once_with_keys(keys);
        if bash_interrupt_run_is_complete(&output) {
            if attempt > 1 {
                eprintln!("the GNU host run needed {attempt} attempts");
            }
            return output;
        }
        eprintln!("the GNU host run attempt {attempt} did not reach the next prompt");
    }
    output
}

/// Runs the GNU host's interrupt case with the specified inputrc file. The returned
/// output is measurement-only; callers decide which p6 observations to assert.
pub(super) fn run_bash_interactive_after_ctrl_c_with_inputrc(inputrc: &str, keys: &[u8]) -> String {
    let mut output = String::new();
    for attempt in 1..=BASH_INTERRUPT_ATTEMPTS {
        output = run_bash_interactive_after_ctrl_c_once_with_inputrc(inputrc, keys);
        if output.contains("SUSHLINE_ACCEPTED:ok") {
            if attempt > 1 {
                eprintln!("the GNU host run needed {attempt} attempts");
            }
            return output;
        }
        eprintln!("the GNU host run attempt {attempt} did not reach the next prompt");
    }
    output
}

fn run_bash_interactive_after_ctrl_c_once_with_inputrc(inputrc: &str, keys: &[u8]) -> String {
    let dir = tempfile::tempdir().expect("interrupt inputrc root");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write interrupt inputrc");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    command.env("PS1", "SUSHLINE_READY1>");
    command.env("__sushline_prompt_count", "0");
    command.env(
        "PROMPT_COMMAND",
        "__sushline_prompt_count=$((__sushline_prompt_count + 1)); PS1=\"SUSHLINE_READY${__sushline_prompt_count}>\"",
    );
    command.args(["--noprofile", "--norc", "-i"]);
    run_pty_steps_until_with_timeout(
        command,
        &[
            ("SUSHLINE_READY1>", keys),
            (
                "SUSHLINE_READY2>",
                b"printf 'SUSHLINE_ACCEPTED:%s\\n' ok\r".as_slice(),
            ),
        ],
        "SUSHLINE_ACCEPTED:ok",
        INTERRUPT_HANG_BOUND,
    )
}

pub(super) fn run_sushline_harness_after_ctrl_c() -> String {
    run_sushline_harness_after_ctrl_c_with_keys(b"abc\x03")
}

/// Runs the harness's interrupt case with the given keys in the first step.
///
/// The keys may carry input that arrives with the interrupt, so the case can
/// observe whether the editor accepts it in the next read.
pub(super) fn run_sushline_harness_after_ctrl_c_with_keys(keys: &[u8]) -> String {
    run_sushline_harness_after_ctrl_c_with_inputrc("", keys)
}

pub(super) fn run_sushline_harness_after_ctrl_c_with_inputrc(inputrc: &str, keys: &[u8]) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", "SUSHLINE_READY");
    command.env("SUSHLINE_NUMBERED_PROMPTS", "1");
    command.env("SUSHLINE_HISTORY", "");
    command.env("SUSHLINE_READS", "2");
    command.env("SUSHLINE_CONTINUE_ON_INTERRUPT", "1");
    command.env("SUSHLINE_SIGINT_POLICY", "interrupted");
    command.env("SUSHLINE_RERAISE_SIGINT_DEFAULT", "false");
    run_pty_steps_until(
        command,
        &[
            ("SUSHLINE_READY1:", keys),
            ("SUSHLINE_READY2:", b"ok\r".as_slice()),
        ],
        "SUSHLINE_ACCEPTED_2:",
    )
}

pub(super) fn run_sushline_harness_with_inputrc_and_env(
    keys: &[u8],
    inputrc: &str,
    env: &[(&str, &str)],
) -> String {
    run_sushline_harness_with_inputrc_and_env_removing(keys, inputrc, env, &[])
}

pub(super) fn run_sushline_harness_with_inputrc_and_env_raw(
    keys: &[u8],
    inputrc: &str,
    env: &[(&str, &str)],
) -> Vec<u8> {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", "");
    for (name, value) in env {
        command.env(name, value);
    }
    run_pty_in_dir_with_size_raw(
        command,
        keys,
        Path::new("/"),
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    )
}

fn sushline_harness_with_inputrc_and_env_command(
    inputrc: &str,
    env: &[(&str, &str)],
) -> CommandBuilder {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", "");
    for (name, value) in env {
        command.env(name, value);
    }
    command
}

pub(super) fn run_sushline_harness_with_inputrc_and_env_in_dir(
    keys: &[u8],
    inputrc: &str,
    env: &[(&str, &str)],
    cwd: &std::path::Path,
) -> String {
    run_pty_in_dir(
        sushline_harness_with_inputrc_and_env_command(inputrc, env),
        keys,
        cwd,
    )
}

/// Runs the same Sushline fixture as the ordinary helper while retaining PTY failure evidence.
pub(super) fn run_sushline_harness_with_inputrc_and_env_in_dir_diagnostic(
    keys: &[u8],
    inputrc: &str,
    env: &[(&str, &str)],
    cwd: &std::path::Path,
) -> PtyRunDiagnostics {
    run_pty_in_dir_with_size_diagnostics(
        sushline_harness_with_inputrc_and_env_command(inputrc, env),
        keys,
        cwd,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        "SUSHLINE_ACCEPTED:",
    )
}

pub(super) fn run_sushline_harness_with_inputrc_and_env_removing(
    keys: &[u8],
    inputrc: &str,
    env: &[(&str, &str)],
    removed_env: &[&str],
) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", "");
    for name in removed_env {
        command.env_remove(name);
    }
    for (name, value) in env {
        command.env(name, value);
    }
    run_pty(command, keys)
}

pub(super) fn run_sushline_harness_with_inputrc_path(
    keys: &[u8],
    path: &std::path::Path,
) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC_FILE", path.to_string_lossy().as_ref());
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    run_pty(command, keys)
}

pub(super) fn run_sushline_harness_with_reloaded_inputrc(
    keys: &[u8],
    initial_inputrc: &str,
    reloaded_inputrc: &str,
) -> String {
    run_sushline_harness_with_reloaded_inputrc_and_history(
        keys,
        initial_inputrc,
        reloaded_inputrc,
        &[],
    )
}

pub(super) fn run_sushline_harness_with_reloaded_inputrc_and_history(
    keys: &[u8],
    initial_inputrc: &str,
    reloaded_inputrc: &str,
    history: &[&str],
) -> String {
    run_sushline_harness_with_reloaded_inputrc_and_history_and_env(
        keys,
        initial_inputrc,
        reloaded_inputrc,
        history,
        &[],
    )
}

pub(super) fn run_sushline_harness_with_reloaded_inputrc_and_history_and_env(
    keys: &[u8],
    initial_inputrc: &str,
    reloaded_inputrc: &str,
    history: &[&str],
    env: &[(&str, &str)],
) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, initial_inputrc).expect("write initial inputrc");
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC_FILE", path.to_string_lossy().as_ref());
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", history.join("\n"));
    for (name, value) in env {
        command.env(name, value);
    }
    run_pty_after_prompt(command, keys, || {
        fs::write(&path, reloaded_inputrc).expect("write reloaded inputrc");
    })
}

pub(super) fn run_sushline_harness_with_bind_lines_and_history(
    keys: &[u8],
    bind_lines: &str,
    history: &[&str],
) -> String {
    run_sushline_harness_with_size_and_env(
        keys,
        "",
        history,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        &[("SUSHLINE_BIND_LINES", bind_lines)],
    )
}

pub(super) fn run_sushline_harness_with_inputrc_and_history(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
) -> String {
    run_sushline_harness_with_inputrc_and_history_and_env(keys, inputrc, history, &[])
}

pub(super) fn run_sushline_harness_with_inputrc_and_history_and_env(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
    env: &[(&str, &str)],
) -> String {
    run_sushline_harness_with_size_and_env(
        keys,
        inputrc,
        history,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        env,
    )
}

#[cfg(unix)]
pub(super) fn run_sushline_harness_with_raw_history_bytes_and_env(
    keys: &[u8],
    inputrc: &str,
    history: &[u8],
    env: &[(&str, &str)],
) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env(
        "SUSHLINE_HISTORY",
        std::ffi::OsString::from_vec(history.to_vec()),
    );
    command.env("SUSHLINE_ACCEPTED_HEX", "1");
    for (name, value) in env {
        command.env(name, value);
    }
    run_pty_until(command, keys, "SUSHLINE_ACCEPTED_HEX:")
}

pub(super) fn run_sushline_harness_with_size(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
    size: PtySize,
) -> String {
    run_sushline_harness_with_size_and_env(keys, inputrc, history, size, &[])
}

fn run_sushline_harness_with_size_and_env(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
    size: PtySize,
    env: &[(&str, &str)],
) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", history.join("\n"));
    for (name, value) in env {
        command.env(name, value);
    }
    run_pty_with_size(command, keys, size)
}

pub(super) fn run_sushline_harness_two_reads_with_inputrc_and_history(
    keys: &[u8],
    inputrc: &str,
    history: &[&str],
) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", history.join("\n"));
    command.env("SUSHLINE_READS", "2");
    run_pty_until(command, keys, "SUSHLINE_ACCEPTED_2:")
}

pub(super) fn run_sushline_harness_three_reads_with_inputrc(keys: &[u8], inputrc: &str) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", "");
    command.env("SUSHLINE_READS", "3");
    run_pty_until(command, keys, "SUSHLINE_ACCEPTED_3:")
}

/// Drive Bash at a real interactive prompt (no `-c`): seed history, read
/// one line with `read -e`, and report it without executing it.
///
/// `read -e` under `bash -i -c` never history-expands, and `history -p`
/// scans `;` into the event prefix while the prompt path terminates on it,
/// so prompt-path oracle cases need this shape. The prompt and marker are
/// assembled from variables so the echoed command line never contains them.
pub(super) fn run_bash_prompt_with_history(keys: &[u8], inputrc: &str, history: &[&str]) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    command.env("PS1", READY_PROMPT);
    command.args(["--noprofile", "--norc", "-i"]);
    let mut owned: Vec<(String, Vec<u8>)> = history
        .iter()
        .map(|entry| {
            (
                READY_PROMPT.to_string(),
                format!("history -s {}\r", shell_single_quote(entry)).into_bytes(),
            )
        })
        .collect();
    owned.push((
        READY_PROMPT.to_string(),
        b"p=RDP; IFS= read -r -e -p \"${p}>\" line; m=SUSHLINE_ACCEPT; printf \"${m}ED:%s\\n\" \"$line\"\r"
            .to_vec(),
    ));
    owned.push(("RDP>".to_string(), keys.to_vec()));
    let steps: Vec<(&str, &[u8])> = owned
        .iter()
        .map(|(marker, step_keys)| (marker.as_str(), step_keys.as_slice()))
        .collect();
    run_pty_steps_until(command, &steps, "SUSHLINE_ACCEPTED:")
}

#[cfg(target_os = "linux")]
pub(super) fn run_bash_readline_with_canonical_paste_eof(suffix: &[u8]) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let inputrc_path = dir.path().join("inputrc");
    fs::write(&inputrc_path, "set enable-bracketed-paste on\n").expect("write inputrc");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", inputrc_path.to_string_lossy().as_ref());
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    run_pty_with_canonical_paste_eof(command, suffix)
}

#[cfg(target_os = "linux")]
pub(super) fn run_sushline_harness_with_canonical_paste_eof(suffix: &[u8]) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", "set enable-bracketed-paste on\n");
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", "");
    run_pty_with_canonical_paste_eof(command, suffix)
}

#[cfg(target_os = "linux")]
fn run_pty_with_canonical_paste_eof(mut command: CommandBuilder, suffix: &[u8]) -> String {
    require_oracle_host();
    command.env("TERM", "xterm-256color");
    command.cwd("/");
    let mut session = PtySession::spawn(
        command,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    );
    let master_fd = session.master_fd();
    let deadline = Instant::now() + PTY_HANG_BOUND;
    let mut output = Vec::new();
    let mut sent_eof_input = false;
    let mut eof_checkpoint_seen = false;
    let mut child_alive_at_eof_checkpoint = false;
    let mut master_open_at_eof_checkpoint = false;
    let mut accepted_before_followup = false;
    let mut sent_followup = false;

    while Instant::now() < deadline {
        match session.read(Duration::from_millis(20)) {
            PtyOutput::Chunk(chunk) => {
                output.extend_from_slice(&chunk);
                if !sent_eof_input && find_bytes(&output, READY_PROMPT.as_bytes()).is_some() {
                    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
                    let get_rc = unsafe { libc::tcgetattr(master_fd, termios.as_mut_ptr()) };
                    assert_eq!(
                        get_rc,
                        0,
                        "read PTY termios: {}",
                        std::io::Error::last_os_error()
                    );
                    let mut termios = unsafe { termios.assume_init() };
                    termios.c_lflag |= libc::ICANON;
                    termios.c_lflag &= !libc::ECHO;
                    termios.c_cc[libc::VEOF] = 0x04;
                    let set_rc = unsafe { libc::tcsetattr(master_fd, libc::TCSANOW, &termios) };
                    assert_eq!(
                        set_rc,
                        0,
                        "set PTY termios: {}",
                        std::io::Error::last_os_error()
                    );
                    // In canonical mode, the first VEOF releases the queued paste bytes;
                    // the second creates a zero-byte read without closing the PTY master.
                    let mut paste = b"\x1b[200~partial".to_vec();
                    paste.extend_from_slice(suffix);
                    paste.extend_from_slice(b"\x04\x04");
                    session.write(&paste);
                    sent_eof_input = true;
                }
                if sent_eof_input && !sent_followup && find_bytes(&output, b"partial").is_some() {
                    eof_checkpoint_seen = true;
                    accepted_before_followup = find_bytes(&output, b"SUSHLINE_ACCEPTED:").is_some();
                    child_alive_at_eof_checkpoint = session.child_exit_status().is_none();
                    let mut probe = std::mem::MaybeUninit::<libc::termios>::uninit();
                    master_open_at_eof_checkpoint =
                        unsafe { libc::tcgetattr(master_fd, probe.as_mut_ptr()) == 0 };
                    session.write(b"\n");
                    sent_followup = true;
                }
                if stop_marker_line_complete(&output, "SUSHLINE_ACCEPTED:") {
                    break;
                }
            }
            PtyOutput::Timeout => {}
            PtyOutput::Closed => break,
        }
    }

    let saw_accepted_line = stop_marker_line_complete(&output, "SUSHLINE_ACCEPTED:");
    let output_text = lossy_output(&output);
    session.finish();

    assert!(sent_eof_input, "PTY prompt not observed: {output_text}");
    assert!(
        eof_checkpoint_seen,
        "partial paste was not redisplayed after EOF: {output_text}"
    );
    assert!(
        child_alive_at_eof_checkpoint,
        "child terminated at the EOF checkpoint: {output_text}"
    );
    assert!(
        master_open_at_eof_checkpoint,
        "PTY master closed at the EOF checkpoint: {output_text}"
    );
    assert!(
        !accepted_before_followup,
        "line accepted before the follow-up LF: {output_text}"
    );
    assert!(sent_followup, "follow-up LF was not sent: {output_text}");
    assert!(
        saw_accepted_line,
        "accepted line not observed: {output_text}"
    );
    output_text
}

pub(super) fn run_pty(command: CommandBuilder, keys: &[u8]) -> String {
    run_pty_with_size(
        command,
        keys,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    )
}

pub(super) fn run_pty_in_dir(
    command: CommandBuilder,
    keys: &[u8],
    cwd: &std::path::Path,
) -> String {
    lossy_output(&run_pty_in_dir_with_size_raw(
        command,
        keys,
        cwd,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    ))
}

pub(super) fn run_pty_in_dir_with_size_raw(
    command: CommandBuilder,
    keys: &[u8],
    cwd: &std::path::Path,
    size: PtySize,
) -> Vec<u8> {
    run_pty_in_dir_with_size_raw_until(command, keys, cwd, size, "SUSHLINE_ACCEPTED:")
}

pub(super) fn run_pty_in_dir_with_size_raw_until(
    mut command: CommandBuilder,
    keys: &[u8],
    cwd: &std::path::Path,
    size: PtySize,
    stop_marker: &str,
) -> Vec<u8> {
    command.env("TERM", "xterm-256color");
    command.cwd(cwd);
    run_pty_with_size_until_after_prompt_inner_raw(
        command,
        keys,
        size,
        READY_PROMPT.as_bytes(),
        stop_marker,
        None::<fn()>,
    )
}

fn run_pty_in_dir_with_size_diagnostics(
    mut command: CommandBuilder,
    keys: &[u8],
    cwd: &std::path::Path,
    size: PtySize,
    stop_marker: &str,
) -> PtyRunDiagnostics {
    command.env("TERM", "xterm-256color");
    command.cwd(cwd);
    run_pty_with_size_until_after_prompt_inner_diagnostic(
        command,
        keys,
        size,
        READY_PROMPT.as_bytes(),
        stop_marker,
        None::<fn()>,
    )
}

/// Run a command under a PTY until it exits, and report its exit status.
///
/// The command is expected to exit on its own, so the helper waits for no
/// prompt and for no stop marker.
pub(super) fn run_pty_until_exit(
    mut command: CommandBuilder,
    size: PtySize,
) -> (String, Option<ExitStatus>) {
    require_oracle_host();
    command.env("TERM", "xterm-256color");
    command.cwd("/");
    let mut session = PtySession::spawn(command, size);
    let deadline = Instant::now() + PTY_HANG_BOUND;
    let mut out = Vec::new();
    while Instant::now() < deadline {
        match session.read(Duration::from_millis(50)) {
            PtyOutput::Chunk(chunk) => out.extend_from_slice(&chunk),
            PtyOutput::Timeout => {
                if session.child_exit_status().is_some() {
                    break;
                }
            }
            PtyOutput::Closed => break,
        }
    }
    // The child has exited, but the reader may still hold chunks that the
    // loop did not receive, so the channel is drained until the reader ends.
    if session.child_exit_status().is_some() {
        let drain_deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < drain_deadline {
            match session.read(Duration::from_millis(50)) {
                PtyOutput::Chunk(chunk) => out.extend_from_slice(&chunk),
                PtyOutput::Timeout => continue,
                PtyOutput::Closed => break,
            }
        }
    }
    // The reader stops at the end of the output, which can precede the
    // child's exit, so the status is polled for a short while.
    let mut status = session.child_exit_status();
    let status_deadline = Instant::now() + Duration::from_secs(5);
    while status.is_none() && Instant::now() < status_deadline {
        thread::sleep(Duration::from_millis(20));
        status = session.child_exit_status();
    }
    session.finish();
    (String::from_utf8_lossy(&out).to_string(), status)
}

pub(super) fn run_pty_with_size(command: CommandBuilder, keys: &[u8], size: PtySize) -> String {
    run_pty_with_size_until(command, keys, size, "SUSHLINE_ACCEPTED:")
}

/// The time the sink has to stay unchanged before the evidence is complete.
///
/// The host writes the failure and redraws the line right after it, so the
/// sink is read once it has settled.
const SINK_QUIET_PERIOD: Duration = Duration::from_millis(500);

/// Runs an interactive Bash whose standard error goes to a file, typing the
/// given keys one at a time, and returns the file's contents.
///
/// The interactive shell is the only harness in which the host's
/// `history-expand-line` command is bound and runs; the `read -r -e`
/// harness leaves it inert. The prompt goes to standard error with the rest
/// of the shell's output, so the complete input byte stream is sent directly
/// and sink contents provide the completion evidence.
///
/// The wait ends when the sink carries `expect` and has stopped changing:
/// what the host writes after the expected text belongs to the evidence,
/// because the host redraws the line after a failed expansion and that
/// redraw shows that the line was left unchanged. The deadline only bounds
/// a hang.
pub(super) fn run_bash_interactive_with_sink(
    input: &[u8],
    inputrc: &Path,
    sink: &Path,
    expect: &str,
) -> String {
    require_oracle_host();
    let mut command = CommandBuilder::new("sh");
    isolate_startup_inputrc(&mut command);
    command.args([
        "-c",
        &format!(
            "exec 2>{}; exec bash --noprofile --norc -i",
            shell_single_quote(&sink.display().to_string())
        ),
    ]);
    command.env("INPUTRC", inputrc.to_string_lossy().as_ref());
    command.env("TERM", "xterm-256color");
    command.cwd("/");
    let mut session = PtySession::spawn(
        command,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    );
    session.write(input);
    let deadline = Instant::now() + PTY_HANG_BOUND;
    let mut last = String::new();
    let mut changed = Instant::now();
    let mut seen = false;
    while Instant::now() < deadline {
        let text = sink_text(sink);
        let carries = text.contains(expect);
        if !seen || text != last {
            last = text;
            changed = Instant::now();
            seen = true;
        } else if carries && changed.elapsed() >= SINK_QUIET_PERIOD {
            // The expected text is there and nothing follows it.
            break;
        }
        if session.exited() {
            break;
        }
        // The host writes to the redirected stream, so the terminal output
        // carries none of the interaction; it is read to keep the child
        // from blocking on a full terminal.
        match session.read(Duration::from_millis(50)) {
            PtyOutput::Chunk(_) => {}
            PtyOutput::Timeout => {}
            PtyOutput::Closed => break,
        }
    }
    session.finish();
    sink_text(sink)
}

/// The current contents of the sink file.
fn sink_text(sink: &Path) -> String {
    std::fs::read_to_string(sink).unwrap_or_default()
}

pub(super) fn run_pty_until(command: CommandBuilder, keys: &[u8], stop_marker: &str) -> String {
    run_pty_with_size_until(
        command,
        keys,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        stop_marker,
    )
}

pub(super) fn run_pty_steps_until(
    command: CommandBuilder,
    steps: &[(&str, &[u8])],
    stop_marker: &str,
) -> String {
    run_pty_steps_with_size_until(
        command,
        steps,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        stop_marker,
    )
}

/// True once the stop marker plus the end of its line have arrived.
///
/// PTY output can split the accepted line across reads; breaking on the bare
/// marker risks parsing a truncated `SUSHLINE_ACCEPTED:*` line. Every harness
/// marker is printed with a trailing newline, so wait for `\r`/`\n` after
/// the marker. The outer deadline still bounds the failure path.
fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Finds the shortest suffix that occurs only at the end of `bytes`.
fn unique_suffix(bytes: &[u8]) -> &[u8] {
    assert!(!bytes.is_empty());
    let prefix = &bytes[..bytes.len() - 1];
    for start in (0..bytes.len()).rev() {
        let suffix = &bytes[start..];
        if find_bytes(prefix, suffix).is_none() {
            return suffix;
        }
    }
    unreachable!("the complete input cannot occur before its final position")
}

/// Checks the byte sequence after ignoring carriage returns used for positioning.
fn contains_bytes_ignoring_carriage_returns(haystack: &[u8], needle: &[u8]) -> bool {
    let bytes: Vec<_> = haystack
        .iter()
        .copied()
        .filter(|byte| *byte != b'\r')
        .collect();
    find_bytes(&bytes, needle).is_some()
}

fn stop_marker_line_complete(output: &[u8], marker: &str) -> bool {
    let Some(start) = find_bytes(output, marker.as_bytes()) else {
        return false;
    };
    output[start + marker.len()..]
        .iter()
        .any(|byte| matches!(byte, b'\r' | b'\n'))
}

pub(super) fn run_pty_steps_with_size_until(
    command: CommandBuilder,
    steps: &[(&str, &[u8])],
    size: PtySize,
    stop_marker: &str,
) -> String {
    lossy_output(&run_pty_steps_with_size_until_raw(
        command,
        steps,
        size,
        stop_marker,
    ))
}

fn run_pty_steps_with_size_until_raw(
    command: CommandBuilder,
    steps: &[(&str, &[u8])],
    size: PtySize,
    stop_marker: &str,
) -> Vec<u8> {
    run_pty_steps_in_dir_with_size_raw_until_count(
        command,
        steps,
        std::path::Path::new("/"),
        size,
        stop_marker,
        1,
        PTY_HANG_BOUND,
    )
}

/// Runs a command under a PTY with a bounded wait, in steps.
pub(super) fn run_pty_steps_until_with_timeout(
    command: CommandBuilder,
    steps: &[(&str, &[u8])],
    stop_marker: &str,
    timeout: Duration,
) -> String {
    lossy_output(&run_pty_steps_in_dir_with_size_raw_until_count(
        command,
        steps,
        std::path::Path::new("/"),
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        stop_marker,
        1,
        timeout,
    ))
}

/// Cwd-aware multi-step PTY driver, shared by ordinary and batched oracle
/// cases. Steps are written in order as their markers appear. For batched
/// reads, use a distinct prompt per read: redisplay can repeat the current
/// prompt, so another occurrence of a shared prompt is not a new-read barrier.
/// Success returns once `stop_marker` has appeared `stop_count` times with the
/// final occurrence line-complete. The hang bound is the one the other
/// drivers use.
pub(super) fn run_pty_steps_in_dir_with_size_raw_until_count(
    command: CommandBuilder,
    steps: &[(&str, &[u8])],
    cwd: &std::path::Path,
    size: PtySize,
    stop_marker: &str,
    stop_count: usize,
    timeout: Duration,
) -> Vec<u8> {
    run_pty_input_steps_in_dir_with_size_raw_until_count(
        command,
        &byte_steps(steps),
        PtyStepRun {
            cwd,
            size,
            stop_marker,
            stop_count,
            timeout,
            boundaries: None,
        },
    )
}

/// Which Bash line snapshot a batched oracle compares: a bound key before
/// Enter, or the line returned by `read -e` after Enter.
#[derive(Clone, Copy)]
pub(super) enum BatchedBashCapture {
    BeforeAccept,
    Accepted,
}

pub(super) struct BatchedReadCase<'a> {
    pub(super) context: &'a str,
    pub(super) bash_keys: &'a [u8],
    pub(super) sushline_keys: &'a [u8],
    pub(super) expected: &'a [u8],
    /// Exact per-read count when the existing oracle asserts bells.
    pub(super) expected_bells: Option<usize>,
}

/// Compare several independent reads in one Bash and one Sushline PTY per
/// shared inputrc, environment, cwd, and Bash setup, retaining optional bell
/// expectations for each read.
pub(super) fn assert_batched_read_cases(
    cwd: &Path,
    inputrc_path: &Path,
    inputrc: &str,
    env: &[(&str, &str)],
    bash_setup: &str,
    bash_capture: BatchedBashCapture,
    cases: &[BatchedReadCase<'_>],
) {
    assert!(!cases.is_empty(), "empty batched oracle cases");
    fs::write(inputrc_path, inputrc).expect("write batched oracle inputrc");

    let mut bash_script = String::from("set +H;");
    if !bash_setup.is_empty() {
        bash_script.push(' ');
        bash_script.push_str(bash_setup);
        bash_script.push(';');
    }
    bash_script.push_str(" stty status undef dsusp undef lnext undef 2>/dev/null || true;");
    if matches!(bash_capture, BatchedBashCapture::BeforeAccept) {
        bash_script.push_str(
            r#" bind -x '"\C-g": printf "BASH_READLINE_HEX:"; printf "%s" "$READLINE_LINE" | od -An -tx1 | tr -d " \n"; printf "\n"';"#,
        );
    }
    for index in 1..=cases.len() {
        bash_script.push_str(&format!(
            r#" IFS= read -r -e -p "{READY_PROMPT}{index}:" line{index};"#
        ));
        if matches!(bash_capture, BatchedBashCapture::Accepted) {
            bash_script.push_str(&format!(
                r#" printf 'BASH_ACCEPTED_HEX:'; printf '%s' "$line{index}" | od -An -v -tx1 | tr -d ' \n'; printf '\n';"#
            ));
        }
        bash_script.push_str(" printf 'BASH_DONE:\\n';");
    }
    bash_script.push_str(" :");
    let mut bash_command = CommandBuilder::new("bash");
    bash_command.env("INPUTRC", inputrc_path.to_string_lossy().as_ref());
    bash_command.env("LC_ALL", "C");
    for (name, value) in env {
        bash_command.env(name, value);
    }
    bash_command.args(["--noprofile", "--norc", "-i", "-c", &bash_script]);

    let mut sushline_command = sushline_harness_command();
    sushline_command.env("SUSHLINE_INPUTRC", inputrc);
    sushline_command.env("SUSHLINE_PROMPT", READY_PROMPT);
    sushline_command.env("SUSHLINE_HISTORY", "");
    sushline_command.env("SUSHLINE_ACCEPTED_HEX", "1");
    sushline_command.env("SUSHLINE_READS", cases.len().to_string());
    sushline_command.env("SUSHLINE_NUMBERED_PROMPTS", "1");
    sushline_command.env("LC_ALL", "C");
    for (name, value) in env {
        sushline_command.env(name, value);
    }

    let size = PtySize {
        rows: 24,
        cols: 80,
        pixel_width: 0,
        pixel_height: 0,
    };
    // Distinct prompts are readiness barriers: redisplay can repeat the
    // current prompt, so output-idle timing cannot safely advance a batch.
    let prompts = (1..=cases.len())
        .map(|index| format!("{READY_PROMPT}{index}:"))
        .collect::<Vec<_>>();
    let bash_steps = cases
        .iter()
        .zip(&prompts)
        .map(|(case, prompt)| (prompt.as_str(), case.bash_keys))
        .collect::<Vec<_>>();
    let bash = run_pty_steps_in_dir_with_size_raw_until_count(
        bash_command,
        &bash_steps,
        cwd,
        size,
        "BASH_DONE:",
        cases.len(),
        PTY_HANG_BOUND,
    );
    let sushline_steps = cases
        .iter()
        .zip(&prompts)
        .map(|(case, prompt)| (prompt.as_str(), case.sushline_keys))
        .collect::<Vec<_>>();
    let sushline = run_pty_steps_in_dir_with_size_raw_until_count(
        sushline_command,
        &sushline_steps,
        cwd,
        size,
        "SUSHLINE_ACCEPTED_HEX:",
        cases.len(),
        PTY_HANG_BOUND,
    );

    let bash_line_marker = match bash_capture {
        BatchedBashCapture::BeforeAccept => b"BASH_READLINE_HEX:".as_slice(),
        BatchedBashCapture::Accepted => b"BASH_ACCEPTED_HEX:".as_slice(),
    };
    let bash_rows = batched_hex_lines_with_bells(&bash, bash_line_marker);
    let check_bells = cases[0].expected_bells.is_some();
    assert!(
        cases
            .iter()
            .all(|case| case.expected_bells.is_some() == check_bells),
        "mixed bell expectations in a batched oracle"
    );
    let bash_bell_rows = check_bells.then(|| batched_hex_lines_with_bells(&bash, b"BASH_DONE:"));
    let sushline_rows = batched_hex_lines_with_bells(&sushline, b"SUSHLINE_ACCEPTED_HEX:");
    let first_context = cases[0].context;
    assert_eq!(
        bash_rows.len(),
        cases.len(),
        "Bash line count for batch starting with {first_context}"
    );
    if let Some(bash_bell_rows) = &bash_bell_rows {
        assert_eq!(
            bash_bell_rows.len(),
            cases.len(),
            "Bash bell-boundary count for batch starting with {first_context}"
        );
    }
    assert_eq!(
        sushline_rows.len(),
        cases.len(),
        "Sushline accepted-line count for batch starting with {first_context}"
    );
    if let Some(expected_total_bells) = cases
        .iter()
        .map(|case| case.expected_bells)
        .sum::<Option<usize>>()
    {
        assert_eq!(
            bash.iter().filter(|byte| **byte == b'\x07').count(),
            expected_total_bells,
            "unaccounted Bash bells in batch starting with {first_context}"
        );
        assert_eq!(
            sushline.iter().filter(|byte| **byte == b'\x07').count(),
            expected_total_bells,
            "unaccounted Sushline bells in batch starting with {first_context}"
        );
    }
    for (index, case) in cases.iter().enumerate() {
        let expected_hex = batched_hex(case.expected);
        let (bash_hex, _) = bash_rows[index];
        let (sushline_hex, sushline_bells) = sushline_rows[index];
        assert_eq!(
            bash_hex,
            expected_hex.as_bytes(),
            "Bash accepted line for {}: keys={:?}",
            case.context,
            case.bash_keys
        );
        assert_eq!(
            sushline_hex,
            expected_hex.as_bytes(),
            "Sushline accepted line for {}: keys={:?}",
            case.context,
            case.sushline_keys
        );
        if let Some(expected_bells) = case.expected_bells {
            let (bash_boundary, bash_bells) = &bash_bell_rows.as_ref().unwrap()[index];
            assert!(
                bash_boundary.is_empty(),
                "nonempty Bash bell boundary marker"
            );
            assert_eq!(
                *bash_bells, expected_bells,
                "Bash bells for {}: keys={:?}",
                case.context, case.bash_keys
            );
            assert_eq!(
                sushline_bells, expected_bells,
                "Sushline bells for {}: keys={:?}",
                case.context, case.sushline_keys
            );
            assert_eq!(
                *bash_bells, sushline_bells,
                "bell mismatch for {}",
                case.context
            );
        }
        assert_eq!(bash_hex, sushline_hex, "line mismatch for {}", case.context);
    }
}

/// Compare several independent reads like `assert_batched_read_cases` after
/// seeding history once at startup, matching the per-row helpers.
pub(super) fn assert_batched_read_cases_seeded(
    cwd: &Path,
    inputrc_path: &Path,
    inputrc: &str,
    env: &[(&str, &str)],
    bash_capture: BatchedBashCapture,
    history_seed: &[&str],
    cases: &[BatchedReadCase<'_>],
) {
    let mut history_commands = history_seed
        .iter()
        .map(|entry| format!("history -s {}", shell_single_quote(entry)))
        .collect::<Vec<_>>()
        .join("; ");
    if history_commands.is_empty() {
        history_commands = ":".to_string();
    }
    let history_env = history_seed.join("\n");
    let mut seeded_env = env.to_vec();
    seeded_env.push(("SUSHLINE_HISTORY", history_env.as_str()));
    assert_batched_read_cases(
        cwd,
        inputrc_path,
        inputrc,
        &seeded_env,
        &history_commands,
        bash_capture,
        cases,
    );
}

fn batched_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Return each marker's payload and the bell count since the preceding marker;
/// the first interval also accounts for any startup output.
fn batched_hex_lines_with_bells<'a>(output: &'a [u8], marker: &[u8]) -> Vec<(&'a [u8], usize)> {
    let mut rows = Vec::new();
    let mut search_from = 0;
    let mut preceding_line_end = 0;
    while search_from + marker.len() <= output.len() {
        let Some(offset) = output[search_from..]
            .windows(marker.len())
            .position(|window| window == marker)
        else {
            break;
        };
        let marker_start = search_from + offset;
        let value_start = marker_start + marker.len();
        let value_end = output[value_start..]
            .iter()
            .position(|byte| matches!(byte, b'\r' | b'\n'))
            .map_or(output.len(), |offset| value_start + offset);
        let mut line_end = value_end;
        while output
            .get(line_end)
            .is_some_and(|byte| matches!(*byte, b'\r' | b'\n'))
        {
            line_end += 1;
        }
        let bells = output[preceding_line_end..marker_start]
            .iter()
            .filter(|byte| **byte == b'\x07')
            .count();
        rows.push((&output[value_start..value_end], bells));
        preceding_line_end = line_end;
        search_from = line_end;
    }
    rows
}

struct PtyStepRun<'a> {
    cwd: &'a std::path::Path,
    size: PtySize,
    stop_marker: &'a str,
    stop_count: usize,
    timeout: Duration,
    boundaries: Option<&'a mut Vec<usize>>,
}

#[derive(Clone, Copy)]
enum PtyStepMarker<'a> {
    Bytes(&'a str),
    ScreenRow(&'a str),
    CursorRow(&'a str),
}

#[derive(Clone, Copy)]
struct PtyInputStep<'a> {
    marker: PtyStepMarker<'a>,
    keys: &'a [u8],
}

/// Sends the query after the ready prompt and Enter only after the measured
/// final pre-Enter byte marker. The returned offset is the transcript length
/// when Enter was written, so all bytes that preceded that input belong to
/// the pre-Enter frame without inferring a boundary from the rendering under
/// test.
pub(super) fn run_pty_query_then_enter_with_marker(
    command: CommandBuilder,
    query_keys: &[u8],
    final_marker: &str,
) -> (String, usize) {
    let (output, before_enter) = run_pty_steps_with_final_checkpoint(
        command,
        &[(READY_PROMPT, query_keys), (final_marker, b"\r")],
        Path::new("/"),
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    );
    (lossy_output(&output), before_enter)
}

/// Return the raw transcript and its length immediately before the last input
/// step, leaving the caller to choose the marker that acknowledges a repaint.
pub(super) fn run_pty_steps_with_final_checkpoint(
    command: CommandBuilder,
    steps: &[(&str, &[u8])],
    cwd: &Path,
    size: PtySize,
) -> (Vec<u8>, usize) {
    let mut boundaries = Vec::new();
    let output = run_pty_input_steps_in_dir_with_size_raw_until_count(
        command,
        &byte_steps(steps),
        PtyStepRun {
            cwd,
            size,
            stop_marker: "SUSHLINE_ACCEPTED:",
            stop_count: 1,
            timeout: PTY_HANG_BOUND,
            boundaries: Some(&mut boundaries),
        },
    );
    assert_eq!(
        boundaries.len(),
        steps.len(),
        "each input step has one boundary: {:?}",
        String::from_utf8_lossy(&output)
    );
    (output, *boundaries.last().expect("last input step"))
}

/// The quoted-TAB search fixture uses the host's `read -e` prompt and a
/// separate Enter step so its settled frame has a causal input boundary.
pub(super) fn run_bash_quoted_tab_search(inputrc: &str, env: &[(&str, &str)]) -> (String, usize) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    for (name, value) in env {
        command.env(name, value);
    }
    run_pty_query_then_enter_with_marker(command, b"\x12\x16\t", "\t\x1b[C\x1b[C\x1b[C")
}

pub(super) fn run_sushline_quoted_tab_search(
    inputrc: &str,
    env: &[(&str, &str)],
) -> (String, usize) {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", "");
    for (name, value) in env {
        command.env(name, value);
    }
    run_pty_query_then_enter_with_marker(command, b"\x12\x16\t", "\x1b[40G")
}

fn byte_steps<'a>(steps: &'a [(&'a str, &'a [u8])]) -> Vec<PtyInputStep<'a>> {
    steps
        .iter()
        .map(|(marker, keys)| PtyInputStep {
            marker: PtyStepMarker::Bytes(marker),
            keys,
        })
        .collect()
}

/// Sends an input step after any currently visible terminal row matches exactly.
/// Use the cursor-row gate when an earlier visible row must not satisfy it.
pub(super) fn run_pty_steps_until_screen_row(
    command: CommandBuilder,
    steps_before_row: &[(&str, &[u8])],
    row_marker: &str,
    after_row_keys: &[u8],
    steps_after_row: &[(&str, &[u8])],
    stop_marker: &str,
) -> String {
    run_pty_steps_until_screen_rows(
        command,
        steps_before_row,
        &[(row_marker, after_row_keys)],
        steps_after_row,
        stop_marker,
    )
}

/// Sends the next input only when the active cursor row has the expected text.
/// This prevents an earlier matching row elsewhere on the screen from
/// satisfying a later redraw gate.
pub(super) fn run_pty_steps_until_cursor_row(
    command: CommandBuilder,
    steps_before_row: &[(&str, &[u8])],
    row_marker: &str,
    after_row_keys: &[u8],
    steps_after_row: &[(&str, &[u8])],
    stop_marker: &str,
) -> String {
    run_pty_steps_until_markers(
        command,
        steps_before_row,
        std::iter::once(PtyInputStep {
            marker: PtyStepMarker::CursorRow(row_marker),
            keys: after_row_keys,
        }),
        steps_after_row,
        stop_marker,
    )
}

fn run_pty_steps_until_markers<'a>(
    command: CommandBuilder,
    steps_before_rows: &'a [(&'a str, &'a [u8])],
    marker_steps: impl IntoIterator<Item = PtyInputStep<'a>>,
    steps_after_rows: &'a [(&'a str, &'a [u8])],
    stop_marker: &str,
) -> String {
    let mut steps = byte_steps(steps_before_rows);
    steps.extend(marker_steps);
    steps.extend(byte_steps(steps_after_rows));
    lossy_output(&run_pty_input_steps_in_dir_with_size_raw_until_count(
        command,
        &steps,
        PtyStepRun {
            cwd: std::path::Path::new("/"),
            size: PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            stop_marker,
            stop_count: 1,
            timeout: PTY_HANG_BOUND,
            boundaries: None,
        },
    ))
}

/// Sends each input after its exact row is visible somewhere on the current
/// screen. A previously painted row can still match while visible; use the
/// cursor-row gate when the active row matters.
pub(super) fn run_pty_steps_until_screen_rows(
    command: CommandBuilder,
    steps_before_rows: &[(&str, &[u8])],
    screen_rows: &[(&str, &[u8])],
    steps_after_rows: &[(&str, &[u8])],
    stop_marker: &str,
) -> String {
    run_pty_steps_until_markers(
        command,
        steps_before_rows,
        screen_rows.iter().map(|(row, keys)| PtyInputStep {
            marker: PtyStepMarker::ScreenRow(row),
            keys,
        }),
        steps_after_rows,
        stop_marker,
    )
}

fn run_pty_input_steps_in_dir_with_size_raw_until_count(
    mut command: CommandBuilder,
    steps: &[PtyInputStep<'_>],
    mut run: PtyStepRun<'_>,
) -> Vec<u8> {
    assert!(run.stop_count > 0, "stop marker count must be positive");
    require_oracle_host();
    command.env("TERM", "xterm-256color");
    command.cwd(run.cwd);
    let mut session = PtySession::spawn(command, run.size);
    let deadline = Instant::now() + run.timeout;
    let mut out = Vec::new();
    let mut next_step = 0;
    let mut scan_start = 0;

    while Instant::now() < deadline {
        match session.read(Duration::from_millis(20)) {
            PtyOutput::Chunk(chunk) => {
                out.extend_from_slice(&chunk);
                if let Some(keys) = take_pty_step(&out, steps, &mut next_step, &mut scan_start) {
                    if let Some(boundaries) = run.boundaries.as_deref_mut() {
                        boundaries.push(out.len());
                    }
                    session.write(keys);
                }
                if next_step == steps.len()
                    && stop_marker_count_line_complete(&out, run.stop_marker, run.stop_count)
                {
                    break;
                }
            }
            PtyOutput::Timeout => {}
            PtyOutput::Closed => break,
        }
    }

    session.finish();
    out
}

// Keep byte and rendered-row gates on the same step-selection path.
fn take_pty_step<'a>(
    output: &[u8],
    steps: &[PtyInputStep<'a>],
    next_step: &mut usize,
    scan_start: &mut usize,
) -> Option<&'a [u8]> {
    let step = *steps.get(*next_step)?;
    let matched = match step.marker {
        PtyStepMarker::Bytes(marker) => {
            find_bytes(&output[*scan_start..], marker.as_bytes()).is_some()
        }
        PtyStepMarker::ScreenRow(row) => screen_shows_row(output, row),
        PtyStepMarker::CursorRow(row) => screen_cursor_row_is(output, row),
    };
    if !matched {
        return None;
    }
    *next_step += 1;
    *scan_start = output.len();
    Some(step.keys)
}

fn screen_shows_row(output: &[u8], row_marker: &str) -> bool {
    screen_shows_row_at_size(
        output,
        row_marker,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    )
}

fn screen_cursor_row_is(output: &[u8], row_marker: &str) -> bool {
    let mut screen = super::screen::Screen::new(24, 80);
    screen.feed(output);
    let (cursor_row, _) = screen.cursor();
    screen
        .rows_text()
        .get(cursor_row)
        .is_some_and(|row| row == row_marker)
}

fn screen_shows_row_at_size(output: &[u8], row_marker: &str, size: PtySize) -> bool {
    let mut screen = super::screen::Screen::new(size.rows as usize, size.cols as usize);
    screen.feed(output);
    screen.rows_text().iter().any(|row| row == row_marker)
}

fn stop_marker_count_line_complete(output: &[u8], marker: &str, count: usize) -> bool {
    let needle = marker.as_bytes();
    if needle.is_empty() {
        return false;
    }
    let mut found = 0;
    let mut pos = 0;
    let mut last_start: Option<usize> = None;
    while pos + needle.len() <= output.len() {
        if let Some(offset) = find_bytes(&output[pos..], needle) {
            let start = pos + offset;
            found += 1;
            if found == count {
                last_start = Some(start);
                break;
            }
            pos = start + needle.len();
        } else {
            break;
        }
    }
    let Some(start) = last_start else {
        return false;
    };
    output[start + needle.len()..]
        .iter()
        .any(|byte| matches!(byte, b'\r' | b'\n'))
}

/// Runs ordered PTY input steps, then resizes after a rendered marker. When
/// configured, a fresh post-resize marker gates the follow-up keys; the deadline
/// only bounds a hung child.
pub(super) struct PtyResizeAction<'a> {
    pub(super) marker: &'a str,
    pub(super) size: PtySize,
    pub(super) post_resize_marker: Option<&'a str>,
    pub(super) after_keys: &'a [u8],
}

pub(super) fn run_pty_steps_then_resize_until(
    command: CommandBuilder,
    steps: &[(&str, &[u8])],
    cwd: &Path,
    initial_size: PtySize,
    resize: PtyResizeAction<'_>,
    stop_marker: &str,
) -> String {
    run_pty_steps_then_resize_until_with_post_resize(
        command,
        steps,
        cwd,
        initial_size,
        resize,
        stop_marker,
    )
    .0
}

pub(super) fn run_pty_steps_then_resize_until_with_post_resize(
    mut command: CommandBuilder,
    steps: &[(&str, &[u8])],
    cwd: &Path,
    initial_size: PtySize,
    resize: PtyResizeAction<'_>,
    stop_marker: &str,
) -> (String, String) {
    assert!(
        !steps.is_empty(),
        "at least one pre-resize input step is required"
    );
    assert!(!resize.marker.is_empty(), "resize marker must not be empty");
    if let Some(marker) = resize.post_resize_marker {
        assert!(!marker.is_empty(), "post-resize marker must not be empty");
    }
    require_oracle_host();
    let steps = byte_steps(steps);
    command.env("TERM", "xterm-256color");
    command.cwd(cwd);
    let mut session = PtySession::spawn(command, initial_size);
    let deadline = Instant::now() + PTY_HANG_BOUND;
    let mut output = Vec::new();
    let mut next_step = 0;
    let mut scan_start = 0;
    let mut resized = false;
    let mut response_start = None;
    let mut response_sent = false;
    let mut stopped = false;

    while Instant::now() < deadline {
        match session.read(Duration::from_millis(20)) {
            PtyOutput::Chunk(chunk) => {
                output.extend_from_slice(&chunk);
                if let Some(keys) = take_pty_step(&output, &steps, &mut next_step, &mut scan_start)
                {
                    session.write(keys);
                }
                if !resized
                    && next_step == steps.len()
                    && find_bytes(&output[scan_start..], resize.marker.as_bytes()).is_some()
                {
                    response_start = Some(output.len());
                    session
                        .master
                        .resize(resize.size)
                        .expect("resize PTY at rendered marker");
                    resized = true;
                    if resize.post_resize_marker.is_none() {
                        session.write(resize.after_keys);
                        response_sent = true;
                    }
                }
                if resized
                    && !response_sent
                    && let (Some(start), Some(marker)) = (response_start, resize.post_resize_marker)
                    && find_bytes(&output[start..], marker.as_bytes()).is_some()
                {
                    session.write(resize.after_keys);
                    response_sent = true;
                }
                if response_sent && stop_marker_count_line_complete(&output, stop_marker, 1) {
                    stopped = true;
                    break;
                }
            }
            PtyOutput::Timeout => {}
            PtyOutput::Closed => break,
        }
    }

    session.finish();
    assert!(resized, "resize marker was not rendered: {output:?}");
    assert!(
        stopped,
        "stop marker did not complete after resize: {output:?}"
    );
    let post_resize = response_start.map(|start| lossy_output(&output[start..]));
    let output = lossy_output(&output);
    (
        output,
        post_resize.expect("resized implies a response start"),
    )
}

pub(super) fn run_pty_after_prompt(
    command: CommandBuilder,
    keys: &[u8],
    after_prompt: impl FnOnce(),
) -> String {
    run_pty_with_size_until_after_prompt(
        command,
        keys,
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        "SUSHLINE_ACCEPTED:",
        Some(after_prompt),
    )
}

pub(super) fn run_pty_with_size_until(
    command: CommandBuilder,
    keys: &[u8],
    size: PtySize,
    stop_marker: &str,
) -> String {
    run_pty_with_size_until_after_prompt(command, keys, size, stop_marker, None::<fn()>)
}

pub(super) fn run_pty_with_size_until_after_prompt(
    mut command: CommandBuilder,
    keys: &[u8],
    size: PtySize,
    stop_marker: &str,
    after_prompt: Option<impl FnOnce()>,
) -> String {
    // Existing oracle helpers always use xterm, even if their caller sets TERM.
    command.env("TERM", "xterm-256color");
    command.cwd("/");
    run_pty_with_size_until_after_prompt_inner(command, keys, size, stop_marker, after_prompt)
}

// Only the TERM matrix bypasses the usual xterm override, including preserving
// an explicitly empty or removed TERM in the command environment.
fn run_pty_with_size_until_preserving_term(
    mut command: CommandBuilder,
    keys: &[u8],
    size: PtySize,
    stop_marker: &str,
) -> String {
    command.cwd("/");
    run_pty_with_size_until_after_prompt_inner(command, keys, size, stop_marker, None::<fn()>)
}

/// Run a PTY command after a caller-selected readiness sequence. This covers
/// readers with an intentionally empty prompt, where [`READY_PROMPT`] is not
/// emitted by the editor.
pub(super) fn run_pty_with_size_until_output(
    mut command: CommandBuilder,
    keys: &[u8],
    size: PtySize,
    ready_marker: &[u8],
    stop_marker: &str,
) -> String {
    command.env("TERM", "xterm-256color");
    command.cwd("/");
    lossy_output(&run_pty_with_size_until_after_prompt_inner_raw(
        command,
        keys,
        size,
        ready_marker,
        stop_marker,
        None::<fn()>,
    ))
}

fn run_pty_with_size_until_after_prompt_inner<F: FnOnce()>(
    command: CommandBuilder,
    keys: &[u8],
    size: PtySize,
    stop_marker: &str,
    after_prompt: Option<F>,
) -> String {
    lossy_output(&run_pty_with_size_until_after_prompt_inner_raw(
        command,
        keys,
        size,
        READY_PROMPT.as_bytes(),
        stop_marker,
        after_prompt,
    ))
}

#[derive(Debug)]
pub(super) struct PtyRunDiagnostics {
    pub(super) transcript: Vec<u8>,
    pub(super) stop_reason: PtyStopReason,
    pub(super) ready_after: Option<Duration>,
    pub(super) keys_write_after: Option<Duration>,
    pub(super) keys_written_bytes: usize,
    pub(super) keys_write_error: Option<io::ErrorKind>,
    pub(super) reader_end_before_cleanup: Option<PtyReaderEnd>,
    pub(super) child_exit_status_before_cleanup: Option<ExitStatus>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PtyStopReason {
    StopMarker,
    ReaderEnded,
    Deadline,
    KeyWriteFailed(io::ErrorKind),
}

fn run_pty_with_size_until_after_prompt_inner_raw<F: FnOnce()>(
    command: CommandBuilder,
    keys: &[u8],
    size: PtySize,
    ready_marker: &[u8],
    stop_marker: &str,
    after_prompt: Option<F>,
) -> Vec<u8> {
    run_pty_with_size_until_after_prompt_inner_diagnostic(
        command,
        keys,
        size,
        ready_marker,
        stop_marker,
        after_prompt,
    )
    .transcript
}

fn run_pty_with_size_until_after_prompt_inner_diagnostic<F: FnOnce()>(
    command: CommandBuilder,
    keys: &[u8],
    size: PtySize,
    ready_marker: &[u8],
    stop_marker: &str,
    mut after_prompt: Option<F>,
) -> PtyRunDiagnostics {
    require_oracle_host();
    let mut session = PtySession::spawn(command, size);
    // Poll the reader thread so the deadline stays effective while the child
    // starts slowly on a loaded runner; a blocking read would ignore it.
    // The hang bound only limits the failure path: success returns on the
    // stop marker in well under a second.
    let started = Instant::now();
    let deadline = started + PTY_HANG_BOUND;
    let mut out = Vec::new();
    let mut ready_after = None;
    let mut keys_write_after = None;
    let mut keys_written_bytes = 0;
    let mut keys_write_error = None;
    let mut stop_reason = PtyStopReason::Deadline;

    while Instant::now() < deadline {
        match session.read(Duration::from_millis(20)) {
            PtyOutput::Chunk(chunk) => {
                out.extend_from_slice(&chunk);
                if ready_after.is_none() && find_bytes(&out, ready_marker).is_some() {
                    ready_after = Some(started.elapsed());
                    if let Some(after_prompt) = after_prompt.take() {
                        after_prompt();
                    }
                    let (written, error) = session.write_with_progress(keys);
                    keys_write_after = Some(started.elapsed());
                    keys_written_bytes = written;
                    keys_write_error = error;
                    if let Some(error) = error {
                        stop_reason = PtyStopReason::KeyWriteFailed(error);
                        break;
                    }
                }
                if stop_marker_line_complete(&out, stop_marker) {
                    stop_reason = PtyStopReason::StopMarker;
                    break;
                }
            }
            PtyOutput::Timeout => {}
            PtyOutput::Closed => {
                stop_reason = PtyStopReason::ReaderEnded;
                break;
            }
        }
    }

    // The stop marker may be followed by an already-queued reader-end event.
    // Retain that event without appending post-marker bytes to the transcript.
    session.observe_queued_reader_end();
    let reader_end_before_cleanup = session.reader_end();
    let mut child_exit_status_before_cleanup = session.child_exit_status();
    if matches!(stop_reason, PtyStopReason::ReaderEnded)
        && child_exit_status_before_cleanup.is_none()
    {
        let exit_status_deadline = Instant::now() + Duration::from_millis(100);
        while child_exit_status_before_cleanup.is_none() && Instant::now() < exit_status_deadline {
            thread::sleep(Duration::from_millis(5));
            child_exit_status_before_cleanup = session.child_exit_status();
        }
    }
    session.finish();
    PtyRunDiagnostics {
        transcript: out,
        stop_reason,
        ready_after,
        keys_write_after,
        keys_written_bytes,
        keys_write_error,
        reader_end_before_cleanup,
        child_exit_status_before_cleanup,
    }
}

fn lossy_output(output: &[u8]) -> String {
    String::from_utf8_lossy(output).into_owned()
}

pub(super) fn accepted_line(output: &str) -> Option<String> {
    let marker = "SUSHLINE_ACCEPTED:";
    accepted_line_after_marker(output, marker)
}

pub(super) fn accepted_numbered_line(output: &str, number: usize) -> Option<String> {
    accepted_line_after_marker(output, &format!("SUSHLINE_ACCEPTED_{number}:"))
}

/// Returns only the first physical line after `marker`.
///
/// A PTY turns embedded newlines in the accepted buffer into CR/LF output. Use
/// a raw marker split when a fixture needs to assert the whole multiline buffer.
pub(super) fn accepted_line_after_marker(output: &str, marker: &str) -> Option<String> {
    let start = output.find(marker)? + marker.len();
    let rest = &output[start..];
    let end = rest.find(['\r', '\n']).unwrap_or(rest.len());
    Some(rest[..end].to_string())
}

pub(super) fn bell_count(output: &str) -> usize {
    output.bytes().filter(|byte| *byte == b'\x07').count()
}

pub(super) fn assert_same_candidate_order(bash: &str, sushline: &str, candidates: &[&str]) {
    let bash_order = candidate_order(bash, candidates);
    let sushline_order = candidate_order(sushline, candidates);
    assert_eq!(
        sushline_order, bash_order,
        "bash={bash}\nsushline={sushline}"
    );
    assert_eq!(
        bash_order,
        candidates
            .iter()
            .map(|candidate| candidate.to_string())
            .collect::<Vec<_>>(),
        "bash={bash}"
    );
}

pub(super) fn candidate_order(output: &str, candidates: &[&str]) -> Vec<String> {
    let mut positions = candidates
        .iter()
        .map(|candidate| {
            (
                output.find(candidate).unwrap_or_else(|| {
                    panic!("candidate {candidate:?} missing from output {output:?}")
                }),
                (*candidate).to_string(),
            )
        })
        .collect::<Vec<_>>();
    positions.sort_by_key(|(position, _)| *position);
    positions
        .into_iter()
        .map(|(_, candidate)| candidate)
        .collect()
}

pub(super) fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Capture redisplay before dispatching the next complete key step.
///
/// Each step is followed by Ctrl-G with its default abort binding and audible
/// bell. Both editors finish ordinary key redisplay before dispatching abort;
/// the BEL is thus a causal barrier, not an output-idle guess. Capture only
/// bytes preceding that BEL, even when a read also contains abort's redisplay.
/// The built-in Sushline terminal reads one byte per event; batching that read
/// would require revalidating this ordering.
///
/// Callers must use complete, non-belling commands in the default Emacs map.
/// Do not use this inside paste, key prefixes, searches, quoted insert, numeric
/// arguments or macros, or for Enter/EOF: abort is not inert in those states.
/// Paste callers instead barrier after the terminator and wait for the accepted
/// line after Enter. The deadline is only a hang bound, never a success signal.
pub(super) fn run_pty_checkpoints(
    command: CommandBuilder,
    prompt: &str,
    steps: &[Vec<u8>],
    size: PtySize,
) -> Vec<String> {
    run_pty_checkpoints_raw(command, prompt, steps, size)
        .iter()
        .map(|frame| lossy_output(frame))
        .collect()
}

/// The checkpoint frames as raw bytes, so a caller can observe output that
/// is not valid UTF-8.
pub(super) fn run_pty_checkpoints_raw(
    mut command: CommandBuilder,
    prompt: &str,
    steps: &[Vec<u8>],
    size: PtySize,
) -> Vec<Vec<u8>> {
    require_oracle_host();
    command.env("TERM", "xterm-256color");
    command.cwd("/");
    let mut session = PtySession::spawn(command, size);
    let deadline = Instant::now() + PTY_HANG_BOUND;
    let mut output = Vec::new();
    let mut frames = Vec::new();
    let mut sent = 0;
    let mut scan_start = 0;
    let mut ready = false;
    while frames.len() < steps.len() && Instant::now() < deadline {
        match session.read(deadline.saturating_duration_since(Instant::now())) {
            PtyOutput::Chunk(chunk) => {
                output.extend_from_slice(&chunk);
                let send_next = if !ready {
                    ready = find_bytes(&output, prompt.as_bytes()).is_some();
                    ready
                } else if let Some(frame) = checkpoint_before_bell_raw(&mut output, scan_start) {
                    frames.push(frame);
                    true
                } else {
                    false
                };
                if send_next && sent < steps.len() {
                    scan_start = output.len();
                    // The step and its barrier travel together, so the
                    // barrier cannot arrive before the step's redisplay.
                    let mut keys = steps[sent].clone();
                    keys.extend_from_slice(b"\x07");
                    session.write(&keys);
                    sent += 1;
                }
            }
            PtyOutput::Timeout | PtyOutput::Closed => break,
        }
    }
    session.finish();
    assert_eq!(
        frames.len(),
        steps.len(),
        "PTY checkpoints did not receive all abort barriers"
    );
    frames
}

/// Resize an active PTY sequentially and capture causally delimited redraw frames.
///
/// `partial` must be nonempty UTF-8 without control or whitespace characters,
/// and must not contain `prompt`. The helper's initial-viewport guard counts
/// Unicode scalar values, not terminal cells, so callers must choose a prompt
/// and input that actually fit. Fixtures may include wide and combining
/// characters. The final three input bytes must be ASCII graphics absent from
/// the prompt; a unique input suffix synchronizes phases without relying on
/// expected rows or cursor, ignoring carriage returns that wrapping may repeat.
/// After each resize, the fresh prompt triggers a Ctrl-G/BEL checkpoint. For the
/// final frame, Ctrl-L starts a fresh redraw; the rendered three-byte suffix
/// triggers Ctrl-G, and the later BEL closes the checkpoint before Enter. The
/// accepted-line marker separately confirms acceptance. `resizes` must be
/// nonempty; all steps share the session hang bound.
#[cfg(target_os = "linux")]
pub(super) fn run_pty_resize_checkpoint(
    mut command: CommandBuilder,
    prompt: &str,
    partial: &[u8],
    initial: PtySize,
    resizes: &[PtySize],
    before_resize_keys: &[u8],
) -> (Vec<u8>, String) {
    let final_size = *resizes.last().expect("at least one PTY resize");
    let mut resizes = resizes.iter().copied();
    let resized = resizes.next().expect("at least one PTY resize");
    require_oracle_host();
    let partial_text = std::str::from_utf8(partial).expect("resize input must be UTF-8");
    assert!(
        partial_text
            .chars()
            .all(|character| !character.is_control() && !character.is_whitespace()),
        "resize input must contain non-control, non-whitespace characters"
    );
    assert!(!partial_text.is_empty() && !prompt.is_empty());
    assert!(find_bytes(partial, prompt.as_bytes()).is_none());
    assert!(
        prompt.chars().count() + partial_text.chars().count()
            <= usize::from(initial.cols) * usize::from(initial.rows),
        "prompt and partial input must fit in the initial PTY viewport"
    );
    let accepted_marker = b"SUSHLINE_ACCEPTED:";
    assert!(
        find_bytes(prompt.as_bytes(), accepted_marker).is_none()
            && find_bytes(partial, accepted_marker).is_none(),
        "resize prompt/input must not contain the accepted-line marker"
    );
    command.env("TERM", "xterm-256color");
    command.cwd("/");
    let mut session = PtySession::spawn(command, initial);
    let deadline = Instant::now() + PTY_HANG_BOUND;
    #[derive(Debug)]
    enum Stage {
        Prompt,
        InitialInput,
        PositionedInput,
        AutomaticResize,
        Redraw,
        FinalRedraw,
        FinalBarrier,
        Accepted,
    }
    let mut stage = Stage::Prompt;
    let mut output = Vec::new();
    let mut input_start = 0;
    let input_suffix = unique_suffix(partial);
    assert!(
        partial.len() >= 3
            && partial[partial.len() - 3..]
                .iter()
                .all(u8::is_ascii_graphic),
        "resize input must end in three ASCII graphic bytes for the rendered checkpoint"
    );
    let rendered_suffix = &partial[partial.len() - 3..];
    assert!(
        find_bytes(prompt.as_bytes(), rendered_suffix).is_none(),
        "resize prompt must not contain the rendered-input suffix"
    );
    let mut positioned_start = 0;
    let mut resize_start = 0;
    let mut redraw_start = 0;
    let mut final_barrier_start = 0;
    let mut checkpoint = None;
    while Instant::now() < deadline {
        match session.read(deadline.saturating_duration_since(Instant::now())) {
            PtyOutput::Chunk(chunk) => output.extend_from_slice(&chunk),
            PtyOutput::Timeout | PtyOutput::Closed => break,
        }
        match stage {
            Stage::Prompt if find_bytes(&output, prompt.as_bytes()).is_some() => {
                input_start = output.len();
                session.write(partial);
                stage = Stage::InitialInput;
            }
            Stage::InitialInput
                if contains_bytes_ignoring_carriage_returns(
                    &output[input_start..],
                    input_suffix,
                ) =>
            {
                if before_resize_keys.is_empty() {
                    resize_start = output.len();
                    session.master.resize(resized).expect("resize active PTY");
                    stage = Stage::AutomaticResize;
                } else {
                    positioned_start = output.len();
                    session.write(before_resize_keys);
                    stage = Stage::PositionedInput;
                }
            }
            Stage::PositionedInput
                if contains_bytes_ignoring_carriage_returns(
                    &output[positioned_start..],
                    input_suffix,
                ) =>
            {
                resize_start = output.len();
                session.master.resize(resized).expect("resize active PTY");
                stage = Stage::AutomaticResize;
            }
            Stage::AutomaticResize
                if find_bytes(&output[resize_start..], prompt.as_bytes()).is_some() =>
            {
                redraw_start = output.len();
                session.write(b"\x07");
                stage = Stage::Redraw;
            }
            Stage::Redraw => {
                if checkpoint_before_bell_raw(&mut output, redraw_start).is_some() {
                    if let Some(resized) = resizes.next() {
                        resize_start = output.len();
                        session.master.resize(resized).expect("resize active PTY");
                        stage = Stage::AutomaticResize;
                    } else {
                        redraw_start = output.len();
                        // Start a fresh redraw, then use a later BEL as a causal
                        // barrier after the complete Ctrl-L response.
                        session.write(b"\x0c");
                        stage = Stage::FinalRedraw;
                    }
                }
            }
            Stage::FinalRedraw
                if resize_screen_contains_input_suffix(
                    &output[redraw_start..],
                    final_size,
                    rendered_suffix,
                ) =>
            {
                final_barrier_start = output.len();
                session.write(b"\x07");
                stage = Stage::FinalBarrier;
            }
            Stage::FinalBarrier => {
                if let Some(frame) = checkpoint_before_bell_raw(&mut output, final_barrier_start) {
                    checkpoint = Some(frame[redraw_start..].to_vec());
                    session.write(b"\r");
                    stage = Stage::Accepted;
                }
            }
            Stage::Accepted if stop_marker_line_complete(&output, "SUSHLINE_ACCEPTED:") => break,
            _ => {}
        }
    }
    session.finish();
    assert!(
        stop_marker_line_complete(&output, "SUSHLINE_ACCEPTED:"),
        "resize PTY stopped at {stage:?}: {:?}",
        lossy_output(&output)
    );
    (
        checkpoint.expect("resize accepted-line barrier"),
        lossy_output(&output),
    )
}

/// Capture the initial frame and each automatic redisplay without intervening keys.
/// Each resize specifies the cursor-placement tail of the preceding frame:
/// the input suffix alone can arrive a read before the cursor reaches its row.
/// Only the final redisplay uses a BEL barrier to collect its trailing bytes.
#[cfg(target_os = "linux")]
pub(super) fn run_pty_automatic_resize_frames<const N: usize>(
    mut command: CommandBuilder,
    prompt: &str,
    partial: &[u8],
    initial: PtySize,
    resizes: [(PtySize, &[u8]); N],
) -> (Vec<u8>, [Vec<u8>; N], String) {
    assert!(N > 0);
    command.env("TERM", "xterm-256color");
    command.cwd("/");
    let mut session = PtySession::spawn(command, initial);
    let deadline = Instant::now() + PTY_HANG_BOUND;
    let input_suffix = unique_suffix(partial);
    assert!(
        find_bytes(prompt.as_bytes(), input_suffix).is_none()
            && find_bytes(prompt.as_bytes(), b"SUSHLINE_ACCEPTED:").is_none()
            && find_bytes(partial, b"SUSHLINE_ACCEPTED:").is_none(),
        "resize prompt/input must not synchronize on the input suffix or accepted marker"
    );
    let steps = resizes.map(|(size, tail)| (size, [input_suffix, tail].concat()));
    let mut output = Vec::new();
    let mut starts = [0; N];
    let mut frame_start = 0;
    let mut barrier_start = 0;
    let mut frames = None;
    #[derive(Debug)]
    enum Stage {
        Prompt,
        BeforeResize(usize),
        FinalRedisplay,
        Barrier,
        Accepted,
    }
    let mut stage = Stage::Prompt;
    while Instant::now() < deadline {
        match session.read(deadline.saturating_duration_since(Instant::now())) {
            PtyOutput::Chunk(chunk) => output.extend_from_slice(&chunk),
            PtyOutput::Timeout | PtyOutput::Closed => break,
        }
        match stage {
            Stage::Prompt if find_bytes(&output, prompt.as_bytes()).is_some() => {
                frame_start = output.len();
                session.write(partial);
                stage = Stage::BeforeResize(0);
            }
            Stage::BeforeResize(i) if output[frame_start..].ends_with(&steps[i].1) => {
                frame_start = output.len();
                starts[i] = frame_start;
                session
                    .master
                    .resize(steps[i].0)
                    .expect("resize active PTY");
                stage = if i + 1 == N {
                    Stage::FinalRedisplay
                } else {
                    Stage::BeforeResize(i + 1)
                };
            }
            Stage::FinalRedisplay
                if contains_bytes_ignoring_carriage_returns(
                    &output[frame_start..],
                    input_suffix,
                ) =>
            {
                barrier_start = output.len();
                session.write(b"\x07");
                stage = Stage::Barrier;
            }
            Stage::Barrier => {
                if let Some(frame) = checkpoint_before_bell_raw(&mut output, barrier_start) {
                    frames = Some(std::array::from_fn(|i| {
                        let end = starts.get(i + 1).copied().unwrap_or(frame.len());
                        frame[starts[i]..end].to_vec()
                    }));
                    session.write(b"\r");
                    stage = Stage::Accepted;
                }
            }
            Stage::Accepted if stop_marker_line_complete(&output, "SUSHLINE_ACCEPTED:") => break,
            _ => {}
        }
    }
    session.finish();
    assert!(
        stop_marker_line_complete(&output, "SUSHLINE_ACCEPTED:"),
        "automatic resize PTY stopped at {stage:?}: {:?}",
        lossy_output(&output)
    );
    (
        output[..starts[0]].to_vec(),
        frames.expect("automatic resize accepted-line barrier"),
        lossy_output(&output),
    )
}

#[cfg(target_os = "linux")]
fn resize_screen_contains_input_suffix(frame: &[u8], size: PtySize, suffix: &[u8]) -> bool {
    let suffix = std::str::from_utf8(suffix).expect("resize suffix is ASCII");
    let mut screen = super::screen::Screen::new(usize::from(size.rows), usize::from(size.cols));
    screen.feed(frame);
    screen.rows_text().concat().contains(suffix)
}

#[test]
#[cfg(target_os = "linux")]
fn resize_checkpoint_waits_for_cursor_tail_after_rendered_suffix() {
    let size = PtySize {
        rows: 8,
        cols: 80,
        pixel_width: 0,
        pixel_height: 0,
    };
    // The row deliberately differs from the fixture, and its cursor-restoration
    // escape arrives in a later PTY chunk after the visible suffix.
    let redraw = "\x1b[H\x1b[2JP>abcdefghi· jklmno".as_bytes();
    assert!(resize_screen_contains_input_suffix(redraw, size, b"mno"));
    assert!(!resize_screen_contains_input_suffix(
        "\x1b[H\x1b[2JP>abcdefghi· jklm".as_bytes(),
        size,
        b"mno",
    ));

    let mut output = redraw.to_vec();
    let barrier_start = output.len();
    assert!(checkpoint_before_bell_raw(&mut output, barrier_start).is_none());
    output.extend_from_slice(b"\x1b[2;1H\x07post-bell");
    let frame = checkpoint_before_bell_raw(&mut output, barrier_start).unwrap();

    assert_eq!(&frame[..redraw.len()], redraw);
    assert!(frame.ends_with(b"\x1b[2;1H"));
    assert_eq!(output, [redraw, &b"\x1b[2;1Hpost-bell"[..]].concat());
    let mut screen = super::screen::Screen::new(usize::from(size.rows), usize::from(size.cols));
    screen.feed(&frame);
    assert!(screen.rows_text().concat().contains("abcdefghi· jklmno"));
    assert_eq!(screen.cursor(), (1, 0));
}

// Remove the barrier itself but retain post-BEL output for the next frame.
fn checkpoint_before_bell(output: &mut Vec<u8>, scan_start: usize) -> Option<String> {
    Some(lossy_output(&checkpoint_before_bell_raw(
        output, scan_start,
    )?))
}

fn checkpoint_before_bell_raw(output: &mut Vec<u8>, scan_start: usize) -> Option<Vec<u8>> {
    let bell = scan_start
        + output[scan_start..]
            .iter()
            .position(|byte| *byte == b'\x07')?;
    let frame = output[..bell].to_vec();
    output.remove(bell);
    Some(frame)
}

#[test]
fn unique_suffix_synchronizes_wrapped_input_after_repeated_boundary_bytes() {
    let partial = b"abcdefghijklmnop";
    let suffix = unique_suffix(partial);
    assert_eq!(suffix, b"p");
    assert!(contains_bytes_ignoring_carriage_returns(
        b"abcdefghijk\rklmnop",
        suffix,
    ));
    assert_eq!(unique_suffix(b"abab"), b"bab");
}

#[test]
fn checkpoint_barrier_excludes_post_bell_bytes_and_survives_split_output() {
    require_oracle_host();
    let mut output = b"prompt".to_vec();
    let start = output.len();
    for chunk in [b"re".as_slice(), b"display"] {
        output.extend_from_slice(chunk);
        assert!(checkpoint_before_bell(&mut output, start).is_none());
    }
    output.extend_from_slice(b"\x07abort redisplay");
    assert_eq!(
        checkpoint_before_bell(&mut output, start).as_deref(),
        Some("promptredisplay")
    );
    assert_eq!(output, b"promptredisplayabort redisplay");
    let start = output.len();
    output.extend_from_slice(b"next\x07not part of this frame");
    assert_eq!(
        checkpoint_before_bell(&mut output, start).as_deref(),
        Some("promptredisplayabort redisplaynext")
    );
}

#[test]
fn numbered_step_markers_ignore_redisplay_and_split_accepted_hex() {
    require_oracle_host();
    let raw_steps = [
        ("SUSHLINE_READY>1:", b"first\r".as_slice()),
        ("SUSHLINE_READY>2:", b"second\r".as_slice()),
    ];
    let steps = byte_steps(&raw_steps);
    let next_read = b"\r\nSUSHLINE_READY>2:";
    // Exercise every boundary, including CR/LF and inside the next prompt.
    for split in 0..=next_read.len() {
        let mut output = b"SUSHLINE_READY>1:".to_vec();
        let (mut step, mut start) = (0, 0);
        assert_eq!(
            take_pty_step(&output, &steps, &mut step, &mut start),
            Some(steps[0].keys)
        );
        // A redraw arrives separately, followed by an accepted hex payload
        // whose newline has not arrived yet. A shared prompt would send the
        // second edit here, allowing its tty echo into that same hex line.
        for chunk in [
            b"\rSUSHLINE_READY>1:first".as_slice(),
            b"\r\nSUSHLINE_ACCEPTED_HEX:6669727374",
        ] {
            output.extend_from_slice(chunk);
            assert_eq!(take_pty_step(&output, &steps, &mut step, &mut start), None);
        }
        output.extend_from_slice(&next_read[..split]);
        let sent = take_pty_step(&output, &steps, &mut step, &mut start);
        assert_eq!(sent, (split == next_read.len()).then_some(steps[1].keys));
        output.extend_from_slice(&next_read[split..]);
        assert_eq!(
            take_pty_step(&output, &steps, &mut step, &mut start),
            (split != next_read.len()).then_some(steps[1].keys)
        );
        assert_eq!(take_pty_step(&output, &steps, &mut step, &mut start), None);
        assert_eq!(step, steps.len());
    }
}

#[test]
fn screen_row_marker_waits_for_nonempty_search_and_ignores_highlighting() {
    let query_row = "(reverse-i-search)`a': alpha two";
    let mut output = b"\r(reverse-i-search)`': alpha two".to_vec();
    assert!(!screen_shows_row(&output, query_row));

    output.extend_from_slice(b"\r(reverse-i-search)`a': alph\x1b[7ma\x1b[27m two");
    assert!(screen_shows_row(&output, query_row));
}

/// Runs Bash with an inputrc file, sending each key step only after its marker
/// appears. This lets a fixture answer the completion pager at `--More--`.
pub(super) fn run_bash_readline_steps_with_inputrc(
    steps: &[(&str, &[u8])],
    inputrc: &str,
) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, inputrc).expect("write inputrc");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        &format!(
            r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; IFS= read -r -e -p "{READY_PROMPT}" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#
        ),
    ]);
    run_pty_steps_until(command, steps, "SUSHLINE_ACCEPTED:")
}

/// Runs the Sushline harness in step mode with an inputrc, matching the Bash
/// step helper above.
pub(super) fn run_sushline_harness_steps_with_inputrc(
    steps: &[(&str, &[u8])],
    inputrc: &str,
) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", inputrc);
    command.env("SUSHLINE_PROMPT", READY_PROMPT);
    command.env("SUSHLINE_HISTORY", "");
    run_pty_steps_until(command, steps, "SUSHLINE_ACCEPTED:")
}

#[test]
fn accepted_line_after_marker_stops_at_first_line_break() {
    assert_eq!(
        accepted_line_after_marker("SUSHLINE_ACCEPTED:first\r\nsecond", "SUSHLINE_ACCEPTED:")
            .as_deref(),
        Some("first")
    );
    assert_eq!(
        accepted_line_after_marker("SUSHLINE_ACCEPTED:first\nsecond", "SUSHLINE_ACCEPTED:")
            .as_deref(),
        Some("first")
    );
}

pub(super) fn run_bash_readline_with_prompt(
    keys: &[u8],
    prompt: &str,
    prelude: &str,
    env: &[(&str, &str)],
    size: PtySize,
) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("inputrc");
    fs::write(&path, "").expect("write inputrc");
    let mut command = CommandBuilder::new("bash");
    command.env("INPUTRC", path.to_string_lossy().as_ref());
    command.env("PROBE_PROMPT", prompt);
    command.env("PROBE_PRELUDE", prelude);
    for (name, value) in env {
        command.env(name, value);
    }
    command.args([
        "--noprofile",
        "--norc",
        "-i",
        "-c",
        r#"stty status undef dsusp undef lnext undef 2>/dev/null || true; printf '%s' "$PROBE_PRELUDE"; IFS= read -r -e -p "$PROBE_PROMPT" line; printf 'SUSHLINE_ACCEPTED:%s\n' "$line""#,
    ]);
    run_pty_with_size(command, keys, size)
}

pub(super) fn run_sushline_harness_with_prompt(
    keys: &[u8],
    prompt: &str,
    prelude: &str,
    env: &[(&str, &str)],
    size: PtySize,
) -> String {
    let mut command = sushline_harness_command();
    command.env("SUSHLINE_INPUTRC", "");
    command.env("SUSHLINE_PROMPT", prompt);
    command.env("SUSHLINE_HISTORY", "");
    command.env("SUSHLINE_PRELUDE", prelude);
    // Tell the harness the host-observed starting column for its prelude.
    // The fixtures use ASCII preludes, where bytes and columns agree.
    command.env("SUSHLINE_INITIAL_COLUMN", prelude.len().to_string());
    for (name, value) in env {
        command.env(name, value);
    }
    run_pty_with_size(command, keys, size)
}

#[cfg(unix)]
#[test]
fn pty_diagnostics_report_readiness_key_delivery_and_stop_marker() {
    let mut command = CommandBuilder::new("sh");
    command.args([
        "-c",
        "printf 'SUSHLINE_READY>'; IFS= read -r line; printf 'SUSHLINE_ACCEPTED:%s\\n' \"$line\"",
    ]);
    // The helper's child otherwise inherits HOME as its working directory,
    // which need not exist on a minimal host.
    command.cwd("/");
    let result = run_pty_with_size_until_after_prompt_inner_diagnostic(
        command,
        b"answer\n",
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        b"SUSHLINE_READY>",
        "SUSHLINE_ACCEPTED:",
        None::<fn()>,
    );

    assert_eq!(result.stop_reason, PtyStopReason::StopMarker, "{result:#?}");
    assert!(result.ready_after.is_some(), "{result:#?}");
    assert!(result.keys_write_after.is_some(), "{result:#?}");
    assert_eq!(result.keys_written_bytes, b"answer\n".len(), "{result:#?}");
    assert_eq!(result.keys_write_error, None, "{result:#?}");
    assert!(
        String::from_utf8_lossy(&result.transcript).contains("SUSHLINE_ACCEPTED:answer"),
        "{result:#?}"
    );
}

#[cfg(unix)]
#[test]
fn pty_diagnostics_report_reader_end_and_child_status_without_ready_prompt() {
    let mut command = CommandBuilder::new("sh");
    command.args(["-c", "printf 'child ended\\n'; exit 23"]);
    // The helper's child otherwise inherits HOME as its working directory,
    // which need not exist on a minimal host.
    command.cwd("/");
    let result = run_pty_with_size_until_after_prompt_inner_diagnostic(
        command,
        b"must-not-be-sent\n",
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        b"SUSHLINE_READY>",
        "SUSHLINE_ACCEPTED:",
        None::<fn()>,
    );

    assert_eq!(
        result.stop_reason,
        PtyStopReason::ReaderEnded,
        "{result:#?}"
    );
    assert_eq!(result.ready_after, None, "{result:#?}");
    assert_eq!(result.keys_write_after, None, "{result:#?}");
    assert_eq!(result.keys_written_bytes, 0, "{result:#?}");
    assert!(
        matches!(
            result.reader_end_before_cleanup,
            Some(PtyReaderEnd::Eof | PtyReaderEnd::Error(_))
        ),
        "{result:#?}"
    );
    assert_eq!(
        result
            .child_exit_status_before_cleanup
            .as_ref()
            .map(ExitStatus::exit_code),
        Some(23),
        "{result:#?}"
    );
}
/// Builds the Sushline harness with SIGWINCH ignored from the start.
///
/// The wrapper traps WINCH to SIG_IGN before exec, so the harness inherits
/// the ignored disposition and its SIGWINCH handler stays uninstalled (like
/// GNU `rl_maybe_set_sighandler`). The caller sets the usual SUSHLINE_*
/// environment on the returned command; it passes through exec.
#[cfg(target_os = "linux")]
pub(super) fn sushline_harness_command_ignoring_winch() -> CommandBuilder {
    let harness = env!("CARGO_BIN_EXE_sushline-harness");
    let mut command = CommandBuilder::new("bash");
    isolate_startup_inputrc(&mut command);
    let quoted = shell_single_quote(harness);
    command.args(["-c", &format!("trap '' WINCH; exec {quoted}")]);
    command
}

/// Whether the process ignores SIGWINCH (Linux `/proc` evidence).
#[cfg(target_os = "linux")]
fn winch_ignored(pid: u32) -> bool {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    for line in status.lines() {
        if let Some(value) = line.strip_prefix("SigIgn:")
            && let Ok(mask) = u64::from_str_radix(value.trim(), 16)
        {
            return mask & (1 << 27) != 0;
        }
    }
    false
}

/// The single-letter state of a Linux process (`T` while stopped).
#[cfg(target_os = "linux")]
fn linux_process_state(pid: u32) -> Option<char> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let start = stat.rfind(')')?;
    stat[start + 1..].split_whitespace().next()?.chars().next()
}

/// Whether the Linux process is stopped (`T`/`t`).
#[cfg(target_os = "linux")]
fn linux_process_stopped(pid: u32) -> bool {
    matches!(linux_process_state(pid), Some('T' | 't'))
}

/// Resizes the PTY while SIGWINCH is ignored, optionally stopping and
/// continuing the child with SIGSTOP/SIGCONT, then captures a geometry-sensitive
/// cursor movement before accepting. Paired no-signal controls for each editor
/// separate the external stop/continue path from ordinary resize/redraw handling.
/// Ctrl-L redraws the line and Ctrl-A moves to the prompt; this cursor movement
/// exposes editor geometry even though the physical terminal wraps printed bytes
/// at its new width. BEL/Enter delimit the frame without relying on output
/// silence. The session is bounded by the shared hang bound and the child is
/// killed on every path via `finish`.
#[cfg(target_os = "linux")]
pub(super) fn run_pty_resume_resize_checkpoint(
    mut command: CommandBuilder,
    prompt: &str,
    partial: &[u8],
    initial: PtySize,
    resized: PtySize,
    before_resize_keys: &[u8],
    resume_with_sigcont: bool,
) -> (Vec<u8>, String) {
    require_oracle_host();
    let partial_text = std::str::from_utf8(partial).expect("resize input must be UTF-8");
    assert!(
        partial_text
            .chars()
            .all(|character| !character.is_control() && !character.is_whitespace()),
        "resize input must contain non-control, non-whitespace characters"
    );
    assert!(!partial_text.is_empty() && !prompt.is_empty());
    assert!(find_bytes(partial, prompt.as_bytes()).is_none());
    assert!(
        prompt.chars().count() + partial_text.chars().count()
            <= usize::from(initial.cols) * usize::from(initial.rows),
        "prompt and partial input must fit in the initial PTY viewport"
    );
    let accepted_marker = b"SUSHLINE_ACCEPTED:";
    assert!(
        find_bytes(prompt.as_bytes(), accepted_marker).is_none()
            && find_bytes(partial, accepted_marker).is_none(),
        "resize prompt/input must not contain the accepted-line marker"
    );
    assert!(
        partial.len() >= 3
            && partial[partial.len() - 3..]
                .iter()
                .all(u8::is_ascii_graphic),
        "resize input must end in three ASCII graphic bytes for the rendered checkpoint"
    );
    let rendered_suffix = &partial[partial.len() - 3..];
    assert!(
        find_bytes(prompt.as_bytes(), rendered_suffix).is_none(),
        "resize prompt must not contain the rendered-input suffix"
    );
    command.env("TERM", "xterm-256color");
    command.cwd("/");
    let mut session = PtySession::spawn(command, initial);
    let deadline = Instant::now() + PTY_HANG_BOUND;
    #[derive(Debug)]
    enum Stage {
        Prompt,
        InitialInput,
        PositionedInput,
        Resize,
        FinalRedraw,
        FinalBarrier,
        Accepted,
    }
    let mut stage = Stage::Prompt;
    let mut output = Vec::new();
    let mut input_start = 0;
    let input_suffix = unique_suffix(partial);
    let mut positioned_start = 0;
    let mut redraw_start = 0;
    let mut final_barrier_start = 0;
    let mut checkpoint = None;
    while Instant::now() < deadline {
        // Short polls keep the stop/resize/continue sequence moving while
        // the child is stopped and produces no output; the outer deadline
        // still bounds the session.
        match session.read(Duration::from_millis(20)) {
            PtyOutput::Chunk(chunk) => output.extend_from_slice(&chunk),
            PtyOutput::Closed => break,
            PtyOutput::Timeout => {}
        }
        match stage {
            Stage::Prompt if find_bytes(&output, prompt.as_bytes()).is_some() => {
                input_start = output.len();
                session.write(partial);
                stage = Stage::InitialInput;
            }
            Stage::InitialInput
                if contains_bytes_ignoring_carriage_returns(
                    &output[input_start..],
                    input_suffix,
                ) =>
            {
                if before_resize_keys.is_empty() {
                    stage = Stage::Resize;
                } else {
                    positioned_start = output.len();
                    session.write(before_resize_keys);
                    stage = Stage::PositionedInput;
                }
            }
            Stage::PositionedInput
                if contains_bytes_ignoring_carriage_returns(
                    &output[positioned_start..],
                    input_suffix,
                ) =>
            {
                stage = Stage::Resize;
            }
            Stage::Resize => {
                let pid = session.child.process_id().expect("PTY child PID");
                assert!(
                    winch_ignored(pid),
                    "SIGWINCH must be ignored for the resize control: {output:?}"
                );
                if resume_with_sigcont {
                    assert_eq!(
                        unsafe { libc::kill(pid as libc::pid_t, libc::SIGSTOP) },
                        0,
                        "stop the read process with SIGSTOP: {}",
                        std::io::Error::last_os_error()
                    );
                    let stop_deadline = Instant::now() + Duration::from_secs(2);
                    while !linux_process_stopped(pid) && Instant::now() < stop_deadline {
                        thread::sleep(Duration::from_millis(5));
                    }
                    assert!(
                        linux_process_stopped(pid),
                        "read process did not stop for the resize: {output:?}"
                    );
                }
                session.master.resize(resized).expect("resize PTY");
                let quiet_until = Instant::now() + Duration::from_millis(100);
                while Instant::now() < quiet_until {
                    match session.read(quiet_until.saturating_duration_since(Instant::now())) {
                        PtyOutput::Chunk(chunk) => output.extend_from_slice(&chunk),
                        PtyOutput::Timeout | PtyOutput::Closed => break,
                    }
                }
                if resume_with_sigcont {
                    assert_eq!(
                        unsafe { libc::kill(pid as libc::pid_t, libc::SIGCONT) },
                        0,
                        "continue the read process: {}",
                        std::io::Error::last_os_error()
                    );
                    let cont_deadline = Instant::now() + Duration::from_secs(2);
                    while linux_process_stopped(pid) && Instant::now() < cont_deadline {
                        thread::sleep(Duration::from_millis(5));
                    }
                    assert!(
                        !linux_process_stopped(pid),
                        "read process did not continue after SIGCONT: {output:?}"
                    );
                    let still_until = Instant::now() + Duration::from_millis(100);
                    while Instant::now() < still_until {
                        match session.read(still_until.saturating_duration_since(Instant::now())) {
                            PtyOutput::Chunk(chunk) => output.extend_from_slice(&chunk),
                            PtyOutput::Timeout | PtyOutput::Closed => break,
                        }
                    }
                }
                redraw_start = output.len();
                // Redraw at the new physical size, then move to the beginning
                // of the wrapped line. The cursor position reveals the editor's
                // geometry independently of physical terminal wrapping.
                session.write(b"\x0c\x01");
                stage = Stage::FinalRedraw;
            }
            Stage::FinalRedraw
                if resize_screen_contains_input_suffix(
                    &output[redraw_start..],
                    resized,
                    rendered_suffix,
                ) =>
            {
                final_barrier_start = output.len();
                session.write(b"\x07");
                stage = Stage::FinalBarrier;
            }
            Stage::FinalBarrier => {
                if let Some(frame) = checkpoint_before_bell_raw(&mut output, final_barrier_start) {
                    checkpoint = Some(frame[redraw_start..].to_vec());
                    session.write(b"\r");
                    stage = Stage::Accepted;
                }
            }
            Stage::Accepted if stop_marker_line_complete(&output, "SUSHLINE_ACCEPTED:") => break,
            _ => {}
        }
        if matches!(stage, Stage::Accepted)
            && stop_marker_line_complete(&output, "SUSHLINE_ACCEPTED:")
        {
            break;
        }
    }
    session.finish();
    assert!(
        stop_marker_line_complete(&output, "SUSHLINE_ACCEPTED:"),
        "resize PTY stopped at {stage:?}: {:?}",
        lossy_output(&output)
    );
    (
        checkpoint.expect("resize accepted-line barrier"),
        lossy_output(&output),
    )
}

#[cfg(test)]
mod tests {
    use super::screen_cursor_row_is;

    #[test]
    fn cursor_row_gate_ignores_an_earlier_matching_row() {
        let stale_row = b"White green $ true 1\r\nWhite green $ ";
        assert!(!screen_cursor_row_is(stale_row, "White green $ true 1"));

        let recalled_row = b"White green $ true 1\r\nWhite green $ true 1";
        assert!(screen_cursor_row_is(recalled_row, "White green $ true 1"));
    }
}
