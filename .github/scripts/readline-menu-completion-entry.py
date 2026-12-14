#!/usr/bin/env python3
"""Measure rl_menu_completion_entry_function calls during menu completion."""

import os
from pathlib import Path
import subprocess
import tempfile
import tty


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def run_case(probe, env, expected_library, mode, keys, cwd=None):
    master, slave = os.openpty()
    try:
        tty.setraw(slave)
        os.write(master, keys + b"\r")
        result = subprocess.run(
            [probe, mode],
            stdin=slave,
            capture_output=True,
            timeout=10,
            env=env,
            cwd=cwd,
        )
    except subprocess.TimeoutExpired as error:
        print(f"GNU Readline menu-entry {mode}: timeout\nstdout={error.stdout!r}\nstderr={error.stderr!r}")
        raise SystemExit("GNU Readline menu-entry probe did not finish") from None
    finally:
        os.close(slave)
        os.close(master)
    print(
        f"GNU Readline menu-entry {mode} keys={keys!r}: exit={result.returncode}\n"
        f"stdout={result.stdout!r}\n"
        f"stderr={result.stderr!r}"
    )
    require(result.returncode == 0, "GNU Readline menu-entry probe failed")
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
    marker = b"READLINE_ACCEPTED:"
    require(marker in result.stdout, f"Missing accepted line: {result.stdout!r}")
    accepted = result.stdout.split(marker, 1)[1].splitlines()[0]
    entries = [
        line for line in result.stderr.splitlines() if line.startswith(b"menu_entry ")
    ]
    print(f"menu_entry_case={mode} accepted={accepted!r} entries={entries!r}")
    return accepted, entries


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
        _accepted, entries = run_case(probe, env, expected_library, "menu", b"al\t\t\t\t")
        require(entries, "The menu-entry generator did not run during menu completion")
        run_case(probe, env, expected_library, "menu-first", b"al\t")
        run_case(probe, env, expected_library, "menu-backward", b"al\t\x1b[Z\x1b[Z")
        run_case(probe, env, expected_library, "possible", b"al\t\t")
        run_case(probe, env, expected_library, "menu-unique", b"on\t")
        space_accepted, space_entries = run_case(
            probe, env, expected_library, "menu-space", b"al\t"
        )
        require(
            space_entries, "The space menu-entry generator did not run"
        )
        filename_accepted, filename_entries = run_case(
            probe, env, expected_library, "menu-filename", b"al\t"
        )
        require(
            filename_entries, "The filename menu-entry generator did not run"
        )
        require(
            any(b"filename_desired=1" in line for line in filename_entries),
            f"GNU did not observe filename completion desired: {filename_entries!r}",
        )
        require(
            filename_accepted == space_accepted == b"al fa ",
            f"GNU menu-entry insertion stays raw with filename desired set: "
            f"space={space_accepted!r} filename={filename_accepted!r}",
        )
        print(
            f"menu_filename_case=space accepted={space_accepted!r} "
            f"filename accepted={filename_accepted!r}"
        )
        dir_root = root / "menu-dirs"
        dir_root.mkdir(exist_ok=True)
        (dir_root / "aldir").mkdir(exist_ok=True)
        filename_dir_accepted, filename_dir_entries = run_case(
            probe, env, expected_library, "menu-filename-dir", b"al\t", cwd=dir_root
        )
        require(
            filename_dir_entries,
            "The filename directory menu-entry generator did not run",
        )
        require(
            any(b"filename_desired=1" in line for line in filename_dir_entries),
            f"GNU did not observe filename completion desired: {filename_dir_entries!r}",
        )
        require(
            filename_dir_accepted == b"aldir/",
            f"GNU filename menu insertion did not mark the directory: "
            f"{filename_dir_accepted!r}",
        )
        plain_dir_accepted, plain_dir_entries = run_case(
            probe, env, expected_library, "menu-plain-dir", b"al\t", cwd=dir_root
        )
        require(
            plain_dir_entries,
            "The plain directory menu-entry generator did not run",
        )
        require(
            plain_dir_accepted == b"aldir ",
            f"GNU plain menu insertion did not append a space: {plain_dir_accepted!r}",
        )
        print(
            f"menu_dir_case=filename accepted={filename_dir_accepted!r} "
            f"plain accepted={plain_dir_accepted!r}"
        )
    print("Readline 8.3-p6: pinned linkage verified; menu-completion generator calls recorded")


if __name__ == "__main__":
    run()
