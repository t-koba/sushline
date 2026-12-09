#!/usr/bin/env python3
"""Measure rl_full_quoting_desired against pinned Readline 8.3-p6.

The probe's completion entry sets ``rl_filename_completion_desired = 0`` and
``rl_full_quoting_desired`` to one for the first read, then zero for the second.
It supplies an application quoting function, so the first accepted line must be
the quoted spelling and the second the unquoted spelling. The driver requires
the first read to call the quoting function and the second not to call it again.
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
TIMEOUT_MESSAGE = "Timed out during first prompt"
DRAIN_QUIET_SECONDS = 0.1
DRAIN_MAX_SECONDS = 1


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def read_hex(report, name):
    prefix = name.encode("ascii") + b"="
    line = next((line for line in report.splitlines() if line.startswith(prefix)), None)
    require(line is not None, f"Missing {name} from probe report: {report!r}")
    value = line[len(prefix):]
    require(
        len(value) % 2 == 0 and all(byte in b"0123456789abcdef" for byte in value),
        f"Malformed {name}: {value!r}",
    )
    return value.decode("ascii")


def read_int(report, name):
    prefix = name.encode("ascii") + b"="
    line = next((line for line in report.splitlines() if line.startswith(prefix)), None)
    require(line is not None, f"Missing {name} from probe report: {report!r}")
    value = line[len(prefix):]
    require(value.isdigit(), f"Malformed {name}: {value!r}")
    return int(value)


def measure(probe, expected_library, env):
    master, slave = pty.openpty()
    child = None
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
                require(len(key.data) <= OUTPUT_LIMIT, "Excess full-quoting probe output")

            def wait_until(predicate, stage):
                deadline = time.monotonic() + STAGE_TIMEOUT
                while not predicate():
                    remaining = deadline - time.monotonic()
                    require(remaining > 0, f"Timed out during {stage}")
                    ready = streams.select(remaining)
                    require(ready, f"Timed out during {stage}")
                    for key, _ in ready:
                        collect(key)

            def feed(data, stage):
                require(os.write(master, data) == len(data), f"Incomplete PTY input during {stage}")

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

            wait_until(lambda: b"first_prompt\n" in report, "first prompt")
            feed(b"a\t\r", "first completion")
            wait_until(lambda: b"second_prompt\n" in report, "second prompt")
            feed(b"a\t\r", "second completion")
            wait_until(lambda: child.poll() is not None, "probe exit")
            require(child.returncode == 0, "Readline full-quoting probe failed")
            drain_quiet("probe exit")
    finally:
        if child is not None:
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

    stdout = bytes(terminal)
    stderr = bytes(report)
    release_line = next(
        (line for line in stdout.splitlines() if line.startswith(b"readline_release=")),
        None,
    )
    require(release_line == b"readline_release=8.3", f"Unexpected runtime release: {stdout!r}")
    library_line = next(
        (line for line in stdout.splitlines() if line.startswith(b"readline_library=")),
        None,
    )
    require(library_line is not None, f"Missing loaded library: {stdout!r}")
    loaded = Path(os.fsdecode(library_line.partition(b"=")[2])).resolve(strict=True)
    require(loaded == expected_library, f"The probe loaded {loaded}, not {expected_library}")

    first_accepted = read_hex(stdout, "first_accepted_hex")
    second_accepted = read_hex(stdout, "second_accepted_hex")
    first_quote_calls = read_int(stdout, "first_quote_calls")
    second_quote_calls = read_int(stdout, "second_quote_calls")
    require(first_accepted == "615c2362", f"Full quoting accepted {first_accepted}, want 615c2362")
    require(second_accepted == "612362", f"Without full quoting accepted {second_accepted}, want 612362")
    require(first_quote_calls > 0, "Full quoting did not call the application quoting function")
    require(
        second_quote_calls == first_quote_calls,
        "The application quoting function ran without full quoting",
    )
    return {
        "first_accepted_hex": first_accepted,
        "second_accepted_hex": second_accepted,
        "first_quote_calls": first_quote_calls,
        "second_quote_calls": second_quote_calls,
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
        probe = scratch_path / "readline-full-quoting"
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
    output = Path(os.environ.get("RUNNER_TEMP", tempfile.gettempdir())) / "readline_full_quoting.json"
    output.write_text(serialized + "\n", encoding="ascii")
    print(serialized)
    print(f"report_path={output}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline full-quoting probe: {error}") from None
