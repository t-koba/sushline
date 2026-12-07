#!/usr/bin/env python3
"""Guarded, measurement-only Readline 8.3-p6 probe for rl_add_undo records.

The fixture runs only against the pinned Readline 8.3 patch-level-6 oracle
build. It compiles a small C probe against the pinned headers and shared
library, drives six bounded PTY reads, and records the raw undo-list order
using only the public ``UNDO_LIST`` fields (``what``, ``start``, ``end``,
``text``). Each read reports the exact resulting line bytes (``result_hex``)
and the exact accepted line bytes (``accepted_hex``) as hex:

* an application-created ``UNDO_DELETE`` record, then one undo step,
* an application-created ``UNDO_INSERT`` record, then one undo step,
* standalone ``UNDO_DELETE``/``UNDO_INSERT`` records on explicitly prepared
  lines, without a corresponding edit command, including line and point states
  before and after undo,
* a multi-record application undo group, then one undo step,
* an application record mixed above editor-generated undo state from ``abc``.

The script verifies the installed ``8.3-p6`` header's public ``undo_code``
enum, ``UNDO_LIST`` fields, and ``rl_add_undo`` data signature: the enum has
only ``UNDO_DELETE``, ``UNDO_INSERT``, ``UNDO_BEGIN``, and ``UNDO_END``, with no
``UNDO_CODE`` callback variant. It then checks runtime/library provenance and
valid output structure (stage order, record counts, and well-formed fields),
and records the exact line/result/accepted bytes with bounded paired hex and
lengths. It does not invent callback behavior for a public type the p6 header
does not declare. Raw output and accepted bytes are printed as evidence.
"""

import errno
import os
from pathlib import Path
import pty
import re
import selectors
import subprocess
import sys
import tempfile
import time
import tty


STAGE_TIMEOUT = 5
OUTPUT_LIMIT = 8192
MAX_RECORDS = 64
MAX_TEXT_BYTES = 256
MAX_LINE_BYTES = 256
UNDO_CODE_NAMES = ("UNDO_DELETE", "UNDO_INSERT", "UNDO_BEGIN", "UNDO_END")

DELETE_TRIGGER = b"\x1d"
INSERT_TRIGGER = b"\x1e"
STANDALONE_DELETE_TRIGGER = b"\x18\x1d"
STANDALONE_INSERT_TRIGGER = b"\x18\x1e"
GROUP_TRIGGER = b"\x0f"
EDITOR_TRIGGER = b"abc\x14"

RECORD_PATTERN = re.compile(
    rb"record=(0|[1-9][0-9]*):what=(DELETE|INSERT|BEGIN|END)"
    rb":start=-?[0-9]+:end=-?[0-9]+:text_hex=([0-9a-f]*):text_length=(0|[1-9][0-9]*)"
)
HEX_PATTERN = re.compile(rb"[0-9a-f]*")


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def validate_public_undo_header(source):
    """Check the p6 header's record enum, layout, and append signature."""
    enum = re.search(r"\benum\s+undo_code\s*\{([^}]*)\}\s*;", source, re.S)
    require(enum is not None, "Missing public enum undo_code")
    names = tuple(
        field.strip().split("=", 1)[0].strip()
        for field in enum.group(1).split(",")
        if field.strip()
    )
    require(
        names == UNDO_CODE_NAMES,
        f"Unexpected public undo record kinds: {names!r}",
    )

    undo_list = re.search(
        r"\btypedef\s+struct\s+undo_list\s*\{(.*?)\}\s*UNDO_LIST\s*;",
        source,
        re.S,
    )
    require(undo_list is not None, "Missing public UNDO_LIST definition")
    fields = re.sub(r"/\*.*?\*/|//[^\n]*", "", undo_list.group(1), flags=re.S)
    declarations = tuple(
        " ".join(field.split())
        for field in fields.split(";")
        if field.strip()
    )
    expected_fields = (
        "struct undo_list *next",
        "int start, end",
        "char *text",
        "enum undo_code what",
    )
    require(
        declarations == expected_fields,
        f"Unexpected public UNDO_LIST fields: {declarations!r}",
    )

    signature = re.search(
        r"\b(?:extern\s+)?void\s+rl_add_undo\s*"
        r"(?:PARAMS\s*\(\s*)?\(?\s*"
        r"enum\s+undo_code\s*,\s*int\s*,\s*int\s*,\s*char\s*\*\s*"
        r"\)?\s*\)?\s*;",
        source,
        re.S,
    )
    require(signature is not None, "Unexpected public rl_add_undo signature")
    return names


