#!/usr/bin/env bash
set -euo pipefail
ulimit -c 0
readline="$HOME/.cache/sushline/readline-oracle"
# Assert only direct-library results measured in two independent
# pinned Readline 8.3 reports. The new true-EOF cases are measurements
# only until pinned CI evidence is reviewed; neither makes a Bash or
# public-C-ABI claim.
cat > /tmp/readline_paste_probe.c <<'PROBE'
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

static int report_ready(void) {
    rl_event_hook = NULL;
    fprintf(stderr, "\npaste_hook_ready=1\n");
    fflush(stderr);
    return 0;
}

int main(void) {
    fprintf(stderr, "readline_release=%d.%d\n", rl_readline_version >> 8,
            rl_readline_version & 0xff);
    rl_initialize();
    /* Enable the behavior under measurement, with no inputrc overrides. */
    if (rl_variable_bind("enable-bracketed-paste", "on") != 0)
        return 1;
    fprintf(stderr, "bracketed_paste_requested=on\n");
    rl_event_hook = report_ready;
    fflush(stderr);
    char *line = readline("paste> ");
    fprintf(stderr, "\nresult_is_null=%d\n", line == NULL);
    if (line != NULL) {
        fprintf(stderr, "result_len=%zu\nresult_hex=", strlen(line));
        for (const unsigned char *p = (const unsigned char *)line; *p; p++)
            fprintf(stderr, "%02x", *p);
        fprintf(stderr, "\n");
        free(line);
    }
    fprintf(stderr, "done\n");
    fflush(stderr);
    return 0;
}
PROBE
cc -Wall -Wextra -Werror -o /tmp/readline_paste_probe /tmp/readline_paste_probe.c \
  -I"$readline/include" -L"$readline/lib" \
  -Wl,-rpath,"$readline/lib" -lreadline
loader_report=$(env -u SHELLOPTS ldd /tmp/readline_paste_probe)
printf '%s\n' "$loader_report" | tee /tmp/readline_paste.out
readline_libraries=$(printf '%s\n' "$loader_report" | grep 'libreadline' || true)
if [ -z "$readline_libraries" ]; then
  echo "the paste probe loaded no Readline library" >&2
  exit 1
fi
if printf '%s\n' "$readline_libraries" | grep -v -F "$readline/lib/" > /dev/null; then
  echo "the paste probe loaded Readline outside the pinned prefix" >&2
  exit 1
fi
python3 - <<'PYPROBE' | tee -a /tmp/readline_paste.out
import os
import pty
import resource
import select
import signal
import termios
import time

probe = "/tmp/readline_paste_probe"
expected = os.environ["READLINE_ORACLE_VERSION"]
expected_results = {
    "payload_cr_trial_1": (3, "410a42"),
    "split_terminator_trial_1": (5, "73706c6974"),
    "payload_cr_trial_2": (3, "410a42"),
    "split_terminator_trial_2": (5, "73706c6974"),
    "partial_payload_eof_trial_1": (7, "7061727469616c"),
    "partial_payload_eof_trial_2": (7, "7061727469616c"),
    "truncated_terminator_eof_trial_1": (12, "7061727469616c1b5b323031"),
    "truncated_terminator_eof_trial_2": (12, "7061727469616c1b5b323031"),
}

