#!/usr/bin/env python3
"""Measure staged echo-area messages with blocking GNU Readline on a PTY.

The guarded Readline 8.3-p6 probe checks that forced line redisplay exposes
already typed bytes on the PTY, then compares ``rl_message`` with no
redisplay, ``rl_redisplay()``, and ``rl_forced_update_display()``. It clears
with ``rl_clear_message()`` and forced redisplay before accepting more input.
A separate guarded run uses a two-line ``BANNER``/``prompt>`` prompt, stages
``rl_message`` and ``rl_clear_message`` around already-typed input, and records
raw terminal and accepted line-buffer bytes. The capture does not assume marker
placement or terminal-clearing semantics.
A focused guarded run uses an explicit invalid-UTF-8 prompt ``P\\xff> ``,
captures raw PTY bytes and accepted line bytes separately under a controlled
``LC_ALL=C`` (and the already-used ``C.UTF-8``), and keeps the pinned-library,
time, and output-limit guards without assuming prompt-byte placement.
A narrow-width wrap run sizes the PTY to 20 columns, types 25 bytes before
staging ``rl_message`` and ``rl_clear_message`` around one more typed byte,
and records raw terminal and accepted line-buffer bytes.
A hook-placement run uses five modes (``msg-startup``, ``msg-preinput``,
``msg-idle``, ``clear-preinput``, ``clear-idle``) under an explicit
``TERM=dumb`` and ``LC_ALL=C``. Each mode inserts ``ab`` with point 1 from a
hook, shows or clears ``MSG> `` without an explicit redisplay, and queues
``X`` plus CR with ``rl_stuff_char`` from the same hook that shows or clears
(the event hook for the idle modes; the second tick for ``clear-idle`` after
a report-only first tick). Stage assertions pin ``accepted_hex=615862``,
``setup_point=1``, and the per-mode visibility and order of ``MSG> ab``
against ``P> ``/``P> ab`` in the terminal stages.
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


STAGE_TIMEOUT = 10
OUTPUT_LIMIT = 8192
DRAIN_QUIET_SECONDS = 0.1
DRAIN_MAX_SECONDS = 1


def require(condition, message):
    if not condition:
        raise SystemExit(message)


INVALID_PROMPT_BYTES = b"P\xff> "
FF_BYTE = b"\xff"
INVALID_PROMPT_INPUT = b"ok\r"
INVALID_PROMPT_ACCEPTED = b"ok"


def measure(probe, expected_library, env, *, multiline=False, invalid_prompt=False, wrap=False, width=80):
    require(not (multiline and invalid_prompt), "Conflicting probe prompt modes")
    require(not (wrap and (multiline or invalid_prompt)), "Conflicting probe prompt modes")
    master, slave = pty.openpty()
    try:
        try:
            fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, width, 0, 0))
        except OSError as error:
            raise SystemExit(f"Could not size the PTY to 24x{width}: {error}") from None
        with (
            selectors.DefaultSelector() as streams,
            subprocess.Popen(
                [probe, "--multiline"]
                if multiline
                else [probe, "--invalid-prompt"]
                if invalid_prompt
                else [probe],
                stdin=slave, stdout=slave, stderr=subprocess.PIPE, env=env,
            ) as child,
        ):
            os.close(slave)
            slave = -1
            try:
                os.set_blocking(master, False)
                os.set_blocking(child.stderr.fileno(), False)
                output, report = bytearray(), bytearray()
                streams.register(master, selectors.EVENT_READ, output)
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
                    else:
                        key.data.extend(chunk)
                    require(len(key.data) <= OUTPUT_LIMIT, "Excess probe output")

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
                        len(output) <= OUTPUT_LIMIT and len(report) <= OUTPUT_LIMIT,
                        f"Excess output during {stage}",
                    )

                def feed(data, stage_name):
                    require(os.write(master, data) == len(data), f"Incomplete PTY input during {stage_name}")

                def capture_stage(data, callback_marker, stage_name):
                    start = len(output)
                    feed(data, stage_name)
                    wait_until(lambda: callback_marker in report, f"{stage_name} callback")
                    drain_quiet(stage_name)
                    return bytes(output[start:])

                if invalid_prompt:
                    wait_until(lambda: b"P" in output, "invalid prompt")
                    drain_quiet("invalid prompt")
                else:
                    wait_until(lambda: b"prompt> " in output, "initial prompt")
                prompt_terminal = bytes(output)
                require(prompt_terminal, "The probe emitted no prompt bytes")

                if invalid_prompt:
                    require(
                        b"P" in prompt_terminal,
                        "Invalid-prompt bytes were not emitted on the PTY",
                    )
                    message_terminal = b""
                    clear_terminal = b""
                elif wrap:
                    require(
                        b"prompt> " in prompt_terminal,
                        "Wrap prompt was not emitted on the PTY",
                    )
                    typed_start = len(output)
                    feed(b"abcdefghijklmnopqrstuvwxy", "wrap typed input")
                    drain_quiet("wrap typed input")
                    wrap_typed_terminal = bytes(output[typed_start:])
                    wrap_message_terminal = capture_stage(
                        b"!", b"probe_show_called=1\n", "wrap echo-area message",
                    )
                    wrap_typed_after_start = len(output)
                    feed(b"z", "wrap typed after message")
                    drain_quiet("wrap typed after message")
                    wrap_typed_after_terminal = bytes(output[wrap_typed_after_start:])
                    wrap_clear_terminal = capture_stage(
                        b"~", b"probe_clear_called=1\n", "clear wrap message",
                    )
                elif multiline:
                    require(b"BANNER" in prompt_terminal, "Multiline prompt banner was not emitted")
                    message_terminal = capture_stage(
                        b"ab!", b"probe_show_called=1\n", "multiline echo-area message",
                    )
                    clear_terminal = capture_stage(
                        b"~", b"probe_clear_called=1\n", "clear multiline message",
                    )
                else:
                    control_terminal = capture_stage(
                        b"ab^", b"probe_control_redisplay_called=1\n", "forced ordinary redisplay control",
                    )
                    require(
                        b"ab" in control_terminal,
                        "Forced ordinary redisplay did not expose the edited bytes",
                    )
                    no_redisplay_terminal = capture_stage(
                        b"!", b"probe_show_called=1\n", "message without redisplay",
                    )
                    redisplay_terminal = capture_stage(
                        b"@", b"probe_redisplay_called=1\n", "message with rl_redisplay",
                    )
                    forced_update_terminal = capture_stage(
                        b"$", b"probe_forced_update_called=1\n", "message with forced update",
                    )
                    clear_terminal = capture_stage(
                        b"~", b"probe_clear_called=1\n", "message clearing",
                    )

                accepted_start = len(output)
                if invalid_prompt:
                    feed(INVALID_PROMPT_INPUT, "invalid-prompt input")
                elif wrap:
                    feed(b"\r", "wrap accept")
                else:
                    feed(b"cd\r", "continued multiline input" if multiline else "continued input")
                wait_until(lambda: b"\naccepted=" in report, "line acceptance")
                require(child.wait(timeout=STAGE_TIMEOUT) == 0, "Readline probe failed")
                drain_quiet("final redisplay")
                final_terminal = bytes(output[accepted_start:])
            finally:
                if child.poll() is None:
                    child.kill()
    finally:
        for fd in (master, slave):
            if fd >= 0:
                try:
                    os.close(fd)
                except OSError:
                    pass

    lines = bytes(report).split(b"\n")
    require(lines and lines[-1] == b"", "The probe report must end with a newline")
    require(lines[0].startswith(b"library="), "The probe report must start with the library")
    tag, _, loaded = lines[0].partition(b"=")
    require(
        tag == b"library"
        and loaded
        and Path(os.fsdecode(loaded)).resolve(strict=True) == expected_library,
        "The probe did not load the pinned Readline shared library",
    )
    if invalid_prompt:
        require(
            b"probe_show_called=1" not in lines
            and b"probe_clear_called=1" not in lines
            and b"probe_control_redisplay_called=1" not in lines,
            "Invalid-prompt run must not stage echo-area callbacks",
        )
    elif multiline:
        require(b"probe_show_called=1" in lines, "The multiline show-message callback was not recorded")
        require(b"probe_clear_called=1" in lines, "The multiline clear-message callback was not recorded")
    elif wrap:
        require(b"probe_show_called=1" in lines, "The wrap show-message callback was not recorded")
        require(b"probe_clear_called=1" in lines, "The wrap clear-message callback was not recorded")
    else:
        require(b"probe_control_redisplay_called=1" in lines, "The redisplay control callback was not recorded")
        require(b"probe_show_called=1" in lines, "The show-message callback was not recorded")
        require(b"probe_redisplay_called=1" in lines, "The rl_redisplay callback was not recorded")
        require(b"probe_forced_update_called=1" in lines, "The forced-update callback was not recorded")
        require(b"probe_clear_called=1" in lines, "The clear-message callback was not recorded")
    accepted = next((line for line in lines if line.startswith(b"accepted=")), None)
    require(accepted is not None, f"Missing accepted report: {bytes(report)!r}")
    accepted_hex = accepted.partition(b"=")[2]
    require(
        re.fullmatch(rb"[0-9a-f]*", accepted_hex) is not None,
        f"Malformed accepted report: {accepted!r}",
    )
    accepted_bytes = bytes.fromhex(accepted_hex.decode("ascii"))
    if invalid_prompt:
        locale_name = env.get("LC_ALL", "")
        terminal = prompt_terminal + final_terminal
        require(
            accepted_bytes == INVALID_PROMPT_ACCEPTED,
            f"Unexpected invalid-prompt accepted line: {accepted_bytes!r}",
        )
        require(
            accepted_hex.decode("ascii") == INVALID_PROMPT_ACCEPTED.hex(),
            f"Unexpected invalid-prompt accepted hex: {accepted_hex!r}",
        )
        require(
            INVALID_PROMPT_BYTES in prompt_terminal,
            f"Invalid-prompt bytes were not emitted verbatim on the PTY: {prompt_terminal!r}",
        )
        require(
            FF_BYTE in prompt_terminal,
            f"Invalid-prompt raw 0xff byte missing on the PTY: {prompt_terminal!r}",
        )
        require(
            prompt_terminal == INVALID_PROMPT_BYTES,
            f"Unexpected invalid-prompt terminal bytes: {prompt_terminal!r}",
        )
        require(
            INVALID_PROMPT_BYTES.hex() == "50ff3e20",
            "Invalid-prompt expected hex must stay 50ff3e20",
        )
        print(f"invalid_prompt_locale={locale_name!r}")
        print(f"invalid_prompt_expected_bytes={INVALID_PROMPT_BYTES!r}")
        print(f"invalid_prompt_expected_hex={INVALID_PROMPT_BYTES.hex()}")
        print(f"invalid_prompt_terminal_bytes={prompt_terminal!r}")
        print(f"invalid_prompt_terminal_hex={prompt_terminal.hex()}")
        raw_ff_present = FF_BYTE in prompt_terminal
        print(f"invalid_prompt_raw_contains_ff={raw_ff_present}")
        print(f"invalid_prompt_continued_terminal_bytes={final_terminal!r}")
        print(f"invalid_prompt_continued_terminal_hex={final_terminal.hex()}")
        print(f"invalid_prompt_terminal_bytes_len={len(terminal)}")
        print(f"invalid_prompt_terminal_hex={terminal.hex()}")
        print(f"invalid_prompt_accepted_hex={accepted_hex.decode('ascii')}")
        print(f"invalid_prompt_accepted_bytes={accepted_bytes!r}")
        return terminal, accepted_bytes
    if multiline:
        expected_stages = (
            ("multiline prompt", prompt_terminal, b"BANNER\r\r\nprompt> "),
            (
                "multiline message",
                message_terminal,
                b"ab\r\x1b[11@P6_ECHO_AREA_MARKER\x1b[C\x1b[C",
            ),
            (
                "multiline clear",
                clear_terminal,
                b"\r\x1b[11Pprompt> \x1b[C\x1b[CBANNER\r\r\nprompt> ab",
            ),
            ("continued multiline input", final_terminal, b"cd\r\n"),
        )
        for stage, actual, expected in expected_stages:
            require(actual == expected, f"Unexpected {stage} bytes: {actual!r}")
        terminal = prompt_terminal + message_terminal + clear_terminal + final_terminal
        require(accepted_bytes == b"abcd", f"Unexpected multiline accepted line: {accepted_bytes!r}")
        print(f"multiline_prompt_terminal_bytes={prompt_terminal!r}")
        print(f"multiline_message_terminal_bytes={message_terminal!r}")
        print(f"multiline_clear_terminal_bytes={clear_terminal!r}")
        print(f"multiline_continued_terminal_bytes={final_terminal!r}")
        print(f"multiline_terminal_bytes={terminal!r}")
        print(f"multiline_terminal_hex={terminal.hex()}")
        print(f"multiline_accepted_hex={accepted_hex.decode('ascii')}")
        print(f"multiline_accepted_bytes={accepted_bytes!r}")
        return terminal, accepted_bytes
    if wrap:
        terminal = (
            prompt_terminal + wrap_typed_terminal + wrap_message_terminal
            + wrap_typed_after_terminal + wrap_clear_terminal + final_terminal
        )
        require(
            accepted_bytes == b"abcdefghijklmnopqrstuvwxyz",
            f"Unexpected wrap accepted line: {accepted_bytes!r}",
        )
        print(f"wrap_prompt_terminal_bytes={prompt_terminal!r}")
        print(f"wrap_typed_terminal_bytes={wrap_typed_terminal!r}")
        print(f"wrap_message_terminal_bytes={wrap_message_terminal!r}")
        print(f"wrap_typed_after_message_terminal_bytes={wrap_typed_after_terminal!r}")
        print(f"wrap_clear_terminal_bytes={wrap_clear_terminal!r}")
        print(f"wrap_continued_terminal_bytes={final_terminal!r}")
        print(f"wrap_terminal_bytes={terminal!r}")
        print(f"wrap_terminal_hex={terminal.hex()}")
        print(f"wrap_accepted_hex={accepted_hex.decode('ascii')}")
        print(f"wrap_accepted_bytes={accepted_bytes!r}")
        return terminal, accepted_bytes

    terminal = (
        prompt_terminal + control_terminal + no_redisplay_terminal + redisplay_terminal
        + forced_update_terminal + clear_terminal + final_terminal
    )
    expected_stages = (
        ("prompt", prompt_terminal, b"prompt> "),
        ("forced-redisplay control", control_terminal, b"abprompt> ab"),
        (
            "message without redisplay",
            no_redisplay_terminal,
            b"\r\x1b[11@P6_ECHO_AREA_MARKER\x1b[C\x1b[C",
        ),
        ("message with rl_redisplay", redisplay_terminal, b""),
        ("message with forced update", forced_update_terminal, b"P6_ECHO_AREA_MARKERab"),
        (
            "message clearing",
            clear_terminal,
            b"\r\x1b[11Pprompt> \x1b[C\x1b[Cprompt> ab",
        ),
        ("continued input", final_terminal, b"cd\r\n"),
    )
    for stage, actual, expected in expected_stages:
        require(actual == expected, f"Unexpected {stage} bytes: {actual!r}")
    require(accepted_bytes == b"abcd", f"Unexpected accepted line: {accepted_bytes!r}")
    print(f"prompt_terminal_bytes={prompt_terminal!r}")
    print(f"control_terminal_bytes={control_terminal!r}")
    print(f"no_redisplay_terminal_bytes={no_redisplay_terminal!r}")
    print(f"no_redisplay_marker_visible={b'P6_ECHO_AREA_MARKER' in no_redisplay_terminal}")
    print(f"redisplay_terminal_bytes={redisplay_terminal!r}")
    print(f"redisplay_marker_visible={b'P6_ECHO_AREA_MARKER' in redisplay_terminal}")
    print(f"forced_update_terminal_bytes={forced_update_terminal!r}")
    print(f"forced_update_marker_visible={b'P6_ECHO_AREA_MARKER' in forced_update_terminal}")
    print(f"clear_terminal_bytes={clear_terminal!r}")
    print(f"clear_marker_reprinted={b'P6_ECHO_AREA_MARKER' in clear_terminal}")
    print(f"continued_terminal_bytes={final_terminal!r}")
    print(f"terminal_bytes={terminal!r}")
    print(f"terminal_hex={terminal.hex()}")
    print(f"accepted_hex={accepted_hex.decode('ascii')}")
    print(f"accepted_bytes={accepted_bytes!r}")
    return terminal, accepted_bytes


HOOK_MODES = ("msg-startup", "msg-preinput", "msg-idle", "clear-preinput", "clear-idle")


def _run_hook_capture(probe_argv, env):
    """Run one hook-placement probe mode and return raw captures.

    Only the shared PTY plumbing lives here: opening the PTY, collecting
    terminal/report bytes with bounded waits, and cleaning up a stalled child.
    The stuffed ``X`` and CR accept the line without any host-fed input, so
    the stage boundary is observational: the full terminal stream and the full
    report, whose byte order is deterministic under ``TERM=dumb``.
    """
    master, slave = pty.openpty()
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        with selectors.DefaultSelector() as streams:
            child = subprocess.Popen(
                probe_argv, stdin=slave, stdout=slave, stderr=subprocess.PIPE, env=env,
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
                require(len(key.data) <= OUTPUT_LIMIT, "Excess hook-probe output")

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

            wait_until(lambda: b"accepted_hex=" in report, "hook line acceptance")
            child.wait(timeout=STAGE_TIMEOUT)
            drain_quiet("hook final redisplay")
            full_terminal = bytes(terminal)
            require(child.returncode == 0, f"Readline hook probe failed with status {child.returncode}")
    finally:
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

    return {"full_terminal": full_terminal, "report": bytes(report)}


def read_hook_point(report, name="setup_point"):
    prefix = name.encode("ascii") + b"="
    line = next((line for line in report.splitlines() if line.startswith(prefix)), None)
    require(line is not None, f"Missing {name} from hook probe report: {report!r}")
    value = line[len(prefix):]
    require(len(value) > 0 and all(byte in b"0123456789" for byte in value), f"Malformed {name}: {value!r}")
    return int(value.decode("ascii"))


def read_hook_marker(report, name):
    prefix = name.encode("ascii") + b"="
    line = next((line for line in report.splitlines() if line.startswith(prefix)), None)
    require(line is not None, f"Missing {name} from hook probe report: {report!r}")
    return line[len(prefix):].decode("ascii")


def measure_hook_message(probe, expected_library, env, mode):
    """Measure one hook-placed echo-area mode and assert its stages."""
    require(mode in HOOK_MODES, f"Unknown hook message mode: {mode!r}")
    capture = _run_hook_capture([probe, mode], env)
    report = capture["report"]
    full_terminal = capture["full_terminal"]

    lines = report.splitlines()
    library_line = next((line for line in lines if line.startswith(b"library=")), None)
    require(library_line is not None, "The hook probe did not report its loaded library")
    loaded_library = Path(os.fsdecode(library_line.partition(b"=")[2])).resolve(strict=True)
    require(loaded_library == expected_library, "The hook probe did not load the pinned Readline library")

    recorded = {
        "mode": mode,
        "term": env.get("TERM", ""),
        "locale": env.get("LC_ALL", ""),
        "terminal_hex": full_terminal.hex(),
        "msg_ab_count": full_terminal.count(b"MSG> ab"),
        "prompt_ab_count": full_terminal.count(b"P> ab"),
        "prompt_count": full_terminal.count(b"P> "),
        "setup_point": read_hook_point(report),
        "accepted_hex": read_hook_marker(report, "accepted_hex"),
    }
    # Emit the observed GNU redisplay and accepted line before the contract
    # assertions so a failing oracle run still exposes them in CI logs.
    print(json.dumps(recorded, sort_keys=True), flush=True)
    require(recorded["term"] == "dumb", "Hook-placement modes must run under TERM=dumb")
    require(recorded["accepted_hex"] == "615862", "Hook placement must accept the mid-line-inserted line")
    require(recorded["setup_point"] == 1, "Hook-time setup must leave point 1")
    if mode == "msg-startup":
        require(b"startup_called=1" in lines, "The startup message hook was not recorded")
        require(full_terminal.startswith(b"MSG> ab"), "Startup must render the message first")
        require(recorded["msg_ab_count"] == 2, "Startup must emit MSG> ab twice including the initial render")
        require(b"P> " not in full_terminal, "Startup must not render the plain prompt")
    elif mode == "msg-preinput":
        require(b"preinput_called=1" in lines, "The pre-input message hook was not recorded")
        require(full_terminal.startswith(b"P> "), "Pre-input must render the prompt first")
        require(recorded["msg_ab_count"] == 1, "Pre-input must emit MSG> ab once")
        require(
            full_terminal.find(b"P> ") < full_terminal.find(b"MSG> ab"),
            "Pre-input must emit MSG> ab after the prompt render",
        )
    elif mode == "msg-idle":
        require(b"startup_called=1" in lines, "The idle setup hook was not recorded")
        require(b"event_messaged=1" in lines, "The first idle message was not recorded")
        require(b"P> ab" in full_terminal, "Idle setup must render P> ab first")
        require(recorded["msg_ab_count"] == 1, "First idle tick must emit MSG> ab once")
        require(
            full_terminal.find(b"P> ab") < full_terminal.find(b"MSG> ab"),
            "First idle tick must emit MSG> ab after P> ab",
        )
    elif mode == "clear-preinput":
        require(b"startup_called=1" in lines, "The clear setup hook was not recorded")
        require(b"preinput_called=1" in lines, "The pre-input clear hook was not recorded")
        require(recorded["msg_ab_count"] == 2, "Clear setup must emit MSG> ab twice")
        require(b"P> ab" in full_terminal, "Pre-input clear must restore P> ab")
        require(
            full_terminal.find(b"MSG> ab") < full_terminal.find(b"P> ab"),
            "Pre-input clear must restore P> ab after the message",
        )
    else:
        require(b"startup_called=1" in lines, "The clear setup hook was not recorded")
        require(b"event_tick1_nop=1" in lines, "The first idle tick must report without clearing")
        require(b"event_cleared=1" in lines, "The second idle clear was not recorded")
        require(b"event_tick=1" in lines and b"event_tick=2" in lines, "Clear-idle must tick twice")
        require(recorded["msg_ab_count"] == 2, "Clear setup must emit MSG> ab twice")
        require(b"P> ab" in full_terminal, "Second idle tick must restore P> ab")
        require(
            full_terminal.find(b"MSG> ab") < full_terminal.find(b"P> ab"),
            "Second idle tick must restore P> ab after the message",
        )
    recorded["hook_called"] = True
    return recorded


def main():
    require(
        os.environ.get("READLINE_ORACLE_VERSION") == "8.3"
        and os.environ.get("READLINE_ORACLE_PATCHLEVEL") == "6",
        "Requires READLINE_ORACLE_VERSION=8.3 and READLINE_ORACLE_PATCHLEVEL=6",
    )
    prefix = Path.home().resolve() / ".cache/sushline/readline-oracle"
    include = prefix / "include"
    header = include / "readline/readline.h"
    library = prefix / "lib/libreadline.so"
    require(
        header.is_file() and header.resolve().is_relative_to(include)
        and library.is_file() and library.resolve().parent == library.parent,
        "The pinned Readline headers and shared library are required",
    )
    require(
        (prefix / "build-source").read_text(encoding="ascii").partition(" ")[0] == "8.3-p6",
        "The pinned Readline build-source marker must identify 8.3-p6",
    )
    with tempfile.TemporaryDirectory() as scratch:
        probe = Path(scratch) / "probe"
        inputrc = Path(scratch) / "inputrc"
        inputrc.write_text("set editing-mode emacs\nset enable-bracketed-paste off\n", encoding="ascii")
        env = {
            "PATH": os.defpath,
            "LC_ALL": "C.UTF-8",
            "TERM": "xterm-256color",
            "INPUTRC": str(inputrc),
        }
        subprocess.run(
            [
                "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror", f"-I{include}",
                f"-Wl,-rpath,{library.parent}", Path(__file__).with_suffix(".c"), library,
                "-ldl", "-o", probe,
            ],
            check=True,
            timeout=15,
            env=env,
        )
        expected_library = library.resolve(strict=True)
        terminal, accepted = measure(probe, expected_library, env)
        multiline_terminal, multiline_accepted = measure(
            probe, expected_library, env, multiline=True,
        )
        wrap_terminal, wrap_accepted = measure(
            probe, expected_library, env, wrap=True, width=20,
        )
        env_c = dict(env, LC_ALL="C")
        invalid_c_terminal, invalid_c_accepted = measure(
            probe, expected_library, env_c, invalid_prompt=True,
        )
        invalid_utf8_terminal, invalid_utf8_accepted = measure(
            probe, expected_library, env, invalid_prompt=True,
        )
        env_hook = dict(env, LC_ALL="C", TERM="dumb")
        hook_records = [
            measure_hook_message(probe, expected_library, env_hook, mode)
            for mode in HOOK_MODES
        ]
    print("Readline 8.3-p6: pinned linkage verified; staged echo-area observations recorded")
    print(f"echo-area observation: accepted={accepted!r} terminal_bytes={len(terminal)}")
    print(
        f"multiline echo-area observation: accepted={multiline_accepted!r} "
        f"terminal_bytes={len(multiline_terminal)}"
    )
    print(
        f"wrap echo-area observation: accepted={wrap_accepted!r} "
        f"terminal_bytes={len(wrap_terminal)}"
    )
    print(
        f"invalid-prompt observation (LC_ALL=C): accepted={invalid_c_accepted!r} "
        f"terminal_bytes={len(invalid_c_terminal)}"
    )
    print(
        f"invalid-prompt observation (LC_ALL=C.UTF-8): accepted={invalid_utf8_accepted!r} "
        f"terminal_bytes={len(invalid_utf8_terminal)}"
    )
    for record in hook_records:
        print(
            f"hook echo-area observation: mode={record['mode']} term={record['term']} "
            f"accepted_hex={record['accepted_hex']} setup_point={record['setup_point']} "
            f"msg_ab_count={record['msg_ab_count']} prompt_ab_count={record['prompt_ab_count']}"
        )


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline echo-area probe: {error}") from None
