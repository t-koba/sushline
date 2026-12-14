#!/usr/bin/env python3
"""Record the pinned Readline completion-pruning callback boundary."""

import os
from pathlib import Path
import subprocess
import tempfile
import tty


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def run_case(probe, env, expected_library, source, operation, keys):
    master, slave = os.openpty()
    try:
        tty.setraw(slave)
        os.write(master, keys + b"\r")
        result = subprocess.run(
            [probe, source, operation],
            stdin=slave,
            capture_output=True,
            timeout=10,
            env=env,
        )
    except subprocess.TimeoutExpired as error:
        print(
            f"GNU Readline pruning {source}/{operation}: timeout\n"
            f"stdout={error.stdout!r}\nstderr={error.stderr!r}"
        )
        raise SystemExit("GNU Readline completion-pruning probe did not finish") from None
    finally:
        os.close(slave)
        os.close(master)
    print(
        f"GNU Readline pruning source={source} operation={operation} keys={keys!r}: "
        f"exit={result.returncode}\nstdout={result.stdout!r}\nstderr={result.stderr!r}"
    )
    require(result.returncode == 0, "GNU Readline completion-pruning probe failed")
    lines = result.stdout.splitlines()
    require(
        len(lines) >= 3 and lines[0] == b"readline_release=8.3",
        "Missing GNU Readline runtime identity or unexpected version",
    )
    key, _, loaded = lines[1].partition(b"=")
    require(
        key == b"readline_library"
        and loaded
        and Path(os.fsdecode(loaded)).resolve() == expected_library,
        "The probe did not load the pinned GNU Readline library",
    )
    marker = b"READLINE_ACCEPTED:"
    require(marker in result.stdout, f"Missing accepted line: {result.stdout!r}")
    accepted = result.stdout.split(marker, 1)[1].splitlines()[0]
    require(accepted.startswith(b"al"), f"Unexpected accepted line: {accepted!r}")
    require(
        any(line.startswith(b"TRACE_COUNTS ") for line in lines),
        f"Missing completion callback trace: {result.stdout!r}",
    )
    return result


def run():
    require(os.environ.get("READLINE_ORACLE_VERSION") == "8.3", "Readline 8.3 is required")
    require(
        os.environ.get("READLINE_ORACLE_PATCHLEVEL") == "6",
        "Readline 8.3 patch level 6 is required",
    )
    prefix = Path.home() / ".cache/sushline/readline-oracle"
    include = prefix / "include"
    header = include / "readline/readline.h"
    library = prefix / "lib/libreadline.so"
    marker = prefix / "build-source"
    require(
        header.is_file() and library.is_file() and marker.is_file(),
        "The pinned Readline headers, shared library, and source marker are required",
    )
    require(
        header.resolve().is_relative_to(include.resolve()),
        "The pinned Readline header must remain inside the installed include tree",
    )
    expected_library = library.resolve(strict=True)
    require(
        marker.read_text(encoding="ascii").partition(" ")[0] == "8.3-p6",
        "The pinned Readline build-source marker must identify 8.3-p6",
    )
    require(
        expected_library.parent == library.parent.resolve(),
        "Unexpected Readline library location",
    )
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        probe = root / "probe"
        env = {"PATH": os.defpath, "LC_ALL": "C", "TERM": "dumb"}
        subprocess.run(
            [
                "cc",
                "-std=c11",
                "-fPIC",
                "-Wall",
                "-Wextra",
                "-Werror",
                f"-I{include}",
                f"-Wl,-rpath,{library.parent}",
                Path(__file__).with_suffix(".c"),
                library,
                "-ldl",
                "-o",
                probe,
            ],
            check=True,
            timeout=10,
            env=env,
        )
        inputrc = root / "inputrc"
        inputrc.write_text("set enable-bracketed-paste off\n", encoding="ascii")
        env["INPUTRC"] = str(inputrc)
        cases = (
            ("entry", "normal", b"al\t"),
            ("entry-file", "normal", b"al\t"),
            ("direct", "normal", b"al\t"),
            ("direct", "possible", b"al\t"),
            ("direct", "insert-all", b"al\t"),
            ("direct-file", "normal", b"al\t"),
            ("direct-file", "possible", b"al\t"),
            ("direct-file", "insert-all", b"al\t"),
            ("entry", "possible", b"al\t"),
            ("entry-file", "possible", b"al\t"),
            ("entry", "insert-all", b"al\t"),
            ("entry-file", "insert-all", b"al\t"),
            ("menu", "menu", b"al\t\t\t"),
            ("menu-file", "menu", b"al\t\t\t"),
            ("registered-menu", "possible", b"al\t"),
            ("registered-menu", "insert-all", b"al\t"),
        )
        for source, operation, keys in cases:
            result = run_case(probe, env, expected_library, source, operation, keys)
            if source in ("direct", "direct-file"):
                expected_trace = b"direct_generator state=0"
            elif source in ("menu", "menu-file"):
                expected_trace = b"menu_generator state=0"
            else:
                expected_trace = f"entry source={source} state=0".encode()
            require(
                expected_trace in result.stderr,
                f"Candidate source did not run for {source}/{operation}: {result.stderr!r}",
            )
    print("Readline 8.3-p6: pinned linkage verified; completion-pruning matrix recorded")


if __name__ == "__main__":
    try:
        run()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"GNU Readline completion-pruning probe: {error}") from None
