#!/usr/bin/env python3
"""Pin history_multiline_entries on GNU History 8.3-p6 across reads, clears, and writes."""

import os
import subprocess
import tempfile
from pathlib import Path


SOURCE = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10

PLAIN = b"a\nb\n"
STAMPED = b"#1700000000\ncmd1\n#1700000001\ncmd2 line1\ncmd2 line2\n"
BANG = b"!1700000000\nbang-entry\n"
HASH = b"#1700000000\nhash-entry\n"

# Every line is asserted exactly, in order. Generated timestamp records carry
# the current time, so the probe classifies them itself and reports the fixed
# token below instead of raw values.
EXPECTED = [
    "[init ml=0 wt=0 cc=0 len=0]",
    "[s1-before ml=0 wt=1 cc=35 len=0]",
    "[s1-read status=0]",
    "[s1-read ml=0 wt=1 cc=35 len=2]",
    "[entry s1 0 line=61 ts=generated]",
    "[entry s1 1 line=62 ts=generated]",
    "[s2-before ml=0 wt=1 cc=35 len=0]",
    "[s2-read status=0]",
    "[s2-read ml=1 wt=1 cc=35 len=2]",
    "[entry s2 0 line=636d6431 ts=2331373030303030303030]",
    "[entry s2 1 line=636d6432206c696e65310a636d6432206c696e6532 ts=2331373030303030303031]",
    "[s2b-before ml=1 wt=1 cc=35 len=2]",
    "[s2b-read status=0]",
    "[s2b-read ml=1 wt=1 cc=35 len=2]",
    "[entry s2b 0 line=636d6431 ts=2331373030303030303030]",
    "[entry s2b 1 line=636d6432206c696e65310a636d6432206c696e65320a610a62 ts=2331373030303030303031]",
    "[s3-before ml=0 wt=0 cc=35 len=0]",
    "[s3-read status=0]",
    "[s3-read ml=0 wt=0 cc=35 len=3]",
    "[entry s3 0 line=636d6431 ts=2331373030303030303030]",
    "[entry s3 1 line=636d6432206c696e6531 ts=2331373030303030303031]",
    "[entry s3 2 line=636d6432206c696e6532 ts=generated]",
    "[s4-before ml=1 wt=1 cc=35 len=0]",
    "[s4-read status=0]",
    "[s4-read ml=1 wt=1 cc=35 len=1]",
    "[entry s4 0 line=610a62 ts=generated]",
    "[s5-before ml=0 wt=1 cc=35 len=0]",
    "[s5-read status=0]",
    "[s5-read ml=1 wt=1 cc=35 len=2]",
    "[entry s5 0 line=636d6431 ts=2331373030303030303030]",
    "[entry s5 1 line=636d6432206c696e65310a636d6432206c696e6532 ts=2331373030303030303031]",
    "[s5-after-clear ml=1 wt=1 cc=35 len=0]",
    "[s6-before ml=0 wt=1 cc=35 len=0]",
    "[s6-read status=0]",
    "[s6-read ml=1 wt=1 cc=35 len=2]",
    "[entry s6 0 line=636d6431 ts=2331373030303030303030]",
    "[entry s6 1 line=636d6432206c696e65310a636d6432206c696e6532 ts=2331373030303030303031]",
    "[s6-zeroed ml=0 wt=1 cc=35 len=2]",
    "[file stage=s6-write hex=23313730303030303030300a636d64310a23313730303030303030310a636d6432206c696e65310a636d6432206c696e65320a]",
    "[s6-write status=0]",
    "[s6-write ml=0 wt=1 cc=35 len=2]",
    "[s7-before ml=0 wt=1 cc=35 len=0]",
    "[s7-read status=0]",
    "[s7-read ml=1 wt=1 cc=35 len=2]",
    "[entry s7 0 line=636d6431 ts=2331373030303030303030]",
    "[entry s7 1 line=636d6432206c696e65310a636d6432206c696e6532 ts=2331373030303030303031]",
    "[s8a-before ml=0 wt=1 cc=33 len=0]",
    "[s8a-read status=0]",
    "[s8a-read ml=1 wt=1 cc=33 len=1]",
    "[entry s8a 0 line=62616e672d656e747279 ts=2131373030303030303030]",
    "[s8b-before ml=0 wt=1 cc=33 len=0]",
    "[s8b-read status=0]",
    "[s8b-read ml=0 wt=1 cc=33 len=2]",
    "[entry s8b 0 line=2331373030303030303030 ts=generated]",
    "[entry s8b 1 line=686173682d656e747279 ts=generated]",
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
        (work / "bang").write_bytes(BANG)
        (work / "hash").write_bytes(HASH)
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
        print(f"Readline 8.3 history_multiline_entries transitions pinned: {len(lines)} stages")


if __name__ == "__main__":
    main()
