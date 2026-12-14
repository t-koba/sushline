#!/usr/bin/env python3
"""Measure redisplay primitives with blocking GNU Readline on a pipe.

Each pipe mode brackets one redisplay primitive inside a single hook and
accepts the empty line with a stuffed LF: "{startup,preinput,idle}-" plus
"clear" (rl_clear_visible_line), "onnewline" (rl_on_new_line), "crlf"
(rl_crlf), "forced" (rl_forced_update_display), or "noop" (no call). The
hook reports primitive_result and primitive_done on stderr. Standard input
stays a held-open pipe: the parent keeps the write end open until the child
exits, so the read waits for input instead of seeing EOF. The driver runs
with TERM=xterm and LC_ALL=C and pins Readline 8.3-p6 by source digest,
exact headers, build markers, and the loaded library path.

Host-observed pipe bytes (stdout): startup-noop "P> LF", startup-clear
"CR ESC[K CR P> LF", startup-crlf "LF P> LF", startup-forced "P> P> LF",
startup-onnewline like noop; pre-input and idle modes render "P> " first,
so clear appends "CR ESC[K CR LF", crlf appends "LF LF", forced appends
"P> LF", noop appends "LF", and pre-input onnewline appends nothing,
identical to noop. The idle placements of clear and onnewline render an
extra "P> " when the event hook returns. The frames mode installs a reporting redisplay
function and yields frames "P> |", "P> |x", "Q> |xx" in order for accepted
"xx" with empty stdout. The startup callback hook is followed by a redisplay
frame; an idle tick is not (only the initial frame precedes it).
"""

import json
import os
from pathlib import Path
import subprocess
import tempfile


READLINE_SOURCE_SHA256 = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
STAGE_TIMEOUT = 10
OUTPUT_LIMIT = 8192

PIPE_MODES = tuple(
    f"{placement}-{primitive}"
    for placement in ("startup", "preinput", "idle")
    for primitive in ("clear", "onnewline", "crlf", "forced", "noop")
)
MODES = (*PIPE_MODES, "redisplay-frames", "callback-startup", "callback-idle")

EXPECTED_PIPE_STDOUT = {
    "startup-clear": b"\r\x1b[K\rP> \n",
    "startup-crlf": b"\nP> \n",
    "startup-forced": b"P> P> \n",
    "startup-noop": b"P> \n",
    "preinput-clear": b"P> \r\x1b[K\r\n",
    "preinput-crlf": b"P> \n\n",
    "preinput-forced": b"P> P> \n",
    "preinput-noop": b"P> \n",
    "idle-clear": b"P> \r\x1b[K\rP> \n",
    "idle-crlf": b"P> \n\n",
    "idle-forced": b"P> P> \n",
    "idle-noop": b"P> \n",
}
EXPECTED_FRAMES = (("P> ", ""), ("P> ", "x"), ("Q> ", "xx"))
EXPECTED_FRAMES_ACCEPTED = "7878"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def markers(report, name):
    prefix = name.encode("ascii") + b"="
    return [line[len(prefix):] for line in report.splitlines() if line.startswith(prefix)]


def run_mode(probe, env, mode):
    """Run one mode with held-open pipe stdin; return the raw stdout and report."""
    require(mode in MODES, f"Unknown probe mode: {mode!r}")
    # The write end stays open until the child exits: the read must wait for
    # input (startup, pre-input, and event hooks run) instead of seeing EOF.
    child = subprocess.Popen(
        [probe, mode],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env,
    )
    try:
        try:
            status = child.wait(timeout=STAGE_TIMEOUT)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()
            raise SystemExit(f"Timed out during {mode} with held-open stdin") from None
        stdout = child.stdout.read()
        report = child.stderr.read()
    finally:
        for stream in (child.stdin, child.stdout, child.stderr):
            try:
                stream.close()
            except (OSError, ValueError):
                pass
    require(
        len(stdout) <= OUTPUT_LIMIT and len(report) <= OUTPUT_LIMIT,
        f"Excess redisplay-primitives probe output during {mode}",
    )
    require(status == 0, f"Readline probe {mode} failed with status {status}: {report!r}")
    return stdout, report


