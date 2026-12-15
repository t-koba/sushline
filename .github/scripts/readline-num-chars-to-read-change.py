#!/usr/bin/env python3
"""Measure changing rl_num_chars_to_read inside blocking GNU Readline 8.3-p6."""

import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import struct
import subprocess
import tempfile
import termios
import tty


READLINE_SOURCE_SHA256 = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10
TIMEOUT_MESSAGE = "Timed out during blocking readline"
OUTPUT_LIMIT = 8192
INPUT_BOUND = 16
INPUT = b"a\x0fb\x0fcd\x0f\r"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def markers(report, name):
    prefix = name.encode("ascii") + b"="
    return [line[len(prefix):] for line in report.splitlines() if line.startswith(prefix)]


def decimal(value, name):
    require(value.isdigit(), f"Malformed {name}: {value!r}")
    return int(value.decode("ascii"))


def hex_bytes(value, name):
    require(
        value and len(value) % 2 == 0
        and all(byte in b"0123456789abcdef" for byte in value),
        f"Malformed {name}: {value!r}",
    )
    return bytes.fromhex(value.decode("ascii"))


def drain_terminal(master):
    os.set_blocking(master, False)
    output = bytearray()
    while True:
        try:
            chunk = os.read(master, 4096)
        except BlockingIOError:
            break
        except OSError as error:
            if error.errno == errno.EIO:
                break
            raise
        if not chunk:
            break
        output.extend(chunk)
        require(len(output) <= OUTPUT_LIMIT, "Excess terminal output from cutoff-change probe")
    return bytes(output)


def measure(probe, expected_library, env):
    master, slave = pty.openpty()
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        tty.setraw(slave)
        require(len(INPUT) <= INPUT_BOUND, "Refusing unbounded cutoff-change input")
        require(os.write(master, INPUT) == len(INPUT), "Incomplete cutoff-change PTY input")
        try:
            result = subprocess.run(
                [probe], stdin=slave, stdout=slave, stderr=subprocess.PIPE,
                env=env, timeout=STAGE_TIMEOUT, check=False,
            )
        except subprocess.TimeoutExpired:
            raise SystemExit(TIMEOUT_MESSAGE) from None
        os.close(slave)
        slave = -1
        terminal = drain_terminal(master)
    finally:
        for fd in (master, slave):
            if fd >= 0:
                try:
                    os.close(fd)
                except OSError:
                    pass

    report = result.stderr
    require(len(report) <= OUTPUT_LIMIT, "Excess cutoff-change probe report")
    require(result.returncode == 0, f"Readline probe failed with status {result.returncode}")
    def one(name):
        values = markers(report, name)
        require(len(values) == 1, f"Expected one {name} marker, found {len(values)}")
        return values[0]

    library = Path(os.fsdecode(one("library"))).resolve(strict=True)
    require(library == expected_library, "The probe did not load the exact pinned Readline library")
    header = one("header_version")
    runtime = one("runtime_version")
    require(header == b"0x0803", "The probe did not use Readline 8.3 headers")
    require(runtime == b"0x0803", "The probe did not use Readline 8.3 runtime")

    callback_ids = [decimal(value, "cutoff_callback_called") for value in markers(report, "cutoff_callback_called")]
    require(callback_ids and callback_ids == list(range(1, len(callback_ids) + 1)), "Malformed callback sequence")
    require(len(callback_ids) <= 3, f"Unexpected callback count: {len(callback_ids)}")
    cutoff_initial = decimal(one("cutoff_initial"), "cutoff_initial")
    cutoff_final = decimal(one("cutoff_final"), "cutoff_final")
    cutoff_before = [decimal(value, "cutoff_before") for value in markers(report, "cutoff_before")]
    cutoff_after = [decimal(value, "cutoff_after") for value in markers(report, "cutoff_after")]
    line_before = [hex_bytes(value, "line_before_hex").hex() for value in markers(report, "line_before_hex")]
    line_after = [hex_bytes(value, "line_after_hex").hex() for value in markers(report, "line_after_hex")]
    require(cutoff_initial == 2, f"Unexpected initial cutoff: {cutoff_initial}")
    require(cutoff_before[0] == 2 and cutoff_after[0] == 4, "The first callback did not change cutoff 2 to 4")
    require(len(cutoff_before) == len(callback_ids) == len(cutoff_after), "Mismatched callback cutoff markers")
    require(len(line_before) == len(callback_ids) == len(line_after), "Mismatched callback line markers")
    accepted = hex_bytes(one("accepted_hex"), "accepted_hex")
    require(b"cutoff> " in terminal, "The terminal prompt was not visible")

    if accepted == b"ab" and len(callback_ids) == 1:
        outcome = "captured-at-2"
    elif accepted == b"abcd" and len(callback_ids) == 2:
        outcome = "live-revised-to-4"
    elif len(callback_ids) == 3:
        outcome = "no-automatic-accept-before-sentinel"
    else:
        outcome = "other-observed-outcome"
    require(
        outcome == "live-revised-to-4",
        f"Pinned cutoff-change outcome not observed: {outcome} "
        f"(accepted={accepted!r}, callbacks={len(callback_ids)})",
    )

    return {
        "input_hex": INPUT.hex(),
        "terminal_hex": terminal.hex(),
        "cutoff_initial": cutoff_initial,
        "cutoff_final": cutoff_final,
        "callback_count": len(callback_ids),
        "callback_cutoff_before": cutoff_before,
        "callback_cutoff_after": cutoff_after,
        "callback_line_before_hex": line_before,
        "callback_line_after_hex": line_after,
        "accepted_hex": accepted.hex(),
        "accepted_length": len(accepted),
        "observed_outcome": outcome,
        "sentinel_callback_observed": len(callback_ids) == 3,
        "header_version": header.decode("ascii"),
        "runtime_version": runtime.decode("ascii"),
        "loaded_library_path_check": "exact-cache-realpath",
        "input_bound_bytes": INPUT_BOUND,
        "output_limit_bytes": OUTPUT_LIMIT,
        "stage_timeout_seconds": STAGE_TIMEOUT,
    }