def has_complete_line(data, target, prefix=False):
    completed_lines = bytes(data).split(b"\n")[:-1]
    return any(
        line.startswith(target) if prefix else line == target
        for line in completed_lines
    )


def check_hex_pair(hex_bytes, length_bytes, context):
    require(
        HEX_PATTERN.fullmatch(hex_bytes) is not None,
        f"Malformed hex during {context}: {hex_bytes!r}",
    )
    require(
        re.fullmatch(rb"(0|[1-9][0-9]*)", length_bytes) is not None,
        f"Malformed byte length during {context}: {length_bytes!r}",
    )
    try:
        decoded = bytes.fromhex(hex_bytes.decode("ascii"))
    except ValueError:
        raise SystemExit(f"Undecodable hex during {context}: {hex_bytes!r}") from None
    require(
        len(decoded) == int(length_bytes.decode("ascii")),
        f"Inconsistent hex and length during {context}: {hex_bytes!r} vs {length_bytes!r}",
    )
    return decoded


def check_record_line(line):
    match = RECORD_PATTERN.fullmatch(line)
    require(match is not None, f"Malformed undo record: {line!r}")
    # The caller checks the index order; here only the byte pairing is checked.
    index_text, text_hex, text_length_text = match.group(1), match.group(3), match.group(4)
    require(
        HEX_PATTERN.fullmatch(text_hex) is not None,
        f"Malformed record text hex: {line!r}",
    )
    decoded = bytes.fromhex(text_hex.decode("ascii")) if text_hex else b""
    require(
        len(decoded) == int(text_length_text.decode("ascii")),
        f"Inconsistent record text hex and length: {line!r}",
    )
    require(len(decoded) <= MAX_TEXT_BYTES, f"Unbounded record text: {line!r}")
    return index_text


