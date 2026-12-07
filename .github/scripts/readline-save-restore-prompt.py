#!/usr/bin/env python3
"""Measure prompt save/restore from bound commands in pinned GNU Readline."""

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
        result = measure(probe, library.resolve(strict=True), env)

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