def parse_report(stdout, report, mode, expected_library=None):
    """Parse one raw run into a JSON-serializable record.

    The pinned library check runs only with an expected library path; the
    host rehearsal passes None to skip the pinned-identity gate while still
    exercising the byte-layout assertions over the same parsed record.
    """
    lines = report.splitlines()
    if expected_library is not None:
        library_line = next((line for line in lines if line.startswith(b"library=")), None)
        require(library_line is not None, f"The probe did not report its loaded library during {mode}")
        loaded = Path(os.fsdecode(library_line.partition(b"=")[2])).resolve(strict=True)
        require(loaded == expected_library, f"The probe did not load the pinned Readline library during {mode}")
        for name, want in ((b"header_version", b"0x0803"), (b"runtime_version", b"0x0803")):
            values = markers(report, name.decode("ascii"))
            require(values == [want], f"Unexpected {name.decode('ascii')} during {mode}: {values!r}")
    accepted_values = markers(report, "accepted")
    require(len(accepted_values) == 1, f"Expected one accepted line during {mode}: {report!r}")
    accepted = accepted_values[0]
    require(
        len(accepted) % 2 == 0 and all(byte in b"0123456789abcdef" for byte in accepted),
        f"Malformed accepted during {mode}: {accepted!r}",
    )
    primitive_values = markers(report, "primitive_result")
    require(len(primitive_values) <= 1, f"Repeated primitive_result during {mode}: {report!r}")
    if primitive_values:
        require(
            len(primitive_values[0]) > 0
            and all(byte in b"-0123456789" for byte in primitive_values[0]),
            f"Malformed primitive_result during {mode}: {primitive_values[0]!r}",
        )
    frames = []
    for value in markers(report, "frame"):
        prompt, separator, drafted = value.partition(b"|")
        require(separator, f"Malformed frame during {mode}: {value!r}")
        frames.append([prompt.decode("ascii"), drafted.decode("ascii")])
    ticks = [tick.decode("ascii") for tick in markers(report, "event_tick")]
    for tick in ticks:
        require(tick.isdigit(), f"Malformed event_tick during {mode}: {tick!r}")
    interesting = (b"frame=", b"event_tick=", b"startup_done=", b"primitive_result=", b"primitive_done=", b"accepted=")
    order = [line.decode("ascii") for line in lines if line.startswith(interesting)]
    return {
        "stdout_hex": stdout.hex(),
        "accepted": accepted.decode("ascii"),
        "primitive_result": primitive_values[0].decode("ascii") if primitive_values else None,
        "primitive_done": b"primitive_done=1" in lines,
        "frames": frames,
        "event_ticks": ticks,
        "startup_done": b"startup_done=1" in lines,
        "stderr_order": order,
        "loaded_library_path_check": "exact-cache-realpath" if expected_library is not None else "host-rehearsal",
    }


def assert_pipe_layouts(result):
    for mode in PIPE_MODES:
        entry = result[mode]
        stdout = bytes.fromhex(entry["stdout_hex"])
        context = f"{mode}: {entry!r}"
        require(entry["accepted"] == "", f"Expected an empty accepted line during {context}")
        require(entry["primitive_result"] == "0", f"Expected primitive_result=0 during {context}")
        require(entry["primitive_done"], f"Missing primitive_done=1 during {context}")
        if mode.endswith("-onnewline"):
            placement = mode.partition("-")[0]
            if placement == "startup":
                require(
                    stdout == bytes.fromhex(result["startup-noop"]["stdout_hex"]),
                    f"Expected startup on_new_line to match noop during {context}",
                )
            elif placement == "preinput":
                require(
                    stdout == bytes.fromhex(result["preinput-noop"]["stdout_hex"]),
                    f"Expected pre-input on_new_line to match noop during {context}",
                )
            else:
                require(
                    stdout == b"P> P> \n",
                    f"Expected idle on_new_line to re-render the prompt during {context}",
                )
        else:
            require(
                stdout == EXPECTED_PIPE_STDOUT[mode],
                f"Unexpected pipe bytes during {context}, want {EXPECTED_PIPE_STDOUT[mode]!r}",
            )


