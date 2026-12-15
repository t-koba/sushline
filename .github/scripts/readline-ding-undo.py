#!/usr/bin/env python3
"""Check rl_ding and rl_do_undo behavior in GNU Readline 8.3-p6 hooks."""

import os
from pathlib import Path
import pty
import select
import subprocess
import tempfile
import time


SOURCE = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10
OUTPUT_LIMIT = 16384


def measure(probe, library, env):
    master, slave = pty.openpty()
    output = bytearray()

    def expect(marker):
        deadline = time.monotonic() + STAGE_TIMEOUT
        while marker not in output:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([master], [], [], remaining)[0]:
                raise SystemExit(f"Timeout waiting for {marker!r}: {output!r}")
            chunk = os.read(master, 4096)
            if not chunk or len(output) + len(chunk) > OUTPUT_LIMIT:
                raise SystemExit("Missing or excessive ding/undo probe output")
            output.extend(chunk)

    try:
        # No setraw: the probe's rl_ding measurements require Readline to prep the terminal itself.
        child = subprocess.Popen([probe, library], stdin=slave, stdout=slave, stderr=slave, env=env)
        try:
            expect(b"s> ")
            expect(b"[startup ding=0 line= point=0 mark=0]")
            expect(b"[startup undo0=0 line= point=0]")
            expect(b"[startup ins=5 undo1=1 line= point=0]")
            os.write(master, b"\r")
            expect(b"[line1=]")
            if output.count(7) < 1:
                raise SystemExit(f"Expected an audible bell in the startup read: {output!r}")
            expect(b"p> ")
            expect(b"[preinput ins=5 ding=0 undo=1 line= point=0]")
            os.write(master, b"\r")
            expect(b"[line2=]")
            expect(b"c> ")
            os.write(master, b"ab\x01\x06\x0e")
            expect(b"[cmd ins=2 ding=0 undo=1 line=ab point=1]")
            os.write(master, b"\r")
            expect(b"[line3=6162]")
            expect(b"g> ")
            os.write(master, b"\x10")
            expect(b"[group undo=1,1 line=base point=4]")
            os.write(master, b"\r")
            expect(b"[line4=62617365]")
            expect(b"v> ")
            expect(b"[visible ding=0 ins=1 line=v point=1]")
            os.write(master, b"\r")
            expect(b"[line5=76]")
            visible_start = output.find(b"[line4=62617365]") + len(b"[line4=62617365]")
            visible_segment = bytes(output[visible_start:output.find(b"[line5=76]")])
            if b"\x1b[?5h" not in visible_segment or b"\x1b[?5l" not in visible_segment:
                raise SystemExit(f"Visible bell-style ding did not flash the terminal: {visible_segment!r}")
            if 7 in visible_segment:
                raise SystemExit(f"Visible bell-style ding emitted BEL bytes: {visible_segment!r}")
            bells_before_event = output.count(7)
            expect(b"e> ")
            expect(b"[event ins=5 ding=0 undo=1 line= point=0]")
            if output.count(7) < bells_before_event + 1:
                raise SystemExit(f"Expected an audible bell in the event read: {output!r}")
            os.write(master, b"\r")
            expect(b"[line6=]")
            expect(b"u> ")
            os.write(master, b"\x12")
            expect(b"[ungroup undo=1,1 line=baseAB point=6]")
            os.write(master, b"\r")
            expect(b"[line7=626173654142]")
            expect(b"s8> ")
            expect(b"[startup_group base=4 ab=2 cd=2 undo=1 line=base point=4]")
            os.write(master, b"\r")
            expect(b"[line8=62617365]")
            expect(b"s9> ")
            expect(b"[startup_ungroup base=4 ab=2 cd=2 undo=1 line=baseAB point=6]")
            os.write(master, b"\r")
            expect(b"[line9=626173654142]")
            expect(b"p10> ")
            expect(b"[preinput_group base=4 ab=2 cd=2 undo=1 line=base point=4]")
            os.write(master, b"\r")
            expect(b"[line10=62617365]")
            expect(b"p11> ")
            expect(b"[preinput_ungroup base=4 ab=2 cd=2 undo=1 line=baseAB point=6]")
            os.write(master, b"\r")
            expect(b"[line11=626173654142]")
            expect(b"e12> ")
            expect(b"[event_group base=4 ab=2 cd=2 undo=1 line=base point=4]")
            os.write(master, b"\r")
            expect(b"[line12=62617365]")
            expect(b"e13> ")
            expect(b"[event_ungroup base=4 ab=2 cd=2 undo=1 line=baseAB point=6]")
            os.write(master, b"\r")
            expect(b"[line13=626173654142]")
            expect(b"[done]")
            if child.wait(timeout=STAGE_TIMEOUT):
                raise SystemExit(f"Ding/undo probe failed: {output!r}")
        finally:
            child.kill()
            child.wait(timeout=STAGE_TIMEOUT)
    finally:
        os.close(master)
        os.close(slave)
    print(f"Readline 8.3 (exact library realpath): {bytes(output)!r}")


def main():
    prefix = Path.home().resolve() / ".cache/sushline/readline-oracle"
    include = prefix / "include"
    header = include / "readline/readline.h"
    library = prefix / "lib/libreadline.so"
    flags = "--with-shared-termcap-library"
    if not (
        os.environ.get("READLINE_ORACLE_VERSION") == "8.3"
        and os.environ.get("READLINE_ORACLE_PATCHLEVEL") == "6"
        and os.environ.get("READLINE_ORACLE_SHA256") == SOURCE
        and os.environ.get("READLINE_ORACLE_CONFIGURE_FLAGS") == flags
        and (prefix / "build-source").read_text().split()[:2] == ["8.3-p6", SOURCE]
        and (prefix / "build-configuration").read_text().split()
        == ["configure-accepted-v1", f"--prefix={prefix}", flags]
        and header.is_file() and header.resolve().is_relative_to(include)
        and library.is_file() and library.resolve().parent == library.parent
    ):
        raise SystemExit("Requires the pinned Readline 8.3-p6 cache and configuration")
    run_probe(include, library)


def run_probe(include, library):
    with tempfile.TemporaryDirectory() as scratch:
        probe = Path(scratch) / "ding-undo"
        inputrc = Path(scratch) / "inputrc"
        inputrc.write_text("set editing-mode emacs\nset enable-bracketed-paste off\n")
        env = dict(PATH=os.defpath, HOME=scratch, LC_ALL="C.UTF-8", TERM="xterm-256color", INPUTRC=str(inputrc))
        subprocess.run([
            "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror",
            f"-I{include}", f"-Wl,-rpath,{library.parent}",
            Path(__file__).with_suffix(".c"), library, "-ldl", "-o", probe,
        ], check=True, timeout=15, env=env)
        measure(probe, library.resolve(strict=True), env)


if __name__ == "__main__":
    main()
