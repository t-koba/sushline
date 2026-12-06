#!/usr/bin/env python3
"""Measure a custom redisplay callback with blocking GNU Readline on a PTY."""

import errno
import os
from pathlib import Path
import pty
import re
import selectors
import subprocess
import tempfile
import time


STAGE_TIMEOUT = 5
OUTPUT_LIMIT = 8192


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def measure(probe, expected_library, env):
    master, slave = pty.openpty()
    with (
        os.fdopen(master, "rb"),
        os.fdopen(slave, "rb") as terminal,
        selectors.DefaultSelector() as streams,
        subprocess.Popen(
            [probe], stdin=terminal, stdout=terminal, stderr=subprocess.PIPE, env=env,
        ) as child,
    ):
        try:
            terminal.close()
            os.set_blocking(master, False)
            output, report = bytearray(), bytearray()
            streams.register(master, selectors.EVENT_READ, output)
            streams.register(child.stderr, selectors.EVENT_READ, report)

            def read_stage(stage, target=None):
                # Only a complete record arriving in this stage can advance it.
                start = len(report)
                deadline = time.monotonic() + STAGE_TIMEOUT
                while streams.get_map():
                    remaining = deadline - time.monotonic()
                    require(remaining > 0, f"Timed out during {stage}")
                    ready = streams.select(remaining)
                    require(ready, f"Timed out during {stage}")
                    for key, _ in ready:
                        try:
                            chunk = os.read(key.fd, 4096)
                        except OSError as error:
                            if key.fd != master or error.errno != errno.EIO:
                                raise
                            chunk = b""  # Linux PTY hangup
                        if not chunk:
                            streams.unregister(key.fileobj)
                        key.data.extend(chunk)
                        require(len(key.data) <= OUTPUT_LIMIT, f"Excess output during {stage}")
                    if target is not None and b"\n" + target + b"\n" in report[max(0, start - 1):]:
                        return
                require(target is None, f"Probe closed its output before {stage}")

            read_stage("initial redisplay", b"redisplay=0:")
            tag, _, loaded = bytes(report).partition(b"\n")[0].partition(b"=")
            require(
                tag == b"library" and loaded
                and Path(os.fsdecode(loaded)).resolve(strict=True) == expected_library,
                "The probe did not load the pinned Readline shared library",
            )
            for keys, stage, target in (
                (b"abc", "typing abc", b"redisplay=3:616263"),
                (b"\x01", "moving point to the beginning", b"redisplay=0:616263"),
                (b"\r", "accepting the line", None),
            ):
                require(os.write(master, keys) == len(keys), f"Incomplete PTY input during {stage}")
                read_stage(stage, target)
            require(child.wait(timeout=STAGE_TIMEOUT) == 0, "Readline probe failed")
        finally:
            if child.poll() is None:
                child.kill()

    _, *callbacks, accepted, tail = bytes(report).split(b"\n")
    require(accepted == b"accepted=616263" and not tail, "Expected a final accepted line of abc")
    for callback in callbacks:
        match = re.fullmatch(rb"redisplay=(0|[1-9][0-9]*):((?:[0-9a-f]{2})*)", callback)
        require(match and int(match[1]) <= len(match[2]) // 2, f"Malformed callback: {callback!r}")
    require(b"REDISPLAY_DEFAULT_PROMPT>" not in output, "The default prompt appeared on the PTY")
    require(b"[CUSTOM_REDISPLAY]" in output, "Missing custom redisplay marker on the PTY")
    return b"\n".join([*callbacks, accepted]).decode("ascii")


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
        env = {"PATH": os.defpath, "LC_ALL": "C", "TERM": "dumb", "INPUTRC": str(inputrc)}
        subprocess.run(
            [
                "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror", f"-I{include}",
                f"-Wl,-rpath,{library.parent}", Path(__file__).with_suffix(".c"), library,
                "-ldl", "-o", probe,
            ],
            check=True, timeout=15, env=env,
        )
        report = measure(probe, library.resolve(strict=True), env)
    print("Readline 8.3-p6: pinned linkage verified; default prompt absent; custom marker present")
    print(report)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline redisplay probe: {error}") from None