def assert_frames(result):
    entry = result["redisplay-frames"]
    context = f"redisplay-frames: {entry!r}"
    require(bytes.fromhex(entry["stdout_hex"]) == b"", f"Expected empty stdout during {context}")
    require(
        entry["accepted"] == EXPECTED_FRAMES_ACCEPTED,
        f"Expected accepted xx during {context}",
    )
    require(
        all(isinstance(frame, list) and len(frame) == 2 for frame in entry["frames"]),
        f"Malformed frames during {context}",
    )
    seen = [tuple(frame) for frame in entry["frames"]]
    position = 0
    for want in EXPECTED_FRAMES:
        require(
            want in seen[position:],
            f"Missing frame {want!r} in order during {context}",
        )
        position = seen.index(want, position) + 1


def assert_callbacks(result):
    startup = result["callback-startup"]
    context = f"callback-startup: {startup!r}"
    require(startup["accepted"] == "", f"Expected an empty accepted line during {context}")
    require(startup["event_ticks"][:2] == ["1", "2"], f"Expected event ticks 1 and 2 during {context}")
    require("startup_done=1" in startup["stderr_order"], f"Missing startup_done=1 during {context}")
    done_at = startup["stderr_order"].index("startup_done=1")
    require(
        any(line.startswith("frame=") for line in startup["stderr_order"][done_at + 1:]),
        f"Expected a frame report after startup_done=1 during {context}",
    )
    idle = result["callback-idle"]
    context = f"callback-idle: {idle!r}"
    require(idle["accepted"] == "", f"Expected an empty accepted line during {context}")
    require(not idle["startup_done"], f"Unexpected startup_done=1 during {context}")
    require(idle["event_ticks"][:2] == ["1", "2"], f"Expected event ticks 1 and 2 during {context}")
    frames = [line for line in idle["stderr_order"] if line.startswith("frame=")]
    require(len(frames) == 1, f"Expected exactly one frame during {context}")
    require(
        idle["stderr_order"].index(frames[0]) < idle["stderr_order"].index("event_tick=1"),
        f"Expected the single frame to precede event_tick=1 during {context}",
    )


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
        probe = scratch_path / "readline-redisplay-primitives"
        inputrc = scratch_path / "inputrc"
        inputrc.write_text("set editing-mode emacs\nset enable-bracketed-paste off\n", encoding="ascii")
        env = {
            "PATH": os.defpath,
            "HOME": str(scratch_path),
            "LC_ALL": "C",
            "TERM": "xterm",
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
        result = {}
        for mode in MODES:
            stdout, report = run_mode(probe, env, mode)
            result[mode] = parse_report(stdout, report, mode, expected)

    result.update({
        "readline_release": "8.3",
        "readline_patchlevel": 6,
        "readline_source_sha256": READLINE_SOURCE_SHA256,
        "readline_configuration": "configure-accepted-v1 --with-shared-termcap-library",
    })
    serialized = json.dumps(result, sort_keys=True, separators=(",", ":"))
    output = Path(os.environ.get("RUNNER_TEMP", tempfile.gettempdir())) / "readline_redisplay_primitives.json"
    output.write_text(serialized + "\n", encoding="ascii")
    print(serialized)
    print(f"report_path={output}")
    assert_pipe_layouts(result)
    assert_frames(result)
    assert_callbacks(result)
    print("Readline 8.3-p6: redisplay primitives pinned; pipe bytes and callback reports match")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline redisplay-primitives probe: {error}") from None
