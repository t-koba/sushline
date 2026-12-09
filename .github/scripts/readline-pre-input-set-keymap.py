#!/usr/bin/env python3
"""Measure pre-input rl_set_keymap selection and lifetime with pinned Readline 8.3-p6.

Active-map probe: the C fixture builds two independent keymaps with distinct
``a`` (0x61) bindings, starts the read in the first map, and installs
``rl_pre_input_hook`` before the first ``readline()`` call. The hook calls
``rl_set_keymap`` to select the second map on its first call only, so the first
``a`` keystroke dispatches the second map's command, which inserts ``BB`` (hex
``4242``). The first map's command would insert ``AA`` (hex ``4141``). A second
``readline()`` call then checks the selection's lifetime: GNU Readline keeps
the current map in emacs mode, so the second ``a`` also dispatches the second
map.

The driver requires two hook calls, one set-keymap selection, the second
command's dispatch on both reads, and acceptance of ``4242`` on both lines.
Only probe setup/linkage/identity, PTY timeouts, child failures, or missing
version/acceptance data fail outside those required markers.
"""

import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import selectors
import struct
import subprocess
import tempfile
import termios
import time


READLINE_SOURCE_SHA256 = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10
OUTPUT_LIMIT = 8192
DRAIN_QUIET_SECONDS = 0.1
DRAIN_MAX_SECONDS = 1


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def read_marker(report, name):
    prefix = name.encode("ascii") + b"="
    line = next((line for line in report.splitlines() if line.startswith(prefix)), None)
    require(line is not None, f"Missing {name} from probe report: {report!r}")
    value = line[len(prefix):]
    require(
        len(value) % 2 == 0 and all(byte in b"0123456789abcdef" for byte in value),
        f"Malformed {name}: {value!r}",
    )
    return value.decode("ascii")


def read_all_hex(report, name):
    prefix = name.encode("ascii") + b"="
    values = []
    for line in report.splitlines():
        if not line.startswith(prefix):
            continue
        value = line[len(prefix):]
        require(
            len(value) % 2 == 0 and all(byte in b"0123456789abcdef" for byte in value),
            f"Malformed {name}: {value!r}",
        )
        values.append(value.decode("ascii"))
    return values


