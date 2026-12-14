#!/usr/bin/env python3
"""Probe startup, pre-input and idle event hooks with Readline 8.3-p6.

Idle hooks redraw before input, then yield to a rebound Ctrl-A or finish without input.
Startup must show only the new prompt and accept cab for abxc LF.
Pre-input hook outcomes are observational; missing markers are recorded.
Stuff-startup queues B before the read, S at startup, then P, Ctrl-A, >, CR,
T, CR at pre-input, accepting >BSP then T. Stuff-idle queues B before the
read and I, Ctrl-A, >, CR, T, CR at the first idle tick, accepting >BI then T.
"""

import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import re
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


def read_optional_marker(report, name, pattern):
    """Return the last ``name=`` value or None when the marker is absent.

    A present but malformed marker still fails: absence is the recorded
    negative outcome, corruption is a probe-report error.
    """
    prefix = name.encode("ascii") + b"="
    matches = [line for line in report.splitlines() if line.startswith(prefix)]
    if not matches:
        return None
    value = matches[-1][len(prefix):]
    require(re.fullmatch(pattern, value) is not None, f"Malformed {name}: {matches[-1]!r}")
    return value.decode("ascii")


def read_optional_hex(report, name):
    prefix = name.encode("ascii") + b"="
    line = next((line for line in report.splitlines() if line.startswith(prefix)), None)
    if line is None:
        return None
    value = line[len(prefix):]
    require(
        len(value) % 2 == 0 and all(byte in b"0123456789abcdef" for byte in value),
        f"Malformed {name}: {value!r}",
    )
    return value.decode("ascii")


