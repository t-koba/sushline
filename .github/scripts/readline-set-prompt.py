#!/usr/bin/env python3
"""Measure prompt replacement from a bound command in pinned GNU Readline.

The ordinary replacement changes plain `old> ` to `new> `. A bounded
zero-width case replaces SGR-only red `\x01\x1b[31m\x02` with SGR-only
green `\x01\x1b[32m\x02` (zero visible width, so point 0 is the
column-0 setup); the escape bytes share the raw prefix `\x01\x1b[3`.
A bounded mid-line case reuses the same red-to-green SGR replacement with
point moved to 2 (`abc` Ctrl-A Ctrl-F Ctrl-F) before the bound command.
No separate cursor-geometry measurement is claimed.
"""

import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import selectors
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


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def read_marker(report, name):
    prefix = name.encode("ascii") + b"="
    line = next((line for line in report.splitlines() if line.startswith(prefix)), None)
    require(line is not None, f"Missing {name} from probe report: {report!r}")
    value = line[len(prefix):]
    require(all(byte in b"0123456789abcdef" for byte in value), f"Malformed {name}: {value!r}")
    return value.decode("ascii")


def read_point(report, name):
    prefix = name.encode("ascii") + b"="
    line = next((line for line in report.splitlines() if line.startswith(prefix)), None)
    require(line is not None, f"Missing {name} from probe report: {report!r}")
    value = line[len(prefix):]
    require(len(value) > 0 and all(byte in b"0123456789" for byte in value), f"Malformed {name}: {value!r}")
    return int(value.decode("ascii"))


