#!/usr/bin/env python3
"""Compare stat-path classification for one generated filename alias."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tty


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def measure(label, argv, cwd, env, key):
    master, slave = os.openpty()
    try:
        # Preload fixed input; stdout is a pipe so export bytes are not translated.
        tty.setraw(slave)
        os.set_blocking(master, False)
        keys = b"probe ./ali" + key + b"\r"
        require(os.write(master, keys) == len(keys), f"{label}: short PTY write")
        result = subprocess.run(
            argv, cwd=cwd, env=env, stdin=slave, capture_output=True, timeout=10,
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


def gnu_body(stdout, expected_library):
    version, _, rest = stdout.partition(b"\n")
    library_line, _, body = rest.partition(b"\n")
    require(version == b"readline_release=8.3", "Unexpected GNU Readline runtime version")
    key, _, loaded = library_line.partition(b"=")
    require(
        key == b"readline_library" and loaded and Path(os.fsdecode(loaded)).resolve() == expected_library,
        "The probe did not load the pinned GNU Readline library",
    )
    return body


def assert_output(label, stdout, *, gnu, export, mapped):
    marker = b"READLINE_ACCEPTED:" if gnu else b"SUSHLINE_ACCEPTED:"
    body, separator, accepted = stdout.partition(marker)
    suffix = b"/" if mapped else b" "
    expected = b"probe ./ali\n" if export else b"probe ./alias-dir" + suffix + b"\n"
    require(separator and accepted == expected, f"{label}: unexpected accepted line {accepted!r}")
    if export:
        prompt, eol, records = body.partition(b"\r\n")
        require(eol and b"\n" not in prompt, f"{label}: missing prompt terminator before export")
        if not gnu:
            # The first-column redraw starts immediately after the export block.
            records, redraw, display = records.partition(b"\x1b[1G")
            require(
                redraw and display.endswith(b"\r\n") and b"\n" not in display[:-2],
                f"{label}: missing single-line redraw after export",
            )
        expected = b"1\n./ali\n6:11\n./alias-dir" + (b"/" if mapped else b"") + b"\n"
        require(records == expected, f"{label}: unexpected complete export block {records!r}")


def self_test():
    records = b"1\n./ali\n6:11\n./alias-dir/\n"
    for gnu, marker, redraw in (
        (True, b"READLINE_ACCEPTED:", b""),
        (False, b"SUSHLINE_ACCEPTED:", b"\x1b[1Gprobe> probe ./ali\x1b[K\r\n"),
    ):
        export = b"probe> \r\n" + records + redraw + marker + b"probe ./ali\n"
        insert = b"probe> " + marker + b"probe ./alias-dir/\n"
        for is_export, output, unmapped in (
            (True, export, b"./alias-dir\n"),
            (False, insert, b"./alias-dir \n"),
        ):
            alias = b"./alias-dir/\n"
            assert_output("self-test", output, gnu=gnu, export=is_export, mapped=True)
            assert_output(
                "self-test", output.replace(alias, unmapped), gnu=gnu, export=is_export, mapped=False,
            )
            invalid = [output.replace(alias, unmapped), output.replace(alias, b"./real-dir/\n")]
            if is_export:
                invalid.extend((
                    output.replace(records, b"extra\n" + records),
                    output.replace(records, records + b"extra\n"),
                    output.replace(marker + b"probe ./ali\n", marker + b"probe ./alias-dir/\n"),
                ))
            for changed in invalid:
                try:
                    assert_output("self-test", changed, gnu=gnu, export=is_export, mapped=True)
                except SystemExit:
                    pass
                else:
                    raise SystemExit(f"Output validator accepted {changed!r}")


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
        # Both providers supply ./alias-dir, which does not exist here.
        (cwd / "real-dir").mkdir()
        inputrc = root / "inputrc"
        env = {"LC_ALL": "C", "TERM": "dumb", "INPUTRC": str(inputrc), "SUSHLINE_PROMPT": "probe> "}
        for export in (False, True):
            # Isolate the two policies: only one kind of suffix marking is enabled at a time.
            mark, stats = ("off", "on") if export else ("on", "off")
            inputrc.write_text(
                f'set enable-bracketed-paste off\nset mark-directories {mark}\nset visible-stats {stats}\n'
                '"\\C-i": complete\n"\\C-o": export-completions\n',
                encoding="ascii",
            )
            kind = "export" if export else "insertion"
            key = b"\x0f" if export else b"\t"
            for mapped in (True, False):
                label = f"{kind}, {'mapped' if mapped else 'unmapped'}"
                gnu_label = f"GNU Readline ({label})"
                args = [probe, "--map-alias"] if mapped else [probe]
                gnu = measure(gnu_label, args, cwd, env, key)
                assert_output(
                    gnu_label, gnu_body(gnu, expected_library), gnu=True, export=export, mapped=mapped,
                )
                sush_env = {**env, "SUSHLINE_FILENAME_COMPLETIONS": "./alias-dir"}
                if mapped:
                    sush_env.update(
                        SUSHLINE_FILENAME_STAT_PATH_FROM="./alias-dir",
                        SUSHLINE_FILENAME_STAT_PATH_TO="./real-dir",
                    )
                sush_label = f"Sushline ({label})"
                sushline = measure(sush_label, [harness], cwd, sush_env, key)
                assert_output(sush_label, sushline, gnu=False, export=export, mapped=mapped)


if __name__ == "__main__":
    require(len(sys.argv) == 2, f"Usage: {sys.argv[0]} HARNESS | --self-test")
    self_test()
    if sys.argv[1] != "--self-test":
        run(Path(sys.argv[1]).resolve())
