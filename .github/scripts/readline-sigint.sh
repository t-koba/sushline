#!/usr/bin/env bash
set -euo pipefail
readline="$HOME/.cache/sushline/readline-oracle"
# The SIGINT row describes the direct Readline library, not the Bash
# builtin: call readline() directly in a program linked to the exact
# pinned release. The PTY probe measures caller-handler, SIG_DFL
# and SIG_IGN cases; the assertions below pin their exact outcomes.
cat > /tmp/readline_sigint_probe.c <<'PROBE'
#include <stdio.h>
#include <readline/readline.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>

extern int rl_readline_version;
static volatile sig_atomic_t signal_count;

static void application_sigint(int signal_number) {
    if (signal_number == SIGINT)
        signal_count++;
}

int main(void) {
    const char *disposition = getenv("SUSHLINE_SIGINT_DISPOSITION");
    if (disposition == NULL ||
        (strcmp(disposition, "caller-handler") != 0 &&
         strcmp(disposition, "default") != 0 &&
         strcmp(disposition, "ignored") != 0))
        return 2;
    if (strcmp(disposition, "caller-handler") == 0 ||
        strcmp(disposition, "ignored") == 0) {
        struct sigaction action;
        memset(&action, 0, sizeof action);
        action.sa_handler = strcmp(disposition, "ignored") == 0
            ? SIG_IGN : application_sigint;
        sigemptyset(&action.sa_mask);
        if (sigaction(SIGINT, &action, NULL) != 0)
            return 1;
        if (strcmp(disposition, "ignored") == 0) {
            struct sigaction current;
            if (sigaction(SIGINT, NULL, &current) != 0)
                return 1;
            fprintf(stderr, "pre_sigint_ignored=%d\n",
                    current.sa_handler == SIG_IGN);
        }
    }
    fprintf(stderr, "sigint_disposition=%s\n", disposition);
    fprintf(stderr, "readline_release=%d.%d\n", rl_readline_version >> 8,
            rl_readline_version & 0xff);
    fflush(stderr);
    char *line = readline("sigint> ");
    if (line == NULL) {
        fprintf(stderr, "result=null signal_count=%d\n", (int)signal_count);
    } else {
        fprintf(stderr, "result_len=%zu signal_count=%d\n", strlen(line),
                (int)signal_count);
        fprintf(stderr, "result_hex=");
        for (const unsigned char *p = (const unsigned char *)line; *p; p++)
            fprintf(stderr, "%02x", *p);
        fprintf(stderr, "\n");
        free(line);
    }
    if (strcmp(disposition, "ignored") == 0) {
        struct sigaction action;
        if (sigaction(SIGINT, NULL, &action) != 0)
            return 1;
        fprintf(stderr, "post_sigint_ignored=%d\n",
                action.sa_handler == SIG_IGN);
    }
    fprintf(stderr, "done\n");
    fflush(stderr);
    return 0;
}
PROBE
cc -o /tmp/readline_sigint_probe /tmp/readline_sigint_probe.c \
  -I"$readline/include" -L"$readline/lib" \
  -Wl,-rpath,"$readline/lib" -lreadline
# The probe has to load the pinned library, not the image's version.
loader_report=$(env -u SHELLOPTS ldd /tmp/readline_sigint_probe)
echo "$loader_report"
readline_libraries=$(printf '%s\n' "$loader_report" | grep 'libreadline' || true)
if [ -z "$readline_libraries" ]; then
  echo "the SIGINT probe loaded no Readline library" >&2
  exit 1
fi
if printf '%s\n' "$readline_libraries" | grep -v -F "$readline/lib/" > /dev/null; then
  echo "the SIGINT probe loaded Readline outside the pinned prefix" >&2
  exit 1
fi
# Each disposition gets a fresh child with a controlling PTY. Send
# the same partial line, Ctrl-C and suffix bytes. Pin all three
# direct-library outcomes, including SIG_IGN preservation. Bounded
# waits and cleanup apply independently to all runs.
python3 - <<'PYPROBE' | tee /tmp/readline_sigint.out
import os
import pty
import select
import signal
import time

probe = "/tmp/readline_sigint_probe"
expected = os.environ["READLINE_ORACLE_VERSION"]

