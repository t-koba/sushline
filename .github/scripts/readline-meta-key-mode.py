#!/usr/bin/env python3
"""Measure meta-key mode against Readline 8.3-p6 and Sushline.

The fixture runs only against the pinned Readline 8.3 patch-level-6 oracle
build. It compiles a temporary terminfo entry that inherits
``xterm-256color``, carries the ``km`` flag, and defines
``smm=\\E[?1034h`` and ``rmm=\\E[?1034l``, then verifies the compiled entry
with ``infocmp``. Each of the default, explicit-on, and explicit-off
``enable-meta-key`` inputrc settings drives one bounded PTY read of the ASCII
line ``probe`` after the ``META> `` prompt is ready, first with a C probe
linked against the pinned headers/library and then with the local
``sushline-harness`` under the same ``TERM``/``TERMINFO``/``INPUTRC``
settings. Keypad and bracketed paste stay off in every inputrc to isolate this
behavior.

The fixture asserts the pinned runtime/library identity and accepted-line
bytes (``probe`` / ``70726f6265`` / length 5). The measured GNU transcript is
exactly ``META> probe\r\n`` (``4d4554413e2070726f62650d0a``) for all three
settings, while Sushline must emit one ``smm``/``rmm`` pair for default and
explicit-on and none for explicit-off. This records the intentional difference
on this validated ``km``/``smm``/``rmm`` entry without claiming behavior for
other terminals or settings. Raw output/accepted bytes are printed as evidence.
"""

import errno
import fcntl
import os
from pathlib import Path
import pty
import re
import selectors
import shutil
import subprocess
import struct
import sys
import tempfile
import termios
import time


STAGE_TIMEOUT = 5
OUTPUT_LIMIT = 8192
TERM_NAME = "sushline-meta-test"
FED_LINE = b"probe\r"
EXPECTED_ACCEPTED = b"probe"
EXPECTED_ACCEPTED_HEX = EXPECTED_ACCEPTED.hex().encode("ascii")
EXPECTED_TERMINAL = b"META> probe\r\n"
EXPECTED_TERMINAL_HEX = "4d4554413e2070726f62650d0a"
META_MODE_SEQUENCES = (b"\x1b[?1034h", b"\x1b[?1034l")
PROMPT = b"META> "

CASES = ("default", "explicit-on", "explicit-off")

TERMINFO_SOURCE = (
    f"{TERM_NAME}|sushline meta-key measurement entry,\n"
    "\tuse=xterm-256color,\n"
    "\tkm,\n"
    "\tsmm=\\E[?1034h,\n"
    "\trmm=\\E[?1034l,\n"
)

BASE_INPUTRC = "set enable-bracketed-paste off\nset enable-keypad off\n"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def inputrc_text(case):
    require(case in CASES, f"Unknown meta-key case: {case!r}")
    if case == "default":
        return BASE_INPUTRC
    if case == "explicit-on":
        return BASE_INPUTRC + "set enable-meta-key on\n"
    return BASE_INPUTRC + "set enable-meta-key off\n"


def parse_gnu_report(report):
    """Split a GNU probe side-channel into (release, library, accepted)."""
    lines = bytes(report).split(b"\n")
    require(lines and lines[-1] == b"", "The GNU probe report must end with a newline")
    release = next(
        (line.partition(b"=")[2] for line in lines if line.startswith(b"readline_release=")),
        None,
    )
    loaded = next(
        (line.partition(b"=")[2] for line in lines if line.startswith(b"library=")),
        None,
    )
    accepted_hex = next(
        (line.partition(b"=")[2] for line in lines if line.startswith(b"accepted_hex=")),
        None,
    )
    accepted_length = next(
        (line.partition(b"=")[2] for line in lines if line.startswith(b"accepted_length=")),
        None,
    )
    require(
        release is not None and loaded and accepted_hex is not None and accepted_length is not None,
        f"Missing GNU probe report fields: {lines!r}",
    )
    require(
        re.fullmatch(rb"[0-9a-f]*", accepted_hex) and int(accepted_length) == len(bytes.fromhex(accepted_hex.decode("ascii"))),
        f"Inconsistent GNU accepted length and hex: {lines!r}",
    )
    return release, loaded, bytes.fromhex(accepted_hex.decode("ascii"))


