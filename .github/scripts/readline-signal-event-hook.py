#!/usr/bin/env python3
"""Measure rl_signal_event_hook for controlled SIGWINCH and SIGINT on pinned Readline 8.3-p6.

Each signal runs in its own bounded PTY child process so prior handler state
cannot leak: the C probe tests exactly one signal per process (argv selects
SIGWINCH or SIGINT), installs a safe custom handler for that signal before
readline(), and records whether the library invokes the installed
rl_signal_event_hook. The C probe keeps signal-safe state in volatile
sig_atomic_t counters and emits all formatted output from normal event-loop
context (rl_event_hook) or after readline() returns.

The driver asserts only probe identity, completion, and pinned library
loading. Observed callback counts and delivered signal numbers are recorded
observations, not assertions; the requested signal identity is checked. No
redisplay, terminal-resize, Bash, or public-C-ABI claim is made here.
"""

import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import selectors
import signal
import struct
import subprocess
import tempfile
import termios
import time


READLINE_SOURCE_SHA256 = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10
OUTPUT_LIMIT = 8192
DRAIN_QUIET_SECONDS = 0.1
DRAIN_MAX_SECONDS = 1
SIGNALS_UNDER_TEST = ("SIGWINCH", "SIGINT")


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def markers(report, name):
    prefix = name.encode("ascii") + b"="
    return [line[len(prefix):] for line in report.splitlines() if line.startswith(prefix)]


def one_marker(report, name):
    values = markers(report, name)
    require(len(values) == 1, f"Expected one {name} marker, found {len(values)}")
    return values[0]


def decimal(value, name):
    require(value.isdigit(), f"Malformed {name}: {value!r}")
    return int(value.decode("ascii"))


def optional_decimal(report, name):
    values = markers(report, name)
    if not values:
        return None
    return decimal(values[-1], name)


def optional_hex(report, name):
    prefix = name.encode("ascii") + b"="
    line = next((line for line in report.splitlines() if line.startswith(prefix)), None)
    if line is None:
        return None
    value = line[len(prefix):]
    require(
        len(value) % 2 == 0 and all(byte in b"0123456789abcdef" for byte in value),
        f"Malformed {name}: {value!r}",
    )
    return value.decode("ascii")


def measure(probe, expected_library, env, signal_name="SIGWINCH"):
    require(signal_name in SIGNALS_UNDER_TEST, f"Unknown signal under test: {signal_name!r}")
    signum = getattr(signal, signal_name)
    master, slave = pty.openpty()
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        with selectors.DefaultSelector() as streams:
            child = subprocess.Popen(
                [probe, signal_name], stdin=slave, stdout=slave, stderr=subprocess.PIPE, env=env,
            )
            os.close(slave)
            slave = -1
            os.set_blocking(master, False)
            os.set_blocking(child.stderr.fileno(), False)
            terminal, report = bytearray(), bytearray()
            streams.register(master, selectors.EVENT_READ, terminal)
            streams.register(child.stderr, selectors.EVENT_READ, report)

            def collect(key):
                try:
                    chunk = os.read(key.fd, 4096)
                except BlockingIOError:
                    return
                except OSError as error:
                    if key.fd != master or error.errno != errno.EIO:
                        raise
                    chunk = b""  # Linux PTY hangup
                if not chunk:
                    try:
                        streams.unregister(key.fileobj)
                    except KeyError:
                        pass
                    return
                key.data.extend(chunk)
                require(len(key.data) <= OUTPUT_LIMIT, "Excess signal-event probe output")

            def wait_until(predicate, stage):
                deadline = time.monotonic() + STAGE_TIMEOUT
                while not predicate():
                    remaining = deadline - time.monotonic()
                    require(remaining > 0, f"Timed out during {stage}")
                    ready = streams.select(remaining)
                    require(ready, f"Timed out during {stage}")
                    for key, _ in ready:
                        collect(key)

            def drain_quiet(stage):
                deadline = time.monotonic() + DRAIN_MAX_SECONDS
                quiet_until = time.monotonic() + DRAIN_QUIET_SECONDS
                while streams.get_map() and time.monotonic() < deadline:
                    until = min(deadline, quiet_until)
                    ready = streams.select(max(0, until - time.monotonic()))
                    if not ready:
                        if time.monotonic() >= quiet_until:
                            break
                        continue
                    for key, _ in ready:
                        collect(key)
                    quiet_until = time.monotonic() + DRAIN_QUIET_SECONDS
                require(
                    len(terminal) <= OUTPUT_LIMIT and len(report) <= OUTPUT_LIMIT,
                    f"Excess output during {stage}",
                )

            wait_until(lambda: b"ready=1\n" in report and b"signal> " in terminal, "initial prompt")
            require(b"signal> " in terminal, "The signal-event probe did not display its prompt")
            os.kill(child.pid, signum)
            signal_sent = True
            wait_until(lambda: b"observed=1\n" in report, "signal observation")
            wait_until(lambda: b"done\n" in report, "line completion")
            child.wait(timeout=STAGE_TIMEOUT)
            drain_quiet("final redisplay")
            require(child.returncode == 0, f"Readline probe failed with status {child.returncode}")
    finally:
        # Popen's context manager waits before cleanup can kill a stalled child.
        if "child" in locals():
            if child.poll() is None:
                child.kill()
                child.wait()
            if child.stderr is not None:
                child.stderr.close()
        for fd in (master, slave):
            if fd >= 0:
                try:
                    os.close(fd)
                except OSError:
                    pass

    report_bytes = bytes(report)
    lines = report_bytes.splitlines()
    library_line = next((line for line in lines if line.startswith(b"library=")), None)
    require(library_line is not None, "The probe did not report its loaded library")
    loaded_library = Path(os.fsdecode(library_line.partition(b"=")[2])).resolve(strict=True)
    require(loaded_library == expected_library, "The probe did not load the pinned Readline library")
    header = one_marker(report_bytes, "header_version")
    runtime = one_marker(report_bytes, "runtime_version")
    require(header == b"0x0803", "The probe did not use Readline 8.3 headers")
    require(runtime == b"0x0803", "The probe did not use Readline 8.3 runtime")
    release = one_marker(report_bytes, "readline_release")
    require(release == b"8.3", "The probe did not report the pinned Readline release")
    tested = one_marker(report_bytes, "tested_signal")
    require(tested == signal_name.encode("ascii"), "The probe did not test the requested signal")
    tested_number = optional_decimal(report_bytes, "tested_signal_number")
    require(tested_number == int(signum), "The probe tested a different signal number")
    require(b"ready=1" in lines, "The probe did not reach its event loop")
    require(b"observed=1" in lines, f"The probe did not observe the controlled {signal_name}")
    require(b"done" in lines, "The probe did not complete its read")

    # Observations only: no callback-count or signal-number semantics asserted.
    return {
        "signal_name": signal_name,
        "signal_number_sent": int(signum),
        "signal_sent": signal_sent,
        "terminal_hex": bytes(terminal).hex(),
        "prompt_visible": b"signal> " in bytes(terminal),
        "tested_signal": tested.decode("ascii"),
        "tested_signal_number": tested_number,
        "observed_signal_count": optional_decimal(report_bytes, "observed_signal_count"),
        "observed_signal_number": optional_decimal(report_bytes, "observed_signal_number"),
        "observed_hook_count": optional_decimal(report_bytes, "observed_hook_count"),
        "observed_hook_signal": optional_decimal(report_bytes, "observed_hook_signal"),
        "final_signal_count": optional_decimal(report_bytes, "signal_count"),
        "final_signal_number": optional_decimal(report_bytes, "signal_number"),
        "final_hook_count": optional_decimal(report_bytes, "hook_count"),
        "final_hook_signal": optional_decimal(report_bytes, "hook_signal"),
        "result_hex": optional_hex(report_bytes, "result_hex"),
        "result_null": b"result_null=1" in lines,
        "header_version": header.decode("ascii"),
        "runtime_version": runtime.decode("ascii"),
        "loaded_library_path_check": "exact-cache-realpath",
    }