def validate_report(report, expected_library):
    lines = bytes(report).split(b"\n")
    require(lines and lines[-1] == b"", "The probe report must end with a newline")
    require(lines[0].startswith(b"library="), "The probe report must start with the library")
    _, _, loaded = lines[0].partition(b"=")
    require(
        loaded
        and Path(os.fsdecode(loaded)).resolve(strict=True) == expected_library,
        "The probe did not load the pinned Readline shared library",
    )
    require(
        len(lines) > 1 and lines[1] == b"readline_release=8.3",
        f"Unexpected GNU runtime version: {lines[1:2]!r}",
    )
    index = 2
    require(len(bytes(report)) <= OUTPUT_LIMIT, "Unbounded probe report")

    def take(prefix):
        nonlocal index
        require(index < len(lines) - 1, f"Missing {prefix} line")
        line = lines[index]
        require(line.startswith(prefix), f"Expected {prefix} line, got {line!r}")
        index += 1
        return line.partition(b"=")[2]

    def take_exact(expected):
        nonlocal index
        require(index < len(lines) - 1, f"Missing {expected!r} line")
        require(lines[index] == expected, f"Expected {expected!r}, got {lines[index]!r}")
        index += 1

    def take_records(stage):
        nonlocal index
        count_text = take(b"records=")
        require(re.fullmatch(rb"(0|[1-9][0-9]*)", count_text), f"Malformed records count: {count_text!r}")
        count = int(count_text.decode("ascii"))
        require(0 <= count <= MAX_RECORDS, f"Unbounded records count during {stage}: {count}")
        for expected_index in range(count):
            require(index < len(lines) - 1, f"Missing record {expected_index} during {stage}")
            line = lines[index]
            index_text = check_record_line(line)
            require(
                int(index_text.decode("ascii")) == expected_index,
                f"Out-of-order undo record during {stage}: {line!r}",
            )
            index += 1

    def take_undo_result(stage):
        value = take(b"undo_result=")
        require(
            re.fullmatch(rb"-?(0|[1-9][0-9]*)", value) is not None,
            f"Malformed undo return during {stage}: {value!r}",
        )
        return int(value.decode("ascii"))

    def take_result(stage):
        result_hex = take(b"result_hex=")
        result_length = take(b"result_length=")
        decoded = check_hex_pair(result_hex, result_length, f"{stage} result")
        require(len(decoded) <= MAX_LINE_BYTES, f"Unbounded result line during {stage}")
        return decoded

    def take_point(stage, line):
        point_text = take(b"point=")
        require(
            re.fullmatch(rb"(0|[1-9][0-9]*)", point_text) is not None,
            f"Malformed point during {stage}: {point_text!r}",
        )
        point = int(point_text.decode("ascii"))
        require(point <= len(line), f"Point outside result line during {stage}: {point}")
        return point

    def take_accepted(stage):
        accepted_hex = take(b"accepted_hex=")
        accepted_length = take(b"accepted_length=")
        decoded = check_hex_pair(accepted_hex, accepted_length, f"{stage} accepted")
        require(len(decoded) <= MAX_LINE_BYTES, f"Unbounded accepted line during {stage}")
        return decoded

    results = {}
    points = {}
    accepted = {}
    undo_returns = {}
    for name in ("delete", "insert"):
        take_exact(f"stage={name}-created".encode("ascii"))
        take_records(f"{name}-created")
        results[f"{name}_created"] = take_result(f"{name}-created")
        undo_returns[name] = take_undo_result(name)
        take_exact(f"stage={name}-undone".encode("ascii"))
        take_records(f"{name}-undone")
        results[f"{name}_undone"] = take_result(f"{name}-undone")
        take_exact(f"complete={name}".encode("ascii"))
        accepted[name] = take_accepted(name)
    for name in ("standalone-delete", "standalone-insert"):
        key = name.replace("-", "_")
        take_exact(f"stage={name}-created".encode("ascii"))
        take_records(f"{name}-created")
        results[f"{key}_created"] = take_result(f"{name}-created")
        points[f"{name}-created"] = take_point(f"{name}-created", results[f"{key}_created"])
        undo_returns[name] = take_undo_result(name)
        take_exact(f"stage={name}-undone".encode("ascii"))
        take_records(f"{name}-undone")
        results[f"{key}_undone"] = take_result(f"{name}-undone")
        points[f"{name}-undone"] = take_point(f"{name}-undone", results[f"{key}_undone"])
        take_exact(f"complete={name}".encode("ascii"))
        accepted[name] = take_accepted(name)
        require(
            accepted[name] == results[f"{key}_undone"],
            f"Accepted line differs from the standalone undo result for {name}",
        )
    name = "group"
    take_exact(b"stage=group-created")
    take_records("group-created")
    results["group_created"] = take_result("group-created")
    undo_returns[name] = take_undo_result(name)
    take_exact(b"stage=group-undone")
    take_records("group-undone")
    results["group_undone"] = take_result("group-undone")
    take_exact(b"complete=group")
    accepted[name] = take_accepted(name)
    take_exact(b"stage=editor-generated")
    take_records("editor-generated")
    results["editor_initial"] = take_result("editor-generated")
    take_exact(b"stage=editor-mixed-created")
    take_records("editor-mixed-created")
    results["editor_created"] = take_result("editor-mixed-created")
    undo_returns["editor"] = take_undo_result("editor")
    take_exact(b"stage=editor-mixed-undone")
    take_records("editor-mixed-undone")
    results["editor_undone"] = take_result("editor-mixed-undone")
    take_exact(b"complete=editor")
    accepted["editor"] = take_accepted("editor")
    require(index == len(lines) - 1, f"Trailing report lines: {lines[index:]!r}")
    return results, points, accepted, undo_returns