def measure(name, chunks, true_eof=False):
    print(f"measurement_case={name}", flush=True)
    print("fixture_term=xterm-256color inputrc=/dev/null locale=C")
    print("signals_sent=none split_settle_seconds=0.2")
    if true_eof:
        print("eof_method=canonical_veof_twice checkpoint_timeout_seconds=1.0")
    pid, master = pty.fork()
    if pid == 0:
        try:
            resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
            env = os.environ.copy()
            env.update(INPUTRC="/dev/null", LC_ALL="C", TERM="xterm-256color")
            os.execve(probe, [probe], env)
        except Exception as error:
            os.write(2, f"probe child setup failed: {error}\n".encode())
        finally:
            os._exit(127)

    transcript = bytearray()
    status = None
    cleanup_kill_sent = False
    observation_timeout = False
    hook_ready_seen = False
    writes = []
    eof_checkpoint = {}

    def poll_child():
        nonlocal status
        if status is None:
            waited, child_status = os.waitpid(pid, os.WNOHANG)
            if waited:
                status = child_status
        return status

    def read_until(marker, timeout):
        deadline = time.monotonic() + timeout
        while marker not in transcript:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                break
            ready, _, _ = select.select([master], [], [], min(0.05, remaining))
            if ready:
                try:
                    data = os.read(master, 4096)
                except OSError:
                    break
                if not data:
                    break
                transcript.extend(data)
            elif poll_child() is not None:
                break
        return marker in transcript

    def wait_for_exit(timeout):
        deadline = time.monotonic() + timeout
        while poll_child() is None and time.monotonic() < deadline:
            time.sleep(0.01)
        return poll_child() is not None

    def kill_and_reap():
        nonlocal cleanup_kill_sent
        if poll_child() is None:
            try:
                os.killpg(pid, signal.SIGKILL)
                cleanup_kill_sent = True
            except ProcessLookupError:
                try:
                    os.kill(pid, signal.SIGKILL)
                    cleanup_kill_sent = True
                except ProcessLookupError:
                    pass
        if not wait_for_exit(2.0):
            raise RuntimeError(f"{name}: child not reaped after SIGKILL")

    try:
        os.set_blocking(master, False)
        # The event hook runs after terminal preparation, before input.
        hook_ready_seen = read_until(b"paste_hook_ready=1\r\n", 3.0)
        if hook_ready_seen:
            if true_eof:
                # Like the Bash/Sushline EOF tests, keep the PTY master
                # open: the first canonical VEOF releases queued bytes,
                # the second causes a real zero-byte read (not raw ^D).
                attrs = termios.tcgetattr(master)
                attrs[3] = (attrs[3] | termios.ICANON) & ~termios.ECHO
                attrs[6][termios.VEOF] = b"\x04"
                termios.tcsetattr(master, termios.TCSANOW, attrs)
                inputs = chunks + [("canonical_eof", b"\x04\x04")]
            else:
                # Separate writes deliberately split the terminator;
                # the final CR accepts the pasted line.
                inputs = chunks + [("accept", b"\r")]
            for label, data in inputs:
                count = "not_written"
                if poll_child() is None:
                    _, writable, _ = select.select([], [master], [], 1.0)
                    if writable:
                        try:
                            count = os.write(master, data)
                        except OSError as error:
                            count = f"error_errno_{error.errno}"
                writes.append((label, data, count))
                read_until(b"\x00", 0.2)
            if true_eof:
                # With echo disabled, redisplay is an observable EOF
                # checkpoint. Record rather than predict its outcome.
                redisplay_seen = read_until(b"partial", 1.0)
                eof_checkpoint = {
                    "redisplay_seen": int(redisplay_seen),
                    "child_alive": int(poll_child() is None),
                    "done_before_followup": int(b"done\r\n" in transcript),
                    "master_open": int(bool(termios.tcgetattr(master))),
                }
                # EOF may finish only the paste, not readline itself.
                # A later LF lets us report the returned line separately.
                count = "not_written"
                if poll_child() is None and b"done\r\n" not in transcript:
                    _, writable, _ = select.select([], [master], [], 1.0)
                    if writable:
                        try:
                            count = os.write(master, b"\n")
                        except OSError as error:
                            count = f"error_errno_{error.errno}"
                    writes.append(("followup_accept", b"\n", count))
                eof_checkpoint["followup_sent"] = int(count == 1)
        done_seen = read_until(b"done\r\n", 3.0)
        if not wait_for_exit(1.0):
            observation_timeout = True
            kill_and_reap()
        # Drain remaining bytes even when the child has already exited.
        read_until(b"\x00", 0.2)
        returncode = os.waitstatus_to_exitcode(status)
        print(f"hook_ready_seen={int(hook_ready_seen)}")
        print(f"done_seen={int(done_seen)}")
        for field, value in eof_checkpoint.items():
            print(f"eof_checkpoint_{field}={value}")
        for index, (label, data, count) in enumerate(writes, 1):
            print(f"write_{index}_label={label} requested={len(data)} "
                  f"count={count} hex={data.hex()}")
        print(f"observation_timeout={int(observation_timeout)}")
        print(f"cleanup_kill_sent={int(cleanup_kill_sent)}")
        print(f"child_reaped={int(status is not None)}")
        fields = {}
        for field in ("readline_release", "bracketed_paste_requested",
                      "result_is_null", "result_len", "result_hex"):
            marker = field.encode("ascii") + b"="
            start = transcript.rfind(marker)
            end = transcript.find(b"\r\n", start) if start >= 0 else -1
            value = (transcript[start + len(marker):end].decode("ascii")
                     if end >= 0 else "missing")
            fields[field] = value
            print(f"child_{field}={value}")
        print(f"readline_expected={expected} returncode={returncode} "
              f"transcript_len={len(transcript)} transcript_hex={transcript.hex()}")
        # Assert probe identity, completion, and the repeated pinned
        # outcomes established by two independent Readline 8.3 reports.
        if fields["readline_release"] != expected:
            raise SystemExit(f"{name}: unexpected Readline release")
        if fields["bracketed_paste_requested"] != "on":
            raise SystemExit(f"{name}: bracketed-paste setup did not complete")
        if not hook_ready_seen:
            raise SystemExit(f"{name}: probe never became ready")
        if not done_seen or returncode != 0:
            raise SystemExit(f"{name}: probe did not complete successfully")
        if observation_timeout or cleanup_kill_sent:
            raise SystemExit(f"{name}: observation timed out or required cleanup kill")
        if any(count != len(data) for _, data, count in writes):
            raise SystemExit(f"{name}: PTY input write was incomplete")
        if true_eof:
            expected_checkpoint = {
                "redisplay_seen": 1,
                "child_alive": 1,
                "done_before_followup": 0,
                "followup_sent": 1,
            }
            for field, expected_value in expected_checkpoint.items():
                if eof_checkpoint.get(field) != expected_value:
                    raise SystemExit(
                        f"{name}: unexpected EOF checkpoint {field}")
        if fields["result_is_null"] != "0":
            raise SystemExit(f"{name}: Readline returned no line")
        expected_len, expected_hex = expected_results[name]
        if fields["result_len"] != str(expected_len):
            raise SystemExit(f"{name}: unexpected returned-line length")
        if fields["result_hex"] != expected_hex:
            raise SystemExit(f"{name}: unexpected returned-line bytes")
        print("fixture_completed=1", flush=True)
        return (fields, returncode, done_seen, observation_timeout,
                cleanup_kill_sent, eof_checkpoint)
    finally:
        try:
            kill_and_reap()
        finally:
            os.close(master)

eof_results = {}
for trial in (1, 2):
    measure(f"payload_cr_trial_{trial}", [("frame", b"\x1b[200~A\rB\x1b[201~")])
    measure(f"split_terminator_trial_{trial}", [
        ("frame_and_terminator_prefix", b"\x1b[200~split\x1b[20"),
        ("terminator_suffix", b"1~"),
    ])
    for case, suffix in (("partial_payload_eof", b""),
                         ("truncated_terminator_eof", b"\x1b[201")):
        result = measure(f"{case}_trial_{trial}", [
            ("unterminated_paste", b"\x1b[200~partial" + suffix),
        ], true_eof=True)
        if trial == 1:
            eof_results[case] = result
        else:
            if result != eof_results[case]:
                raise SystemExit(f"{case}: true-EOF results differed between trials")
            print(f"repeatability_case={case} trials=2 repeatable=1", flush=True)
PYPROBE
