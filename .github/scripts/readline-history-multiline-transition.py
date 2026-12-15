#!/usr/bin/env python3
"""Pin the compact history_multiline_entries contract on GNU History 8.3-p6."""

import os
import subprocess
import tempfile
from pathlib import Path


SOURCE = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10

LEAD = b"#123\nx\ny\n"
LATE = b"x\nz\n#123\ny\nw\n"

# Every line is asserted exactly, in order. Current-time records are
# classified by the probe itself and reported as the fixed token below.
EXPECTED = [
    "[T1 ml=1 len=1]",
    "[entry T1 0 line=780a79 ts=23313233]",
    "[T2 ml=0 len=2]",
    "[entry T2 0 line=78 ts=23313233]",
    "[entry T2 1 line=79 ts=generated]",
    "[T3 ml=1 len=1]",
    "[entry T3 0 line=780a79 ts=23313233]",
    "[T4 ml=1 len=2]",
    "[entry T4 0 line=780a7a ts=generated]",
    "[entry T4 1 line=790a77 ts=23313233]",
    "[done]",
]


def main():
    prefix = Path.home().resolve() / ".cache/sushline/readline-oracle"
    include = prefix / "include"
    history_header = include / "readline/history.h"
    readline_library = prefix / "lib/libreadline.so"
    history_library = prefix / "lib/libhistory.so"
    flags = "--with-shared-termcap-library"
    if not (
        os.environ.get("READLINE_ORACLE_VERSION") == "8.3"
        and os.environ.get("READLINE_ORACLE_PATCHLEVEL") == "6"
        and os.environ.get("READLINE_ORACLE_SHA256") == SOURCE
        and os.environ.get("READLINE_ORACLE_CONFIGURE_FLAGS") == flags
        and (prefix / "build-source").read_text().split()[:2] == ["8.3-p6", SOURCE]
        and (prefix / "build-configuration").read_text().split()
        == ["configure-accepted-v1", f"--prefix={prefix}", flags]
        and history_header.is_file() and history_header.resolve().is_relative_to(include)
        and readline_library.is_file() and readline_library.resolve().parent == readline_library.parent
        and history_library.is_file() and history_library.resolve().parent == history_library.parent
    ):
        raise SystemExit("Requires the pinned Readline 8.3-p6 cache and configuration")
    run_probe(include, readline_library, history_library)


def run_probe(include, readline_library, history_library):
    with tempfile.TemporaryDirectory() as scratch:
        work = Path(scratch)
        (work / "lead").write_bytes(LEAD)
        (work / "late").write_bytes(LATE)
        probe = work / "multiline-transition"
        env = dict(PATH=os.defpath, HOME=scratch, LC_ALL="C")
        subprocess.run([
            "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror",
            f"-I{include}", f"-Wl,-rpath,{history_library.parent}",
            Path(__file__).with_suffix(".c"), history_library, readline_library,
            "-ldl", "-o", probe,
        ], check=True, timeout=STAGE_TIMEOUT, env=env)
        completed = subprocess.run(
            [probe, history_library.resolve(strict=True), work],
            check=False, timeout=STAGE_TIMEOUT, env=env,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        if completed.stdout != b"":
            raise SystemExit(f"Probe must stay silent on stdout: {completed.stdout!r}")
        if completed.returncode != 0:
            raise SystemExit(f"Probe failed: {completed.stderr!r}")
        lines = completed.stderr.decode("ascii").splitlines()
        if lines != EXPECTED:
            for index, (got, want) in enumerate(zip(lines, EXPECTED)):
                if got != want:
                    raise SystemExit(
                        f"Probe line {index} differs:\n got {got!r}\nwant {want!r}\n"
                        f"full output: {lines!r}"
                    )
            raise SystemExit(
                f"Probe emitted {len(lines)} lines, expected {len(EXPECTED)}: {lines!r}"
            )
        print(f"Readline 8.3 history_multiline_entries contract pinned: {len(lines)} stages")


if __name__ == "__main__":
    main()