def self_test_parsers():
    import tempfile as temp

    public_header = """enum undo_code { UNDO_DELETE, UNDO_INSERT, UNDO_BEGIN, UNDO_END };
typedef struct undo_list {
  struct undo_list *next;
  int start, end;
  char *text;
  enum undo_code what;
} UNDO_LIST;
extern void rl_add_undo (enum undo_code, int, int, char *);
"""
    require(
        validate_public_undo_header(public_header) == UNDO_CODE_NAMES,
        "Pinned public undo header parser regression",
    )
    for bad_header in (
        public_header.replace("UNDO_END }", "UNDO_END, UNDO_CODE }"),
        public_header.replace("char *text;", "void (*callback)(void);"),
        public_header.replace("enum undo_code, int, int, char *", "enum undo_code, int, int, void (*)(void)"),
    ):
        try:
            validate_public_undo_header(bad_header)
        except SystemExit:
            pass
        else:
            raise SystemExit("Public undo header parser accepted an unsupported callback shape")

    require(
        not has_complete_line(b"\naccepted_length=", b"accepted_length=", prefix=True),
        "An unterminated stage marker must not complete a read",
    )
    require(
        not has_complete_line(b"\naccepted_length=3", b"accepted_length=", prefix=True),
        "An unterminated numeric stage marker must not complete a read",
    )
    require(
        has_complete_line(b"\naccepted_length=3\n", b"accepted_length=", prefix=True),
        "A complete numeric stage marker must complete a read",
    )
    require(
        has_complete_line(b"\ncomplete=delete\n", b"complete=delete"),
        "An exact completion marker must complete a read",
    )
    require(
        not has_complete_line(b"\ncomplete=delete-extra\n", b"complete=delete"),
        "An exact completion marker must reject a longer line",
    )

    with temp.TemporaryDirectory() as scratch:
        fake = Path(scratch) / "libreadline.so"
        fake.write_bytes(b"fake")
        expected = fake.resolve(strict=True)
        report = (
            f"library={expected}\nreadline_release=8.3\n"
            "stage=delete-created\nrecords=1\n"
            "record=0:what=DELETE:start=1:end=2:text_hex=58:text_length=1\n"
            "result_hex=6162\nresult_length=2\nundo_result=1\n"
            "stage=delete-undone\nrecords=0\n"
            "result_hex=615862\nresult_length=3\ncomplete=delete\n"
            "accepted_hex=615862\naccepted_length=3\n"
            "stage=insert-created\nrecords=1\n"
            "record=0:what=INSERT:start=1:end=2:text_hex=:text_length=0\n"
            "result_hex=615862\nresult_length=3\nundo_result=1\n"
            "stage=insert-undone\nrecords=0\n"
            "result_hex=6162\nresult_length=2\ncomplete=insert\n"
            "accepted_hex=6162\naccepted_length=2\n"
            "stage=standalone-delete-created\nrecords=1\n"
            "record=0:what=DELETE:start=1:end=2:text_hex=58:text_length=1\n"
            "result_hex=6162\nresult_length=2\npoint=1\nundo_result=1\n"
            "stage=standalone-delete-undone\nrecords=0\n"
            "result_hex=615862\nresult_length=3\npoint=2\n"
            "complete=standalone-delete\n"
            "accepted_hex=615862\naccepted_length=3\n"
            "stage=standalone-insert-created\nrecords=1\n"
            "record=0:what=INSERT:start=1:end=2:text_hex=:text_length=0\n"
            "result_hex=615862\nresult_length=3\npoint=2\nundo_result=1\n"
            "stage=standalone-insert-undone\nrecords=0\n"
            "result_hex=6162\nresult_length=2\npoint=1\n"
            "complete=standalone-insert\n"
            "accepted_hex=6162\naccepted_length=2\n"
            "stage=group-created\nrecords=4\n"
            "record=0:what=END:start=0:end=0:text_hex=:text_length=0\n"
            "record=1:what=INSERT:start=3:end=4:text_hex=:text_length=0\n"
            "record=2:what=INSERT:start=2:end=3:text_hex=:text_length=0\n"
            "record=3:what=BEGIN:start=0:end=0:text_hex=:text_length=0\n"
            "result_hex=61625859\nresult_length=4\nundo_result=1\n"
            "stage=group-undone\nrecords=0\n"
            "result_hex=6162\nresult_length=2\ncomplete=group\n"
            "accepted_hex=6162\naccepted_length=2\n"
            "stage=editor-generated\nrecords=1\n"
            "record=0:what=INSERT:start=0:end=3:text_hex=:text_length=0\n"
            "result_hex=616263\nresult_length=3\n"
            "stage=editor-mixed-created\nrecords=2\n"
            "record=0:what=DELETE:start=0:end=1:text_hex=61:text_length=1\n"
            "record=1:what=INSERT:start=0:end=3:text_hex=:text_length=0\n"
            "result_hex=6263\nresult_length=2\nundo_result=1\n"
            "stage=editor-mixed-undone\nrecords=1\n"
            "record=0:what=INSERT:start=0:end=3:text_hex=:text_length=0\n"
            "result_hex=616263\nresult_length=3\n"
            "complete=editor\n"
            "accepted_hex=616263\naccepted_length=3\n"
        ).encode("ascii")
        results, points, accepted_lines, undo_returns = validate_report(report, expected)
        require(results["delete_undone"] == b"aXb", "Self-test delete result regression")
        require(results["editor_initial"] == b"abc", "Self-test editor initial line regression")
        require(results["editor_undone"] == b"abc", "Self-test editor interaction regression")
        require(undo_returns["editor"] == 1, "Self-test editor undo result regression")
        require(accepted_lines["editor"] == b"abc", "Self-test editor accepted regression")
        require(results["insert_undone"] == b"ab", "Self-test insert result regression")
        require(results["standalone_delete_created"] == b"ab", "Self-test standalone delete setup regression")
        require(results["standalone_delete_undone"] == b"aXb", "Self-test standalone delete undo regression")
        require(points["standalone-delete-created"] == 1, "Self-test standalone delete initial point regression")
        require(points["standalone-delete-undone"] == 2, "Self-test standalone delete undo point regression")
        require(results["standalone_insert_created"] == b"aXb", "Self-test standalone insert setup regression")
        require(results["standalone_insert_undone"] == b"ab", "Self-test standalone insert undo regression")
        require(points["standalone-insert-created"] == 2, "Self-test standalone insert initial point regression")
        require(points["standalone-insert-undone"] == 1, "Self-test standalone insert undo point regression")
        # Malformed reports must be rejected without asserting values.
        for bad in (
            report.replace(b"readline_release=8.3", b"readline_release=8.2"),
            report.replace(b"accepted_hex=6162\naccepted_length=2", b"accepted_hex=6162\naccepted_length=3", 1),
            report.replace(b"text_hex=58:text_length=1", b"text_hex=58:text_length=2"),
            report.replace(b"text_hex=58", b"text_hex=zz"),
            report.replace(b"stage=delete-undone", b"stage=delete-undo"),
            report.replace(b"record=0:what=DELETE", b"record=1:what=DELETE", 1),
            report.replace(b"records=1", b"records=2", 1),
            report + b"extra=1\n",
            report.replace(b"library=", b"libraries=", 1),
            report.replace(b"result_hex=6162", b"result_hex=6162ff", 1),
        ):
            try:
                validate_report(bad, expected)
            except SystemExit:
                pass
            else:
                raise SystemExit(f"Self-test accepted malformed report: {bad!r}")
        for bad_record in (
            b"record=0:what=DELETE:start=1:end=2:text_hex=58",
            b"record=0:what=REMOVE:start=1:end=2:text_hex=:text_length=0",
            b"record=0:what=UNKNOWN:start=1:end=2:text_hex=:text_length=0",
            b"record=x:what=DELETE:start=1:end=2:text_hex=:text_length=0",
            b"record=0:what=DELETE:start=1:end=2:text_hex=zz:text_length=1",
        ):
            try:
                check_record_line(bad_record)
            except SystemExit:
                pass
            else:
                raise SystemExit(f"Self-test accepted malformed record: {bad_record!r}")
        try:
            check_hex_pair(b"6162", b"3", "self-test")
        except SystemExit:
            pass
        else:
            raise SystemExit("Self-test accepted inconsistent hex pair")
        require(check_hex_pair(b"", b"0", "self-test") == b"", "Empty hex pair regression")
        require(check_hex_pair(b"616263", b"3", "self-test") == b"abc", "Hex pair regression")
        self_test_pty_driver(report, expected)


