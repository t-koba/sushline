#!/usr/bin/env python3
"""Check in-read rl_set_screen_size resizing against GNU Readline 8.3-p6."""

import fcntl
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import tempfile
import termios
import time


SOURCE = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10
OUTPUT_LIMIT = 16384
# A resize without a forced update must not repaint: any terminal bytes after
# the resize-only diagnostic and before further input fail the probe. The
# repaint, if any, is synchronous with command dispatch, so one quiet second
# is ample on a loaded runner.
RESIZE_ONLY_QUIET_TIMEOUT = 1.0


def measure(probe, library, env):
    master, slave = pty.openpty()
    output = bytearray()

    def expect_new(marker, base):
        # Search from base first so bytes already buffered in an earlier
        # chunk are never excluded from a later assertion.
        deadline = time.monotonic() + STAGE_TIMEOUT
        while marker not in bytes(output[base:]):
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([master], [], [], remaining)[0]:
                raise SystemExit(f"Timeout waiting for {marker!r}: {output!r}")
            chunk = os.read(master, 4096)
            if not chunk or len(output) + len(chunk) > OUTPUT_LIMIT:
                raise SystemExit("Missing or excessive set-screen-size probe output")
            output.extend(chunk)
        return output.find(marker, base) + len(marker)

    try:
        # No setraw: Readline must prep the terminal itself, as in the
        # ding/undo probe. The driver fixes the PTY size to 24x80 so the
        # in-read resize starts from a known size.
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        child = subprocess.Popen([probe, library], stdin=slave, stdout=slave, stderr=slave, env=env)
        try:
            # Resize-only stage: the bound command records 9x17 with no
            # forced update, so the getter reports the new size while the
            # terminal shows nothing new before further input. Each stage
            # anchors its search at the end of the previous marker, so a
            # prompt or repaint coalesced into the same PTY chunk as its
            # marker is found in the already-buffered bytes.
            initial_prompt_end = expect_new(b"s> ", 0)
            os.write(master, b"ab\x06")
            resize_base = expect_new(b"[resize-only before=24x80 after=9x17]", initial_prompt_end)
            # resize_base is the offset just after the diagnostic marker.
            # Anything coalesced with the diagnostic chunk is repaint.
            if bytes(output[resize_base:]):
                raise SystemExit(f"Resize-only repaint before further input: {bytes(output[resize_base:])!r}")
            deadline = time.monotonic() + RESIZE_ONLY_QUIET_TIMEOUT
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    break
                if not select.select([master], [], [], remaining)[0]:
                    break
                chunk = os.read(master, 4096)
                if not chunk or len(output) + len(chunk) > OUTPUT_LIMIT:
                    raise SystemExit("Missing or excessive set-screen-size probe output")
                output.extend(chunk)
                raise SystemExit(f"Resize-only repaint before further input: {bytes(output[resize_base:])!r}")
            os.write(master, b"cd\r")
            line1_end = expect_new(b"[line1=61626364]", resize_base)
            restored_end = expect_new(b"[restored=24x80]", line1_end)
            # The forced-update stage starts a new read at the restored size.
            # The prompt may already be buffered with the restored marker.
            prompt_end = expect_new(b"s> ", restored_end)
            os.write(master, b"ab\x07")
            repaint_base = expect_new(b"[resize before=24x80 after=9x17]", prompt_end)
            # The forced repaint after the resize re-emits prompt and draft.
            # This slice starts past the C diagnostic, so the diagnostic
            # itself cannot satisfy the repaint assertion.
            deadline = time.monotonic() + STAGE_TIMEOUT
            while b"s> ab" not in bytes(output[repaint_base:]):
                remaining = deadline - time.monotonic()
                if remaining <= 0 or not select.select([master], [], [], remaining)[0]:
                    raise SystemExit(f"Missing resize repaint: {output!r}")
                chunk = os.read(master, 4096)
                if not chunk or len(output) + len(chunk) > OUTPUT_LIMIT:
                    raise SystemExit("Missing or excessive set-screen-size probe output")
                output.extend(chunk)
            assert prompt_end <= repaint_base
            os.write(master, b"cd\r")
            line2_end = expect_new(b"[line2=61626364]", repaint_base)
            expect_new(b"[done]", line2_end)
            if child.wait(timeout=STAGE_TIMEOUT):
                raise SystemExit(f"Set-screen-size probe failed: {output!r}")
        finally:
            child.kill()
            child.wait(timeout=STAGE_TIMEOUT)
    finally:
        os.close(master)
        os.close(slave)
    print(f"Readline 8.3 (exact library realpath): {bytes(output)!r}")
    print("outcome=resized-only-without-redisplay-then-resized-9x17-redisplayed")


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
        probe = Path(scratch) / "set-screen-size"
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
