#!/usr/bin/env python3
"""Measure filesystem export records with visible-stats and mark-directories on."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tty


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def measure(label, executable, cwd, env):
    master, slave = os.openpty()
    try:
        # Supply a fixed raw PTY input; pipes capture the output without newline conversion.
        tty.setraw(slave)
        os.set_blocking(master, False)
        keys = b"probe ./mat\x0f\r"
        require(os.write(master, keys) == len(keys), f"{label}: short PTY write")
        result = subprocess.run(
            [executable], cwd=cwd, env=env, stdin=slave, capture_output=True, timeout=10,
        )
    except subprocess.TimeoutExpired as error:
        print(f"{label}: timeout\nstdout={error.stdout!r}\nstderr={error.stderr!r}")
        raise SystemExit(f"{label} did not finish within 10 seconds") from None
    finally:
        os.close(slave)
        os.close(master)
    print(f"{label}: exit={result.returncode}\nstdout={result.stdout!r}\nstderr={result.stderr!r}")
    require(result.returncode == 0, f"{label} failed")
    return result.stdout


def run(harness):
    require(os.environ.get("READLINE_ORACLE_VERSION") == "8.3", "Readline 8.3 is required")
    prefix = Path.home() / ".cache/sushline/readline-oracle"
    include = prefix / "include"
    library = prefix / "lib/libreadline.so"
    require(
        (include / "readline/readline.h").is_file() and library.is_file(),
        "The pinned Readline headers and shared library are required",
    )
    expected_library = library.resolve()
    require(expected_library.parent == library.parent.resolve(), "Unexpected Readline library location")

    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        probe = root / "probe"
        subprocess.run(
            [
                "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror", f"-I{include}",
                f"-Wl,-rpath,{library.parent}", Path(__file__).with_suffix(".c"), library,
                "-ldl", "-o", probe,
            ],
            check=True, timeout=10,
        )
        cwd = root / "cwd"
        cwd.mkdir()
        (cwd / "match-dir").mkdir()
        for name, mode in [("match-file", 0o644), ("match-run", 0o755)]:
            (cwd / name).touch()
            (cwd / name).chmod(mode)
        inputrc = root / "inputrc"
        inputrc.write_text(
            'set enable-bracketed-paste off\n'
            'set visible-stats on\n'
            'set mark-directories on\n'
            '"\\C-o": export-completions\n',
            encoding="ascii",
        )
        env = {"LC_ALL": "C", "TERM": "dumb", "INPUTRC": str(inputrc), "SUSHLINE_PROMPT": "probe> "}
        gnu = measure("GNU Readline", probe, cwd, env)
        sushline = measure("Sushline", harness, cwd, env)

    version, _, rest = gnu.partition(b"\n")
    library_line, _, gnu = rest.partition(b"\n")
    require(version == b"readline_release=8.3", "Unexpected GNU Readline runtime version")
    key, _, loaded = library_line.partition(b"=")
    require(
        key == b"readline_library" and loaded and Path(os.fsdecode(loaded)).resolve() == expected_library,
        "The probe did not load the pinned GNU Readline library",
    )

    # The count includes the common prefix. Measure the marked and unmarked records separately.
    header = b"4\n./mat\n6:11\n./match-\n"
    require(
        gnu.partition(b"\r\n")[2] == header + b"./match-dir/\n./match-file\n./match-run*\n"
        b"READLINE_ACCEPTED:probe ./mat\n",
        "Unexpected GNU Readline export records or accepted line",
    )
    # Sushline redraws after export; check all records before that redraw.
    records, redraw, tail = sushline.partition(b"\r\n")[2].partition(b"\x1b[")
    require(
        records == header + b"./match-dir\n./match-file\n./match-run\n" and redraw,
        "Unexpected Sushline export records",
    )
    require(
        tail.rpartition(b"\r\n")[2] == b"SUSHLINE_ACCEPTED:probe ./mat\n",
        "Unexpected Sushline accepted line",
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"Usage: {sys.argv[0]} <sushline-harness>")
    run(Path(sys.argv[1]).resolve(strict=True))
