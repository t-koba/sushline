#!/usr/bin/env python3
"""Check Bash read -n/-N counting against the pinned Bash 5.3.0 oracle host."""

import os
import pty
import select
import subprocess
import tempfile
import time
from pathlib import Path

OUTPUT_LIMIT = 65536
STAGE_TIMEOUT = 10
WAIT_WINDOW = 0.6

A_HIRAGANA = "あ".encode()
I_HIRAGANA = "い".encode()
PREFIX = A_HIRAGANA[:2]  # e381


def run_stage(bash, env, options, sends, waited):
    """Run one read in a fresh Bash process on a fresh PTY.

    A read that stops at the bytewise cutoff leaves the rest of the fed
    scalar in the terminal queue, so stages must not share a session.
    """
    script = (
        f"printf '[stage]'; IFS= read -r {options} v; "
        "printf '[result=%s]' \"$v\""
    )
    master, slave = pty.openpty()
    output = bytearray()

    def pump(deadline):
        while time.monotonic() < deadline:
            remaining = deadline - time.monotonic()
            if not select.select([master], [], [], remaining)[0]:
                return False
            chunk = os.read(master, 4096)
            if not chunk or len(output) + len(chunk) > OUTPUT_LIMIT:
                raise SystemExit("Missing or excessive bash-read probe output")
            output.extend(chunk)
            return True
        return False

    def expect(marker):
        deadline = time.monotonic() + STAGE_TIMEOUT
        while marker not in output:
            if time.monotonic() >= deadline or not pump(deadline):
                raise SystemExit(f"Timeout waiting for {marker!r}: {output!r}")

    try:
        child = subprocess.Popen(
            [str(bash), "--norc", "-c", script], stdin=slave, stdout=slave, stderr=slave, env=env
        )
        try:
            expect(b"[stage]")
            os.write(master, sends[0])
            if waited:
                deadline = time.monotonic() + WAIT_WINDOW
                while time.monotonic() < deadline:
                    pump(deadline)
                if b"[result=" in output:
                    raise SystemExit(f"Read {options} returned after one character: {output!r}")
                os.write(master, sends[1])
            expect(b"[result=")
            deadline = time.monotonic() + STAGE_TIMEOUT
            while output.find(b"]", output.index(b"[result=")) < 0:
                if time.monotonic() >= deadline or not pump(deadline):
                    raise SystemExit(f"Timeout waiting for the result value: {output!r}")
            segment = bytes(
                output[output.index(b"[result=") + len(b"[result="):output.index(b"]", output.index(b"[result="))]
            )
            if child.wait(timeout=STAGE_TIMEOUT):
                raise SystemExit(f"Bash read {options} failed: {output!r}")
            return segment
        finally:
            child.kill()
            child.wait(timeout=STAGE_TIMEOUT)
    finally:
        os.close(master)
        os.close(slave)


def measure(bash, env):
    observed = {}

    def check(name, options, sends, waited, expected):
        segment = run_stage(bash, env, options, sends, waited)
        observed[name] = segment
        if segment != expected:
            raise SystemExit(f"read {options}: expected {expected!r}, observed {segment!r}")

    # With -e, Readline's bytewise cutoff returns after two bytes of あ.
    check("e-n", "-e -n 2", [A_HIRAGANA], waited=False, expected=PREFIX)
    check("e-N", "-e -N 2", [A_HIRAGANA], waited=False, expected=PREFIX)
    # Without -e, Bash counts characters and waits for a second scalar.
    check("n", "-n 2", [A_HIRAGANA, I_HIRAGANA], waited=True, expected=A_HIRAGANA + I_HIRAGANA)
    check("N", "-N 2", [A_HIRAGANA, I_HIRAGANA], waited=True, expected=A_HIRAGANA + I_HIRAGANA)
    # Every mode waits after one ASCII character.
    for name, options in (
        ("e-n-a", "-e -n 2"),
        ("e-N-a", "-e -N 2"),
        ("n-a", "-n 2"),
        ("N-a", "-N 2"),
    ):
        check(name, options, [b"a", b"b"], waited=True, expected=b"ab")
    print(f"Bash 5.3 pinned host read counts: {observed!r}")


PINS = {
    "BASH_ORACLE_VERSION": "5.3",
    "BASH_ORACLE_SHA256": "0d5cd86965f869a26cf64f4b71be7b96f90a3ba8b3d74e27e8e9d9d5550f31ba",
    "READLINE_ORACLE_VERSION": "8.3",
    "READLINE_ORACLE_PATCHLEVEL": "6",
    "READLINE_ORACLE_SHA256": "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc",
    "READLINE_ORACLE_CONFIGURE_FLAGS": "--with-shared-termcap-library",
    "BASH_ORACLE_READLINE": "installed",
}


def main():
    bash = Path.home().resolve() / ".cache/sushline/bash-oracle/bin/bash"
    if not bash.is_file() or any(os.environ.get(key) != value for key, value in PINS.items()):
        raise SystemExit("Requires the pinned Bash 5.3.0 oracle host and configuration")
    with tempfile.TemporaryDirectory() as scratch:
        # LC_ALL=C.UTF-8, TERM=xterm, INPUTRC=/dev/null as in the recorded observation.
        env = dict(
            PATH=os.defpath,
            HOME=scratch,
            LC_ALL="C.UTF-8",
            TERM="xterm",
            INPUTRC="/dev/null",
        )
        measure(bash.resolve(strict=True), env)


if __name__ == "__main__":
    main()