def measure(probe, expected_library, env, *, mode=None):
    master, slave = pty.openpty()
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        with selectors.DefaultSelector() as streams:
            args = [probe, mode] if mode else [probe]
            child = subprocess.Popen(
                args, stdin=slave, stdout=slave, stderr=subprocess.PIPE, env=env,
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
                require(len(key.data) <= OUTPUT_LIMIT, "Excess pre-input-hook probe output")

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

            if mode == "startup":
                wait_until(lambda: b"new> " in terminal or b"old> " in terminal, "initial prompt")
                initial_prompt = bytes(terminal)
                feed(b"abxc\n", "startup binding and acceptance")
            elif mode in ("event", "event-done"):
                done = mode == "event-done"
                # Both streams may be coalesced or arrive in either order.
                wait_until(
                    lambda: b"event> idle" in terminal and b"event_done=" in report,
                    f"{mode} redisplay before input",
                )
                before_input = bytes(terminal)
                event_input = b"" if done else b"\x01ab\r"
                if event_input:
                    feed(event_input, "event binding and acceptance")
            elif mode in ("stuff-startup", "stuff-idle"):
                # All input arrives via rl_stuff_char; feed nothing. The idle
                # hook fires while the read waits for input.
                wait_until(
                    lambda: b"accepted2_hex=" in report,
                    f"{mode} stuffed acceptance",
                )
            else:
                wait_until(
                    lambda: b"hook> " in terminal or b"pre-input> " in terminal,
                    "initial prompt",
                )
                initial_prompt = bytes(terminal)
                prompt_update_start = len(terminal)
                # The hook is called before input. Capture any redisplay caused by
                # its rl_set_prompt call without waiting on optional hook markers.
                drain_quiet("pre-input prompt update")
                pre_input_prompt_stage = bytes(terminal[prompt_update_start:])
                hook_start = len(terminal)
                # Safe no-op first key under the normal map (beginning-of-line on
                # an empty line). Do not wait for any hook/bind/command marker:
                # absence is the negative outcome to record, not a timeout.
                feed(b"\x01", "safe no-op first key")
                drain_quiet("first-key redisplay")
                hook_stage = bytes(terminal[hook_start:])

                continue_start = len(terminal)
                feed(b"ab\r", "ordinary input and acceptance")
            if mode not in ("stuff-startup", "stuff-idle"):
                wait_until(lambda: b"accepted_hex=" in report, "line acceptance")
            child.wait(timeout=STAGE_TIMEOUT)
            drain_quiet("final redisplay")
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

    header_line = next((line for line in lines if line.startswith(b"header_version=")), None)
    require(header_line is not None, "The probe did not report its header version")
    runtime_line = next((line for line in lines if line.startswith(b"runtime_version=")), None)
    require(runtime_line is not None, "The probe did not report its runtime version")
    require(header_line.partition(b"=")[2] == b"0x0803", "The probe did not use Readline 8.3 headers")
    require(runtime_line.partition(b"=")[2] == b"0x0803", "The probe did not use Readline 8.3 runtime")

    if mode == "stuff-startup":
        startup_line = read_marker(report_bytes, "startup_line_hex")
        startup_point = read_optional_marker(report_bytes, "startup_point", rb"[0-9]+")
        preinput_line = read_marker(report_bytes, "preinput_line_hex")
        preinput_point = read_optional_marker(report_bytes, "preinput_point", rb"[0-9]+")
        accepted1 = read_marker(report_bytes, "accepted1_hex")
        accepted2 = read_marker(report_bytes, "accepted2_hex")
        result = {
            "terminal_hex": terminal.hex(),
            "startup_line_hex": startup_line,
            "startup_point": startup_point,
            "preinput_line_hex": preinput_line,
            "preinput_point": preinput_point,
            "preinput_stuffed": b"preinput_stuffed=1" in lines,
            "accepted1_hex": accepted1,
            "accepted2_hex": accepted2,
        }
        require(
            startup_line == "" and preinput_line == ""
            and accepted1 == b">BSP".hex() and accepted2 == b"T".hex()
            and result["preinput_stuffed"]
            and lines.count(b"preinput_stuffed=1") == 1,
            f"Unexpected {mode} outcome: {result}, report={report_bytes!r}",
        )
        return result

    if mode == "stuff-idle":
        event_line = read_marker(report_bytes, "event_line_hex")
        event_point = read_optional_marker(report_bytes, "event_point", rb"[0-9]+")
        accepted1 = read_marker(report_bytes, "accepted1_hex")
        accepted2 = read_marker(report_bytes, "accepted2_hex")
        result = {
            "terminal_hex": terminal.hex(),
            "event_line_hex": event_line,
            "event_point": event_point,
            "event_stuffed": b"event_stuffed=1" in lines,
            "accepted1_hex": accepted1,
            "accepted2_hex": accepted2,
        }
        require(
            event_line == b"B".hex()
            and accepted1 == b">BI".hex() and accepted2 == b"T".hex()
            and result["event_stuffed"]
            and lines.count(b"event_stuffed=1") == 1,
            f"Unexpected {mode} outcome: {result}, report={report_bytes!r}",
        )
        return result

    accepted = read_marker(report_bytes, "accepted_hex")
    if mode == "startup":
        result = {
            "initial_prompt_hex": initial_prompt.hex(),
            "terminal_hex": terminal.hex(),
            "accepted_hex": accepted,
        }
        require(
            lines.count(b"startup_prompt=0") == lines.count(b"startup_bind=0") == 1
            and initial_prompt == b"new> " and b"old> " not in terminal
            and accepted == b"cab".hex(),
            f"Unexpected startup outcome: {result}, report={report_bytes!r}",
        )
        return result

    if mode in ("event", "event-done"):
        result = {
            "before_input_hex": (terminal if done else before_input).hex(),
            "input_hex": event_input.hex(),
            "terminal_hex": terminal.hex(),
            "accepted_hex": accepted,
            "command_called": b"command_called=1" in lines,
        }
        markers = [b"event_insert=4", b"event_prompt=0", b"event_bind=0",
                   b"event_done=1" if done else b"event_done=0"]
        require(
            all(lines.count(marker) == 1 for marker in markers)
            and terminal.startswith(b"wait> ")
            and lines.count(b"command_called=1") == lines.count(b"command_key=1") == int(not done)
            and accepted == (b"idle" if done else b"idleQQab").hex(),
            f"Unexpected {mode} outcome: {result}, report={report_bytes!r}",
        )
        return result

    require(b"pre_input_installed=1" in lines, "The probe did not install its pre-input hook")
    continued_stage = bytes(terminal[continue_start:])
    # Optional hook/bind/command evidence: missing means the negative
    # outcome, not a failure. Present but malformed still fails.
    hook_calls = read_optional_marker(report_bytes, "hook_called", rb"[0-9]+")
    hook_called_lines = [line for line in lines if line.startswith(b"hook_called=")]
    hook_called_line = (
        hook_called_lines[-1].decode("ascii") if hook_called_lines else None
    )
    bind_result = read_optional_marker(report_bytes, "bind_result", rb"-?[0-9]+")
    command_called = b"command_called=1" in lines
    command_key = read_optional_marker(report_bytes, "command_key", rb"[0-9]+")
    command_insert_hex = read_optional_hex(report_bytes, "command_insert_hex")
    prompt_set_result = read_optional_marker(report_bytes, "prompt_set_result", rb"-?[0-9]+")
    prompt_after_set_hex = read_optional_hex(report_bytes, "prompt_after_set_hex")

    return {
        "initial_prompt_hex": initial_prompt.hex(),
        "pre_input_prompt_stage_hex": pre_input_prompt_stage.hex(),
        "prompt_set_result": prompt_set_result,
        "prompt_after_set_hex": prompt_after_set_hex,
        "prompt_visible_before_first_key": (
            b"pre-input> " in initial_prompt + pre_input_prompt_stage
        ),
        "prompt_redrawn_after_first_key": b"pre-input> " in hook_stage,
        "bound_key_hex": b"\x01".hex(),
        "hook_stage_hex": hook_stage.hex(),
        "hook_calls": hook_calls,
        "hook_called_line": hook_called_line,
        "bind_result": bind_result,
        "pre_input_installed": b"pre_input_installed=1" in lines,
        "command_called": command_called,
        "command_key": command_key,
        "command_insert_hex": command_insert_hex,
        "continued_input_hex": b"ab\r".hex(),
        "continued_stage_hex": continued_stage.hex(),
        "terminal_hex": (
            initial_prompt + pre_input_prompt_stage + hook_stage + continued_stage
        ).hex(),
        "accepted_hex": accepted,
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
        probe = scratch_path / "readline-pre-input-hook"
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
        expected = library.resolve(strict=True)
        startup = measure(probe, expected, env, mode="startup")
        result = measure(probe, expected, env)
        result["startup"] = startup
        result["event"] = measure(probe, expected, env, mode="event")
        result["event_done"] = measure(probe, expected, env, mode="event-done")
        result["stuff_startup"] = measure(probe, expected, env, mode="stuff-startup")
        result["stuff_idle"] = measure(probe, expected, env, mode="stuff-idle")

    result.update({
        "readline_release": "8.3",
        "readline_patchlevel": 6,
        "readline_source_sha256": READLINE_SOURCE_SHA256,
        "readline_configuration": "configure-accepted-v1 --with-shared-termcap-library",
    })
    serialized = json.dumps(result, sort_keys=True, separators=(",", ":"))
    output = Path(os.environ.get("RUNNER_TEMP", tempfile.gettempdir())) / "readline_pre_input_hook.json"
    output.write_text(serialized + "\n", encoding="ascii")
    print(serialized)
    print(f"report_path={output}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline pre-input-hook probe: {error}") from None