def measure(probe, expected_library, env):
    master, slave = pty.openpty()
    tty.setraw(slave)
    with (
        os.fdopen(master, "rb"),
        os.fdopen(slave, "rb") as terminal,
        selectors.DefaultSelector() as streams,
        subprocess.Popen(
            [probe], stdin=terminal, stdout=terminal, stderr=subprocess.PIPE, env=env,
        ) as child,
    ):
        try:
            terminal.close()
            os.set_blocking(master, False)
            output, report = bytearray(), bytearray()
            streams.register(master, selectors.EVENT_READ, output)
            streams.register(child.stderr, selectors.EVENT_READ, report)

            def read_stage(stage, target=None, target_prefix=False):
                # Only a complete record arriving in this stage can advance it.
                start = len(report)
                deadline = time.monotonic() + STAGE_TIMEOUT
                while streams.get_map():
                    remaining = deadline - time.monotonic()
                    require(remaining > 0, f"Timed out during {stage}")
                    ready = streams.select(remaining)
                    require(ready, f"Timed out during {stage}")
                    for key, _ in ready:
                        try:
                            chunk = os.read(key.fd, 4096)
                        except OSError as error:
                            if key.fd != master or error.errno != errno.EIO:
                                raise
                            chunk = b""  # Linux PTY hangup
                        if not chunk:
                            streams.unregister(key.fileobj)
                        key.data.extend(chunk)
                        require(len(key.data) <= OUTPUT_LIMIT, f"Excess output during {stage}")
                    if target is not None and has_complete_line(
                        report[max(0, start - 1):], target, prefix=target_prefix
                    ):
                        return
                require(target is None, f"Probe closed its output before {stage}")

            triggers = (
                (DELETE_TRIGGER, "delete"),
                (INSERT_TRIGGER, "insert"),
                (STANDALONE_DELETE_TRIGGER, "standalone-delete"),
                (STANDALONE_INSERT_TRIGGER, "standalone-insert"),
                (GROUP_TRIGGER, "group"),
                (EDITOR_TRIGGER, "editor"),
            )
            for trigger, stage in triggers:
                require(
                    os.write(master, trigger) == len(trigger),
                    f"Incomplete PTY input during {stage}",
                )
                read_stage(f"{stage} command", f"complete={stage}".encode("ascii"))
                require(
                    os.write(master, b"\r") == 1,
                    f"Incomplete PTY input during accepting {stage}",
                )
                read_stage(f"accepting {stage}", b"accepted_length=", target_prefix=True)
            read_stage("probe exit")
            require(child.wait(timeout=STAGE_TIMEOUT) == 0, "Readline probe failed")
        finally:
            if child.poll() is None:
                child.kill()

    require(len(bytes(output)) <= OUTPUT_LIMIT, "Unbounded PTY output")
    results, points, accepted_lines, undo_returns = validate_report(bytes(report), expected_library)
    return bytes(report), results, points, accepted_lines, undo_returns