def main():
    require(
        os.environ.get("READLINE_ORACLE_VERSION") == "8.3"
        and os.environ.get("READLINE_ORACLE_PATCHLEVEL") == "6"
        and os.environ.get("READLINE_ORACLE_SHA256") == READLINE_SOURCE_SHA256,
        "Requires the pinned Readline 8.3-p6 source and exact SHA-256",
    )
    prefix = Path.home().resolve() / ".cache/sushline/readline-oracle"
    include = prefix / "include"
    header = include / "readline/readline.h"
    library = prefix / "lib/libreadline.so"
    source = (prefix / "build-source").read_text(encoding="ascii").split()
    require(
        header.is_file() and header.resolve().is_relative_to(include)
        and library.is_file() and library.resolve().parent == library.parent
        and len(source) >= 2 and source[0] == "8.3-p6" and source[1] == READLINE_SOURCE_SHA256,
        "The exact pinned Readline headers, source marker, and shared library are required",
    )
    configure = (prefix / "build-configuration").read_text(encoding="ascii").split()
    expected_configure = [
        "configure-accepted-v1", f"--prefix={prefix}",
        os.environ.get("READLINE_ORACLE_CONFIGURE_FLAGS", ""),
    ]
    require(configure == expected_configure, "The pinned Readline configuration marker does not match")

    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        probe = root / "readline-signal-event-hook"
        inputrc = root / "inputrc"
        inputrc.write_text("set editing-mode emacs\nset enable-bracketed-paste off\n", encoding="ascii")
        env = {
            "PATH": os.defpath,
            "HOME": str(root),
            "LC_ALL": "C.UTF-8",
            "TERM": "xterm-256color",
            "INPUTRC": str(inputrc),
        }
        subprocess.run(
            [
                "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror",
                f"-I{include}", f"-Wl,-rpath,{library.parent}",
                str(Path(__file__).with_suffix(".c")), str(library), "-ldl", "-o", str(probe),
            ],
            check=True,
            timeout=15,
            env=env,
        )
        # Separate bounded PTY children so prior handler state cannot leak.
        winch = measure(probe, library.resolve(strict=True), env, "SIGWINCH")
        sigint = measure(probe, library.resolve(strict=True), env, "SIGINT")
        result = {"SIGWINCH": winch, "SIGINT": sigint}

    result.update({
        "readline_release": "8.3",
        "readline_patchlevel": 6,
        "readline_source_sha256": READLINE_SOURCE_SHA256,
        "readline_configuration": "configure-accepted-v1 --with-shared-termcap-library",
    })
    serialized = json.dumps(result, sort_keys=True, separators=(",", ":"))
    output = Path(os.environ.get("RUNNER_TEMP", tempfile.gettempdir())) / "readline_signal_event_hook.json"
    output.write_text(serialized + "\n", encoding="ascii")
    print(serialized)
    print(f"report_path={output}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline signal-event probe: {error}") from None