def measure(probe, expected_library, env):
    master, slave = pty.openpty()
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        with selectors.DefaultSelector() as streams:
            child = subprocess.Popen(
                [probe], stdin=slave, stdout=slave, stderr=subprocess.PIPE, env=env,
            )
            os.close(slave)
            slave = -1
            os.set_blocking(master, False)
            os.set_blocking(child.stderr.fileno(), False)
            terminal, report = bytearray(), bytearray()
            streams.register(master, selectors.EVENT_READ, terminal)
            streams.register(child.stderr, selectors.EVENT_READ, report)

            def collect(key):
                try:
                    chunk = os.read(key.fd, 4096)
                except BlockingIOError:
                    return
                except OSError as error:
                    if key.fd != master or error.errno != errno.EIO:
                        raise
                    chunk = b""  # Linux PTY hangup
                if not chunk:
                    try:
                        streams.unregister(key.fileobj)
                    except KeyError:
                        pass
                    return
                key.data.extend(chunk)
                require(len(key.data) <= OUTPUT_LIMIT, "Excess set-keymap probe output")

            def wait_until(predicate, stage):
                deadline = time.monotonic() + STAGE_TIMEOUT
                while not predicate():
                    remaining = deadline - time.monotonic()
                    require(remaining > 0, f"Timed out during {stage}")
                    ready = streams.select(remaining)
                    require(ready, f"Timed out during {stage}")
                    for key, _ in ready:
                        collect(key)

            def drain_quiet(stage):
                deadline = time.monotonic() + DRAIN_MAX_SECONDS
                quiet_until = time.monotonic() + DRAIN_QUIET_SECONDS
                while streams.get_map() and time.monotonic() < deadline:
                    until = min(deadline, quiet_until)
                    ready = streams.select(max(0, until - time.monotonic()))
                    if not ready:
                        if time.monotonic() >= quiet_until:
                            break
                        continue
                    for key, _ in ready:
                        collect(key)
                    quiet_until = time.monotonic() + DRAIN_QUIET_SECONDS
                require(
                    len(terminal) <= OUTPUT_LIMIT and len(report) <= OUTPUT_LIMIT,
                    f"Excess output during {stage}",
                )

            def feed(data, stage):
                require(os.write(master, data) == len(data), f"Incomplete PTY input during {stage}")

            wait_until(lambda: b"hook> " in terminal, "initial prompt")
            initial_prompt = bytes(terminal)

            first_input_start = len(terminal)
            feed(b"a\r", "first key and acceptance")
            wait_until(
                lambda: b"first_accepted_hex=" in report
                and terminal.count(b"hook> ") >= 2,
                "second prompt",
            )
            first_input_stage = bytes(terminal[first_input_start:])

            second_input_start = len(terminal)
            feed(b"a\r", "second key and acceptance")
            wait_until(lambda: b"second_accepted_hex=" in report, "second line acceptance")
            child.wait(timeout=STAGE_TIMEOUT)
            drain_quiet("final redisplay")
            second_input_stage = bytes(terminal[second_input_start:])
            require(child.returncode == 0, f"Readline probe failed with status {child.returncode}")
    finally:
        # Popen's context manager waits before cleanup can kill a stalled child.
        if "child" in locals():
            if child.poll() is None:
                child.kill()
                child.wait()
            if child.stderr is not None:
                child.stderr.close()
        for fd in (master, slave):
            if fd >= 0:
                try:
                    os.close(fd)
                except OSError:
                    pass

    report_bytes = bytes(report)
    lines = report_bytes.splitlines()
    library_line = next((line for line in lines if line.startswith(b"library=")), None)
    require(library_line is not None, "The probe did not report its loaded library")
    loaded_library = Path(os.fsdecode(library_line.partition(b"=")[2])).resolve(strict=True)
    require(loaded_library == expected_library, "The probe did not load the pinned Readline library")
    require(b"pre_input_installed=1" in lines, "The probe did not install its pre-input hook")
    require(b"probe_maps_ready=1" in lines, "The probe did not build both keymaps")

    header_line = next((line for line in lines if line.startswith(b"header_version=")), None)
    require(header_line is not None, "The probe did not report its header version")
    runtime_line = next((line for line in lines if line.startswith(b"runtime_version=")), None)
    require(runtime_line is not None, "The probe did not report its runtime version")
    require(header_line.partition(b"=")[2] == b"0x0803", "The probe did not use Readline 8.3 headers")
    require(runtime_line.partition(b"=")[2] == b"0x0803", "The probe did not use Readline 8.3 runtime")

    hook_calls = [line for line in lines if line.startswith(b"hook_called=")]
    require(
        hook_calls == [b"hook_called=1", b"hook_called=2"],
        "The pre-input hook did not run once per read",
    )
    set_keymap_calls = [line for line in lines if line.startswith(b"set_keymap_called=")]
    require(
        set_keymap_calls == [b"set_keymap_called=1"],
        "The pre-input hook did not call rl_set_keymap exactly once",
    )
    selected_maps = [line for line in lines if line.startswith(b"selected_is_second=")]
    require(
        selected_maps == [b"selected_is_second=1", b"selected_is_second=1"],
        "The selected map did not remain current for the second read",
    )
    commands = [line for line in lines if line.startswith(b"command_called=")]
    require(
        commands == [b"command_called=second", b"command_called=second"],
        "The second map did not dispatch both first bytes",
    )
    command_key_lines = [line for line in lines if line.startswith(b"command_key=")]
    require(len(command_key_lines) == 2, "The probe did not report both command keys")
    command_keys = [int(line.partition(b"=")[2]) for line in command_key_lines]
    require(command_keys == [97, 97], "The selected map did not dispatch both `a` bytes")
    command_insert_hexes = read_all_hex(report_bytes, "command_insert_hex")
    require(
        command_insert_hexes == ["4242", "4242"],
        f"The second map did not insert BB on both reads: {command_insert_hexes!r}",
    )
    first_accepted_hex = read_marker(report_bytes, "first_accepted_hex")
    second_accepted_hex = read_marker(report_bytes, "second_accepted_hex")
    require(
        first_accepted_hex == "4242",
        f"The selected map did not dispatch the first byte: {first_accepted_hex!r}",
    )
    require(
        second_accepted_hex == "4242",
        f"The selected map did not remain current for the second read: {second_accepted_hex!r}",
    )

    return {
        "initial_prompt_hex": initial_prompt.hex(),
        "dispatched_key_hex": b"a".hex(),
        "hook_calls": 2,
        "set_keymap_called": True,
        "selected_is_second": [True, True],
        "command_called": ["second", "second"],
        "command_keys": command_keys,
        "command_insert_hexes": command_insert_hexes,
        "continued_input_hex": b"a\ra\r".hex(),
        "first_input_stage_hex": first_input_stage.hex(),
        "second_input_stage_hex": second_input_stage.hex(),
        "terminal_hex": (
            initial_prompt + first_input_stage + second_input_stage
        ).hex(),
        "first_accepted_hex": first_accepted_hex,
        "second_accepted_hex": second_accepted_hex,
        "header_version": header_line.partition(b"=")[2].decode("ascii"),
        "runtime_version": runtime_line.partition(b"=")[2].decode("ascii"),
        "loaded_library_path_check": "exact-cache-realpath",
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
        scratch_path = Path(scratch)
        probe = scratch_path / "readline-pre-input-set-keymap"
        inputrc = scratch_path / "inputrc"
        inputrc.write_text("set editing-mode emacs\nset enable-bracketed-paste off\n", encoding="ascii")
        env = {
            "PATH": os.defpath,
            "HOME": str(scratch_path),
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
    output = Path(os.environ.get("RUNNER_TEMP", tempfile.gettempdir())) / "readline_pre_input_set_keymap.json"
    output.write_text(serialized + "\n", encoding="ascii")
    print(serialized)
    print(f"report_path={output}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline pre-input set-keymap probe: {error}") from None
