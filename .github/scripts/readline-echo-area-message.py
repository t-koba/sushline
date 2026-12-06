#!/usr/bin/env python3
"""Measure echo-area message display with blocking GNU Readline on a PTY.

Measurement-only first step: run against the pinned Readline 8.3
patch-level-6 oracle build, show ``P6_ECHO_AREA_MARKER`` via ``!``,
clear it via ``~``, accept the line, and record the terminal bytes plus
the accepted bytes. The probe asserts the runtime/library guards and
that the read returns; it does not assert message placement or clearing
yet.
"""

import errno
import fcntl
import os
from pathlib import Path
import pty
import re
import selectors
import struct
import subprocess
import tempfile
import termios
import time
import tty


STAGE_TIMEOUT = 10
OUTPUT_LIMIT = 8192
FEED = b"ab!c~d\r"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def measure(probe, expected_library, env):
    master, slave = pty.openpty()
    try:
        try:
            fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        except OSError as error:
            raise SystemExit(f"Could not size the PTY to 24x80: {error}") from None
        # Put the slave in raw mode before feeding input so the kernel
        # does not translate or buffer the probe bytes.
        try:
            tty.setraw(slave)
        except termios.error as error:
            raise SystemExit(f"Could not put the PTY in raw mode: {error}") from None
        with (
            selectors.DefaultSelector() as streams,
            subprocess.Popen(
                [probe], stdin=slave, stdout=slave, stderr=subprocess.PIPE, env=env,
            ) as child,
        ):
            # The child duplicated the slave onto stdin/stdout; close the
            # parent copy so the master observes hangup when the child exits.
            os.close(slave)
            slave = -1
            try:
                os.set_blocking(master, False)
                os.set_blocking(child.stderr.fileno(), False)
                output, report = bytearray(), bytearray()
                streams.register(master, selectors.EVENT_READ, output)
                streams.register(child.stderr, selectors.EVENT_READ, report)

                def read_until_accepted(stage):
                    # Only the accepted report arriving in this stage completes it.
                    deadline = time.monotonic() + STAGE_TIMEOUT
                    while streams.get_map():
                        remaining = deadline - time.monotonic()
                        require(remaining > 0, f"Timed out during {stage}")
                        ready = streams.select(remaining)
                        require(ready, f"Timed out during {stage}")
                        for key, _ in ready:
                            try:
                                chunk = os.read(key.fd, 4096)
                            except BlockingIOError:
                                continue
                            except OSError as error:
                                if key.fd != master or error.errno != errno.EIO:
                                    raise
                                chunk = b""  # Linux PTY hangup
                            if not chunk:
                                streams.unregister(key.fileobj)
                            key.data.extend(chunk)
                            require(len(key.data) <= OUTPUT_LIMIT, f"Excess output during {stage}")
                        if b"\naccepted=" in report:
                            return
                    require(b"\naccepted=" in report, f"Probe closed its output before {stage}")

                require(os.write(master, FEED) == len(FEED), "Incomplete PTY input")
                read_until_accepted("echo-area message observation")
                require(child.wait(timeout=STAGE_TIMEOUT) == 0, "Readline probe failed")
                # Drain any terminal bytes that arrived with the final
                # redisplay, bounded in both time and size.
                deadline = time.monotonic() + 1
                while streams.get_map() and time.monotonic() < deadline:
                    ready = streams.select(max(0, deadline - time.monotonic()))
                    if not ready:
                        break
                    for key, _ in ready:
                        try:
                            chunk = os.read(key.fd, 4096)
                        except BlockingIOError:
                            continue
                        except OSError as error:
                            if key.fd != master or error.errno != errno.EIO:
                                raise
                            chunk = b""
                        if not chunk:
                            try:
                                streams.unregister(key.fileobj)
                            except KeyError:
                                pass
                        else:
                            key.data.extend(chunk)
                        require(len(key.data) <= OUTPUT_LIMIT, "Excess output during drain")
            finally:
                if child.poll() is None:
                    child.kill()
    finally:
        for fd in (master, slave):
            if fd >= 0:
                try:
                    os.close(fd)
                except OSError:
                    pass

    lines = bytes(report).split(b"\n")
    require(lines and lines[-1] == b"", "The probe report must end with a newline")
    require(lines[0].startswith(b"library="), "The probe report must start with the library")
    tag, _, loaded = lines[0].partition(b"=")
    require(
        tag == b"library"
        and loaded
        and Path(os.fsdecode(loaded)).resolve(strict=True) == expected_library,
        "The probe did not load the pinned Readline shared library",
    )
    accepted = next(
        (line for line in lines[1:] if line.startswith(b"accepted=")),
        None,
    )
    require(accepted is not None, f"Missing accepted report: {bytes(report)!r}")
    accepted_hex = accepted.partition(b"=")[2]
    require(
        re.fullmatch(rb"[0-9a-f]*", accepted_hex) is not None,
        f"Malformed accepted report: {accepted!r}",
    )
    terminal = bytes(output)
    print(f"terminal_bytes={terminal!r}")
    print(f"terminal_hex={terminal.hex()}")
    print(f"accepted_hex={accepted_hex.decode('ascii')}")
    print(f"accepted_bytes={bytes.fromhex(accepted_hex.decode('ascii'))!r}")
    return terminal, bytes.fromhex(accepted_hex.decode("ascii"))


def main():
    require(
        os.environ.get("READLINE_ORACLE_VERSION") == "8.3"
        and os.environ.get("READLINE_ORACLE_PATCHLEVEL") == "6",
        "Requires READLINE_ORACLE_VERSION=8.3 and READLINE_ORACLE_PATCHLEVEL=6",
    )
    prefix = Path.home().resolve() / ".cache/sushline/readline-oracle"
    include = prefix / "include"
    header = include / "readline/readline.h"
    library = prefix / "lib/libreadline.so"
    require(
        header.is_file() and header.resolve().is_relative_to(include)
        and library.is_file() and library.resolve().parent == library.parent,
        "The pinned Readline headers and shared library are required",
    )
    # The ABI version does not encode the patch level; the CI installer checks
    # the pinned source digests and records the source identity after installing.
    require(
        (prefix / "build-source").read_text(encoding="ascii").partition(" ")[0] == "8.3-p6",
        "The pinned Readline build-source marker must identify 8.3-p6",
    )
    with tempfile.TemporaryDirectory() as scratch:
        probe = Path(scratch) / "probe"
        inputrc = Path(scratch) / "inputrc"
        inputrc.write_text("set editing-mode emacs\nset enable-bracketed-paste off\n", encoding="ascii")
        # Do not inherit compiler include overrides or dynamic loader overrides.
        env = {
            "PATH": os.defpath,
            "LC_ALL": "C.UTF-8",
            "TERM": "xterm-256color",
            "INPUTRC": str(inputrc),
        }
        subprocess.run(
            [
                "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror", f"-I{include}",
                f"-Wl,-rpath,{library.parent}", Path(__file__).with_suffix(".c"), library,
                "-ldl", "-o", probe,
            ],
            check=True, timeout=15, env=env,
        )
        terminal, accepted = measure(probe, library.resolve(strict=True), env)
    print("Readline 8.3-p6: pinned linkage verified; echo-area observation recorded")
    # Measurement-only: report the terminal and accepted bytes without
    # asserting message placement or clearing yet.
    print(f"echo-area observation: fed={FEED!r} accepted={accepted!r} terminal_bytes={len(terminal)}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline echo-area probe: {error}") from None