def self_test_pty_driver(report, expected_library):
    lines = bytes(report).splitlines(keepends=True)
    header = b"".join(lines[:2])
    stage_specs = (
        ("delete", DELETE_TRIGGER),
        ("insert", INSERT_TRIGGER),
        ("standalone-delete", STANDALONE_DELETE_TRIGGER),
        ("standalone-insert", STANDALONE_INSERT_TRIGGER),
        ("group", GROUP_TRIGGER),
        ("editor", EDITOR_TRIGGER),
    )
    stages = []
    index = 2
    for name, trigger in stage_specs:
        complete = f"complete={name}".encode("ascii") + b"\n"
        complete_index = lines.index(complete, index)
        command = b"".join(lines[index:complete_index + 1])
        accepted = b"".join(lines[complete_index + 1:complete_index + 3])
        require(
            accepted.startswith(b"accepted_hex=")
            and accepted.splitlines()[-1].startswith(b"accepted_length="),
            f"Malformed synthetic accepted block for {name}",
        )
        stages.append((trigger, command, accepted))
        index = complete_index + 3
    require(index == len(lines), "Synthetic PTY report has trailing lines")

    probe = expected_library.parent / "fake-readline-undo-probe"
    source = f"""#!{sys.executable}
import os
os.write(2, {header!r})
stages = {stages!r}
def read_exact(expected):
    data = bytearray()
    while len(data) < len(expected):
        part = os.read(0, len(expected) - len(data))
        if not part:
            raise SystemExit("truncated PTY input")
        data.extend(part)
    if bytes(data) != expected:
        raise SystemExit("unexpected PTY input")
for trigger, command, accepted in stages:
    read_exact(trigger)
    os.write(2, command)
    read_exact(b"\\r")
    os.write(2, accepted)
"""
    probe.write_text(source, encoding="ascii")
    probe.chmod(0o700)
    report_bytes, results, points, accepted_lines, undo_returns = measure(
        probe, expected_library, {"PATH": os.defpath, "LC_ALL": "C", "TERM": "dumb"}
    )
    require(report_bytes == report, "PTY driver changed the synthetic report")
    require(results["delete_undone"] == b"aXb", "PTY driver missed delete completion")
    require(accepted_lines["editor"] == b"abc", "PTY driver missed editor acceptance")
    require(undo_returns["editor"] == 1, "PTY driver missed the numeric undo result")
    require(points["standalone-delete-created"] == 1, "PTY driver missed the standalone delete point")


