#!/usr/bin/env python3
"""Bounded meta-key gate measurement against Readline 8.3-p6 (GNU only).

This is a measurement-only oracle probe: it determines which gate makes GNU
Readline 8.3-p6 emit the terminal meta-mode sequences (smm=ESC[?1034h /
rmm=ESC[?1034l) for enable-meta-key. The printed
``meta_gate_case=...`` lines are the evidence; the script asserts only the
pinned runtime/library/source identity and the exact accepted-line bytes
(``probe`` / ``70726f6265`` / length 5), never the terminal transcripts.

The fixture runs only against the pinned Readline 8.3 patch-level-6 oracle
build. It compiles a temporary terminfo entry that inherits
``xterm-256color``, carries the ``km`` flag, and defines
``smm=\\E[?1034h`` and ``rmm=\\E[?1034l``, then verifies the compiled entry
with ``infocmp`` (including the inherited ``smkx=\\E[?1h`` /
``rmkx=\\E[?1l`` keypad strings provided via ``use=xterm-256color``). Each
case of the keypad/meta-key/locale matrix drives one bounded PTY read of the
ASCII line ``probe`` after the ``META> `` prompt is ready, using only the C
probe linked against the pinned headers/library (``readline-meta-key-gates.c``,
which activates the environment locale with ``setlocale(LC_ALL, "")`` — a C
process otherwise stays in the C locale regardless of LC_ALL — reports
library/release/codeset/accepted_hex on stderr, then calls
``readline("META> ")``). Each case asserts the active codeset matches its
requested locale (UTF-8 exactly for the C.UTF-8 cases). No sushline-harness runs
here. Keypad and bracketed paste are set explicitly in every inputrc; the
``keypad-on-meta-off-c`` case is the control separating keypad strings from
meta strings.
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
EXPECTED_ACCEPTED_HEX = "70726f6265"
PROMPT = b"META> "
SMM = b"\x1b[?1034h"
RMM = b"\x1b[?1034l"
SMKX = b"\x1b[?1h"
RMKX = b"\x1b[?1l"

CASES = (
    "keypad-on-meta-on-c",
    "keypad-on-meta-on-utf8",
    "keypad-off-meta-on-utf8",
    "keypad-on-meta-off-c",
)

CASE_SETTINGS = {
    "keypad-on-meta-on-c": ("on", "on", "C"),
    "keypad-on-meta-on-utf8": ("on", "on", "C.UTF-8"),
    "keypad-off-meta-on-utf8": ("off", "on", "C.UTF-8"),
    "keypad-on-meta-off-c": ("on", "off", "C"),
}

TERMINFO_SOURCE = (
    f"{TERM_NAME}|sushline meta-key measurement entry,\n"
    "\tuse=xterm-256color,\n"
    "\tkm,\n"
    "\tsmm=\\E[?1034h,\n"
    "\trmm=\\E[?1034l,\n"
)


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def inputrc_text(case):
    require(case in CASE_SETTINGS, f"Unknown meta-key gate case: {case!r}")
    keypad, meta, _locale = CASE_SETTINGS[case]
    return (
        "set enable-bracketed-paste off\n"
        f"set enable-keypad {keypad}\n"
        f"set enable-meta-key {meta}\n"
    )


def locale_for_case(case):
    require(case in CASE_SETTINGS, f"Unknown meta-key gate case: {case!r}")
    return CASE_SETTINGS[case][2]


def parse_gnu_report(report):
    """Split a GNU probe side-channel into (release, library, accepted, codeset)."""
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
    codeset = next(
        (line.partition(b"=")[2] for line in lines if line.startswith(b"codeset=")),
        None,
    )
    require(
        release is not None and loaded and accepted_hex is not None and accepted_length is not None
        and codeset,
        f"Missing GNU probe report fields: {lines!r}",
    )
    require(
        re.fullmatch(rb"[0-9a-f]*", accepted_hex) and int(accepted_length) == len(bytes.fromhex(accepted_hex.decode("ascii"))),
        f"Inconsistent GNU accepted length and hex: {lines!r}",
    )
    return release, loaded, bytes.fromhex(accepted_hex.decode("ascii")), codeset


def has_sequence(terminal, sequence):
    """Return 1 when the exact byte sequence occurs in the PTY output."""
    return 1 if bytes(sequence) in bytes(terminal) else 0


def presence_flags(terminal):
    """Return (has_smm, has_rmm, has_smkx, has_rmkx) as 0/1 integers."""
    terminal = bytes(terminal)
    return (
        has_sequence(terminal, SMM),
        has_sequence(terminal, RMM),
        has_sequence(terminal, SMKX),
        has_sequence(terminal, RMKX),
    )


def evidence_line(name, terminal, accepted, codeset):
    """Format the single per-case evidence line for this probe."""
    require(name in CASE_SETTINGS, f"Unknown meta-key gate case: {name!r}")
    terminal = bytes(terminal)
    require(bytes(accepted) == EXPECTED_ACCEPTED, f"Unexpected accepted bytes [{name}]: {bytes(accepted)!r}")
    utf8_locale = CASE_SETTINGS[name][2].endswith("UTF-8")
    require(
        (bytes(codeset) == b"UTF-8") == utf8_locale,
        f"Requested locale not active [{name}]: codeset={bytes(codeset)!r}",
    )
    has_smm, has_rmm, has_smkx, has_rmkx = presence_flags(terminal)
    return (
        f"meta_gate_case={name} gnu_terminal_hex={terminal.hex()} "
        f"has_smm={has_smm} has_rmm={has_rmm} "
        f"has_smkx={has_smkx} has_rmkx={has_rmkx} "
        f"accepted_hex={bytes(accepted).hex()} codeset={bytes(codeset).decode()}"
    )


def self_test_parsers():
    release, loaded, accepted, codeset = parse_gnu_report(
        b"library=/pinned/libreadline.so\nreadline_release=8.3\n"
        b"accepted_hex=70726f6265\naccepted_length=5\ncodeset=UTF-8\n"
    )
    require(codeset == b"UTF-8", "GNU codeset parser regression")
    require(release == b"8.3", "GNU release parser regression")
    require(loaded == b"/pinned/libreadline.so", "GNU library parser regression")
    require(accepted == b"probe", "GNU accepted-bytes parser regression")
    require(
        EXPECTED_ACCEPTED == b"probe"
        and EXPECTED_ACCEPTED.hex() == EXPECTED_ACCEPTED_HEX
        and EXPECTED_ACCEPTED_HEX == "70726f6265",
        "GNU accepted-bytes literal regression",
    )
    require(SMM == b"\x1b[?1034h", "smm literal regression")
    require(RMM == b"\x1b[?1034l", "rmm literal regression")
    require(SMKX == b"\x1b[?1h", "smkx literal regression")
    require(RMKX == b"\x1b[?1l", "rmkx literal regression")
    require(
        list(CASES)
        == [
            "keypad-on-meta-on-c",
            "keypad-on-meta-on-utf8",
            "keypad-off-meta-on-utf8",
            "keypad-on-meta-off-c",
        ],
        "Gate case matrix regression",
    )
    for name, (keypad, meta, locale) in {
        "keypad-on-meta-on-c": ("on", "on", "C"),
        "keypad-on-meta-on-utf8": ("on", "on", "C.UTF-8"),
        "keypad-off-meta-on-utf8": ("off", "on", "C.UTF-8"),
        "keypad-on-meta-off-c": ("on", "off", "C"),
    }.items():
        text = inputrc_text(name)
        require("set enable-bracketed-paste off\n" in text, f"Missing bracketed-paste isolation: {name}")
        require(f"set enable-keypad {keypad}\n" in text, f"Missing keypad setting {keypad}: {name}")
        require(f"set enable-meta-key {meta}\n" in text, f"Missing enable-meta-key {meta}: {name}")
        require(locale_for_case(name) == locale, f"Locale regression: {name}")
    try:
        inputrc_text("unknown-case")
    except SystemExit:
        pass
    else:
        raise SystemExit("inputrc_text accepted an unknown case")
    require("use=xterm-256color" in TERMINFO_SOURCE, "Terminfo source must inherit xterm-256color")
    for token in ("\tkm,", "\tsmm=\\E[?1034h,", "\trmm=\\E[?1034l,"):
        require(token in TERMINFO_SOURCE, f"Missing terminfo capability: {token.strip()!r}")
    # Presence detectors: pure substring checks over the full PTY output.
    require(presence_flags(b"") == (0, 0, 0, 0), "Presence detector regression on empty output")
    require(
        presence_flags(b"META> probe\r\n") == (0, 0, 0, 0),
        "Presence detector regression on a plain transcript",
    )
    require(
        presence_flags(SMM + b"META> probe\r\n" + RMM) == (1, 1, 0, 0),
        "Presence detector regression on meta-mode bytes",
    )
    require(
        presence_flags(SMKX + b"META> probe\r\n" + RMKX) == (0, 0, 1, 1),
        "Presence detector regression on keypad bytes",
    )
    require(
        presence_flags(SMM + SMKX + b"x" + RMM + RMKX) == (1, 1, 1, 1),
        "Presence detector regression on combined bytes",
    )
    require(has_sequence(b"a\x1b[?1034hb", SMM) == 1, "has_sequence substring regression")
    require(has_sequence(b"plain", SMM) == 0, "has_sequence absence regression")
    line = evidence_line("keypad-on-meta-on-c", b"META> probe\r\n", b"probe", b"ANSI_X3.4-1968")
    require(
        line == "meta_gate_case=keypad-on-meta-on-c gnu_terminal_hex=4d4554413e2070726f62650d0a "
        "has_smm=0 has_rmm=0 has_smkx=0 has_rmkx=0 accepted_hex=70726f6265 codeset=ANSI_X3.4-1968",
        f"Evidence line regression: {line!r}",
    )
    flagged = evidence_line("keypad-on-meta-off-c", SMM + SMKX + RMM + RMKX, b"probe", b"ANSI_X3.4-1968")
    require(
        re.fullmatch(
            rb"meta_gate_case=[a-z0-9-]+ gnu_terminal_hex=[0-9a-f]* "
            rb"has_smm=[01] has_rmm=[01] has_smkx=[01] has_rmkx=[01] "
            rb"accepted_hex=70726f6265 codeset=[A-Za-z0-9._-]+",
            flagged.encode("ascii"),
        )
        is not None,
        f"Evidence line shape regression: {flagged!r}",
    )
    require("has_smm=1 has_rmm=1 has_smkx=1 has_rmkx=1" in flagged, "Flagged evidence regression")
    try:
        evidence_line("keypad-on-meta-on-c", b"META> probe\r\n", b"other", b"ANSI_X3.4-1968")
    except SystemExit:
        pass
    else:
        raise SystemExit("evidence_line accepted unexpected accepted bytes")
    for bad in (
        b"library=/pinned/libreadline.so\nreadline_release=8.3\naccepted_hex=zz\naccepted_length=1\n",
        b"library=/pinned/libreadline.so\nreadline_release=8.3\naccepted_hex=70726f6265\naccepted_length=4\n",
        b"\x1b[1GMETA> probe\r\n",
    ):
        try:
            parse_gnu_report(bad)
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
    require(
        b"smkx=\\E[?1h" in entry.stdout and b"rmkx=\\E[?1l" in entry.stdout,
        f"Compiled entry lacks inherited smkx/rmkx: {entry.stdout!r}",
    )
    print(f"terminfo_entry={TERM_NAME} verified: km present, smm=\\E[?1034h, rmm=\\E[?1034l, smkx=\\E[?1h, rmkx=\\E[?1l")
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


def run():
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
        probe_source = Path(__file__).with_name("readline-meta-key-gates.c")
        require(probe_source.is_file(), f"The sibling C probe is required: {probe_source}")
        subprocess.run(
            [
                "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror", f"-I{include}",
                f"-Wl,-rpath,{library.parent}", probe_source, library,
                "-ldl", "-o", probe,
            ],
            check=True, timeout=15, env=build_env,
        )
        for case in CASES:
            inputrc = scratch / f"inputrc-{case}"
            inputrc.write_text(inputrc_text(case), encoding="ascii")
            env = {
                "PATH": os.defpath, "LC_ALL": locale_for_case(case), "TERM": TERM_NAME,
                "TERMINFO": str(terminfo_dir), "INPUTRC": str(inputrc),
            }
            terminal, report = drive_once([probe], env, f"GNU Readline [{case}]", True)
            release, loaded, accepted, codeset = parse_gnu_report(report)
            require(release == b"8.3", f"Unexpected GNU runtime version [{case}]: {release!r}")
            require(
                loaded and Path(os.fsdecode(loaded)).resolve(strict=True) == expected_library,
                f"The probe did not load the pinned Readline shared library [{case}]",
            )
            require(
                accepted == EXPECTED_ACCEPTED,
                f"Unexpected GNU accepted bytes [{case}]: {accepted!r}",
            )
            print(evidence_line(case, terminal, accepted, codeset))
    print("Readline 8.3-p6: pinned linkage verified; meta-key gate evidence recorded for four keypad/meta/locale cases")


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["--self-test"]:
            self_test_parsers()
            print("meta-key-gates self-test: parsers verified")
        elif not sys.argv[1:]:
            run()
        else:
            raise SystemExit(f"Usage: {sys.argv[0]} [--self-test]")
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline meta-key-gates probe: {error}") from None