def main():
    require(
        os.environ.get("READLINE_ORACLE_VERSION") == "8.3"
        and os.environ.get("READLINE_ORACLE_PATCHLEVEL") == "6"
        and os.environ.get("READLINE_ORACLE_SHA256") == READLINE_SOURCE_SHA256,
        "Requires the pinned Readline 8.3-p6 source and exact SHA-256",
    )
    prefix = Path.home().resolve() / ".cache/sushline/readline-oracle"
    include = prefix / "include"
    header = include / "readline/readline.h"
    library = prefix / "lib/libreadline.so"
    source = (prefix / "build-source").read_text(encoding="ascii").split()
    require(
        header.is_file() and header.resolve().is_relative_to(include)
        and library.is_file() and library.resolve().parent == library.parent
        and len(source) >= 2 and source[0] == "8.3-p6" and source[1] == READLINE_SOURCE_SHA256,
        "The exact pinned Readline headers, source marker, and shared library are required",
    )
    configure = (prefix / "build-configuration").read_text(encoding="ascii").split()
    expected_configure = [
        "configure-accepted-v1", f"--prefix={prefix}",
        os.environ.get("READLINE_ORACLE_CONFIGURE_FLAGS", ""),
    ]
    require(configure == expected_configure, "The pinned Readline configuration marker does not match")

    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        probe = root / "readline-num-chars-to-read-change"
        inputrc = root / "inputrc"
        inputrc.write_text("set editing-mode emacs\nset enable-bracketed-paste off\n", encoding="ascii")
        env = {
            "PATH": os.defpath,
            "HOME": str(root),
            "LC_ALL": "C.UTF-8",
            "TERM": "xterm-256color",
            "INPUTRC": str(inputrc),
        }
        subprocess.run(
            [
                "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror",
                f"-I{include}", f"-Wl,-rpath,{library.parent}",
                Path(__file__).with_suffix(".c"), library, "-ldl", "-o", probe,
            ],
            check=True,
            timeout=15,
            env=env,
        )
        result = measure(probe, library.resolve(strict=True), env)

    result.update({
        "readline_release": "8.3",
        "readline_patchlevel": 6,
        "readline_source_sha256": READLINE_SOURCE_SHA256,
        "readline_configuration": "configure-accepted-v1 --with-shared-termcap-library",
    })
    serialized = json.dumps(result, sort_keys=True, separators=(",", ":"))
    output = Path(os.environ.get("RUNNER_TEMP", tempfile.gettempdir())) / "readline_num_chars_to_read_change.json"
    output.write_text(serialized + "\n", encoding="ascii")
    print(serialized)
    print(f"report_path={output}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline cutoff-change probe: {error}") from None