def measure(disposition):
    print(f"measurement_disposition={disposition}")
    pid, master = pty.fork()
    if pid == 0:
        signal.signal(signal.SIGINT, signal.SIG_DFL)
        env = os.environ.copy()
        env["INPUTRC"] = "/dev/null"
        env["LC_ALL"] = "C"
        env["TERM"] = "dumb"
        env["SUSHLINE_SIGINT_DISPOSITION"] = disposition
        os.execve(probe, [probe], env)

    transcript = bytearray()
    status = None

    def poll_child():
        nonlocal status
        if status is None:
            try:
                waited, child_status = os.waitpid(pid, os.WNOHANG)
            except ChildProcessError:
                return status
            if waited:
                status = child_status
        return status

    def read_until(marker, timeout):
        deadline = time.monotonic() + timeout
        while marker not in transcript and time.monotonic() < deadline:
            if poll_child() is not None:
                break
            ready, _, _ = select.select([master], [], [], 0.1)
            if ready:
                try:
                    transcript.extend(os.read(master, 4096))
                except OSError:
                    break
        return marker in transcript

    try:
        if not read_until(b"sigint> ", 3.0):
            raise SystemExit(f"{disposition}: probe did not display its prompt")
        os.write(master, b"abc")
        if not read_until(b"abc", 2.0):
            raise SystemExit(f"{disposition}: probe did not display partial line")
        os.write(master, b"\x03X\r")
        read_until(b"done\n", 5.0)
        exit_deadline = time.monotonic() + 1.0
        while poll_child() is None and time.monotonic() < exit_deadline:
            time.sleep(0.01)
        timeout_label = (
            "ignored_observation_timeout" if disposition == "ignored"
            else "observation_timeout"
        )
        if poll_child() is None:
            print(f"{timeout_label}=1")
            os.killpg(pid, signal.SIGKILL)
            _, status = os.waitpid(pid, 0)
        else:
            print(f"{timeout_label}=0")
        returncode = (
            os.waitstatus_to_exitcode(status) if status is not None else "unknown"
        )
        print(f"readline_expected={expected} returncode={returncode} "
              f"transcript_len={len(transcript)} transcript_hex={transcript.hex()}")
        if f"sigint_disposition={disposition}".encode() not in transcript:
            raise SystemExit(f"{disposition}: disposition missing from probe output")
        if f"readline_release={expected}".encode() not in transcript:
            raise SystemExit(f"{disposition}: expected pinned release {expected}")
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
        try:
            os.close(master)
        except OSError:
            pass

for disposition in ("caller-handler", "default", "ignored"):
    measure(disposition)
PYPROBE
# Pin the exact SIG_IGN transcript measured by the pinned 8.3
# probe, including its pre/post disposition and returned line.
grep -Fqx 'measurement_disposition=caller-handler' /tmp/readline_sigint.out
grep -Fqx 'measurement_disposition=default' /tmp/readline_sigint.out
grep -Fqx 'measurement_disposition=ignored' /tmp/readline_sigint.out
test "$(grep -Fxc 'observation_timeout=0' /tmp/readline_sigint.out)" -eq 2
grep -Fqx 'ignored_observation_timeout=0' /tmp/readline_sigint.out
grep -Fqx 'readline_expected=8.3 returncode=0 transcript_len=129 transcript_hex=736967696e745f646973706f736974696f6e3d63616c6c65722d68616e646c65720d0a726561646c696e655f72656c656173653d382e330d0a736967696e743e206162635e43580d0a726573756c745f6c656e3d34207369676e616c5f636f756e743d310d0a726573756c745f6865783d36313632363335380d0a646f6e650d0a' /tmp/readline_sigint.out
grep -Fqx 'readline_expected=8.3 returncode=-2 transcript_len=63 transcript_hex=736967696e745f646973706f736974696f6e3d64656661756c740d0a726561646c696e655f72656c656173653d382e330d0a736967696e743e206162635e43' /tmp/readline_sigint.out
grep -Fqx 'readline_expected=8.3 returncode=0 transcript_len=165 transcript_hex=7072655f736967696e745f69676e6f7265643d310d0a736967696e745f646973706f736974696f6e3d69676e6f7265640d0a726561646c696e655f72656c656173653d382e330d0a736967696e743e20616263580d0a726573756c745f6c656e3d34207369676e616c5f636f756e743d300d0a726573756c745f6865783d36313632363335380d0a706f73745f736967696e745f69676e6f7265643d310d0a646f6e650d0a' /tmp/readline_sigint.out
