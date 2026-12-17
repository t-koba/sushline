#!/usr/bin/env python3
"""Pin the compact history_comment_char contract on GNU History 8.3-p6."""

import os
import subprocess
import tempfile
from pathlib import Path


SOURCE = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10

BANG = b"!1700000000\nbang-entry\n"
STAMPED = b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n"
PLAIN = b"new-entry\n"

# Every line is asserted exactly, in order. The creation stamp carries the
# current time, so the probe validates its marker, digits, and bracket
# itself and reports the fixed tokens below instead of raw values.
EXPECTED = [
    "[C1 ml=1 len=1]",
    "[entry C1 0 line=62616e672d656e747279 ts=2131373030303030303030]",
    "[file C1 match=1 bytes=23]",
    "[C2 ml=1 len=2]",
    "[entry C2 0 line=636d642d6f6e65 ts=2331373030303030303030]",
    "[entry C2 1 line=636d642d74776f ts=2331373030303030303031]",
    "[file C2 match=1 bytes=40]",
    "[C3 ml=0 len=1]",
    "[entry C3 0 line=616263 ts=generated]",
    "[time C3 bracket-ok=1]",
    "[file C3 shape=add-preserved marker=33 stamps=1 commands=abc]",
    "[file C3 match-same=1 bytes=16]",
    "[ts C3 stable=1]",
    "[C4 ml=0 len=2]",
    "[entry C4 0 line=7375727669766f72 ts=none]",
    "[entry C4 1 line=6e65772d656e747279 ts=generated]",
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
        (work / "bang").write_bytes(BANG)
        (work / "stamped").write_bytes(STAMPED)
        (work / "plain").write_bytes(PLAIN)
        probe = work / "comment-char"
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
        print(f"Readline 8.3 history_comment_char contract pinned: {len(lines)} stages")


if __name__ == "__main__":
    main()
