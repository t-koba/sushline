#!/usr/bin/env python3
"""Pin history_file_version on GNU History 8.3-p6 across reads, writes, and clears."""

import os
import subprocess
import tempfile
from pathlib import Path


SOURCE = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10

PLAIN = b"alpha\nbeta\n"
STAMPED = b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n"
RANGED = b"#1700000000\nA0\nA1\n#1700000001\nB0\nB1\nB2\n"

# Every line is asserted exactly, in order. Generated timestamp records carry
# the current time, so the probe validates their marker, digits, and bracket
# itself and reports the fixed shape token below instead of raw values.
EXPECTED = [
    "[init version=1 wt=0 ml=0 len=0]",
    "[plain-read status=0]",
    "[plain-read version=1 wt=0 ml=0 len=2]",
    "[entry plain 0 line=616c706861 ts=generated]",
    "[entry plain 1 line=62657461 ts=generated]",
    "[file stage=plain-wt1 shape=generated marker=23 stamps=2 commands=alpha,beta]",
    "[plain-write status=0]",
    "[plain-write version=1 wt=1 ml=0 len=2]",
    "[after-clear version=1 wt=1 ml=0 len=0]",
    "[stamped-read status=0]",
    "[stamped-read version=1 wt=1 ml=1 len=2]",
    "[entry stamped 0 line=636d642d6f6e65 ts=2331373030303030303030]",
    "[entry stamped 1 line=636d642d74776f ts=2331373030303030303031]",
    "[file stage=stamped-wt1 hex="
    "23313730303030303030300a636d642d6f6e650a"
    "23313730303030303030310a636d642d74776f0a]",
    "[stamped-write1 status=0]",
    "[stamped-write1 version=1 wt=1 ml=1 len=2]",
    "[file stage=stamped-wt0 hex=636d642d6f6e650a636d642d74776f0a]",
    "[stamped-write0 status=0]",
    "[stamped-write0 version=1 wt=0 ml=1 len=2]",
    "[after-clear2 version=1 wt=0 ml=1 len=0]",
    "[plain-reread status=0]",
    "[plain-reread version=1 wt=0 ml=0 len=2]",
    "[entry plain2 0 line=616c706861 ts=generated]",
    "[entry plain2 1 line=62657461 ts=generated]",
    "[range-read status=0]",
    "[range-read version=1 wt=0 ml=0 len=2]",
    "[entry range 0 line=4231]",
    "[entry range 1 line=4232]",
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
        (work / "plain").write_bytes(PLAIN)
        (work / "stamped").write_bytes(STAMPED)
        (work / "ranged").write_bytes(RANGED)
        probe = work / "file-version"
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
        versions = sorted({line.split("version=")[1].split()[0] for line in lines if "version=" in line})
        print(f"Readline 8.3 history_file_version is constantly {versions}: {len(lines)} stages pinned")


if __name__ == "__main__":
    main()
