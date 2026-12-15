#!/usr/bin/env python3
"""Pin history_comment_char on GNU History 8.3-p6 across reads, writes, appends, and add-time stamps."""

import os
import subprocess
import tempfile
from pathlib import Path


SOURCE = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10

PLAIN = b"alpha\nbeta\n"
STAMPED = b"#1700000000\ncmd-one\n#1700000001\ncmd-two\n"
BANG = b"!1700000000\nbang-entry\n"

# Every line is asserted exactly, in order. Generated timestamp records carry
# the current time, so the probe validates their marker, digits, and bracket
# itself and reports the fixed shape token below instead of raw values.
EXPECTED = [
    "[init ml=0 wt=0 cc=0 len=0]",
    "[w1-before ml=0 wt=1 cc=35 len=0]",
    "[w1-read status=0]",
    "[w1-read ml=0 wt=1 cc=35 len=2]",
    "[entry w1 0 line=616c706861 ts=generated]",
    "[entry w1 1 line=62657461 ts=generated]",
    "[file stage=w1-wt1 shape=generated marker=35 stamps=2 commands=alpha,beta]",
    "[w1-write1 status=0]",
    "[w1-write1 ml=0 wt=1 cc=35 len=2]",
    "[file stage=w1-wt0 hex=616c7068610a626574610a]",
    "[w1-write0 status=0]",
    "[w1-write0 ml=0 wt=0 cc=35 len=2]",
    "[w2-before ml=0 wt=1 cc=33 len=0]",
    "[w2-read status=0]",
    "[w2-read ml=0 wt=1 cc=33 len=2]",
    "[entry w2 0 line=616c706861 ts=generated]",
    "[entry w2 1 line=62657461 ts=generated]",
    "[file stage=w2-wt1 shape=generated marker=33 stamps=2 commands=alpha,beta]",
    "[w2-write1 status=0]",
    "[w2-write1 ml=0 wt=1 cc=33 len=2]",
    "[file stage=w2-wt0 hex=616c7068610a626574610a]",
    "[w2-write0 status=0]",
    "[w2-write0 ml=0 wt=0 cc=33 len=2]",
    "[w3-before ml=0 wt=1 cc=0 len=0]",
    "[w3-read status=0]",
    "[w3-read ml=0 wt=1 cc=0 len=2]",
    "[entry w3 0 line=616c706861 ts=none]",
    "[entry w3 1 line=62657461 ts=none]",
    "[file stage=w3-wt1 hex=616c7068610a626574610a]",
    "[w3-write1 status=0]",
    "[w3-write1 ml=0 wt=1 cc=0 len=2]",
    "[file stage=w3-wt0 hex=616c7068610a626574610a]",
    "[w3-write0 status=0]",
    "[w3-write0 ml=0 wt=0 cc=0 len=2]",
    "[b-before ml=0 wt=1 cc=35 len=0]",
    "[b-read status=0]",
    "[b-read ml=1 wt=1 cc=35 len=2]",
    "[entry b 0 line=636d642d6f6e65 ts=2331373030303030303030]",
    "[entry b 1 line=636d642d74776f ts=2331373030303030303031]",
    "[file stage=b-wt1 hex=23313730303030303030300a636d642d6f6e650a23313730303030303030310a636d642d74776f0a]",
    "[b-write1 status=0]",
    "[b-write1 ml=1 wt=1 cc=35 len=2]",
    "[file stage=b-preserved match-same=1 bytes=40]",
    "[b-write1b status=0]",
    "[b-write1b ml=1 wt=1 cc=33 len=2]",
    "[file stage=b-wt0 hex=636d642d6f6e650a636d642d74776f0a]",
    "[b-write0 status=0]",
    "[b-write0 ml=1 wt=0 cc=35 len=2]",
    "[g-before ml=0 wt=1 cc=33 len=0]",
    "[g-read status=0]",
    "[g-read ml=1 wt=1 cc=33 len=1]",
    "[entry g 0 line=62616e672d656e747279 ts=2131373030303030303030]",
    "[file stage=g-wt1 hex=21313730303030303030300a62616e672d656e7472790a]",
    "[g-write1 status=0]",
    "[g-write1 ml=1 wt=1 cc=33 len=1]",
    "[file stage=g-wt0 hex=62616e672d656e7472790a]",
    "[g-write0 status=0]",
    "[g-write0 ml=1 wt=0 cc=33 len=1]",
    "[c-before ml=0 wt=1 cc=33 len=0]",
    "[c-read status=0]",
    "[c-read ml=0 wt=1 cc=33 len=4]",
    "[entry c 0 line=2331373030303030303030 ts=generated]",
    "[entry c 1 line=636d642d6f6e65 ts=generated]",
    "[entry c 2 line=2331373030303030303031 ts=generated]",
    "[entry c 3 line=636d642d74776f ts=generated]",
    "[file stage=c-wt1 shape=generated-mismatch marker=33 stamps=4]",
    "[c-write1 status=0]",
    "[c-write1 ml=0 wt=1 cc=33 len=4]",
    "[file stage=c-preserved match-same=1 bytes=88]",
    "[c-write1b status=0]",
    "[c-write1b ml=0 wt=1 cc=35 len=4]",
    "[file stage=c-wt0 hex=23313730303030303030300a636d642d6f6e650a23313730303030303030310a636d642d74776f0a]",
    "[c-write0 status=0]",
    "[c-write0 ml=0 wt=0 cc=35 len=4]",
    "[e-before ml=0 wt=1 cc=0 len=0]",
    "[e-read status=0]",
    "[e-read ml=1 wt=1 cc=0 len=2]",
    "[entry e 0 line=636d642d6f6e65 ts=2331373030303030303030]",
    "[entry e 1 line=636d642d74776f ts=2331373030303030303031]",
    "[file stage=e-wt1 hex=23313730303030303030300a636d642d6f6e650a23313730303030303030310a636d642d74776f0a]",
    "[e-write1 status=0]",
    "[e-write1 ml=1 wt=1 cc=0 len=2]",
    "[file stage=e-wt0 hex=636d642d6f6e650a636d642d74776f0a]",
    "[e-write0 status=0]",
    "[e-write0 ml=1 wt=0 cc=0 len=2]",
    "[f-before ml=0 wt=1 cc=33 len=0]",
    "[f-added ml=0 wt=1 cc=33 len=1]",
    "[entry f 0 line=617070656e642d6f6e65 ts=generated]",
    "[file stage=f-append shape=generated marker=33 stamps=1 commands=append-one]",
    "[f-append1 status=0]",
    "[f-append1 ml=0 wt=1 cc=33 len=1]",
    "[file stage=f-append-wt0 hex=617070656e642d6f6e650a]",
    "[f-append0 status=0]",
    "[f-append0 ml=0 wt=0 cc=33 len=1]",
    "[a1-before ml=0 wt=1 cc=33 len=0]",
    "[a1-added ml=0 wt=1 cc=33 len=1]",
    "[entry a1 0 line=616263 ts=generated]",
    "[time stage=a1 bracket-ok=1]",
    "[file stage=a1-wt1 shape=add-preserved marker=33 stamps=1 commands=abc]",
    "[a1-write1 status=0]",
    "[a1-write1 ml=0 wt=1 cc=35 len=1]",
    "[a2-before ml=0 wt=1 cc=33 len=0]",
    "[a2-added ml=0 wt=1 cc=33 len=1]",
    "[entry a2 0 line=616263 ts=generated]",
    "[time stage=a2 bracket-ok=1]",
    "[file stage=a2-wt1 shape=add-preserved marker=33 stamps=1 commands=abc]",
    "[a2-write1 status=0]",
    "[a2-write1 ml=0 wt=1 cc=33 len=1]",
    "[file stage=a2-preserved match-same=1 bytes=16]",
    "[a2-write1b status=0]",
    "[a2-write1b ml=0 wt=1 cc=33 len=1]",
    "[a3-before ml=0 wt=0 cc=33 len=0]",
    "[a3-added ml=0 wt=0 cc=33 len=1]",
    "[entry a3 0 line=616263 ts=generated]",
    "[time stage=a3 bracket-ok=1]",
    "[file stage=a3-wt1 shape=add-preserved marker=33 stamps=1 commands=abc]",
    "[a3-write1 status=0]",
    "[a3-write1 ml=0 wt=1 cc=33 len=1]",
    "[a4-before ml=0 wt=0 cc=33 len=0]",
    "[a4-added ml=0 wt=0 cc=33 len=1]",
    "[entry a4 0 line=616263 ts=generated]",
    "[time stage=a4 bracket-ok=1]",
    "[file stage=a4-wt1 shape=add-preserved marker=33 stamps=1 commands=abc]",
    "[a4-write1 status=0]",
    "[a4-write1 ml=0 wt=1 cc=35 len=1]",
    "[a5-before ml=0 wt=1 cc=0 len=0]",
    "[a5-added ml=0 wt=1 cc=0 len=1]",
    "[entry a5 0 line=616263 ts=none]",
    "[time stage=a5 bracket-ok=1]",
    "[file stage=a5-wt1 hex=6162630a]",
    "[a5-write1 status=0]",
    "[a5-write1 ml=0 wt=1 cc=0 len=1]",
    "[a6-before ml=0 wt=1 cc=35 len=0]",
    "[a6-added ml=0 wt=1 cc=35 len=1]",
    "[entry a6 0 line=616263 ts=generated]",
    "[time stage=a6 bracket-ok=1]",
    "[file stage=a6-wt1 shape=add-preserved marker=35 stamps=1 commands=abc]",
    "[a6-write1 status=0]",
    "[a6-write1 ml=0 wt=1 cc=33 len=1]",
    "[a7-before ml=0 wt=1 cc=33 len=0]",
    "[a7-added ml=0 wt=1 cc=33 len=1]",
    "[entry a7 0 line=616263 ts=generated]",
    "[time stage=a7 bracket-ok=1]",
    "[file stage=a7-append shape=add-append marker=33 stamps=1 commands=abc]",
    "[a7-append1 status=0]",
    "[a7-append1 ml=0 wt=1 cc=35 len=1]",
    "[a8b-before ml=0 wt=1 cc=33 len=0]",
    "[a8b-added ml=0 wt=1 cc=33 len=1]",
    "[entry a8b 0 line=616263 ts=generated]",
    "[time stage=a8b bracket-ok=1]",
    "[a8b-added-report status=0]",
    "[a8b-added-report ml=0 wt=1 cc=33 len=1]",
    "[a8h-before ml=0 wt=1 cc=35 len=0]",
    "[a8h-added ml=0 wt=1 cc=35 len=1]",
    "[entry a8h 0 line=616263 ts=generated]",
    "[time stage=a8h bracket-ok=1]",
    "[a8h-added-report status=0]",
    "[a8h-added-report ml=0 wt=1 cc=35 len=1]",
    "[a8z-before ml=0 wt=1 cc=0 len=0]",
    "[a8z-added ml=0 wt=1 cc=0 len=1]",
    "[entry a8z 0 line=616263 ts=none]",
    "[time stage=a8z bracket-ok=1]",
    "[a8z-added-report status=0]",
    "[a8z-added-report ml=0 wt=1 cc=0 len=1]",
    "[a8w-before ml=0 wt=0 cc=33 len=0]",
    "[a8w-added ml=0 wt=0 cc=33 len=1]",
    "[entry a8w 0 line=616263 ts=generated]",
    "[time stage=a8w bracket-ok=1]",
    "[a8w-added-report status=0]",
    "[a8w-added-report ml=0 wt=0 cc=33 len=1]",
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
        print(f"Readline 8.3 history_comment_char write semantics pinned: {len(lines)} stages")


if __name__ == "__main__":
    main()
