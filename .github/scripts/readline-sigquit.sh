#!/usr/bin/env bash
set -euo pipefail
ulimit -c 0
readline="$HOME/.cache/sushline/readline-oracle"
# Measurement-only direct-library probe, not a Bash, redisplay, or
# public-C-ABI claim: call readline() directly in a program linked
# to the exact pinned release. Each disposition runs in a fresh
# controlling-PTY child with core dumps disabled and bounded
# waits; the SIG_DFL child outcome is recorded while core dumps
# remain disabled. No Rust signal policy or
# compatibility assertion changes here; this records the report
# for inspection alongside the SIGINT/SIGWINCH probes.
cat > /tmp/readline_sigquit_probe.c <<'PROBE'
#include <stdio.h>
#include <readline/readline.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>

extern int rl_readline_version;
static volatile sig_atomic_t signal_count;
static int wrapper_observed;

static void application_sigquit(int signal_number) {
    if (signal_number == SIGQUIT)
        signal_count++;
}

static int observe_active_handler(void) {
    struct sigaction current;
    if (sigaction(SIGQUIT, NULL, &current) != 0) {
        perror("sigaction");
        exit(1);
    }
    wrapper_observed = current.sa_handler != application_sigquit &&
        current.sa_handler != SIG_DFL && current.sa_handler != SIG_IGN;
    fprintf(stderr, "active_quit_wrapper=%d\n", wrapper_observed);
    fprintf(stderr, "active_quit_ignored=%d\n",
            current.sa_handler == SIG_IGN);
    fprintf(stderr, "active_quit_default=%d\n",
            current.sa_handler == SIG_DFL);
    fprintf(stderr, "active_quit_application_handler=%d\n",
            current.sa_handler == application_sigquit);
    rl_event_hook = NULL;
    fprintf(stderr, "quit_hook_ready=1\n");
    fflush(stderr);
    return 0;
}

int main(void) {
    struct rlimit no_core;
    no_core.rlim_cur = 0;
    no_core.rlim_max = 0;
    if (setrlimit(RLIMIT_CORE, &no_core) != 0) {
        perror("setrlimit RLIMIT_CORE");
        return 1;
    }
    const char *disposition = getenv("SUSHLINE_SIGQUIT_DISPOSITION");
    if (disposition == NULL ||
        (strcmp(disposition, "caller-handler") != 0 &&
         strcmp(disposition, "default") != 0 &&
         strcmp(disposition, "ignored") != 0))
        return 2;
    if (strcmp(disposition, "caller-handler") == 0) {
        struct sigaction action;
        memset(&action, 0, sizeof action);
        action.sa_handler = application_sigquit;
        sigemptyset(&action.sa_mask);
        if (sigaction(SIGQUIT, &action, NULL) != 0)
            return 1;
    } else if (strcmp(disposition, "ignored") == 0) {
        struct sigaction action;
        memset(&action, 0, sizeof action);
        action.sa_handler = SIG_IGN;
        sigemptyset(&action.sa_mask);
        if (sigaction(SIGQUIT, &action, NULL) != 0)
            return 1;
        struct sigaction current;
        if (sigaction(SIGQUIT, NULL, &current) != 0)
            return 1;
        fprintf(stderr, "pre_sigquit_ignored=%d\n",
                current.sa_handler == SIG_IGN);
    }
    rl_event_hook = observe_active_handler;
    fprintf(stderr, "sigquit_disposition=%s\n", disposition);
    fprintf(stderr, "readline_release=%d.%d\n", rl_readline_version >> 8,
            rl_readline_version & 0xff);
    fflush(stderr);
    char *line = readline("quit> ");
    if (line == NULL) {
        fprintf(stderr, "result=null\nsignal_count=%d\n", (int)signal_count);
    } else {
        fprintf(stderr, "result=%s\n", line);
        fprintf(stderr, "result_len=%zu\nsignal_count=%d\n", strlen(line),
                (int)signal_count);
        fprintf(stderr, "result_hex=");
        for (const unsigned char *p = (const unsigned char *)line; *p; p++)
            fprintf(stderr, "%02x", *p);
        fprintf(stderr, "\n");
        free(line);
    }
    fprintf(stderr, "wrapper_observed=%d\n", wrapper_observed);
    {
        struct sigaction action;
        if (sigaction(SIGQUIT, NULL, &action) != 0)
            return 1;
        if (strcmp(disposition, "caller-handler") == 0) {
            fprintf(stderr, "post_quit_application_handler=%d\n",
                    action.sa_handler == application_sigquit);
        } else if (strcmp(disposition, "ignored") == 0) {
            fprintf(stderr, "post_sigquit_ignored=%d\n",
                    action.sa_handler == SIG_IGN);
        } else {
            fprintf(stderr, "post_sigquit_default=%d\n",
                    action.sa_handler == SIG_DFL);
        }
    }
    fprintf(stderr, "done\n");
    fflush(stderr);
    return 0;
}
PROBE
cc -o /tmp/readline_sigquit_probe /tmp/readline_sigquit_probe.c \
  -I"$readline/include" -L"$readline/lib" \
  -Wl,-rpath,"$readline/lib" -lreadline