def main():
    self_test_parsers()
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
    # The ABI version does not encode the patch level; the CI installer checks
    # the pinned source digests and records the source identity after installing.
    require(
        (prefix / "build-source").read_text(encoding="ascii").partition(" ")[0] == "8.3-p6",
        "The pinned Readline build-source marker must identify 8.3-p6",
    )
    undo_codes = validate_public_undo_header(header.read_text(encoding="ascii"))
    print("readline_public_undo_codes=" + ",".join(undo_codes))
    print("readline_public_undo_callback_variant=absent")
    with tempfile.TemporaryDirectory() as scratch:
        probe = Path(scratch) / "probe"
        inputrc = Path(scratch) / "inputrc"
        inputrc.write_text("set editing-mode emacs\nset enable-bracketed-paste off\n", encoding="ascii")
        # Do not inherit compiler include overrides or dynamic loader overrides.
        env = {"PATH": os.defpath, "LC_ALL": "C", "TERM": "dumb", "INPUTRC": str(inputrc)}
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
        report, results, points, accepted_lines, undo_returns = measure(
            probe, library.resolve(strict=True), env
        )
    print("Readline 8.3-p6: pinned linkage verified; undo record order recorded")
    for name in ("delete", "insert", "group"):
        for phase in ("created", "undone"):
            line = results[f"{name}_{phase}"]
            print(f"undo [{name} {phase}]: line_hex={line.hex()} line_length={len(line)}")
        print(f"undo [{name}]: rl_do_undo={undo_returns[name]}")
        print(f"undo [{name}]: accepted_hex={accepted_lines[name].hex()} accepted_length={len(accepted_lines[name])}")
    for name in ("standalone-delete", "standalone-insert"):
        key = name.replace("-", "_")
        for phase in ("created", "undone"):
            line = results[f"{key}_{phase}"]
            point = points[f"{name}-{phase}"]
            print(f"undo [{name} {phase}]: line_hex={line.hex()} line_length={len(line)} point={point}")
        print(f"undo [{name}]: rl_do_undo={undo_returns[name]}")
        line = accepted_lines[name]
        print(f"undo [{name}]: accepted_hex={line.hex()} accepted_length={len(line)}")
    for name in ("editor_initial", "editor_created", "editor_undone"):
        line = results[name]
        print(f"undo [{name}]: line_hex={line.hex()} line_length={len(line)}")
    print(f"undo [editor interaction]: rl_do_undo={undo_returns['editor']}")
    print(f"undo [editor]: accepted_hex={accepted_lines['editor'].hex()} accepted_length={len(accepted_lines['editor'])}")
    print(report.decode("ascii"))


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["--self-test"]:
            self_test_parsers()
            print("undo-records self-test: parser and PTY driver verified")
        else:
            if sys.argv[1:]:
                raise SystemExit(f"Usage: {sys.argv[0]} [--self-test]")
            main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Readline undo-records probe: {error}") from None
