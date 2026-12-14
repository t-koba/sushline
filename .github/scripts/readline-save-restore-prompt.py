#!/usr/bin/env python3
"""Measure prompt save/restore from bound commands in pinned GNU Readline.

The default mode binds ^O/^N to save-and-replace and restore commands. The
bounded `startup` and `preinput` modes instead replace `old> ` with `new> `
and insert `ab` at point 1 from the same-named hook, without an explicit
redisplay, then restore the saved prompt from the first event-hook tick with
an explicit `rl_on_new_line` plus `rl_redisplay` before stuffing `X` and LF.
Startup renders `new> ab` before the first display; the pre-input replacement
alone waits for the next redraw, so the pinned run never shows `new> ` there.
Both modes restore `old> ab` from the event hook at point 1 and accept `aXb`.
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
import sys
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


def measure(probe, expected_library, env):
    master, slave = pty.openpty()
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        with selectors.DefaultSelector() as streams:
            child = subprocess.Popen(
                [probe], stdin=slave, stdout=slave, stderr=subprocess.PIPE, env=env,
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

            wait_until(lambda: b"old> " in terminal, "initial prompt")
            initial_prompt = bytes(terminal)
            save_start = len(terminal)
            feed(b"abc\x0f", "line and prompt-save command")
            wait_until(lambda: b"save_replace_called=1\n" in report, "prompt save callback")
            drain_quiet("prompt save redisplay")
            save_stage = bytes(terminal[save_start:])

            restore_start = len(terminal)
            feed(b"d\x0e", "continued input and prompt-restore command")
            wait_until(lambda: b"restore_callback_called=1\n" in report, "prompt restore callback")
            drain_quiet("prompt restore redisplay")
            restore_stage = bytes(terminal[restore_start:])

            final_start = len(terminal)
            feed(b"e\r", "continued input and acceptance")
            wait_until(lambda: b"accepted_hex=" in report, "line acceptance")
            child.wait(timeout=STAGE_TIMEOUT)
            drain_quiet("final redisplay")
            final_stage = bytes(terminal[final_start:])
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

    lines = bytes(report).splitlines()
    library_line = next((line for line in lines if line.startswith(b"library=")), None)
    require(library_line is not None, "The probe did not report its loaded library")
    loaded_library = Path(os.fsdecode(library_line.partition(b"=")[2])).resolve(strict=True)
    require(loaded_library == expected_library, "The probe did not load the pinned Readline library")
    require(b"save_called=1" in lines, "The prompt save call was not recorded")
    require(b"save_replace_called=1" in lines, "The prompt save callback was not recorded")
    require(b"restore_called=1" in lines, "The prompt restore call was not recorded")
    require(b"restore_callback_called=1" in lines, "The prompt restore callback was not recorded")

    return {
        "initial_prompt_hex": initial_prompt.hex(),
        "save_input_hex": b"abc\x0f".hex(),
        "save_stage_hex": save_stage.hex(),
        "new_prompt_visible": b"new> " in save_stage,
        "callback_line_before_save_hex": read_marker(bytes(report), "line_before_save_hex"),
        "callback_line_after_save_hex": read_marker(bytes(report), "line_after_save_hex"),
        "continued_input_hex": b"d\x0e".hex(),
        "restore_stage_hex": restore_stage.hex(),
        "restored_prompt_visible": b"old> " in restore_stage,
        "callback_line_before_restore_hex": read_marker(bytes(report), "line_before_restore_hex"),
        "callback_line_after_restore_hex": read_marker(bytes(report), "line_after_restore_hex"),
        "final_input_hex": b"e\r".hex(),
        "final_stage_hex": final_stage.hex(),
        "accepted_hex": read_marker(bytes(report), "accepted_hex"),
        "header_version": next(line.partition(b"=")[2].decode("ascii") for line in lines if line.startswith(b"header_version=")),
        "runtime_version": next(line.partition(b"=")[2].decode("ascii") for line in lines if line.startswith(b"runtime_version=")),
        "loaded_library_path_check": "exact-cache-realpath",
    }


def _run_setup_replace_capture(probe_argv, env, initial_marker):
    """Run one bounded startup/pre-input replacement probe and return raw captures.

    Only the shared PTY plumbing lives here: opening the PTY, collecting
    terminal/report bytes with bounded waits, and cleaning up a stalled child.
    The caller keeps its own report assertions so the startup and pre-input
    cases stay readable at their call sites. Stage boundaries are
    observational: the hook and event-hook markers both arrive without any
    host-fed trigger, so the contract assertions below run against the full
    terminal stream and the full report, whose byte order is deterministic.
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

            if initial_marker == b"new> ":
                wait_until(lambda: b"new> " in terminal, "replacement prompt")
            else:
                wait_until(lambda: b"old> " in terminal, "initial prompt")
            setup_stage = bytes(terminal)
            drain_quiet("replacement display")
            wait_until(lambda: b"restore_called=1\n" in report, "event restore")
            drain_quiet("event restore redisplay")
            wait_until(lambda: b"accepted_hex=" in report, "line acceptance")
            child.wait(timeout=STAGE_TIMEOUT)
            drain_quiet("final redisplay")
            full_terminal = bytes(terminal)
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
        "setup_stage": setup_stage,
        "event_stage": full_terminal[len(setup_stage):],
        "full_terminal": full_terminal,
        "report": bytes(report),
    }