# The probe has to load the pinned library, not the image's version.
loader_report=$(env -u SHELLOPTS ldd /tmp/readline_sigquit_probe)
echo "$loader_report"
readline_libraries=$(printf '%s\n' "$loader_report" | grep 'libreadline' || true)
if [ -z "$readline_libraries" ]; then
  echo "the SIGQUIT probe loaded no Readline library" >&2
  exit 1
fi
if printf '%s\n' "$readline_libraries" | grep -v -F "$readline/lib/" > /dev/null; then
  echo "the SIGQUIT probe loaded Readline outside the pinned prefix" >&2
  exit 1
fi
# Each disposition gets a fresh child with a controlling PTY and
# core dumps disabled. SIGQUIT is sent once the C hook reports
# the active handler and disables itself, before any PTY
# text; caller-handler/ignored cases then type a line after the
# signal so they can return, while the default case receives no
# completion input. Every read and wait is bounded and timed-out
# children are reaped. Pinned 8.3 outcome assertions below are
# limited to this direct-library measurement.
python3 - <<'PYPROBE' | tee /tmp/readline_sigquit.out
import os
import pty
import resource
import select
import signal
import time

probe = "/tmp/readline_sigquit_probe"
expected = os.environ["READLINE_ORACLE_VERSION"]

def measure(disposition):
    print(f"measurement_disposition={disposition}", flush=True)
    pid, master = pty.fork()
    if pid == 0:
        try:
            # Fail closed: never exec a signal target if core suppression fails.
            resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
            signal.signal(signal.SIGQUIT, signal.SIG_DFL)
            env = os.environ.copy()
            env["INPUTRC"] = "/dev/null"
            env["LC_ALL"] = "C"
            env["TERM"] = "dumb"
            env["SUSHLINE_SIGQUIT_DISPOSITION"] = disposition
            os.execve(probe, [probe], env)
        except Exception as error:
            os.write(2, f"probe child setup failed: {error}\n".encode())
        finally:
            os._exit(127)

    transcript = bytearray()
    status = None
    signal_sent = False
    hook_ready_seen = False
    input_sent = False
    input_write_count = None
    cleanup_kill_sent = False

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
            exited = poll_child() is not None
            ready, _, _ = select.select([master], [], [], min(0.05, remaining))
            if ready:
                try:
                    data = os.read(master, 4096)
                except OSError:
                    break
                if not data:
                    break
                transcript.extend(data)
            elif exited:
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
                # Also covers cleanup before the child's PTY session is ready.
                try:
                    os.kill(pid, signal.SIGKILL)
                    cleanup_kill_sent = True
                except ProcessLookupError:
                    pass
        if not wait_for_exit(2.0):
            raise RuntimeError(f"{disposition}: child not reaped after SIGKILL")

    try:
        # Direct-library sequencing: wait for the C hook to report the
        # active handler and disable itself, settle
        # briefly, then send SIGQUIT before any PTY text. A partial
        # line before the signal is not needed for this measurement.
        hook_ready_seen = read_until(b"quit_hook_ready=1\r\n", 3.0)
        if hook_ready_seen and poll_child() is None:
            time.sleep(0.2)
        if hook_ready_seen and poll_child() is None:
            try:
                os.kill(pid, signal.SIGQUIT)
                signal_sent = True
            except ProcessLookupError:
                pass
        if signal_sent and disposition != "default":
            # Settle briefly after the signal, then finish through normal
            # input rather than setting rl_done; signal_count is read on return.
            time.sleep(0.2)
            if poll_child() is None:
                try:
                    input_write_count = os.write(master, b"abc\r")
                    input_sent = input_write_count == len(b"abc\r")
                except OSError:
                    pass
        if disposition == "default":
            # Do not supply completion input: record this isolated child's status.
            exited = wait_for_exit(3.0)
        else:
            read_until(b"done\r\n", 3.0)
            exited = wait_for_exit(1.0)
        if not exited:
            kill_and_reap()
        # Drain bytes already written before exit, including the result fields.
        read_until(b"\x00", 0.2)
        returncode = os.waitstatus_to_exitcode(status)
        # A child can exit on SIGQUIT between the deadline and the cleanup
        # signal. Classify its actual wait status, not merely an expired wait.
        observation_timeout = cleanup_kill_sent and returncode == -signal.SIGKILL
        print(f"wrapper_marker_seen={int(b'active_quit_wrapper=1' in transcript)}")
        print(f"hook_ready_seen={int(hook_ready_seen)}")
        print(f"sigquit_sent={int(signal_sent)}")
        print(f"followup_input_sent={int(input_sent)}")
        write_count = input_write_count if input_write_count is not None else "failed"
        print(f"followup_input_write_count={write_count}")
        print(f"cleanup_kill_sent={int(cleanup_kill_sent)}")
        print(f"observation_timeout={int(observation_timeout)}")
        # Keep the C measurements readable beside the raw PTY bytes.
        for field in (
            "readline_release",
            "active_quit_wrapper",
            "active_quit_ignored",
            "active_quit_default",
            "active_quit_application_handler",
            "result",
            "result_len",
            "result_hex",
            "signal_count",
            "wrapper_observed",
            "post_quit_application_handler",
            "post_sigquit_ignored",
            "post_sigquit_default",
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
              f"transcript_len={len(transcript)} transcript_hex={transcript.hex()}",
              flush=True)
        if f"readline_release={expected}\r\n".encode() not in transcript:
            raise SystemExit(f"{disposition}: expected pinned release {expected}")
        if not hook_ready_seen or not signal_sent:
            raise SystemExit(f"{disposition}: probe did not deliver SIGQUIT after hook readiness")
        # Two independent pinned 8.3 reports agree on these direct-library
        # outcomes. Keep every outcome assertion scoped to that release.
        if expected == "8.3":
            if cleanup_kill_sent or observation_timeout:
                raise SystemExit(f"{disposition}: observation timed out or needed cleanup kill")
            child_fields = {}
            for field in (
                "result",
                "result_len",
                "result_hex",
                "signal_count",
                "active_quit_wrapper",
                "active_quit_ignored",
                "active_quit_default",
                "active_quit_application_handler",
                "post_quit_application_handler",
                "post_sigquit_ignored",
                "post_sigquit_default",
            ):
                marker = field.encode("ascii") + b"="
                start = transcript.rfind(marker)
                end = transcript.find(b"\r\n", start) if start >= 0 else -1
                if end >= 0:
                    child_fields[f"child_{field}"] = transcript[
                        start + len(marker) : end
                    ].decode("ascii")
            if disposition == "caller-handler":
                checks = {
                    "returncode": (returncode, 0),
                    "followup_input_sent": (input_sent, True),
                    "child_result": (child_fields.get("child_result", "missing"), "abc"),
                    "child_result_len": (child_fields.get("child_result_len", "missing"), "3"),
                    "child_result_hex": (child_fields.get("child_result_hex", "missing"), "616263"),
                    "child_signal_count": (child_fields.get("child_signal_count", "missing"), "1"),
                    "child_active_quit_wrapper": (child_fields.get("child_active_quit_wrapper", "missing"), "1"),
                    "child_post_quit_application_handler": (child_fields.get("child_post_quit_application_handler", "missing"), "1"),
                }
            elif disposition == "default":
                checks = {
                    "returncode": (returncode, -signal.SIGQUIT),
                    "followup_input_sent": (input_sent, False),
                    "child_active_quit_wrapper": (child_fields.get("child_active_quit_wrapper", "missing"), "1"),
                }
            else:
                checks = {
                    "returncode": (returncode, 0),
                    "followup_input_sent": (input_sent, True),
                    "child_result": (child_fields.get("child_result", "missing"), "abc"),
                    "child_result_len": (child_fields.get("child_result_len", "missing"), "3"),
                    "child_result_hex": (child_fields.get("child_result_hex", "missing"), "616263"),
                    "child_signal_count": (child_fields.get("child_signal_count", "missing"), "0"),
                    "child_active_quit_wrapper": (child_fields.get("child_active_quit_wrapper", "missing"), "0"),
                    "child_active_quit_ignored": (child_fields.get("child_active_quit_ignored", "missing"), "1"),
                    "child_post_sigquit_ignored": (child_fields.get("child_post_sigquit_ignored", "missing"), "1"),
                }
            for name, (actual, wanted) in checks.items():
                if actual != wanted:
                    raise SystemExit(
                        f"{disposition}: {name}={actual!r}, expected {wanted!r}"
                    )
    finally:
        try:
            if poll_child() is None:
                kill_and_reap()
        finally:
            os.close(master)

for disposition in ("caller-handler", "default", "ignored"):
    measure(disposition)
PYPROBE
# The report records the release identity and the Python probe above
# checks only the independently measured pinned-8.3 outcomes.
grep -Fqx "child_readline_release=$READLINE_ORACLE_VERSION" /tmp/readline_sigquit.out
