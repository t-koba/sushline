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

    def assert_quiet(base):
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
            raise SystemExit(f"Resize-only repaint before further input: {bytes(output[base:])!r}")

    try:
        # No setraw: Readline must prep the terminal itself, as in the
        # ding/undo probe. The driver fixes the PTY size to 24x80 so the
        # in-read resize starts from a known size.
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        child = subprocess.Popen([probe, library], stdin=slave, stdout=slave, stderr=slave, env=env)
        try:
            # Fits resize-only stage: the draft fits the new 9x17 size, so
            # the bound command records the size with no forced update and
            # the terminal shows nothing new before further input. The
            # draft echo is awaited as its own stage so the offset for the
            # resize assertion sits after the echo and before Ctrl-F: every
            # byte from that offset until the next input must be exactly the
            # diagnostic marker, including any bytes a repaint inside
            # rl_set_screen_size would emit before the diagnostic.
            initial_prompt_end = expect_new(b"s> ", 0)
            os.write(master, b"ab")
            fits_base = expect_new(b"ab", initial_prompt_end)
            if bytes(output[fits_base:]):
                raise SystemExit(f"Unexpected bytes after fits draft echo: {bytes(output[fits_base:])!r}")
            os.write(master, b"\x06")
            fits_marker = b"[resize-only before=24x80 after=9x17]"
            fits_end = expect_new(fits_marker, fits_base)
            if bytes(output[fits_base:fits_end]) != fits_marker:
                raise SystemExit(f"Resize-only repaint before diagnostic: {bytes(output[fits_base:fits_end])!r}")
            if bytes(output[fits_end:]):
                raise SystemExit(f"Resize-only repaint before further input: {bytes(output[fits_end:])!r}")
            assert_quiet(fits_base)
            os.write(master, b"cd\r")
            line1_end = expect_new(b"[line1=61626364]", fits_base)
            restored_end = expect_new(b"[restored=24x80]", line1_end)
            # The wrapping resize-only stage starts a new read at the
            # restored size. The prompt may already be buffered with the
            # restored marker.
            prompt2_end = expect_new(b"s> ", restored_end)
            # Wrapping resize-only stage: the 20-character draft exceeds the
            # new 17-column width, so the normal post-command redisplay
            # emits its wrap adjustment after the diagnostic. That measured
            # adjustment (six backspaces plus the six overflowed cells) is
            # the only permitted output besides the marker: a full prompt
            # repaint would signal a forced update.
            wrap_prefix = b"abcdefghijklmnopqrst"
            os.write(master, wrap_prefix)
            wrap_base = expect_new(wrap_prefix, prompt2_end)
            if bytes(output[wrap_base:]):
                raise SystemExit(f"Unexpected bytes after wrap draft echo: {bytes(output[wrap_base:])!r}")
            os.write(master, b"\x06")
            wrap_marker_end = expect_new(fits_marker, wrap_base)
            if bytes(output[wrap_base:wrap_marker_end]) != fits_marker:
                raise SystemExit(f"Wrap resize-only repaint before diagnostic: {bytes(output[wrap_base:wrap_marker_end])!r}")
            # Plumbing-measured on GNU 8.2 (CI confirms on 8.3-p6): prompt
            # "s> " (3) plus 20 draft cells overflows 17 columns by 6, so
            # the redisplay backs up six cells and rewrites "opqrst".
            wrap_tail = b"\x08\x08\x08\x08\x08\x08opqrst"
            # Fail fast on a forced repaint: it re-emits the prompt instead
            # of (or after) the wrap adjustment, so waiting only for the
            # tail would idle until the stage timeout.
            deadline = time.monotonic() + STAGE_TIMEOUT
            wrap_end = None
            while wrap_end is None:
                view = bytes(output[wrap_marker_end:])
                tail_at = view.find(wrap_tail)
                prompt_at = view.find(b"s> ")
                if tail_at >= 0 and (prompt_at < 0 or tail_at < prompt_at):
                    wrap_end = wrap_marker_end + tail_at + len(wrap_tail)
                elif prompt_at >= 0:
                    raise SystemExit(f"Wrap resize-only forced repaint: {bytes(output[wrap_base:])!r}")
                else:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0 or not select.select([master], [], [], remaining)[0]:
                        raise SystemExit(f"Timeout waiting for {wrap_tail!r}: {output!r}")
                    chunk = os.read(master, 4096)
                    if not chunk or len(output) + len(chunk) > OUTPUT_LIMIT:
                        raise SystemExit("Missing or excessive set-screen-size probe output")
                    output.extend(chunk)
            if bytes(output[wrap_base:wrap_end]) != fits_marker + wrap_tail:
                raise SystemExit(f"Wrap resize-only unexpected bytes: {bytes(output[wrap_base:wrap_end])!r}")
            if bytes(output[wrap_end:]):
                raise SystemExit(f"Wrap resize-only repaint before further input: {bytes(output[wrap_end:])!r}")
            assert_quiet(wrap_base)
            os.write(master, b"uv\r")
            line2_end = expect_new(b"[line2=6162636465666768696a6b6c6d6e6f70717273747576]", wrap_base)
            restored2_end = expect_new(b"[restored2=24x80]", line2_end)
            # The forced-update stage starts a new read at the restored size.
            # The prompt may already be buffered with the restored marker.
            prompt_end = expect_new(b"s> ", restored2_end)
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
            line3_end = expect_new(b"[line3=61626364]", repaint_base)
            expect_new(b"[done]", line3_end)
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
