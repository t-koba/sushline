#!/usr/bin/env python3
"""Record line-buffer bytes with rl_num_chars_to_read=2 on Readline 8.3-p6."""

import os
from pathlib import Path
import re
import subprocess
import tempfile
import tty


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def run_probe_case(probe, env, fed, case, expected_library):
    """Run one bounded PTY probe process and return its line-buffer bytes."""
    require(len(fed) <= 16, f"Refusing unbounded PTY input for case {case!r}")
    master, slave = os.openpty()
    try:
        tty.setraw(slave)
        require(os.write(master, fed) == len(fed), f"Incomplete PTY input for case {case!r}")
        result = subprocess.run(
            [probe],
            stdin=slave,
            capture_output=True,
            timeout=10,
            env=env,
        )
    except subprocess.TimeoutExpired as error:
        print(f"GNU Readline num-chars-to-read [{case}]: timeout\nstdout={error.stdout!r}\nstderr={error.stderr!r}")
        raise SystemExit(f"GNU Readline num-chars-to-read probe did not finish for case {case!r}") from None
    finally:
        os.close(slave)
        os.close(master)
    print(
        f"GNU Readline num-chars-to-read [{case}]: exit={result.returncode}\n"
        f"stdout={result.stdout!r}\nstderr={result.stderr!r}"
    )
    require(result.returncode == 0, f"GNU Readline num-chars-to-read probe failed for case {case!r}")
    require(len(result.stdout) <= 8192, f"Unbounded probe output for case {case!r}")
    lines = result.stdout.splitlines()
    require(
        len(lines) >= 2 and lines[0] == b"readline_release=8.3",
        f"Missing GNU Readline runtime identity or unexpected version for case {case!r}",
    )
    key, _, loaded = lines[1].partition(b"=")
    require(
        key == b"readline_library"
        and loaded
        and Path(os.fsdecode(loaded)).resolve() == expected_library,
        f"The probe did not load the pinned GNU Readline library for case {case!r}",
    )
    multibyte_line = next(
        (line for line in lines if line.startswith(b"readline_multibyte_max=")),
        None,
    )
    require(
        multibyte_line is not None
        and int(multibyte_line.partition(b"=")[2]) > 1,
        f"The probe did not activate a multibyte LC_CTYPE locale for case {case!r}: {result.stdout!r}",
    )
    length_match = re.search(rb"accepted_length=([0-9]+)\n", result.stdout)
    hex_match = re.search(rb"accepted_hex=([0-9a-f]*)\n", result.stdout)
    require(
        length_match is not None and hex_match is not None,
        f"Missing accepted line-buffer length/hex report for case {case!r}: {result.stdout!r}",
    )
    accepted = bytes.fromhex(hex_match.group(1).decode("ascii"))
    require(
        len(accepted) == int(length_match.group(1)),
        f"Inconsistent accepted line-buffer length and hex for case {case!r}: {result.stdout!r}",
    )
    return accepted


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
        # Case 1: multibyte prefix. Raw PTY input bytes are the UTF-8
        # encoding of U+3042 U+3044 followed by "Z" and CR; the reported
        # values below are line-buffer bytes, not raw input byte counts.
        multibyte_fed = "あい".encode("utf-8") + b"Z\r"
        multibyte_accepted = run_probe_case(
            probe, env, multibyte_fed, "multibyte-prefix", expected_library
        )
        require(
            multibyte_accepted == bytes.fromhex("e381"),
            f"Unexpected line-buffer bytes for multibyte-prefix case: {multibyte_accepted.hex()!r}",
        )
        print("Readline 8.3-p6: pinned linkage verified; num-chars-to-read observation recorded [multibyte-prefix]")
        print(
            "num_chars_to_read observation [multibyte-prefix]: "
            f"rl_num_chars_to_read=2 fed_raw_hex={multibyte_fed.hex()} "
            f"accepted_line_buffer_length={len(multibyte_accepted)} "
            f"accepted_line_buffer_hex={multibyte_accepted.hex()}"
        )
        # Case 2: control prefix. Raw PTY input bytes are C-a (0x01),
        # "a", "b", and CR; C-a moves point without inserting line-buffer
        # bytes. Report the resulting line-buffer bytes without asserting
        # their value: this measures whether the non-inserting byte counts
        # toward the rl_num_chars_to_read cutoff.
        control_fed = b"\x01ab\r"
        control_accepted = run_probe_case(
            probe, env, control_fed, "control-prefix", expected_library
        )
        print("Readline 8.3-p6: pinned linkage verified; num-chars-to-read observation recorded [control-prefix]")
        # Measurement-only for the control-prefix case: report the
        # line-buffer bytes without asserting which value is expected.
        print(
            "num_chars_to_read observation [control-prefix]: "
            f"rl_num_chars_to_read=2 fed_raw_hex={control_fed.hex()} "
            f"accepted_line_buffer_length={len(control_accepted)} "
            f"accepted_line_buffer_hex={control_accepted.hex()}"
        )


if __name__ == "__main__":
    try:
        run()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"GNU Readline num-chars-to-read probe: {error}") from None
