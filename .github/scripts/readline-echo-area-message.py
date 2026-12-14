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
"""

import errno
import fcntl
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


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline echo-area probe: {error}") from None
