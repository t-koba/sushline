#!/usr/bin/env python3
"""Check startup-exceeds-timeout-budget outcomes in GNU Readline 8.3-p6."""

import os
from pathlib import Path
import re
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

    def pump(deadline):
        while time.monotonic() < deadline:
            remaining = deadline - time.monotonic()
            if not select.select([master], [], [], remaining)[0]:
                return False
            chunk = os.read(master, 4096)
            if not chunk or len(output) + len(chunk) > OUTPUT_LIMIT:
                raise SystemExit("Missing or excessive timeout-budget probe output")
            output.extend(chunk)
            return True
        return False

    def expect(marker):
        deadline = time.monotonic() + STAGE_TIMEOUT
        while marker not in output:
            if time.monotonic() >= deadline or not pump(deadline):
                if marker not in output:
                    raise SystemExit(f"Timeout waiting for {marker!r}: {output!r}")

    def expect_elapsed_at_least(mode, minimum_ms):
        match = re.search(rb"\[preinput-" + str(mode).encode() + rb" ms=(\d+)", bytes(output))
        if not match or int(match.group(1)) < minimum_ms:
            raise SystemExit(f"Pre-input-{mode} elapsed below {minimum_ms}ms: {output!r}")

    def segment(start_marker, end_marker):
        start = output.find(start_marker)
        end = output.find(end_marker)
        if start < 0 or end < 0:
            raise SystemExit(f"Missing segment {start_marker!r}..{end_marker!r}: {output!r}")
        return bytes(output[start:end])

    try:
        # No setraw: Readline must prep the terminal itself, as in the other timeout probes.
        # Enqueue the ready-input line before the probe starts: terminal input
        # is then queued before the startup hook can return in every schedule.
        os.write(master, b"x\n")
        child = subprocess.Popen([probe, library], stdin=slave, stdout=slave, stderr=slave, env=env)
        try:
            expect(b"a> ")
            expect(b"[result-a=null]")
            expect_elapsed_at_least(0, 50)
            if b"[startup-ready=1]" not in segment(b"[startup-ready=", b"[result-a=null]"):
                raise SystemExit(f"Terminal input was not ready before the startup hook returned: {output!r}")
            if b"[timeout-fired" not in segment(b"[preinput-0", b"[result-a=null]"):
                raise SystemExit(f"Expected a timeout notification in the ready-input read: {output!r}")
            expect(b"a2> ")
            deadline = time.monotonic() + 1.0
            while b"[a2=" not in output and time.monotonic() < deadline:
                pump(deadline)
            if b"[a2=" not in output:
                os.write(master, b"\r")
                expect(b"[a2=]")
            elif b"[a2=x]" not in output and b"[a2=]" not in output:
                raise SystemExit(f"Unexpected leftover-read outcome: {output!r}")
            expect(b"b> ")
            expect(b"[result-b=x]")
            expect_elapsed_at_least(1, 50)
            if b"[timeout-fired" in segment(b"[preinput-1", b"[result-b=x]"):
                raise SystemExit(f"Startup-stuffed read fired the timeout hook: {output!r}")
            expect(b"c> ")
            expect(b"[result-c=x]")
            expect_elapsed_at_least(2, 50)
            if b"[timeout-fired" in segment(b"[preinput-2", b"[result-c=x]"):
                raise SystemExit(f"Pre-stuffed read fired the timeout hook: {output!r}")
            expect(b"[done]")
            if child.wait(timeout=STAGE_TIMEOUT):
                raise SystemExit(f"Timeout-budget probe failed: {output!r}")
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
        probe = Path(scratch) / "timeout-startup-budget"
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
