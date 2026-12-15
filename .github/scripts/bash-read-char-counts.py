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

# LC_ALL=C.UTF-8, TERM=xterm, INPUTRC=/dev/null as in the recorded observation.
SCRIPT = (
    "printf '[stage-e-n]'; IFS= read -r -e -n 2 v; printf '[e-n=%s]' \"$v\"; "
    "printf '[stage-e-N]'; IFS= read -r -e -N 2 v; printf '[e-N=%s]' \"$v\"; "
    "printf '[stage-n]'; IFS= read -r -n 2 v; printf '[n=%s]' \"$v\"; "
    "printf '[stage-N]'; IFS= read -r -N 2 v; printf '[N=%s]' \"$v\"; "
    "printf '[stage-e-n-a]'; IFS= read -r -e -n 2 v; printf '[e-n-a=%s]' \"$v\"; "
    "printf '[stage-e-N-a]'; IFS= read -r -e -N 2 v; printf '[e-N-a=%s]' \"$v\"; "
    "printf '[stage-n-a]'; IFS= read -r -n 2 v; printf '[n-a=%s]' \"$v\"; "
    "printf '[stage-N-a]'; IFS= read -r -N 2 v; printf '[N-a=%s]' \"$v\"; "
    "printf '[done]'"
)

A_HIRAGANA = "あ".encode()
I_HIRAGANA = "い".encode()
PREFIX = A_HIRAGANA[:2]  # e381


def measure(bash, env):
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

    def expect_absent(marker):
        deadline = time.monotonic() + WAIT_WINDOW
        while time.monotonic() < deadline:
            pump(deadline)
        if marker in output:
            raise SystemExit(f"Read returned before the second character: {output!r}")

    def stage(name, first, second, waited):
        expect(f"[stage-{name}]".encode())
        os.write(master, first)
        if waited:
            expect_absent(f"[{name}=".encode())
            os.write(master, second)
        expect(b"[" + name.encode() + b"=")

    try:
        child = subprocess.Popen(
            [str(bash), "--norc", "-c", SCRIPT], stdin=slave, stdout=slave, stderr=slave, env=env
        )
        try:
            # With -e, Readline's bytewise cutoff returns after two bytes of あ.
            stage("e-n", A_HIRAGANA, None, waited=False)
            expect(b"[e-n=" + PREFIX + b"]")
            stage("e-N", A_HIRAGANA, None, waited=False)
            expect(b"[e-N=" + PREFIX + b"]")
            # Without -e, Bash counts characters and waits for a second scalar.
            stage("n", A_HIRAGANA, I_HIRAGANA, waited=True)
            expect(b"[n=" + A_HIRAGANA + I_HIRAGANA + b"]")
            stage("N", A_HIRAGANA, I_HIRAGANA, waited=True)
            expect(b"[N=" + A_HIRAGANA + I_HIRAGANA + b"]")
            # Every mode waits after one ASCII character.
            for name in ("e-n-a", "e-N-a", "n-a", "N-a"):
                stage(name, b"a", b"b", waited=True)
                expect(f"[{name}=ab]".encode())
            expect(b"[done]")
            if child.wait(timeout=STAGE_TIMEOUT):
                raise SystemExit(f"Bash read probe failed: {output!r}")
        finally:
            child.kill()
            child.wait(timeout=STAGE_TIMEOUT)
    finally:
        os.close(master)
        os.close(slave)
    print(f"Bash 5.3 pinned host read counts: {bytes(output)!r}")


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