def check_gnu_terminal(terminal, case):
    """Require the exact GNU PTY transcript for one meta-key case."""
    require(
        bytes(terminal) == EXPECTED_TERMINAL,
        f"Unexpected GNU terminal bytes [{case}]: {bytes(terminal)!r}",
    )
    return bytes(terminal)


def check_sushline_terminal(terminal, case):
    """Check capability-driven meta-mode transitions without pinning redraw bytes."""
    terminal = bytes(terminal)
    expected_count = 0 if case == "explicit-off" else 1
    for sequence in META_MODE_SEQUENCES:
        count = terminal.count(sequence)
        require(
            count == expected_count,
            f"Unexpected Sushline meta-mode sequence count [{case}]: "
            f"{sequence!r} count={count} expected={expected_count} in {terminal!r}",
        )
    return terminal


def parse_harness_accepted(terminal):
    """Return the accepted bytes from a harness PTY transcript."""
    marker = b"SUSHLINE_ACCEPTED:"
    start = bytes(terminal).rfind(marker)
    require(start >= 0, "Missing Sushline accepted-line marker on the PTY")
    end = bytes(terminal).find(b"\n", start)
    require(end >= 0, "Unterminated Sushline accepted line on the PTY")
    return bytes(terminal)[start + len(marker):end].removesuffix(b"\r")


def self_test_parsers():
    release, loaded, accepted = parse_gnu_report(
        b"library=/pinned/libreadline.so\nreadline_release=8.3\n"
        b"accepted_hex=70726f6265\naccepted_length=5\n"
    )
    require(release == b"8.3", "GNU release parser regression")
    require(loaded == b"/pinned/libreadline.so", "GNU library parser regression")
    require(accepted == b"probe", "GNU accepted-bytes parser regression")
    require(
        EXPECTED_TERMINAL == b"META> probe\r\n"
        and EXPECTED_TERMINAL.hex() == EXPECTED_TERMINAL_HEX
        and EXPECTED_TERMINAL_HEX == "4d4554413e2070726f62650d0a",
        "GNU terminal transcript regression",
    )
    for case in CASES:
        check_gnu_terminal(EXPECTED_TERMINAL, case)
        sushline_terminal = (
            b"\x1b[?1034hMETA> probe\r\n\x1b[?1034l"
            if case != "explicit-off"
            else b"META> probe\r\n"
        )
        check_sushline_terminal(sushline_terminal, case)
    for bad_terminal, case in (
        (b"META> probe\r\n", "default"),
        (b"\x1b[?1034hMETA> probe\r\n\x1b[?1034l", "explicit-off"),
    ):
        try:
            check_sushline_terminal(bad_terminal, case)
        except SystemExit:
            pass
        else:
            raise SystemExit(f"Sushline terminal check accepted wrong mode transitions: {bad_terminal!r}")
    for case, setting in (("default", None), ("explicit-on", "on"), ("explicit-off", "off")):
        text = inputrc_text(case)
        require("set enable-bracketed-paste off\n" in text, f"Missing bracketed-paste isolation: {case}")
        require("set enable-keypad off\n" in text, f"Missing keypad isolation: {case}")
        if setting is None:
            require("enable-meta-key" not in text, "Default case must not set enable-meta-key")
        else:
            require(f"set enable-meta-key {setting}\n" in text, f"Missing enable-meta-key {setting}: {case}")
    require("use=xterm-256color" in TERMINFO_SOURCE, "Terminfo source must inherit xterm-256color")
    for token in ("\tkm,", "\tsmm=\\E[?1034h,", "\trmm=\\E[?1034l,"):
        require(token in TERMINFO_SOURCE, f"Missing terminfo capability: {token.strip()!r}")
    require(
        parse_harness_accepted(b"\x1b[1GMETA> probe\r\nSUSHLINE_ACCEPTED:probe\n") == b"probe",
        "Harness accepted-line parser regression",
    )
    for bad_terminal in (
        b"META> probe\r\n\x1b[?1034h",
        b"\x1b[?1034hMETA> probe\r\n",
        b"META> probe\n",
        b"",
    ):
        try:
            check_gnu_terminal(bad_terminal, "default")
        except SystemExit:
            pass
        else:
            raise SystemExit(f"Terminal check accepted malformed transcript: {bad_terminal!r}")
    for bad in (
        b"library=/pinned/libreadline.so\nreadline_release=8.3\naccepted_hex=zz\naccepted_length=1\n",
        b"library=/pinned/libreadline.so\nreadline_release=8.3\naccepted_hex=70726f6265\naccepted_length=4\n",
        b"\x1b[1GMETA> probe\r\n",
    ):
        try:
            if bad.startswith(b"library="):
                parse_gnu_report(bad)
            else:
                parse_harness_accepted(bad)
        except SystemExit:
            pass
        else:
            raise SystemExit(f"Parser accepted malformed report: {bad!r}")