def _run_capture(probe_argv, env, initial_marker, change_input, continue_input):
    """Run one bounded PTY probe interaction and return the raw captures.

    Only the shared PTY plumbing lives here: opening the PTY, collecting
    terminal/report bytes with bounded waits, feeding staged input, and
    cleaning up a stalled child. Each caller passes its own probe
    arguments and stage bytes, and keeps its own report assertions so the
    ordinary and shared-prefix cases stay readable at their call sites.
    """
    master, slave = pty.openpty()
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        with selectors.DefaultSelector() as streams:
            child = subprocess.Popen(
                probe_argv, stdin=slave, stdout=slave, stderr=subprocess.PIPE, env=env,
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
                require(len(key.data) <= OUTPUT_LIMIT, "Excess prompt-probe output")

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

            def feed(data, stage):
                require(os.write(master, data) == len(data), f"Incomplete PTY input during {stage}")

            wait_until(lambda: initial_marker in terminal, "initial prompt")
            initial_prompt = bytes(terminal)
            change_start = len(terminal)
            feed(change_input, "line and prompt-change command")
            wait_until(lambda: b"prompt_callback_called=1\n" in report, "prompt replacement callback")
            drain_quiet("prompt replacement redisplay")
            replacement_stage = bytes(terminal[change_start:])

            continue_start = len(terminal)
            feed(continue_input, "continued input")
            wait_until(lambda: b"accepted_hex=" in report, "line acceptance")
            child.wait(timeout=STAGE_TIMEOUT)
            drain_quiet("final redisplay")
            continued_stage = bytes(terminal[continue_start:])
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

    return {
        "initial_prompt": initial_prompt,
        "replacement_stage": replacement_stage,
        "continued_stage": continued_stage,
        "report": bytes(report),
    }


def measure(probe, expected_library, env):
    capture = _run_capture([probe], env, b"old> ", b"abc\x0f", b"d\r")
    report = capture["report"]
    initial_prompt = capture["initial_prompt"]
    replacement_stage = capture["replacement_stage"]
    continued_stage = capture["continued_stage"]

    lines = report.splitlines()
    library_line = next((line for line in lines if line.startswith(b"library=")), None)
    require(library_line is not None, "The probe did not report its loaded library")
    loaded_library = Path(os.fsdecode(library_line.partition(b"=")[2])).resolve(strict=True)
    require(loaded_library == expected_library, "The probe did not load the pinned Readline library")
    require(b"prompt_callback_called=1" in lines, "The prompt replacement callback was not recorded")

    return {
        "initial_prompt_hex": initial_prompt.hex(),
        "change_input_hex": b"abc\x0f".hex(),
        "replacement_stage_hex": replacement_stage.hex(),
        "new_prompt_visible": b"new> " in replacement_stage,
        "callback_line_before_hex": read_marker(report, "line_before_prompt_hex"),
        "callback_line_after_hex": read_marker(report, "line_after_prompt_hex"),
        "callback_point_before": read_point(report, "point_before_prompt"),
        "callback_point_after": read_point(report, "point_after_prompt"),
        "continued_input_hex": b"d\r".hex(),
        "continued_stage_hex": continued_stage.hex(),
        "accepted_hex": read_marker(report, "accepted_hex"),
        "header_version": next(line.partition(b"=")[2].decode("ascii") for line in lines if line.startswith(b"header_version=")),
        "runtime_version": next(line.partition(b"=")[2].decode("ascii") for line in lines if line.startswith(b"runtime_version=")),
        "loaded_library_path_check": "exact-cache-realpath",
    }


def measure_shared_prefix(probe, expected_library, env):
    """Measure SGR-only prompt replacement at point 0 with a shared raw prefix."""
    capture = _run_capture(
        [probe, "shared-prefix"], env, b"\x1b[31m", b"abc\x01\x0f", b"d\r",
    )
    report = capture["report"]
    initial_prompt = capture["initial_prompt"]
    replacement_stage = capture["replacement_stage"]
    continued_stage = capture["continued_stage"]

    lines = report.splitlines()
    library_line = next((line for line in lines if line.startswith(b"library=")), None)
    require(library_line is not None, "The shared-prefix probe did not report its loaded library")
    loaded_library = Path(os.fsdecode(library_line.partition(b"=")[2])).resolve(strict=True)
    require(loaded_library == expected_library, "The shared-prefix probe did not load the pinned Readline library")
    require(b"prompt_callback_called=1" in lines, "The shared-prefix replacement callback was not recorded")

    # Record the GNU redisplay and accepted line before asserting the contract.
    recorded = {
        "shared_initial_prompt_hex": initial_prompt.hex(),
        "shared_change_input_hex": b"abc\x01\x0f".hex(),
        "shared_replacement_stage_hex": replacement_stage.hex(),
        "shared_new_prompt_visible": b"\x1b[32m" in replacement_stage,
        "shared_callback_line_before_hex": read_marker(report, "line_before_prompt_hex"),
        "shared_callback_line_after_hex": read_marker(report, "line_after_prompt_hex"),
        "shared_callback_point_before": read_point(report, "point_before_prompt"),
        "shared_callback_point_after": read_point(report, "point_after_prompt"),
        "shared_continued_input_hex": b"d\r".hex(),
        "shared_continued_stage_hex": continued_stage.hex(),
        "shared_accepted_hex": read_marker(report, "accepted_hex"),
        "shared_header_version": next(line.partition(b"=")[2].decode("ascii") for line in lines if line.startswith(b"header_version=")),
        "shared_runtime_version": next(line.partition(b"=")[2].decode("ascii") for line in lines if line.startswith(b"runtime_version=")),
    }
    # Emit the observed GNU redisplay and accepted line before the contract
    # assertions so a failing oracle run still exposes them in CI logs.
    print(json.dumps(recorded, sort_keys=True), flush=True)
    require(recorded["shared_new_prompt_visible"], "Shared-prefix replacement must redraw the full green SGR sequence")
    require(recorded["shared_callback_line_before_hex"] == "616263", "Shared-prefix replacement must preserve the line before")
    require(recorded["shared_callback_line_after_hex"] == "616263", "Shared-prefix replacement must preserve the line after")
    require(recorded["shared_callback_point_before"] == 0, "Shared-prefix replacement must run at point 0 before")
    require(recorded["shared_callback_point_after"] == 0, "Shared-prefix replacement must leave point 0 after")
    require(recorded["shared_accepted_hex"] == "64616263", "Shared-prefix acceptance must keep the start-inserted line")
    return recorded


def measure_shared_prefix_middle(probe, expected_library, env):
    """Measure SGR-only prompt replacement at point 2 with a shared raw prefix."""
    capture = _run_capture(
        [probe, "shared-prefix-middle"], env, b"\x1b[31m", b"abc\x01\x06\x06\x0f", b"X\r",
    )
    report = capture["report"]
    initial_prompt = capture["initial_prompt"]
    replacement_stage = capture["replacement_stage"]
    continued_stage = capture["continued_stage"]

    lines = report.splitlines()
    library_line = next((line for line in lines if line.startswith(b"library=")), None)
    require(library_line is not None, "The shared-prefix-middle probe did not report its loaded library")
    loaded_library = Path(os.fsdecode(library_line.partition(b"=")[2])).resolve(strict=True)
    require(loaded_library == expected_library, "The shared-prefix-middle probe did not load the pinned Readline library")
    require(b"prompt_callback_called=1" in lines, "The shared-prefix-middle replacement callback was not recorded")

    # Record the GNU redisplay and accepted line before asserting the contract.
    recorded = {
        "shared_middle_initial_prompt_hex": initial_prompt.hex(),
        "shared_middle_change_input_hex": b"abc\x01\x06\x06\x0f".hex(),
        "shared_middle_replacement_stage_hex": replacement_stage.hex(),
        "shared_middle_new_prompt_visible": b"\x1b[32m" in replacement_stage,
        "shared_middle_callback_line_before_hex": read_marker(report, "line_before_prompt_hex"),
        "shared_middle_callback_line_after_hex": read_marker(report, "line_after_prompt_hex"),
        "shared_middle_callback_point_before": read_point(report, "point_before_prompt"),
        "shared_middle_callback_point_after": read_point(report, "point_after_prompt"),
        "shared_middle_continued_input_hex": b"X\r".hex(),
        "shared_middle_continued_stage_hex": continued_stage.hex(),
        "shared_middle_accepted_hex": read_marker(report, "accepted_hex"),
        "shared_middle_header_version": next(line.partition(b"=")[2].decode("ascii") for line in lines if line.startswith(b"header_version=")),
        "shared_middle_runtime_version": next(line.partition(b"=")[2].decode("ascii") for line in lines if line.startswith(b"runtime_version=")),
    }
    # Emit the observed GNU redisplay and accepted line before the contract
    # assertions so a failing oracle run still exposes them in CI logs.
    print(json.dumps(recorded, sort_keys=True), flush=True)
    require(recorded["shared_middle_new_prompt_visible"], "Shared-prefix-middle replacement must redraw the full green SGR sequence")
    require(recorded["shared_middle_callback_line_before_hex"] == "616263", "Shared-prefix-middle replacement must preserve the line before")
    require(recorded["shared_middle_callback_line_after_hex"] == "616263", "Shared-prefix-middle replacement must preserve the line after")
    require(recorded["shared_middle_callback_point_before"] == 2, "Shared-prefix-middle replacement must run at point 2 before")
    require(recorded["shared_middle_callback_point_after"] == 2, "Shared-prefix-middle replacement must leave point 2 after")
    require(recorded["shared_middle_accepted_hex"] == "61625863", "Shared-prefix-middle acceptance must keep the mid-line-inserted line")
    return recorded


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
        scratch_path = Path(scratch)
        probe = scratch_path / "readline-set-prompt"
        inputrc = scratch_path / "inputrc"
        inputrc.write_text("set editing-mode emacs\nset enable-bracketed-paste off\n", encoding="ascii")
        env = {
            "PATH": os.defpath,
            "HOME": str(scratch_path),
            "LC_ALL": "C.UTF-8",
            "TERM": "xterm-256color",
            "INPUTRC": str(inputrc),
        }
        subprocess.run(
            [
                "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror",
                f"-I{include}", f"-Wl,-rpath,{library.parent}",
                Path(__file__).with_suffix(".c"), library, "-ldl", "-o", probe,
            ],
            check=True,
            timeout=15,
            env=env,
        )
        result = measure(probe, library.resolve(strict=True), env)
        result.update(measure_shared_prefix(probe, library.resolve(strict=True), env))
        result.update(measure_shared_prefix_middle(probe, library.resolve(strict=True), env))

    result.update({
        "readline_release": "8.3",
        "readline_patchlevel": 6,
        "readline_source_sha256": READLINE_SOURCE_SHA256,
        "readline_configuration": "configure-accepted-v1 --with-shared-termcap-library",
    })
    serialized = json.dumps(result, sort_keys=True, separators=(",", ":"))
    output = Path(os.environ.get("RUNNER_TEMP", tempfile.gettempdir())) / "readline_set_prompt.json"
    output.write_text(serialized + "\n", encoding="ascii")
    print(serialized)
    print(f"report_path={output}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline prompt probe: {error}") from None
