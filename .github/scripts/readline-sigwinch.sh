#!/usr/bin/env bash
set -euo pipefail
readline="$HOME/.cache/sushline/readline-oracle"
# First pinned measurement only: this sends SIGWINCH directly, not
# a terminal resize, and makes no redisplay or Bash builtin claim.
cat > /tmp/readline_sigwinch_probe.c <<'PROBE'
#include <stdio.h>
#include <readline/readline.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>

extern int rl_readline_version;
static volatile sig_atomic_t signal_count;
static int wrapper_observed;
static int line_seeded;
static int callback_observed;

static void application_sigwinch(int signal_number) {
    if (signal_number == SIGWINCH)
        signal_count++;
}

static int observe_active_handler(void) {
    struct sigaction current;
    if (!wrapper_observed && sigaction(SIGWINCH, NULL, &current) == 0 &&
        current.sa_handler != application_sigwinch &&
        current.sa_handler != SIG_DFL && current.sa_handler != SIG_IGN) {
        wrapper_observed = 1;
        fprintf(stderr, "active_winch_wrapper=1\n");
        fflush(stderr);
    }
    if (wrapper_observed && !line_seeded) {
        /* The line is a controlled preexisting buffer, not PTY input. */
        rl_replace_line("abcX", 0);
        line_seeded = 1;
        fprintf(stderr, "line_buffer_seeded=1\n");
        fflush(stderr);
    }
    if (!callback_observed && signal_count != 0) {
        callback_observed = 1;
        /* End the fixture from normal event-loop context after the
           saved handler has run; do not depend on more PTY input. */
        rl_done = 1;
        fprintf(stderr, "application_callback_marker=1\n");
        fflush(stderr);
    }
    return 0;
}

int main(void) {
    struct sigaction action;
    memset(&action, 0, sizeof action);
    action.sa_handler = application_sigwinch;
    sigemptyset(&action.sa_mask);
    if (sigaction(SIGWINCH, &action, NULL) != 0)
        return 1;
    rl_event_hook = observe_active_handler;
    fprintf(stderr, "readline_release=%d.%d\n", rl_readline_version >> 8,
            rl_readline_version & 0xff);
    fflush(stderr);
    char *line = readline("winch> ");
    if (line == NULL) {
        fprintf(stderr, "result=null\n");
    } else {
        fprintf(stderr, "result_len=%zu\n", strlen(line));
        fprintf(stderr, "result_hex=");
        for (const unsigned char *p = (const unsigned char *)line; *p; p++)
            fprintf(stderr, "%02x", *p);
        fprintf(stderr, "\n");
        free(line);
    }
    fprintf(stderr, "signal_count=%d\n", (int)signal_count);
    fprintf(stderr, "wrapper_observed=%d\n", wrapper_observed);
    fprintf(stderr, "line_seeded=%d\n", line_seeded);
    fprintf(stderr, "callback_observed=%d\n", callback_observed);
    if (sigaction(SIGWINCH, NULL, &action) != 0)
        return 1;
    fprintf(stderr, "post_winch_application_handler=%d\n",
            action.sa_handler == application_sigwinch);
    fprintf(stderr, "done\n");
    fflush(stderr);
    return 0;
}
PROBE
cc -o /tmp/readline_sigwinch_probe /tmp/readline_sigwinch_probe.c \
  -I"$readline/include" -L"$readline/lib" \
  -Wl,-rpath,"$readline/lib" -lreadline
loader_report=$(env -u SHELLOPTS ldd /tmp/readline_sigwinch_probe)
echo "$loader_report"
readline_libraries=$(printf '%s\n' "$loader_report" | grep 'libreadline' || true)
if [ -z "$readline_libraries" ]; then
  echo "the SIGWINCH probe loaded no Readline library" >&2
  exit 1
fi
if printf '%s\n' "$readline_libraries" | grep -v -F "$readline/lib/" > /dev/null; then
  echo "the SIGWINCH probe loaded Readline outside the pinned prefix" >&2
  exit 1
fi
python3 - <<'PYPROBE' | tee /tmp/readline_sigwinch.out
import os
import pty
import select
import signal
import time

probe = "/tmp/readline_sigwinch_probe"
expected = os.environ["READLINE_ORACLE_VERSION"]
pid, master = pty.fork()
if pid == 0:
    env = os.environ.copy()
    env["INPUTRC"] = "/dev/null"
    env["LC_ALL"] = "C"
    env["TERM"] = "dumb"
    os.execve(probe, [probe], env)

transcript = bytearray()
status = None
observation_timeout = False
signal_sent = False
line_seeded_marker_seen = False
callback_marker_seen = False

def poll_child():
    global status
    if status is None:
        waited, child_status = os.waitpid(pid, os.WNOHANG)
        if waited:
            status = child_status
    return status

