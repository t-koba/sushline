#!/usr/bin/env python3
"""Measure GNU/Sushline export records for regular, special, control, and raw-byte
filenames."""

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


def complete_export_errors(label, records, candidates):
    errors = []
    terminated = records.endswith(b"\n")
    if not terminated:
        errors.append(f"{label}: unterminated export record")
    lines = (records[:-1] if terminated else records).split(b"\n")
    header = [str(len(candidates) + 1).encode(), b"./mat", b"6:11", b"./match-"]
    if lines[:4] != header:
        errors.append(f"{label}: unexpected export header {lines[:4]!r}")
    rows = lines[4:]
    if len(rows) != len(candidates):
        errors.append(f"{label}: unexpected row count {len(rows)}")
    markers = (b"*", b"/", b"@", b"|", b"=")
    seen = set()
    for row in rows:
        name = row[:-1] if row[-1:] in markers else row
        if name not in candidates or name in seen:
            errors.append(f"{label}: unexpected or duplicate candidate record {row!r}")
        seen.add(name)
    missing = set(candidates) - seen
    if missing:
        errors.append(f"{label}: missing candidate records {missing!r}")
    return errors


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

        prefix_case = root / "common-prefix-directory"
        prefix_case.mkdir()
        (prefix_case / "match-dir").mkdir()
        (prefix_case / "match-dir-file").touch()
        prefix_expected = (
            b"3\n./mat\n6:11\n./match-dir/\n./match-dir/\n./match-dir-file\n"
        )
        prefix_gnu = gnu_records(
            measure("GNU Readline (common-prefix directory)", probe, prefix_case, env),
            expected_library,
        )
        prefix_sushline = sushline_records(
            measure("Sushline (common-prefix directory)", harness, prefix_case, env)
        )
        require(prefix_gnu == prefix_expected, "Unexpected GNU common-prefix directory export records")
        require(prefix_sushline == prefix_expected, "Unexpected Sushline common-prefix directory export records")

        controls = (
            ("line-feed", b"\n", b"^J"),
            ("tab", b"\t", b"^I"),
            ("carriage-return", b"\r", b"^M"),
            ("escape", b"\x1b", b"^["),
            ("delete", b"\x7f", b"^?"),
        )
        for control_name, control, escaped in controls:
            control_case = root / f"control-{control_name}"
            control_case.mkdir()
            for suffix in (b"a", b"b"):
                path = os.fsencode(control_case) + b"/match-" + control + suffix
                fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
                os.close(fd)
            common_prefix = b"./match-" + escaped
            expected = (
                b"3\n./mat\n6:11\n"
                + common_prefix + b"\n"
                + common_prefix + b"a\n"
                + common_prefix + b"b\n"
            )
            for locale in ("C", "C.UTF-8"):
                control_env = env.copy()
                control_env["LC_ALL"] = locale
                label = f"{control_name}; locale {locale}"
                gnu = gnu_records(
                    measure(f"GNU Readline ({label})", probe, control_case, control_env),
                    expected_library,
                )
                sushline = sushline_records(
                    measure(f"Sushline ({label})", harness, control_case, control_env)
                )
                require(gnu == expected, f"Unexpected GNU Readline ({label}) records: {gnu!r}")
                require(sushline == expected, f"Unexpected Sushline ({label}) records: {sushline!r}")

        utf8_case = root / "utf8-common-prefix"
        utf8_case.mkdir()
        for name in (b"match-\xc3\xa9", b"match-\xc3\xaa"):
            path = os.fsencode(utf8_case) + b"/" + name
            fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
            os.close(fd)
        for locale, prefix in (("C", b"./match-\xc3"), ("C.UTF-8", b"./match-")):
            utf8_env = env.copy()
            utf8_env["LC_ALL"] = locale
            expected = (
                b"3\n./mat\n6:11\n" + prefix + b"\n"
                b"./match-\xc3\xa9\n./match-\xc3\xaa\n"
            )
            label = f"UTF-8 common prefix; locale {locale}"
            gnu = gnu_records(
                measure(f"GNU Readline ({label})", probe, utf8_case, utf8_env),
                expected_library,
            )
            sushline = sushline_records(
                measure(f"Sushline ({label})", harness, utf8_case, utf8_env)
            )
            require(gnu == expected, f"Unexpected GNU Readline ({label}) records: {gnu!r}")
            require(sushline == expected, f"Unexpected Sushline ({label}) records: {sushline!r}")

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

        # Measure the remaining visible-stats/mark-directories combinations
        # in a complete listing that also includes ordinary directories and files.
        matrix = root / "flag-matrix"
        matrix.mkdir()
        (matrix / "match-dir").mkdir()
        for name, mode in (("match-file", 0o644), ("match-run", 0o755)):
            (matrix / name).touch()
            (matrix / name).chmod(mode)
        (matrix / "target-dir").mkdir()
        (matrix / "target-file").touch()
        (matrix / "match-link-dir").symlink_to("target-dir")
        (matrix / "match-link-file").symlink_to("target-file")
        os.mkfifo(matrix / "match-fifo")
        matrix_candidates = (
            b"./match-dir",
            b"./match-file",
            b"./match-fifo",
            b"./match-link-dir",
            b"./match-link-file",
            b"./match-run",
            b"./match-socket",
        )
        matrix_errors = []
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
            sock.bind(str(matrix / "match-socket"))
            for visible_stats, mark_directories in (("off", "on"), ("on", "off")):
                for mark_symlinked_directories in ("off", "on"):
                    label = (
                        f"visible-stats {visible_stats}; mark-directories {mark_directories}; "
                        f"mark-symlinked-directories {mark_symlinked_directories}"
                    )
                    inputrc.write_text(
                        "set enable-bracketed-paste off\n"
                        f"set visible-stats {visible_stats}\n"
                        f"set mark-directories {mark_directories}\n"
                        f"set mark-symlinked-directories {mark_symlinked_directories}\n"
                        '"\\C-o": export-completions\n',
                        encoding="ascii",
                    )
                    gnu = gnu_records(
                        measure(f"GNU Readline ({label})", probe, matrix, env), expected_library
                    )
                    sushline = sushline_records(
                        measure(f"Sushline ({label})", harness, matrix, env)
                    )
                    matrix_errors.extend(
                        complete_export_errors(f"GNU Readline ({label})", gnu, matrix_candidates)
                    )
                    matrix_errors.extend(
                        complete_export_errors(f"Sushline ({label})", sushline, matrix_candidates)
                    )
                    print(f"GNU export records ({label}): {gnu!r}")
                    print(f"Sushline export records ({label}): {sushline!r}")
                    if gnu != sushline:
                        matrix_errors.append(f"{label}: GNU and Sushline export blocks differ")
        non_utf8 = root / "non-utf8"
        non_utf8.mkdir()
        (non_utf8 / "match-file").touch()
        # Create the invalid basename through bytes; Path cannot represent it losslessly.
        invalid_path = os.fsencode(non_utf8) + b"/match-\xff"
        fd = os.open(invalid_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
        os.close(fd)
        inputrc.write_text(config, encoding="ascii")
        label = "filename with invalid UTF-8 byte"
        gnu = gnu_records(
            measure(f"GNU Readline ({label})", probe, non_utf8, env), expected_library
        )
        sushline = sushline_records(
            measure(f"Sushline ({label})", harness, non_utf8, env)
        )
        expected_non_utf8 = b"3\n./mat\n6:11\n./match-\n./match-file\n./match-\xff\n"
        require(gnu == expected_non_utf8, f"Unexpected GNU Readline ({label}) records: {gnu!r}")
        require(sushline == expected_non_utf8, f"Unexpected Sushline ({label}) records: {sushline!r}")
        print(f"GNU export records ({label}): {gnu!r}")
        print(f"Sushline export records ({label}): {sushline!r}")
        if matrix_errors:
            raise SystemExit("\n".join(matrix_errors))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"Usage: {sys.argv[0]} <sushline-harness>")
    run(Path(sys.argv[1]).resolve(strict=True))
