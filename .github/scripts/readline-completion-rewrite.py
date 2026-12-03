#!/usr/bin/env python3
"""Measure typed-prefix and entry rewrites against direct GNU Readline."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tty


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def assert_gnu_export(stdout):
    marker = b"READLINE_ACCEPTED:"
    expected_accepted = b"READLINE_ACCEPTED:./real-\n"
    require(stdout.endswith(expected_accepted), "Unexpected GNU accepted line")
    marker_start = stdout.rfind(marker)
    require(marker_start >= 0, "Missing GNU accepted-line marker")
    expected_block = b"3\n./typed-name\n0:12\n./real-\n./real-one\n./real-two\n"
    prompt_terminator = b"\r\n"
    prompt_end = stdout.find(prompt_terminator, 0, marker_start)
    require(prompt_end >= 0, "Missing GNU prompt terminator before export")
    block_start = prompt_end + len(prompt_terminator)
    require(
        stdout[block_start:marker_start] == expected_block,
        "Unexpected complete GNU export block",
    )


def self_test_export_records():
    output = (
        b"readline_release=8.3\nreadline_library=/pinned/libreadline.so\n"
        b"\r\n3\n./typed-name\n0:12\n./real-\n./real-one\n./real-two\n"
        b"READLINE_ACCEPTED:./real-\n"
    )
    assert_gnu_export(output)
    mutations = [
        (
            output.replace(b"\r\n3\n", b"\r\nunexpected-record\n3\n", 1),
            "leading record",
        ),
        (
            output.replace(b"\r\n3\n", b"\r\nunexpected-record\r\n3\n", 1),
            "leading CRLF record",
        ),
    ]
    for injected, label in (
        (b"./real-unrelated\n", "candidate"),
        (b"unexpected-record\n", "non-candidate record"),
        (b"\x1b[0m", "SGR reset"),
    ):
        mutations.append(
            (output.replace(b"./real-two\n", b"./real-two\n" + injected, 1), label)
        )
    for mutated, label in mutations:
        try:
            assert_gnu_export(mutated)
        except SystemExit:
            pass
        else:
            raise SystemExit(f"GNU export validator accepted an injected {label}")


def measure(label, argv, cwd, env):
    master, slave = os.openpty()
    try:
        # Preload raw input so neither editor depends on a prompt handshake.
        tty.setraw(slave)
        os.write(master, b"./typed-name\x0f\t\r")
        result = subprocess.run(
            argv, cwd=cwd, env=env, stdin=slave, capture_output=True, timeout=10,
        )
    except subprocess.TimeoutExpired as error:
        print(f"{label}: timeout\nstdout={error.stdout!r}\nstderr={error.stderr!r}")
        raise SystemExit(f"{label} did not finish within 10 seconds") from None
    finally:
        os.close(slave)
        os.close(master)
    print(f"{label}: exit={result.returncode}\nstdout={result.stdout!r}\nstderr={result.stderr!r}")
    return result


def run(harness):
    self_test_export_records()
    require(os.environ.get("READLINE_ORACLE_VERSION") == "8.3", "Readline 8.3 is required")
    prefix = Path.home() / ".cache/sushline/readline-oracle"
    include = prefix / "include"
    library = prefix / "lib/libreadline.so"
    require(
        (include / "readline/readline.h").is_file() and library.is_file(),
        "The pinned Readline headers and shared library are required",
    )
    expected_library = library.resolve()
    require(
        expected_library.parent == library.parent.resolve(),
        "Unexpected Readline library location",
    )
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        probe = root / "probe"
        subprocess.run(
            [
                "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror", f"-I{include}",
                f"-Wl,-rpath,{library.parent}", Path(__file__).with_suffix(".c"), library,
                "-ldl", "-o", probe,
            ],
            check=True,
        )
        cwd = root / "cwd"
        cwd.mkdir()
        for name in ("real-one", "real-two", "other"):
            (cwd / name).touch()
        inputrc = root / "inputrc"
        inputrc.write_text(
            'set enable-bracketed-paste off\nset match-hidden-files off\nset mark-directories on\n'
            '"\\C-o": export-completions\n"\\C-i": complete\n',
            encoding="ascii",
        )
        env = {"LC_ALL": "C", "TERM": "dumb", "INPUTRC": str(inputrc), "SUSHLINE_PROMPT": "probe> "}
        gnu = measure("GNU Readline prefix", [probe], cwd, env)
        sushline = measure("Sushline default hooks", [harness], cwd, env)
        entry_cwd = root / "entry-cwd"
        entry_cwd.mkdir()
        (entry_cwd / os.fsdecode(b".raw-\xff")).touch()
        (entry_cwd / "other").touch()
        gnu_entry = measure("GNU Readline prefix and entry", [probe, "--entry"], entry_cwd, env)

    prefix_call = b"rewrite_word=typed-name length=10"
    entry_calls = [
        b"rewrite_entry=. length=1",
        b"rewrite_entry=.. length=2",
        b"rewrite_entry=.raw-\xff length=6",
        b"rewrite_entry=other length=5",
    ]
    require(sushline.returncode == 0, "Sushline failed")
    for result, expected_entries in [(gnu, []), (gnu_entry, entry_calls)]:
        require(result.returncode == 0, "GNU Readline probe failed")
        lines = result.stdout.splitlines()
        require(
            len(lines) >= 2 and lines[0] == b"readline_release=8.3",
            "Missing GNU Readline runtime identity or unexpected version",
        )
        key, _, loaded = lines[1].partition(b"=")
        require(
            key == b"readline_library" and Path(os.fsdecode(loaded)).resolve() == expected_library,
            "The probe did not load the pinned GNU Readline library",
        )
        # Each scan receives the typed prefix first, then the basenames in filesystem order.
        calls = result.stderr.splitlines()
        scan_size = 1 + len(expected_entries)
        require(len(calls) == scan_size * 2, "Unexpected number of rewrite callbacks")
        for offset in (0, scan_size):
            require(calls[offset] == prefix_call, "The prefix hook did not receive the basename")
            require(
                sorted(calls[offset + 1:offset + scan_size]) == sorted(expected_entries),
                "The entry hook did not receive each raw basename",
            )
        # Both fixtures export the rewritten prefix and matches. GNU does not
        # append a slash to the alias for . (the alias itself is not a directory).
        assert_gnu_export(result.stdout)
    require(
        b"\n0\n./typed-name\n0:12\n" in sushline.stdout
        and sushline.stdout.endswith(b"SUSHLINE_ACCEPTED:./typed-name\n"),
        "Sushline did not report zero matches and accept the unchanged input",
    )


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        self_test_export_records()
    elif len(sys.argv) == 2:
        run(Path(sys.argv[1]).resolve(strict=True))
    else:
        raise SystemExit(f"Usage: {sys.argv[0]} <sushline-harness> | --self-test")
