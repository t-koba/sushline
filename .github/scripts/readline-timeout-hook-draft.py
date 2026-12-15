#!/usr/bin/env python3
"""Check the read-deadline timeout hook draft outcome in GNU Readline 8.3-p6."""

import os
from pathlib import Path
import pty
import select
import subprocess
import tempfile
import time


SOURCE = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10
OUTPUT_LIMIT = 16384


def measure(probe, library, env):
    master, slave = pty.openpty()
    output = bytearray()

    def expect(marker):
        deadline = time.monotonic() + STAGE_TIMEOUT
        while marker not in output:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([master], [], [], remaining)[0]:
                raise SystemExit(f"Timeout waiting for {marker!r}: {output!r}")
            chunk = os.read(master, 4096)
            if not chunk or len(output) + len(chunk) > OUTPUT_LIMIT:
                raise SystemExit("Missing or excessive timeout-hook probe output")
            output.extend(chunk)

    try:
        # No setraw: Readline must prep the terminal itself for its own timeout handling
        # to match interactive use, as in the ding/undo probe.
        # Sampled before spawn: the child cannot start its deadline before this, so a
        # scheduler pause after prompt delivery cannot shrink the measured interval.
        spawned_at = time.monotonic()
        child = subprocess.Popen([probe, library], stdin=slave, stdout=slave, stderr=slave, env=env)
        try:
            expect(b"t> ")
            os.write(master, b"draft\x01\x06\x06\x06\x06")
            expect(b"[timeout-hook line=draft point=4 ins=1 line2=draf!t point2=5]")
            if time.monotonic() - spawned_at < 1.5:
                raise SystemExit(f"Timeout hook fired before the 2s deadline: {output!r}")
            expect(b"[result1=null]")
            expect(b"n> ")
            expect(b"[next line= point=0]")
            os.write(master, b"\r")
            expect(b"[line2=]")
            expect(b"[done]")
            if child.wait(timeout=STAGE_TIMEOUT):
                raise SystemExit(f"Timeout-hook probe failed: {output!r}")
        finally:
            child.kill()
            child.wait(timeout=STAGE_TIMEOUT)
    finally:
        os.close(master)
        os.close(slave)
    print(f"Readline 8.3 (exact library realpath): {bytes(output)!r}")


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
