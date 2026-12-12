#!/usr/bin/env python3
"""Check duplicate-match display hooks and default dynamic completion retries."""

import os
from pathlib import Path
import subprocess
import tempfile
import tty


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def check_line(probe, env, expected_library, keys, accepted, *args):
    master, slave = os.openpty()
    try:
        tty.setraw(slave)
        os.write(master, keys + b"\r")
        result = subprocess.run(
            [probe, *args],
            stdin=slave,
            capture_output=True,
            timeout=10,
            env=env,
        )
    except subprocess.TimeoutExpired as error:
        print(f"GNU Readline display-matches: timeout\nstdout={error.stdout!r}\nstderr={error.stderr!r}")
        raise SystemExit("GNU Readline display-matches probe did not finish") from None
    finally:
        os.close(slave)
        os.close(master)
    print(
        f"GNU Readline display-matches {keys!r}: exit={result.returncode}\n"
        f"stdout={result.stdout!r}\nstderr={result.stderr!r}"
    )
    require(result.returncode == 0, "GNU Readline display-matches probe failed")
    lines = result.stdout.splitlines()
    require(
        len(lines) >= 2 and lines[0] == b"readline_release=8.3",
        "Missing GNU Readline runtime identity or unexpected version",
    )
    key, _, loaded = lines[1].partition(b"=")
    require(
        key == b"readline_library"
        and loaded
        and Path(os.fsdecode(loaded)).resolve() == expected_library,
        "The probe did not load the pinned GNU Readline library",
    )
    require(
        result.stdout.endswith(b"READLINE_ACCEPTED:" + accepted + b"\n"),
        f"Unexpected GNU accepted line: {result.stdout!r}",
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
        inputrc.write_text(
            "set enable-bracketed-paste off\n",
            encoding="ascii",
        )
        env["INPUTRC"] = str(inputrc)
        result = check_line(probe, env, expected_library, b"probe \t", b"probe ")
        stderr = result.stderr
        require(
            b"display_matches num=" in stderr,
            f"The display-matches hook did not run: {stderr!r}",
        )
        displayed = {
            line.partition(b"=")[2]
            for line in stderr.splitlines()
            if line.startswith(b"display_match ")
        }
        require(
            {b"aaa", b"bbb", b"ccc"}.issubset(displayed),
            f"The display hook did not receive every generated candidate: {stderr!r}",
        )
        print("Readline 8.3-p6: pinned linkage verified; display matches recorded")
        # Record the observation without assuming candidate order or duplicates.
        print(f"display_matches observation: {stderr!r}")

        tab = b"attempt type=9 key=9"
        repeat = b"attempt type=63 key=9"
        listing = b"attempt type=63 key=63"
        for provider, keys, attempts, accepted in (
            ("ambiguous", b"x\t\t\t", [tab, repeat, repeat], b"x"),
            ("ambiguous", b"x\t\x02\x06\t", [tab, tab], b"xy"),
            ("retry", b"x\t\x02\x06\t", [tab, tab], b"xyz "),
            ("retry", b"x\t\t", [tab, repeat], b"xyz "),
            ("retry", b"x\t\x1b?", [tab, listing], b"x"),
            ("unique", b"x\x1b?", [listing], b"x"),
        ):
            result = check_line(probe, env, expected_library, keys, accepted, provider)
            require(
                result.stderr.splitlines() == attempts,
                f"Unexpected completion attempts for {keys!r}: {result.stderr!r}",
            )
            if provider == "ambiguous":
                rows = [row.split() for row in result.stdout.splitlines()[2:]]
                require(
                    sum(sorted(row) == [b"xyw", b"xyz"] for row in rows) == attempts.count(repeat),
                    f"Unexpected ambiguous listings for {keys!r}: {result.stdout!r}",
                )
            if keys.endswith(b"\x1b?"):
                require(
                    b"xyz" in result.stdout.splitlines()[2:],
                    f"Missing unique listing for {keys!r}: {result.stdout!r}",
                )


if __name__ == "__main__":
    try:
        run()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"GNU Readline display-matches probe: {error}") from None