def build_terminfo(scratch):
    """Compile the temporary meta-key terminfo entry and verify it."""
    require(shutil.which("tic") is not None, "The tic compiler is required")
    require(shutil.which("infocmp") is not None, "The infocmp verifier is required")
    terminfo_dir = scratch / "terminfo"
    terminfo_dir.mkdir()
    source = scratch / "meta.src"
    source.write_text(TERMINFO_SOURCE, encoding="ascii")
    env = {"PATH": os.defpath, "LC_ALL": "C", "TERM": "dumb"}
    subprocess.run(
        ["tic", "-x", "-o", str(terminfo_dir), str(source)],
        check=True, timeout=15, env=env,
    )
    compiled = sorted(terminfo_dir.rglob("*"))
    require(compiled, "tic produced no compiled terminfo entry")
    check_env = {**env, "TERM": TERM_NAME, "TERMINFO": str(terminfo_dir)}
    entry = subprocess.run(
        ["infocmp", TERM_NAME],
        capture_output=True, timeout=10, env=check_env,
    )
    require(entry.returncode == 0, f"infocmp could not read the compiled entry: {entry.stderr!r}")
    require(len(entry.stdout) <= OUTPUT_LIMIT, "Unbounded infocmp output")
    require(
        re.search(rb"(?<![A-Za-z])km(?![A-Za-z])", entry.stdout) is not None
        and b"smm=\\E[?1034h" in entry.stdout
        and b"rmm=\\E[?1034l" in entry.stdout,
        f"Compiled entry lacks km/smm/rmm: {entry.stdout!r}",
    )
    print(f"terminfo_entry={TERM_NAME} verified: km present, smm=\\E[?1034h, rmm=\\E[?1034l")
    return terminfo_dir


def drive_once(argv, env, label, expect_gnu):
    """Wait for META> readiness, feed one bounded line, return outputs."""
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
    with (
        os.fdopen(master, "rb"),
        os.fdopen(slave, "rb") as terminal,
        selectors.DefaultSelector() as streams,
        subprocess.Popen(
            argv, stdin=terminal, stdout=terminal, stderr=subprocess.PIPE, env=env,
        ) as child,
    ):
        try:
            terminal.close()
            os.set_blocking(master, False)
            output, report = bytearray(), bytearray()
            streams.register(master, selectors.EVENT_READ, output)
            streams.register(child.stderr, selectors.EVENT_READ, report)

            def read_until(marker, channel, stage, timeout=STAGE_TIMEOUT):
                start = len(channel)
                deadline = time.monotonic() + timeout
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
                    window = bytes(channel[start:])
                    if marker in window or marker in bytes(channel):
                        return
                require(False, f"Probe closed its output before {stage}")

            read_until(PROMPT, output, f"{label} prompt readiness")
            require(
                os.write(master, FED_LINE) == len(FED_LINE),
                f"Incomplete PTY input during {label}",
            )
            require(child.wait(timeout=STAGE_TIMEOUT) == 0, f"{label} probe failed")
            # Drain any late PTY/report bytes after exit within one short bound.
            deadline = time.monotonic() + 1
            while streams.get_map() and time.monotonic() < deadline:
                for key, _ in streams.select(max(0, deadline - time.monotonic())):
                    try:
                        chunk = os.read(key.fd, 4096)
                    except OSError as error:
                        if key.fd != master or error.errno != errno.EIO:
                            raise
                        chunk = b""
                    if not chunk:
                        streams.unregister(key.fileobj)
                    else:
                        key.data.extend(chunk)
                    require(len(key.data) <= OUTPUT_LIMIT, f"Excess output during {label} drain")
            if expect_gnu:
                require(bytes(report), f"Missing GNU side-channel report during {label}")
            return bytes(output), bytes(report)
        finally:
            if child.poll() is None:
                child.kill()