def read_until(marker, timeout):
    deadline = time.monotonic() + timeout
    while marker not in transcript and time.monotonic() < deadline:
        ready, _, _ = select.select([master], [], [], 0.1)
        if ready:
            try:
                data = os.read(master, 4096)
            except OSError:
                break
            if not data:
                break
            transcript.extend(data)
    return marker in transcript

try:
    if not read_until(b"winch> ", 3.0):
        observation_timeout = poll_child() is None
        raise SystemExit("SIGWINCH probe did not display its prompt")
    # PTYs translate LF to CRLF: do not include a newline in the
    # readiness marker. Absence is a measurement, not an assertion
    # about 8.3; never count an application handler alone as chaining.
    wrapper_ready = read_until(b"active_winch_wrapper=1", 3.0)
    print(f"wrapper_marker_seen={int(wrapper_ready)}")
    # The program seeds a known active line buffer in its event hook;
    # only signal after its marker, without relying on PTY echo/input.
    if wrapper_ready:
        line_seeded_marker_seen = read_until(b"line_buffer_seeded=1", 3.0)
        if line_seeded_marker_seen:
            time.sleep(0.05)
            os.kill(pid, signal.SIGWINCH)
            signal_sent = True
        else:
            os.write(master, b"abcX\r")
    else:
        # Even without a wrapper, finish and measure the absence safely.
        os.write(master, b"abcX\r")
    if signal_sent:
        callback_marker_seen = read_until(
            b"application_callback_marker=1", 1.0
        )
        if not callback_marker_seen:
            # Permit a bounded return even if the callback or the
            # follow-up event hook was not observed.
            os.write(master, b"\r")
    done = read_until(b"done", 5.0)
    exit_deadline = time.monotonic() + 1.0
    while poll_child() is None and time.monotonic() < exit_deadline:
        time.sleep(0.01)
    observation_timeout = poll_child() is None
    if observation_timeout:
        raise SystemExit("SIGWINCH probe did not exit within the deadline")
    if os.waitstatus_to_exitcode(status) != 0 or not done:
        raise SystemExit("SIGWINCH probe did not complete successfully")
    if f"readline_release={expected}\r\n".encode() not in transcript:
        raise SystemExit(f"SIGWINCH probe expected pinned release {expected}")
    # No exact transcript, callback count, wrapper or restoration
    # assertions until this pinned measurement has been inspected.
finally:
    if poll_child() is None:
        try:
            os.killpg(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        try:
            _, status = os.waitpid(pid, 0)
        except ChildProcessError:
            pass
    returncode = (
        os.waitstatus_to_exitcode(status) if status is not None else "unknown"
    )
    print(f"sigwinch_sent={int(signal_sent)}")
    print(f"line_buffer_seeded_marker_seen={int(line_seeded_marker_seen)}")
    print(f"application_callback_marker_seen={int(callback_marker_seen)}")
    print(f"observation_timeout={int(observation_timeout)}")
    # Keep the C probe's measurements readable beside the raw PTY bytes.
    for field in (
        "result_len",
        "result_hex",
        "signal_count",
        "wrapper_observed",
        "line_seeded",
        "callback_observed",
        "post_winch_application_handler",
    ):
        marker = field.encode("ascii") + b"="
        start = transcript.rfind(marker)
        end = transcript.find(b"\r\n", start) if start >= 0 else -1
        value = (
            transcript[start + len(marker) : end].decode("ascii")
            if end >= 0
            else "missing"
        )
        print(f"child_{field}={value}")
    print(f"readline_expected={expected} returncode={returncode} "
          f"transcript_len={len(transcript)} transcript_hex={transcript.hex()}")
    try:
        os.close(master)
    except OSError:
        pass
PYPROBE
# Assert only this direct-library pinned PTY measurement; it is not a
# terminal-resize, redisplay, Bash, or public-C-ABI claim.
grep -Fqx 'wrapper_marker_seen=1' /tmp/readline_sigwinch.out
grep -Fqx 'sigwinch_sent=1' /tmp/readline_sigwinch.out
grep -Fqx 'line_buffer_seeded_marker_seen=1' /tmp/readline_sigwinch.out
grep -Fqx 'application_callback_marker_seen=1' /tmp/readline_sigwinch.out
grep -Fqx 'observation_timeout=0' /tmp/readline_sigwinch.out
grep -Fqx 'child_result_len=4' /tmp/readline_sigwinch.out
grep -Fqx 'child_result_hex=61626358' /tmp/readline_sigwinch.out
grep -Fqx 'child_signal_count=1' /tmp/readline_sigwinch.out
grep -Fqx 'child_wrapper_observed=1' /tmp/readline_sigwinch.out
grep -Fqx 'child_line_seeded=1' /tmp/readline_sigwinch.out
grep -Fqx 'child_callback_observed=1' /tmp/readline_sigwinch.out
grep -Fqx 'child_post_winch_application_handler=1' /tmp/readline_sigwinch.out
grep -Fq 'readline_expected=8.3 returncode=0 transcript_len=' /tmp/readline_sigwinch.out
