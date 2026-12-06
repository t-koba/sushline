#!/usr/bin/env python3
"""Record how many bytes Readline 8.3-p6 accepts with rl_num_chars_to_read=2."""

import os
from pathlib import Path
import re
import subprocess
import tempfile
import tty


def require(condition, message):
    if not condition:
        raise SystemExit(message)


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
        env = {"PATH": os.defpath, "LC_ALL": "C.UTF-8", "TERM": "dumb"}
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
        master, slave = os.openpty()
        try:
            tty.setraw(slave)
            fed = "あい".encode("utf-8") + b"Z\r"
            require(os.write(master, fed) == len(fed), "Incomplete PTY input")
            result = subprocess.run(
                [probe],
                stdin=slave,
                capture_output=True,
                timeout=10,
                env=env,
            )
        except subprocess.TimeoutExpired as error:
            print(f"GNU Readline num-chars-to-read: timeout\nstdout={error.stdout!r}\nstderr={error.stderr!r}")
            raise SystemExit("GNU Readline num-chars-to-read probe did not finish") from None
        finally:
            os.close(slave)
            os.close(master)
        print(
            f"GNU Readline num-chars-to-read: exit={result.returncode}\n"
            f"stdout={result.stdout!r}\nstderr={result.stderr!r}"
        )
        require(result.returncode == 0, "GNU Readline num-chars-to-read probe failed")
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
        multibyte_line = next(
            (line for line in lines if line.startswith(b"readline_multibyte_max=")),
            None,
        )
        require(
            multibyte_line is not None
            and int(multibyte_line.partition(b"=")[2]) > 1,
            f"The probe did not activate a multibyte LC_CTYPE locale: {result.stdout!r}",
        )
        # Measurement-only: report the accepted raw length and hex without
        # asserting which bytes Readline accepted yet.
        length_match = re.search(rb"accepted_length=([0-9]+)\n", result.stdout)
        hex_match = re.search(rb"accepted_hex=([0-9a-f]*)\n", result.stdout)
        require(
            length_match is not None and hex_match is not None,
            f"Missing accepted length/hex report: {result.stdout!r}",
        )
        accepted = bytes.fromhex(hex_match.group(1).decode("ascii"))
        require(
            len(accepted) == int(length_match.group(1)),
            f"Inconsistent accepted length and hex: {result.stdout!r}",
        )
        print("Readline 8.3-p6: pinned linkage verified; num-chars-to-read observation recorded")
        # Record the observation without asserting which input bytes were accepted.
        print(f"num_chars_to_read observation: requested=2 accepted_length={len(accepted)} accepted_hex={accepted.hex()}")


if __name__ == "__main__":
    try:
        run()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"GNU Readline num-chars-to-read probe: {error}") from None