def run(harness):
    self_test_parsers()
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
    require(
        (prefix / "build-source").read_text(encoding="ascii").partition(" ")[0] == "8.3-p6",
        "The pinned Readline build-source marker must identify 8.3-p6",
    )
    expected_library = library.resolve(strict=True)
    with tempfile.TemporaryDirectory() as scratch_name:
        scratch = Path(scratch_name)
        terminfo_dir = build_terminfo(scratch)
        probe = scratch / "probe"
        build_env = {"PATH": os.defpath, "LC_ALL": "C", "TERM": "dumb"}
        subprocess.run(
            [
                "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror", f"-I{include}",
                f"-Wl,-rpath,{library.parent}", Path(__file__).with_suffix(".c"), library,
                "-ldl", "-o", probe,
            ],
            check=True, timeout=15, env=build_env,
        )
        for case in CASES:
            inputrc = scratch / f"inputrc-{case}"
            inputrc.write_text(inputrc_text(case), encoding="ascii")
            env = {
                "PATH": os.defpath, "LC_ALL": "C", "TERM": TERM_NAME,
                "TERMINFO": str(terminfo_dir), "INPUTRC": str(inputrc),
            }
            terminal, report = drive_once([probe], env, f"GNU Readline [{case}]", True)
            check_gnu_terminal(terminal, case)
            release, loaded, accepted = parse_gnu_report(report)
            require(release == b"8.3", f"Unexpected GNU runtime version [{case}]: {release!r}")
            require(
                loaded and Path(os.fsdecode(loaded)).resolve(strict=True) == expected_library,
                f"The probe did not load the pinned Readline shared library [{case}]",
            )
            require(
                accepted == EXPECTED_ACCEPTED,
                f"Unexpected GNU accepted bytes [{case}]: {accepted!r}",
            )
            print(f"GNU Readline [{case}]: accepted_hex={accepted.hex()} accepted_length={len(accepted)}")
            print(f"GNU Readline [{case}]: terminal_bytes={terminal.hex()}")
            print(f"GNU Readline [{case}]: report={report!r}")
            harness_env = {
                **env,
                "SUSHLINE_PROMPT": "META> ",
                "SUSHLINE_INPUTRC_FILE": str(inputrc),
            }
            harness_terminal, harness_report = drive_once(
                [harness], harness_env, f"Sushline [{case}]", False
            )
            check_sushline_terminal(harness_terminal, case)
            harness_accepted = parse_harness_accepted(harness_terminal)
            require(
                harness_accepted == EXPECTED_ACCEPTED,
                f"Unexpected Sushline accepted bytes [{case}]: {harness_accepted!r}",
            )
            require(len(harness_report) <= OUTPUT_LIMIT, f"Unbounded Sushline report [{case}]")
            print(f"Sushline [{case}]: accepted_hex={harness_accepted.hex()} accepted_length={len(harness_accepted)}")
            print(f"Sushline [{case}]: terminal_bytes={harness_terminal.hex()}")
            print(f"Sushline [{case}]: report={harness_report!r}")
    print("Readline 8.3-p6: pinned linkage verified; GNU no-op and Sushline capability-driven meta-mode transitions recorded for default/on/off")


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["--self-test"]:
            self_test_parsers()
            print("meta-key-mode self-test: parsers verified")
        elif len(sys.argv) == 2:
            run(Path(sys.argv[1]).resolve(strict=True))
        else:
            raise SystemExit(f"Usage: {sys.argv[0]} <sushline-harness> | --self-test")
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline meta-key-mode probe: {error}") from None
