#!/usr/bin/env python3
"""Check the read-deadline timeout hook draft outcome in GNU Readline 8.3-p6.

The C probe reports hook timing and buffer snapshots on stderr while
readline's terminal stream (prompt, echo, redisplay) stays on the PTY. The
probe emits a fixed `[returned]` return marker on the PTY stream immediately
after the first readline returns, before the second readline starts. The
driver asserts the diagnostic markers on the stderr channel and asserts
independently on the PTY channel that the hook's `rl_insert_text("!")` edit
was redisplayed during the read: the terminal bytes `!t\\x08` must appear
after the typed `draft` echo with the matching occurrence ending before the
`[returned]` marker starts, and the next `n> ` prompt must follow the
marker. The pinned inputrc disables bracketed paste, so no bracketed-paste
boundary exists in pinned runs and the marker is the read-return boundary.
The diagnostic channel cannot satisfy the PTY assertion, and the marker must
never appear on the stderr channel.
"""

import errno
import os
from pathlib import Path
import pty
import re
import selectors
import subprocess
import tempfile
import time


SOURCE = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10
OUTPUT_LIMIT = 16384


def measure(probe, library, env):
    master, slave = pty.openpty()
    terminal, report = bytearray(), bytearray()
    try:
        # No setraw: Readline must prep the terminal itself for its own timeout handling
        # to match interactive use, as in the ding/undo probe. stderr rides a
        # separate pipe so diagnostics never mingle with the terminal stream.
        child = subprocess.Popen([probe, library], stdin=slave, stdout=slave, stderr=subprocess.PIPE, env=env)
        try:
            os.close(slave)
            slave = -1
            os.set_blocking(master, False)
            os.set_blocking(child.stderr.fileno(), False)
            with selectors.DefaultSelector() as streams:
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
                    if len(terminal) + len(report) > OUTPUT_LIMIT:
                        raise SystemExit("Missing or excessive timeout-hook probe output")

                def expect(marker, channel):
                    stream = terminal if channel == "terminal" else report
                    deadline = time.monotonic() + STAGE_TIMEOUT
                    while marker not in stream:
                        remaining = deadline - time.monotonic()
                        if remaining <= 0 or not streams.select(remaining):
                            raise SystemExit(
                                f"Timeout waiting for {marker!r} on {channel}: "
                                f"terminal={bytes(terminal)!r} report={bytes(report)!r}"
                            )
                        for key, _ in streams.select(0):
                            collect(key)

                expect(b"t> ", "terminal")
                os.write(master, b"draft\x01\x06\x06\x06\x06")
                expect(b"[timeout-hook ms=", "report")
                expect(b" line=draft point=4 ins=1 line2=draf!t point2=5]", "report")
                elapsed = re.search(rb"\[timeout-hook ms=(\d+)", bytes(report))
                if not elapsed or int(elapsed.group(1)) < 1500:
                    raise SystemExit(
                        f"Timeout hook fired before the 2s deadline: "
                        f"terminal={bytes(terminal)!r} report={bytes(report)!r}"
                    )
                expect(b"[result1=null]", "report")
                expect(b"[returned]", "terminal")
                expect(b"n> ", "terminal")
                if b"[returned]" in report:
                    raise SystemExit(
                        "Return marker leaked onto the diagnostics channel: "
                        f"terminal={bytes(terminal)!r} report={bytes(report)!r}"
                    )
                head = bytes(terminal).split(b"n> ", 1)[0]
                marker_at = head.find(b"[returned]")
                draft_at = head.find(b"draft")
                edit = b"!t\x08"
                edit_at = head.find(edit, draft_at + len(b"draft") if draft_at >= 0 else 0)
                if draft_at < 0 or edit_at < 0 or marker_at < 0:
                    raise SystemExit(
                        "Timeout-hook edit was not redisplayed before the next prompt: "
                        f"terminal={bytes(terminal)!r}"
                    )
                if edit_at + len(edit) > marker_at:
                    raise SystemExit(
                        "Timeout-hook edit landed after the first read returned: "
                        f"terminal={bytes(terminal)!r}"
                    )
                expect(b"[next line= point=0]", "report")
                os.write(master, b"\r")
                expect(b"[line2=]", "report")
                expect(b"[done]", "report")
                if child.wait(timeout=STAGE_TIMEOUT):
                    raise SystemExit(
                        f"Timeout-hook probe failed: terminal={bytes(terminal)!r} report={bytes(report)!r}"
                    )
        finally:
            if child.poll() is None:
                child.kill()
            child.wait(timeout=STAGE_TIMEOUT)
            if child.stderr is not None:
                child.stderr.close()
    finally:
        for fd in (master, slave):
            if fd >= 0:
                try:
                    os.close(fd)
                except OSError:
                    pass
    print(f"Readline 8.3 (exact library realpath): terminal={bytes(terminal)!r} report={bytes(report)!r}")


def main():
    prefix = Path.home().resolve() / ".cache/sushline/readline-oracle"
    include = prefix / "include"
    header = include / "readline/readline.h"
    library = prefix / "lib/libreadline.so"
    flags = "--with-shared-termcap-library"
    if not (
        os.environ.get("READLINE_ORACLE_VERSION") == "8.3"
        and os.environ.get("READLINE_ORACLE_PATCHLEVEL") == "6"
        and os.environ.get("READLINE_ORACLE_SHA256") == SOURCE
        and os.environ.get("READLINE_ORACLE_CONFIGURE_FLAGS") == flags
        and (prefix / "build-source").read_text().split()[:2] == ["8.3-p6", SOURCE]
        and (prefix / "build-configuration").read_text().split()
        == ["configure-accepted-v1", f"--prefix={prefix}", flags]
        and header.is_file() and header.resolve().is_relative_to(include)
        and library.is_file() and library.resolve().parent == library.parent
    ):
        raise SystemExit("Requires the pinned Readline 8.3-p6 cache and configuration")
    run_probe(include, library)


def run_probe(include, library):
    with tempfile.TemporaryDirectory() as scratch:
        probe = Path(scratch) / "timeout-hook-draft"
        inputrc = Path(scratch) / "inputrc"
        inputrc.write_text("set editing-mode emacs\nset enable-bracketed-paste off\n")
        env = dict(PATH=os.defpath, HOME=scratch, LC_ALL="C.UTF-8", TERM="xterm-256color", INPUTRC=str(inputrc))
        subprocess.run([
            "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror",
            f"-I{include}", f"-Wl,-rpath,{library.parent}",
            Path(__file__).with_suffix(".c"), library, "-ldl", "-o", probe,
        ], check=True, timeout=15, env=env)
        measure(probe, library.resolve(strict=True), env)


if __name__ == "__main__":
    main()
