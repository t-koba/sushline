#!/usr/bin/env python3
"""Measure filesystem export records with visible-stats and mark-directories on."""

import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import tty


SPECIAL_CANDIDATES = (
    b"./match-fifo",
    b"./match-link-dir",
    b"./match-link-file",
    b"./match-socket",
)


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def measure(label, executable, cwd, env):
    master, slave = os.openpty()
    try:
        # Supply a fixed raw PTY input; pipes capture the output without newline conversion.
        tty.setraw(slave)
        os.set_blocking(master, False)
        keys = b"probe ./mat\x0f\r"
        require(os.write(master, keys) == len(keys), f"{label}: short PTY write")
        result = subprocess.run(
            [executable], cwd=cwd, env=env, stdin=slave, capture_output=True, timeout=10,
        )
    except subprocess.TimeoutExpired as error:
        print(f"{label}: timeout\nstdout={error.stdout!r}\nstderr={error.stderr!r}")
        raise SystemExit(f"{label} did not finish within 10 seconds") from None
    finally:
        os.close(slave)
        os.close(master)
    print(f"{label}: exit={result.returncode}\nstdout={result.stdout!r}\nstderr={result.stderr!r}")
    require(result.returncode == 0, f"{label} failed")
    return result.stdout


def gnu_records(stdout, expected_library):
    version, _, rest = stdout.partition(b"\n")
    library_line, _, stdout = rest.partition(b"\n")
    require(version == b"readline_release=8.3", "Unexpected GNU Readline runtime version")
    key, _, loaded = library_line.partition(b"=")
    require(
        key == b"readline_library" and loaded and Path(os.fsdecode(loaded)).resolve() == expected_library,
        "The probe did not load the pinned GNU Readline library",
    )
    records, _, accepted = stdout.partition(b"\r\n")[2].partition(b"READLINE_ACCEPTED:")
    require(accepted == b"probe ./mat\n", "Unexpected GNU Readline accepted line")
    return records


def sushline_records(stdout):
    # Sushline redraws after export; the record block ends before that redraw.
    records, redraw, tail = stdout.partition(b"\r\n")[2].partition(b"\x1b[")
    require(redraw, "Missing Sushline redraw after export")
    display, _, accepted = tail.partition(b"\r\n")
    require(
        b"\n" not in display and accepted == b"SUSHLINE_ACCEPTED:probe ./mat\n",
        "Unexpected Sushline redraw or accepted line",
    )
    return records


def special_candidates(label, records):
    # The count includes the common prefix. Do not assign markers to types.
    header = b"5\n./mat\n6:11\n./match-\n"
    require(records.startswith(header), f"{label}: unexpected export header")
    require(records.endswith(b"\n"), f"{label}: unterminated export record")
    found = []
    seen = set()
    markers = (b"*", b"/", b"@", b"|", b"=")
    for row in records[len(header):-1].split(b"\n"):
        name = row[:-1] if row[-1:] in markers else row
        require(
            name in SPECIAL_CANDIDATES and name not in seen,
            f"{label}: unexpected or duplicate candidate record {row!r}",
        )
        seen.add(name)
        found.append((name, row))
    order = tuple(name for name, _ in found)
    require(order == SPECIAL_CANDIDATES, f"{label}: unexpected candidate order {order!r}")
    return dict(found)


def run(harness):
    require(os.environ.get("READLINE_ORACLE_VERSION") == "8.3", "Readline 8.3 is required")
    prefix = Path.home() / ".cache/sushline/readline-oracle"
    include = prefix / "include"
    library = prefix / "lib/libreadline.so"
    require(
        (include / "readline/readline.h").is_file() and library.is_file(),
        "The pinned Readline headers and shared library are required",
    )
    expected_library = library.resolve()
    require(expected_library.parent == library.parent.resolve(), "Unexpected Readline library location")

    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        probe = root / "probe"
        subprocess.run(
            [
                "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror", f"-I{include}",
                f"-Wl,-rpath,{library.parent}", Path(__file__).with_suffix(".c"), library,
                "-ldl", "-o", probe,
            ],
            check=True, timeout=10,
        )
        cwd = root / "cwd"
        cwd.mkdir()
        (cwd / "match-dir").mkdir()
        for name, mode in [("match-file", 0o644), ("match-run", 0o755)]:
            (cwd / name).touch()
            (cwd / name).chmod(mode)
        inputrc = root / "inputrc"
        config = (
            'set enable-bracketed-paste off\n'
            'set visible-stats on\n'
            'set mark-directories on\n'
            '"\\C-o": export-completions\n'
        )
        inputrc.write_text(config, encoding="ascii")
        env = {"LC_ALL": "C", "TERM": "dumb", "INPUTRC": str(inputrc), "SUSHLINE_PROMPT": "probe> "}
        gnu = gnu_records(measure("GNU Readline", probe, cwd, env), expected_library)
        sushline = sushline_records(measure("Sushline", harness, cwd, env))
        normal = b"4\n./mat\n6:11\n./match-\n./match-dir/\n./match-file\n./match-run*\n"
        require(gnu == normal, "Unexpected GNU Readline export records")
        require(sushline == normal, "Unexpected Sushline export records")

        # Keep symlink targets out of the candidate set and leave the normal fixture intact.
        special = root / "special"
        special.mkdir()
        (special / "target-dir").mkdir()
        (special / "target-file").touch()
        (special / "match-link-dir").symlink_to("target-dir")
        (special / "match-link-file").symlink_to("target-file")
        os.mkfifo(special / "match-fifo")
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
            sock.bind(str(special / "match-socket"))
            for setting in ("off", "on"):
                case = f"mark-symlinked-directories {setting}"
                inputrc.write_text(f"{config}set {case}\n", encoding="ascii")
                gnu_label = f"GNU Readline ({case})"
                sushline_label = f"Sushline ({case})"
                gnu = gnu_records(measure(gnu_label, probe, special, env), expected_library)
                sushline = sushline_records(measure(sushline_label, harness, special, env))
                gnu_rows = special_candidates(gnu_label, gnu)
                sushline_rows = special_candidates(sushline_label, sushline)
                print(f"Special-file export records ({case}; mark-directories on):")
                print(f"{'GNU Readline':<26} Sushline")
                for name in SPECIAL_CANDIDATES:
                    print(f"{gnu_rows[name]!r:<26} {sushline_rows[name]!r}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"Usage: {sys.argv[0]} <sushline-harness>")
    run(Path(sys.argv[1]).resolve(strict=True))