def measure_setup_replace(probe, expected_library, env, mode):
    """Measure hook-time prompt replacement plus event-hook restoration."""
    require(mode in ("startup", "preinput"), f"Unknown setup replacement mode: {mode!r}")
    hook_marker = b"startup_hook_called=1" if mode == "startup" else b"pre_input_hook_called=1"
    initial_marker = b"new> " if mode == "startup" else b"old> "
    capture = _run_setup_replace_capture([probe, mode], env, initial_marker)
    report = capture["report"]
    setup_stage = capture["setup_stage"]
    event_stage = capture["event_stage"]
    full_terminal = capture["full_terminal"]

    lines = report.splitlines()
    library_line = next((line for line in lines if line.startswith(b"library=")), None)
    require(library_line is not None, "The probe did not report its loaded library")
    loaded_library = Path(os.fsdecode(library_line.partition(b"=")[2])).resolve(strict=True)
    require(loaded_library == expected_library, "The probe did not load the pinned Readline library")
    require(hook_marker in lines, "The hook-time prompt replacement was not recorded")
    require(b"restore_called=1" in lines, "The event-hook prompt restore was not recorded")

    # Record the GNU redisplay and accepted line before asserting the contract.
    recorded = {
        f"{mode}_setup_stage_hex": setup_stage.hex(),
        f"{mode}_new_prompt_visible": b"new> " in full_terminal,
        f"{mode}_new_line_rendered": b"new> ab" in full_terminal,
        f"{mode}_event_stage_hex": event_stage.hex(),
        f"{mode}_restored_line_rendered": b"old> ab" in full_terminal,
        f"{mode}_point_after_setup": read_point(report, "point_after_setup"),
        f"{mode}_event_point_before": read_point(report, "event_point_before"),
        f"{mode}_event_point_after": read_point(report, "event_point_after"),
        f"{mode}_accepted_hex": read_marker(report, "accepted_hex"),
    }
    # Emit the observed GNU redisplay and accepted line before the contract
    # assertions so a failing oracle run still exposes them in CI logs.
    print(json.dumps(recorded, sort_keys=True), flush=True)
    if mode == "startup":
        require(recorded[f"{mode}_new_prompt_visible"], "Startup must render the replacement prompt")
        require(recorded[f"{mode}_new_line_rendered"], "Startup must render the replacement line")
        require(
            full_terminal.find(b"new> ") < full_terminal.find(b"old> ab"),
            "Startup must render the replacement before the event-hook restore",
        )
    else:
        require(not recorded[f"{mode}_new_prompt_visible"], "Pre-input must not redraw the replacement prompt alone")
        require(not recorded[f"{mode}_new_line_rendered"], "Pre-input must not render the replacement line alone")
    require(recorded[f"{mode}_restored_line_rendered"], "The event hook must restore the saved prompt and line")
    require(b"old> " in setup_stage + event_stage, "The event hook must restore the saved prompt")
    require(recorded[f"{mode}_point_after_setup"] == 1, "Hook-time setup must leave point 1")
    require(recorded[f"{mode}_event_point_before"] == 1, "The event hook must run at point 1")
    require(recorded[f"{mode}_event_point_after"] == 1, "The event-hook restore must leave point 1")
    require(recorded[f"{mode}_accepted_hex"] == "615862", "Acceptance must keep the mid-line-inserted line")
    recorded[f"{mode}_hook_called"] = True
    recorded[f"{mode}_restored_prompt_visible"] = b"old> " in event_stage or b"old> ab" in setup_stage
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

    only = os.environ.get("READLINE_PROBE_MODE") or (sys.argv[1] if len(sys.argv) > 1 else None)
    require(only in (None, "default", "startup", "preinput"), f"Unknown probe mode: {only!r}")

    with tempfile.TemporaryDirectory() as scratch:
        scratch_path = Path(scratch)
        probe = scratch_path / "readline-save-restore-prompt"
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
        result = {}
        if only in (None, "default"):
            result.update(measure(probe, library.resolve(strict=True), env))
        if only in (None, "startup"):
            result.update(measure_setup_replace(probe, library.resolve(strict=True), env, "startup"))
        if only in (None, "preinput"):
            result.update(measure_setup_replace(probe, library.resolve(strict=True), env, "preinput"))

    result.update({
        "readline_release": "8.3",
        "readline_patchlevel": 6,
        "readline_source_sha256": READLINE_SOURCE_SHA256,
        "readline_configuration": "configure-accepted-v1 --with-shared-termcap-library",
    })
    serialized = json.dumps(result, sort_keys=True, separators=(",", ":"))
    output = Path(os.environ.get("RUNNER_TEMP", tempfile.gettempdir())) / "readline_save_restore_prompt.json"
    output.write_text(serialized + "\n", encoding="ascii")
    print(serialized)
    print(f"report_path={output}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline prompt probe: {error}") from None
