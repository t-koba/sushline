#!/usr/bin/env python3
"""Measure numeric-argument propagation with blocking GNU Readline on a PTY.

The fixture runs only against the pinned Readline 8.3 patch-level-6
oracle build. It binds application-defined commands, records the
dispatched ``count``, the invoking ``key``, and the ``rl_numeric_arg``
and ``rl_explicit_arg`` globals on a side channel, and drives each
scenario with bounded PTY input while asserting the accepted line is
unchanged. Scenarios cover an implicit key binding versus an explicit
``M-1`` prefix, prefix-sequence dispatch with ``M-1``, ``M-x``
(``execute-named-command``) with and without ``M-1``, a nested
application-command call through ``rl_named_function``, and an
application callback that calls ``rl_read_key`` so the globals can be
observed before and after its continuation.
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


STAGE_TIMEOUT = 5
OUTPUT_LIMIT = 8192

# Each entry is (PTY trigger, record line proving the dispatch, stage label).
# The trigger lengths are bounded single writes; every accepted line stays empty.
TRIGGERS = (
    (
        b"\x1d",
        b"record=single:count=1:key=29:numeric=1:explicit=0",
        "implicit single-key binding",
    ),
    (
        b"\x1b1\x1d",
        b"record=single:count=1:key=29:numeric=1:explicit=1",
        "explicit M-1 single-key binding",
    ),
    (
        b"\x18A",
        b"record=prefix:count=1:key=65:numeric=1:explicit=0",
        "implicit prefix-sequence binding",
    ),
    (
        b"\x1b1\x18A",
        b"record=prefix:count=1:key=65:numeric=1:explicit=1",
        "explicit M-1 prefix-sequence binding",
    ),
    (
        b"\x1bxprobe-single\r",
        b"record=single:count=1:key=120:numeric=1:explicit=0",
        "implicit execute-named-command",
    ),
    (
        b"\x1b1\x1bxprobe-single\r",
        b"record=single:count=1:key=120:numeric=1:explicit=1",
        "explicit M-1 execute-named-command",
    ),
    (
        b"\x1e",
        b"record=outer-after:count=1:key=30:numeric=1:explicit=0",
        "nested application-command call",
    ),
    (
        b"\x0fZ",
        b"record=readkey-after:count=1:key=90:numeric=1:explicit=0",
        "read-key continuation",
    ),
)

EXPECTED_BODY = (
    b"record=single:count=1:key=29:numeric=1:explicit=0",
    b"accepted=",
    b"record=single:count=1:key=29:numeric=1:explicit=1",
    b"accepted=",
    b"record=prefix:count=1:key=65:numeric=1:explicit=0",
    b"accepted=",
    b"record=prefix:count=1:key=65:numeric=1:explicit=1",
    b"accepted=",
    b"record=single:count=1:key=120:numeric=1:explicit=0",
    b"accepted=",
    b"record=single:count=1:key=120:numeric=1:explicit=1",
    b"accepted=",
    b"record=outer-before:count=1:key=30:numeric=1:explicit=0",
    b"record=inner:count=1:key=30:numeric=1:explicit=0",
    b"record=outer-after:count=1:key=30:numeric=1:explicit=0",
    b"accepted=",
    b"record=readkey-before:count=1:key=15:numeric=1:explicit=0",
    b"record=readkey-after:count=1:key=90:numeric=1:explicit=0",
    b"accepted=",
)

RECORD_PATTERN = re.compile(
    rb"record=(?:single|prefix|outer-before|inner|outer-after|readkey-before|readkey-after)"
    rb":count=(?:0|[1-9][0-9]*):key=(?:0|[1-9][0-9]*):numeric=(?:0|[1-9][0-9]*):explicit=[01]"
)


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

            for index, (trigger, record, stage) in enumerate(TRIGGERS):
                require(
                    os.write(master, trigger) == len(trigger),
                    f"Incomplete PTY input during {stage}",
                )
                read_stage(stage, record)
                if index == 0:
                    tag, _, loaded = bytes(report).partition(b"\n")[0].partition(b"=")
                    require(
                        tag == b"library" and loaded
                        and Path(os.fsdecode(loaded)).resolve(strict=True) == expected_library,
                        "The probe did not load the pinned Readline shared library",
                    )
                require(
                    os.write(master, b"\r") == 1,
                    f"Incomplete PTY input during accepting {stage}",
                )
                read_stage(f"accepting {stage}", b"accepted=")
            read_stage("probe exit")
            require(child.wait(timeout=STAGE_TIMEOUT) == 0, "Readline probe failed")
        finally:
            if child.poll() is None:
                child.kill()

    lines = bytes(report).split(b"\n")
    require(lines and lines[-1] == b"", "The probe report must end with a newline")
    require(lines[0].startswith(b"library="), "The probe report must start with the library")
    body = lines[1:-1]
    require(
        list(body) == list(EXPECTED_BODY),
        f"Unexpected numeric-argument records: {body!r}",
    )
    for line in body:
        if line.startswith(b"record="):
            require(RECORD_PATTERN.fullmatch(line), f"Malformed record: {line!r}")
        else:
            require(line == b"accepted=", f"Expected an unchanged accepted line: {line!r}")
    return b"\n".join(body).decode("ascii")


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
    print("Readline 8.3-p6: pinned linkage verified; numeric-argument dispatch recorded")
    print(report)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline numeric-argument probe: {error}") from None
